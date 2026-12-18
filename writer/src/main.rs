use anyhow::{Context, Result};
use chrono::{Duration, Utc};
use clap::{Args, Parser, Subcommand};
use radio_writer::collect::{collect_all, evaluate, http_feed, store_all};
use radio_writer::config::Config;
use radio_writer::fixtures::{self, Fixture};
use radio_writer::gh::GhCli;
use radio_writer::setup::{self, SetupArgs};
use radio_writer::store::Store;
use radio_writer::watch::{self, WatchArgs};
use radio_writer::{gitlog, news, paths, preview};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// Samurai Radio writer: turns local git history into 1930s radio news scripts.
#[derive(Parser)]
#[command(name = "radio-writer", version)]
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
        /// Look back: 7d, 24h, 2w or a date (YYYY-MM-DD).
        #[arg(long, default_value = "7d")]
        since: String,
        /// How many stories to write.
        #[arg(long, default_value_t = 1)]
        max: usize,
        /// The merges (first-parent, default branch) and tags after this commit, in every repo
        /// of config.toml [[writer.repos]] (paths) and --repo that has it: one news script per
        /// item, one roundup for more than 3. Already announced items are skipped (re-running
        /// writes nothing new). Unknown commit: exit 2.
        #[arg(long, value_name = "SHA", conflicts_with_all = ["since", "max"])]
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
    },
    /// Polish a hand-written jingle draft with Claude in the station's 1930s announcer style
    /// (keeps every fact, name, number and link; fits the length). Prints JSON
    /// {"text", "notes", "seconds"}; writes nothing. No Claude: exit 4; a malformed reply: exit 5.
    Polish(PolishFlags),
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
    Show { files: Vec<PathBuf> },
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
    /// Record a sanitized real sample (public repos only) to tests/data for offline replay.
    DumpFixtures {
        #[arg(long, default_value = "tests/data")]
        out: PathBuf,
        #[arg(long, default_value_t = 14)]
        days: u32,
        /// Repos to record (default: repos from writer.toml). Repeatable or comma-separated.
        #[arg(long = "repo", value_delimiter = ',')]
        repos: Vec<String>,
        /// Org for new-repo events (default: orgs from writer.toml).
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

/// Team languages for the one-shot commands (default: the `languages` and `phrase_chance`
/// settings in $RADIO_HOME/config/writer.toml, else ru,es and 0.25).
#[derive(Args)]
struct WordsFlags {
    /// Comma separated language codes (ru, es); "" = English only.
    #[arg(long)]
    languages: Option<String>,
    /// Chance (0-1) that a news script ends with a phrase in a team language.
    #[arg(long)]
    phrase_chance: Option<f64>,
}

impl WordsFlags {
    fn words_gen(&self, home: &std::path::Path, offline: bool) -> news::Gen {
        let s = radio_writer::settings::load(home);
        let languages = match &self.languages {
            Some(l) => {
                let (v, unknown) = radio_writer::lang::parse_languages(l);
                if !unknown.is_empty() {
                    eprintln!("ignored unknown language code(s): {}", unknown.join(", "));
                }
                v
            }
            None => s.languages,
        };
        news::Gen {
            offline,
            languages,
            phrase_chance: self
                .phrase_chance
                .unwrap_or(s.phrase_chance)
                .clamp(0.0, 1.0),
            breaking_score: s.breaking_score,
            relative_hours: s.relative_hours,
            ..Default::default()
        }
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
    if let Err(e) = run() {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let home = cli.home.clone().unwrap_or_else(paths::default_radio_home);
    match cli.cmd {
        Cmd::Intro {
            out_dir,
            offline,
            words,
        } => {
            let (s, origin) = news::intro(&words.words_gen(&home, offline), Utc::now());
            let p = news::write_script(&out_dir, &s)?;
            eprintln!("intro written ({})", origin_str(origin));
            println!("{}", p.display());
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
            let g = words.words_gen(&home, offline);
            let (s, origin) = if which == Routine::Weather {
                let wc = radio_writer::cfgfile::load_or_exit(&home)?;
                let mut entries = wc.repos.clone();
                if entries.is_empty() {
                    let cwd = std::env::current_dir()?;
                    match gitlog::Repo::open(&cwd) {
                        Ok(r) => entries.push(weather::entry_for_dir(&r.path)),
                        Err(_) => {
                            eprintln!(
                                "no repos for the weather: add [[writer.repos]] to {} (or run in a git repo); nothing written",
                                radio_writer::cfgfile::path(&home).display()
                            );
                            std::process::exit(3);
                        }
                    }
                }
                let hours = window_hours
                    .unwrap_or(wc.settings.weather_window_hours)
                    .max(1);
                let from = now - Duration::hours(hours as i64);
                let fx = weather_fixtures.map(weather::FixtureCi);
                let ci: Option<&dyn weather::CiSource> = match &fx {
                    Some(f) => Some(f),
                    None if weather::gh_available() => Some(&weather::GhCi),
                    None => None,
                };
                let ws = weather::gather(&entries, ci, from, now);
                eprintln!("the weather in the repos, last {hours} h:");
                for w in &ws {
                    eprintln!("  {:<18} {}", w.name, w.facts());
                    for n in &w.notes {
                        eprintln!("  {:<18}   ({n})", "");
                    }
                }
                weather::script(&g, &ws, hours, from, now)
            } else {
                routine::routine(&g, which, now)
            };
            let p = news::write_script(&out_dir, &s)?;
            eprintln!(
                "routine {} written ({})",
                s.routine.as_deref().unwrap_or("?"),
                origin_str(origin)
            );
            println!("{}", p.display());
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
            let g = words.words_gen(&home, offline);
            let (s, origin, sum) = radio_writer::retro::retro(&g, &repo, period, now)?;
            let p = news::write_script(&out_dir, &s)?;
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
                Some(pk) => format!(", {} phrase", pk.lang.code()),
                None => ", no phrase".into(),
            };
            eprintln!("written ({}{phrase}): {}", origin_str(origin), p.display());
            println!("{}", p.display());
        }
        Cmd::GitNews {
            repo,
            since_commit: Some(sha),
            air_asap,
            out_dir,
            offline,
            words,
            ..
        } => {
            let now = Utc::now();
            let g = words.words_gen(&home, offline);
            // The repos of config.toml (their local paths), then --repo.
            let mut candidates: Vec<PathBuf> = match radio_writer::cfgfile::load(&home) {
                Ok(l) => l.cfg.repos.iter().flat_map(|r| r.local_paths()).collect(),
                Err(e) => {
                    eprintln!("config.toml not read ({e}); using --repo only");
                    vec![]
                }
            };
            candidates.push(repo.clone());
            let found = match radio_writer::merges::find(&candidates, &sha, now) {
                Ok(f) => f,
                Err(e) if e.is::<radio_writer::merges::UnknownCommit>() => {
                    eprintln!("error: {e}");
                    std::process::exit(2);
                }
                Err(e) => return Err(e),
            };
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
            for (p, origin) in &rep.written {
                eprintln!(
                    "written ({}{}): {}",
                    origin_str(*origin),
                    if air_asap { ", air asap" } else { "" },
                    p.display()
                );
                println!("{}", p.display());
            }
        }
        Cmd::Polish(f) => polish_cmd(&home, f)?,
        Cmd::GitNews {
            repo,
            since,
            max,
            out_dir,
            offline,
            words,
            ..
        } => {
            let now = Utc::now();
            let since_ts = gitlog::parse_since(&since, now)?;
            let g = words.words_gen(&home, offline);
            let (events, written) = news::git_news(&g, &repo, since_ts, max, &out_dir, now)?;
            eprintln!(
                "git news from {} since {since} ({} events):",
                repo.display(),
                events.len()
            );
            for (i, e) in events.iter().enumerate() {
                let mark = if i < max { "->" } else { "  " };
                eprintln!(
                    " {mark} [{:>3}] {:<8} {}",
                    e.score,
                    e.kind.as_str(),
                    e.title
                );
            }
            if events.is_empty() {
                eprintln!("  nothing happened in this window: no script written (try --since 30d)");
            }
            for (p, origin) in &written {
                let id = p
                    .file_name()
                    .and_then(|f| f.to_str())
                    .unwrap_or("")
                    .trim_end_matches(".script.json");
                let phrase = match g.phrase_for(id) {
                    Some(pk) => format!(", {} phrase", pk.lang.code()),
                    None => ", no phrase".into(),
                };
                eprintln!("written ({}{phrase}): {}", origin_str(*origin), p.display());
                println!("{}", p.display());
            }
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
                    std::process::exit(2);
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
        Cmd::Show { files } => {
            for f in files {
                let v: serde_json::Value = serde_json::from_str(
                    &std::fs::read_to_string(&f)
                        .with_context(|| format!("read {}", f.display()))?,
                )?;
                println!(
                    "--- {} ({}, ~{} s) ---\n{}\n",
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

fn polish_cmd(home: &std::path::Path, f: PolishFlags) -> Result<()> {
    use radio_writer::polish::{self, Request};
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
        (_, Some(p), _) if p.as_os_str() == "-" => {
            let mut s = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?;
            s
        }
        (_, Some(p), _) => {
            std::fs::read_to_string(p).with_context(|| format!("read {}", p.display()))?
        }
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
    let languages = match &f.language {
        Some(l) => radio_writer::lang::parse_languages(l).0,
        None => settings.languages,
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
    };
    match polish::polish(&req) {
        Ok(p) => {
            println!("{}", serde_json::to_string(&p)?);
            Ok(())
        }
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(e.exit_code());
        }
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

fn origin_str(o: news::Origin) -> &'static str {
    match o {
        news::Origin::Claude => "words by claude",
        news::Origin::Template => "template words",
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
