//! The actions ([`Action`]): [`Studio::act`] carries one out, one
//! function per action, and returns the station's outs and a JSON line
//! for headless mode.

use std::time::Instant;

use chrono::{DateTime, Utc};
use serde_json::json;

use super::*;

/// What the user asked the studio to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// `g`: git news, text only (same as Generate News without a slot).
    GitNews,
    /// The intro (same as Generate Routine intro without a slot).
    Intro,
    /// The writer writes a jingle; with a slot it is voiced and scheduled
    /// there when it is written.
    Generate {
        what: Gen,
        slot: Option<Slot>,
    },
    /// The writer writes this jingle again (same kind / routine /
    /// sources): new text, text only, the old files in state/replaced/.
    Regenerate {
        key: String,
    },
    /// Listen to a voiced jingle through the live radio sound, without
    /// airing it (no aired/ file).
    Preview {
        key: String,
    },
    /// A schedule entry moves to a new time.
    Move {
        n: u64,
        when: When,
    },
    /// A jingle being written: forget it (its row goes).
    DropPending {
        id: u64,
    },
    /// A jingle that failed to be written: the same write again, in its
    /// row.
    RetryPending {
        id: u64,
    },
    Write {
        kind: String,
        text: String,
        /// Voice it and schedule it here once written.
        slot: Option<Slot>,
    },
    Edit {
        key: String,
        text: String,
    },
    Voice {
        key: String,
    },
    AirNow {
        key: String,
    },
    Schedule {
        key: String,
        when: When,
        said: String,
    },
    Unschedule {
        n: u64,
    },
    Delete {
        key: String,
    },
}

/// What one action did.
struct Did {
    ok: bool,
    /// Said in the LOG (unless the station already said it).
    message: String,
    /// The station's outs (airing).
    outs: Vec<Out>,
    /// The station already said it (a refused air now): no second line.
    already_said: bool,
    /// A script written for a place: scheduled there and voiced next.
    landed: Option<(String, Slot)>,
}

impl From<(bool, String)> for Did {
    fn from((ok, message): (bool, String)) -> Self {
        Self {
            ok,
            message,
            outs: vec![],
            already_said: false,
            landed: None,
        }
    }
}

fn gone() -> Did {
    (false, "that jingle is gone".to_string()).into()
}

/// Did any of the station's log outs carry `field` (refused, waiting)?
fn logged(outs: &[Out], field: &str) -> bool {
    outs.iter()
        .any(|o| matches!(o, Out::Log(v) if v.get(field).is_some()))
}

/// The station's last LOG line, else `default`.
fn last_said(station: &Station, default: &str) -> String {
    station
        .log_lines
        .back()
        .map(|(_, t)| t.clone())
        .unwrap_or_else(|| default.into())
}

impl Studio {
    /// Carries out an action. Returns the station's outs (airing) and a
    /// JSON line for headless mode.
    pub fn act(
        &mut self,
        action: Action,
        station: &mut Station,
        now: Instant,
        utc: DateTime<Utc>,
    ) -> (Vec<Out>, serde_json::Value) {
        let did = match &action {
            Action::GitNews => self.git_news(station, utc),
            Action::Intro => self
                .generate(&Gen::Routine("intro".into()), &None, station, utc)
                .into(),
            Action::Generate { what, slot } => self.generate(what, slot, station, utc).into(),
            Action::Regenerate { key } => self.regenerate(key),
            Action::Preview { key } => self.preview(key, station, now),
            Action::Move { n, when } => move_entry(*n, when, station),
            Action::DropPending { id } => self.drop_pending(*id, station, utc),
            Action::RetryPending { id } => self.retry(*id).into(),
            Action::Write { kind, text, slot } => self.write(kind, text, slot, utc),
            Action::Edit { key, text } => self.edit(key, text),
            Action::Voice { key } => self.voice(key),
            Action::AirNow { key } => self.air_now(key, station, now, utc),
            Action::Schedule { key, when, said } => self.schedule(key, when, said, station, utc),
            Action::Unschedule { n } => unschedule(*n, station),
            Action::Delete { key } => self.delete(key, station),
        };
        if !did.already_said {
            station.say(did.message.clone());
        }
        let mut log = json!({"event": "studio", "ok": did.ok, "message": did.message});
        log["action"] = action_json(&action);
        let mut more = vec![];
        if let Some((id, slot)) = did.landed {
            self.land(&id, &slot, station, &mut more, utc);
        }
        if !more.is_empty() {
            log["then"] = json!(more);
        }
        (did.outs, log)
    }

    /// `g`: git news, text only.
    fn git_news(&mut self, station: &mut Station, utc: DateTime<Utc>) -> Did {
        match self.repo.clone() {
            Some(repo) => {
                let (ok, m) = self.generate(&Gen::News, &None, station, utc);
                if ok {
                    (true, format!("git-news: reading {}...", repo.display())).into()
                } else {
                    (false, m).into()
                }
            }
            None => self.generate(&Gen::News, &None, station, utc).into(),
        }
    }

    /// The writer writes this jingle again, into `state/regen/<id>/`.
    fn regenerate(&mut self, key: &str) -> Did {
        let Some(j) = self.find(key).cloned() else {
            return gone();
        };
        let what = match Gen::for_jingle(&j) {
            Err(why) => return (false, why).into(),
            Ok(what) => what,
        };
        let dir = self.regen_dir(&j.id);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let args = match &what {
            Gen::News => self.repo.as_ref().map(|r| jobs::git_news_args(r, &dir)),
            Gen::Routine(r) => Some(jobs::routine_args(r, &dir)),
            Gen::Retro(p) => Some(jobs::retro_args(p, self.repo.as_deref(), &dir)),
        };
        let Some(args) = args else {
            return (false, "git-news: no repo to regenerate from".to_string()).into();
        };
        match self.jobs.start(JobKind::Regenerate(j.id.clone()), args) {
            Ok(()) => {
                self.failed.remove(&j.id);
                let m = format!("regenerating {} ({})…", j.id, what.job().name());
                (true, m).into()
            }
            Err(e) => (false, e).into(),
        }
    }

    /// Plays a voiced jingle through the live radio sound, not aired.
    fn preview(&mut self, key: &str, station: &mut Station, now: Instant) -> Did {
        let Some(j) = self.find(key).cloned() else {
            return gone();
        };
        let Some(r) = &j.ready else {
            return (
                false,
                format!("{} is text only: v voices it first", j.title),
            )
                .into();
        };
        let outs = station.preview(
            &j.title,
            r.audio_path.clone(),
            r.segment.wants_radio_effect(),
            now,
        );
        let refused = logged(&outs, "refused");
        let mut did: Did = if refused {
            (false, "busy: something is on air".to_string()).into()
        } else {
            (true, format!("preview {} (not aired)", j.title)).into()
        };
        did.already_said = refused;
        did.outs = outs;
        did
    }

    /// Forgets a write (its row goes; a user slot made for it too).
    fn drop_pending(&mut self, id: u64, station: &mut Station, utc: DateTime<Utc>) -> Did {
        let Some(i) = self.pending.iter().position(|p| p.id == id) else {
            return (false, "that write is gone".to_string()).into();
        };
        let p = self.pending.remove(i);
        if self.selected == Some(Sel::Pending(id)) {
            self.selected = None;
        }
        // A job still running writes into a dir that is gone: its script
        // is never scheduled.
        if p.what.is_some() {
            let _ = std::fs::remove_dir_all(&p.dir);
            if let (Some(sid), Some(desk)) = (&p.slot_id, station.slots.as_mut())
                && desk
                    .slot(sid)
                    .is_some_and(|s| s.state == crate::slots::SlotState::Empty)
            {
                desk.skip(sid, utc);
                station.slots_soon();
            }
        }
        (true, format!("{} for {}: removed", p.job.name(), p.place())).into()
    }

    /// A new script, by hand; with a slot it lands there (voiced and
    /// scheduled).
    fn write(&mut self, kind: &str, text: &str, slot: &Option<Slot>, utc: DateTime<Utc>) -> Did {
        let id = match jingles::write_script(&self.dirs, kind, text, utc) {
            Ok((id, _)) => id,
            Err(e) => return (false, format!("not written: {e:#}")).into(),
        };
        self.refresh();
        self.selected = Some(Sel::Jingle(format!("script:{id}")));
        if let Some(slot) = slot {
            let mut did: Did = (true, format!("wrote {id}")).into();
            did.landed = Some((id, slot.clone()));
            did
        } else if self.voice_worker().is_some() {
            (true, format!("wrote {id}: in the voice queue")).into()
        } else {
            (true, format!("wrote {id} (text only: press v to voice it)")).into()
        }
    }

    /// A script's new text (a voiced one loses its voice).
    fn edit(&mut self, key: &str, text: &str) -> Did {
        let Some(j) = self.find(key).cloned() else {
            return gone();
        };
        if !j.editable() {
            return (false, format!("{} has no script to edit", j.title)).into();
        }
        match jingles::edit_script(&self.dirs, &j, text) {
            Ok(e) => {
                self.refresh();
                let extra = if e.moved_aside.is_some() {
                    " (old voice moved aside: text only again)"
                } else {
                    ""
                };
                (true, format!("edited {}{extra}", j.id)).into()
            }
            Err(e) => (false, format!("not saved: {e:#}")).into(),
        }
    }

    /// Starts the voice on a script (a re-voice moves the old voice aside).
    fn voice(&mut self, key: &str) -> Did {
        let Some(j) = self.find(key).cloned() else {
            return gone();
        };
        let Some(script) = &j.script else {
            return (false, format!("{} is already voiced", j.title)).into();
        };
        if self.jobs.running(&JobKind::Render(j.id.clone())) {
            return (false, format!("render {} is already running", j.id)).into();
        }
        // A re-voice: the old voice goes to state/replaced/ first.
        let again = match &j.segment_json {
            Some(seg) => match jingles::move_aside(&self.dirs, seg) {
                Ok(_) => " again (old voice moved aside)",
                Err(_) => " again",
            },
            None => "",
        };
        self.refresh();
        let args = jobs::render_args(script, &self.dirs.segments);
        match self.jobs.start(JobKind::Render(j.id.clone()), args) {
            Ok(()) => {
                self.failed.remove(&j.id);
                (true, format!("voicing {}{again}...", j.id)).into()
            }
            Err(e) => {
                self.failed.insert(j.id.clone(), e.clone());
                (false, e).into()
            }
        }
    }

    /// Airs a jingle now (one still being written or voiced waits).
    fn air_now(
        &mut self,
        key: &str,
        station: &mut Station,
        now: Instant,
        utc: DateTime<Utc>,
    ) -> Did {
        let Some(j) = self.find(key).cloned() else {
            return gone();
        };
        let outs = station.air_now(&j, now, utc);
        let mut did: Did = if logged(&outs, "waiting") {
            // Still being written or voiced: it airs once voiced.
            let mut d: Did = (true, last_said(station, "waiting to be voiced")).into();
            d.already_said = true;
            d
        } else if logged(&outs, "refused") {
            let mut d: Did = (false, last_said(station, "refused")).into();
            d.already_said = true;
            d
        } else {
            (true, format!("air now: {}", j.title)).into()
        };
        did.outs = outs;
        did
    }

    /// Puts a jingle in the schedule.
    fn schedule(
        &mut self,
        key: &str,
        when: &When,
        said: &str,
        station: &mut Station,
        utc: DateTime<Utc>,
    ) -> Did {
        let Some(j) = self.find(key).cloned() else {
            return gone();
        };
        station
            .schedule
            .add(&j.key, &j.title, &j.kind, when.clone(), said, utc);
        match station.schedule.error.clone() {
            Some(err) => (false, format!("scheduled, but not saved: {err}")).into(),
            None => (true, format!("scheduled {} {said}", j.title)).into(),
        }
    }

    /// Deletes a jingle's files (and its schedule entries).
    fn delete(&mut self, key: &str, station: &mut Station) -> Did {
        let Some(j) = self.find(key).cloned() else {
            return gone();
        };
        match jingles::delete(&j) {
            Ok(files) => {
                let unscheduled = station.schedule.forget(&j.key);
                self.refresh();
                let extra = if unscheduled > 0 {
                    format!(", {unscheduled} unscheduled")
                } else {
                    String::new()
                };
                (
                    true,
                    format!("deleted {} ({} files{extra})", j.title, files.len()),
                )
                    .into()
            }
            Err(e) => (false, format!("{e:#}")).into(),
        }
    }
}

/// A schedule entry moves to a new time.
fn move_entry(n: u64, when: &When, station: &mut Station) -> Did {
    let said = Slot::of(when.clone()).said;
    match station.schedule.set_when(n, when.clone(), &said) {
        Some(e) => (true, format!("moved {} {said}", e.title)).into(),
        None => (false, "not in the schedule".to_string()).into(),
    }
}

/// A schedule entry goes.
fn unschedule(n: u64, station: &mut Station) -> Did {
    match station.schedule.remove(n) {
        Some(e) => (true, format!("unscheduled {} ({})", e.title, e.said)).into(),
        None => (false, "not in the schedule".to_string()).into(),
    }
}

fn action_json(a: &Action) -> serde_json::Value {
    let slot_json = |s: &Option<Slot>| s.as_ref().map(|s| s.said.clone());
    match a {
        Action::GitNews => json!({"do": "git-news"}),
        Action::Intro => json!({"do": "intro"}),
        Action::Generate { what, slot } => {
            json!({"do": "generate", "job": what.job().name(), "at": slot_json(slot)})
        }
        Action::Regenerate { key } => json!({"do": "regenerate", "jingle": key}),
        Action::Preview { key } => json!({"do": "preview", "jingle": key}),
        Action::Move { n, when } => {
            json!({"do": "move", "entry": n, "to": Slot::of(when.clone()).said})
        }
        Action::DropPending { id } => json!({"do": "drop_pending", "id": id}),
        Action::RetryPending { id } => json!({"do": "retry", "id": id}),
        Action::Write { kind, text, slot } => {
            json!({"do": "write", "kind": kind, "text": text, "at": slot_json(slot)})
        }
        Action::Edit { key, text } => json!({"do": "edit", "jingle": key, "text": text}),
        Action::Voice { key } => json!({"do": "voice", "jingle": key}),
        Action::AirNow { key } => json!({"do": "air_now", "jingle": key}),
        Action::Schedule { key, said, .. } => {
            json!({"do": "schedule", "jingle": key, "when": said})
        }
        Action::Unschedule { n } => json!({"do": "unschedule", "entry": n}),
        Action::Delete { key } => json!({"do": "delete", "jingle": key}),
    }
}
