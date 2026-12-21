//! Slots and jingles: which studio jingle fills a slot, the slot kind of a
//! jingle, and the one-time move of `state/player-schedule.json` into
//! `migrated` slots (contracts/README.md "Compatibility").

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};

use super::{Anchor, AnchorKind, Desk, Hardness, Origin, Slot, SlotState, cut};
use crate::jingles::{Jingle, Origin as JOrigin};
use crate::kind::{Kind, KindInfo};
use crate::schedule::{Schedule, When};

/// A slot's `kind` and `routine` for a jingle's kind.
pub fn slot_kind(info: &KindInfo) -> (String, Option<String>) {
    match info.kind {
        Kind::Routine => (
            "routine".into(),
            Some(info.routine.clone().unwrap_or_else(|| "station_id".into())),
        ),
        Kind::Breaking => ("breaking".into(), None),
        Kind::Retro => ("retro".into(), None),
        Kind::News | Kind::Other => ("news".into(), None),
    }
}

/// The slot's `segment_id` for a voiced jingle: `library/<id>` for the
/// library, else the segment's id.
pub fn segment_ref(j: &Jingle) -> Option<String> {
    let ready = j.ready.as_ref()?;
    Some(match j.origin {
        JOrigin::Library => format!("library/{}", ready.segment.id),
        _ => ready.segment.id.clone(),
    })
}

/// The slot's `script_id` for a jingle, if it has a script.
pub fn script_ref(j: &Jingle) -> Option<String> {
    (j.origin == JOrigin::Script).then(|| j.id.clone())
}

/// The jingle that fills `slot`: its script (voiced or not), else its
/// segment (`library/<id>` is a library jingle).
pub fn jingle_for<'a>(slot: &Slot, list: &'a [Jingle]) -> Option<&'a Jingle> {
    if let Some(lib) = slot
        .segment_id
        .as_deref()
        .and_then(|s| s.strip_prefix("library/"))
    {
        return crate::jingles::find_in(list, &format!("lib:{lib}"));
    }
    if let Some(script) = &slot.script_id {
        let by_script = list.iter().find(|j| j.key == format!("script:{script}"));
        // A segment whose script is not in scripts/ (any more).
        let by_segment = || {
            list.iter()
                .filter(|j| j.origin != JOrigin::Library)
                .find(|j| {
                    j.ready
                        .as_ref()
                        .is_some_and(|r| &r.segment.script_id == script)
                })
        };
        if let Some(j) = by_script.or_else(by_segment) {
            return Some(j);
        }
    }
    let seg = slot.segment_id.as_ref()?;
    list.iter().find(|j| {
        j.ready.as_ref().is_some_and(|r| &r.segment.id == seg)
            || j.key == format!("seg:{seg}")
            || j.key == format!("lib:{seg}")
    })
}

/// A slot for a jingle the user placed (a studio `t`, "air when voiced",
/// a migrated row): locked, ready when voiced, else voicing.
pub fn slot_for_jingle(
    id: String,
    j: Option<&Jingle>,
    title: &str,
    kind: &str,
    when: &When,
    origin: Origin,
    utc: DateTime<Utc>,
) -> Slot {
    let info = j
        .map(|j| j.info.clone())
        .unwrap_or_else(|| KindInfo::of(kind));
    let (k, routine) = slot_kind(&info);
    let (at, hardness, anchor) = match when {
        When::At { at } => (*at, Hardness::Hard, None),
        When::AfterTrack => (
            utc,
            Hardness::Soft,
            Some(Anchor {
                kind: AnchorKind::AfterTrack,
                url: None,
                label: None,
            }),
        ),
        When::BeforeEpisode { url, label } => (
            utc,
            Hardness::Soft,
            Some(Anchor {
                kind: AnchorKind::BeforeEpisode,
                url: Some(url.clone()),
                label: Some(label.clone()),
            }),
        ),
    };
    let mut s = Slot::new(id, at, &k, hardness, origin);
    s.routine = routine;
    if hardness == Hardness::Soft {
        // Tied to a boundary, not a window.
        s.window_minutes = Some(1440);
    }
    s.anchor = anchor;
    s.headline = Some(cut(title, 160));
    s.locked = true;
    s.updated_at = Some(utc);
    if let Some(j) = j {
        s.script_id = script_ref(j);
        s.segment_id = segment_ref(j);
    }
    if s.segment_id.is_some() {
        s.state = SlotState::Ready;
    } else if s.script_id.is_some() {
        s.state = SlotState::Voicing;
    } else {
        // Its jingle is gone: nothing to air.
        s.state = SlotState::Missed;
        s.reason = Some(super::Reason::Failed);
        s.note = Some("its jingle is gone".into());
    }
    s
}

/// Moves the entries of `player-schedule.json` into today's day file as
/// `migrated` slots and renames the file `.migrated`. Returns how many
/// moved (0: nothing to do).
pub fn migrate(desk: &mut Desk, path: &Path, list: &[Jingle], utc: DateTime<Utc>) -> usize {
    if !path.exists() {
        return 0;
    }
    let old = Schedule::load(path);
    if old.error.is_some() {
        return 0;
    }
    let entries = old.entries.clone();
    if !entries.is_empty() {
        desk.edit(|d| {
            for e in &entries {
                let j = crate::jingles::find_in(list, &e.jingle);
                let at = match e.when {
                    When::At { at } => at,
                    _ => utc,
                };
                let id = d.free_id(at, "migrated", &e.n.to_string());
                let mut s =
                    slot_for_jingle(id, j, &e.title, &e.kind, &e.when, Origin::Migrated, utc);
                if j.is_none()
                    && let Some(script) = e.jingle.strip_prefix("script:")
                {
                    s.script_id = Some(script.into());
                    s.state = SlotState::Voicing;
                    s.reason = None;
                    s.note = None;
                }
                s.headline = Some(cut(&format!("{} (was: {})", e.title, e.said), 160));
                d.slots.push(s);
            }
            true
        });
    }
    let mut aside = path.as_os_str().to_owned();
    aside.push(".migrated");
    let _ = std::fs::rename(path, PathBuf::from(aside));
    entries.len()
}
