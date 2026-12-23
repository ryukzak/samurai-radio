use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use radio_writer::progress::{self, exit};
use std::path::PathBuf;

mod cmd;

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
    Intro(cmd::routine::IntroFlags),
    /// Write a routine jingle (kind routine): intro, closing, station-id, time-check or weather.
    /// Weather = the weather in the repos of config.toml [[writer.repos]] (CI via `gh`, pull
    /// requests, commits) over the last weather_window_hours; no repos = the current git repo
    /// (exit 3 when there is none).
    Routine(cmd::routine::RoutineFlags),
    /// Look back at today or this week in a local git repo: one script of kind retro (~30 s).
    Retro(cmd::retro::RetroFlags),
    /// Read a local git repo's history and write radio news scripts for the top stories.
    /// With --since-commit: the news about what was merged since that commit (the station's
    /// merge news after a restart).
    GitNews(cmd::git_news::GitNewsFlags),
    /// Polish a hand-written jingle draft with Claude in the station's 1930s announcer style
    /// (keeps every fact, name, number and link; fits the length). Prints JSON
    /// {"text", "notes", "seconds"}; writes nothing. No Claude (or Claude reported an error, e.g. a rate limit): exit 4; a malformed reply: exit 5.
    Polish(cmd::polish::PolishFlags),
    /// W3: the Writer desk's inbox: every item worth a jingle from all config.toml
    /// [[writer.repos]] (local merges and tags from every clone, GitHub merged PRs and releases,
    /// CI on the default branch), scored with the parts, with the user's state and the scripts
    /// and airs that used each one. Cache: $RADIO_HOME/inbox/items.json.
    Sources(cmd::desk::SourcesFlags),
    /// W3: the inbox's seen / archived marks ($RADIO_HOME/inbox/state.json).
    Inbox {
        #[command(subcommand)]
        cmd: cmd::desk::InboxCmd,
    },
    /// W3: a NEW version of a script (fresh id <base>-v<N+1>, "replaces" = the old id) from its
    /// inbox items and text; never overwrites. Names and facts are kept, time words restated.
    Regenerate(cmd::desk::RegenFlags),
    /// S2: fill the day's slots (the program clock in config.toml [schedule], expanded into
    /// $RADIO_HOME/state/slots-YYYY-MM-DD.json) due within lead_minutes: news from the inbox
    /// (skipped with a reason when there is nothing new), the time check, the repo weather (when
    /// it changed), the end-of-day retro. Scripts go to $RADIO_HOME/scripts/slot-<id>.script.json
    /// for the voice. Never touches a locked slot. Exit 3: another plan is running.
    Plan(cmd::plan::PlanFlags),
    /// Programs (the RUNDOWN): named plans for a stretch of the day (presets "2h focus",
    /// "4h half day", "6h", "Workday", or config.toml [[program]]): list them, show one (as a
    /// commented [[program]] table with --toml), start one now or --at HH:MM (meetings from the
    /// calendar become planned silences with a reminder 5 min before and a welcome back after),
    /// stop it, print the day's rundown.
    Program {
        #[command(subcommand)]
        cmd: cmd::program::ProgramCmd,
    },
    /// Long-running git news worker: scans the repos every interval and writes scripts for new
    /// events to $RADIO_HOME/scripts (settings: $RADIO_HOME/config.toml [writer], re-read within
    /// a second of a change).
    Watch(cmd::watch::WatchFlags),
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
    Measure(cmd::desk::MeasureFlags),
    /// T3d: who the news would credit: each git event with its people's spoken names (config
    /// [writer.people] applied), then a roundup's crew. Never prints an email.
    People(cmd::info::PeopleFlags),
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
    Show(cmd::info::ShowFlags),
    /// Six-step wizard that writes [writer.sources] and [[writer.repos]] of $RADIO_HOME/config.toml
    /// (interactive, or --yes with flags); offers the local clones under ~/src of the chosen repos.
    Setup(cmd::collectors::SetupFlags),
    /// Fetch new events into $RADIO_HOME/writer.db (dedupe by id).
    Collect(cmd::collectors::CollectFlags),
    /// Show what would be announced from the last N days, with score and reason.
    Preview(cmd::collectors::PreviewFlags),
    /// L2 (dev tool): the writer's models side by side on ~30 frozen cases (every generator, with
    /// and without ru/es phrases, polish), each run --seeds times, judged by the station's own
    /// checks (sanitize, meta talk, required strings, headline, phrase, lost facts), with latency
    /// and memory. Writes a markdown report and prints the summary. Needs the models
    /// (radio-writer models download) and, for claude, the signed-in CLI. The default backend is untouched.
    Eval(cmd::llm::EvalFlags),
    /// L3: the local writer models in $RADIO_HOME/models/llm: list (size, present, sha256),
    /// `verify [NAME]` (hash now), `download NAME` (pinned revision, size line, refuses to leave
    /// under 12 GB free, resumes, checks sha256 before moving into place).
    Models {
        #[command(subcommand)]
        cmd: Option<cmd::llm::ModelsCmd>,
    },
    /// Where breaking news comes from: the repo you work in now (auto: the clone of
    /// [[writer.repos]] with the newest local git activity in [writer.breaking]
    /// focus_window_minutes), or the pinned one. `focus <path>` pins the repo holding that
    /// folder (--for 2h: until then), `focus --clear` goes back to auto, `focus` alone prints it
    /// and why. Every repo gives regular news; only the focus repo breaks in.
    Focus(cmd::focus::FocusFlags),
    /// L3: is the writer ready: config, words backend, claude CLI, the local model (present,
    /// sha256), the watch worker's status. One line each; exit 1 when something needed is missing.
    Doctor,
    /// (Internal) the local model's process, started by the writer: one JSON request per stdin
    /// line, one JSON answer per stdout line; exits after --idle-secs without a request.
    #[command(hide = true)]
    LlmServe {
        #[arg(long, default_value_t = 300)]
        idle_secs: u64,
        /// Exit at once, when idle, while the Mac has less than this percent of memory free
        /// (0 = never).
        #[arg(long, default_value_t = 0)]
        exit_below_free_pct: u32,
    },
    /// Record a sanitized real sample (public repos only) to tests/data for offline replay.
    DumpFixtures(cmd::collectors::DumpFlags),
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
            Cmd::Intro(f) => f.words.json_progress,
            Cmd::Routine(f) => f.words.json_progress,
            Cmd::Retro(f) => f.words.json_progress,
            Cmd::GitNews(f) => f.words.json_progress,
            Cmd::Polish(f) => f.json_progress,
            Cmd::Sources(f) => f.json,
            Cmd::Inbox { cmd } => cmd.json(),
            Cmd::Regenerate(f) => f.words.json_progress,
            Cmd::Kinds { .. } => true,
            Cmd::Measure(f) => f.json,
            _ => false,
        }
    }

    /// Generating commands: SIGTERM / SIGINT cancel them (claude's group is killed, nothing is
    /// written, exit 2).
    fn generates(&self) -> bool {
        matches!(
            self,
            Cmd::Intro(_)
                | Cmd::Routine(_)
                | Cmd::Retro(_)
                | Cmd::GitNews(_)
                | Cmd::Polish(_)
                | Cmd::Sources(_)
                | Cmd::Regenerate(_)
                | Cmd::Plan(_)
        )
    }
}

/// Dispatch to the command's handler in [`cmd`].
fn run(cli: Cli) -> Result<()> {
    let home = cli
        .home
        .clone()
        .unwrap_or_else(radio_writer::paths::default_radio_home);
    let home = home.as_path();
    // One local model per machine: the writer processes of this home take turns.
    radio_writer::llm::local::set_lock_home(home);
    if cli.cmd.generates() {
        progress::install_signals().context("install signal handler")?;
    }
    match cli.cmd {
        Cmd::Intro(f) => cmd::routine::intro(home, f),
        Cmd::Routine(f) => cmd::routine::routine(home, f),
        Cmd::Retro(f) => cmd::retro::retro(home, f),
        Cmd::GitNews(f) => cmd::git_news::git_news_cmd(home, f),
        Cmd::Polish(f) => cmd::polish::polish_cmd(home, f),
        Cmd::Sources(f) => cmd::desk::sources(home, f),
        Cmd::Inbox { cmd: c } => cmd::desk::inbox(home, c),
        Cmd::Regenerate(f) => cmd::desk::regenerate(home, f),
        Cmd::Kinds { .. } => {
            cmd::desk::kinds(home);
            Ok(())
        }
        Cmd::Measure(f) => cmd::desk::measure(f),
        Cmd::Plan(f) => cmd::plan::plan_cmd(home, f),
        Cmd::Program { cmd: c } => cmd::program::program_cmd(home, c),
        Cmd::Watch(f) => cmd::watch::watch(home, f),
        Cmd::Calendar(a) => radio_writer::calendar::cli::calendar_cmd(home, a),
        Cmd::Reminder(a) => radio_writer::calendar::cli::reminder_cmd(home, a),
        Cmd::People(f) => cmd::info::people(home, f),
        Cmd::Status => cmd::info::status(home),
        Cmd::Config => cmd::info::config(home),
        Cmd::Settings { schema } => cmd::info::settings(schema),
        Cmd::Show(f) => cmd::info::show(f),
        Cmd::Setup(f) => cmd::collectors::setup(home, f),
        Cmd::Collect(f) => cmd::collectors::collect(home, f),
        Cmd::Preview(f) => cmd::collectors::preview(home, f),
        Cmd::DumpFixtures(f) => cmd::collectors::dump_fixtures(home, f),
        Cmd::Eval(f) => cmd::llm::eval_cmd(f),
        Cmd::Models { cmd: c } => cmd::llm::models_cmd(c),
        Cmd::Focus(f) => cmd::focus::focus_cmd(home, f),
        Cmd::Doctor => cmd::llm::doctor(home),
        Cmd::LlmServe {
            idle_secs,
            exit_below_free_pct,
        } => cmd::llm::llm_serve(idle_secs, exit_below_free_pct),
    }
}
