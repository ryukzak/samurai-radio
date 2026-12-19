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

/// A jingle the writer is writing for a place (or failed to).
#[derive(Clone, Debug)]
pub struct Pending {
    /// Stable for the row's life (the timeline's `pending:<id>`, x drops
    /// this write and no other).
    pub id: u64,
    pub job: JobKind,
    /// `state/gen/<id>/`: the writer writes here, so a script another
    /// write lands in scripts/ meanwhile is never taken for this one.
    pub dir: PathBuf,
    pub slot: Slot,
    pub info: KindInfo,
    pub started: Instant,
    pub failed: Option<String>,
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
                if !d.ok {
                    let text = format!("{what} {id} failed: {}", d.message);
                    logs.push(
                        json!({"event": "slot_plan", "id": id, "ok": false, "message": text}),
                    );
                    station.say(text);
                    return;
                }
                self.refresh();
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
                    Err(d.message.clone())
                };
                let _ = std::fs::remove_dir_all(&dir);
                match landed {
                    Err(why) => self.pending[i].failed = Some(why),
                    Ok(id) => {
                        let p = self.pending.remove(i);
                        self.land(&id, &p.slot, station, logs);
                    }
                }
            }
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

    /// A script written for a place: scheduled there, and voiced.
    pub(super) fn land(
        &mut self,
        id: &str,
        slot: &Slot,
        station: &mut Station,
        logs: &mut Vec<serde_json::Value>,
    ) {
        self.refresh();
        let key = format!("script:{id}");
        let Some(j) = self.find(&key).cloned() else {
            station.say(format!("{id} is not in scripts/: not scheduled"));
            return;
        };
        let e = station.schedule.add(
            &j.key,
            &j.title,
            &j.kind,
            slot.when.clone(),
            &slot.said,
            Utc::now(),
        );
        let voicing = match &j.script {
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
        };
        let text = format!("scheduled {} {} ({voicing})", j.title, slot.said);
        logs.push(json!({"event": "landed", "jingle": j.key, "entry": e.n, "when": slot.said, "voicing": voicing}));
        self.selected = Some(Sel::Entry(e.n));
        station.say(text);
    }

    /// Starts the writer for `gen`; with a slot, a placeholder row waits
    /// in the timeline until it is written.
    pub(super) fn generate(&mut self, what: &Gen, slot: &Option<Slot>) -> (bool, String) {
        // With a slot the writer writes into the write's own dir (moved to
        // scripts/ when it ends); without one, straight into scripts/.
        let id = self.pending_seq + 1;
        let gen_dir = self.dirs.state.join("gen").join(id.to_string());
        let out = if slot.is_some() {
            let _ = std::fs::remove_dir_all(&gen_dir);
            if let Err(e) = std::fs::create_dir_all(&gen_dir) {
                return (false, format!("cannot make {}: {e}", gen_dir.display()));
            }
            gen_dir.clone()
        } else {
            self.dirs.scripts.clone()
        };
        let args = match what {
            Gen::News => match &self.repo {
                None => {
                    return (
                        false,
                        "git-news: no repo (start the player in a git repo or set News repo in settings)"
                            .to_string(),
                    );
                }
                Some(repo) => jobs::git_news_args(repo, &out),
            },
            Gen::Routine(r) => jobs::routine_args(r, &out),
            Gen::Retro(p) => jobs::retro_args(p, self.repo.as_deref(), &out),
        };
        let job = what.job();
        match self.jobs.start(job.clone(), args) {
            Ok(()) => {
                let place = match slot {
                    Some(slot) => {
                        self.pending_seq = id;
                        self.pending.push(Pending {
                            id,
                            dir: gen_dir,
                            job: job.clone(),
                            slot: slot.clone(),
                            info: what.info(),
                            started: Instant::now(),
                            failed: None,
                        });
                        format!(" ({})", slot.said)
                    }
                    None => String::new(),
                };
                (true, format!("{}: writing{place}…", job.name()))
            }
            Err(e) => {
                if slot.is_some() {
                    let _ = std::fs::remove_dir_all(&gen_dir);
                }
                (false, e)
            }
        }
    }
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
