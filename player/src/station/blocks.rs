//! Meeting and quiet blocks on air (docs/rundown-design.md P7.1, P7.2).
//!
//! A meeting block of planned silence: `meeting_fade_seconds` before its
//! start the music fades out and pauses (a jingle on air finishes first),
//! the block becomes `active`, and nothing airs by itself (Enter still
//! airs a slot: the user asked). At its end the block is `done`, the
//! welcome back (`meeting_after`) airs over the silence, then the music
//! fades in where it paused, then the hard slots that waited. A welcome
//! back that is not ready two minutes after the end is missed and the
//! music comes back without it. MANUAL and AUTO alike.
//!
//! A quiet block: the music plays; every jingle but the meeting reminders
//! waits for its end (soft clock slots inside are already skipped).

use chrono::TimeDelta;

use super::*;
use crate::slots::program::{self, Block, BlockKind, BlockState};
use crate::slots::{DayFile, Desk, HARD_GRACE, Origin, Reason, Slot, SlotState};

/// How long the silence waits for a welcome back that is not ready.
pub const WELCOME_WAIT: TimeDelta = TimeDelta::minutes(2);

/// A meeting's silence, while it lasts.
#[derive(Clone, Debug, PartialEq)]
pub struct Silence {
    pub block: String,
    /// The meeting as the screen says it ("Sprint review", "a meeting").
    pub title: String,
    pub starts_at: DateTime<Utc>,
    pub ends_at: DateTime<Utc>,
    /// The meeting paused the music; false when the listener had paused
    /// it already, or pressed Space during the silence (theirs again).
    pub music_held: bool,
    /// Where the music paused (seconds into the mix), for NOW.
    pub paused_at: f64,
    /// The music is paused (the fade is over) and the LOG said where.
    pub paused: bool,
    /// The meeting is over (since when): the welcome back airs, then the
    /// music comes back.
    pub welcome: Option<DateTime<Utc>>,
}

/// Why a slot may not air now: a meeting's silence or a quiet block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    Meeting,
    Quiet,
}

/// Whether `s` is held now: during a silence everything is (after the
/// meeting, all but its welcome back until the music is back); inside a
/// quiet block all but the meeting reminders.
pub fn held(
    day: &DayFile,
    silence: Option<&Silence>,
    s: &Slot,
    utc: DateTime<Utc>,
) -> Option<Held> {
    if let Some(sil) = silence {
        let welcome = s.block_id.as_deref() == Some(sil.block.as_str())
            && s.routine.as_deref() == Some("meeting_after");
        if sil.welcome.is_none() || !welcome {
            return Some(Held::Meeting);
        }
        return None;
    }
    // The reminders, and a held row the user un-skipped (X, locked).
    if program::meeting_routine(s) || s.locked {
        return None;
    }
    day.blocks
        .iter()
        .any(|b| b.kind == BlockKind::Quiet && b.live() && b.covers(utc))
        .then_some(Held::Quiet)
}

/// A slot's last moment with the blocks in mind: a hard slot a block
/// holds waits for the block's end (then the usual grace).
pub fn deadline(s: &Slot, blocks: &[Block]) -> DateTime<Utc> {
    let mut d = s.deadline();
    if !s.hard() || s.origin == Origin::Merge && s.anchor.is_none() {
        return d;
    }
    for b in blocks.iter().filter(|b| b.live()) {
        let holds = b.kind == BlockKind::Meeting || !program::meeting_routine(s);
        if holds && s.at < b.ends_at && d > b.starts_at {
            d = d.max(b.ends_at + HARD_GRACE);
        }
    }
    d
}

/// The block a soft slot's window ends in (it is skipped as held there
/// rather than missed).
pub fn soft_hold<'a>(s: &Slot, blocks: &'a [Block]) -> Option<&'a Block> {
    blocks
        .iter()
        .find(|b| (b.silence() || b.kind == BlockKind::Quiet) && program::holds(b, s))
}

/// The meeting that joins `b`'s silence when `b` ends (P6.6 step 5): a
/// live silence block, not over, that starts before `b`'s end plus the
/// join gap (overlapping ones too); the earliest.
fn joined<'a>(
    day: &'a DayFile,
    b: &Block,
    gap: TimeDelta,
    utc: DateTime<Utc>,
) -> Option<&'a Block> {
    day.blocks
        .iter()
        .filter(|n| {
            n.id != b.id
                && n.silence()
                && n.state != BlockState::Done
                && n.starts_at < b.ends_at + gap
                && n.ends_at > utc
        })
        .min_by_key(|n| (n.starts_at, n.id.clone()))
}

/// The first meeting's welcome back and the next one's reminder do not
/// air when the meetings join (the writer skips them too; this covers a
/// join it did not see, e.g. a meeting extended into the next).
fn skip_joined(desk: &mut Desk, first: &str, next: &str, utc: DateTime<Utc>) {
    desk.edit(|d| {
        let mut changed = false;
        for s in d.slots.iter_mut() {
            let id = s.block_id.as_deref();
            let r = s.routine.as_deref();
            let after = id == Some(first) && r == Some("meeting_after");
            let before = id == Some(next) && r == Some("meeting_before");
            if (after || before) && !s.state.closed() && !s.locked {
                s.state = SlotState::Skipped;
                s.reason = Some(Reason::Meeting);
                s.note = Some("meetings joined: one silence".into());
                s.updated_at = Some(utc);
                changed = true;
            }
        }
        changed
    });
}

impl Station {
    /// The music goes away for a meeting (P7.1).
    fn silence_on(
        &mut self,
        b: &Block,
        fade: u32,
        restart: bool,
        now: Instant,
        out: &mut Vec<Out>,
    ) {
        let playing = !self.app.paused && self.pause_at.is_none();
        let sil = Silence {
            block: b.id.clone(),
            title: b.name(),
            starts_at: b.starts_at,
            ends_at: b.ends_at,
            music_held: playing,
            paused_at: self.app.position,
            paused: false,
            welcome: None,
        };
        if playing {
            self.cancel_ducking(now, out);
            let length = if restart {
                Duration::ZERO
            } else {
                Duration::from_secs(u64::from(fade))
            };
            if length.is_zero() {
                self.paused_since = Some(Local::now());
                self.fade = Ramp::hold(0., now);
                self.volume_out(now, true, out);
                out.push(Out::Music(Command::SetPaused(true)));
            } else {
                self.fade = Ramp::new(self.fade.at(now), 0., now, length);
                self.pause_at = Some(now + length);
            }
        }
        let text = format!(
            "MEETING {} · music {} · silent until {}",
            sil.title,
            if playing {
                "fades out"
            } else {
                "already paused"
            },
            program::hm(sil.ends_at)
        );
        self.log(
            out,
            text,
            json!({"event": "meeting_silence", "block": b.id, "fade_seconds": if restart { 0 } else { fade }, "music_held": playing, "position": self.app.position, "until": crate::slots::utc_secs::text(&b.ends_at)}),
        );
        self.silence = Some(sil);
    }

    /// The silence is over: the music fades in where it paused (if the
    /// meeting paused it).
    pub(super) fn silence_off(&mut self, why: &str, fade: u32, now: Instant, out: &mut Vec<Out>) {
        let Some(sil) = self.silence.take() else {
            return;
        };
        let resume = sil.music_held && (self.app.paused || self.pause_at.is_some());
        if resume {
            let length = Duration::from_secs(u64::from(fade.max(1)));
            if self.pause_at.take().is_none() {
                if let Some(at) = self.paused_since.take() {
                    let seconds = (Local::now() - at).num_milliseconds() as f64 / 1000.;
                    self.remember(Past::Pause { at, seconds });
                }
                out.push(Out::Music(Command::SetPaused(false)));
            }
            self.fade = Ramp::new(self.fade.at(now), 1., now, length);
            self.volume_out(now, true, out);
        }
        let text = format!(
            "{why}: {}",
            if resume {
                "the music fades in"
            } else {
                "the music was yours"
            }
        );
        self.log(
            out,
            text,
            json!({"event": "meeting_over", "block": sil.block, "why": why, "music_resumes": resume, "position": self.app.position}),
        );
        self.next_due_check = now;
    }

    /// Space during a meeting: the music is the listener's again (the
    /// block stays active for the jingles).
    pub(super) fn silence_hands_back(&mut self) {
        if let Some(s) = self.silence.as_mut() {
            s.music_held = false;
        }
    }

    /// Once a second, before the slots are armed: block states, the
    /// meeting's silence and its end.
    pub(super) fn blocks_tick(
        &mut self,
        desk: &mut Desk,
        utc: DateTime<Utc>,
        now: Instant,
        out: &mut Vec<Out>,
    ) {
        let Some(day) = desk.day.clone() else {
            return;
        };
        let fade = desk
            .running(utc)
            .map(|p| p.meeting_fade_seconds())
            .unwrap_or(6);
        let gap = TimeDelta::minutes(i64::from(
            desk.running(utc)
                .map(|p| p.meeting_join_gap_minutes())
                .unwrap_or(10),
        ));
        let mut states: Vec<(String, BlockState)> = vec![];
        let mine = self.silence.as_ref().map(|s| s.block.clone());
        for b in day.blocks.iter().filter(|b| b.live()) {
            let want = match b.kind {
                BlockKind::Quiet if utc >= b.ends_at => BlockState::Done,
                BlockKind::Quiet if utc >= b.starts_at => BlockState::Active,
                BlockKind::Meeting if utc >= b.ends_at && mine.as_deref() != Some(&b.id) => {
                    BlockState::Done
                }
                _ => b.state,
            };
            if want != b.state {
                states.push((b.id.clone(), want));
            }
        }
        match self.silence.clone() {
            None => {
                let lead = TimeDelta::seconds(i64::from(fade));
                let due = day.blocks.iter().find(|b| {
                    b.silence()
                        && b.state != BlockState::Done
                        && utc >= b.starts_at - lead
                        && utc < b.ends_at
                });
                if let Some(b) = due
                    && matches!(self.air, Air::Idle)
                    && self.between.is_none()
                {
                    // Already active (a restart inside the meeting), or
                    // late: no fade, the music just stops.
                    let restart = b.state == BlockState::Active || utc >= b.starts_at;
                    self.silence_on(b, fade, restart, now, out);
                    if b.state != BlockState::Active {
                        states.push((b.id.clone(), BlockState::Active));
                    }
                    self.unarm_held(desk, utc);
                }
            }
            Some(sil) if sil.music_held && !sil.paused && self.app.paused => {
                // The fade is over: where the music stopped.
                let at = self.app.position;
                if let Some(s) = self.silence.as_mut() {
                    s.paused = true;
                    s.paused_at = at;
                }
                self.log(
                    out,
                    format!(
                        "MEETING {}: the music is paused at {}",
                        sil.title,
                        crate::timefmt::clock(at)
                    ),
                    json!({"event": "meeting_paused", "block": sil.block, "position": at}),
                );
            }
            Some(sil) => match day.block(&sil.block) {
                Some(b) if b.live() => {
                    if let Some(s) = self.silence.as_mut() {
                        s.ends_at = b.ends_at;
                        s.title = b.name();
                    }
                    let next = (sil.welcome.is_none() && utc >= b.ends_at && !b.locked)
                        .then(|| joined(&day, b, gap, utc))
                        .flatten();
                    if let Some(n) = next {
                        // Joined meetings (P6.6 step 5): one silence over
                        // both; no welcome back between, no second reminder.
                        states.push((b.id.clone(), BlockState::Done));
                        if n.state != BlockState::Active {
                            states.push((n.id.clone(), BlockState::Active));
                        }
                        skip_joined(desk, &b.id, &n.id, utc);
                        if let Some(s) = self.silence.as_mut() {
                            s.block = n.id.clone();
                            s.title = n.name();
                            s.starts_at = n.starts_at;
                            s.ends_at = n.ends_at;
                        }
                        let text = format!(
                            "meeting {} over; {} joins: silent until {}",
                            b.name(),
                            n.name(),
                            program::hm(n.ends_at)
                        );
                        self.log(
                            out,
                            text,
                            json!({"event": "meeting_joined", "block": b.id, "next": n.id, "until": crate::slots::utc_secs::text(&n.ends_at)}),
                        );
                    } else if sil.welcome.is_none() && utc >= b.ends_at {
                        if let Some(s) = self.silence.as_mut() {
                            s.welcome = Some(utc);
                        }
                        states.push((b.id.clone(), BlockState::Done));
                        self.log(
                            out,
                            format!("meeting {} over: welcome back", b.name()),
                            json!({"event": "meeting_end", "block": b.id}),
                        );
                    }
                    if let Some(since) = self.silence.as_ref().and_then(|s| s.welcome) {
                        self.welcome_step(desk, &day, &sil.block, since, fade, utc, now, out);
                    }
                }
                _ => {
                    // Cancelled (C, or the calendar) or gone.
                    self.silence_off("silence cancelled", fade, now, out);
                }
            },
        }
        // The hard slots the silence holds say so.
        let held_note = self
            .silence
            .as_ref()
            .filter(|s| s.welcome.is_none())
            .map(|s| format!("held: meeting until {}", program::hm(s.ends_at)));
        desk.edit(|d| {
            let mut changed = false;
            for (id, st) in &states {
                if let Some(b) = d.block_mut(id)
                    && b.state != *st
                {
                    b.state = *st;
                    b.updated_at = Some(utc);
                    changed = true;
                }
            }
            for s in d.slots.iter_mut() {
                let due_hard = s.state == SlotState::Ready && s.hard() && s.at <= utc;
                let note = s.note.as_deref();
                match &held_note {
                    Some(n) if due_hard && !program::meeting_routine(s) && note != Some(n) => {
                        s.note = Some(n.clone());
                        changed = true;
                    }
                    None if s.state == SlotState::Ready
                        && note.is_some_and(|n| n.starts_with("held: meeting")) =>
                    {
                        s.note = None;
                        changed = true;
                    }
                    _ => {}
                }
            }
            changed
        });
    }

    /// After the meeting: the welcome back airs (armed by the driver),
    /// then the music comes back. Not ready within [`WELCOME_WAIT`]: it
    /// is missed and the music comes back without it.
    #[allow(clippy::too_many_arguments)]
    fn welcome_step(
        &mut self,
        desk: &mut Desk,
        day: &DayFile,
        block: &str,
        since: DateTime<Utc>,
        fade: u32,
        utc: DateTime<Utc>,
        now: Instant,
        out: &mut Vec<Out>,
    ) {
        if !matches!(self.air, Air::Idle) {
            return; // the welcome back (or Enter's jingle) is on air
        }
        let after = day.slots.iter().find(|s| {
            s.block_id.as_deref() == Some(block) && s.routine.as_deref() == Some("meeting_after")
        });
        let armed = after.is_some_and(|s| desk.entry_of(&s.id).is_some());
        match after {
            Some(s) if !s.state.closed() && !armed && utc >= since + WELCOME_WAIT => {
                let id = s.id.clone();
                desk.edit(|d| {
                    let Some(s) = d.get_mut(&id) else {
                        return false;
                    };
                    s.state = SlotState::Missed;
                    s.reason = Some(Reason::Late);
                    s.note = Some("not ready when the meeting ended".into());
                    s.updated_at = Some(utc);
                    true
                });
                self.silence_off("no welcome back", fade, now, out);
            }
            Some(s) if !s.state.closed() => {} // ready (armed) or still coming
            _ => self.silence_off("welcome back aired", fade, now, out),
        }
    }

    /// Armed rows the blocks hold now go back (they are armed again when
    /// the hold ends).
    pub(super) fn unarm_held(&mut self, desk: &mut Desk, utc: DateTime<Utc>) {
        let Some(day) = desk.day.clone() else { return };
        let on_air = self.on_air().and_then(|i| i.entry);
        let links: Vec<(u64, String)> = desk.links.iter().map(|(n, s)| (*n, s.clone())).collect();
        for (n, id) in links {
            if on_air == Some(n) || desk.air_soon.contains(&id) {
                continue;
            }
            let Some(s) = day.get(&id) else { continue };
            if held(&day, self.silence.as_ref(), s, utc).is_some() {
                self.schedule.remove(n);
                desk.links.remove(&n);
            }
        }
    }

    /// The meeting's silence, if one is on.
    pub fn silence(&self) -> Option<&Silence> {
        self.silence.as_ref()
    }

    /// Tests: a silence as the station would hold it (no ticking).
    #[cfg(test)]
    pub fn pin_silence(&mut self, s: Silence) {
        self.silence = Some(s);
    }
}
