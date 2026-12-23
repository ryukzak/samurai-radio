//! T2b: `radio-writer watch`, the long-running git news worker.
//!
//! Every `interval_seconds` it scans the local repos with the T2a collector ([`gitlog`]), keeps
//! the events it already handled in `$RADIO_HOME/state/writer/seen.json` (never re-announces one,
//! across restarts), and writes `scripts/<id>.script.json` for NEW newsworthy events:
//! merges and tags get their own script (merges first): `breaking` when the event scores at least
//! `breaking_score`, else `news`; small events (new branches, worktrees, commit batches) wait a
//! little and go out together as one `news` roundup (pacing:
//! `roundup_min_events`, `roundup_max_wait_minutes`, `roundup_max_branches`). At most
//! `max_per_hour` scripts per hour; events under `min_score` are never announced. With
//! `quiet_start` (default) a first start without saved state marks what already happened as seen
//! and announces only later events. During a claude call the status file keeps ticking.
//! It reports to `status/writer.status.json` and stops cleanly on SIGTERM/SIGINT.

use crate::cfgfile::{ConfigWatch, RepoEntry};
use crate::gitlog::{self, GitEvent, GitKind, Repo};
use crate::news::{self, Gen, Origin, Script};
use crate::settings::WatchSettings;
use crate::speak;
use crate::status::{self, State};
use crate::util::write_atomic;
use anyhow::Result;
use chrono::{DateTime, Duration, Local, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Lately aired transcripts shown to claude.
pub const RECENT_AIRED: usize = 3;
/// Status is rewritten at least this often (the contract asks for <= 30 s), also while a claude
/// call runs. `RADIO_WRITER_STATUS_EVERY` (seconds) overrides it for tests.
pub const STATUS_EVERY_SECS: i64 = 10;

fn status_every() -> std::time::Duration {
    let s = std::env::var("RADIO_WRITER_STATUS_EVERY")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|s| (1..=30).contains(s));
    std::time::Duration::from_secs(s.unwrap_or(STATUS_EVERY_SECS as u64))
}
/// Seen ids and commits are forgotten after this long (far beyond any `since_days`).
const FORGET_DAYS: i64 = 400;

// ---------------------------------------------------------------- persistent state

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Written {
    pub id: String,
    pub at: DateTime<Utc>,
    pub text: String,
}

/// `$RADIO_HOME/state/writer/seen.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Seen {
    #[serde(default)]
    pub v: u32,
    /// Event id -> when it was announced, batched or dropped (never announced again).
    #[serde(default)]
    pub events: BTreeMap<String, DateTime<Utc>>,
    /// Commit sha -> when it was covered by a commit batch (a growing branch never repeats old commits).
    #[serde(default)]
    pub commits: BTreeMap<String, DateTime<Utc>>,
    /// Small events waiting for a roundup: pending key -> first seen.
    #[serde(default)]
    pub pending: BTreeMap<String, DateTime<Utc>>,
    /// News scripts written lately (rate limit, and the worker's own recent phrasing).
    #[serde(default)]
    pub written: Vec<Written>,
}

pub fn state_dir(home: &Path) -> PathBuf {
    home.join("state").join("writer")
}

impl Seen {
    /// No saved state yet (a first start).
    pub fn exists(home: &Path) -> bool {
        state_dir(home).join("seen.json").exists()
    }

    /// A broken seen.json is moved aside ([`crate::util::read_state`]): a fresh start.
    pub fn load(home: &Path) -> Result<Seen> {
        let mut s: Seen = crate::util::read_state(&state_dir(home).join("seen.json"));
        s.v = 1;
        Ok(s)
    }

    pub fn save(&mut self, home: &Path, now: DateTime<Utc>) -> Result<()> {
        let cutoff = now - Duration::days(FORGET_DAYS);
        self.v = 1;
        self.events.retain(|_, t| *t > cutoff);
        self.commits.retain(|_, t| *t > cutoff);
        let keep_from = self.written.len().saturating_sub(100);
        self.written.drain(..keep_from);
        let mut j = serde_json::to_string_pretty(self)?;
        j.push('\n');
        write_atomic(&state_dir(home).join("seen.json"), j.as_bytes())
    }

    pub fn written_last_hour(&self, now: DateTime<Utc>) -> usize {
        self.written
            .iter()
            .filter(|w| now - w.at < Duration::hours(1))
            .count()
    }

    /// Remember the event (and a batch's commits) as handled.
    fn mark(&mut self, e: &GitEvent, now: DateTime<Utc>) {
        self.events.insert(e.id.clone(), now);
        for (sha, _) in &e.commits {
            self.commits.insert(sha.clone(), now);
        }
        self.pending.remove(&pending_key(e));
    }
}

/// Commit batches get a new id with every new tip; they wait under their branch name instead.
fn pending_key(e: &GitEvent) -> String {
    match e.kind {
        GitKind::Commits => format!("commits:{}", e.subject),
        _ => e.id.clone(),
    }
}

// ---------------------------------------------------------------- planning (pure)

fn is_big(e: &GitEvent) -> bool {
    matches!(e.kind, GitKind::Merge | GitKind::Tag)
}

/// Drop already-announced commits from commit batches, and events already handled.
pub fn fresh(events: Vec<GitEvent>, seen: &Seen, now: DateTime<Utc>) -> Vec<GitEvent> {
    let mut out = Vec::new();
    for e in events {
        let e = if e.kind == GitKind::Commits
            && e.commits.iter().any(|(s, _)| seen.commits.contains_key(s))
        {
            let keep: Vec<_> = e
                .commits
                .iter()
                .filter(|(s, _)| !seen.commits.contains_key(s))
                .cloned()
                .collect();
            match gitlog::batch_of(&e, keep, now) {
                Some(b) => b,
                None => continue,
            }
        } else {
            e
        };
        if !seen.events.contains_key(&e.id) {
            out.push(e);
        }
    }
    out
}

#[derive(Debug, Default)]
pub struct Plan {
    /// One script each (`breaking` or `news` by score), in this order (merges first).
    pub singles: Vec<GitEvent>,
    /// One `roundup` script for all of these (empty = none this time).
    pub roundup: Vec<GitEvent>,
    /// Under `min_score`: marked seen, never announced.
    pub dropped: Vec<GitEvent>,
    /// Waiting: rate limit reached, or small events waiting for company.
    pub held: Vec<GitEvent>,
}

/// Roundup pacing (from the settings).
#[derive(Debug, Clone, Copy)]
pub struct Pacing {
    /// A roundup goes out once this many small events are pending...
    pub min_events: usize,
    /// ... or once the oldest has waited this long (or on the first scan after start).
    pub max_wait_minutes: u32,
    /// Most subjects (branches) in one roundup; the rest wait for the next one.
    pub max_branches: usize,
}

impl Pacing {
    pub fn of(s: &WatchSettings) -> Pacing {
        Pacing {
            min_events: s.roundup_min_events.max(1),
            max_wait_minutes: s.roundup_max_wait_minutes,
            max_branches: s.roundup_max_branches.max(1),
        }
    }

    /// Small events go out regardless of their number: first scan, or the oldest waited long enough.
    pub fn flush(
        &self,
        first_scan: bool,
        oldest_pending: Option<DateTime<Utc>>,
        now: DateTime<Utc>,
    ) -> bool {
        first_scan
            || oldest_pending
                .is_some_and(|t| now - t >= Duration::minutes(self.max_wait_minutes as i64))
    }
}

impl Default for Pacing {
    fn default() -> Self {
        Pacing::of(&WatchSettings::default())
    }
}

/// Decide what to write now. `budget` = scripts still allowed this hour; `flush_small` = send
/// small events now even if fewer than `pacing.min_events` are pending.
pub fn plan(
    fresh: Vec<GitEvent>,
    min_score: u32,
    budget: usize,
    flush_small: bool,
    pacing: Pacing,
) -> Plan {
    let mut p = Plan::default();
    let (mut big, mut small): (Vec<_>, Vec<_>) = (Vec::new(), Vec::new());
    for e in fresh {
        if e.score < min_score {
            p.dropped.push(e);
        } else if is_big(&e) {
            big.push(e);
        } else {
            small.push(e);
        }
    }
    // Merges into master first, then tags; best and then newest first within a kind.
    big.sort_by(|a, b| {
        a.kind
            .cmp(&b.kind)
            .then(b.score.cmp(&a.score))
            .then(b.ts.cmp(&a.ts))
            .then(a.id.cmp(&b.id))
    });
    small.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then(b.ts.cmp(&a.ts))
            .then(a.id.cmp(&b.id))
    });
    let mut budget = budget;
    for e in big {
        if budget > 0 {
            budget -= 1;
            p.singles.push(e);
        } else {
            p.held.push(e);
        }
    }
    if !small.is_empty() && budget > 0 && (flush_small || small.len() >= pacing.min_events) {
        // At most `max_branches` subjects (branches) per roundup; all of a subject's events go together.
        let mut subjects: Vec<String> = Vec::new();
        for e in small {
            if subjects.contains(&e.subject) || subjects.len() < pacing.max_branches {
                if !subjects.contains(&e.subject) {
                    subjects.push(e.subject.clone());
                }
                p.roundup.push(e);
            } else {
                p.held.push(e);
            }
        }
    } else {
        p.held.extend(small);
    }
    p
}

// ---------------------------------------------------------------- spool helpers

/// Last `n` aired transcripts, newest first (unreadable files are skipped).
pub fn recent_aired(home: &Path, n: usize) -> Vec<String> {
    let mut v: Vec<(String, String)> = Vec::new();
    let Ok(rd) = std::fs::read_dir(home.join("aired")) else {
        return vec![];
    };
    for f in rd.flatten() {
        let p = f.path();
        if !p.to_string_lossy().ends_with(".aired.json") {
            continue;
        }
        let Ok(j) = std::fs::read_to_string(&p)
            .map_err(|_| ())
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).map_err(|_| ()))
        else {
            continue;
        };
        if let (Some(at), Some(t)) = (j["aired_at"].as_str(), j["transcript"].as_str())
            && !t.trim().is_empty()
        {
            v.push((at.to_string(), t.to_string()));
        }
    }
    // RFC 3339 in one zone sorts as text; normalise via chrono to be safe.
    v.sort_by_key(|(at, _)| {
        std::cmp::Reverse(
            DateTime::parse_from_rfc3339(at)
                .map(|d| d.timestamp())
                .unwrap_or(0),
        )
    });
    v.into_iter().take(n).map(|(_, t)| t).collect()
}

/// W1: the last `n` aired transcripts, topped up with the newest scripts written to `out_dir`
/// (by `created_at`) when fewer aired: the one-shot commands then do not repeat their own last
/// words either (the worker does the same with its own scripts).
pub fn recent_words(home: &Path, out_dir: Option<&Path>, n: usize) -> Vec<String> {
    let mut v = recent_aired(home, n);
    let Some(dir) = out_dir else { return v };
    let Ok(rd) = std::fs::read_dir(dir) else {
        return v;
    };
    let mut own: Vec<(i64, String)> = rd
        .flatten()
        .filter(|f| f.file_name().to_string_lossy().ends_with(".script.json"))
        .filter_map(|f| {
            let j: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(f.path()).ok()?).ok()?;
            let at = DateTime::parse_from_rfc3339(j["created_at"].as_str()?)
                .ok()?
                .timestamp();
            Some((at, j["text"].as_str()?.to_string()))
        })
        .collect();
    own.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    for (_, t) in own {
        if v.len() >= n {
            break;
        }
        if !v.contains(&t) {
            v.push(t);
        }
    }
    v
}

/// The intro is already queued, rendered or aired.
pub fn intro_present(home: &Path) -> bool {
    if home
        .join("scripts")
        .join("station-intro.script.json")
        .exists()
        || home
            .join("segments")
            .join("station-intro.segment.json")
            .exists()
    {
        return true;
    }
    let Ok(rd) = std::fs::read_dir(home.join("aired")) else {
        return false;
    };
    rd.flatten().any(|f| {
        f.path().to_string_lossy().ends_with(".aired.json")
            && std::fs::read_to_string(f.path())
                .ok()
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .is_some_and(|j| j["script_id"] == "station-intro" || j["id"] == "station-intro")
    })
}

// ---------------------------------------------------------------- the worker

pub struct WatchArgs {
    pub home: PathBuf,
    /// `--repo` flags (the file's `repos` wins when set).
    pub repos: Vec<PathBuf>,
    /// `--interval` (the file's `interval_seconds` wins when set).
    pub interval: Option<u64>,
    /// Templates only, never claude (tests).
    pub offline: bool,
    /// The repo of the folder the worker was started in, only with `--cwd-repo` (default for `repos`).
    pub start_repo: Option<PathBuf>,
    /// S2: fill the day's slots every minute (`radio-writer plan`); `--no-plan` turns it off.
    pub plan: bool,
}

/// A watched clone and what its last scan found.
struct ScannedClone {
    repo: Repo,
    fingerprint: String,
    events: Vec<GitEvent>,
    at: DateTime<Utc>,
}

/// A full rescan at least this often, so the time window (`since_days`) moves on.
const RESCAN_MINUTES: i64 = 10;

/// The events of the clone at `path`: the last scan's when its refs and worktrees are the same
/// (one `for-each-ref` and one `worktree list` instead of the whole history walk), else a
/// fresh scan. The [`Repo`] (and its names cache) is kept while its history is unchanged.
fn scan_clone(
    clones: &mut std::collections::HashMap<PathBuf, ScannedClone>,
    path: &Path,
    since: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Result<Vec<GitEvent>> {
    if let Some(c) = clones.get_mut(path) {
        match c.repo.fingerprint() {
            Ok(fp) if fp == c.fingerprint => {
                if now - c.at < Duration::minutes(RESCAN_MINUTES) {
                    return Ok(c.events.clone());
                }
                let ev = c.repo.events(since, now)?;
                c.events = ev.clone();
                c.at = now;
                return Ok(ev);
            }
            _ => {
                clones.remove(path);
            }
        }
    }
    let repo = Repo::open(path)?;
    let fingerprint = repo.fingerprint()?;
    let events = repo.events(since, now)?;
    clones.insert(
        path.to_path_buf(),
        ScannedClone {
            repo,
            fingerprint,
            events: events.clone(),
            at: now,
        },
    );
    Ok(events)
}

struct Worker {
    home: PathBuf,
    offline: bool,
    start_repo: Option<PathBuf>,
    stop: Arc<AtomicBool>,
    cfg: WatchSettings,
    /// `[[writer.repos]]`: their local paths are scanned (globs re-expanded every scan).
    entries: Vec<RepoEntry>,
    /// config.toml is bad: the last good settings stay in force and the status says so.
    config_error: Option<String>,
    seen: Seen,
    started: DateTime<Utc>,
    scans: u64,
    last_scan: Option<DateTime<Utc>>,
    events_today: usize,
    scripts_written: usize,
    claude_fallbacks: usize,
    last_error: Option<String>,
    state: State,
    message: String,
    current: Option<String>,
    last_status: DateTime<Utc>,
    last_held: usize,
    /// First start without saved state and `quiet_start`: the first good scan only marks events seen.
    quiet_pending: bool,
    /// CAL: the calendar's part of the idle line.
    cal_note: Option<String>,
    /// S2: the last plan step's line (logged when it changes).
    plan_note: Option<String>,
    /// `[writer.breaking]`.
    breaking: crate::focus::BreakingCfg,
    /// One [`Repo`] per watched path, with its last scan: an unchanged clone is not rescanned
    /// (and its names cache survives).
    clones: std::collections::HashMap<PathBuf, ScannedClone>,
    /// Where breaking news may come from, as of the last scan ([`crate::focus`]).
    focus: Option<Arc<crate::focus::Focus>>,
}

/// S2: how often the worker fills the day's slots.
pub const PLAN_EVERY_SECONDS: i64 = 60;

fn log(msg: &str) {
    eprintln!("{} {msg}", Local::now().format("%H:%M:%S"));
}

pub fn run(args: WatchArgs, stop: Arc<AtomicBool>) -> Result<()> {
    let mut base = WatchSettings::default();
    if !args.repos.is_empty() {
        base.repos = args.repos.clone();
    }
    if let Some(i) = args.interval {
        base.interval_seconds = i.max(1);
    }
    match crate::cfgfile::ensure(&args.home) {
        Ok(Some(n)) => log(&n),
        Ok(None) => {}
        Err(e) => log(&format!("config.toml migration failed: {e:#}")),
    }
    let mut cw = ConfigWatch::new(&args.home, base);
    let (wcfg, note) = cw.poll().expect("first poll always yields");
    log(&note);
    let cfg = wcfg.settings.clone();
    // CAL: calendar reminders, every `poll_seconds` (own clock, beside the git scans).
    let mut cal_cfg = wcfg.calendar.clone();
    let mut cal = crate::calendar::poller::Poller::new(&args.home, crate::calendar::open_source());
    let mut next_cal = Utc::now();
    let first_start = !Seen::exists(&args.home);
    let mut w = Worker {
        quiet_pending: first_start,
        home: args.home.clone(),
        offline: args.offline,
        start_repo: args.start_repo,
        stop: stop.clone(),
        cfg,
        entries: wcfg.repos,
        config_error: cw.error.clone(),
        seen: Seen::load(&args.home)?,
        started: Utc::now(),
        scans: 0,
        last_scan: None,
        events_today: 0,
        scripts_written: 0,
        claude_fallbacks: 0,
        last_error: None,
        state: State::Starting,
        message: String::new(),
        current: None,
        last_status: Utc::now(),
        last_held: 0,
        cal_note: None,
        plan_note: None,
        breaking: wcfg.breaking.clone(),
        clones: Default::default(),
        focus: None,
    };
    w.refresh_focus(Utc::now());
    w.set(
        State::Starting,
        format!("starting, {}", w.repo_phrase()),
        None,
    );
    log(&format!(
        "watching {} every {} s (words: {})",
        w.repo_list(),
        w.cfg.interval_seconds,
        w.words()
    ));

    if w.cfg.intro_on_start && !stop.load(Ordering::SeqCst) {
        if intro_present(&w.home) {
            log("station intro already queued or aired: not rewritten");
        } else {
            w.set(
                State::Working,
                "writing: station intro".into(),
                Some("station-intro".into()),
            );
            let g = w.words_gen();
            let (s, b) = w.with_heartbeat(|| news::intro(&g, Utc::now()));
            if !stop.load(Ordering::SeqCst) {
                w.emit(&s, b)?;
            }
        }
    }

    let mut next_scan = Utc::now();
    let mut next_plan = Utc::now();
    while !stop.load(Ordering::SeqCst) {
        if let Some((wcfg, note)) = cw.poll() {
            log(&note);
            w.config_error = cw.error.clone();
            if wcfg.calendar != cal_cfg {
                next_cal = Utc::now();
            }
            cal_cfg = wcfg.calendar.clone();
            w.entries = wcfg.repos;
            w.breaking = wcfg.breaking;
            let cfg = wcfg.settings;
            if cfg.interval_seconds != w.cfg.interval_seconds {
                log(&format!("interval now {} s", cfg.interval_seconds));
                next_scan = w.last_scan.unwrap_or_else(Utc::now)
                    + Duration::seconds(cfg.interval_seconds as i64);
            }
            w.cfg = cfg;
            w.refresh_idle();
        }
        let now = Utc::now();
        if now >= next_cal {
            w.calendar(&mut cal, &cal_cfg);
            next_cal = Utc::now() + Duration::seconds(cal_cfg.poll_seconds as i64);
        }
        let now = Utc::now();
        if args.plan && now >= next_plan {
            w.plan_step();
            next_plan = Utc::now() + Duration::seconds(PLAN_EVERY_SECONDS);
        }
        let now = Utc::now();
        if now >= next_scan {
            w.scan();
            next_scan = Utc::now() + Duration::seconds(w.cfg.interval_seconds as i64);
        } else if (now - w.last_status).to_std().unwrap_or_default() >= status_every() {
            w.refresh_idle();
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    w.seen.save(&w.home, Utc::now())?;
    w.set(
        State::Stopped,
        format!(
            "stopped after {} scans, {} scripts written",
            w.scans, w.scripts_written
        ),
        None,
    );
    log("stopped");
    Ok(())
}

impl Worker {
    /// Local clones to scan: every `[[writer.repos]]` path (several clones of one repo give
    /// the same commits, collapsed by event id), else the old `repos` / `--repo`, else the repo
    /// the worker was started in (`--cwd-repo`).
    fn repos(&self) -> Vec<PathBuf> {
        let mut seen = BTreeSet::new();
        let mut v: Vec<PathBuf> = self
            .entries
            .iter()
            .flat_map(|e| e.local_paths())
            .chain(self.cfg.repos.iter().cloned())
            .filter(|p| seen.insert(std::fs::canonicalize(p).unwrap_or_else(|_| p.clone())))
            .collect();
        if v.is_empty() {
            v = self.start_repo.clone().into_iter().collect();
        }
        v
    }

    fn repo_phrase(&self) -> String {
        match self.repos().len() {
            1 => "watching 1 repo".into(),
            n => format!("watching {n} repos"),
        }
    }

    fn repo_list(&self) -> String {
        let r: Vec<String> = self
            .repos()
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        if r.is_empty() {
            "no repo".into()
        } else {
            r.join(", ")
        }
    }

    /// Who writes, as the start line says it: the chain this Mac can run (L4: a missing local
    /// model is left out, and its one fallback line is printed here, at the start).
    fn words(&self) -> String {
        if !self.words_by_model() {
            return "templates".into();
        }
        let c = self.cfg.llms();
        if c.is_empty() {
            return "templates".into();
        }
        c.iter().map(|m| m.name()).collect::<Vec<_>>().join(", ")
    }

    /// Whether a model is asked for the words (not --offline, not templates by configuration).
    fn words_by_model(&self) -> bool {
        !self.offline && self.cfg.template_reason().is_none()
    }

    fn words_gen(&self) -> Gen {
        let mut recent = recent_aired(&self.home, RECENT_AIRED);
        // Nothing aired yet: at least do not repeat our own last scripts.
        for wr in self.seen.written.iter().rev() {
            if recent.len() >= RECENT_AIRED {
                break;
            }
            if !recent.contains(&wr.text) {
                recent.push(wr.text.clone());
            }
        }
        let mut g = Gen::from_settings(&self.cfg, self.offline);
        g.recent = recent;
        g.cancel = Some(self.stop.clone());
        g.target_seconds = Some(self.cfg.target_seconds);
        // Breaking news only from the focus repo (no focus resolved yet: nothing breaks in).
        g.focus = Some(self.focus.clone().unwrap_or_else(|| {
            Arc::new(crate::focus::Focus::none(
                self.breaking.mode,
                crate::focus::How::None,
                vec![],
            ))
        }));
        // Cast: the words in the persona of who reads them now (the script gets the same
        // speaker when it is written, `script::write_json`).
        if self.cfg.cast_emit {
            let st = crate::cast::Station::load_or_default(&self.home);
            let sp = crate::slots::speakers::speaker_at(&self.home, &st, Utc::now());
            g.preamble = Some(crate::cast::persona(&st, &sp, &self.cfg.languages));
        }
        g
    }

    fn counters(&self) -> BTreeMap<String, f64> {
        let now = Utc::now();
        let mut c = BTreeMap::new();
        c.insert("repos".into(), self.repos().len() as f64);
        c.insert("scans".into(), self.scans as f64);
        c.insert("events_today".into(), self.events_today as f64);
        c.insert("scripts_written".into(), self.scripts_written as f64);
        c.insert(
            "scripts_last_hour".into(),
            self.seen.written_last_hour(now) as f64,
        );
        c.insert("max_per_hour".into(), self.cfg.max_per_hour as f64);
        c.insert("pending".into(), self.seen.pending.len() as f64);
        c.insert("interval_seconds".into(), self.cfg.interval_seconds as f64);
        c.insert("claude_fallbacks".into(), self.claude_fallbacks as f64);
        if let Some(t) = self.last_scan {
            c.insert(
                "last_scan_age_seconds".into(),
                (now - t).num_seconds().max(0) as f64,
            );
        }
        c
    }

    fn set(&mut self, state: State, message: String, current: Option<String>) {
        // Log state changes, not the ticking "last scan N s ago" of an idle worker.
        let changed = state != self.state
            || current != self.current
            || (state != State::Idle && message != self.message);
        self.state = state;
        self.message = message;
        self.current = current;
        let bf = self.focus.as_ref().map(|f| f.status_json());
        if let Err(e) = status::write(
            &self.home,
            state,
            &self.message,
            &self.counters(),
            self.current.as_deref(),
            bf.as_ref(),
        ) {
            log(&format!("status write failed: {e:#}"));
        }
        self.last_status = Utc::now();
        if changed {
            log(&format!("status {:?}: {}", state, self.message).to_lowercase());
        }
    }

    /// Run `f` (a claude call, up to 90 s) while a side thread keeps the status file fresh:
    /// same state and `current`, the message gains the elapsed seconds, `updated_at` ticks.
    fn with_heartbeat<T>(&self, f: impl FnOnce() -> T) -> T {
        let every = status_every();
        let bf = self.focus.as_ref().map(|f| f.status_json());
        let done = AtomicBool::new(false);
        let start = std::time::Instant::now();
        std::thread::scope(|sc| {
            sc.spawn(|| {
                let mut last = std::time::Instant::now();
                while !done.load(Ordering::SeqCst) {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    if last.elapsed() >= every && !done.load(Ordering::SeqCst) {
                        let msg = format!("{} ({} s)", self.message, start.elapsed().as_secs());
                        if let Err(e) = status::write(
                            &self.home,
                            self.state,
                            &msg,
                            &self.counters(),
                            self.current.as_deref(),
                            bf.as_ref(),
                        ) {
                            log(&format!("status write failed: {e:#}"));
                        }
                        last = std::time::Instant::now();
                    }
                }
            });
            let r = f();
            done.store(true, Ordering::SeqCst);
            r
        })
    }

    /// The idle line: "watching 1 repo, 11 events today, last scan 40 s ago".
    fn refresh_idle(&mut self) {
        if let Some(e) = &self.last_error {
            let mut msg = format!("error: {e}");
            if let Some(c) = &self.cal_note {
                msg.push_str(&format!("; {c}"));
            }
            self.set(State::Error, msg, None);
            return;
        }
        let mut m = match &self.config_error {
            Some(e) => format!("config.toml: {e} (keeping the last good settings); "),
            None => String::new(),
        };
        m.push_str(&format!(
            "{}, {} events today",
            self.repo_phrase(),
            self.events_today
        ));
        let hour = self.seen.written_last_hour(Utc::now());
        m.push_str(&format!(
            ", {hour}/{} scripts this hour",
            self.cfg.max_per_hour
        ));
        if !self.seen.pending.is_empty() {
            m.push_str(&format!(", {} waiting", self.seen.pending.len()));
        }
        if let Some(c) = &self.cal_note {
            m.push_str(&format!("; {c}"));
        }
        match self.last_scan {
            Some(t) => m.push_str(&format!(
                ", last scan {} s ago",
                (Utc::now() - t).num_seconds().max(0)
            )),
            None => m.push_str(&format!(
                ", started {} s ago",
                (Utc::now() - self.started).num_seconds()
            )),
        }
        self.set(State::Idle, m, None);
    }

    /// Write one script; remember it for the rate limit.
    fn emit(&mut self, s: &Script, b: news::Byline) -> Result<PathBuf> {
        let (origin, fallback) = (b.origin, b.fallback);
        let mut s = s.clone();
        news::label(&mut s, origin, fallback.as_deref());
        let s = &s;
        let p = news::write_script(&self.home.join("scripts"), s)?;
        if origin == Origin::Template && self.words_by_model() {
            self.claude_fallbacks += 1;
        }
        let words = match (origin, &fallback) {
            (Origin::Template, Some(r)) => format!("template words: {r}"),
            (Origin::Template, None) => "template words".to_string(),
            (o, _) => format!("words by {}", o.as_str()),
        };
        log(&format!("wrote {} ({}, {words})", s.id, s.kind));
        println!("{}", p.display());
        if s.id != "station-intro" {
            self.seen.written.push(Written {
                id: s.id.clone(),
                at: Utc::now(),
                text: s.text.clone(),
            });
            self.scripts_written += 1;
        }
        Ok(p)
    }

    /// Where breaking news may come from now: resolved at every scan, logged when it changes.
    fn refresh_focus(&mut self, now: DateTime<Utc>) {
        let mut wc = crate::cfgfile::WriterConfig::defaults(&self.cfg);
        wc.repos = self.entries.clone();
        wc.breaking = self.breaking.clone();
        let f = crate::focus::resolve_cfg(&self.home, &wc, self.start_repo.as_deref(), None, now);
        let line = f.line();
        if self.focus.as_ref().is_none_or(|o| o.line() != line) {
            log(&format!("{line} ({})", f.why()));
        }
        self.focus = Some(Arc::new(f));
    }

    fn scan(&mut self) {
        let now = Utc::now();
        self.refresh_focus(now);
        let since = now - Duration::days(self.cfg.since_days as i64);
        let repos = self.repos();
        let mut all = Vec::new();
        let mut errors = Vec::new();
        if repos.is_empty() {
            errors.push("no repo to watch: add [[writer.repos]] paths in config.toml".to_string());
        }
        self.clones.retain(|p, _| repos.contains(p));
        for r in &repos {
            match scan_clone(&mut self.clones, r, since, now) {
                Ok(ev) => all.extend(ev),
                Err(e) => errors.push(format!("{}: {e:#}", r.display())),
            }
        }
        // The same event can show up from two worktrees of one repo.
        let mut ids = BTreeSet::new();
        all.retain(|e| ids.insert(e.id.clone()));
        let today = Local::now().date_naive();
        self.events_today = all
            .iter()
            .filter(|e| e.ts.with_timezone(&Local).date_naive() == today)
            .count();
        self.scans += 1;
        self.last_scan = Some(now);
        self.last_error = if errors.len() == repos.len().max(1) {
            errors.first().cloned()
        } else {
            None
        };
        for e in &errors {
            log(&format!("scan error: {e}"));
        }

        let fresh = fresh(all, &self.seen, now);
        if self.quiet_pending && errors.len() < repos.len() {
            self.quiet_pending = false;
            if self.cfg.quiet_start {
                // First start: what already happened is not news. Mark it all, announce nothing.
                for e in &fresh {
                    self.seen.mark(e, now);
                }
                self.seen.pending.clear();
                log(&format!(
                    "quiet start: {} existing event(s) marked as seen; announcing only what happens from now on",
                    fresh.len()
                ));
                self.save();
                self.refresh_idle();
                return;
            }
        }
        // Pending timers: start for new small events, forget ones that vanished.
        let keys: BTreeSet<String> = fresh
            .iter()
            .filter(|e| !is_big(e) && e.score >= self.cfg.min_score)
            .map(pending_key)
            .collect();
        self.seen.pending.retain(|k, _| keys.contains(k));
        for k in &keys {
            self.seen.pending.entry(k.clone()).or_insert(now);
        }
        let oldest = self.seen.pending.values().min().copied();
        let pacing = Pacing::of(&self.cfg);
        let flush = pacing.flush(self.scans == 1, oldest, now);
        let budget =
            (self.cfg.max_per_hour as usize).saturating_sub(self.seen.written_last_hour(now));
        let n_fresh = fresh.len();
        let p = plan(fresh, self.cfg.min_score, budget, flush, pacing);
        let acting = p.singles.len() + p.roundup.len() + p.dropped.len();
        if acting > 0 || p.held.len() != self.last_held {
            log(&format!(
                "scan {}: {n_fresh} new event(s): {} on their own, {} for a roundup, {} below score {}, {} waiting (budget {budget})",
                self.scans,
                p.singles.len(),
                p.roundup.len(),
                p.dropped.len(),
                self.cfg.min_score,
                p.held.len()
            ));
        }
        self.last_held = p.held.len();
        for e in &p.dropped {
            self.seen.mark(e, now);
        }
        for e in &p.singles {
            if self.stop.load(Ordering::SeqCst) {
                break;
            }
            self.set(
                State::Working,
                format!("writing: {}", speak::headline(e)),
                Some(e.id.clone()),
            );
            let g = self.words_gen();
            let (s, b) = self.with_heartbeat(|| news::news(&g, e, Utc::now()));
            if self.stop.load(Ordering::SeqCst) {
                break;
            }
            match self.emit(&s, b) {
                Ok(_) => {
                    self.seen.mark(e, Utc::now());
                    if s.kind == news::KIND_BREAKING {
                        self.breaking_slot(&s);
                    }
                }
                Err(err) => log(&format!("write {} failed: {err:#}", s.id)),
            }
            self.save();
        }
        if !p.roundup.is_empty() && !self.stop.load(Ordering::SeqCst) {
            let n = speak::by_subject(&p.roundup).len();
            let what = match (p.roundup.len(), n) {
                (1, _) => speak::headline(&p.roundup[0]),
                (_, 1) => format!("roundup on {}", speak::speak_subject(&p.roundup[0])),
                (_, n) => format!("roundup of {n} branches"),
            };
            self.set(State::Working, format!("writing: {what}"), None);
            let g = self.words_gen();
            let (s, b) = self.with_heartbeat(|| news::roundup(&g, &p.roundup, Utc::now()));
            self.current = Some(s.id.clone());
            if !self.stop.load(Ordering::SeqCst) {
                match self.emit(&s, b) {
                    Ok(_) => {
                        for e in &p.roundup {
                            self.seen.mark(e, Utc::now());
                        }
                    }
                    Err(err) => log(&format!("write {} failed: {err:#}", s.id)),
                }
            }
        }
        self.save();
        self.refresh_idle();
    }

    /// CAL: one calendar poll: retract the reminders of moved or cancelled meetings, write the
    /// due ones (once each). Reminders do not count against `max_per_hour` (they are not news).
    fn calendar(
        &mut self,
        cal: &mut crate::calendar::poller::Poller,
        cfg: &crate::calendar::CalendarCfg,
    ) {
        use crate::calendar::plan::system_local;
        use crate::reminder;
        if !cfg.enabled {
            if self.cal_note.take().is_some() {
                log("calendar: off");
            }
            return;
        }
        let r = match cal.poll(cfg, Utc::now()) {
            Ok(r) => r,
            Err(line) => {
                if self.cal_note.as_deref() != Some(line.as_str()) {
                    log(&line);
                }
                self.cal_note = Some(line);
                return;
            }
        };
        for (id, _) in &r.retracted {
            match crate::slots::oneoff::retract_reminder(&self.home, id, Utc::now()) {
                Ok(0) => {}
                Ok(_) => log(&format!(
                    "calendar: reminder slot of {id} skipped (superseded)"
                )),
                Err(e) => log(&format!("calendar: reminder slot of {id}: {e:#}")),
            }
        }
        for (id, what) in &r.retracted {
            log(&format!(
                "calendar: the meeting of {id} moved or was cancelled: reminder {}",
                match what {
                    crate::calendar::poller::Retract::Withdrawn => "withdrawn (not voiced yet)",
                    crate::calendar::poller::Retract::Expired => "expired (already voiced)",
                    crate::calendar::poller::Retract::Nothing => "already aired or gone",
                }
            ));
        }
        for u in &r.due {
            if self.stop.load(Ordering::SeqCst) {
                break;
            }
            // A program on air plans this meeting as a silence: its meeting_before (written by
            // `plan`, same slot id) is the reminder; no second one.
            if crate::slots::rundown::covered_by_program(
                &self.home,
                &u.event.uid,
                u.event.starts_at,
            ) {
                continue;
            }
            let at = u.event.starts_at.with_timezone(&Local).format("%H:%M");
            self.set(
                State::Working,
                format!("writing: calendar reminder for {at}"),
                Some(u.id.clone()),
            );
            let g = self.words_gen();
            let (s, b) = self.with_heartbeat(|| reminder::script(&g, u, Utc::now(), system_local));
            let origin = b.origin;
            if self.stop.load(Ordering::SeqCst) {
                break;
            }
            match reminder::write(&self.home.join("scripts"), &s) {
                Ok(p) => {
                    if origin == Origin::Template && self.words_by_model() {
                        self.claude_fallbacks += 1;
                    }
                    log(&format!(
                        "wrote {} (calendar reminder for {at}, airs from {}, {})",
                        s.id,
                        u.remind_at.with_timezone(&Local).format("%H:%M"),
                        match origin {
                            Origin::Template => "template words".to_string(),
                            o => format!("words by {}", o.as_str()),
                        }
                    ));
                    println!("{}", p.display());
                    cal.written(u, Utc::now());
                    match crate::slots::oneoff::reminder(
                        &self.home,
                        &u.event.uid,
                        u.event.starts_at,
                        u.remind_at,
                        &s.id,
                        &s.title,
                        Utc::now(),
                    ) {
                        Ok(id) => log(&format!("calendar: reminder slot {id}")),
                        Err(e) => log(&format!("calendar: reminder slot for {}: {e:#}", s.id)),
                    }
                }
                Err(e) => log(&format!("write {} failed: {e:#}", s.id)),
            }
        }
        let note = format!(
            "calendar: {} meeting(s) ahead, {} reminder(s) written",
            r.upcoming, cal.written
        );
        if self.cal_note.as_deref() != Some(note.as_str()) {
            self.cal_note = Some(note);
        }
        self.refresh_idle();
    }

    /// Breaking news just written: its one-off hard slot in today's file.
    fn breaking_slot(&self, s: &Script) {
        let title = s.title.clone().unwrap_or_else(|| s.id.clone());
        match crate::slots::oneoff::breaking(&self.home, &s.id, &title, Utc::now()) {
            Ok(id) => log(&format!("breaking slot {id}")),
            Err(e) => log(&format!("breaking slot for {}: {e:#}", s.id)),
        }
    }

    /// S2: one `plan` pass (the same code as `radio-writer plan`): fill the slots due within
    /// [schedule] lead_minutes. Another `plan` running (the TUI's "fill now") = skip this minute.
    fn plan_step(&mut self) {
        use crate::slots::plan;
        let mut o = plan::Opts::new(Utc::now());
        o.no_llm = self.offline;
        o.cwd_repo = self.start_repo.clone();
        o.cancel = Some(self.stop.clone());
        let home = self.home.clone();
        let counters = self.counters();
        let bf = self.focus.as_ref().map(|f| f.status_json());
        let mut sink = |v: &serde_json::Value| {
            if v["event"] != "slot" {
                return;
            }
            let id = v["id"].as_str().unwrap_or("");
            let state = v["state"].as_str().unwrap_or("");
            match state {
                "writing" => {
                    let msg = format!("writing: slot {id}");
                    let _ = status::write(
                        &home,
                        State::Working,
                        &msg,
                        &counters,
                        Some(id),
                        bf.as_ref(),
                    );
                }
                "voicing" | "skipped" => {
                    let mut l = format!("plan: {id} -> {state}");
                    for k in ["reason", "note", "headline"] {
                        if let Some(x) = v[k].as_str() {
                            l.push_str(&format!(" ({x})"));
                        }
                    }
                    log(&l);
                }
                _ => {}
            }
        };
        let note = match plan::run(&self.home, &o, &mut sink) {
            Ok(s) if s.filled + s.skipped + s.errors == 0 => None,
            Ok(s) => Some(format!(
                "plan: {} filled, {} skipped, {} waiting, {} error(s)",
                s.filled, s.skipped, s.waiting, s.errors
            )),
            Err(e) if e.is::<plan::Busy>() => {
                Some("plan: another plan is running; next minute".into())
            }
            Err(e) => Some(format!("plan failed: {e:#}")),
        };
        if let Some(n) = &note
            && self.plan_note.as_ref() != Some(n)
        {
            log(n);
        }
        self.plan_note = note;
        self.refresh_idle();
    }

    fn save(&mut self) {
        if let Err(e) = self.seen.save(&self.home, Utc::now()) {
            log(&format!("state save failed: {e:#}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Review fix: an unchanged clone is not rescanned (its Repo and names cache stay); a new
    /// commit is seen at the next scan.
    #[test]
    fn an_unchanged_clone_is_not_rescanned() {
        let d = tempfile::tempdir().unwrap();
        let repo = d.path().join("r");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(args)
                .env("GIT_AUTHOR_NAME", "Ann")
                .env("GIT_AUTHOR_EMAIL", "ann@example.invalid")
                .env("GIT_COMMITTER_NAME", "Ann")
                .env("GIT_COMMITTER_EMAIL", "ann@example.invalid")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap();
            assert!(ok.success(), "{args:?}");
        };
        git(&["init", "-q", "-b", "master"]);
        git(&["commit", "-q", "--allow-empty", "-m", "first"]);
        let repo = Repo::open(&repo).unwrap().path;
        let mut clones = std::collections::HashMap::new();
        let now = Utc::now();
        let since = now - Duration::days(7);
        scan_clone(&mut clones, &repo, since, now).unwrap();
        let fp = clones[&repo].fingerprint.clone();
        // A minute later, nothing changed: the last scan, not a new one.
        scan_clone(&mut clones, &repo, since, now + Duration::minutes(1)).unwrap();
        assert_eq!(clones[&repo].at, now);
        // A new commit: scanned again.
        git(&["commit", "-q", "--allow-empty", "-m", "second"]);
        let later = now + Duration::minutes(2);
        scan_clone(&mut clones, &repo, since, later).unwrap();
        assert_eq!(clones[&repo].at, later);
        assert_ne!(clones[&repo].fingerprint, fp);
        // Unchanged but RESCAN_MINUTES on: scanned again (the window moves).
        let much_later = later + Duration::minutes(RESCAN_MINUTES);
        scan_clone(&mut clones, &repo, since, much_later).unwrap();
        assert_eq!(clones[&repo].at, much_later);
    }

    fn ev(id: &str, kind: GitKind, score: u32) -> GitEvent {
        GitEvent {
            id: id.into(),
            kind,
            subject: "track/x".into(),
            title: id.into(),
            details: vec![],
            count: 1,
            ts: Utc::now(),
            score,
            commits: vec![],
            people: vec![],
            pr: None,
            repo: None,
            sha: None,
        }
    }

    #[test]
    fn merges_first_then_tags_and_small_ones_batched() {
        let p = plan(
            vec![
                ev("t", GitKind::Tag, 75),
                ev("b", GitKind::NewBranch, 50),
                ev("m", GitKind::Merge, 90),
                ev("w", GitKind::Worktree, 40),
                ev("c", GitKind::Commits, 21),
                ev("low", GitKind::Commits, 5),
            ],
            20,
            10,
            false,
            Pacing::default(),
        );
        assert_eq!(
            p.singles.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            ["m", "t"]
        );
        assert_eq!(
            p.roundup.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            ["b", "w", "c"]
        );
        assert_eq!(p.dropped.len(), 1);
        assert!(p.held.is_empty());
    }

    #[test]
    fn rate_limit_holds_the_rest() {
        let p = plan(
            vec![
                ev("m1", GitKind::Merge, 90),
                ev("m2", GitKind::Merge, 91),
                ev("b", GitKind::NewBranch, 50),
            ],
            0,
            1,
            true,
            Pacing::default(),
        );
        assert_eq!(p.singles.len(), 1);
        assert_eq!(p.singles[0].id, "m2");
        assert!(p.roundup.is_empty());
        assert_eq!(p.held.len(), 2);
        let p = plan(
            vec![ev("m1", GitKind::Merge, 90)],
            0,
            0,
            true,
            Pacing::default(),
        );
        assert!(p.singles.is_empty() && p.held.len() == 1);
    }

    #[test]
    fn a_roundup_covers_at_most_six_branches_and_keeps_each_branch_whole() {
        let mut v = Vec::new();
        for i in 0..8 {
            let mut b = ev(&format!("b{i}"), GitKind::NewBranch, 50 - i);
            b.subject = format!("track/t{i}");
            let mut c = ev(&format!("c{i}"), GitKind::Commits, 21);
            c.subject = b.subject.clone();
            v.push(b);
            v.push(c);
        }
        let p = plan(v.clone(), 0, 5, true, Pacing::default());
        assert_eq!(p.roundup.len(), 12);
        assert_eq!(p.held.len(), 4);
        let text = speak::template_roundup(
            &p.roundup,
            &crate::when::Clock::local(Utc::now(), crate::when::DEFAULT_RELATIVE_HOURS),
            &[],
        );
        assert_eq!(
            text.matches("On the t").count() + text.matches("on the t").count(),
            6,
            "{text}"
        );
        assert!(
            text.contains("work has begun and one new commit landed"),
            "{text}"
        );
    }

    #[test]
    fn pacing_settings_are_honoured() {
        let small = |id: &str, subj: &str| {
            let mut e = ev(id, GitKind::NewBranch, 50);
            e.subject = subj.into();
            e
        };
        let two = vec![small("a", "track/a"), small("b", "track/b")];
        // Default: 3 needed, two wait.
        assert!(
            plan(two.clone(), 0, 5, false, Pacing::default())
                .roundup
                .is_empty()
        );
        // roundup_min_events = 2: they go out.
        let p2 = Pacing {
            min_events: 2,
            ..Pacing::default()
        };
        assert_eq!(plan(two.clone(), 0, 5, false, p2).roundup.len(), 2);
        // roundup_max_branches = 1: one branch now, the other waits.
        let p1 = Pacing {
            min_events: 2,
            max_branches: 1,
            ..Pacing::default()
        };
        let p = plan(two, 0, 5, false, p1);
        assert_eq!((p.roundup.len(), p.held.len()), (1, 1));
        // roundup_max_wait_minutes: flush once the oldest waited that long.
        let now = Utc::now();
        let w = Pacing {
            max_wait_minutes: 30,
            ..Pacing::default()
        };
        assert!(!w.flush(false, Some(now - Duration::minutes(29)), now));
        assert!(w.flush(false, Some(now - Duration::minutes(30)), now));
        assert!(!w.flush(false, None, now));
        assert!(w.flush(true, None, now));
        let zero = Pacing {
            max_wait_minutes: 0,
            ..Pacing::default()
        };
        assert!(zero.flush(false, Some(now), now));
    }

    #[test]
    fn a_lone_small_event_waits_unless_flushed() {
        let p = plan(
            vec![ev("b", GitKind::NewBranch, 50)],
            0,
            5,
            false,
            Pacing::default(),
        );
        assert!(p.roundup.is_empty() && p.held.len() == 1);
        let p = plan(
            vec![ev("b", GitKind::NewBranch, 50)],
            0,
            5,
            true,
            Pacing::default(),
        );
        assert_eq!(p.roundup.len(), 1);
    }

    #[test]
    fn announced_commits_are_not_repeated() {
        let now = Utc::now();
        let mut e = ev("c1", GitKind::Commits, 21);
        e.commits = vec![
            ("new".into(), "player: add volume".into()),
            ("old".into(), "player: seek".into()),
        ];
        e.count = 2;
        let mut seen = Seen::default();
        seen.commits.insert("old".into(), now);
        let f = fresh(vec![e.clone()], &seen, now);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].count, 1);
        assert_ne!(f[0].id, "c1");
        seen.commits.insert("new".into(), now);
        assert!(fresh(vec![e], &seen, now).is_empty());
    }
}
