//! The station's slot driver (docs/slots-design.md section 6). Once a
//! second it reads the day file and keeps it true to what it sees:
//! a voicing slot whose segment appeared is `ready`; a slot whose time
//! (hard) or window (soft) passed is `missed`; a ready slot whose segment
//! expired is `missed` (`expired`). Then it arms the slots that may air:
//! each becomes a row of the station's (in-memory) schedule, which the
//! airing machine already knows how to air:
//!
//! - hard: a timed row at `at` (the radio break-in over the music);
//! - soft: inside `[at, at + window]`, at the episode's end when it falls
//!   in the window (an "after this track" row), else over the ducked music
//!   now (a timed row); never cutting a mix;
//! - a user slot tied to a boundary: an "after this track" or "before
//!   episode" row.
//!
//! MANUAL arms only merge news, the user's own slots and "air now"; AUTO
//! arms every ready slot. News slots obey the news rules at airing time.
//! When the row airs, the slot is `aired`. Rows nobody armed (a studio `t`,
//! merge news, "air now" on a jingle still voicing) become one-off slots,
//! so the day file is the log of the day.

use chrono::TimeDelta;

use super::*;
use crate::schedule::When;
use crate::slots::migrate::{self, jingle_for, segment_ref, slot_for_jingle};
use crate::slots::program;
use crate::slots::rules::{self, News};
use crate::slots::{AnchorKind, Desk, Hardness, Origin, Reason, Slot, SlotState};

use super::blocks;

/// Two slots ticks further apart than this: the station was off air in
/// between (the Mac slept, or the player hung).
const OFFLINE_GAP: TimeDelta = TimeDelta::seconds(90);

/// How long before a soft slot's window closes it stops waiting for a
/// track end and airs over the music: room for the break-in to start
/// (the next due check, the duck) before the slot could go missed.
pub const BREAK_IN_LEAD: TimeDelta = TimeDelta::seconds(30);

/// When a soft slot stops waiting for a track end: `BREAK_IN_LEAD` before
/// its window closes (never before its time).
fn fallback_at(s: &Slot) -> DateTime<Utc> {
    (s.deadline() - BREAK_IN_LEAD).max(s.at)
}

/// What the driver says about one slot, for the LOG and headless.
struct Note {
    id: String,
    state: SlotState,
    reason: Option<Reason>,
    text: String,
}

/// Enter ("air now") puts a slot this many seconds after now.
pub const AIR_NOW_SECONDS: i64 = 5;

impl Station {
    /// The station on the program clock: `desk` is today's day file. The
    /// old `player-schedule.json` (if `old` exists) moves into `migrated`
    /// slots once, and the station's schedule becomes the in-memory list
    /// of armed slots.
    pub fn with_slots(
        mut self,
        mut desk: Desk,
        old: Option<&std::path::Path>,
        utc: DateTime<Utc>,
    ) -> Self {
        desk.refresh(utc);
        if let Some(path) = old {
            let list = jingles::list(&self.dirs);
            let n = migrate::migrate(&mut desk, path, &list, utc);
            if n > 0 {
                self.say(format!(
                    "{n} scheduled jingle(s) moved into today's slots (player-schedule.json.migrated)"
                ));
            }
        }
        self.schedule = Schedule::default();
        self.slots = Some(desk);
        self
    }

    /// True on the program clock.
    pub fn slots_on(&self) -> bool {
        self.slots.is_some()
    }

    /// The station's cast (the default one off the program clock).
    pub fn cast(&self) -> &crate::cast::Cast {
        static DEFAULT: std::sync::OnceLock<crate::cast::Cast> = std::sync::OnceLock::new();
        match &self.slots {
            Some(d) => &d.cast,
            None => DEFAULT.get_or_init(crate::cast::Cast::builtin),
        }
    }

    /// When the episode on now ends, if it plays and its length is known.
    /// None when no track end will come by itself: paused, between
    /// tracks, ENDED (the end of the playlist or a single file), failed,
    /// loading.
    pub fn episode_end(&self, utc: DateTime<Utc>) -> Option<DateTime<Utc>> {
        if self.user_paused()
            || self.between.is_some()
            || !self.app.loaded()
            || !matches!(self.app.state, State::Playing | State::Buffering)
        {
            return None;
        }
        let left = self.app.duration? - self.app.position;
        (left >= 0.).then(|| utc + TimeDelta::milliseconds((left * 1000.) as i64))
    }

    /// The music stopped for good (ENDED at the end of the playlist or a
    /// single file, or failed) and no break between tracks runs: no track
    /// end will come.
    fn stopped(&self) -> bool {
        self.between.is_none() && matches!(self.app.state, State::Ended | State::Error(_))
    }

    /// Once a second: read the day file, keep it true, arm what may air.
    pub(super) fn slots_tick(&mut self, utc: DateTime<Utc>, now: Instant, out: &mut Vec<Out>) {
        let Some(mut desk) = self.slots.take() else {
            return;
        };
        let before: Vec<(String, SlotState)> = desk
            .slots()
            .iter()
            .map(|s| (s.id.clone(), s.state))
            .collect();
        desk.refresh(utc);
        if let Some(p) = desk.auto_start(utc) {
            self.program_started(&p, utc, out);
        }
        self.blocks_tick(&mut desk, utc, now, out);
        let list = jingles::list(&self.dirs);
        let blocks_now = desk
            .day
            .as_ref()
            .map(|d| d.blocks.clone())
            .unwrap_or_default();
        let mut notes = vec![];
        self.adopt_rows(&mut desk, &list, utc, &mut notes);
        let on_air_entry = self.on_air().and_then(|i| i.entry);
        let armed: Vec<String> = desk
            .links
            .iter()
            .filter(|(n, _)| {
                self.schedule.entries.iter().any(|e| e.n == **n) || on_air_entry == Some(**n)
            })
            .map(|(_, id)| id.clone())
            .collect();
        let on_air_slot = on_air_entry.and_then(|n| desk.links.get(&n).cloned());
        let expired_now = |s: &Slot| {
            jingle_for(s, &list)
                .and_then(|j| j.ready.as_ref())
                .and_then(|r| DateTime::parse_from_rfc3339(&r.segment.expires_at).ok())
                .is_some_and(|e| e.with_timezone(&Utc) <= utc)
        };
        // The station was off air (not running, or the Mac slept) before
        // the first tick of this run, and between two ticks far apart.
        let first = *self.slots_first_tick.get_or_insert(utc);
        let last = self.slots_last_tick.replace(utc);
        let offline_at = |t: DateTime<Utc>| {
            t < first || last.is_some_and(|l| utc - l > OFFLINE_GAP && t > l)
        };
        desk.edit(|d| {
            let mut changed = false;
            for s in d.slots.iter_mut().filter(|s| !s.state.closed()) {
                let was = s.state;
                let j = jingle_for(s, &list);
                match s.state {
                    SlotState::Voicing | SlotState::Planned | SlotState::Writing
                        if j.is_some_and(|j| j.voiced()) && s.script_id.is_some() =>
                    {
                        s.state = SlotState::Ready;
                        s.segment_id = j.and_then(segment_ref);
                        // Its real length, for the talk cap.
                        s.seconds = j
                            .and_then(|j| j.ready.as_ref())
                            .map(|r| (r.segment.duration_seconds * 10.).round() / 10.)
                            .or(s.seconds);
                    }
                    SlotState::Ready if !j.is_some_and(|j| j.voiced()) => {
                        // Edited (its old voice moved aside) or deleted.
                        if j.is_some() && s.script_id.is_some() {
                            s.state = SlotState::Voicing;
                            s.segment_id = None;
                        } else {
                            s.state = SlotState::Missed;
                            s.reason = Some(Reason::Failed);
                            s.note = Some("its jingle is gone".into());
                        }
                    }
                    SlotState::Ready if expired_now(s) && !armed.contains(&s.id) => {
                        s.state = SlotState::Missed;
                        s.reason = Some(Reason::Expired);
                    }
                    _ => {}
                }
                // Armed hard and boundary slots wait for their row; an armed
                // soft slot whose window passed (paused, busy) is missed.
                let held = armed.contains(&s.id)
                    && (s.hard()
                        || s.anchor.is_some()
                        || on_air_slot.as_deref() == Some(s.id.as_str()));
                if !s.state.closed() && blocks::deadline(s, &blocks_now) < utc && !held {
                    // A soft slot whose window ended inside a block was
                    // held there, not missed.
                    match blocks::soft_hold(s, &blocks_now) {
                        Some(b) => {
                            s.state = SlotState::Skipped;
                            s.reason = Some(match b.kind {
                                program::BlockKind::Meeting => Reason::Meeting,
                                program::BlockKind::Quiet => Reason::Quiet,
                            });
                            s.block_id = Some(b.id.clone());
                        }
                        None => {
                            s.state = SlotState::Missed;
                            s.reason = Some(Reason::Late);
                            if offline_at(blocks::deadline(s, &blocks_now)) {
                                s.note = Some(crate::slots::OFFLINE_NOTE.into());
                            }
                        }
                    }
                }
                if s.state != was {
                    s.updated_at = Some(utc);
                    changed = true;
                }
            }
            changed
        });
        self.unarm_stale(&mut desk, on_air_entry, utc);
        self.arm(&mut desk, &list, utc, &mut notes);
        // What changed since the last look (the writer's work too).
        for s in desk.slots() {
            let old = before.iter().find(|(id, _)| *id == s.id).map(|(_, st)| *st);
            if old.is_some() && old != Some(s.state) || old.is_none() && !before.is_empty() {
                notes.push(Note {
                    id: s.id.clone(),
                    state: s.state,
                    reason: s.reason,
                    text: format!(
                        "{} {}: {}",
                        crate::timefmt::hm(s.at.with_timezone(&Local)),
                        s.badge(),
                        s.summary()
                    ),
                });
            }
        }
        if let Some(e) = desk.error.take()
            && self.reported.insert(format!("slots-error-{e}"))
        {
            self.log(
                out,
                format!("slots: {e}"),
                json!({"event": "slots_error", "message": e}),
            );
        }
        self.slots = Some(desk);
        let mut seen = HashSet::new();
        for n in notes {
            if !seen.insert((n.id.clone(), n.state)) {
                continue;
            }
            self.log(
                out,
                format!("slot {}", n.text),
                json!({"event": "slot", "id": n.id, "state": n.state, "reason": n.reason, "text": n.text}),
            );
        }
    }

    /// Schedule rows the driver did not arm become one-off slots: merge
    /// news (`merge`, hard) and the user's (`user`, locked).
    fn adopt_rows(
        &mut self,
        desk: &mut Desk,
        list: &[Jingle],
        utc: DateTime<Utc>,
        notes: &mut Vec<Note>,
    ) {
        let new: Vec<Entry> = self
            .schedule
            .entries
            .iter()
            .filter(|e| !desk.links.contains_key(&e.n))
            .cloned()
            .collect();
        for e in new {
            let j = crate::jingles::find_in(list, &e.jingle);
            let asap = crate::asap::is_asap_entry(&e);
            let origin = if asap { Origin::Merge } else { Origin::User };
            let at = match e.when {
                When::At { at } => at,
                _ => utc,
            };
            let mut made = None;
            desk.edit(|d| {
                let key = if asap {
                    let id = j.map(|j| j.id.clone()).unwrap_or_else(|| e.jingle.clone());
                    let id = id.trim_start_matches("git-merge-").to_string();
                    id.chars().take(7).collect()
                } else {
                    d.next_user_n().to_string()
                };
                let id = d.free_id(at, origin.word(), &key);
                let mut s = slot_for_jingle(id.clone(), j, &e.title, &e.kind, &e.when, origin, utc);
                if asap {
                    s.locked = false;
                }
                d.slots.push(s);
                made = Some(id);
                true
            });
            if let Some(id) = made {
                desk.links.insert(e.n, id.clone());
                notes.push(Note {
                    id: id.clone(),
                    state: desk.slot(&id).map(|s| s.state).unwrap_or(SlotState::Ready),
                    reason: None,
                    text: format!("{}: {} ({})", origin.word(), e.title, e.said),
                });
            }
        }
    }

    /// Armed rows whose slot is gone, closed, moved or out of its window
    /// are taken back (or moved); a soft slot waiting for a track end that
    /// did not come inside its window airs over the music now.
    fn unarm_stale(&mut self, desk: &mut Desk, on_air_entry: Option<u64>, utc: DateTime<Utc>) {
        let auto = self.settings.air_mode == AirMode::Auto;
        let links: Vec<(u64, String)> = desk.links.iter().map(|(n, s)| (*n, s.clone())).collect();
        for (n, id) in links {
            if on_air_entry == Some(n) {
                continue;
            }
            let entry = self.schedule.entries.iter().find(|e| e.n == n).cloned();
            let Some(entry) = entry else {
                // Not on air and not aired (that drops the link): the user
                // took the row off in the studio (x), or its jingle is gone.
                // A user's own slot goes; another is skipped.
                desk.links.remove(&n);
                desk.edit(|d| {
                    let Some(i) = d.slots.iter().position(|s| s.id == id) else {
                        return false;
                    };
                    if d.slots[i].state.closed() {
                        return false;
                    }
                    if matches!(d.slots[i].origin, Origin::User | Origin::Migrated) {
                        d.slots.remove(i);
                    } else {
                        let s = &mut d.slots[i];
                        s.state = SlotState::Skipped;
                        s.reason = Some(Reason::User);
                        s.note = Some("taken off in the studio".into());
                        s.updated_at = Some(utc);
                    }
                    true
                });
                continue;
            };
            let slot = desk.slot(&id).cloned();
            match slot {
                None => {
                    self.schedule.remove(n);
                    desk.links.remove(&n);
                }
                Some(s)
                    if s.state.closed()
                        || s.state != SlotState::Ready && !desk.air_soon.contains(&s.id)
                        || !may_air(&s, auto, desk.air_soon.contains(&s.id))
                        || !desk.air_soon.contains(&s.id)
                            && desk.day.as_ref().is_some_and(|d| {
                                blocks::held(d, self.silence.as_ref(), &s, utc).is_some()
                            }) =>
                {
                    if s.state != SlotState::Aired {
                        self.schedule.remove(n);
                    }
                    desk.links.remove(&n);
                }
                Some(s) => match entry.when {
                    // Moved in the studio ([ ] { } or a drag): the slot
                    // follows its row (a slot moved with m is unarmed first).
                    When::At { at } if s.hard() && at != s.at => {
                        desk.set_at(&s.id, Some(at), 0, utc);
                    }
                    // Before the window closes (and before the slot could
                    // go missed), or when no track end can come (ENDED).
                    When::AfterTrack
                        if s.anchor.is_none() && (fallback_at(&s) <= utc || self.stopped()) =>
                    {
                        self.schedule
                            .set_when(n, When::At { at: utc }, "slot: over the music");
                    }
                    _ => {}
                },
            }
        }
    }

    /// Arms the ready slots that may air now.
    fn arm(&mut self, desk: &mut Desk, list: &[Jingle], utc: DateTime<Utc>, notes: &mut Vec<Note>) {
        let auto = self.settings.air_mode == AirMode::Auto;
        let on_air_now: Vec<DateTime<Utc>> = self
            .on_air()
            .filter(|i| i.kind == "news")
            .map(|_| utc)
            .into_iter()
            .collect();
        let candidates: Vec<Slot> = desk
            .slots()
            .iter()
            .filter(|s| s.state == SlotState::Ready && desk.entry_of(&s.id).is_none())
            .cloned()
            .collect();
        for s in candidates {
            let soon = desk.air_soon.contains(&s.id);
            if !may_air(&s, auto, soon) {
                continue;
            }
            let day = desk.day.as_ref().expect("a day");
            if !soon && blocks::held(day, self.silence.as_ref(), &s, utc).is_some() {
                continue;
            }
            let Some(j) = jingle_for(&s, list).filter(|j| j.voiced()) else {
                continue;
            };
            // The talk cap at airing time (P7.3): a soft clock slot that
            // would take the hour over it is dropped (priority 3 and
            // lower; sign-on, sign-off and the rest always air).
            if !soon
                && s.hardness == Hardness::Soft
                && s.origin == Origin::Clock
                && s.at <= utc
                && program::priority(&s) >= 3
                && let Some(part) = desk.part_at(s.at, utc)
            {
                let cap = part.talk_cap_seconds();
                let had = program::aired_talk(day, utc);
                let this = j
                    .ready
                    .as_ref()
                    .map(|r| r.segment.duration_seconds)
                    .unwrap_or_else(|| program::estimate(&s));
                if had + this > cap {
                    let note = format!(
                        "the hour had {} of {} talk; this one is {}",
                        program::mmss(had),
                        program::mmss(cap),
                        program::mmss(this)
                    );
                    desk.edit(|d| {
                        let Some(x) = d.get_mut(&s.id) else {
                            return false;
                        };
                        x.state = SlotState::Skipped;
                        x.reason = Some(Reason::TalkCap);
                        x.note = Some(note.clone());
                        x.updated_at = Some(utc);
                        true
                    });
                    continue;
                }
            }
            let when = if soon {
                Some(When::At { at: utc })
            } else if let Some(a) = &s.anchor {
                Some(match a.kind {
                    AnchorKind::AfterTrack => When::AfterTrack,
                    AnchorKind::BeforeEpisode => When::BeforeEpisode {
                        url: a.url.clone().unwrap_or_default(),
                        label: a.label.clone().unwrap_or_default(),
                    },
                })
            } else if s.hardness == Hardness::Hard {
                Some(When::At { at: s.at })
            } else if utc < s.at {
                None
            } else {
                let armed_news: Vec<DateTime<Utc>> = desk
                    .links
                    .iter()
                    .filter_map(|(n, id)| {
                        let e = self.schedule.entries.iter().find(|e| e.n == *n)?;
                        let other = desk.slot(id)?;
                        (other.counts_as_news() || other.kind == "breaking").then_some(
                            match e.when {
                                When::At { at } => at.min(utc),
                                _ => utc,
                            },
                        )
                    })
                    .chain(on_air_now.iter().copied())
                    .collect();
                let day = desk.day.as_ref().expect("a day");
                match rules::check(
                    &s,
                    utc,
                    &rules::news_airings(day, &armed_news),
                    &desk.config,
                ) {
                    News::Go => Some(match self.episode_end(utc) {
                        Some(end) if end > utc && end <= fallback_at(&s) => When::AfterTrack,
                        _ => When::At { at: utc },
                    }),
                    News::Wait(_) => None,
                    News::Skip(reason) => {
                        desk.edit(|d| {
                            let Some(x) = d.get_mut(&s.id) else {
                                return false;
                            };
                            x.state = SlotState::Skipped;
                            x.reason = Some(reason);
                            x.updated_at = Some(utc);
                            true
                        });
                        continue;
                    }
                }
            };
            let Some(when) = when else { continue };
            let said = match &when {
                When::AfterTrack if s.anchor.is_none() => "slot: at the track end".to_string(),
                When::AfterTrack => "slot: after this track".to_string(),
                When::BeforeEpisode { label, .. } => format!("slot: before {label}"),
                When::At { at } => format!("slot {}", crate::timefmt::hm(at.with_timezone(&Local))),
            };
            let title = s.headline.clone().unwrap_or_else(|| j.title.clone());
            let e = self.schedule.add(&j.key, &title, &j.kind, when, &said, utc);
            desk.links.insert(e.n, s.id.clone());
            notes.push(Note {
                id: s.id.clone(),
                state: SlotState::Ready,
                reason: None,
                text: format!(
                    "{} {} armed: {said}",
                    crate::timefmt::hm(s.at.with_timezone(&Local)),
                    s.badge()
                ),
            });
        }
    }

    /// A jingle went on air and ended: its slot is `aired` (one airing
    /// nobody armed becomes a `user` slot, aired). `aired` false: it could
    /// not play; the slot is missed (`failed`).
    pub(super) fn slot_after_air(&mut self, item: &OnAir, aired_at: DateTime<Utc>, aired: bool) {
        let Some(desk) = self.slots.as_mut() else {
            return;
        };
        let Some(ready) = &item.ready else { return };
        let linked = item.entry.and_then(|n| desk.links.remove(&n));
        let segment = ready.segment.id.clone();
        let now = Utc::now().max(aired_at);
        match linked {
            Some(id) => {
                desk.air_soon.remove(&id);
                desk.edit(|d| {
                    let Some(s) = d.get_mut(&id) else {
                        return false;
                    };
                    if aired {
                        s.state = SlotState::Aired;
                        s.aired_at = Some(aired_at);
                        s.reason = None;
                        if s.segment_id.is_none() {
                            s.segment_id = Some(segment.clone());
                        }
                    } else {
                        s.state = SlotState::Missed;
                        s.reason = Some(Reason::Failed);
                        s.note = Some("it could not play".into());
                    }
                    s.updated_at = Some(now);
                    true
                });
            }
            None if aired && item.entry.is_none() => {
                let info = ready.segment.info();
                let (kind, routine) = migrate::slot_kind(&info);
                let title = item.title.clone();
                desk.edit(|d| {
                    let n = d.next_user_n();
                    let id = d.free_id(aired_at, "user", &n.to_string());
                    let mut s = Slot::new(id, aired_at, &kind, Hardness::Hard, Origin::User);
                    s.routine = routine;
                    s.state = SlotState::Aired;
                    s.aired_at = Some(aired_at);
                    s.segment_id = Some(segment.clone());
                    s.script_id = Some(ready.segment.script_id.clone()).filter(|x| !x.is_empty());
                    s.headline = Some(crate::slots::cut(&title, 160));
                    s.note = Some(item.how.as_str().into());
                    s.locked = true;
                    s.updated_at = Some(now);
                    d.slots.push(s);
                    true
                });
            }
            None => {}
        }
    }

    /// Enter on a slot: a ready one airs now (no news rules, any mode);
    /// one still being written or voiced airs as soon as it is ready.
    /// Returns what the LOG says.
    /// Enter on a slot: it moves to now + this many seconds.
    pub fn air_slot_now(&mut self, id: &str, utc: DateTime<Utc>) -> Option<String> {
        let desk = self.slots.as_mut()?;
        let s = desk.slot(id)?.clone();
        // "Now" is a few seconds ahead: the row moves to the current time.
        let soon = utc + chrono::TimeDelta::seconds(AIR_NOW_SECONDS);
        if s.state == SlotState::Aired {
            return Some(format!("{} already aired", s.badge()));
        }
        if let Some(n) = desk.entry_of(id) {
            // Armed already: it airs now instead.
            self.schedule
                .set_when(n, When::At { at: soon }, "slot: air now");
            desk.air_soon.insert(id.to_string());
            return Some(format!("{} airs now", s.badge()));
        }
        desk.air_soon.insert(id.to_string());
        if matches!(s.state, SlotState::Skipped | SlotState::Missed) {
            desk.set_at(id, Some(soon), 0, utc);
            desk.reopen(id, utc);
        } else if s.at > soon {
            desk.set_at(id, Some(soon), 0, utc);
        }
        self.next_asap = Instant::now();
        Some(if s.state == SlotState::Ready {
            format!("{} airs now", s.badge())
        } else {
            format!("{} airs as soon as it is ready", s.badge())
        })
    }

    /// Takes back the armed row of a slot (before a user edit).
    pub fn unarm_slot(&mut self, id: &str) {
        let Some(desk) = self.slots.as_mut() else {
            return;
        };
        if let Some(n) = desk.entry_of(id) {
            self.schedule.remove(n);
            desk.links.remove(&n);
        }
    }

    /// Runs the driver now (after a user edit), not at the next second.
    pub fn slots_soon(&mut self) {
        self.next_asap = Instant::now();
    }
}

/// Whether a ready slot may air by itself: AUTO lets every slot air;
/// MANUAL only merge news, the user's own slots, migrated rows and those
/// asked for now (air now). An armed slot MANUAL does not allow is taken back.
fn may_air(s: &Slot, auto: bool, soon: bool) -> bool {
    soon || auto
        || matches!(s.origin, Origin::Merge | Origin::User | Origin::Migrated)
        // The meeting reminder and the welcome back act by themselves in
        // MANUAL too (docs/rundown-design.md P7.1, P12.2).
        || program::meeting_routine(s)
}

impl Station {
    /// A program started (the picker, or its auto start): its air mode,
    /// the LOG.
    pub fn program_started(
        &mut self,
        p: &program::DayProgram,
        utc: DateTime<Utc>,
        out: &mut Vec<Out>,
    ) {
        // A program's old `mode` is ignored: the station always airs at the time.
        let _ = p.mode;
        let when = if p.started_at > utc {
            format!("starts at {}, until", program::hm(p.started_at))
        } else {
            "on air until".into()
        };
        let text = format!(
            "program {} {when} {} ({})",
            p.name,
            program::hm(p.ends_at),
            match p.started_by {
                program::StartedBy::Auto => "auto start",
                program::StartedBy::User => "started by you",
            }
        );
        self.log(
            out,
            text,
            json!({"event": "program_start", "name": p.name, "started_at": crate::slots::utc_secs::text(&p.started_at), "ends_at": crate::slots::utc_secs::text(&p.ends_at), "by": p.started_by}),
        );
        self.next_asap = Instant::now();
    }

    /// The program on air stops (the picker's x); one started for later
    /// is called off.
    pub fn stop_program(&mut self, utc: DateTime<Utc>) -> Vec<Out> {
        let mut out = vec![];
        let later = self
            .slots
            .as_ref()
            .and_then(|d| d.program_pending(utc))
            .map(|p| program::hm(p.started_at));
        let Some(name) = self.slots.as_mut().and_then(|d| d.stop_program(utc)) else {
            self.say("no program on air");
            return out;
        };
        let called_off = later.is_some();
        let text = match later {
            Some(at) => format!("program {name} at {at} called off: the [schedule] clock runs on"),
            None => format!("program {name} stopped: the [schedule] clock is back"),
        };
        self.log(
            &mut out,
            text,
            json!({"event": "program_stop", "name": name}),
        );
        if self.silence.is_some() && !called_off {
            self.silence_off("program stopped", 2, Instant::now(), &mut out);
        }
        self.next_asap = Instant::now();
        out
    }

    /// Starts a program now (the picker's Enter).
    pub fn start_program(&mut self, name: &str, utc: DateTime<Utc>) -> Vec<Out> {
        self.start_program_at(name, utc, None, utc)
    }

    /// Starts a program at `starts` (now or later today) until `ends`
    /// (None: its own end): the PROGRAM form's Starts and Length.
    pub fn start_program_at(
        &mut self,
        name: &str,
        starts: DateTime<Utc>,
        ends: Option<DateTime<Utc>>,
        utc: DateTime<Utc>,
    ) -> Vec<Out> {
        let mut out = vec![];
        let Some(desk) = self.slots.as_mut() else {
            self.say("the program clock is off (RADIO_SLOTS=0)");
            return out;
        };
        match desk.start_program_at(name, program::StartedBy::User, starts, ends, utc) {
            Ok(p) => self.program_started(&p, utc, &mut out),
            Err(e) => self.say(format!("cannot start {name}: {e}")),
        }
        out
    }

    /// E / > / C on a meeting (`what`: end, extend, cancel). The LOG says
    /// what happened.
    pub fn meeting_key(&mut self, what: char, near: Option<&str>, utc: DateTime<Utc>) -> Vec<Out> {
        let mut out = vec![];
        let Some(desk) = self.slots.as_mut() else {
            return out;
        };
        let Some(b) = desk.meeting_for(near, utc).cloned() else {
            self.say("no meeting ahead");
            return out;
        };
        let (ok, text) = match what {
            'E' => (
                desk.edit(|d| d.end_meeting(&b.id, utc)),
                format!("meeting {} ends now: welcome back", b.name()),
            ),
            '>' => (
                desk.edit(|d| d.extend_meeting(&b.id, 5, utc)),
                format!("meeting {} runs 5 more minutes", b.name()),
            ),
            _ => (
                desk.edit(|d| d.cancel_silence(&b.id, utc)),
                format!("meeting {}: no silence, the music plays on", b.name()),
            ),
        };
        if ok {
            self.log(
                &mut out,
                text,
                json!({"event": "meeting_edit", "block": b.id, "key": what.to_string()}),
            );
            self.next_asap = Instant::now();
        } else {
            self.say(format!("meeting {}: nothing to change", b.name()));
        }
        out
    }
}
