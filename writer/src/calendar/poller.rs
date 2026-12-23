//! The watch worker's calendar part. Every `poll_seconds` it reads the matched calendars, writes
//! each due reminder once (state `$RADIO_HOME/state/writer/calendar.json` plus the spool itself:
//! a reminder already written, voiced or aired is never written again), and retracts the
//! reminders of meetings that were moved, cancelled or declined since:
//!
//! - not voiced yet (no `segments/<id>.segment.json`): the script is rewritten with
//!   `expires_at` = now ("withdrawn": the voice skips an expired script; never deleted, so a
//!   voice that already read it never makes a segment of a file that is gone);
//! - voiced but not aired: the script is rewritten with `expires_at` = now ("expired"); the
//!   segment the voice already made keeps the old `expires_at` (the meeting's old start), see
//!   writer/CHECKPOINT.md for the contract proposal;
//! - aired: nothing to do.
//!
//! The permission is asked once per process, on a side thread (the macOS prompt must not stall
//! the git news); a denied permission is one status line, and the worker keeps working.

use super::plan::{self, Upcoming};
use super::{Access, CalendarCfg, CalendarSource, NoCalendar};
use crate::util::write_atomic;
use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Rec {
    pub uid: String,
    pub starts_at: DateTime<Utc>,
    pub written_at: DateTime<Utc>,
    /// Set when the meeting moved or went away and the script was retracted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retracted_at: Option<DateTime<Utc>>,
}

/// `$RADIO_HOME/state/writer/calendar.json`: reminder id -> what was written.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CalState {
    #[serde(default)]
    pub v: u32,
    #[serde(default)]
    pub reminders: BTreeMap<String, Rec>,
}

pub fn state_path(home: &Path) -> PathBuf {
    home.join("state").join("writer").join("calendar.json")
}

impl CalState {
    pub fn load(home: &Path) -> CalState {
        std::fs::read_to_string(state_path(home))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&mut self, home: &Path, now: DateTime<Utc>) -> Result<()> {
        self.v = 1;
        self.reminders
            .retain(|_, r| r.starts_at > now - Duration::days(2));
        let mut j = serde_json::to_string_pretty(self)?;
        j.push('\n');
        write_atomic(&state_path(home), j.as_bytes())
    }

    pub fn record(&mut self, u: &Upcoming, now: DateTime<Utc>) {
        self.reminders.insert(
            u.id.clone(),
            Rec {
                uid: u.event.uid.clone(),
                starts_at: u.event.starts_at,
                written_at: now,
                retracted_at: None,
            },
        );
    }
}

/// What happened to a retracted reminder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retract {
    /// Not voiced yet: the script now has `expires_at` = now (the voice skips it).
    Withdrawn,
    /// Voiced, not aired: the script now has `expires_at` = now.
    Expired,
    /// Already aired, or nothing left in the spool.
    Nothing,
}

/// Take back the reminder `id` (see the module docs).
pub fn retract(home: &Path, id: &str, now: DateTime<Utc>) -> Result<Retract> {
    let script = crate::reminder::path(&home.join("scripts"), id);
    if home_has_aired(home, id) {
        return Ok(Retract::Nothing);
    }
    let voiced = home
        .join("segments")
        .join(format!("{id}.segment.json"))
        .exists();
    if !script.exists() {
        return Ok(Retract::Nothing);
    }
    let mut j: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&script).with_context(|| format!("read {}", script.display()))?,
    )?;
    j["expires_at"] = crate::news::ts(now).into();
    crate::script::write_json(&home.join("scripts"), id, &j)?;
    Ok(if voiced {
        Retract::Expired
    } else {
        Retract::Withdrawn
    })
}

fn home_has_aired(home: &Path, id: &str) -> bool {
    home.join("aired").join(format!("{id}.aired.json")).exists()
}

/// The result of one poll.
#[derive(Debug, Default)]
pub struct Poll {
    /// Reminders to write now (the caller writes, then calls [`Poller::written`]).
    pub due: Vec<Upcoming>,
    /// (id, what happened) for meetings that moved or went away.
    pub retracted: Vec<(String, Retract)>,
    /// Upcoming events that will get a reminder (for the status line).
    pub upcoming: usize,
}

pub struct Poller {
    home: PathBuf,
    src: Box<dyn CalendarSource>,
    pub state: CalState,
    /// The permission request runs here (once per process).
    asking: Option<std::thread::JoinHandle<()>>,
    asked: bool,
    /// The short status for the worker's idle line ("calendar: 2 reminders ahead").
    pub note: Option<String>,
    pub written: usize,
}

impl Poller {
    pub fn new(home: &Path, src: Box<dyn CalendarSource>) -> Poller {
        Poller {
            home: home.to_path_buf(),
            src,
            state: CalState::load(home),
            asking: None,
            asked: false,
            note: None,
            written: 0,
        }
    }

    /// Read the calendar and decide. `Err` carries a one-line reason (permission, no matching
    /// calendar, EventKit error): nothing is retracted then.
    pub fn poll(&mut self, cfg: &CalendarCfg, now: DateTime<Utc>) -> Result<Poll, String> {
        match self.src.access() {
            Access::Granted => {}
            Access::NotDetermined => {
                if !self.asked {
                    self.asked = true;
                    eprintln!("{}", super::asking_line());
                    self.asking = Some(std::thread::spawn(|| {
                        let s = super::open_source();
                        match s.request_access() {
                            Ok(true) => eprintln!("calendar: access granted"),
                            Ok(false) => eprintln!("{}", super::no_permission_line()),
                            Err(e) => eprintln!("calendar: permission request failed: {e:#}"),
                        }
                    }));
                }
                return Err("calendar: waiting for the permission (macOS prompt)".into());
            }
            Access::Denied => return Err(super::no_permission_line()),
            Access::Unavailable(why) => return Err(format!("calendar: unavailable ({why})")),
        }
        let to = now + Duration::hours(cfg.lookahead_hours as i64);
        let events = match super::read_events(self.src.as_ref(), &cfg.matches, now, to) {
            Ok((_, ev)) => ev,
            Err(e) if e.is::<NoCalendar>() => return Err(format!("calendar: {e}")),
            Err(e) => return Err(format!("calendar: read failed: {e:#}")),
        };
        let p = plan::plan(&events, cfg, now);
        let mut restored_only = false;
        let mut out = Poll {
            upcoming: p.iter().filter(|u| u.skip.is_none()).count(),
            ..Default::default()
        };
        // Retract what no longer stands: same uid at another time, cancelled, declined, gone.
        let live: Vec<&str> = p
            .iter()
            .filter(|u| u.skip.is_none())
            .map(|u| u.id.as_str())
            .collect();
        let stale: Vec<String> = self
            .state
            .reminders
            .iter()
            .filter(|(id, r)| {
                r.retracted_at.is_none() && r.starts_at > now && !live.contains(&id.as_str())
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in stale {
            let what = retract(&self.home, &id, now).map_err(|e| format!("{e:#}"))?;
            if let Some(r) = self.state.reminders.get_mut(&id) {
                r.retracted_at = Some(now);
            }
            out.retracted.push((id, what));
        }
        for u in p {
            if !u.due(now) || out.due.iter().any(|d| d.id == u.id) {
                continue;
            }
            match self.state.reminders.get_mut(&u.id) {
                Some(r) if r.retracted_at.is_none() => continue,
                Some(r) => {
                    // Retracted earlier (moved and moved back, declined then accepted, a sync
                    // blip) and live again: bring it back. An aired one stays aired; otherwise
                    // the script is written again (a voiced segment of the same id and start is
                    // still right).
                    if home_has_aired(&self.home, &u.id) {
                        r.retracted_at = None;
                        restored_only = true;
                        continue;
                    }
                    out.due.push(u);
                    continue;
                }
                None => {}
            }
            if crate::reminder::present(&self.home, &u.id) {
                // Written by `radio-writer reminder` (or an earlier state was lost): remember it.
                self.state.record(&u, now);
                continue;
            }
            out.due.push(u);
        }
        if !out.retracted.is_empty() || restored_only {
            self.save(now);
        }
        Ok(out)
    }

    /// The caller wrote this reminder.
    pub fn written(&mut self, u: &Upcoming, now: DateTime<Utc>) {
        self.state.record(u, now);
        self.written += 1;
        self.save(now);
    }

    pub fn save(&mut self, now: DateTime<Utc>) {
        if let Err(e) = self.state.save(&self.home, now) {
            eprintln!("calendar: state save failed: {e:#}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::fake::FakeSource;
    use crate::calendar::{Availability, CalEvent};

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn ev(uid: &str, start: DateTime<Utc>) -> CalEvent {
        CalEvent {
            uid: uid.into(),
            title: format!("Meeting {uid}"),
            starts_at: start,
            ends_at: start + Duration::minutes(30),
            all_day: false,
            location: None,
            url: None,
            calendar: String::new(),
            availability: Availability::Busy,
            declined: false,
            reply: crate::calendar::Reply::Accepted,
            cancelled: false,
        }
    }

    fn src(events: &[CalEvent]) -> Box<dyn CalendarSource> {
        let mut s = FakeSource::new()
            .calendar("work", "me@health-samurai.io")
            .calendar("home", "Personal");
        for e in events {
            s = s.event("work", e.clone());
        }
        s = s.event("home", ev("private-1", at("2026-12-18T10:30:00Z")));
        Box::new(s)
    }

    /// Write what is due like the worker does (template words).
    fn run(p: &mut Poller, home: &Path, now: DateTime<Utc>) -> Poll {
        let cfg = CalendarCfg::default();
        let r = p.poll(&cfg, now).unwrap();
        let g = crate::news::Gen {
            offline: true,
            ..Default::default()
        };
        for u in &r.due {
            let (s, _) = crate::reminder::script(&g, u, now, plan::system_local);
            crate::reminder::write(&home.join("scripts"), &s).unwrap();
            p.written(u, now);
        }
        r
    }

    #[test]
    fn writes_once_only_from_matched_calendars() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path();
        let start = at("2026-12-18T10:30:00Z");
        let mut p = Poller::new(home, src(&[ev("standup", start)]));
        // 10:00: not due yet (written at 10:15).
        assert!(run(&mut p, home, at("2026-12-18T10:00:00Z")).due.is_empty());
        let r = run(&mut p, home, at("2026-12-18T10:15:00Z"));
        assert_eq!(r.due.len(), 1, "only the work calendar's event");
        assert_eq!(r.due[0].event.uid, "standup");
        // The next polls write nothing, also after a restart (state on disk).
        assert!(run(&mut p, home, at("2026-12-18T10:16:00Z")).due.is_empty());
        let mut p2 = Poller::new(home, src(&[ev("standup", start)]));
        assert!(
            run(&mut p2, home, at("2026-12-18T10:17:00Z"))
                .due
                .is_empty()
        );
        let n = std::fs::read_dir(home.join("scripts")).unwrap().count();
        assert_eq!(n, 1);
    }

    #[test]
    fn a_moved_meeting_retracts_the_old_reminder() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path();
        let start = at("2026-12-18T10:30:00Z");
        let mut p = Poller::new(home, src(&[ev("standup", start)]));
        let r = run(&mut p, home, at("2026-12-18T10:16:00Z"));
        let old = r.due[0].id.clone();
        assert!(home.join(format!("scripts/{old}.script.json")).exists());
        // Moved 20 minutes later, to 10:50: the old script expires now (it was not voiced;
        // review fix: never deleted).
        p.src = src(&[ev("standup", start + Duration::minutes(20))]);
        let r = run(&mut p, home, at("2026-12-18T10:17:00Z"));
        assert_eq!(r.retracted, [(old.clone(), Retract::Withdrawn)]);
        assert!(r.due.is_empty(), "the new time is not due yet");
        let j: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(home.join(format!("scripts/{old}.script.json"))).unwrap(),
        )
        .unwrap();
        assert_eq!(j["expires_at"], "2026-12-18T10:17:00Z");
        // At 10:35 the moved one is due, with a new id.
        let r = run(&mut p, home, at("2026-12-18T10:35:00Z"));
        assert_eq!(r.due.len(), 1);
        assert_ne!(r.due[0].id, old);
        assert!(r.retracted.is_empty(), "retracted once");
    }

    #[test]
    fn a_meeting_moved_and_moved_back_gets_its_reminder_again() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path();
        let start = at("2026-12-18T10:30:00Z");
        let mut p = Poller::new(home, src(&[ev("m1", start)]));
        let r = run(&mut p, home, at("2026-12-18T10:18:00Z"));
        let id = r.due[0].id.clone();
        let script = home.join(format!("scripts/{id}.script.json"));
        // Moved to 11:08: the unvoiced script expires now.
        p.src = src(&[ev("m1", start + Duration::minutes(38))]);
        let r = run(&mut p, home, at("2026-12-18T10:19:00Z"));
        assert_eq!(r.retracted, [(id.clone(), Retract::Withdrawn)]);
        assert!(script.exists());
        // Moved back to 10:30 (or a sync blip ended): the same reminder is written again, once.
        p.src = src(&[ev("m1", start)]);
        let r = run(&mut p, home, at("2026-12-18T10:20:00Z"));
        assert_eq!(r.due.len(), 1);
        assert_eq!(r.due[0].id, id);
        assert!(script.exists());
        assert!(p.state.reminders[&id].retracted_at.is_none());
        assert!(run(&mut p, home, at("2026-12-18T10:21:00Z")).due.is_empty());
        // After a restart too.
        let mut p2 = Poller::new(home, src(&[ev("m1", start)]));
        assert!(
            run(&mut p2, home, at("2026-12-18T10:22:00Z"))
                .due
                .is_empty()
        );
        // Voiced, then cancelled (expired), then back: the script is rewritten without the
        // early expiry.
        std::fs::create_dir_all(home.join("segments")).unwrap();
        std::fs::write(home.join(format!("segments/{id}.segment.json")), "{}").unwrap();
        let mut gone = ev("m1", start);
        gone.declined = true;
        p2.src = src(&[gone]);
        let r = run(&mut p2, home, at("2026-12-18T10:23:00Z"));
        assert_eq!(r.retracted, [(id.clone(), Retract::Expired)]);
        p2.src = src(&[ev("m1", start)]);
        let r = run(&mut p2, home, at("2026-12-18T10:24:00Z"));
        assert_eq!(r.due.len(), 1);
        let j: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&script).unwrap()).unwrap();
        assert_eq!(j["expires_at"], "2026-12-18T10:30:00Z");
        // Aired, retracted, back: nothing is written again.
        std::fs::create_dir_all(home.join("aired")).unwrap();
        std::fs::write(home.join(format!("aired/{id}.aired.json")), "{}").unwrap();
        p2.src = src(&[]);
        run(&mut p2, home, at("2026-12-18T10:25:00Z"));
        p2.state.reminders.get_mut(&id).unwrap().retracted_at = Some(at("2026-12-18T10:25:00Z"));
        p2.src = src(&[ev("m1", start)]);
        assert!(
            run(&mut p2, home, at("2026-12-18T10:26:00Z"))
                .due
                .is_empty()
        );
        assert!(p2.state.reminders[&id].retracted_at.is_none());
    }

    #[test]
    fn duplicate_events_in_two_matched_calendars_are_written_once() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path();
        let start = at("2026-12-18T10:30:00Z");
        let s = FakeSource::new()
            .calendar("a", "me@health-samurai.io")
            .calendar("b", "team@health-samurai.io")
            .event("a", ev("m1", start))
            .event("b", ev("m1", start));
        let mut p = Poller::new(home, Box::new(s));
        assert_eq!(run(&mut p, home, at("2026-12-18T10:18:00Z")).due.len(), 1);
    }

    #[test]
    fn a_cancelled_voiced_reminder_expires() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path();
        let start = at("2026-12-18T10:30:00Z");
        let mut p = Poller::new(home, src(&[ev("standup", start)]));
        let r = run(&mut p, home, at("2026-12-18T10:16:00Z"));
        let id = r.due[0].id.clone();
        std::fs::create_dir_all(home.join("segments")).unwrap();
        std::fs::write(home.join(format!("segments/{id}.segment.json")), "{}").unwrap();
        let mut gone = ev("standup", start);
        gone.cancelled = true;
        p.src = src(&[gone]);
        let now = at("2026-12-18T10:20:00Z");
        let r = run(&mut p, home, now);
        assert_eq!(r.retracted, [(id.clone(), Retract::Expired)]);
        let j: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(home.join(format!("scripts/{id}.script.json"))).unwrap(),
        )
        .unwrap();
        assert_eq!(j["expires_at"], "2026-12-18T10:20:00Z");
        // A meeting that simply vanished from the calendar is retracted the same way; an
        // already aired one is left alone.
        assert_eq!(retract(home, "nope", now).unwrap(), Retract::Nothing);
    }

    #[test]
    fn no_matching_calendar_or_permission_is_an_error_and_retracts_nothing() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path();
        let start = at("2026-12-18T10:30:00Z");
        let mut p = Poller::new(home, src(&[ev("standup", start)]));
        run(&mut p, home, at("2026-12-18T10:16:00Z"));
        let cfg = CalendarCfg {
            matches: vec!["nothing-like-this".into()],
            ..CalendarCfg::default()
        };
        let e = p.poll(&cfg, at("2026-12-18T10:17:00Z")).unwrap_err();
        assert!(e.contains("no calendar title contains"), "{e}");
        assert_eq!(std::fs::read_dir(home.join("scripts")).unwrap().count(), 1);
        let mut denied = FakeSource::new();
        denied.access = Access::Denied;
        p.src = Box::new(denied);
        let e = p
            .poll(&CalendarCfg::default(), at("2026-12-18T10:17:00Z"))
            .unwrap_err();
        assert!(
            e.starts_with("calendar: no permission (System Settings > Privacy"),
            "{e}"
        );
    }
}
