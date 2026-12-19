//! The RUNDOWN panel's keys and clicks (docs/slots-design.md 7.2), and
//! `A`, the MANUAL / AUTO toggle. With the RUNDOWN focused: ↑/↓ PgUp/PgDn
//! pick a slot, Enter airs it now, F fills it (`radio-writer plan --slot`),
//! R regenerates it, e edits its text (the slot is locked), L locks it, X
//! skips it (a user slot is deleted), m moves it (↑/↓ ±5 min, shift ±1,
//! enter done, esc back), a adds a user slot after it, h hides the past.

use chrono::{DateTime, TimeDelta};

use super::*;
use crate::jobs::JobKind;
use crate::settings::SettingValue;
use crate::slots::{Hardness, SlotState};

impl Ui {
    /// The RUNDOWN has the keys: wide screen, focused, no dialog, on the
    /// program clock.
    pub(super) fn schedule_focused(&self) -> bool {
        self.wide()
            && self.studio.focus == Focus::Timeline
            && self.studio.dialog.is_none()
            && self.station.slots_on()
    }

    /// The slots as the panel lists them (past hidden with `h`).
    fn slot_ids(&self) -> Vec<String> {
        let utc = self.clock.utc();
        let hide = self.studio.slot_hide_past;
        self.station
            .slots
            .as_ref()
            .map(|d| {
                d.slots()
                    .iter()
                    .filter(|s| !(hide && s.state.closed() && s.at < utc))
                    .map(|s| s.id.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The picked slot; none picked: the next one.
    pub(super) fn picked_slot(&mut self) -> Option<String> {
        let ids = self.slot_ids();
        if let Some(p) = &self.studio.slot_pick
            && ids.contains(p)
        {
            return Some(p.clone());
        }
        let utc = self.clock.utc();
        let next = self
            .station
            .slots
            .as_ref()
            .and_then(|d| crate::slots::next_up(d, utc))
            .map(|s| s.id.clone())
            .or_else(|| ids.last().cloned());
        self.studio.slot_pick = next.clone();
        next
    }

    /// A key for the RUNDOWN, if it is one.
    pub(super) fn schedule_key(&mut self, code: KeyCode, mods: KeyModifiers) -> Option<Vec<Out>> {
        if self.studio.slot_move.is_some() {
            return Some(self.move_key(code, mods));
        }
        let utc = self.clock.utc();
        match code {
            KeyCode::Up
            | KeyCode::Down
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Home
            | KeyCode::End => {
                let ids = self.slot_ids();
                if ids.is_empty() {
                    return Some(vec![]);
                }
                // Nothing picked yet: the move starts from the row shown
                // picked (the next slot), so the first ↓ goes past it.
                let at = self
                    .picked_slot()
                    .and_then(|p| ids.iter().position(|i| *i == p))
                    .unwrap_or(0) as i64;
                let to = match code {
                    KeyCode::Up => at - 1,
                    KeyCode::Down => at + 1,
                    KeyCode::PageUp => at - 10,
                    KeyCode::PageDown => at + 10,
                    KeyCode::Home => 0,
                    _ => ids.len() as i64 - 1,
                };
                let to = to.clamp(0, ids.len() as i64 - 1) as usize;
                self.studio.slot_pick = Some(ids[to].clone());
                self.studio.timeline_follow = true;
                self.studio.timeline_scroll = 0;
                Some(vec![])
            }
            KeyCode::Enter => {
                let id = self.picked_slot()?;
                Some(self.air_slot(&id))
            }
            KeyCode::Char('F') => {
                let id = self.picked_slot()?;
                self.fill_slot(&id, false);
                Some(vec![])
            }
            KeyCode::Char('R') => {
                let id = self.picked_slot()?;
                self.fill_slot(&id, true);
                Some(vec![])
            }
            KeyCode::Char('e') => {
                let id = self.picked_slot()?;
                Some(self.edit_slot(&id))
            }
            // On a meeting (the picked row's, else the next one).
            KeyCode::Char(c @ ('E' | '>' | 'C')) => Some(self.meeting_key(c)),
            KeyCode::Char('L') => {
                let id = self.picked_slot()?;
                let to = self.station.slots.as_mut()?.toggle_lock(&id, utc);
                self.station.say(match to {
                    Some(true) => format!("{id}: locked (the writer leaves it alone)"),
                    Some(false) => format!("{id}: unlocked"),
                    None => format!("{id}: gone"),
                });
                Some(vec![])
            }
            KeyCode::Char('X') => {
                let id = self.picked_slot()?;
                self.station.unarm_slot(&id);
                let did = self.station.slots.as_mut()?.skip(&id, utc);
                self.station.say(match did {
                    Some(d) => format!("{id}: {d}"),
                    None => format!("{id}: aired, it stays"),
                });
                if did == Some("deleted") {
                    self.studio.slot_pick = None;
                }
                self.station.slots_soon();
                Some(vec![])
            }
            KeyCode::Char('m') => {
                let id = self.picked_slot()?;
                let s = self.station.slots.as_ref()?.slot(&id)?.clone();
                if s.state == SlotState::Aired {
                    self.station.say("an aired slot stays where it aired");
                } else {
                    self.station.unarm_slot(&id);
                    self.studio.slot_move = Some((id, s.at));
                    self.station
                        .say("move: ↑/↓ ±5 min, shift ±1 min, enter done, esc cancel");
                }
                Some(vec![])
            }
            KeyCode::Char('a') => {
                let after = self.picked_slot();
                Some(self.add_slot(after))
            }
            KeyCode::Char('h') => {
                self.studio.slot_hide_past = !self.studio.slot_hide_past;
                self.studio.timeline_scroll = 0;
                Some(vec![])
            }
            _ => None,
        }
    }

    /// While moving: ↑/↓ ±5 min (shift ±1), enter done, esc back.
    fn move_key(&mut self, code: KeyCode, mods: KeyModifiers) -> Vec<Out> {
        let Some((id, was)) = self.studio.slot_move.clone() else {
            return vec![];
        };
        let utc = self.clock.utc();
        let step = if mods.contains(KeyModifiers::SHIFT) {
            1
        } else {
            5
        };
        let Some(desk) = self.station.slots.as_mut() else {
            return vec![];
        };
        match code {
            KeyCode::Up => {
                desk.move_by(&id, -step, utc);
            }
            KeyCode::Down => {
                desk.move_by(&id, step, utc);
            }
            KeyCode::Enter => {
                self.studio.slot_move = None;
                let at = desk
                    .slot(&id)
                    .map(|s| crate::timefmt::hm(s.at.with_timezone(&chrono::Local)));
                self.station
                    .say(format!("{id}: moved to {}", at.unwrap_or_default()));
                self.station.slots_soon();
            }
            KeyCode::Esc => {
                desk.set_at(&id, Some(was), 0, utc);
                self.studio.slot_move = None;
                self.station.say(format!("{id}: not moved"));
                self.station.slots_soon();
            }
            _ => {}
        }
        self.studio.timeline_follow = true;
        vec![]
    }

    /// Enter / double-click: an aired slot shows its transcript; any other
    /// airs now (a slot not ready yet is filled first and airs when ready).
    fn air_slot(&mut self, id: &str) -> Vec<Out> {
        let utc = self.clock.utc();
        let Some(s) = self
            .station
            .slots
            .as_ref()
            .and_then(|d| d.slot(id))
            .cloned()
        else {
            return vec![];
        };
        if s.state == SlotState::Aired {
            let j = self.slot_jingle(id);
            self.studio.aired_view = Some((
                format!("{} · {}", s.badge(), s.summary()),
                j.map(|j| j.text).unwrap_or_default(),
            ));
            if let Some(j) = self.slot_jingle(id) {
                self.studio.select(Sel::Jingle(j.key));
            }
            return vec![];
        }
        let needs_fill = matches!(
            s.state,
            SlotState::Empty | SlotState::Skipped | SlotState::Missed
        );
        if let Some(text) = self.station.air_slot_now(id, utc) {
            self.station.say(text);
        }
        if needs_fill {
            self.fill_slot(id, false);
        }
        vec![]
    }

    /// The studio jingle in a slot, if any.
    fn slot_jingle(&self, id: &str) -> Option<crate::jingles::Jingle> {
        let s = self.station.slots.as_ref()?.slot(id)?;
        crate::slots::migrate::jingle_for(s, &self.studio.list).cloned()
    }

    /// F / R: `radio-writer plan --slot ID [--regenerate]`. F on a slot
    /// whose studio write failed (a jingle added at a place) writes it
    /// again in its row.
    pub(super) fn fill_slot(&mut self, id: &str, regenerate: bool) {
        let utc = self.clock.utc();
        if !regenerate
            && let Some(p) = self.studio.pending_for_slot(id)
            && p.what.is_some()
        {
            let pid = p.id;
            self.act(Action::RetryPending { id: pid });
            return;
        }
        let Some(s) = self
            .station
            .slots
            .as_ref()
            .and_then(|d| d.slot(id))
            .cloned()
        else {
            return;
        };
        if s.state == SlotState::Aired && !regenerate {
            self.station
                .say(format!("{id} already aired: R writes it again"));
            return;
        }
        if s.locked && !regenerate && s.state != SlotState::Empty {
            self.station
                .say(format!("{id} is locked: R regenerates it, L unlocks it"));
            return;
        }
        if let Some(desk) = self.station.slots.as_mut() {
            desk.reopen(id, utc);
        }
        // Its row says "writing…" from this frame on (the RUNDOWN and the
        // studio list), whatever the writer has put in the day file yet.
        let kind = JobKind::Plan(id.to_string(), regenerate);
        let text = match self.studio.fill_slot(&s, regenerate) {
            Ok(()) => format!("{}: the writer is on it", kind.name()),
            Err(e) => format!("{}: {e}", kind.name()),
        };
        self.station.say(text);
    }

    /// e: the studio editor on the slot's script; the slot is the user's
    /// now (locked).
    fn edit_slot(&mut self, id: &str) -> Vec<Out> {
        let utc = self.clock.utc();
        let Some(j) = self.slot_jingle(id) else {
            self.station
                .say(format!("{id} has no text yet: F fills it"));
            return vec![];
        };
        if !j.editable() {
            self.station
                .say(format!("{} has no script to edit", j.title));
            return vec![];
        }
        if let Some(desk) = self.station.slots.as_mut() {
            desk.lock(id, utc);
        }
        self.studio.select(Sel::Jingle(j.key.clone()));
        let wide = self.wide();
        match self.studio.key(KeyCode::Char('e'), &self.station, wide) {
            Handled::Act(a) => self.act(a),
            _ => vec![],
        }
    }

    /// a: a user slot 5 minutes after the picked one (or from now). The
    /// jingle picked in the studio goes in it (ready, locked); none picked:
    /// a news slot the writer fills at once (`plan --slot`).
    fn add_slot(&mut self, after: Option<String>) -> Vec<Out> {
        let utc = self.clock.utc();
        let base = after
            .and_then(|id| self.station.slots.as_ref()?.slot(&id).map(|s| s.at))
            .filter(|at| *at > utc)
            .unwrap_or(utc);
        let at = round_minute(base + TimeDelta::minutes(5));
        let jingle = match &self.studio.selected {
            Some(Sel::Jingle(key)) => self.studio.find(key).filter(|j| j.voiced()).cloned(),
            _ => None,
        };
        let Some(desk) = self.station.slots.as_mut() else {
            return vec![];
        };
        let made = match &jingle {
            Some(j) => {
                let (kind, routine) = crate::slots::migrate::slot_kind(&j.info);
                let seg = crate::slots::migrate::segment_ref(j).unwrap_or_default();
                let script = crate::slots::migrate::script_ref(j);
                desk.add_user(
                    at,
                    &kind,
                    routine.as_deref(),
                    Hardness::Soft,
                    None,
                    Some((&seg, script.as_deref(), &j.title)),
                    utc,
                )
            }
            None => desk.add_user(at, "news", None, Hardness::Soft, None, None, utc),
        };
        if let Some(id) = made {
            self.station.say(match &jingle {
                Some(j) => format!("{id}: {} goes on air there", j.title),
                None => format!("{id}: a news slot, the writer fills it now"),
            });
            self.studio.slot_pick = Some(id.clone());
            self.studio.timeline_follow = true;
            self.station.slots_soon();
            // A new jingle: written now, its row says so from this frame.
            if jingle.is_none() {
                self.fill_slot(&id, false);
            }
        }
        vec![]
    }

    /// A click on a RUNDOWN row picks it; a double-click airs it.
    pub(super) fn click_slot_row(&mut self, id: String, double: bool) -> Vec<Out> {
        self.focus(Focus::Timeline);
        self.studio.slot_pick = Some(id.clone());
        self.studio.timeline_follow = false;
        if let Some(j) = self.slot_jingle(&id) {
            self.studio.select(Sel::Jingle(j.key));
        }
        if double {
            return self.air_slot(&id);
        }
        vec![]
    }

    /// `A` / a click on [MANUAL|auto]: the air mode flips and is saved in
    /// config.toml ([player] air_mode).
    pub(super) fn toggle_air_mode(&mut self) -> Vec<Out> {
        let to = match self.station.settings.air_mode {
            AirMode::Manual => "auto",
            AirMode::Auto => "manual",
        };
        let out = self
            .form
            .set_setting("player", "air_mode", SettingValue::Text(to.into()));
        let outs = self.form_out(out);
        if self.station.settings.air_mode.label().to_lowercase() != to {
            // No player tab to save through (tests): this run only.
            let mut s = self.station.settings.clone();
            s.air_mode = if to == "auto" {
                AirMode::Auto
            } else {
                AirMode::Manual
            };
            self.station.settings = s;
        }
        let what = if to == "auto" {
            "AUTO: ready slots air by themselves"
        } else {
            "MANUAL: slots wait for you (merge news still airs)"
        };
        self.station.say(what);
        self.station.slots_soon();
        outs
    }
}

/// To the whole minute.
fn round_minute(t: DateTime<chrono::Utc>) -> DateTime<chrono::Utc> {
    t - TimeDelta::seconds(i64::from(chrono::Timelike::second(&t)))
        - TimeDelta::nanoseconds(i64::from(chrono::Timelike::nanosecond(&t)))
}

use crate::player_settings::AirMode;
