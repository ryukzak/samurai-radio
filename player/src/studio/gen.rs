//! Generating: the writer writes a jingle ([`Gen`]), maybe for a place
//! in the timeline ([`Slot`], a [`Pending`] row until it lands), and what
//! a finished writer or voice job leads to.

use std::path::{Path, PathBuf};
use std::time::Instant;

use chrono::Utc;
use serde_json::json;

use crate::jingles::{self, Jingle, Origin};
use crate::jobs::{self, JobKind};
use crate::kind::{Kind, KindInfo};
use crate::schedule::When;
use crate::station::Station;

use super::*;

/// What the writer is asked to write.
#[derive(Clone, Debug, PartialEq)]
pub enum Gen {
    /// `git-news`: the writer decides news or breaking.
    News,
    /// `routine <name>` (contract value: intro, station_id, ...).
    Routine(String),
    /// `retro --period day|week`.
    Retro(String),
}

impl Gen {
    pub fn job(&self) -> JobKind {
        match self {
            Gen::News => JobKind::GitNews,
            Gen::Routine(r) => JobKind::Routine(r.clone()),
            Gen::Retro(p) => JobKind::Retro(p.clone()),
        }
    }

    /// The kind the jingle will (most likely) have, for its placeholder.
    pub fn info(&self) -> KindInfo {
        match self {
            Gen::News => KindInfo::of("news"),
            Gen::Routine(r) => {
                let mut k = KindInfo::of("routine");
                k.routine = Some(r.clone());
                k
            }
            Gen::Retro(p) => {
                let mut k = KindInfo::of("retro");
                k.covers = Some(crate::kind::Covers {
                    label: Some(if p == "week" { "this week" } else { "today" }.into()),
                    ..Default::default()
                });
                k
            }
        }
    }

    /// What the writer would run to write `j` again (None: it cannot,
    /// with the reason).
    pub fn for_jingle(j: &Jingle) -> Result<Gen, String> {
        if j.origin == Origin::Library {
            return Err(format!(
                "{} is in the library: it cannot be regenerated",
                j.title
            ));
        }
        if j.hand {
            return Err(format!("{} was written by hand: e edits it", j.title));
        }
        if j.script.is_none() {
            return Err(format!("{} has no script to regenerate", j.title));
        }
        Ok(match j.info.kind {
            Kind::Routine => match j.info.routine.as_deref() {
                Some("reminder") => {
                    return Err(
                        "writer: command not available (reminders come from the calendar)".into(),
                    );
                }
                Some(r) => Gen::Routine(r.to_string()),
                None => Gen::Routine("station_id".into()),
            },
            Kind::Retro => {
                let week = j
                    .info
                    .covers
                    .as_ref()
                    .and_then(|c| c.label.as_deref())
                    .is_some_and(|l| l.contains("week"));
                Gen::Retro(if week { "week" } else { "day" }.into())
            }
            _ => Gen::News,
        })
    }
}

/// Where a generated jingle lands in the timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub when: When,
    /// "after this track", "at 14:50".
    pub said: String,
}

impl Slot {
    pub fn of(when: When) -> Self {
        let said = match &when {
            When::AfterTrack => "after this track".to_string(),
            When::At { at } => format!("at {}", crate::timefmt::hm(*at)),
            When::BeforeEpisode { label, .. } => format!("before {label}"),
        };
        Self { when, said }
    }
}

/// A jingle being written (or that failed to be): its placeholder row,
/// in the studio list from the key press on and, when it has a place, in
/// the RUNDOWN (or the timeline). It turns into the real jingle when the
/// writer is done; a failed one stays, with why, until it is retried or
/// dropped.
#[derive(Clone, Debug)]
pub struct Pending {
    /// Stable for the row's life, retries included (the timeline's
    /// `pending:<id>`, the studio list's [`Sel::Pending`]; x drops this
    /// write and no other).
    pub id: u64,
    pub job: JobKind,
    /// What the writer writes (run again on a retry). None: a slot fill
    /// (`radio-writer plan --slot`), F runs it again.
    pub what: Option<Gen>,
    /// `state/gen/<id>/`: the writer writes here, so a script another
    /// write lands in scripts/ meanwhile is never taken for this one
    /// (unused by a slot fill: the writer names its script).
    pub dir: PathBuf,
    /// The old timeline's place (off the program clock).
    pub slot: Option<Slot>,
    /// The RUNDOWN slot it fills (on the program clock).
    pub slot_id: Option<String>,
    pub info: KindInfo,
    pub started: Instant,
    pub failed: Option<String>,
}

impl Pending {
    /// Where it goes, for messages: "after this track", "slot <id>", "the
    /// studio".
    pub fn place(&self) -> String {
        match (&self.slot, &self.slot_id) {
            (Some(s), _) => s.said.clone(),
            (None, Some(id)) => format!("slot {}", slot_time(id)),
            (None, None) => "the studio".into(),
        }
    }

    /// What is being written: "git-news", "routine station id", "fill",
    /// "write again" (a slot's).
    pub fn what(&self) -> String {
        match &self.job {
            JobKind::Plan(_, false) => "fill".into(),
            JobKind::Plan(_, true) => "write again".into(),
            job => job.name(),
        }
    }

    /// The row's state: "⠋ writing… 3 s", or "failed: <why> · <retry>".
    pub fn state(&self, now: Instant) -> String {
        match &self.failed {
            Some(why) => format!("failed: {why} · R retries"),
            None => {
                let secs = now.saturating_duration_since(self.started);
                let spin = SPINNER[(secs.as_millis() / 100) as usize % SPINNER.len()];
                format!("{spin} writing… {} s", secs.as_secs())
            }
        }
    }
}

/// Why a job failed, without its name ("fill 2026…-news: " is the row's
/// own).
fn why_of(d: &jobs::Done) -> String {
    let name = format!("{}: ", d.kind.name());
    d.message
        .strip_prefix(&name)
        .unwrap_or(&d.message)
        .to_string()
}

/// "14:15" from a slot id `20261218-1415-news` (its first time: a moved
/// slot keeps its id); the id itself when it has none.
fn slot_time(id: &str) -> String {
    match id.get(9..13) {
        Some(hm)
            if hm.chars().all(|c| c.is_ascii_digit()) && id.as_bytes().get(8) == Some(&b'-') =>
        {
            format!("{}:{}", &hm[..2], &hm[2..])
        }
        _ => id.to_string(),
    }
}

/// The spinner's frames (as the voice's).
pub const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// The kind a slot's jingle will have, for its placeholder.
pub fn slot_info(s: &crate::slots::Slot) -> KindInfo {
    let mut k = KindInfo::of(&s.kind);
    k.routine = s.routine.clone();
    k
}

impl Studio {
    /// `state/regen/<id>/`: where the writer writes a script again.
    pub(super) fn regen_dir(&self, id: &str) -> PathBuf {
        self.dirs.state.join("regen").join(id)
    }

    /// What a finished job leads to: a regenerated text replaces the old
    /// one; a jingle written for a place is scheduled there and voiced; a
    /// failure is kept for the row (and said in the LOG).
    pub(super) fn follow_up(
        &mut self,
        d: &jobs::Done,
        station: &mut Station,
        logs: &mut Vec<serde_json::Value>,
    ) {
        match &d.kind {
            JobKind::Render(id) => {
                self.auto_voice.remove(id);
                if d.ok {
                    self.failed.remove(id);
                } else {
                    self.failed.insert(id.clone(), d.message.clone());
                }
            }
            JobKind::Regenerate(id) => {
                let dir = self.regen_dir(id);
                let key = format!("script:{id}");
                let result = match (d.ok, d.new_scripts.first(), self.find(&key).cloned()) {
                    (false, _, _) => Err(d.message.clone()),
                    (true, None, _) => Err("the writer wrote nothing".to_string()),
                    (true, _, None) => Err("the jingle is gone".to_string()),
                    (true, Some(path), Some(j)) => {
                        jingles::replace_text(&self.dirs, &j, path).map_err(|e| format!("{e:#}"))
                    }
                };
                let _ = std::fs::remove_dir_all(&dir);
                self.refresh();
                let (ok, text) = match result {
                    Ok(e) => {
                        self.failed.remove(id);
                        let aside = e
                            .moved_aside
                            .map(|p| format!(" (old files in {})", short_path(&p)))
                            .unwrap_or_default();
                        (
                            true,
                            format!("regenerated {id}: new text, text only{aside}"),
                        )
                    }
                    Err(why) => {
                        self.failed.insert(id.clone(), why.clone());
                        (false, format!("regenerate {id} failed: {why}"))
                    }
                };
                logs.push(json!({"event": "regenerated", "id": id, "ok": ok, "message": text}));
                station.say(text);
            }
            JobKind::Plan(id, again) => {
                station.slots_soon();
                let what = if *again { "regenerate" } else { "fill" };
                let i = self
                    .pending
                    .iter()
                    .position(|p| p.job == d.kind && p.failed.is_none());
                if !d.ok {
                    // The row stays, with why (F retries it).
                    if let Some(i) = i {
                        self.pending[i].failed = Some(why_of(d));
                    }
                    let text = format!("{what} {id} failed: {}", why_of(d));
                    logs.push(
                        json!({"event": "slot_plan", "id": id, "ok": false, "message": text}),
                    );
                    station.say(text);
                    return;
                }
                self.refresh();
                if let Some(i) = i {
                    let p = self.pending.remove(i);
                    // The day file as the writer left it: the slot's script.
                    let script = station
                        .slots
                        .as_ref()
                        .and_then(|desk| crate::slots::store::read(&desk.path).ok().flatten())
                        .and_then(|day| day.get(id).and_then(|s| s.script_id.clone()));
                    self.turn_into(p.id, script.as_deref());
                }
                // The voice worker voices new scripts by itself; without it
                // the studio starts the voice, as for any jingle it writes.
                let mut voicing = vec![];
                for path in &d.new_scripts {
                    let sid = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(|n| n.trim_end_matches(jingles::SCRIPT_SUFFIX).to_string())
                        .unwrap_or_default();
                    if self.worker.is_none() && !sid.is_empty() {
                        let args = jobs::render_args(path, &self.dirs.segments);
                        if self.jobs.start(JobKind::Render(sid.clone()), args).is_ok() {
                            self.auto_voice.insert(sid.clone());
                            voicing.push(sid);
                        }
                    }
                }
                let text = if voicing.is_empty() {
                    format!("{what} {id}: {}", d.message)
                } else {
                    format!("{what} {id}: voicing {}", voicing.join(", "))
                };
                logs.push(json!({"event": "slot_plan", "id": id, "ok": true, "message": text}));
                station.say(text);
            }
            kind => {
                // Only one job of a kind runs at a time: this write is the
                // one waiting for it.
                let Some(i) = self
                    .pending
                    .iter()
                    .position(|p| &p.job == kind && p.failed.is_none())
                else {
                    // A dropped write: what it wrote is never scheduled.
                    self.forget_dropped_writes();
                    return;
                };
                // The job wrote into this write's own dir: what is there is
                // its script, never another write's.
                let dir = self.pending[i].dir.clone();
                let landed = if d.ok {
                    move_new_script(&dir, &self.dirs.scripts)
                } else {
                    Err(why_of(d))
                };
                let _ = std::fs::remove_dir_all(&dir);
                match landed {
                    Err(why) => self.pending[i].failed = Some(why),
                    Ok(id) => {
                        let p = self.pending.remove(i);
                        self.refresh();
                        self.turn_into(p.id, Some(&id));
                        match (&p.slot_id, &p.slot) {
                            (Some(slot_id), _) => {
                                self.fill_placed(&id, slot_id, station, logs);
                            }
                            (None, Some(slot)) => self.land(&id, slot, station, logs, Utc::now()),
                            (None, None) => {
                                // Text only, as a hand-written one (the voice
                                // worker, when it runs, voices it).
                                logs.push(
                                    json!({"event": "written", "jingle": format!("script:{id}")}),
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    /// A placeholder became its jingle: the selection on its row moves to
    /// the jingle's (the same place in the list: newest first), or to
    /// nothing when the writer wrote nothing (a skipped slot).
    pub(super) fn turn_into(&mut self, pending: u64, script: Option<&str>) {
        if self.selected == Some(Sel::Pending(pending)) {
            self.selected = script
                .map(|id| format!("script:{id}"))
                .filter(|key| self.find(key).is_some())
                .map(Sel::Jingle);
        }
    }

    /// Removes `state/gen/<id>/` dirs no pending write owns (a dropped
    /// write's job wrote there after its row went).
    fn forget_dropped_writes(&self) {
        let Ok(dirs) = std::fs::read_dir(self.dirs.state.join("gen")) else {
            return;
        };
        for d in dirs.filter_map(|e| e.ok()).map(|e| e.path()) {
            if !self.pending.iter().any(|p| p.dir == d) {
                let _ = std::fs::remove_dir_all(&d);
            }
        }
    }

    /// Starts the voice on a jingle written for a place: "voicing…", or
    /// why not.
    fn voice_placed(&mut self, j: &Jingle) -> String {
        match &j.script {
            Some(script) => {
                let args = jobs::render_args(script, &self.dirs.segments);
                match self.jobs.start(JobKind::Render(j.id.clone()), args) {
                    Ok(()) => {
                        self.auto_voice.insert(j.id.clone());
                        "voicing…".to_string()
                    }
                    Err(e) => {
                        self.failed.insert(j.id.clone(), e.clone());
                        format!("not voiced: {e}")
                    }
                }
            }
            None => "no script".into(),
        }
    }

    /// A script written for a place: scheduled there, and voiced. On the
    /// program clock the place is a user slot, made now (it airs when
    /// voiced, as a studio `t` does).
    pub(super) fn land(
        &mut self,
        id: &str,
        slot: &Slot,
        station: &mut Station,
        logs: &mut Vec<serde_json::Value>,
        utc: chrono::DateTime<Utc>,
    ) {
        self.refresh();
        let key = format!("script:{id}");
        let Some(j) = self.find(&key).cloned() else {
            station.say(format!("{id} is not in scripts/: not scheduled"));
            return;
        };
        if station.slots_on() {
            let made = place_slot(station, &j.info, &slot.when, utc, Some(&j));
            let voicing = self.voice_placed(&j);
            let text = format!("{} {} ({voicing})", j.title, slot.said);
            logs.push(json!({"event": "landed", "jingle": j.key, "slot": made, "when": slot.said, "voicing": voicing}));
            if let Some(made) = made {
                self.slot_pick = Some(made);
                self.timeline_follow = true;
            }
            self.selected = Some(Sel::Jingle(j.key.clone()));
            station.slots_soon();
            station.say(text);
            return;
        }
        let e = station.schedule.add(
            &j.key,
            &j.title,
            &j.kind,
            slot.when.clone(),
            &slot.said,
            utc,
        );
        let voicing = self.voice_placed(&j);
        let text = format!("scheduled {} {} ({voicing})", j.title, slot.said);
        logs.push(json!({"event": "landed", "jingle": j.key, "entry": e.n, "when": slot.said, "voicing": voicing}));
        self.selected = Some(Sel::Entry(e.n));
        station.say(text);
    }

    /// A script written for a RUNDOWN slot made at the key press: the slot
    /// gets it (voicing), and the voice starts.
    fn fill_placed(
        &mut self,
        id: &str,
        slot_id: &str,
        station: &mut Station,
        logs: &mut Vec<serde_json::Value>,
    ) {
        let key = format!("script:{id}");
        let Some(j) = self.find(&key).cloned() else {
            station.say(format!("{id} is not in scripts/: not scheduled"));
            return;
        };
        let utc = Utc::now();
        let filled = station.slots.as_mut().is_some_and(|desk| {
            desk.edit(|d| {
                let Some(s) = d.get_mut(slot_id) else {
                    return false;
                };
                if s.state.closed() {
                    return false;
                }
                s.script_id = Some(j.id.clone());
                s.headline = Some(crate::slots::cut(&j.title, 160));
                s.state = crate::slots::SlotState::Voicing;
                s.reason = None;
                s.note = None;
                s.updated_at = Some(utc);
                true
            })
        });
        let voicing = self.voice_placed(&j);
        let text = if filled {
            format!("{}: {} ({voicing})", slot_id, j.title)
        } else {
            format!("{}: written, its slot is gone ({voicing})", j.title)
        };
        logs.push(json!({"event": "landed", "jingle": j.key, "slot": slot_id, "filled": filled, "voicing": voicing}));
        station.slots_soon();
        station.say(text);
    }

    /// The writer's arguments for `what`, writing into `out`.
    fn gen_args(&self, what: &Gen, out: &Path) -> Result<Vec<String>, String> {
        Ok(match what {
            Gen::News => match &self.repo {
                None => {
                    return Err(
                        "git-news: no repo (start the player in a git repo or set News repo in settings)"
                            .to_string(),
                    );
                }
                Some(repo) => jobs::git_news_args(repo, out),
            },
            Gen::Routine(r) => jobs::routine_args(r, out),
            Gen::Retro(p) => jobs::retro_args(p, self.repo.as_deref(), out),
        })
    }

    /// Starts the writer for `gen`. Its placeholder row is in the studio
    /// list at once (selected), and with a place in the RUNDOWN too (a
    /// user slot made now) or the timeline; it turns into the jingle when
    /// written.
    pub(super) fn generate(
        &mut self,
        what: &Gen,
        slot: &Option<Slot>,
        station: &mut Station,
        utc: chrono::DateTime<Utc>,
    ) -> (bool, String) {
        // The writer writes into the write's own dir (moved to scripts/
        // when it ends).
        let id = self.pending_seq + 1;
        let gen_dir = self.dirs.state.join("gen").join(id.to_string());
        let args = match self.gen_args(what, &gen_dir) {
            Ok(args) => args,
            Err(e) => return (false, e),
        };
        let _ = std::fs::remove_dir_all(&gen_dir);
        if let Err(e) = std::fs::create_dir_all(&gen_dir) {
            return (false, format!("cannot make {}: {e}", gen_dir.display()));
        }
        let job = what.job();
        match self.jobs.start(job.clone(), args) {
            Ok(()) => {
                let info = what.info();
                let slot_id = match slot {
                    Some(s) if station.slots_on() => place_slot(station, &info, &s.when, utc, None),
                    _ => None,
                };
                if let Some(sid) = &slot_id {
                    self.slot_pick = Some(sid.clone());
                    self.timeline_follow = true;
                }
                self.pending_seq = id;
                self.pending.push(Pending {
                    id,
                    dir: gen_dir,
                    job: job.clone(),
                    what: Some(what.clone()),
                    slot: slot.clone(),
                    slot_id,
                    info,
                    started: Instant::now(),
                    failed: None,
                });
                self.select(Sel::Pending(id));
                let place = slot
                    .as_ref()
                    .map(|s| format!(" ({})", s.said))
                    .unwrap_or_default();
                (true, format!("{}: writing{place}…", job.name()))
            }
            Err(e) => {
                let _ = std::fs::remove_dir_all(&gen_dir);
                (false, e)
            }
        }
    }

    /// F (and Enter, a double-click, `a`) on a RUNDOWN slot:
    /// `radio-writer plan --slot ID [--regenerate]`, with its placeholder
    /// in the studio list at once; a failed fill of the same slot is
    /// retried in its row (the same id).
    pub fn fill_slot(&mut self, slot: &crate::slots::Slot, regenerate: bool) -> Result<(), String> {
        let job = JobKind::Plan(slot.id.clone(), regenerate);
        // Breaking news has a minute or two of lead: it never holds for
        // the voice's model to go.
        let hold = slot.kind != "breaking";
        self.jobs
            .start_held(job.clone(), jobs::plan_args(&slot.id, regenerate), hold)?;
        let again = self
            .pending
            .iter()
            .position(|p| p.slot_id.as_deref() == Some(slot.id.as_str()) && p.what.is_none());
        let p = Pending {
            id: self.pending_seq + 1,
            job,
            what: None,
            dir: PathBuf::new(),
            slot: None,
            slot_id: Some(slot.id.clone()),
            info: slot_info(slot),
            started: Instant::now(),
            failed: None,
        };
        match again {
            Some(i) => {
                let id = self.pending[i].id;
                self.pending[i] = Pending { id, ..p };
            }
            None => {
                self.pending_seq = p.id;
                self.pending.push(p);
            }
        }
        Ok(())
    }

    /// R on a failed placeholder: the same write again, in the same row.
    pub(super) fn retry(&mut self, id: u64) -> (bool, String) {
        let Some(i) = self.pending.iter().position(|p| p.id == id) else {
            return (false, "that write is gone".into());
        };
        let p = self.pending[i].clone();
        if p.failed.is_none() {
            return (false, format!("{}: still writing", p.job.name()));
        }
        let args = match (&p.what, &p.job) {
            (Some(what), _) => {
                let args = match self.gen_args(what, &p.dir) {
                    Ok(args) => args,
                    Err(e) => return (false, e),
                };
                let _ = std::fs::remove_dir_all(&p.dir);
                if let Err(e) = std::fs::create_dir_all(&p.dir) {
                    return (false, format!("cannot make {}: {e}", p.dir.display()));
                }
                args
            }
            (None, JobKind::Plan(slot, again)) => jobs::plan_args(slot, *again),
            (None, job) => return (false, format!("{}: cannot be retried", job.name())),
        };
        match self.jobs.start(p.job.clone(), args) {
            Ok(()) => {
                let p = &mut self.pending[i];
                p.failed = None;
                p.started = Instant::now();
                (true, format!("{}: writing again…", p.job.name()))
            }
            Err(e) => (false, e),
        }
    }
}

/// A user slot for a jingle placed in the RUNDOWN (now, when its write
/// starts; or when a hand-written one is saved): empty until its script is
/// written (the studio shows it writing), locked (the user's: the writer's
/// own plan leaves it alone).
fn place_slot(
    station: &mut Station,
    info: &KindInfo,
    when: &When,
    utc: chrono::DateTime<Utc>,
    jingle: Option<&Jingle>,
) -> Option<String> {
    let desk = station.slots.as_mut()?;
    let mut made = None;
    desk.edit(|d| {
        let at = match when {
            When::At { at } => *at,
            _ => utc,
        };
        let n = d.next_user_n();
        let id = d.free_id(at, "user", &n.to_string());
        let (kind, routine) = crate::slots::migrate::slot_kind(info);
        let title = jingle.map(|j| j.title.clone()).unwrap_or_default();
        let mut s = crate::slots::migrate::slot_for_jingle(
            id.clone(),
            jingle,
            &title,
            &kind,
            when,
            crate::slots::Origin::User,
            utc,
        );
        s.routine = routine;
        if jingle.is_none() {
            s.state = crate::slots::SlotState::Empty;
            s.reason = None;
            s.note = None;
            s.headline = None;
        }
        d.slots.push(s);
        d.sort();
        made = Some(id);
        true
    });
    made
}

/// Moves the script a write left in its own `dir` into `scripts` (one
/// rename, so readers never see half a file). Returns its id.
fn move_new_script(dir: &Path, scripts: &Path) -> Result<String, String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|it| {
            it.filter_map(|e| e.ok())
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| n.ends_with(jingles::SCRIPT_SUFFIX))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    let Some(name) = names.first() else {
        return Err("the writer wrote nothing".into());
    };
    std::fs::create_dir_all(scripts).map_err(|e| format!("scripts/: {e}"))?;
    let to = scripts.join(name);
    std::fs::rename(dir.join(name), &to)
        .map_err(|e| format!("cannot move {name} to scripts/: {e}"))?;
    Ok(name.trim_end_matches(jingles::SCRIPT_SUFFIX).to_string())
}

/// `p` shortened under the home folder (for messages).
fn short_path(p: &Path) -> String {
    let s = p.display().to_string();
    match s.find("/state/") {
        Some(i) => s[i + 1..].to_string(),
        None => s,
    }
}
