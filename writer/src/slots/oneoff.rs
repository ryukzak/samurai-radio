//! The writer's one-off hard slots (README "One-off slots"): a calendar reminder (`origin:
//! reminder`, at = the reminder time, `event_uid`) and breaking news (`origin: breaking`, at =
//! when it was written). Both are made in state `voicing` with their script, so `plan` never
//! writes them again; the player derives `ready` from the segment.

use super::clock::Schedule;
use super::day::{self, Slot};
use anyhow::Result;
use chrono::{DateTime, Local, Utc};
use sha2::{Digest, Sha256};
use std::path::Path;

fn hash8(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .take(4)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `YYYYMMDD-HHMM-<origin>-<key>` in local time.
fn one_off_id(at: DateTime<Utc>, origin: &str, key: &str) -> String {
    format!(
        "{}-{origin}-{key}",
        at.with_timezone(&Local).format("%Y%m%d-%H%M")
    )
}

/// Add (or refresh) the slot of a one-off: same id = the same slot, never a second one.
fn put(home: &Path, mut slot: Slot, now: DateTime<Utc>) -> Result<String> {
    // Cast: the slot is read by its script's speaker (final: the script is written).
    slot.speaker = slot.script_id.as_deref().and_then(|sid| {
        let p = crate::compose::script_path(&home.join("scripts"), sid);
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()?;
        v["speaker"].as_str().map(String::from)
    });
    let at = slot.at_utc().unwrap_or(now);
    let date = at.with_timezone(&Local).date_naive();
    let sched = Schedule::load(home).unwrap_or_default();
    let id = slot.id.clone();
    day::update(
        home,
        date,
        now,
        || sched.new_day(date, &Local),
        |d| match d.slot_mut(&slot.id) {
            Some(s) if s.locked => {}
            // Written again (the meeting moved back): the slot comes back.
            Some(s) if s.state == day::SKIPPED && s.reason.as_deref() == Some("superseded") => {
                s.state = day::VOICING.into();
                s.reason = None;
                s.note = None;
                s.script_id = slot.script_id.clone();
                s.headline = slot.headline.clone();
                s.speaker = slot.speaker.clone();
            }
            Some(s) if s.state == day::VOICING => {
                s.script_id = slot.script_id.clone();
                s.headline = slot.headline.clone();
                s.speaker = slot.speaker.clone();
            }
            Some(_) => {}
            None => d.slots.push(slot),
        },
    )?;
    Ok(id)
}

/// CAL: the hard slot of a reminder just written (`script_id` = the reminder script).
pub fn reminder(
    home: &Path,
    event_uid: &str,
    starts_at: DateTime<Utc>,
    remind_at: DateTime<Utc>,
    script_id: &str,
    headline: &str,
    now: DateTime<Utc>,
) -> Result<String> {
    let key = hash8(&format!("{event_uid}\0{}", day::ts(starts_at)));
    let mut s = Slot::new(
        one_off_id(remind_at, "reminder", &key),
        remind_at,
        "routine",
        "reminder",
    );
    s.routine = Some("reminder".into());
    s.hardness = "hard".into();
    s.state = day::VOICING.into();
    s.script_id = Some(script_id.into());
    s.headline = Some(crate::util::truncate(headline, 160));
    s.event_uid = Some(event_uid.into());
    put(home, s, now)
}

/// CAL: the meeting moved or was cancelled: its reminder slot (found by script id, today and
/// tomorrow) is skipped (`superseded`) unless it already aired.
pub fn retract_reminder(home: &Path, script_id: &str, now: DateTime<Utc>) -> Result<usize> {
    let today = now.with_timezone(&Local).date_naive();
    let mut n = 0;
    for date in [today, today.succ_opt().unwrap_or(today)] {
        if day::read(home, date)?.is_none_or(|d| {
            !d.slots
                .iter()
                .any(|s| s.script_id.as_deref() == Some(script_id))
        }) {
            continue;
        }
        let sched = Schedule::load(home).unwrap_or_default();
        day::update(
            home,
            date,
            now,
            || sched.new_day(date, &Local),
            |d| {
                for s in d.slots.iter_mut() {
                    if s.origin == "reminder"
                        && s.script_id.as_deref() == Some(script_id)
                        && !s.locked
                        && !matches!(s.state.as_str(), "aired" | "skipped" | "missed")
                    {
                        s.state = day::SKIPPED.into();
                        s.reason = Some("superseded".into());
                        s.note = Some("the meeting moved or was cancelled".into());
                        n += 1;
                    }
                }
            },
        )?;
    }
    Ok(n)
}

/// Breaking news just written by `watch`: a hard slot at `now`.
pub fn breaking(
    home: &Path,
    script_id: &str,
    headline: &str,
    now: DateTime<Utc>,
) -> Result<String> {
    let mut s = Slot::new(
        one_off_id(now, "breaking", &hash8(script_id)),
        now,
        "breaking",
        "breaking",
    );
    s.hardness = "hard".into();
    s.state = day::VOICING.into();
    s.script_id = Some(script_id.into());
    s.headline = Some(crate::util::truncate(headline, 160));
    put(home, s, now)
}
