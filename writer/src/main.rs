use anyhow::{Context, Result};
use chrono::{Duration, Utc};
use clap::{Args, Parser, Subcommand};
use radio_writer::collect::{collect_all, evaluate, http_feed, store_all};
use radio_writer::config::Config;
use radio_writer::fixtures::{self, Fixture};
use radio_writer::gh::GhCli;
use radio_writer::progress::{self, exit};
use radio_writer::setup::{self, SetupArgs};
use radio_writer::store::Store;
use radio_writer::watch::{self, WatchArgs};
use radio_writer::{gitlog, news, paths, preview};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

mod desk_cmds;

/// Samurai Radio writer: turns local git history into 1930s radio news scripts.
const AFTER_HELP: &str = "Generating commands (git-news, intro, routine, retro, polish) take \
--json-progress (alias --json): stdout is JSON lines {\"event\":\"progress\",\"stage\":\
\"collect|prompt|claude|check|write\",\"t\":..}, then one {\"event\":\"done\",..} or \
{\"event\":\"error\",\"code\":..,\"message\":..}. SIGTERM kills claude, writes nothing.
Exit codes: 0 ok, 1 error, 2 cancelled (SIGTERM/SIGINT), 3 not found, 4 no claude (polish), \
5 malformed claude reply (polish), 64 bad command line.";

#[derive(Parser)]
#[command(name = "radio-writer", version, after_help = AFTER_HELP)]
struct Cli {
    /// Spool root (config, db). Default: $RADIO_HOME or ~/.samurai-radio
    #[arg(long, global = true)]
    home: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Write the opening station ident, kind routine/intro (same as `routine intro`): ("Good evening, ladies and gentlemen! Добрый вечер, друзья! ...").
    Intro {
        #[arg(long)]
        out_dir: PathBuf,
        /// Use the built-in template instead of the Claude CLI.
        #[arg(long)]
        offline: bool,
        #[command(flatten)]
        words: WordsFlags,
    },
    /// Write a routine jingle (kind routine): intro, closing, station-id, time-check or weather.
    /// Weather = the weather in the repos of config.toml [[writer.repos]] (CI via `gh`, pull
    /// requests, commits) over the last weather_window_hours; no repos = the current git repo
    /// (exit 3 when there is none).
    Routine {
        #[arg(value_enum)]
        which: radio_writer::routine::Routine,
        #[arg(long)]
        out_dir: PathBuf,
        /// Use the built-in template instead of the Claude CLI.
        #[arg(long)]
        offline: bool,
        /// Pretend it is this time (RFC 3339); the greetings and the time check follow the local time.
        #[arg(long)]
        now: Option<String>,
        /// Weather: read CI runs / pull requests from <dir>/<owner>__<name>.{runs,prs}.json
        /// instead of `gh` (tests).
        #[arg(long, hide = true)]
        weather_fixtures: Option<PathBuf>,
        /// Weather: look back this many hours (default: the weather_window_hours setting).
        #[arg(long)]
        window_hours: Option<u32>,
        #[command(flatten)]
        words: WordsFlags,
    },
    /// Look back at today or this week in a local git repo: one script of kind retro (~30 s).
    Retro {
        #[arg(long, value_enum, default_value = "day")]
        period: radio_writer::retro::Period,
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// End of the period (RFC 3339; default now). The period starts at local midnight
        /// (day) or Monday midnight (week).
        #[arg(long)]
        now: Option<String>,
        #[arg(long)]
        out_dir: PathBuf,
        /// Use the built-in template instead of the Claude CLI.
        #[arg(long)]
        offline: bool,
        #[command(flatten)]
        words: WordsFlags,
    },
    /// Read a local git repo's history and write radio news scripts for the top stories.
    /// With --since-commit: the news about what was merged since that commit (the station's
    /// merge news after a restart).
    GitNews {
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Look back: 7d, 24h, 2w or a date (YYYY-MM-DD). Default: the since_days setting.
        #[arg(long)]
        since: Option<String>,
        /// How many stories to write.
        #[arg(long, default_value_t = 1)]
        max: usize,
        /// Leave out events scoring under this (default: the min_score setting).
        #[arg(long)]
        min_score: Option<u32>,
        /// The merges (first-parent, default branch) and tags after this commit, in every repo
        /// of config.toml [[writer.repos]] (paths) and --repo that has it: one news script per
        /// item, one roundup for more than 3. Already announced items are skipped (re-running
        /// writes nothing new). Unknown commit: exit 3.
        #[arg(long, value_name = "SHA", conflicts_with_all = ["since", "max", "min_score"])]
        since_commit: Option<String>,
        /// With --since-commit: mark the scripts "air_asap": true (aired as soon as voiced, even
        /// in manual mode) with a high priority.
        #[arg(long, requires = "since_commit")]
        air_asap: bool,
        #[arg(long)]
        out_dir: PathBuf,
        /// Use the built-in templates instead of the Claude CLI.
        #[arg(long)]
        offline: bool,
        #[command(flatten)]
        words: WordsFlags,
        #[command(flatten)]
        from: desk_cmds::FromFlags,
    },
    /// Polish a hand-written jingle draft with Claude in the station's 1930s announcer style
    /// (keeps every fact, name, number and link; fits the length). Prints JSON
    /// {"text", "notes", "seconds"}; writes nothing. No Claude (or Claude reported an error, e.g. a rate limit): exit 4; a malformed reply: exit 5.
    Polish(PolishFlags),
    /// W3: the Writer desk's inbox: every item worth a jingle from all config.toml
    /// [[writer.repos]] (local merges and tags from every clone, GitHub merged PRs and releases,
    /// CI on the default branch), scored with the parts, with the user's state and the scripts
    /// and airs that used each one. Cache: $RADIO_HOME/inbox/items.json.
    Sources(desk_cmds::SourcesFlags),
    /// W3: the inbox's seen / archived marks ($RADIO_HOME/inbox/state.json).
    Inbox {
        #[command(subcommand)]
        cmd: desk_cmds::InboxCmd,
    },
    /// W3: a NEW version of a script (fresh id <base>-v<N+1>, "replaces" = the old id) from its
    /// inbox items and text; never overwrites. Names and facts are kept, time words restated.
    Regenerate(desk_cmds::RegenFlags),
    /// Long-running git news worker: scans the repos every interval and writes scripts for new
    /// events to $RADIO_HOME/scripts (settings: $RADIO_HOME/config.toml [writer], re-read within
    /// a second of a change).
    Watch {
        /// Repo to watch (repeatable). Default: the repo the worker was started in.
        /// The paths of config.toml [[writer.repos]] win when set.
        #[arg(long = "repo")]
        repos: Vec<PathBuf>,
        /// Seconds between scans (default 60; the `interval_seconds` setting wins when set).
        #[arg(long)]
        interval: Option<u64>,
        /// Use the built-in templates, never the Claude CLI.
        #[arg(long)]
        offline: bool,
    },
    /// CAL: the coming meetings of the work calendar ([writer.calendar] match) and their
    /// reminders. Asks macOS for calendar access once. No permission or calendar off: exit 3;
    /// no matching calendar: exit 2.
    Calendar(radio_writer::calendar::cli::CalendarArgs),
    /// CAL: write a calendar reminder script (kind routine, routine reminder) for one meeting
    /// now: --uid U (its next occurrence) or --next. Never written twice for the same meeting
    /// and start time (--force rewrites).
    Reminder(radio_writer::calendar::cli::ReminderArgs),
    /// W1: what the writer can make, for the player's Writer desk: kinds, routines, priorities,
    /// expiries, default lengths, team languages and the settings that shape them (JSON).
    Kinds {
        /// One `{"event":"done", ...}` JSON line (the only output form; the flag is accepted
        /// for symmetry with the other desk commands).
        #[arg(long)]
        json: bool,
    },
    /// W1: how long a text reads on air: words, seconds at the voice's words-per-second rate,
    /// words per language, unreadable characters, links. `--constants`: the rates only.
    Measure {
        /// The text from a file ("-" = stdin).
        #[arg(long, conflicts_with_all = ["text", "constants"])]
        text_file: Option<PathBuf>,
        /// The text itself.
        #[arg(long, conflicts_with = "constants")]
        text: Option<String>,
        /// Compare with this length (adds target_seconds, over_by, fits).
        #[arg(long)]
        target_seconds: Option<f64>,
        /// Print the constants (words_per_second, min/max seconds) instead.
        #[arg(long)]
        constants: bool,
        /// One `{"event":"done", ...}` JSON line (default: a short human line).
        #[arg(long)]
        json: bool,
    },
    /// T3d: who the news would credit: each git event with its people's spoken names (config
    /// [writer.people] applied), then a roundup's crew. Never prints an email.
    People {
        /// Repository to read (default: the current directory).
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Look back this far (7d, 24h, 2w or a date).
        #[arg(long, default_value = "7d")]
        since: String,
        /// Instead of --since: the merges and tags after this commit (as git-news --since-commit).
        #[arg(long)]
        since_commit: Option<String>,
        /// Never ask gh for pull request authors.
        #[arg(long)]
        offline: bool,
    },
    /// Print the watch worker's status line from $RADIO_HOME/status/writer.status.json.
    Status,
    /// Show $RADIO_HOME/config.toml as the writer reads it: problems, warnings, and each repo with
    /// its clones and the news it gives. Creates the file (from the old settings) when missing.
    Config,
    /// Settings for the TUI: `settings --schema` prints the settings v1 descriptor.
    Settings {
        #[arg(long)]
        schema: bool,
    },
    /// Print the spoken text of script files.
    Show {
        files: Vec<PathBuf>,
        /// T3e: one line per script: id, title (the headline) and the first 60 characters of text.
        #[arg(long)]
        brief: bool,
    },
    /// Six-step wizard that writes [writer.sources] and [[writer.repos]] of $RADIO_HOME/config.toml
    /// (interactive, or --yes with flags); offers the local clones under ~/src of the chosen repos.
    Setup(SetupFlags),
    /// Fetch new events into $RADIO_HOME/writer.db (dedupe by id).
    Collect {
        /// Run one pass and exit (otherwise loop every [collect].interval_minutes).
        #[arg(long)]
        once: bool,
        /// Look back this many days instead of "since last run".
        #[arg(long)]
        days: Option<u32>,
    },
    /// Show what would be announced from the last N days, with score and reason.
    Preview {
        #[arg(long, default_value_t = 7)]
        days: u32,
        /// Read from writer.db instead of fetching live.
        #[arg(long, conflicts_with = "fixtures")]
        from_db: bool,
        /// Replay a fixture dump (dir with github.json, blog.xml, writer.toml); offline.
        #[arg(long)]
        fixtures: Option<PathBuf>,
        /// List every dropped event with the rule that dropped it.
        #[arg(long)]
        show_dropped: bool,
        /// Show every item (default: the top 5 of each kind).
        #[arg(long)]
        all: bool,
        /// Show each item's link.
        #[arg(long)]
        links: bool,
        /// Exact scores and reasons, the repo list, and links.
        #[arg(long, short)]
        verbose: bool,
        /// Machine-readable output.
        #[arg(long)]
        json: bool,
    },
    /// L2 (dev tool): the writer's models side by side on ~30 frozen cases (every generator, with
    /// and without ru/es phrases, polish), each run --seeds times, judged by the station's own
    /// checks (sanitize, meta talk, required strings, headline, phrase, lost facts), with latency
    /// and memory. Writes a markdown report and prints the summary. Needs the models
    /// (scripts/fetch_llm.sh) and, for claude, the signed-in CLI. The default backend is untouched.
    Eval {
        /// Comma separated: claude, local:<model> (qwen3-1.7b, qwen3-4b, or a .gguf path).
        #[arg(long, default_value = "local:qwen3-1.7b,local:qwen3-4b,claude")]
        backends: String,
        /// Runs per case and backend.
        #[arg(long, default_value_t = 3)]
        seeds: u32,
        /// Only the cases whose id contains this.
        #[arg(long)]
        only: Option<String>,
        /// The markdown report (a JSON file of every run is written next to it).
        #[arg(long, default_value = "out/llm-eval.md")]
        report: PathBuf,
        /// Seconds one reply may take (the local model's load included).
        #[arg(long, default_value_t = 90)]
        timeout_secs: u64,
    },
    /// (Internal) the local model's process, started by the writer: one JSON request per stdin
    /// line, one JSON answer per stdout line; exits after --idle-secs without a request.
    #[command(hide = true)]
    LlmServe {
        #[arg(long, default_value_t = 300)]
        idle_secs: u64,
    },
    /// Record a sanitized real sample (public repos only) to tests/data for offline replay.
    DumpFixtures {
        #[arg(long, default_value = "tests/data")]
        out: PathBuf,
        #[arg(long, default_value_t = 14)]
        days: u32,
        /// Repos to record (default: the github repos of config.toml [[writer.repos]]). Repeatable or comma-separated.
        #[arg(long = "repo", value_delimiter = ',')]
        repos: Vec<String>,
        /// Org for new-repo events (default: [writer.sources.github] orgs of config.toml).
        #[arg(long = "org", value_delimiter = ',')]
        orgs: Vec<String>,
        /// Page size used while recording (keeps the fixture small).
        #[arg(long, default_value_t = 30)]
        per_page: u32,
        /// Blog items kept in blog.xml.
        #[arg(long, default_value_t = 15)]
        blog_items: usize,
    },
}

/// The words of the one-shot commands. Defaults: the [writer] settings of
/// $RADIO_HOME/config.toml (use_claude, languages, phrase_chance, breaking_score, relative_hours,
/// and for git-news target_seconds, since_days, min_score), and the last aired transcripts.
#[derive(Args)]
struct WordsFlags {
    /// Length to aim for, seconds (git-news default: the target_seconds setting; retro 30;
    /// routines have their own lengths and ignore it).
    #[arg(long)]
    target_seconds: Option<f64>,
    /// Machine-readable progress on stdout: JSON lines {"event":"progress","stage":...}, then
    /// one {"event":"done",...} or {"event":"error",...}. Human logs stay on stderr.
    #[arg(long = "json-progress", alias = "json")]
    json_progress: bool,
    /// Comma separated language codes (ru, es); "" = English only.
    #[arg(long)]
    languages: Option<String>,
    /// Chance (0-1) that a news script ends with a phrase in a team language.
    #[arg(long)]
    phrase_chance: Option<f64>,
}

impl WordsFlags {
    /// The generator with every setting applied, and the settings. `news`: git-news, whose
    /// default length is the target_seconds setting.
    fn words_gen(
        &self,
        home: &std::path::Path,
        offline: bool,
        news: bool,
        out_dir: &std::path::Path,
    ) -> (news::Gen, radio_writer::settings::WatchSettings) {
        let s = radio_writer::settings::load(home);
        let languages = match &self.languages {
            Some(l) => {
                let (v, unknown) = radio_writer::lang::parse_languages(l);
                if !unknown.is_empty() {
                    eprintln!("ignored unknown language code(s): {}", unknown.join(", "));
                }
                v
            }
            None => s.languages.clone(),
        };
        let offline_reason = if offline {
            Some("offline".to_string())
        } else {
            s.template_reason()
        };
        let recent = if offline_reason.is_none() {
            watch::recent_words(home, Some(out_dir), watch::RECENT_AIRED)
        } else {
            vec![]
        };
        let target = self
            .target_seconds
            .or(news.then_some(s.target_seconds))
            .map(|t| t.clamp(3.0, 180.0));
        let g = news::Gen {
            offline: offline_reason.is_some(),
            llms: if offline_reason.is_none() {
                s.llms()
            } else {
                vec![]
            },
            offline_reason,
            recent,
            cancel: Some(radio_writer::progress::cancel_flag()),
            target_seconds: target,
            languages,
            phrase_chance: self
                .phrase_chance
                .unwrap_or(s.phrase_chance)
                .clamp(0.0, 1.0),
            breaking_score: s.breaking_score,
            relative_hours: s.relative_hours,
            people: radio_writer::people::Namer::new(s.people.clone(), !offline),
        };
        (g, s)
    }
}

#[derive(Args)]
#[command(group(clap::ArgGroup::new("draft").required(true).args(["text_file", "text", "json_in"])))]
struct PolishFlags {
    /// The jingle kind (script v1): routine, news, breaking, retro (default with --json-in: the
    /// script's kind).
    #[arg(long, value_parser = radio_writer::polish::KINDS, required_unless_present = "json_in")]
    kind: Option<String>,
    /// For --kind routine: intro, closing, station_id, weather, time_check, reminder.
    #[arg(long, value_parser = radio_writer::polish::ROUTINES)]
    routine: Option<String>,
    /// The draft from a file ("-" = stdin).
    #[arg(long)]
    text_file: Option<PathBuf>,
    /// The draft itself.
    #[arg(long)]
    text: Option<String>,
    /// Polish the text of an existing script file (its kind, routine and target_seconds are
    /// the defaults). The file is not changed.
    #[arg(long)]
    json_in: Option<PathBuf>,
    /// What to change, in the person's words ("make it funnier").
    #[arg(long)]
    instruction: Option<String>,
    /// Length to fit, seconds (default: the kind's usual length, or the script's).
    #[arg(long)]
    target_seconds: Option<f64>,
    /// Team languages whose phrases are kept and spelled right (comma separated: ru, es;
    /// default: the `languages` setting).
    #[arg(long, alias = "languages")]
    language: Option<String>,
    /// Progress as JSON lines on stdout, then {"event":"done","text","notes","seconds",...} or
    /// {"event":"error","code":"no_claude|rate_limited|claude_error|malformed|cancelled",...}. Without it: one JSON object.
    #[arg(long = "json-progress", alias = "json")]
    json_progress: bool,
}

#[derive(Args)]
struct SetupFlags {
    /// Org to follow (repeatable or comma-separated).
    #[arg(long = "org", value_delimiter = ',')]
    orgs: Vec<String>,
    /// Repos to watch: name or owner/name (comma-separated).
    #[arg(long, value_delimiter = ',')]
    repos: Vec<String>,
    /// Pick the N most recently pushed public repos.
    #[arg(long)]
    top_repos: Option<usize>,
    /// Event types to enable (comma-separated): releases, merged_prs, new_repos,
    /// first_time_contributors, closed_milestones, pushes, comments, ci_runs
    #[arg(long, value_delimiter = ',')]
    events: Option<Vec<String>>,
    /// Replace the bot login list (comma-separated).
    #[arg(long, value_delimiter = ',')]
    bot_logins: Option<Vec<String>>,
    /// Replace the title patterns (regexes; separated by ';' since regexes may contain commas).
    #[arg(long, value_delimiter = ';')]
    title_patterns: Option<Vec<String>>,
    /// Replace the blocking labels (comma-separated).
    #[arg(long, value_delimiter = ',')]
    labels: Option<Vec<String>>,
    /// Add excluded repos (comma-separated).
    #[arg(long, value_delimiter = ',')]
    exclude_repos: Vec<String>,
    /// Site to discover the blog feed from.
    #[arg(long)]
    blog_site: Option<String>,
    /// Use this feed URL (still test-fetched).
    #[arg(long, conflicts_with = "no_blog")]
    blog_url: Option<String>,
    #[arg(long)]
    no_blog: bool,
    /// Non-interactive: accept defaults for everything not given by flags.
    #[arg(long, short = 'y')]
    yes: bool,
    #[arg(long, default_value_t = 7)]
    preview_days: u32,
    #[arg(long)]
    no_preview: bool,
    #[arg(long)]
    show_dropped: bool,
    /// Where to look for local clones of the chosen repos (default ~/src).
    #[arg(long)]
    src_dir: Option<PathBuf>,
    /// Do not look for local clones.
    #[arg(long)]
    no_local: bool,
}

fn main() {
    let json_args = std::env::args().any(|a| a == "--json-progress" || a == "--json");
    let cli = match Cli::try_parse() {
        Ok(c) => c,
        Err(e) => {
            use clap::error::ErrorKind;
            if matches!(e.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion) {
                let _ = e.print();
                std::process::exit(exit::OK);
            }
            if json_args {
                progress::init(true);
                // The lines up to "Usage:" (the missing argument names follow the first, W-9).
                let msg = e.to_string();
                let text = msg
                    .lines()
                    .map(str::trim)
                    .take_while(|l| !l.starts_with("Usage:"))
                    .filter(|l| !l.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                progress::fail("usage", text.trim_start_matches("error: "), exit::USAGE);
            }
            let _ = e.print();
            std::process::exit(exit::USAGE);
        }
    };
    progress::init(cli.cmd.json_progress());
    if let Err(e) = run(cli) {
        if e.is::<radio_writer::merges::UnknownCommit>() {
            progress::fail("not_found", &format!("{e:#}"), exit::NOT_FOUND);
        }
        progress::fail("error", &format!("{e:#}"), exit::ERROR);
    }
}

impl Cmd {
    /// Whether this run speaks the JSON-lines protocol on stdout.
    fn json_progress(&self) -> bool {
        match self {
            Cmd::Intro { words, .. }
            | Cmd::Routine { words, .. }
            | Cmd::Retro { words, .. }
            | Cmd::GitNews { words, .. } => words.json_progress,
            Cmd::Polish(f) => f.json_progress,
            Cmd::Sources(f) => f.json,
            Cmd::Inbox { cmd } => cmd.json(),
            Cmd::Regenerate(f) => f.words.json_progress,
            Cmd::Kinds { .. } => true,
            Cmd::Measure { json, .. } => *json,
            _ => false,
        }
    }

    /// Generating commands: SIGTERM / SIGINT cancel them (claude's group is killed, nothing is
    /// written, exit 2).
    fn generates(&self) -> bool {
        matches!(
            self,
            Cmd::Intro { .. }
                | Cmd::Routine { .. }
                | Cmd::Retro { .. }
                | Cmd::GitNews { .. }
                | Cmd::Polish(_)
                | Cmd::Sources(_)
                | Cmd::Regenerate(_)
        )
    }
}

/// Human summary of written scripts (stderr), their paths on stdout (plain mode), or the
/// `done` line (JSON mode).
fn report(made: &[news::Made], mut extra: serde_json::Value) {
    for m in made {
        eprintln!("written ({}): {}", words_label(m), m.path.display());
        if let Some(t) = &m.title {
            eprintln!("  title: {t}");
        }
        if !progress::json() {
            println!("{}", m.path.display());
        }
    }
    let first = made.first();
    let mut v = serde_json::json!({
        "script": first.map(|m| m.path.display().to_string()),
        "id": first.map(|m| m.id.clone()),
        "title": first.and_then(|m| m.title.clone()),
        "origin": first.map(|m| m.origin),
        "fallback_reason": first.and_then(|m| m.fallback_reason.clone()),
        "scripts": made,
    });
    if let (Some(o), Some(x)) = (v.as_object_mut(), extra.as_object_mut()) {
        o.append(x);
    }
    progress::done(v);
}

fn words_label(m: &news::Made) -> String {
    match &m.fallback_reason {
        None => format!("words by {}", m.origin),
        Some(r) => format!("TEMPLATE words: {r}"),
    }
}

fn run(cli: Cli) -> Result<()> {
    let home = cli.home.clone().unwrap_or_else(paths::default_radio_home);
    if cli.cmd.generates() {
        progress::install_signals().context("install signal handler")?;
    }
    match cli.cmd {
        Cmd::People {
            repo,
            since,
            since_commit,
            offline,
        } => {
            let s = radio_writer::settings::load(&home);
            let namer = radio_writer::people::Namer::new(s.people.clone(), !offline);
            let now = Utc::now();
            let r = radio_writer::gitlog::Repo::open(&repo)?;
            let events = match since_commit {
                Some(c) => r.merges_since_commit(&c, now)?,
                None => r.events(radio_writer::gitlog::parse_since(&since, now)?, now)?,
            };
            for e in &events {
                let names = namer.names(e);
                println!(
                    "{:<44} {}",
                    radio_writer::speak::headline(e),
                    if names.is_empty() {
                        "(nobody to name)".to_string()
                    } else {
                        names.join(", ")
                    }
                );
            }
            let crew = namer.crew(&events);
            println!("roundup crew: {}", radio_writer::people::crew_phrase(&crew));
        }
        Cmd::Kinds { .. } => {
            let s = radio_writer::settings::load(&home);
            progress::init(true);
            progress::done(radio_writer::desk::kinds(&s));
        }
        Cmd::Measure {
            text_file,
            text,
            target_seconds,
            constants,
            json,
        } => {
            let v = if constants {
                radio_writer::desk::constants()
            } else {
                let t = match (text, text_file) {
                    (Some(t), _) => t,
                    (None, Some(p)) => read_text(&p)?,
                    (None, None) => {
                        anyhow::bail!("measure: give --text-file PATH|-, --text or --constants")
                    }
                };
                radio_writer::desk::measure(&t, target_seconds)
            };
            if json {
                progress::done(v);
            } else if constants {
                println!("{v}");
            } else {
                println!(
                    "{} words, ~{} s at {} words/s{}",
                    v["words"],
                    v["seconds"],
                    v["words_per_second"],
                    match v.get("over_by").and_then(|o| o.as_f64()) {
                        Some(o) if o > 0.0 => format!(", {o} s over the target"),
                        Some(_) => ", fits the target".into(),
                        None => String::new(),
                    }
                );
            }
        }
        Cmd::Intro {
            out_dir,
            offline,
            words,
        } => {
            progress::stage("collect", "intro: no sources");
            let (g, _) = words.words_gen(&home, offline, false, &out_dir);
            let (s, by) = news::intro(&g, Utc::now());
            let m = news::write_fresh(&out_dir, &home, s, by.origin, by.fallback)?;
            report(&[m], serde_json::json!({}));
        }
        Cmd::Routine {
            which,
            out_dir,
            offline,
            now,
            weather_fixtures,
            window_hours,
            words,
        } => {
            use radio_writer::routine::{self, Routine};
            use radio_writer::weather;
            let now = parse_now(now.as_deref())?;
            let (g, settings) = words.words_gen(&home, offline, false, &out_dir);
            let (s, by) = if which == Routine::Weather {
                progress::stage(
                    "collect",
                    "the weather in the repos (CI, pull requests, commits)",
                );
                let wc = radio_writer::cfgfile::load_or_exit(&home)?;
                let mut entries = wc.repos.clone();
                if entries.is_empty() {
                    let cwd = std::env::current_dir()?;
                    match gitlog::Repo::open(&cwd) {
                        Ok(r) => entries.push(weather::entry_for_dir(&r.path)),
                        Err(_) => progress::fail(
                            "not_found",
                            &format!(
                                "no repos for the weather: add [[writer.repos]] to {} (or run in a git repo); nothing written",
                                radio_writer::cfgfile::path(&home).display()
                            ),
                            exit::NOT_FOUND,
                        ),
                    }
                }
                let hours = window_hours.unwrap_or(settings.weather_window_hours).max(1);
                let from = now - Duration::hours(hours as i64);
                let fx = weather_fixtures.map(weather::FixtureCi);
                let ci: Option<&dyn weather::CiSource> = match &fx {
                    Some(f) => Some(f),
                    None if weather::gh_available() => Some(&weather::GhCi),
                    None => None,
                };
                let ws = weather::gather(&entries, ci, from, now);
                progress::check_cancel();
                eprintln!("the weather in the repos, last {hours} h:");
                for w in &ws {
                    eprintln!("  {:<18} {}", w.name, w.facts());
                    for n in &w.notes {
                        eprintln!("  {:<18}   ({n})", "");
                    }
                }
                weather::script(&g, &ws, hours, from, now)
            } else {
                progress::stage("collect", &format!("routine {}: the clock", which.as_str()));
                routine::routine(&g, which, now)
            };
            let m = news::write_fresh(&out_dir, &home, s, by.origin, by.fallback)?;
            report(&[m], serde_json::json!({}));
        }
        Cmd::Retro {
            period,
            repo,
            now,
            out_dir,
            offline,
            words,
        } => {
            let now = parse_now(now.as_deref())?;
            let (g, _) = words.words_gen(&home, offline, false, &out_dir);
            progress::stage("collect", &format!("git history of {}", repo.display()));
            let (s, by, sum) = radio_writer::retro::retro(&g, &repo, period, now)?;
            let c = s.covers.as_ref().map(|c| (c.from.as_str(), c.to.as_str()));
            eprintln!(
                "retro {} ({} .. {}) from {}: {}; people: {}",
                s.covers
                    .as_ref()
                    .map(|c| c.label.as_str())
                    .unwrap_or(period.label()),
                c.map(|c| c.0).unwrap_or("?"),
                c.map(|c| c.1).unwrap_or("?"),
                repo.display(),
                if sum.is_quiet() {
                    "a quiet period".into()
                } else {
                    sum.counts_phrase()
                },
                if sum.people.is_empty() {
                    "none".into()
                } else {
                    sum.people.join(", ")
                }
            );
            let phrase = match g.phrase_for(&s.id) {
                Some(pk) => format!("{} phrase", pk.lang.code()),
                None => "no phrase".into(),
            };
            eprintln!("  ({phrase})");
            let m = news::write_fresh(&out_dir, &home, s, by.origin, by.fallback)?;
            report(&[m], serde_json::json!({}));
        }
        Cmd::Sources(f) => desk_cmds::sources(&home, f)?,
        Cmd::Inbox { cmd } => desk_cmds::inbox(&home, cmd)?,
        Cmd::Regenerate(f) => desk_cmds::regenerate(&home, f)?,
        Cmd::GitNews {
            out_dir,
            offline,
            words,
            from,
            ..
        } if !from.from.is_empty() => {
            desk_cmds::git_news_from(&home, out_dir, offline, words, from)?
        }
        Cmd::GitNews {
            repo,
            since_commit: Some(sha),
            air_asap,
            out_dir,
            offline,
            words,
            from,
            ..
        } => {
            let now = parse_now(from.now.as_deref())?;
            let (g, _) = words.words_gen(&home, offline, true, &out_dir);
            progress::stage("collect", &format!("merges and tags since {sha}"));
            // The repos of config.toml (their local paths), then --repo.
            let mut candidates: Vec<PathBuf> = match radio_writer::cfgfile::load(&home) {
                Ok(l) => l.cfg.repos.iter().flat_map(|r| r.local_paths()).collect(),
                Err(e) => {
                    eprintln!("config.toml not read ({e}); using --repo only");
                    vec![]
                }
            };
            candidates.push(repo.clone());
            let found = radio_writer::merges::find(&candidates, &sha, now)?;
            let rep = radio_writer::merges::write(&g, &found, air_asap, &home, &out_dir, now)?;
            let repos: Vec<String> = found
                .repos
                .iter()
                .map(|p| p.display().to_string())
                .collect();
            eprintln!(
                "merge news since {sha} in {}: {} item(s), {} new, {} already announced",
                repos.join(", "),
                found.events.len(),
                rep.fresh.len(),
                rep.skipped.len()
            );
            for e in &found.events {
                let mark = if rep.skipped.iter().any(|s| s.id == e.id) {
                    "  (already announced)"
                } else {
                    ""
                };
                eprintln!("  {:<6} {}{mark}", e.kind.as_str(), e.title);
            }
            if rep.written.is_empty() {
                eprintln!("  nothing new to announce: no script written");
            }
            let made: Vec<news::Made> = rep
                .written
                .iter()
                .map(|(p, origin, why)| made_from_file(p, *origin, why.clone()))
                .collect();
            report(
                &made,
                serde_json::json!({"air_asap": air_asap, "skipped": rep.skipped.len()}),
            );
        }
        Cmd::Polish(f) => polish_cmd(&home, f)?,
        Cmd::LlmServe { idle_secs } => {
            radio_writer::llm::local::serve(std::time::Duration::from_secs(idle_secs))?
        }
        Cmd::Eval {
            backends,
            seeds,
            only,
            report,
            timeout_secs,
        } => eval_cmd(&backends, seeds, only, &report, timeout_secs)?,
        Cmd::GitNews {
            repo,
            since,
            max,
            min_score,
            out_dir,
            offline,
            words,
            from,
            ..
        } => {
            let now = parse_now(from.now.as_deref())?;
            let (g, settings) = words.words_gen(&home, offline, true, &out_dir);
            let since = since.unwrap_or_else(|| format!("{}d", settings.since_days));
            let min_score = min_score.unwrap_or(settings.min_score);
            let since_ts = gitlog::parse_since(&since, now)?;
            progress::stage(
                "collect",
                &format!("git history of {} since {since}", repo.display()),
            );
            let (events, scripts) = news::git_news(&g, &repo, since_ts, max, min_score, now)?;
            progress::check_cancel();
            eprintln!(
                "git news from {} since {since} ({} events, min score {min_score}):",
                repo.display(),
                events.len()
            );
            let mut shown = 0;
            for e in &events {
                let mark = if e.score >= min_score && shown < max {
                    shown += 1;
                    "->"
                } else {
                    "  "
                };
                eprintln!(
                    " {mark} [{:>3}] {:<8} {:>4}h  {}",
                    e.score,
                    e.kind.as_str(),
                    (now - e.ts).num_hours(),
                    e.title
                );
            }
            if scripts.is_empty() {
                eprintln!(
                    "  nothing newsworthy in this window: no script written (try --since 30d)"
                );
            }
            let mut made = vec![];
            for (s, origin, why) in scripts {
                let phrase = match g.phrase_for(&s.id) {
                    Some(pk) => format!("{} phrase", pk.lang.code()),
                    None => "no phrase".into(),
                };
                eprintln!("  {}: {phrase}", s.id);
                made.push(news::write_fresh(&out_dir, &home, s, origin, why)?);
            }
            report(
                &made,
                serde_json::json!({"events": events.len(), "since": since, "min_score": min_score}),
            );
        }
        Cmd::Watch {
            repos,
            interval,
            offline,
        } => {
            let stop = Arc::new(AtomicBool::new(false));
            for sig in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
                signal_hook::flag::register(sig, stop.clone()).context("install signal handler")?;
            }
            let start_repo = std::env::current_dir()
                .ok()
                .and_then(|d| gitlog::Repo::open(&d).ok())
                .map(|r| r.path);
            watch::run(
                WatchArgs {
                    home,
                    repos,
                    interval,
                    offline,
                    start_repo,
                },
                stop,
            )?;
        }
        Cmd::Calendar(a) => radio_writer::calendar::cli::calendar_cmd(&home, a)?,
        Cmd::Reminder(a) => radio_writer::calendar::cli::reminder_cmd(&home, a)?,
        Cmd::Status => {
            let p = radio_writer::status::status_path(&home);
            let v: serde_json::Value = serde_json::from_str(
                &std::fs::read_to_string(&p).with_context(|| format!("read {}", p.display()))?,
            )?;
            let age = radio_writer::util::parse_ts(v.get("updated_at"))
                .map(|t| (Utc::now() - t).num_seconds())
                .unwrap_or(-1);
            let stale = if age > 90 { " STALE" } else { "" };
            println!(
                "{:<8} {} (updated {age} s ago{stale})",
                v["state"].as_str().unwrap_or("?"),
                v["message"].as_str().unwrap_or("")
            );
        }
        Cmd::Config => {
            let p = radio_writer::cfgfile::path(&home);
            match radio_writer::cfgfile::load(&home) {
                Ok(l) => {
                    if let Some(m) = &l.migrated {
                        println!("{m}");
                    }
                    println!("{}: ok", p.display());
                    for w in &l.warnings {
                        println!("  warning: {w}");
                    }
                    let c = &l.cfg;
                    println!("repos ({}):", c.repos.len());
                    for r in &c.repos {
                        println!(
                            "  {:<28} {}",
                            r.github
                                .clone()
                                .unwrap_or_else(|| format!("({})", r.name())),
                            r.gives()
                        );
                        for raw in &r.paths {
                            println!("    paths: {raw}");
                        }
                        for lp in r.local_paths() {
                            let git = gitlog::Repo::open(&lp).is_ok();
                            let origin = radio_writer::cfgfile::origin_of(&lp)
                                .map(|o| format!(", origin {o}"))
                                .unwrap_or_default();
                            println!(
                                "      {} {}{origin}",
                                if git { "git" } else { "NOT A GIT REPO" },
                                radio_writer::cfgfile::tilde(&lp)
                            );
                        }
                    }
                    let gh = c.collectors();
                    println!(
                        "sources: orgs [{}], blog {}",
                        gh.github.orgs.join(", "),
                        if gh.blog.enabled { "on" } else { "off" }
                    );
                    let k = &c.calendar;
                    println!(
                        "calendar reminders {}: calendars matching {:?}, {} min before, next {} h, titles {}",
                        if k.enabled { "on" } else { "off" },
                        k.matches,
                        k.lead_minutes,
                        k.lookahead_hours,
                        if k.read_titles { "read" } else { "not read" }
                    );
                    println!(
                        "weather window {} h, languages {}",
                        c.settings.weather_window_hours,
                        radio_writer::lang::codes(&c.settings.languages)
                    );
                }
                Err(e) => {
                    println!("{e}");
                    std::process::exit(exit::ERROR);
                }
            }
        }
        Cmd::Settings { schema } => {
            if !schema {
                anyhow::bail!("use: radio-writer settings --schema");
            }
            println!(
                "{}",
                serde_json::to_string_pretty(&radio_writer::settings::descriptor())?
            );
        }
        Cmd::Show { files, brief } => {
            for f in files {
                let v: serde_json::Value = serde_json::from_str(
                    &std::fs::read_to_string(&f)
                        .with_context(|| format!("read {}", f.display()))?,
                )?;
                if brief {
                    let text = radio_writer::util::one_line(v["text"].as_str().unwrap_or(""));
                    println!(
                        "{}\n    title: {}\n    text:  {}",
                        v["id"].as_str().unwrap_or("?"),
                        v["title"].as_str().unwrap_or("(none)"),
                        text.chars().take(60).collect::<String>()
                    );
                    continue;
                }
                let title = v["title"]
                    .as_str()
                    .map(|t| format!("title: {t}\n"))
                    .unwrap_or_default();
                println!(
                    "--- {} ({}, ~{} s) ---\n{title}{}\n",
                    v["id"].as_str().unwrap_or("?"),
                    v["kind"].as_str().unwrap_or("?"),
                    v["target_seconds"],
                    v["text"].as_str().unwrap_or("")
                );
            }
        }
        Cmd::Setup(f) => {
            let args = SetupArgs {
                orgs: f.orgs,
                repos: f.repos,
                top_repos: f.top_repos,
                events: f.events,
                bot_logins: f.bot_logins,
                title_patterns: f
                    .title_patterns
                    .map(|v| v.into_iter().filter(|s| !s.is_empty()).collect()),
                labels: f.labels,
                exclude_repos: f.exclude_repos,
                blog_site: f.blog_site,
                blog_url: f.blog_url,
                no_blog: f.no_blog,
                yes: f.yes,
                preview_days: f.preview_days,
                no_preview: f.no_preview,
                show_dropped: f.show_dropped,
                src_dir: if f.no_local {
                    None
                } else {
                    Some(
                        f.src_dir
                            .unwrap_or_else(|| radio_writer::settings::expand_home("~/src")),
                    )
                },
            };
            setup::run(&home, &args)?;
        }
        Cmd::Collect { once, days } => {
            let cfg = collectors(&home)?;
            let store = Store::open(&paths::db_path(&home))?;
            loop {
                collect_once(&cfg, &store, days)?;
                if once {
                    break;
                }
                let mins = cfg.collect.interval_minutes.max(1);
                println!("next collect in {mins} min (Ctrl-C to stop)");
                std::thread::sleep(std::time::Duration::from_secs(mins as u64 * 60));
            }
        }
        Cmd::Preview {
            days,
            from_db,
            fixtures,
            show_dropped,
            all,
            links,
            verbose,
            json,
        } => {
            let (cfg, now, ev, warnings) = if let Some(dir) = fixtures {
                let fx = Fixture::load(&dir)?;
                let now = fx.recorded_at;
                let got = fx.collect(&fx.cfg, now - Duration::days(days as i64));
                let ev = evaluate(got.events, &fx.cfg, now)?;
                (fx.cfg, now, ev, got.warnings)
            } else {
                let cfg = collectors(&home)?;
                let now = Utc::now();
                if from_db {
                    let store = Store::open(&paths::db_path(&home))?;
                    let rows = store.since(now - Duration::days(days as i64))?;
                    let ev = evaluate(rows.into_iter().map(|r| r.event).collect(), &cfg, now)?;
                    (cfg, now, ev, vec![])
                } else {
                    let (ev, w) = preview::live(&cfg, days, now)?;
                    (cfg, now, ev, w)
                }
            };
            if json {
                let dropped: Vec<_> = ev
                    .dropped
                    .iter()
                    .map(|(e, why)| serde_json::json!({"event": e, "drop_reason": why}))
                    .collect();
                let out = serde_json::json!({"now": now, "days": days, "kept": ev.kept, "dropped": dropped, "warnings": warnings});
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                let opts = preview::Opts {
                    all,
                    show_dropped,
                    links,
                    verbose,
                    ..preview::Opts::for_stdout()
                };
                print!(
                    "{}",
                    preview::report(&cfg, days, now, &ev, &warnings, &opts)
                );
            }
        }
        Cmd::DumpFixtures {
            out,
            days,
            repos,
            orgs,
            per_page,
            blog_items,
        } => {
            let mut cfg = radio_writer::cfgfile::load_or_exit(&home)?.collectors();
            if !repos.is_empty() {
                cfg.github.repos = repos;
            }
            if !orgs.is_empty() {
                cfg.github.orgs = orgs;
            }
            if cfg.github.repos.is_empty() {
                anyhow::bail!("no repos: run setup first or pass --repo owner/name");
            }
            if cfg.blog.enabled && cfg.blog.feed_url.is_empty() {
                cfg.blog.feed_url = radio_writer::blog::discover(&cfg.blog.site)?[0].url.clone();
            }
            cfg.github.per_page = per_page;
            cfg.github.max_pages = 1;
            let now = Utc::now();
            let rep = fixtures::dump(&GhCli, &http_feed, cfg, &out, days, blog_items, now)?;
            for w in &rep.warnings {
                println!("warning: {w}");
            }
            for p in &rep.skipped_private {
                println!("skipped private repo {p} (never dumped)");
            }
            println!(
                "dumped {} API responses, {} events, {} KB to {}",
                rep.responses,
                rep.events,
                rep.bytes / 1024,
                out.display()
            );
        }
    }
    Ok(())
}

/// A file's text ("-" = stdin).
fn read_text(p: &std::path::Path) -> Result<String> {
    if p.as_os_str() == "-" {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?;
        Ok(s)
    } else {
        std::fs::read_to_string(p).with_context(|| format!("read {}", p.display()))
    }
}

/// [`news::Made`] for a script already written (the merge news path).
fn made_from_file(p: &std::path::Path, origin: news::Origin, why: Option<String>) -> news::Made {
    let v: serde_json::Value = std::fs::read_to_string(p)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let words = v["text"].as_str().unwrap_or("").split_whitespace().count();
    news::Made {
        path: p.to_path_buf(),
        id: v["id"].as_str().unwrap_or("").to_string(),
        kind: v["kind"].as_str().unwrap_or("").to_string(),
        routine: v["routine"].as_str().map(String::from),
        origin: origin.as_str(),
        fallback_reason: if origin == news::Origin::Template {
            why
        } else {
            None
        },
        words,
        seconds: radio_writer::polish::estimate_seconds(v["text"].as_str().unwrap_or("")),
        target_seconds: v["target_seconds"].as_f64().unwrap_or(0.0),
        title: v["title"].as_str().map(String::from),
    }
}

fn polish_cmd(home: &std::path::Path, f: PolishFlags) -> Result<()> {
    use radio_writer::polish::{self, PolishError, Request};
    progress::stage("collect", "the draft");
    let script: Option<serde_json::Value> = match &f.json_in {
        Some(p) => Some(
            serde_json::from_str(
                &std::fs::read_to_string(p).with_context(|| format!("read {}", p.display()))?,
            )
            .with_context(|| format!("{} is not a script JSON", p.display()))?,
        ),
        None => None,
    };
    let field = |k: &str| {
        script
            .as_ref()
            .and_then(|s| s[k].as_str())
            .map(String::from)
    };
    let draft = match (&f.text, &f.text_file, &script) {
        (Some(t), _, _) => t.clone(),
        (_, Some(p), _) => read_text(p)?,
        _ => field("text").context("the script has no \"text\"")?,
    };
    if draft.trim().is_empty() {
        anyhow::bail!("the draft is empty");
    }
    let kind = f
        .kind
        .or_else(|| field("kind"))
        .unwrap_or_else(|| "news".into());
    let routine = f.routine.or_else(|| field("routine"));
    let target = f
        .target_seconds
        .or_else(|| script.as_ref().and_then(|s| s["target_seconds"].as_f64()))
        .unwrap_or_else(|| polish::default_target(&kind, routine.as_deref()))
        .clamp(3.0, 180.0);
    let settings = radio_writer::settings::load(home);
    let fail = |e: PolishError| -> ! {
        let code = match &e {
            PolishError::NoClaude(_) => "no_claude",
            PolishError::Claude(c) if c.rate_limited() => "rate_limited",
            PolishError::Claude(_) => "claude_error",
            PolishError::Malformed(_) => "malformed",
        };
        progress::fail(code, &e.to_string(), e.exit_code())
    };
    if let Some(why) = settings.template_reason() {
        fail(PolishError::NoClaude(format!(
            "{why} in {}",
            radio_writer::cfgfile::path(home).display()
        )));
    }
    let languages = match &f.language {
        Some(l) => radio_writer::lang::parse_languages(l).0,
        None => settings.languages.clone(),
    };
    let written_at = field("created_at")
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(&t).ok())
        .map(|t| t.with_timezone(&chrono::Utc));
    let req = Request {
        kind,
        routine,
        draft,
        instruction: f.instruction,
        target_seconds: target,
        languages,
        clock: radio_writer::when::Clock::local(chrono::Utc::now(), settings.relative_hours),
        written_at,
        recent: radio_writer::watch::recent_aired(home, radio_writer::watch::RECENT_AIRED),
    };
    let cancel = progress::cancel_flag();
    let r = polish::polish(&settings.llms(), &req, Some(&cancel));
    progress::check_cancel();
    match r {
        Ok(p) => {
            if progress::json() {
                let mut v = serde_json::to_value(&p)?;
                v["origin"] = serde_json::json!(p.origin);
                v["target_seconds"] = serde_json::json!(target);
                progress::done(v);
            } else {
                println!("{}", serde_json::to_string(&p)?);
            }
            Ok(())
        }
        Err(e) => fail(e),
    }
}

/// The GitHub / blog collectors' config from config.toml ([writer.sources] + [[writer.repos]]).
fn collectors(home: &std::path::Path) -> Result<Config> {
    let c = radio_writer::cfgfile::load_or_exit(home)?.collectors();
    if c.github.repos.is_empty() && c.github.orgs.is_empty() {
        anyhow::bail!(
            "no GitHub repos or orgs in {}: run `radio-writer setup` first",
            radio_writer::cfgfile::path(home).display()
        );
    }
    Ok(c)
}

fn parse_now(s: Option<&str>) -> Result<chrono::DateTime<Utc>> {
    match s {
        None => Ok(Utc::now()),
        Some(t) => Ok(chrono::DateTime::parse_from_rfc3339(t)
            .with_context(|| format!("--now {t}: want RFC 3339, e.g. 2026-12-18T17:30:00Z"))?
            .with_timezone(&Utc)),
    }
}

const WATERMARK: &str = "last_collect_at";

fn collect_once(cfg: &Config, store: &Store, days: Option<u32>) -> Result<()> {
    let now = Utc::now();
    let since = match (days, store.get_meta(WATERMARK)?) {
        (Some(d), _) => now - Duration::days(d as i64),
        // Overlap one hour: late-arriving events; dedupe makes it free.
        (None, Some(ts)) => {
            chrono::DateTime::parse_from_rfc3339(&ts)
                .context("bad watermark")?
                .with_timezone(&Utc)
                - Duration::hours(1)
        }
        (None, None) => now - Duration::days(cfg.collect.lookback_days as i64),
    };
    let blog_since = since.min(now - Duration::days(cfg.collect.lookback_days.max(1) as i64));
    let got = collect_all(&GhCli, &http_feed, cfg, since, blog_since);
    for w in &got.warnings {
        println!("warning: {w}");
    }
    let fetched = got.events.len();
    let ev = evaluate(got.events, cfg, now)?;
    let st = store_all(store, &ev, now)?;
    store.set_meta(WATERMARK, &now.to_rfc3339())?;
    println!(
        "collect {}: since {} | fetched {fetched} | new {} | already seen {} | announceable {} | never-announce {} | db total {}",
        now.format("%Y-%m-%d %H:%M:%S UTC"),
        since.format("%Y-%m-%d %H:%M"),
        st.new,
        st.duplicate,
        ev.kept.len(),
        ev.dropped.len(),
        store.count()?
    );
    Ok(())
}

/// `radio-writer eval`: run the plan, write the report and every run as JSON, print the summary.
fn eval_cmd(
    backends: &str,
    seeds: u32,
    only: Option<String>,
    report: &std::path::Path,
    timeout_secs: u64,
) -> Result<()> {
    use radio_writer::eval;
    let backends = backends
        .split(',')
        .filter(|s| !s.trim().is_empty())
        .map(eval::Under::parse)
        .collect::<Result<Vec<_>>>()?;
    let plan = eval::Plan {
        backends,
        seeds: seeds.max(1),
        only,
        cfg: radio_writer::llm::LlmCfg {
            timeout_secs,
            ..Default::default()
        },
    };
    let started = Utc::now();
    let t = std::time::Instant::now();
    let runs = eval::run(&plan, &|r, n, total| {
        eprintln!(
            "[{n:>3}/{total}] {:<16} {:<26} seed {} {:>5.1} s  {}{}",
            r.backend,
            r.case,
            r.seed,
            r.secs,
            if r.pass { "pass" } else { "FAIL " },
            if r.pass {
                String::new()
            } else {
                format!(
                    "{}{}",
                    r.checks.failed().join(","),
                    r.why
                        .as_deref()
                        .map(|w| format!(" ({})", radio_writer::util::truncate(w, 90)))
                        .unwrap_or_default()
                )
            }
        );
    })?;
    let writer_peak = radio_writer::llm::local::peak_mb();
    let md = eval::report(&runs, &plan, writer_peak, started);
    if let Some(d) = report.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d).with_context(|| format!("create {}", d.display()))?;
    }
    std::fs::write(report, &md).with_context(|| format!("write {}", report.display()))?;
    let json = report.with_extension("json");
    std::fs::write(&json, serde_json::to_string_pretty(&runs)?)?;
    let sums = eval::summarize(&runs, &plan.backends);
    let claude = sums.iter().find(|s| s.backend == "claude");
    println!("{}", eval::table(&sums, writer_peak));
    for s in sums.iter().filter(|s| s.backend != "claude") {
        let (ok, why) = eval::verdict(s, claude);
        println!(
            "{}: {} ({})",
            s.backend,
            if ok { "PASS" } else { "FAIL" },
            why.join("; ")
        );
    }
    println!(
        "{} runs in {:.0} s; report {}; runs {}",
        runs.len(),
        t.elapsed().as_secs_f64(),
        report.display(),
        json.display()
    );
    Ok(())
}
