//! `radio-writer plan` (docs/slots-design.md section 4): fill the day's slots that are due soon.
//!
//! Per slot, soonest first: pick the candidates (empty, not locked, not merge news; a dead run's
//! planned/writing ones), check the policy (`always`; `if_news`: the inbox pool, else wait until
//! `at - 5 min`, then skip `nothing_new`; `if_due`: the repo weather changed since the last
//! weather slot today, else `nothing_changed`), check the news rules (gap, cap), then planned ->
//! writing -> (script written, no lock held) -> voicing. Every change is a locked
//! read-modify-write of the day file ([`super::day::update`]); a slot the user skipped, locked or
//! edited meanwhile keeps the user's change and the new script is deleted.
//!
//! Idempotent: a second run with nothing new writes nothing. Single instance: the run holds
//! `state/writer/plan.lock` (`flock`); a second run gets [`Busy`] (exit 3).

use super::clock::Schedule;
use super::day::{self, DayFile, Flock, Slot};
use super::program::{Programs, Running};
use super::rundown::{self, MeetingEv};
use super::speakers;
use crate::cast::{self, Station};
use crate::news::{self, Gen};
use crate::sources::Item;
use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Local, NaiveDate, NaiveTime, TimeZone, Utc};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// At most this many inbox items in one news slot.
pub const MAX_ITEMS: usize = 3;
/// Inbox items older than this are not news for a slot any more.
pub const POOL_HOURS: i64 = 24;
/// An `if_news` slot with an empty pool waits until this many minutes before `at`.
pub const NEWS_DECIDE_MINUTES: i64 = 5;
/// `if_due` slots (weather) and the retro are decided this many minutes before `at`, so they
/// tell the state of things close to airing (and the weather asks `gh` once, not every minute).
pub const LATE_DECIDE_MINUTES: i64 = 10;

/// Another `plan` holds `state/writer/plan.lock`.
#[derive(Debug)]
pub struct Busy;

impl std::fmt::Display for Busy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "already planning: another `radio-writer plan` holds the plan lock"
        )
    }
}

impl std::error::Error for Busy {}

/// How far ahead to fill.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Horizon {
    /// `lead_minutes` of [schedule].
    Lead,
    /// `--ahead MIN`.
    Ahead(u32),
    /// `--until HH:MM` (local; earlier than now = tomorrow, or on `--date`).
    Until(NaiveTime),
}

pub struct Opts {
    pub now: DateTime<Utc>,
    pub horizon: Horizon,
    /// `--slot`: only these (any time).
    pub slots: Vec<String>,
    pub regenerate: bool,
    /// With `regenerate`: keep the old script's words, change only the speaker and voice (the
    /// player's swap of a user-edited slot, docs/cast-design.md 9.3).
    pub keep_text: bool,
    pub date: Option<NaiveDate>,
    pub dry_run: bool,
    /// Template words, no model.
    pub no_llm: bool,
    /// Refresh the inbox cache when it is older than [`crate::sources::FRESH_MINUTES`].
    pub refresh: bool,
    /// Weather CI from fixture files (tests).
    pub weather_fixtures: Option<PathBuf>,
    /// The repo the command runs in, only with `--cwd-repo` (news, retro and weather when
    /// config.toml has no repos).
    pub cwd_repo: Option<PathBuf>,
    pub cancel: Option<Arc<AtomicBool>>,
}

impl Opts {
    pub fn new(now: DateTime<Utc>) -> Opts {
        Opts {
            now,
            horizon: Horizon::Lead,
            slots: vec![],
            regenerate: false,
            keep_text: false,
            date: None,
            dry_run: false,
            no_llm: false,
            refresh: true,
            weather_fixtures: None,
            cwd_repo: None,
            cancel: None,
        }
    }
}

/// What one run did.
#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct Summary {
    pub filled: usize,
    pub skipped: usize,
    pub waiting: usize,
    pub unchanged: usize,
    pub errors: usize,
    /// Dry run: the plan, one entry per slot looked at.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub plan: Vec<Value>,
}

/// The decision for one slot.
#[derive(Debug, Clone)]
enum Decision {
    Fill {
        items: Vec<Item>,
        headline: String,
        note: Option<String>,
        /// Weather: the facts fingerprint to remember.
        weather_fp: Option<String>,
    },
    Skip(&'static str, Option<String>),
    Wait(String),
}

/// The writer's private ledger (`state/writer/plan.json`): what the weather looked like when
/// each weather slot was filled (for `if_due`).
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Ledger {
    #[serde(default)]
    v: u32,
    #[serde(default)]
    weather: BTreeMap<String, String>,
}

fn ledger_path(home: &Path) -> PathBuf {
    crate::watch::state_dir(home).join("plan.json")
}

impl Ledger {
    fn load(home: &Path) -> Ledger {
        crate::util::read_state(&ledger_path(home))
    }
    fn save(&mut self, home: &Path, now: DateTime<Utc>) -> Result<()> {
        // Keep two days of weather slots (ids start with YYYYMMDD).
        let keep = (now - Duration::days(2)).format("%Y%m%d").to_string();
        self.weather.retain(|k, _| k[..8.min(k.len())] >= *keep);
        self.v = 1;
        let mut j = serde_json::to_string_pretty(self)?;
        j.push('\n');
        crate::util::write_atomic(&ledger_path(home), j.as_bytes())
    }
}

/// The slot changed while its words were written (skipped, locked, edited): no script.
#[derive(Debug)]
struct Changed;

impl std::fmt::Display for Changed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the slot changed meanwhile")
    }
}

impl std::error::Error for Changed {}

/// Withdraw a script already in the spool: `expires_at` = now (the voice skips an expired
/// script, the player never airs one).
fn withdraw(path: &Path, now: DateTime<Utc>) {
    let Ok(t) = std::fs::read_to_string(path) else {
        return;
    };
    let Ok(mut v) = serde_json::from_str::<Value>(&t) else {
        return;
    };
    v["expires_at"] = json!(day::ts(now));
    let mut j = serde_json::to_string_pretty(&v).unwrap_or_default();
    j.push('\n');
    if let Err(e) = crate::util::write_atomic(path, j.as_bytes()) {
        eprintln!("plan: withdraw {}: {e:#}", path.display());
    }
}

pub fn lock_path(home: &Path) -> PathBuf {
    crate::watch::state_dir(home).join("plan.lock")
}

/// One run, events to `sink` (the `--json-progress` objects, `"v":1` included).
pub fn run(home: &Path, opts: &Opts, sink: &mut dyn FnMut(&Value)) -> Result<Summary> {
    let sched = Schedule::load_or_last_good(home);
    if opts.regenerate && opts.slots.is_empty() {
        anyhow::bail!("--regenerate needs --slot ID");
    }
    // Single instance. A dry run only looks: it holds the lock for a moment to tell a dead
    // run's leftovers from a live one's.
    let lock = if opts.dry_run && !lock_path(home).exists() {
        None // nobody ever planned here; a dry run creates nothing
    } else {
        Flock::try_take(&lock_path(home))?
    };
    let live_other = lock.is_none() && lock_path(home).exists();
    if live_other && !opts.dry_run {
        return Err(Busy.into());
    }
    let station = read_cfg(home)
        .settings
        .cast_emit
        .then(|| Station::load_or_default(home));
    let programs = match Programs::load(home) {
        Ok(p) => Some(p),
        Err(e) => {
            crate::util::warn_once(&format!(
                "plan: [[program]]: {}; programs are off until it is fixed",
                crate::util::one_line(&format!("{e:#}"))
            ));
            None
        }
    };
    let mut p = Planner {
        home: home.to_path_buf(),
        opts,
        sched,
        programs,
        events: None,
        cur_day: None,
        live_other,
        gen_cache: None,
        pool: None,
        weather: None,
        ledger: Ledger::load(home),
        ledger_dirty: false,
        station,
        last_handoff: None,
        sum: Summary::default(),
    };
    let r = p.run_all(sink);
    if p.ledger_dirty && !opts.dry_run {
        p.ledger.save(home, opts.now)?;
    }
    drop(lock);
    r?;
    Ok(p.sum)
}

struct Planner<'a> {
    home: PathBuf,
    opts: &'a Opts,
    sched: Schedule,
    /// The presets and the user's `[[program]]` tables (`None`: a bad table; programs off).
    programs: Option<Programs>,
    /// The calendar's meetings over the program's span, read once per run (`Some(None)`: read,
    /// but the calendar could not be read).
    events: Option<Option<Vec<MeetingEv>>>,
    /// The day file the slot being written belongs to (the program routines read it).
    cur_day: Option<DayFile>,
    /// A dry run while another plan runs: its planned/writing slots are live, not leftovers.
    live_other: bool,
    gen_cache: Option<Gen>,
    /// The inbox items that may be news (not archived, not aired, not in a free script).
    pool: Option<Vec<Item>>,
    /// The repo weather now: (fingerprint, the script's inputs) or why there is none.
    weather: Option<std::result::Result<WeatherNow, String>>,
    ledger: Ledger,
    ledger_dirty: bool,
    /// Cast (docs/cast-design.md): the `[station]` cast when `[writer] cast_emit` is on.
    station: Option<Station>,
    /// The slot the last written script passes the microphone to.
    last_handoff: Option<String>,
    sum: Summary,
}

#[derive(Clone)]
struct WeatherNow {
    fp: String,
    ws: Vec<crate::weather::RepoWeather>,
    hours: u32,
    from: DateTime<Utc>,
}

fn local_date(t: DateTime<Utc>) -> NaiveDate {
    t.with_timezone(&Local).date_naive()
}

fn local_at(date: NaiveDate, t: NaiveTime) -> DateTime<Utc> {
    Local
        .from_local_datetime(&date.and_time(t))
        .earliest()
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or_else(|| date.and_time(t).and_utc())
}

fn hm(t: DateTime<Utc>) -> String {
    t.with_timezone(&Local).format("%H:%M").to_string()
}

/// "20261218-1415-news" -> 2026-12-18.
fn date_of_id(id: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(id.get(..8)?, "%Y%m%d").ok()
}

/// A breaking slot refreshes an inbox older than this.
const BREAKING_FRESH_MINUTES: i64 = 1;
/// The most items one breaking story covers.
const BREAKING_ITEMS: usize = 3;

const TAKEN: [&str; 5] = [
    day::PLANNED,
    day::WRITING,
    day::VOICING,
    day::READY,
    day::AIRED,
];

impl Planner<'_> {
    fn now(&self) -> DateTime<Utc> {
        self.opts.now
    }

    /// The dates to look at and the horizon end.
    fn dates_and_until(&self) -> (Vec<NaiveDate>, DateTime<Utc>) {
        let now = self.now();
        let today = local_date(now);
        if !self.opts.slots.is_empty() {
            let mut d: Vec<NaiveDate> = self
                .opts
                .slots
                .iter()
                .filter_map(|s| date_of_id(s))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            if d.is_empty() {
                d.push(self.opts.date.unwrap_or(today));
            }
            return (d, now);
        }
        if let Some(date) = self.opts.date {
            let until = match self.opts.horizon {
                Horizon::Until(t) => local_at(date, t),
                Horizon::Ahead(m) => now + Duration::minutes(m as i64),
                Horizon::Lead => local_at(date.succ_opt().unwrap_or(date), NaiveTime::MIN),
            };
            return (vec![date], until);
        }
        let until = match self.opts.horizon {
            Horizon::Lead => now + Duration::minutes(self.sched.lead_minutes as i64),
            Horizon::Ahead(m) => now + Duration::minutes(m as i64),
            Horizon::Until(t) => {
                let u = local_at(today, t);
                if u < now {
                    local_at(today.succ_opt().unwrap_or(today), t)
                } else {
                    u
                }
            }
        };
        let mut dates = vec![today];
        let mut d = today;
        while d < local_date(until) {
            d = d.succ_opt().unwrap_or(d);
            dates.push(d);
        }
        (dates, until)
    }

    fn run_all(&mut self, sink: &mut dyn FnMut(&Value)) -> Result<()> {
        let (dates, until) = self.dates_and_until();
        for date in dates {
            self.run_day(date, until, sink)?;
            if self.cancelled() {
                break;
            }
        }
        let mut done = json!({"v": 1, "event": "done"});
        let s = serde_json::to_value(&self.sum)?;
        if let (Some(d), Some(s)) = (done.as_object_mut(), s.as_object()) {
            for (k, v) in s {
                if k != "plan" {
                    d.insert(k.clone(), v.clone());
                }
            }
        }
        sink(&done);
        Ok(())
    }

    fn cancelled(&self) -> bool {
        self.opts
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(std::sync::atomic::Ordering::SeqCst))
    }

    /// Open the day (re-expand on a new clock, recover a dead run's leftovers); in a dry run
    /// all of it in memory.
    fn open_day(&mut self, date: NaiveDate) -> Result<DayFile> {
        let now = self.now();
        let sched = self.sched.clone();
        let recover = !self.live_other;
        let peek = day::read(&self.home, date)?;
        let today = local_date(now) == date;
        // The day before: a program across midnight still on air (no second auto start).
        let prev = match (&self.programs, today, date.pred_opt()) {
            (Some(_), true, Some(p)) => day::read(&self.home, p).ok().flatten(),
            _ => None,
        };
        self.load_events(peek.as_ref(), prev.as_ref(), date);
        let programs = self.programs.clone();
        let events = self.events.clone().flatten();
        let station = self.station.clone();
        let mut auto: Option<Running> = None;
        let mut fix = |d: &mut DayFile| {
            match &programs {
                Some(ps) => {
                    if today {
                        auto = rundown::auto_open(d, prev.as_ref(), ps, now, &Local);
                    }
                    let ctx = rundown::Ctx {
                        sched: &sched,
                        programs: ps,
                        tz: &Local,
                        now,
                        events: events.as_deref(),
                    };
                    rundown::refresh(d, &ctx);
                }
                None => {
                    sched.reexpand(d, &Local, now);
                }
            }
            if recover {
                for s in d.slots.iter_mut() {
                    if matches!(s.state.as_str(), day::PLANNED | day::WRITING) && !s.locked {
                        s.clear();
                        s.note = Some("a writer run stopped while working on it".into());
                    }
                }
            }
            if let Some(st) = &station {
                cast_pass(d, st, programs.as_ref());
            }
        };
        if self.opts.dry_run {
            let mut d = day::read(&self.home, date)?.unwrap_or_else(|| sched.new_day(date, &Local));
            fix(&mut d);
            Ok(d)
        } else {
            let (d, _) = day::update(&self.home, date, now, || sched.new_day(date, &Local), fix)?;
            // An auto start across midnight: its other dates carry it too (as `program start`
            // writes them), so the day after does not auto-start it a second time.
            if let (Some(r), Some(ps)) = (auto, &self.programs) {
                let ctx = rundown::Ctx {
                    sched: &sched,
                    programs: ps,
                    tz: &Local,
                    now,
                    events: None,
                };
                for other in r.dates(&Local).into_iter().filter(|x| *x != date) {
                    day::update(
                        &self.home,
                        other,
                        now,
                        || sched.new_day(other, &Local),
                        |o| {
                            if !o.program.as_ref().is_some_and(|p| p.on_air(now)) {
                                o.program = Some(r.day_program("auto"));
                                rundown::refresh(o, &ctx);
                            }
                        },
                    )?;
                }
            }
            Ok(d)
        }
    }

    /// The calendar's meetings over the span of the day's program (or the auto program about
    /// to start), once per run; only when it plans meeting silences.
    fn load_events(&mut self, peek: Option<&DayFile>, prev: Option<&DayFile>, date: NaiveDate) {
        if self.events.is_some() {
            return;
        }
        let Some(ps) = &self.programs else { return };
        let now = self.now();
        let fresh;
        let d = match peek {
            Some(d) => d,
            None => {
                fresh = self.sched.new_day(date, &Local);
                &fresh
            }
        };
        let r = rundown::running_of(d, ps, &Local)
            .or_else(|| rundown::auto_start(d, prev, ps, now, &Local));
        let Some(r) = r else { return };
        if r.prog.meetings != "silence" {
            return;
        }
        let cfg = read_cfg(&self.home).calendar;
        self.events = Some(rundown::read_meetings(
            &cfg,
            r.started_at - Duration::hours(1),
            r.end(),
        ));
    }

    /// The running program of a day file.
    fn running(&self, d: &DayFile) -> Option<Running> {
        rundown::running_of(d, self.programs.as_ref()?, &Local)
    }

    /// P6.4 at plan time: the hour of `slot` with its estimate added fits its cap, else the
    /// lowest-priority talk is dropped (others are written to the day file at once). Returns
    /// the skip for the slot itself when it is the one dropped.
    fn talk_cap(&mut self, date: NaiveDate, slot: &Slot, d: &DayFile) -> Result<Option<String>> {
        let Some(r) = self.running(d) else {
            return Ok(None);
        };
        let Some(at) = slot.at_utc() else {
            return Ok(None);
        };
        if slot.program.is_none() || !r.inside(at) {
            return Ok(None);
        }
        let h = rundown::hour_of(&Local, at);
        let mut probe = d.clone();
        let dropped = rundown::fit_hour(&mut probe, &r, &Local, h, self.opts.now, Some(slot));
        if dropped {
            let cap = r.talk_cap_seconds(at);
            let talk = rundown::hour_talk(d, &r, &Local, h);
            return Ok(Some(format!(
                "the hour has {}:{:02} of {}:{:02} talk",
                talk as i64 / 60,
                talk as i64 % 60,
                cap as i64 / 60,
                cap as i64 % 60
            )));
        }
        if probe != *d && !self.opts.dry_run {
            let slot = slot.clone();
            let now = self.opts.now;
            self.update(date, |dd| {
                rundown::fit_hour(dd, &r, &Local, h, now, Some(&slot));
            })?;
        }
        Ok(None)
    }

    fn is_candidate(&self, s: &Slot) -> bool {
        if s.origin == "merge" {
            return false;
        }
        if self.opts.regenerate {
            return true;
        }
        if s.locked {
            return false;
        }
        match s.state.as_str() {
            day::EMPTY => true,
            // Fill now on a skipped or missed slot: the user asked.
            day::SKIPPED | day::MISSED => !self.opts.slots.is_empty(),
            _ => false,
        }
    }

    fn run_day(
        &mut self,
        date: NaiveDate,
        until: DateTime<Utc>,
        sink: &mut dyn FnMut(&Value),
    ) -> Result<()> {
        let now = self.now();
        let mut d = self.open_day(date)?;
        let in_range = |s: &Slot| -> bool {
            if !self.opts.slots.is_empty() {
                return self.opts.slots.contains(&s.id);
            }
            s.at_utc().is_some_and(|a| {
                // A meeting reminder written late (the meeting showed up, or the program
                // started, less than its lead before the meeting) still airs until the
                // meeting starts: the player airs a late hard slot at once.
                let last = match s.routine.as_deref() {
                    Some("meeting_before") => s
                        .block_id
                        .as_deref()
                        .and_then(|b| d.block(b))
                        .and_then(|b| b.start())
                        .filter(|bs| *bs > a)
                        .unwrap_or(a + s.window()),
                    _ => a + s.window(),
                };
                last >= now && a <= until
            })
        };
        let ids: Vec<String> = d
            .slots
            .iter()
            .filter(|s| in_range(s))
            .map(|s| s.id.clone())
            .collect();
        for want in &self.opts.slots {
            if date_of_id(want).is_none_or(|x| x == date) && !d.slots.iter().any(|s| &s.id == want)
            {
                anyhow::bail!(
                    "no slot {want} in {}",
                    day::path(&self.home, date).display()
                );
            }
        }
        let cands: Vec<String> = ids
            .iter()
            .filter(|id| d.slot(id).is_some_and(|s| self.is_candidate(s)))
            .cloned()
            .collect();
        sink(
            &json!({"v": 1, "event": "start", "date": d.date, "until": day::ts(until),
                     "slots": cands.len()}),
        );
        self.sum.unchanged += ids.len() - cands.len();
        for id in ids.iter().filter(|i| !cands.contains(i)) {
            if let Some(s) = d.slot(id) {
                self.dry_row(s, "unchanged", json!({}));
            }
        }
        for id in cands {
            if self.cancelled() {
                break;
            }
            if !self.opts.dry_run {
                d = day::read(&self.home, date)?.unwrap_or(d);
            }
            let Some(slot) = d.slot(&id).cloned() else {
                continue;
            };
            if !self.is_candidate(&slot) {
                self.sum.unchanged += 1;
                continue;
            }
            let mut decision = match self.decide(&slot, &d) {
                Ok(x) => x,
                Err(e) => Decision::Skip(
                    "failed",
                    Some(crate::util::truncate(&format!("{e:#}"), 300)),
                ),
            };
            if matches!(decision, Decision::Fill { .. })
                && !self.opts.regenerate
                && self.opts.slots.is_empty()
                && let Some(note) = self.talk_cap(date, &slot, &d)?
            {
                decision = Decision::Skip("talk_cap", Some(note));
            }
            self.cur_day = Some(d.clone());
            match decision {
                Decision::Wait(why) => {
                    self.sum.waiting += 1;
                    sink(
                        &json!({"v": 1, "event": "slot", "id": id, "state": slot.state, "wait": why}),
                    );
                    self.dry_row(&slot, "wait", json!({"wait": why}));
                }
                Decision::Skip(reason, note) => {
                    self.sum.skipped += 1;
                    if reason == "failed" {
                        self.sum.errors += 1;
                    }
                    let mut ev = json!({"v": 1, "event": "slot", "id": id, "state": day::SKIPPED,
                                        "reason": reason});
                    if let Some(n) = &note {
                        ev["note"] = json!(n);
                    }
                    sink(&ev);
                    self.dry_row(&slot, "skip", json!({"reason": reason, "note": note}));
                    if self.opts.dry_run {
                        continue;
                    }
                    let regen = self.opts.regenerate;
                    let (nd, _) = self.update(date, |dd| {
                        if let Some(s) = dd.slot_mut(&id)
                            && (regen || (!s.locked && s.state == slot.state))
                        {
                            if regen {
                                // A failed regenerate leaves the slot as it was.
                                s.note = note.clone();
                            } else {
                                s.clear();
                                s.state = day::SKIPPED.into();
                                s.reason = Some(reason.into());
                                s.note = note.clone();
                            }
                        }
                    })?;
                    d = nd;
                }
                Decision::Fill {
                    items,
                    headline,
                    note,
                    weather_fp,
                } => {
                    let srcs: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
                    if self.opts.dry_run {
                        self.sum.filled += 1;
                        sink(
                            &json!({"v": 1, "event": "slot", "id": id, "state": day::PLANNED,
                                     "headline": headline, "source_ids": srcs}),
                        );
                        self.dry_row(
                            &slot,
                            "fill",
                            json!({"headline": headline, "source_ids": srcs, "note": note}),
                        );
                        // Later slots of this run see these items as taken.
                        if let Some(s) = d.slot_mut(&id) {
                            s.state = day::PLANNED.into();
                            s.source_ids = srcs;
                        }
                        continue;
                    }
                    d = self.fill(date, &slot, items, headline, note, weather_fp, sink)?;
                }
            }
        }
        Ok(())
    }

    fn dry_row(&mut self, s: &Slot, action: &str, extra: Value) {
        if !self.opts.dry_run {
            return;
        }
        let mut v = json!({"id": s.id, "at": s.at, "local": s.local_hm(), "kind": s.kind,
                           "state": s.state, "action": action, "locked": s.locked});
        if let Some(r) = &s.routine {
            v["routine"] = json!(r);
        }
        if let (Some(o), Value::Object(x)) = (v.as_object_mut(), extra) {
            for (k, val) in x {
                if !val.is_null() {
                    o.insert(k, val);
                }
            }
        }
        self.sum.plan.push(v);
    }

    fn update(&self, date: NaiveDate, f: impl FnOnce(&mut DayFile)) -> Result<(DayFile, bool)> {
        let sched = self.sched.clone();
        day::update(
            &self.home,
            date,
            self.now(),
            || sched.new_day(date, &Local),
            f,
        )
    }

    // ------------------------------------------------------------ policies

    fn decide(&mut self, s: &Slot, d: &DayFile) -> Result<Decision> {
        let now = self.now();
        let at = s.at_utc().context("slot without a valid at")?;
        let asked = !self.opts.slots.is_empty();
        if self.opts.regenerate {
            return self.decide_regen(s, d);
        }
        if s.kind == "routine" && s.routine.as_deref() == Some("reminder") && s.brief.is_none() {
            return Ok(Decision::Skip(
                "failed",
                Some("reminder slots come from the calendar; nothing to write".into()),
            ));
        }
        match s.routine.as_deref() {
            // The welcome back says what waited and the next news: decided close to the end.
            Some("meeting_after")
                if !asked && now < at - Duration::minutes(LATE_DECIDE_MINUTES) =>
            {
                return Ok(Decision::Wait(format!(
                    "decides at {}",
                    hm(at - Duration::minutes(LATE_DECIDE_MINUTES))
                )));
            }
            Some("tease") => {
                let items = self.tease_items(s, d);
                if items.is_empty() {
                    let decide = at - Duration::minutes(NEWS_DECIDE_MINUTES);
                    if now < decide && !asked {
                        return Ok(Decision::Wait(format!(
                            "decides at {}: nothing later yet",
                            hm(decide)
                        )));
                    }
                    return Ok(Decision::Skip("nothing_new", Some("nothing later".into())));
                }
                return Ok(Decision::Fill {
                    items: vec![],
                    headline: crate::util::truncate(
                        &format!(
                            "later: {}",
                            items
                                .iter()
                                .map(|l| format!("{} {}", l.what, l.at.format("%H:%M")))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                        160,
                    ),
                    note: None,
                    weather_fp: None,
                });
            }
            _ => {}
        }
        // Breaking news: the newest items of the repo the user works in now (the focus); with
        // a brief (the station's own "updated" news), the brief is the story.
        if s.kind == "breaking" && s.source_ids.is_empty() && s.brief.is_none() {
            return Ok(self.decide_breaking(d));
        }
        let policy = s.policy();
        let late_kind = s.kind == "retro" || policy == "if_due";
        if late_kind && !asked && now < at - Duration::minutes(LATE_DECIDE_MINUTES) {
            return Ok(Decision::Wait(format!(
                "decides at {}",
                hm(at - Duration::minutes(LATE_DECIDE_MINUTES))
            )));
        }
        match policy.as_str() {
            "if_news" => {
                let max = self.max_items(s, d);
                let (items, folded) = self.pool_for(d, max);
                if items.is_empty() {
                    let decide = at - Duration::minutes(NEWS_DECIDE_MINUTES);
                    if now < decide && !asked {
                        return Ok(Decision::Wait(format!(
                            "decides at {}: nothing new yet",
                            hm(decide)
                        )));
                    }
                    return Ok(Decision::Skip("nothing_new", None));
                }
                if s.kind == "news"
                    && let Some((reason, note)) = self.news_rules(s, d)
                {
                    return Ok(Decision::Skip(reason, Some(note)));
                }
                let headline = crate::util::truncate(
                    &items
                        .iter()
                        .map(|i| i.title.as_str())
                        .collect::<Vec<_>>()
                        .join("; "),
                    160,
                );
                let note = (!folded.is_empty())
                    .then(|| format!("covers stories from {}", folded.join(", ")));
                Ok(Decision::Fill {
                    items,
                    headline,
                    note,
                    weather_fp: None,
                })
            }
            "if_due" => {
                if s.routine.as_deref() != Some("weather") {
                    return Ok(Decision::Fill {
                        items: vec![],
                        headline: self.plain_headline(s),
                        note: None,
                        weather_fp: None,
                    });
                }
                let w = match self.weather_now() {
                    Ok(w) => w,
                    Err(why) => return Ok(Decision::Skip("failed", Some(why))),
                };
                let last = d
                    .slots
                    .iter()
                    .filter(|x| {
                        x.routine.as_deref() == Some("weather")
                            && x.id != s.id
                            // A program's first weather always fills.
                            && (s.program.is_none() || x.program == s.program)
                            && matches!(x.state.as_str(), day::VOICING | day::READY | day::AIRED)
                            && x.at_utc() < s.at_utc()
                    })
                    .filter_map(|x| self.ledger.weather.get(&x.id))
                    .next_back();
                if last == Some(&w.fp) && !asked {
                    return Ok(Decision::Skip("nothing_changed", None));
                }
                Ok(Decision::Fill {
                    items: vec![],
                    headline: crate::weather::headline(&w.ws),
                    note: None,
                    weather_fp: Some(w.fp),
                })
            }
            _ => Ok(Decision::Fill {
                items: vec![],
                headline: self.plain_headline(s),
                note: None,
                weather_fp: None,
            }),
        }
    }

    fn decide_regen(&mut self, s: &Slot, d: &DayFile) -> Result<Decision> {
        let mut items = vec![];
        if !s.source_ids.is_empty()
            && let Some(cache) = crate::sources::read_cache(&self.home)
        {
            items = crate::compose::pick(&cache, &s.source_ids).unwrap_or_default();
        }
        if items.is_empty() && s.policy() == "if_news" && s.brief.is_none() {
            let max = self.max_items(s, d);
            items = self.pool_for(d, max).0;
            if items.is_empty() {
                return Ok(Decision::Skip(
                    "nothing_new",
                    Some("regenerate: no inbox items".into()),
                ));
            }
        }
        let mut fp = None;
        let mut headline = self.plain_headline(s);
        if s.routine.as_deref() == Some("weather") {
            match self.weather_now() {
                Ok(w) => {
                    headline = crate::weather::headline(&w.ws);
                    fp = Some(w.fp);
                }
                Err(why) => return Ok(Decision::Skip("failed", Some(why))),
            }
        }
        if !items.is_empty() {
            headline = crate::util::truncate(
                &items
                    .iter()
                    .map(|i| i.title.as_str())
                    .collect::<Vec<_>>()
                    .join("; "),
                160,
            );
        }
        Ok(Decision::Fill {
            items,
            headline,
            note: None,
            weather_fp: fp,
        })
    }

    /// The news style of a program slot (`brief` / `roundup`), `None` outside a program.
    fn news_style(&self, s: &Slot, d: &DayFile) -> Option<String> {
        s.program.as_ref()?;
        let r = self.running(d)?;
        let at = s.at_utc()?;
        r.inside(at).then(|| r.settings_at(at).news_style.clone())
    }

    /// Stories in one news slot: brief 2, roundup 5, else [`MAX_ITEMS`].
    fn max_items(&self, s: &Slot, d: &DayFile) -> usize {
        match self.news_style(s, d).as_deref() {
            Some("brief") => 2,
            Some("roundup") => 5,
            _ => MAX_ITEMS,
        }
    }

    /// The talk estimate of a slot (P6.4).
    fn estimate(&self, s: &Slot) -> f64 {
        let style = self
            .cur_day
            .as_ref()
            .and_then(|d| self.news_style(s, d))
            .unwrap_or_else(|| "brief".into());
        rundown::estimate(s, &style)
    }

    /// "What's on later" (P6.3): the live meetings and the notable slots (weather, retro) in
    /// the next 3 hours after the tease, inside the program.
    fn tease_items(&self, s: &Slot, d: &DayFile) -> Vec<crate::progwords::Later> {
        use crate::progwords::Later;
        let Some(at) = s.at_utc() else { return vec![] };
        let until = at + Duration::hours(3);
        let end = self.running(d).map(|r| r.end()).unwrap_or(until);
        let until = until.min(end + Duration::minutes(1));
        let local = |t: DateTime<Utc>| t.with_timezone(&Local).naive_local();
        let mut v: Vec<(DateTime<Utc>, Later)> = vec![];
        for b in d.blocks.iter().filter(|b| b.kind == "meeting" && b.live()) {
            let Some(bs) = b.start() else { continue };
            if bs > at && bs < until {
                let what = match &b.title {
                    Some(t) => format!("your {t}"),
                    None => "a meeting".into(),
                };
                v.push((
                    bs,
                    Later {
                        what,
                        at: local(bs),
                    },
                ));
            }
        }
        for x in &d.slots {
            let Some(xa) = x.at_utc() else { continue };
            if xa <= at || xa >= until || matches!(x.state.as_str(), "skipped" | "missed") {
                continue;
            }
            let what = match (x.kind.as_str(), x.routine.as_deref()) {
                ("routine", Some("weather")) => "the repo weather".to_string(),
                ("retro", _) => format!(
                    "the {} retro",
                    x.label.as_deref().unwrap_or("end of day").replace(' ', "-")
                ),
                _ => continue,
            };
            v.push((
                xa,
                Later {
                    what,
                    at: local(xa),
                },
            ));
        }
        v.sort_by_key(|a| a.0);
        v.into_iter().map(|(_, l)| l).take(4).collect()
    }

    fn plain_headline(&self, s: &Slot) -> String {
        if let Some(b) = &s.brief {
            return crate::util::truncate(b, 160);
        }
        if let Some(l) = &s.label {
            return l.clone();
        }
        match (&s.kind[..], &s.routine) {
            ("retro", _) => "end of day retro".into(),
            (_, Some(r)) => r.replace('_', " "),
            (k, None) => k.into(),
        }
    }

    /// The pool for a news slot of day `d`: items not in any slot of the day that is
    /// planned..aired. Also the times of the skipped / missed slots whose items it takes (the
    /// fold).
    /// A breaking slot: an inbox at most a minute old, then the newest items of the focus repo
    /// (ones no other slot took first, else any of the last hours). Nothing there: skipped, so
    /// no filler airs as "breaking".
    fn decide_breaking(&mut self, d: &DayFile) -> Decision {
        let now = self.now();
        let cfg = read_cfg(&self.home);
        let focus =
            crate::focus::resolve_cfg(&self.home, &cfg, self.opts.cwd_repo.as_deref(), None, now);
        let Some(name) = focus.name.clone() else {
            return Decision::Skip(
                "nothing_new",
                Some(format!("no breaking news: {}", focus.why())),
            );
        };
        let fresh = crate::sources::read_cache(&self.home)
            .is_some_and(|c| now - c.fetched_at <= Duration::minutes(BREAKING_FRESH_MINUTES));
        if !fresh && self.opts.refresh && !self.opts.dry_run {
            // Forget the loaded pool: it is read again from the refreshed inbox.
            self.pool = None;
            if let Err(e) = self.refresh_inbox() {
                eprintln!("plan: inbox refresh failed ({e:#}); using the cached inbox");
            }
        }
        let pool = self.pool().clone();
        let taken: BTreeSet<&str> = d
            .slots
            .iter()
            .filter(|x| TAKEN.contains(&x.state.as_str()))
            .flat_map(|x| x.source_ids.iter().map(String::as_str))
            .collect();
        let mut mine: Vec<Item> = pool
            .into_iter()
            .filter(|i| i.repo.as_deref().is_some_and(|r| focus.allows_label(r)))
            .collect();
        mine.sort_by_key(|i| std::cmp::Reverse(i.at));
        let untaken: Vec<Item> = mine
            .iter()
            .filter(|i| !taken.contains(i.id.as_str()))
            .take(BREAKING_ITEMS)
            .cloned()
            .collect();
        let items = if untaken.is_empty() {
            mine.into_iter().take(BREAKING_ITEMS).collect()
        } else {
            untaken
        };
        if items.is_empty() {
            return Decision::Skip(
                "nothing_new",
                Some(format!("nothing new in {name} in the last {POOL_HOURS} h")),
            );
        }
        let headline = crate::util::truncate(
            &items
                .iter()
                .map(|i| i.title.as_str())
                .collect::<Vec<_>>()
                .join("; "),
            160,
        );
        Decision::Fill {
            items,
            headline,
            note: Some(format!(
                "breaking news from {name} ({})",
                focus.how.as_str()
            )),
            weather_fp: None,
        }
    }

    fn pool_for(&mut self, d: &DayFile, max: usize) -> (Vec<Item>, Vec<String>) {
        let pool = self.pool().clone();
        let taken: BTreeSet<&str> = d
            .slots
            .iter()
            .filter(|s| TAKEN.contains(&s.state.as_str()))
            .flat_map(|s| s.source_ids.iter().map(String::as_str))
            .collect();
        let items: Vec<Item> = pool
            .into_iter()
            .filter(|i| !taken.contains(i.id.as_str()))
            .take(max)
            .collect();
        let mut folded: Vec<String> = d
            .slots
            .iter()
            .filter(|s| matches!(s.state.as_str(), day::SKIPPED | day::MISSED))
            .filter(|s| items.iter().any(|i| s.source_ids.contains(&i.id)))
            .map(|s| s.local_hm())
            .collect();
        folded.dedup();
        (items, folded)
    }

    fn pool(&mut self) -> &Vec<Item> {
        if self.pool.is_none() {
            self.pool = Some(self.load_pool());
        }
        self.pool.as_ref().expect("pool")
    }

    fn load_pool(&self) -> Vec<Item> {
        let now = self.now();
        let mut cache = crate::sources::read_cache(&self.home);
        let stale = cache
            .as_ref()
            .is_none_or(|c| now - c.fetched_at > Duration::minutes(crate::sources::FRESH_MINUTES));
        if stale && self.opts.refresh && !self.opts.dry_run {
            match self.refresh_inbox() {
                Ok(Some(c)) => cache = Some(c),
                Ok(None) => {}
                Err(e) => eprintln!("plan: inbox refresh failed ({e:#}); using the cached inbox"),
            }
        }
        let Some(mut c) = cache else { return vec![] };
        crate::sources::annotate(&mut c.items, &self.home, now);
        crate::sources::sort(&mut c.items);
        let since = now - Duration::hours(POOL_HOURS);
        c.items
            .into_iter()
            .filter(|i| i.state != "archived" && i.at >= since && i.at <= now)
            // Aired anywhere, or already in a script that is not a slot's (the slot ones are
            // judged by the day file, so a missed slot's items fold into the next one).
            .filter(|i| {
                !i.used_in.iter().any(|u| {
                    u.aired_at.is_some()
                        || u.script.as_deref().is_some_and(|s| !s.starts_with("slot-"))
                })
            })
            .collect()
    }

    fn refresh_inbox(&self) -> Result<Option<crate::sources::ItemsFile>> {
        let cfg = read_cfg(&self.home);
        let t = crate::sources::targets(&cfg, self.opts.cwd_repo.as_deref());
        if t.is_empty() {
            return Ok(None);
        }
        let gh = crate::sources::gh_status(self.opts.no_llm);
        let now = self.now();
        Ok(Some(crate::sources::refresh(
            &self.home,
            &t,
            &gh,
            crate::sources::default_since(now),
            now,
        )?))
    }

    fn weather_now(&mut self) -> std::result::Result<WeatherNow, String> {
        if self.weather.is_none() {
            self.weather = Some(self.gather_weather());
        }
        self.weather.clone().expect("weather")
    }

    fn gather_weather(&self) -> std::result::Result<WeatherNow, String> {
        use crate::weather;
        let wc = read_cfg(&self.home);
        let mut entries = wc.repos.clone();
        if entries.is_empty()
            && let Some(r) = &self.opts.cwd_repo
        {
            entries.push(weather::entry_for_dir(r));
        }
        if entries.is_empty() {
            return Err("no repos for the weather: add [[writer.repos]] to config.toml".into());
        }
        let now = self.now();
        let hours = wc.settings.weather_window_hours.max(1);
        let from = now - Duration::hours(hours as i64);
        let fx = self.opts.weather_fixtures.clone().map(weather::FixtureCi);
        let ci: Option<&dyn weather::CiSource> = match &fx {
            Some(f) => Some(f),
            None if !self.opts.no_llm && weather::gh_available() => Some(&weather::GhCi),
            None => None,
        };
        let ws = weather::gather(&entries, ci, from, now);
        let fp = ws
            .iter()
            .map(|w| format!("{}: {}", w.name, w.facts()))
            .collect::<Vec<_>>()
            .join("\n");
        Ok(WeatherNow {
            fp,
            ws,
            hours,
            from,
        })
    }

    /// The news rules (design 4.3): a news airing near enough that no point of the window is
    /// `news_min_gap_minutes` from it, or the hour already full.
    fn news_rules(&self, s: &Slot, d: &DayFile) -> Option<(&'static str, String)> {
        let at = s.at_utc()?;
        let others: Vec<(DateTime<Utc>, &Slot)> = d
            .slots
            .iter()
            .filter(|x| x.id != s.id && x.kind == "news" && x.origin != "breaking")
            .filter(|x| TAKEN.contains(&x.state.as_str()))
            .filter_map(|x| Some((x.aired_utc().or(x.at_utc())?, x)))
            .collect();
        let gap = Duration::minutes(self.sched.news_min_gap_minutes as i64);
        if gap > Duration::zero() {
            let end = at + s.window();
            let mut iv: Vec<(DateTime<Utc>, DateTime<Utc>)> =
                others.iter().map(|(t, _)| (*t - gap, *t + gap)).collect();
            iv.sort();
            let mut cur = at;
            let mut free = None;
            for (lo, hi) in &iv {
                if *hi <= cur {
                    continue;
                }
                if *lo >= cur {
                    free = Some(cur);
                    break;
                }
                cur = *hi;
            }
            // A free point past the window end is no free point (intervals can chain past it).
            if free.unwrap_or(cur) > end {
                let near = others
                    .iter()
                    .filter(|(t, _)| (*t - at).abs() < gap + s.window())
                    .map(|(t, x)| {
                        let what = if x.origin == "merge" {
                            "merge news"
                        } else {
                            "news"
                        };
                        format!("{what} at {}", hm(*t))
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                return Some(("news_gap", format!("too close to {near}")));
            }
        }
        let cap = self.sched.news_max_per_hour as usize;
        let hour = Duration::minutes(60);
        for k in 0..60 {
            let start = at - Duration::minutes(59) + Duration::minutes(k);
            let n = others
                .iter()
                .filter(|(t, _)| *t >= start && *t < start + hour)
                .count();
            if n >= cap {
                return Some((
                    "news_cap",
                    format!("{n} news already within an hour of {}", hm(at)),
                ));
            }
        }
        None
    }

    // ------------------------------------------------------------ writing

    fn generator(&mut self) -> &Gen {
        if self.gen_cache.is_none() {
            let s = read_cfg(&self.home).settings;
            let mut g = Gen::from_settings(&s, self.opts.no_llm);
            let scripts = self.home.join("scripts");
            if !g.offline {
                g.recent = crate::watch::recent_words(
                    &self.home,
                    Some(&scripts),
                    crate::watch::RECENT_AIRED,
                );
            }
            g.cancel = self.opts.cancel.clone();
            self.gen_cache = Some(g);
        }
        self.gen_cache.as_ref().expect("gen")
    }

    #[allow(clippy::too_many_arguments)]
    fn fill(
        &mut self,
        date: NaiveDate,
        slot: &Slot,
        items: Vec<Item>,
        headline: String,
        note: Option<String>,
        weather_fp: Option<String>,
        sink: &mut dyn FnMut(&Value),
    ) -> Result<DayFile> {
        let id = slot.id.clone();
        let regen = self.opts.regenerate;
        let srcs: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
        let was = slot.state.clone();
        let est = self.estimate(slot);
        let station = self.station.clone();
        let programs = self.programs.clone();
        if !regen {
            // planned, then writing (two writes: a reader sees each step).
            let mut ok = false;
            self.update(date, |d| {
                if let Some(s) = d.slot_mut(&id)
                    && !s.locked
                    && s.state == was
                {
                    s.clear();
                    s.state = day::PLANNED.into();
                    s.source_ids = srcs.clone();
                    s.headline = Some(headline.clone());
                    s.note = note.clone();
                    if s.program.is_some() {
                        s.seconds = Some(est);
                    }
                    ok = true;
                }
                // Cast: a planned slot is talk now (a roundup with 3+ stories becomes a duet).
                if ok && let Some(st) = &station {
                    cast_pass(d, st, programs.as_ref());
                }
            })?;
            if !ok {
                self.sum.unchanged += 1;
                return Ok(self.update(date, |_| {})?.0);
            }
            sink(
                &json!({"v": 1, "event": "slot", "id": id, "state": day::PLANNED, "headline": headline,
                         "source_ids": srcs}),
            );
            self.update(date, |d| {
                if let Some(s) = d.slot_mut(&id)
                    && s.state == day::PLANNED
                    && !s.locked
                {
                    s.state = day::WRITING.into();
                }
            })?;
        }
        sink(
            &json!({"v": 1, "event": "slot", "id": id, "state": day::WRITING, "headline": headline}),
        );
        self.last_handoff = None;
        let made = self.write_script(date, slot, &items);
        let made = match made {
            Ok(m) => m,
            Err(e) if e.is::<Changed>() => {
                // The user skipped, locked or edited it while we wrote: theirs wins, and no
                // script reached the spool.
                self.sum.unchanged += 1;
                let (d, _) = self.update(date, |_| {})?;
                sink(&json!({"v": 1, "event": "slot", "id": id,
                             "state": d.slot(&id).map(|s| s.state.clone()),
                             "note": "changed meanwhile; the new script was discarded"}));
                return Ok(d);
            }
            Err(e) => {
                let msg = crate::util::truncate(&format!("{e:#}"), 300);
                self.sum.errors += 1;
                self.sum.skipped += 1;
                sink(
                    &json!({"v": 1, "event": "slot", "id": id, "state": day::SKIPPED,
                             "reason": "failed", "note": msg}),
                );
                let (d, _) = self.update(date, |d| {
                    if let Some(s) = d.slot_mut(&id) {
                        if regen {
                            s.note = Some(msg.clone());
                        } else if s.state == day::WRITING && !s.locked {
                            s.clear();
                            s.state = day::SKIPPED.into();
                            s.reason = Some("failed".into());
                            s.note = Some(msg.clone());
                        }
                    }
                })?;
                return Ok(d);
            }
        };
        let title = made.title.clone().unwrap_or(headline.clone());
        let mut kept = false;
        let cast_on = self.station.is_some();
        let handoff = self.last_handoff.clone();
        let mut dropped_handoff = None;
        let (d, _) = self.update(date, |d| {
            // A hand-off to a slot read by the same speaker is not one (a `--keep-text` swap
            // of the source): drop it, so the day file stays valid.
            let me = d.slot(&id).and_then(|s| s.speaker.clone());
            let handoff = handoff.clone().filter(|t| {
                let same = me.is_some() && d.slot(t).and_then(|x| x.speaker.clone()) == me;
                if same {
                    dropped_handoff = Some(t.clone());
                }
                !same
            });
            let Some(s) = d.slot_mut(&id) else { return };
            if cast_on && (regen || (s.state == day::WRITING && !s.locked)) {
                s.handoff_to = handoff;
            }
            if regen {
                s.script_id = Some(made.id.clone());
                s.headline = Some(crate::util::truncate(&title, 160));
                s.source_ids = srcs.clone();
                s.reason = None;
                if s.state == day::AIRED {
                    // Got again after it aired: a new version to listen to; the slot stays
                    // aired (it never airs a second time by itself).
                    s.note = Some("written again after it aired".into());
                } else if s.state != day::READY {
                    s.state = day::VOICING.into();
                    s.aired_at = None;
                }
                kept = true;
            } else if s.state == day::WRITING && !s.locked {
                s.state = day::VOICING.into();
                s.script_id = Some(made.id.clone());
                s.headline = Some(crate::util::truncate(&title, 160));
                kept = true;
            }
        })?;
        if kept && let Some(t) = &dropped_handoff {
            // Kept words still say the old hand-off line (cast design 9.3: only the voice
            // changes); the slot no longer claims it.
            eprintln!(
                "plan: {id}: hand-off to {t} dropped (same speaker now); the kept text may still name the old co-host"
            );
        }
        if kept {
            self.sum.filled += 1;
            if let Some(fp) = weather_fp {
                self.ledger.weather.insert(id.clone(), fp);
                self.ledger_dirty = true;
            }
            sink(
                &json!({"v": 1, "event": "slot", "id": id, "state": day::VOICING,
                         "script_id": made.id, "headline": title, "words": made.origin,
                         "fallback_reason": made.fallback_reason,
                         "note": dropped_handoff.as_ref().map(|t| format!(
                             "hand-off to {t} dropped: same speaker now; the kept text may still name the other speaker"))}),
            );
        } else {
            // The user skipped, locked or edited it while we wrote: theirs wins. The script
            // is withdrawn by expiring it now (the voice skips it), never deleted: a voice that
            // already read it must not make a segment of a file that is gone.
            withdraw(&made.path, self.now());
            self.sum.unchanged += 1;
            sink(&json!({"v": 1, "event": "slot", "id": id,
                         "state": d.slot(&id).map(|s| s.state.clone()),
                         "note": "changed meanwhile; the new script was discarded"}));
        }
        Ok(d)
    }

    /// The script id for a slot: `slot-<id>`, or the next free `slot-<id>-rN` on regenerate.
    fn script_id_for(&self, slot: &Slot) -> String {
        let base = format!("slot-{}", slot.id);
        let scripts = self.home.join("scripts");
        if !self.opts.regenerate && !crate::script::id_taken(&base, &scripts, &self.home) {
            return base;
        }
        for n in 2.. {
            let id = format!("{base}-r{n}");
            if !crate::script::id_taken(&id, &scripts, &self.home) {
                return id;
            }
        }
        unreachable!()
    }

    fn write_script(&mut self, date: NaiveDate, slot: &Slot, items: &[Item]) -> Result<news::Made> {
        let at = slot.at_utc().context("slot without a valid at")?;
        let real_now = self.now();
        let turn = self.cast_turn(slot)?;
        let (mut v, by) = if self.opts.keep_text {
            self.kept_words(slot)?
        } else {
            if let Some((_, pre, duet)) = &turn {
                self.generator();
                let g = self.gen_cache.as_mut().expect("gen");
                g.preamble = Some(pre.clone());
                g.duet = duet.clone();
                *g.lines_out.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
            let r = self.words(slot, items, at);
            let lines = self.gen_cache.as_mut().and_then(|g| {
                g.preamble = None;
                g.duet = None;
                g.lines_out.lock().unwrap_or_else(|e| e.into_inner()).take()
            });
            let (mut v, by) = r?;
            if let Some((t, _, duet)) = &turn {
                self.apply_cast(
                    &mut v,
                    slot,
                    t,
                    duet.is_some().then_some(lines).flatten(),
                    by.origin,
                );
            }
            (v, by)
        };
        if let Some((t, _, _)) = &turn {
            v["speaker"] = json!(t.speaker.id);
            v["voice"] = json!(t.speaker.voice);
        }
        if self.cancelled() {
            anyhow::bail!("cancelled");
        }
        let id = self.script_id_for(slot);
        v["id"] = json!(id);
        v["created_at"] = json!(day::ts(real_now));
        // Never expire before the slot's window is over (the player never airs an expired one).
        let mut min_exp = at + slot.window() + Duration::minutes(15);
        if self.opts.regenerate && slot.state == day::AIRED {
            // Got again after it aired: voiced and kept to listen to.
            min_exp = min_exp.max(real_now + Duration::hours(12));
        }
        let exp = crate::util::parse_ts(Some(&v["expires_at"])).unwrap_or(min_exp);
        v["expires_at"] = json!(day::ts(exp.max(min_exp)));
        v["air_hint"] = json!({"mode": "at", "at": day::ts(at)});
        if self.opts.regenerate
            && let Some(old) = &slot.script_id
        {
            v["replaces"] = json!(old);
        }
        if let Some(o) = v.as_object_mut() {
            o.remove("air_asap");
        }
        let home = self.home.clone();
        let write =
            move || crate::compose::write(&home.join("scripts"), &home, v, by.origin, by.fallback);
        if self.opts.dry_run {
            return write();
        }
        // Re-checked under the day lock right before the script reaches the spool: a slot the
        // user skipped, locked or edited meanwhile gets none ([`Changed`]).
        let regen = self.opts.regenerate;
        let mut out: Option<Result<news::Made>> = None;
        self.update(date, |d| {
            let still = d
                .slot(&slot.id)
                .is_some_and(|s| regen || (s.state == day::WRITING && !s.locked));
            out = Some(if still { write() } else { Err(Changed.into()) });
        })?;
        out.unwrap_or_else(|| Err(Changed.into()))
    }

    /// Cast: who reads `slot` and how (speaker, duet, hand-off, take), from the day file as it
    /// is now, with the prompt's persona + rundown preamble. `None`: cast off, or no speaker.
    fn cast_turn(
        &mut self,
        slot: &Slot,
    ) -> Result<Option<(speakers::Turn, String, Option<crate::duet::Duet>)>> {
        let Some(st) = self.station.clone() else {
            return Ok(None);
        };
        let at = slot.at_utc().context("slot without a valid at")?;
        let d = if self.opts.dry_run {
            self.cur_day.clone()
        } else {
            day::read(&self.home, local_date(at))?.or_else(|| self.cur_day.clone())
        };
        let Some(d) = d else { return Ok(None) };
        let Some(s) = d.slot(&slot.id).cloned() else {
            return Ok(None);
        };
        let hour = |t: DateTime<Utc>| rundown::hour_of(&Local, t);
        let Some(t) = speakers::turn(&d, &st, &s, &hour) else {
            return Ok(None);
        };
        let langs = read_cfg(&self.home).settings.languages;
        let duet = t.cohost.clone().map(|co| crate::duet::Duet {
            lead: t.speaker.clone(),
            cohost: co,
            occasion: speakers::occasion(&s, true).unwrap_or("retro").to_string(),
            langs: langs.clone(),
        });
        let pre = format!(
            "{}\n{}",
            cast::persona(&st, &t.speaker, &langs),
            speakers::context(&d, &st, &s, &t, &Local)
        );
        self.last_handoff = t.handoff.as_ref().map(|(b, _)| b.clone());
        Ok(Some((t, pre, duet)))
    }

    /// Cast: the words as the speaker says them: a duet's lines (text = them joined), the
    /// template's take and self-naming, the hand-off sentence (a model that left it out gets
    /// the template one).
    fn apply_cast(
        &mut self,
        v: &mut Value,
        slot: &Slot,
        t: &speakers::Turn,
        lines: Option<Vec<crate::duet::Line>>,
        origin: news::Origin,
    ) {
        let template = origin == news::Origin::Template;
        let langs = read_cfg(&self.home).settings.languages;
        let mut lines = lines.unwrap_or_else(|| {
            vec![crate::duet::Line {
                speaker: t.speaker.id.clone(),
                text: v["text"].as_str().unwrap_or("").to_string(),
            }]
        });
        let furniture = matches!(slot.kind.as_str(), "routine" | "retro");
        if furniture && let Some(l) = lines.first_mut() {
            l.text = news::no_flash(l.text.clone());
        }
        let first = lines.first_mut().expect("a line");
        if template {
            let ident = t.names_self
                && matches!(
                    slot.routine.as_deref(),
                    Some("sign_on" | "time_check" | "station_id" | "intro")
                )
                && !first.text.contains(&t.speaker.spoken());
            if ident {
                first.text = format!("{} here. {}", t.speaker.spoken(), first.text);
            }
            if let Some(a) = &t.take {
                first.text = format!("{} {}", cast::take_en(a), first.text);
            }
            // A single-voice sign-on greets in a team language, in the speaker's gender.
            if t.cohost.is_none()
                && slot.routine.as_deref() == Some("sign_on")
                && let Some(l) = langs.first()
            {
                first.text = format!("{} {}", first.text.trim_end(), cast::hello(*l, &t.speaker));
            }
        }
        if let Some((b, to)) = &t.handoff {
            let last = lines.last_mut().expect("a line");
            let what = self
                .cur_day
                .as_ref()
                .and_then(|d| d.slot(b))
                .and_then(|x| cast::handoff_what(&x.kind, x.routine.as_deref()));
            last.text = with_handoff(&last.text, to, what, template, b);
        } else if let Some(nr) = t.next_reader.as_ref().filter(|_| template)
            && speakers::names_next_reader(&slot.id)
        {
            // Design 6.1a: a template names the next reader about one time in two.
            let line = speakers::next_reader_en(nr, &speakers::spoken_at(&Local, nr.at));
            let last = lines.last_mut().expect("a line");
            last.text = with_line_before_music(&last.text, &line);
        }
        if t.cohost.is_some() && lines.len() >= 2 {
            v["text"] = json!(crate::duet::joined(&lines));
            v["lines"] = Value::Array(
                lines
                    .iter()
                    .map(|l| {
                        let mut o = json!({"speaker": l.speaker, "text": l.text});
                        if let Some(vc) = self.station.as_ref().and_then(|s| s.voice_of(&l.speaker))
                        {
                            o["voice"] = json!(vc);
                        }
                        o
                    })
                    .collect(),
            );
        } else {
            v["text"] = json!(
                lines
                    .into_iter()
                    .map(|l| l.text)
                    .collect::<Vec<_>>()
                    .join("\n\n")
            );
        }
    }

    /// `--keep-text`: the old script's words with the slot's speaker now (a duet's lines
    /// follow the new lead and co-host).
    fn kept_words(&mut self, slot: &Slot) -> Result<(Value, news::Byline)> {
        let old_id = slot
            .script_id
            .clone()
            .context("--keep-text: the slot has no script yet")?;
        let path = crate::compose::script_path(&self.home.join("scripts"), &old_id);
        let old: Value = serde_json::from_str(
            &std::fs::read_to_string(&path)
                .with_context(|| format!("--keep-text: read {}", path.display()))?,
        )
        .with_context(|| format!("{} is not a script JSON", path.display()))?;
        let mut v = old.clone();
        if let Some(o) = v.as_object_mut() {
            for k in ["replaces", "draft", "air_asap", "model"] {
                o.remove(k);
            }
        }
        // An old default id (`buster`) compares as the new one (`kenta`).
        let st = self.station.clone().unwrap_or_default();
        let old_lead = old["speaker"].as_str().map(|x| st.canon(x));
        if let (Some(lines), Some(lead)) = (old["lines"].as_array(), slot.speaker.clone()) {
            let co = slot.cohost.clone();
            let new: Vec<Value> = lines
                .iter()
                .map(|l| {
                    let was = l["speaker"].as_str().map(|x| st.canon(x));
                    let who = if was == old_lead {
                        lead.clone()
                    } else {
                        co.clone()
                            .unwrap_or_else(|| st.next_after(&lead).id.clone())
                    };
                    let mut o = json!({"speaker": who, "text": l["text"]});
                    if let Some(vc) = st.voice_of(&who) {
                        o["voice"] = json!(vc);
                    }
                    o
                })
                .collect();
            v["lines"] = Value::Array(new);
        }
        self.last_handoff = slot.handoff_to.clone();
        let origin = match old["origin"].as_str() {
            Some("claude") => news::Origin::Claude,
            Some("local") => news::Origin::Local,
            _ => news::Origin::Template,
        };
        Ok((
            v,
            news::Byline {
                origin,
                fallback: None,
            },
        ))
    }

    /// The words for a slot, as a script v1 JSON (id, times and air hint set by the caller).
    fn words(
        &mut self,
        slot: &Slot,
        items: &[Item],
        at: DateTime<Utc>,
    ) -> Result<(Value, news::Byline)> {
        use crate::routine::{self, Routine};
        let routine = slot.routine.clone();
        let kind = slot.kind.clone();
        let brief = slot.brief.clone();
        let target_news = read_cfg(&self.home).settings.target_seconds;
        if kind == "news" || kind == "breaking" {
            if items.is_empty() {
                let b = brief.clone().unwrap_or_else(|| "station news".into());
                return Ok(self.brief_words(&kind, None, &b, at));
            }
            let target = match self.cur_day.as_ref().and_then(|d| self.news_style(slot, d)) {
                Some(st) if st == "roundup" => 45.0,
                Some(_) => 15.0,
                None => target_news,
            };
            let ask = crate::compose::Ask {
                kind: Some(kind.clone()),
                target_seconds: Some(target),
                note: brief,
                ..Default::default()
            };
            let g = self.generator();
            let (v, by) = crate::compose::from_items(g, items, &ask, at);
            return Ok((v, by));
        }
        if let Some(b) = &brief
            && kind == "routine"
        {
            return Ok(self.brief_words(&kind, routine.as_deref(), b, at));
        }
        let (s, by) = match (kind.as_str(), routine.as_deref()) {
            ("retro", _) => {
                let repo = self
                    .retro_repo()
                    .context("no repo for the retro: add [[writer.repos]]")?;
                let period = if slot.label.as_deref() == Some("end of week") {
                    crate::retro::Period::Week
                } else {
                    crate::retro::Period::Day
                };
                let g = self.generator();
                let (s, by, _) = crate::retro::retro(g, &repo, period, at)?;
                (s, by)
            }
            ("routine", Some("weather")) => {
                let w = self.weather_now().map_err(anyhow::Error::msg)?;
                let g = self.generator();
                crate::weather::script(g, &w.ws, w.hours, w.from, at)
            }
            (
                "routine",
                Some(r @ ("sign_on" | "sign_off" | "tease" | "meeting_before" | "meeting_after")),
            ) => {
                return self.program_words(slot, r, at);
            }
            ("routine", Some(r)) => {
                let which = match r {
                    "intro" => Routine::Intro,
                    "closing" => Routine::Closing,
                    "station_id" => Routine::StationId,
                    "time_check" => Routine::TimeCheck,
                    other => anyhow::bail!("routine {other}: not written by plan"),
                };
                let g = self.generator();
                routine::routine(g, which, at)
            }
            (k, r) => anyhow::bail!("cannot write kind {k} routine {r:?}"),
        };
        Ok((serde_json::to_value(&s)?, by))
    }

    /// The program routines' words (docs/rundown-design.md P6.7, [`crate::progwords`]).
    fn program_words(
        &mut self,
        slot: &Slot,
        routine: &str,
        at: DateTime<Utc>,
    ) -> Result<(Value, news::Byline)> {
        use crate::progwords as pw;
        let d = self.cur_day.clone().context("no day file")?;
        let r = self.running(&d);
        let local = |t: DateTime<Utc>| t.with_timezone(&Local).naive_local();
        let program = slot
            .program
            .clone()
            .or_else(|| d.program.as_ref().map(|p| p.name.clone()))
            .unwrap_or_else(|| "program".into());
        let block = slot.block_id.as_deref().and_then(|b| d.block(b)).cloned();
        let mut event = None;
        let mut source = ("station", program.clone());
        // What the writer could not read (shown as a problem in the studio's INPUT).
        let mut problems: Vec<(&str, String)> = vec![];
        let (prompt, template, required, target, title): (
            String,
            String,
            Vec<String>,
            f64,
            String,
        ) = match routine {
            "sign_on" => {
                let end = r
                    .as_ref()
                    .map(|r| r.end())
                    .unwrap_or(at + Duration::hours(12));
                // The whole day from the sign-on to midnight, read from the calendar itself
                // (not only the program's meeting silences); the blocks when it cannot be read.
                let midnight = (local(at).date() + Duration::days(1))
                    .and_hms_opt(0, 0, 0)
                    .and_then(|t| t.and_local_timezone(Local).earliest())
                    .map(|t| t.with_timezone(&Utc))
                    .unwrap_or(at + Duration::hours(24));
                let cfg = read_cfg(&self.home).calendar;
                let from = at - Duration::minutes(1);
                // Off is not "no meetings": it is said as a problem below.
                let read = cfg
                    .enabled
                    .then(|| rundown::read_meetings(&cfg, from, midnight))
                    .flatten();
                let blocks: Vec<pw::Meeting> = d
                    .blocks
                    .iter()
                    .filter(|b| b.kind == "meeting" && b.live())
                    .filter(|b| b.start().is_some_and(|s| s >= from))
                    .map(|b| pw::Meeting {
                        title: b.title.clone(),
                        starts: local(b.start().unwrap_or(at)),
                        maybe: false,
                    })
                    .collect();
                let meetings: Option<Vec<pw::Meeting>> = match read {
                    Some(evs) => {
                        let mut ms: Vec<pw::Meeting> = evs
                            .iter()
                            .filter(|e| e.starts_at >= from && e.starts_at < midnight)
                            .map(|e| pw::Meeting {
                                title: e.title_on_air.clone(),
                                starts: local(e.starts_at),
                                maybe: e.maybe,
                            })
                            .collect();
                        ms.sort_by_key(|m| m.starts);
                        Some(ms)
                    }
                    None if cfg.enabled && !blocks.is_empty() => Some(blocks),
                    None => {
                        let why = if cfg.enabled {
                            format!(
                                "the calendar cannot be read from {} (no macOS calendar \
                                 access): meetings left out",
                                crate::calendar::host_app()
                            )
                        } else {
                            "the calendar is off ([writer.calendar] enabled = false): \
                             meetings left out"
                                .to_string()
                        };
                        eprintln!("  sign-on: {why}");
                        problems.push(("calendar", why));
                        None
                    }
                };
                match meetings.as_deref() {
                    Some([]) => {
                        source = ("calendar", "no meetings for the rest of today".into());
                    }
                    Some(m) => {
                        source = (
                            "calendar",
                            format!(
                                "today's meetings: {}",
                                m.iter()
                                    .map(|x| format!(
                                        "{} {}{}",
                                        x.starts.format("%H:%M"),
                                        x.title.as_deref().unwrap_or("a meeting"),
                                        if x.maybe { " (maybe)" } else { "" }
                                    ))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ),
                        );
                    }
                    None => {}
                }
                // What else the day holds after the sign-on (the rundown, in short).
                let later = pw::later_overview(
                    d.slots
                        .iter()
                        .filter(|x| x.id != slot.id)
                        .filter(|x| !matches!(x.state.as_str(), "skipped" | "missed"))
                        .filter_map(|x| {
                            let t = x.at_utc()?;
                            (t > at).then(|| {
                                (
                                    local(t),
                                    x.kind.clone(),
                                    x.routine.clone().unwrap_or_default(),
                                )
                            })
                        }),
                );
                let w = pw::SignOn {
                    id: &slot.id,
                    program: &program,
                    at: local(at),
                    meetings,
                    ends: local(end),
                    later,
                };
                (
                    w.prompt(),
                    w.template(),
                    w.required(),
                    pw::SIGN_ON_SECONDS,
                    format!("Sign-on: {program}"),
                )
            }
            "sign_off" => {
                use chrono::Datelike;
                let w = pw::SignOff {
                    id: &slot.id,
                    program: &program,
                    weekday: local(at).weekday(),
                    music_stops: r.as_ref().is_some_and(|r| r.prog.after_end == "stop"),
                };
                (
                    w.prompt(),
                    w.template(),
                    vec![],
                    pw::SIGN_OFF_SECONDS,
                    format!("Sign-off: {program}"),
                )
            }
            "tease" => {
                let w = pw::Tease {
                    id: &slot.id,
                    items: self.tease_items(slot, &d),
                };
                (
                    w.prompt(),
                    w.template(),
                    w.required(),
                    pw::TEASE_SECONDS,
                    "Coming up later".into(),
                )
            }
            "meeting_before" => {
                let b = block.clone().context("meeting_before without its block")?;
                let (bs, be) = (b.start().unwrap_or(at), b.end().unwrap_or(at));
                let place = self
                    .events
                    .clone()
                    .flatten()
                    .and_then(|ev| {
                        ev.into_iter()
                            .find(|e| Some(&e.uid) == b.event_uid.as_ref())
                            .map(|e| e.place.spoken())
                    })
                    .unwrap_or_default();
                // The real lead: a reminder written late says "in three minutes", not five.
                let mins = ((bs - at.max(self.now())).num_seconds() as f64 / 60.0).round() as i64;
                let fold = r
                    .as_ref()
                    .is_some_and(|r| r.prog.sign_off && be >= r.ends_at)
                    .then(|| program.clone());
                let w = pw::Before {
                    id: &slot.id,
                    title: b.title.clone(),
                    when: crate::reminder::in_minutes(mins),
                    starts: local(bs),
                    place,
                    sign_off: fold,
                };
                event = Some(
                    json!({"starts_at": b.starts_at, "ends_at": b.ends_at, "uid": b.event_uid,
                                        "title": b.title}),
                );
                source = (
                    "calendar",
                    b.title.clone().unwrap_or_else(|| "Calendar event".into()),
                );
                let t = format!("Reminder: {}", b.title.as_deref().unwrap_or("a meeting"));
                (
                    w.prompt(),
                    w.template(),
                    w.required(),
                    pw::BEFORE_SECONDS,
                    t,
                )
            }
            _ => {
                // meeting_after: what waited (hard jingles held by the silence), the next news.
                let b = block.clone().context("meeting_after without its block")?;
                let held: Vec<&Slot> = d
                    .slots
                    .iter()
                    .filter(|x| {
                        x.hardness == "hard" && x.origin != "reminder" && x.origin != "clock"
                    })
                    .filter(|x| {
                        x.block_id
                            .as_deref()
                            .and_then(|b| d.block(b))
                            .is_some_and(|b| b.kind == "meeting")
                            && x.note.as_deref().is_some_and(|n| n.starts_with("held:"))
                    })
                    .filter(|x| !matches!(x.state.as_str(), "aired" | "skipped" | "missed"))
                    .filter(|x| x.at_utc().is_some_and(|a| a <= at))
                    .collect();
                let next_news = d
                    .slots
                    .iter()
                    .filter(|x| x.kind == "news" && x.origin == "clock")
                    .filter(|x| !matches!(x.state.as_str(), "skipped" | "missed" | "aired"))
                    .filter_map(|x| x.at_utc())
                    .find(|a| *a > at)
                    .map(local);
                let w = pw::After {
                    id: &slot.id,
                    waited_merges: held.iter().filter(|x| x.origin == "merge").count(),
                    waited_other: held.iter().filter(|x| x.origin != "merge").count(),
                    next_news,
                };
                event = Some(
                    json!({"starts_at": b.starts_at, "ends_at": b.ends_at, "uid": b.event_uid}),
                );
                source = ("calendar", "Welcome back".into());
                (
                    w.prompt(),
                    w.template(),
                    w.required(),
                    pw::AFTER_SECONDS,
                    "Welcome back".into(),
                )
            }
        };
        let req: Vec<&str> = required.iter().map(String::as_str).collect();
        let g = self.generator();
        let w = g.text(&prompt, target, template, None, &req);
        let priority = if routine.starts_with("meeting") {
            crate::reminder::PRIORITY_REMINDER
        } else {
            crate::compose::priority_of("routine")
        };
        let mut v = json!({
            "v": 1, "id": "slot", "kind": "routine", "routine": routine,
            "priority": priority,
            "created_at": day::ts(at), "expires_at": day::ts(at + Duration::hours(12)),
            "target_seconds": target, "text": news::no_flash(w.text.clone()),
            "sources": [{"type": source.0, "title": source.1}],
            "title": title,
        });
        for (kind, why) in problems {
            if let Some(a) = v["sources"].as_array_mut() {
                a.push(json!({"type": kind, "id": format!("problem:{kind}"), "title": why}));
            }
        }
        if let Some(mut e) = event {
            if let Some(o) = e.as_object_mut() {
                o.retain(|_, x| !x.is_null());
            }
            v["event"] = e;
        }
        Ok((v, w.byline()))
    }

    /// A user slot's brief, said by the announcer (the brief itself is the template).
    fn brief_words(
        &mut self,
        kind: &str,
        routine: Option<&str>,
        brief: &str,
        at: DateTime<Utc>,
    ) -> (Value, news::Byline) {
        let target = 15.0;
        let prompt = format!(
            "Write a short Samurai Radio announcement of about {} words ({} seconds read aloud) \
             that does exactly this: {brief}. {}",
            news::words_for(target),
            target,
            crate::prompts::NO_FLASH,
        );
        let g = self.generator();
        let w = g.text(&prompt, target, brief.to_string(), None, &[]);
        let mut v = json!({
            "v": 1, "id": "slot", "kind": kind,
            "priority": crate::compose::priority_of(kind),
            "created_at": day::ts(at), "expires_at": day::ts(at + Duration::hours(12)),
            "target_seconds": target, "text": news::no_flash(w.text.clone()),
            "sources": [{"type": "station", "title": format!("brief: {}", crate::util::truncate(brief, 100))}],
            "title": w.headline(&crate::util::truncate(brief, 60)),
        });
        if kind == "routine" {
            v["routine"] = json!(routine.unwrap_or("station_id"));
        }
        (v, w.byline())
    }

    fn retro_repo(&self) -> Option<PathBuf> {
        read_cfg(&self.home)
            .local_paths()
            .into_iter()
            .next()
            .or_else(|| self.opts.cwd_repo.clone())
    }
}

/// A team-language phrase paragraph ("Удачи, друзья!", "¡Ánimo, equipo!") at the end.
fn is_phrase(p: &str) -> bool {
    let p = p.trim();
    p.split_whitespace().count() <= 8
        && (p.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c)) || p.starts_with('¡'))
}

/// The words with the hand-off as the last spoken sentence (before a team-language phrase
/// paragraph). A template's "Now, back to the music!" gives way to it; a model's words keep
/// theirs when they already pass to the next host by name.
pub fn with_handoff(
    text: &str,
    to: &cast::Speaker,
    what: Option<&str>,
    template: bool,
    seed: &str,
) -> String {
    let (body, phrase) = match text.rsplit_once("\n\n") {
        Some((b, p)) if is_phrase(p) => (b.trim_end().to_string(), Some(p.trim().to_string())),
        _ => (text.trim_end().to_string(), None),
    };
    let tail: String = {
        let c: Vec<char> = body.chars().collect();
        c[c.len().saturating_sub(160)..].iter().collect()
    };
    let body = if !template && tail.contains(&to.spoken_call()) {
        body
    } else {
        let line = cast::handoff_en(to, what, seed);
        let mut sents = crate::duet::sentences(&body);
        if template
            && sents
                .last()
                .is_some_and(|x| x.to_lowercase().contains("back to the music"))
        {
            sents.pop();
            let b = sents.join(" ");
            let b = b.trim_end().trim_end_matches("...").trim_end().to_string();
            format!("{b} ... {line}")
        } else {
            format!("{body} {line}")
        }
    };
    match phrase {
        Some(p) => format!("{body}\n\n{p}"),
        None => body,
    }
}

/// The words with `line` as the last spoken sentence before a closing "Now, back to the
/// music!" (else the last), before a team-language phrase paragraph.
pub fn with_line_before_music(text: &str, line: &str) -> String {
    let (body, phrase) = match text.rsplit_once("\n\n") {
        Some((b, p)) if is_phrase(p) => (b.trim_end().to_string(), Some(p.trim().to_string())),
        _ => (text.trim_end().to_string(), None),
    };
    let mut sents = crate::duet::sentences(&body);
    let music = sents
        .last()
        .filter(|x| x.to_lowercase().contains("back to the music"))
        .cloned();
    let body = match music {
        Some(m) => {
            sents.pop();
            let b = sents.join(" ");
            let b = b.trim_end().trim_end_matches("...").trim_end().to_string();
            format!("{b} ... {line} {m}")
        }
        None => format!("{body} {line}"),
    };
    match phrase {
        Some(p) => format!("{body}\n\n{p}"),
        None => body,
    }
}

/// The cast pass of a day file (docs/cast-design.md 4): the program's hosts resolved into the
/// day file's `program`, then a speaker on every talk slot that is not final.
pub fn cast_pass(d: &mut DayFile, st: &Station, programs: Option<&Programs>) {
    let r = programs.and_then(|ps| rundown::running_of(d, ps, &Local));
    if let Some(r) = &r {
        speakers::resolve_program(d, r);
    }
    let roundup = |s: &Slot| -> bool {
        let (Some(r), Some(at)) = (&r, s.at_utc()) else {
            return false;
        };
        s.program.is_some() && r.inside(at) && r.settings_at(at).news_style == "roundup"
    };
    speakers::assign(d, st, &roundup);
}

/// config.toml as the writer reads it, without creating or migrating the file (a dry run
/// writes nothing). Missing or bad file: the defaults (a bad file is reported once).
pub fn read_cfg(home: &Path) -> crate::cfgfile::WriterConfig {
    let base = crate::settings::WatchSettings::default();
    match std::fs::read_to_string(crate::cfgfile::path(home)) {
        Ok(t) => match crate::cfgfile::parse(&t, &base) {
            Ok((c, _)) => c,
            Err(e) => {
                crate::util::warn_once(&format!("plan: {e}; using the default settings"));
                crate::cfgfile::WriterConfig::defaults(&base)
            }
        },
        Err(_) => crate::cfgfile::WriterConfig::defaults(&base),
    }
}
