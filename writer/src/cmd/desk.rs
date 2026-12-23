//! The Writer desk's commands: W1 `kinds` and `measure`; W3 `sources`, `inbox mark`,
//! `git-news --from` and `regenerate`.

use super::words::{WordsFlags, report};
use super::{parse_now, read_text};
use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Utc};
use clap::{ArgGroup, Args, Subcommand};
use radio_writer::compose::{self, Ask};
use radio_writer::progress::{self, exit};
use radio_writer::sources::{self, Filter, ItemsFile};
use std::path::{Path, PathBuf};

const KINDS: [&str; 4] = ["routine", "news", "breaking", "retro"];

#[derive(Args)]
pub struct MeasureFlags {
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
    pub json: bool,
}

#[derive(Args)]
pub struct SourcesFlags {
    /// JSON lines on stdout: progress while fetching, then {"event":"done","fetched_at",
    /// "cached","feeds":[...],"items":[...]} (items as inbox.v1).
    #[arg(long, alias = "json-progress")]
    pub json: bool,
    /// Answer from $RADIO_HOME/inbox/items.json at once (state and used_in re-read from the
    /// files). No cache yet: an empty list with "cache": "missing".
    #[arg(long, conflicts_with = "refresh")]
    pub cached: bool,
    /// Fetch every feed now (default: use the cache when younger than 10 minutes).
    #[arg(long)]
    pub refresh: bool,
    /// Show items since: 7d, 24h, 2w or a date (default 7d; a refresh fetches at least 7 days).
    #[arg(long)]
    pub since: Option<String>,
    /// Only this repo: OWNER/NAME, its name, or a path as written in config.toml (repeatable).
    #[arg(long = "repo", value_delimiter = ',')]
    pub repos: Vec<String>,
    /// Only these sources: git, gh (= github), ci (repeatable or comma separated).
    #[arg(long = "kind", alias = "source", value_delimiter = ',',
          value_parser = ["git", "gh", "github", "ci"])]
    pub kinds: Vec<String>,
    /// Leave out items scoring under this.
    #[arg(long)]
    pub min_score: Option<i64>,
    /// Show at most this many items.
    #[arg(long, default_value_t = 200)]
    pub limit: usize,
    /// Also show archived items.
    #[arg(long)]
    pub include_archived: bool,
    /// Never call gh (git only; the github and ci feeds report "offline").
    #[arg(long)]
    pub offline: bool,
    /// Pretend it is this time (RFC 3339; tests).
    #[arg(long, hide = true)]
    pub now: Option<String>,
}

#[derive(Subcommand)]
pub enum InboxCmd {
    /// Mark items new, seen or archived ($RADIO_HOME/inbox/state.json). Prints
    /// {"event":"done","changed":N,"state":...} with --json.
    #[command(group(ArgGroup::new("state").required(true).args(["seen", "archived", "new"])))]
    Mark {
        /// Item ids (as `sources` gives them).
        #[arg(required = true)]
        ids: Vec<String>,
        #[arg(long)]
        seen: bool,
        #[arg(long)]
        archived: bool,
        /// Back to new (the entry is removed).
        #[arg(long, alias = "unarchived")]
        new: bool,
        #[arg(long, alias = "json-progress")]
        json: bool,
    },
}

impl InboxCmd {
    pub fn json(&self) -> bool {
        match self {
            InboxCmd::Mark { json, .. } => *json,
        }
    }
}

/// `git-news --from`: write about exactly these inbox items.
#[derive(Args)]
pub struct FromFlags {
    /// Inbox item ids (`sources --json`): ONE script about exactly these items, in this order
    /// (repeatable or comma separated). The script's sources[] carry the item ids.
    #[arg(long = "from", value_delimiter = ',', conflicts_with = "since_commit")]
    pub from: Vec<String>,
    /// With --from: the kind (default: breaking when an item suggests it, else news).
    #[arg(long, value_parser = KINDS, requires = "from")]
    pub kind: Option<String>,
    /// With --from: the routine (kind routine).
    #[arg(long, value_parser = radio_writer::polish::ROUTINES, requires = "from")]
    pub routine: Option<String>,
    /// With --from: a short title for the desk (never read on air; default: the first item's).
    #[arg(long, requires = "from")]
    pub title: Option<String>,
    /// With --from: a note for Claude ("mention the Kyoto room", "shorter").
    #[arg(long, requires = "from")]
    pub note: Option<String>,
    /// Pretend it is this time (RFC 3339; tests). Also for git-news without --from.
    #[arg(long, hide = true)]
    pub now: Option<String>,
}

#[derive(Args)]
pub struct RegenFlags {
    /// The script to regenerate (its id, or a path to its .script.json).
    pub script_id: String,
    /// What to change ("shorter", "more 1930s", "add the PR author").
    #[arg(long)]
    pub note: Option<String>,
    #[arg(long, value_parser = KINDS)]
    pub kind: Option<String>,
    #[arg(long, value_parser = radio_writer::polish::ROUTINES)]
    pub routine: Option<String>,
    #[arg(long)]
    pub title: Option<String>,
    /// Where the script is and the new one goes (default $RADIO_HOME/scripts).
    #[arg(long)]
    pub out_dir: Option<PathBuf>,
    /// Use the built-in template instead of a model (local or Claude).
    #[arg(long)]
    pub offline: bool,
    #[arg(long, hide = true)]
    pub now: Option<String>,
    #[command(flatten)]
    pub words: WordsFlags,
}

fn targets(home: &Path) -> Result<Vec<sources::Target>> {
    let cfg = radio_writer::cfgfile::load_or_exit(home)?;
    // Never the current folder's repo: the player runs this from wherever it was started.
    Ok(sources::targets(&cfg, None))
}

/// A refresh of every feed (at least the last 7 days).
fn refresh(
    home: &Path,
    offline: bool,
    since: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Result<ItemsFile> {
    let t = targets(home)?;
    let gh = sources::gh_status(offline);
    if let Err(why) = &gh {
        eprintln!("github and ci feeds skipped: {why}");
    }
    sources::refresh(home, &t, &gh, since.min(sources::default_since(now)), now)
}

pub fn sources(home: &Path, f: SourcesFlags) -> Result<()> {
    let now = parse_now(f.now.as_deref())?;
    let since = match &f.since {
        Some(s) => radio_writer::gitlog::parse_since(s, now)?,
        None => sources::default_since(now),
    };
    let cache = sources::read_cache(home);
    let young = cache
        .as_ref()
        .is_some_and(|c| now - c.fetched_at < Duration::minutes(sources::FRESH_MINUTES));
    let (file, cached, missing) = if f.cached || (young && !f.refresh) {
        match cache {
            Some(mut c) => {
                sources::annotate(&mut c.items, home, now);
                sources::sort(&mut c.items);
                (c, true, false)
            }
            None => (
                ItemsFile {
                    v: 1,
                    fetched_at: now,
                    feeds: vec![],
                    items: vec![],
                },
                true,
                true,
            ),
        }
    } else {
        progress::stage("collect", "every feed of config.toml [[writer.repos]]");
        (refresh(home, f.offline, since, now)?, false, false)
    };
    let filter = Filter {
        since: Some(since),
        repos: f.repos,
        kinds: f.kinds,
        min_score: f.min_score,
        include_archived: f.include_archived,
        limit: Some(f.limit),
    };
    let shown = filter.apply(&file.items);
    if progress::json() {
        let view = sources::inbox_json(&ItemsFile {
            v: 1,
            fetched_at: file.fetched_at,
            feeds: file.feeds.clone(),
            items: shown.clone(),
        });
        let mut done = serde_json::json!({
            "fetched_at": view["fetched_at"],
            "cached": cached,
            "cache": sources::items_path(home).display().to_string(),
            "total": file.items.len(),
            "shown": shown.len(),
            "feeds": view["feeds"],
            "items": view["items"],
        });
        if missing {
            done["cache"] = serde_json::json!("missing");
        }
        progress::done(done);
    } else {
        if missing {
            println!("no inbox cache yet: run `radio-writer sources --refresh`");
        }
        print!("{}", sources::table(&shown, &file.feeds, now));
        if let Some(top) = shown.first() {
            println!("top: {} (score {})", top.id, sources::why(top));
        }
    }
    Ok(())
}

pub fn inbox(home: &Path, cmd: InboxCmd) -> Result<()> {
    match cmd {
        InboxCmd::Mark {
            ids,
            seen,
            archived,
            ..
        } => {
            let state = if seen {
                "seen"
            } else if archived {
                "archived"
            } else {
                "new"
            };
            let n = radio_writer::inbox::mark(home, &ids, state, Utc::now())?;
            if progress::json() {
                progress::done(serde_json::json!({"changed": n, "state": state, "ids": ids}));
            } else {
                println!("{n} item(s) marked {state}");
            }
        }
    }
    Ok(())
}

pub fn git_news_from(
    home: &Path,
    out_dir: PathBuf,
    offline: bool,
    words: WordsFlags,
    f: FromFlags,
) -> Result<()> {
    let now = parse_now(f.now.as_deref())?;
    progress::stage("collect", &format!("inbox items {}", f.from.join(", ")));
    let mut picked = match sources::read_cache(home) {
        Some(c) => compose::pick(&c, &f.from),
        None => Err(compose::Missing(f.from.clone())),
    };
    if picked.is_err() && !offline {
        eprintln!("not all items are in the inbox cache: refreshing it");
        let c = refresh(home, offline, sources::default_since(now), now)?;
        picked = compose::pick(&c, &f.from);
    }
    let items = match picked {
        Ok(i) => i,
        Err(m) => progress::fail("not_found", &m.to_string(), exit::NOT_FOUND),
    };
    let (mut g, _) = words.words_gen(home, offline, false, &out_dir);
    // A "breaking" hint breaks in only for the focus repo (an explicit --kind stands).
    g.focus = Some(std::sync::Arc::new(super::git_news::focus_now(
        home,
        Path::new("."),
        now,
    )));
    let ask = Ask {
        kind: f
            .kind
            .or_else(|| f.routine.as_ref().map(|_| "routine".to_string())),
        routine: f.routine,
        target_seconds: None,
        title: f.title,
        note: f.note,
    };
    eprintln!("writing one script about {} inbox item(s):", items.len());
    for i in &items {
        eprintln!("  [{:>3}] {:<46} {}", i.score, i.id, i.title);
    }
    let (v, by) = compose::from_items(&g, &items, &ask, now);
    let m = compose::write(&out_dir, home, v, by.origin, by.fallback)?;
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    report(&[m], serde_json::json!({"from": ids}));
    Ok(())
}

pub fn regenerate(home: &Path, f: RegenFlags) -> Result<()> {
    let now = parse_now(f.now.as_deref())?;
    let out_dir = f.out_dir.unwrap_or_else(|| home.join("scripts"));
    let given = PathBuf::from(&f.script_id);
    let path = if given.is_file() {
        given
    } else {
        compose::script_path(&out_dir, &f.script_id)
    };
    progress::stage("collect", &format!("script {}", path.display()));
    if !path.is_file() {
        progress::fail(
            "not_found",
            &format!("no script {} ({})", f.script_id, path.display()),
            exit::NOT_FOUND,
        );
    }
    let old: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?,
    )
    .with_context(|| format!("{} is not a script JSON", path.display()))?;
    let out_dir = path.parent().map(Path::to_path_buf).unwrap_or(out_dir);
    let (g, _) = f.words.words_gen(home, f.offline, false, &out_dir);
    let cache = sources::read_cache(home);
    let items = compose::items_of(&old, cache.as_ref());
    let ask = Ask {
        kind: f
            .kind
            .or_else(|| f.routine.as_ref().map(|_| "routine".to_string())),
        routine: f.routine,
        target_seconds: None,
        title: f.title,
        note: f.note,
    };
    let (mut v, by) = compose::regenerate(&g, &old, &items, &ask, now)?;
    let old_id = old["id"].as_str().unwrap_or("script");
    v["id"] = serde_json::json!(compose::free_version_id(old_id, &out_dir, home));
    let m = compose::write(&out_dir, home, v, by.origin, by.fallback)?;
    eprintln!(
        "regenerated {} -> {} (replaces {}; the old file is kept)",
        old["id"].as_str().unwrap_or("?"),
        m.id,
        old["id"].as_str().unwrap_or("?")
    );
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    report(
        &[m],
        serde_json::json!({"replaces": old["id"], "items": ids}),
    );
    Ok(())
}

/// W1 `kinds`: what the writer can make (one `done` line).
pub fn kinds(home: &Path) {
    let s = radio_writer::settings::load(home);
    progress::init(true);
    progress::done(radio_writer::desk::kinds(&s));
}

/// W1 `measure`: how long a text reads on air, or the constants.
pub fn measure(f: MeasureFlags) -> Result<()> {
    let v = if f.constants {
        radio_writer::desk::constants()
    } else {
        let t = match (f.text, f.text_file) {
            (Some(t), _) => t,
            (None, Some(p)) => read_text(&p)?,
            (None, None) => {
                anyhow::bail!("measure: give --text-file PATH|-, --text or --constants")
            }
        };
        radio_writer::desk::measure(&t, f.target_seconds)
    };
    if f.json {
        progress::done(v);
    } else if f.constants {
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
    Ok(())
}
