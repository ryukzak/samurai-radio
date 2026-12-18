//! T2b: `radio-writer watch`, the long-running git news worker.
//!
//! Every `interval_seconds` it scans the local repos with the T2a collector ([`gitlog`]), keeps
//! the events it already handled in `$RADIO_HOME/state/writer/seen.json` (never re-announces one,
//! across restarts), and writes `scripts/<id>.script.json` for NEW newsworthy events:
//! merges and tags get their own `breaking` script (merges first); small events (new branches,
//! worktrees, commit batches) wait a little and go out together as one `roundup`. At most
//! `max_per_hour` scripts per hour; events under `min_score` are never announced.
//! It reports to `status/writer.status.json` and stops cleanly on SIGTERM/SIGINT.

use crate::gitlog::{self, GitEvent, GitKind, Repo};
use crate::news::{self, Gen, Origin, Script};
use crate::settings::{self, ConfigWatch, WatchSettings};
use crate::speak;
use crate::status::{self, State};
use crate::util::write_atomic;
use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Local, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Small events wait for company: a roundup goes out once this many are pending...
pub const ROUNDUP_MIN_ITEMS: usize = 3;
/// ... or once the oldest has waited this long (or on the first scan after start).
pub const ROUNDUP_WAIT_MINUTES: i64 = 10;
/// Most subjects (branches) in one roundup; the rest wait for the next one.
pub const ROUNDUP_MAX_ITEMS: usize = 6;
/// Lately aired transcripts shown to claude.
pub const RECENT_AIRED: usize = 3;
/// Status is rewritten at least this often (the contract asks for <= 30 s).
pub const STATUS_EVERY_SECS: i64 = 10;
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
    pub fn load(home: &Path) -> Result<Seen> {
        let p = state_dir(home).join("seen.json");
        match std::fs::read_to_string(&p) {
            Ok(t) => serde_json::from_str(&t).with_context(|| format!("parse {}", p.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Seen { v: 1, ..Default::default() }),
            Err(e) => Err(e).with_context(|| format!("read {}", p.display())),
        }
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
        self.written.iter().filter(|w| now - w.at < Duration::hours(1)).count()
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
        let e = if e.kind == GitKind::Commits && e.commits.iter().any(|(s, _)| seen.commits.contains_key(s)) {
            let keep: Vec<_> = e.commits.iter().filter(|(s, _)| !seen.commits.contains_key(s)).cloned().collect();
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
    /// One `breaking` script each, in this order (merges first).
    pub singles: Vec<GitEvent>,
    /// One `roundup` script for all of these (empty = none this time).
    pub roundup: Vec<GitEvent>,
    /// Under `min_score`: marked seen, never announced.
    pub dropped: Vec<GitEvent>,
    /// Waiting: rate limit reached, or small events waiting for company.
    pub held: Vec<GitEvent>,
}

/// Decide what to write now. `budget` = scripts still allowed this hour; `flush_small` = send
/// small events now even if fewer than [`ROUNDUP_MIN_ITEMS`] are pending.
pub fn plan(fresh: Vec<GitEvent>, min_score: u32, budget: usize, flush_small: bool) -> Plan {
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
    big.sort_by(|a, b| a.kind.cmp(&b.kind).then(b.score.cmp(&a.score)).then(b.ts.cmp(&a.ts)).then(a.id.cmp(&b.id)));
    small.sort_by(|a, b| b.score.cmp(&a.score).then(b.ts.cmp(&a.ts)).then(a.id.cmp(&b.id)));
    let mut budget = budget;
    for e in big {
        if budget > 0 {
            budget -= 1;
            p.singles.push(e);
        } else {
            p.held.push(e);
        }
    }
    if !small.is_empty() && budget > 0 && (flush_small || small.len() >= ROUNDUP_MIN_ITEMS) {
        // At most ROUNDUP_MAX_ITEMS subjects (branches) per roundup; all of a subject's events go together.
        let mut subjects: Vec<String> = Vec::new();
        for e in small {
            if subjects.contains(&e.subject) || subjects.len() < ROUNDUP_MAX_ITEMS {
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
    let Ok(rd) = std::fs::read_dir(home.join("aired")) else { return vec![] };
    for f in rd.flatten() {
        let p = f.path();
        if !p.to_string_lossy().ends_with(".aired.json") {
            continue;
        }
        let Ok(j) = std::fs::read_to_string(&p).map_err(|_| ()).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).map_err(|_| ())) else {
            continue;
        };
        if let (Some(at), Some(t)) = (j["aired_at"].as_str(), j["transcript"].as_str())
            && !t.trim().is_empty()
        {
            v.push((at.to_string(), t.to_string()));
        }
    }
    // RFC 3339 in one zone sorts as text; normalise via chrono to be safe.
    v.sort_by_key(|(at, _)| std::cmp::Reverse(DateTime::parse_from_rfc3339(at).map(|d| d.timestamp()).unwrap_or(0)));
    v.into_iter().take(n).map(|(_, t)| t).collect()
}

/// The intro is already queued, rendered or aired.
pub fn intro_present(home: &Path) -> bool {
    if home.join("scripts").join("station-intro.script.json").exists() || home.join("segments").join("station-intro.segment.json").exists() {
        return true;
    }
    let Ok(rd) = std::fs::read_dir(home.join("aired")) else { return false };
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
    /// The repo the worker was started in (default for `repos`).
    pub start_repo: Option<PathBuf>,
}

struct Worker {
    home: PathBuf,
    offline: bool,
    start_repo: Option<PathBuf>,
    stop: Arc<AtomicBool>,
    cfg: WatchSettings,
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
}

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
    let mut cw = ConfigWatch::new(settings::config_path(&args.home), base);
    let (cfg, note) = cw.poll().expect("first poll always yields");
    log(&note);
    let mut w = Worker {
        home: args.home.clone(),
        offline: args.offline,
        start_repo: args.start_repo,
        stop: stop.clone(),
        cfg,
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
    };
    w.set(State::Starting, format!("starting, {}", w.repo_phrase()), None);
    log(&format!("watching {} every {} s (words: {})", w.repo_list(), w.cfg.interval_seconds, w.words()));

    if w.cfg.intro_on_start && !stop.load(Ordering::SeqCst) {
        if intro_present(&w.home) {
            log("station intro already queued or aired: not rewritten");
        } else {
            w.set(State::Working, "writing: station intro".into(), Some("station-intro".into()));
            let (s, origin) = news::intro(&w.words_gen(), Utc::now());
            if !stop.load(Ordering::SeqCst) {
                w.emit(&s, origin)?;
            }
        }
    }

    let mut next_scan = Utc::now();
    while !stop.load(Ordering::SeqCst) {
        if let Some((cfg, note)) = cw.poll() {
            log(&note);
            if cfg.interval_seconds != w.cfg.interval_seconds {
                log(&format!("interval now {} s", cfg.interval_seconds));
                next_scan = w.last_scan.unwrap_or_else(Utc::now) + Duration::seconds(cfg.interval_seconds as i64);
            }
            w.cfg = cfg;
            w.refresh_idle();
        }
        let now = Utc::now();
        if now >= next_scan {
            w.scan();
            next_scan = Utc::now() + Duration::seconds(w.cfg.interval_seconds as i64);
        } else if (now - w.last_status).num_seconds() >= STATUS_EVERY_SECS {
            w.refresh_idle();
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    w.seen.save(&w.home, Utc::now())?;
    w.set(State::Stopped, format!("stopped after {} scans, {} scripts written", w.scans, w.scripts_written), None);
    log("stopped");
    Ok(())
}

impl Worker {
    fn repos(&self) -> Vec<PathBuf> {
        if self.cfg.repos.is_empty() { self.start_repo.clone().into_iter().collect() } else { self.cfg.repos.clone() }
    }

    fn repo_phrase(&self) -> String {
        match self.repos().len() {
            1 => "watching 1 repo".into(),
            n => format!("watching {n} repos"),
        }
    }

    fn repo_list(&self) -> String {
        let r: Vec<String> = self.repos().iter().map(|p| p.display().to_string()).collect();
        if r.is_empty() { "no repo".into() } else { r.join(", ") }
    }

    fn words(&self) -> &'static str {
        if self.offline || !self.cfg.use_claude { "templates" } else { "claude" }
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
        Gen {
            offline: self.offline || !self.cfg.use_claude,
            recent,
            cancel: Some(self.stop.clone()),
            target_seconds: Some(self.cfg.target_seconds),
        }
    }

    fn counters(&self) -> BTreeMap<String, f64> {
        let now = Utc::now();
        let mut c = BTreeMap::new();
        c.insert("repos".into(), self.repos().len() as f64);
        c.insert("scans".into(), self.scans as f64);
        c.insert("events_today".into(), self.events_today as f64);
        c.insert("scripts_written".into(), self.scripts_written as f64);
        c.insert("scripts_last_hour".into(), self.seen.written_last_hour(now) as f64);
        c.insert("max_per_hour".into(), self.cfg.max_per_hour as f64);
        c.insert("pending".into(), self.seen.pending.len() as f64);
        c.insert("interval_seconds".into(), self.cfg.interval_seconds as f64);
        c.insert("claude_fallbacks".into(), self.claude_fallbacks as f64);
        if let Some(t) = self.last_scan {
            c.insert("last_scan_age_seconds".into(), (now - t).num_seconds().max(0) as f64);
        }
        c
    }

    fn set(&mut self, state: State, message: String, current: Option<String>) {
        // Log state changes, not the ticking "last scan N s ago" of an idle worker.
        let changed = state != self.state || current != self.current || (state != State::Idle && message != self.message);
        self.state = state;
        self.message = message;
        self.current = current;
        if let Err(e) = status::write(&self.home, state, &self.message, &self.counters(), self.current.as_deref()) {
            log(&format!("status write failed: {e:#}"));
        }
        self.last_status = Utc::now();
        if changed {
            log(&format!("status {:?}: {}", state, self.message).to_lowercase());
        }
    }

    /// The idle line: "watching 1 repo, 11 events today, last scan 40 s ago".
    fn refresh_idle(&mut self) {
        if let Some(e) = &self.last_error {
            let msg = format!("error: {e}");
            self.set(State::Error, msg, None);
            return;
        }
        let mut m = format!("{}, {} events today", self.repo_phrase(), self.events_today);
        let hour = self.seen.written_last_hour(Utc::now());
        m.push_str(&format!(", {hour}/{} scripts this hour", self.cfg.max_per_hour));
        if !self.seen.pending.is_empty() {
            m.push_str(&format!(", {} waiting", self.seen.pending.len()));
        }
        match self.last_scan {
            Some(t) => m.push_str(&format!(", last scan {} s ago", (Utc::now() - t).num_seconds().max(0))),
            None => m.push_str(&format!(", started {} s ago", (Utc::now() - self.started).num_seconds())),
        }
        self.set(State::Idle, m, None);
    }

    /// Write one script; remember it for the rate limit.
    fn emit(&mut self, s: &Script, origin: Origin) -> Result<PathBuf> {
        let p = news::write_script(&self.home.join("scripts"), s)?;
        if origin == Origin::Template && !self.offline && self.cfg.use_claude {
            self.claude_fallbacks += 1;
        }
        let words = if origin == Origin::Claude { "words by claude" } else { "template words" };
        log(&format!("wrote {} ({}, {words})", s.id, s.kind));
        println!("{}", p.display());
        if s.id != "station-intro" {
            self.seen.written.push(Written { id: s.id.clone(), at: Utc::now(), text: s.text.clone() });
            self.scripts_written += 1;
        }
        Ok(p)
    }

    fn scan(&mut self) {
        let now = Utc::now();
        let since = now - Duration::days(self.cfg.since_days as i64);
        let repos = self.repos();
        let mut all = Vec::new();
        let mut errors = Vec::new();
        if repos.is_empty() {
            errors.push("no repo to watch: set repos in the writer settings".to_string());
        }
        for r in &repos {
            match Repo::open(r).and_then(|repo| repo.events(since, now)) {
                Ok(ev) => all.extend(ev),
                Err(e) => errors.push(format!("{}: {e:#}", r.display())),
            }
        }
        // The same event can show up from two worktrees of one repo.
        let mut ids = BTreeSet::new();
        all.retain(|e| ids.insert(e.id.clone()));
        let today = Local::now().date_naive();
        self.events_today = all.iter().filter(|e| e.ts.with_timezone(&Local).date_naive() == today).count();
        self.scans += 1;
        self.last_scan = Some(now);
        self.last_error = if errors.len() == repos.len().max(1) { errors.first().cloned() } else { None };
        for e in &errors {
            log(&format!("scan error: {e}"));
        }

        let fresh = fresh(all, &self.seen, now);
        // Pending timers: start for new small events, forget ones that vanished.
        let keys: BTreeSet<String> = fresh.iter().filter(|e| !is_big(e) && e.score >= self.cfg.min_score).map(pending_key).collect();
        self.seen.pending.retain(|k, _| keys.contains(k));
        for k in &keys {
            self.seen.pending.entry(k.clone()).or_insert(now);
        }
        let oldest = self.seen.pending.values().min().copied();
        let flush = self.scans == 1 || oldest.is_some_and(|t| now - t >= Duration::minutes(ROUNDUP_WAIT_MINUTES));
        let budget = (self.cfg.max_per_hour as usize).saturating_sub(self.seen.written_last_hour(now));
        let n_fresh = fresh.len();
        let p = plan(fresh, self.cfg.min_score, budget, flush);
        let acting = p.singles.len() + p.roundup.len() + p.dropped.len();
        if acting > 0 || p.held.len() != self.last_held {
            log(&format!(
                "scan {}: {n_fresh} new event(s): {} breaking, {} for a roundup, {} below score {}, {} waiting (budget {budget})",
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
            self.set(State::Working, format!("writing: {}", speak::headline(e)), Some(e.id.clone()));
            let (s, origin) = news::news(&self.words_gen(), e, Utc::now());
            if self.stop.load(Ordering::SeqCst) {
                break;
            }
            match self.emit(&s, origin) {
                Ok(_) => self.seen.mark(e, Utc::now()),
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
            let (s, origin) = news::roundup(&self.words_gen(), &p.roundup, Utc::now());
            self.current = Some(s.id.clone());
            if !self.stop.load(Ordering::SeqCst) {
                match self.emit(&s, origin) {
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

    fn save(&mut self) {
        if let Err(e) = self.seen.save(&self.home, Utc::now()) {
            log(&format!("state save failed: {e:#}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        );
        assert_eq!(p.singles.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["m", "t"]);
        assert_eq!(p.roundup.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["b", "w", "c"]);
        assert_eq!(p.dropped.len(), 1);
        assert!(p.held.is_empty());
    }

    #[test]
    fn rate_limit_holds_the_rest() {
        let p = plan(vec![ev("m1", GitKind::Merge, 90), ev("m2", GitKind::Merge, 91), ev("b", GitKind::NewBranch, 50)], 0, 1, true);
        assert_eq!(p.singles.len(), 1);
        assert_eq!(p.singles[0].id, "m2");
        assert!(p.roundup.is_empty());
        assert_eq!(p.held.len(), 2);
        let p = plan(vec![ev("m1", GitKind::Merge, 90)], 0, 0, true);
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
        let p = plan(v, 0, 5, true);
        assert_eq!(p.roundup.len(), 12);
        assert_eq!(p.held.len(), 4);
        let text = speak::template_roundup(&p.roundup);
        assert_eq!(text.matches("On the t").count() + text.matches("on the t").count(), 6, "{text}");
        assert!(text.contains("work has begun and one new commit landed"), "{text}");
    }

    #[test]
    fn a_lone_small_event_waits_unless_flushed() {
        let p = plan(vec![ev("b", GitKind::NewBranch, 50)], 0, 5, false);
        assert!(p.roundup.is_empty() && p.held.len() == 1);
        let p = plan(vec![ev("b", GitKind::NewBranch, 50)], 0, 5, true);
        assert_eq!(p.roundup.len(), 1);
    }

    #[test]
    fn announced_commits_are_not_repeated() {
        let now = Utc::now();
        let mut e = ev("c1", GitKind::Commits, 21);
        e.commits = vec![("new".into(), "player: add volume".into()), ("old".into(), "player: seek".into())];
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
