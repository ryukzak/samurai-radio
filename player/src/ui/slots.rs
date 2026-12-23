//! The RUNDOWN panel's keys and clicks (docs/slots-design.md 7.2), and
//! `A`, the MANUAL / AUTO toggle. With the RUNDOWN focused: ↑/↓ PgUp/PgDn
//! pick a slot, Enter airs it now, F fills it (`radio-writer plan --slot`),
//! R regenerates it, e edits its text (the slot is locked), L locks it, X
//! skips it (a user slot is deleted), m moves it (↑/↓ ±5 min, shift ±1,
//! enter done, esc back), a adds a user slot after it, h hides the past,
//! H swaps its speaker (cast).

use chrono::{DateTime, TimeDelta};

use super::*;

/// How far ahead the station prepares a jingle (collect, write, voice).
pub const PREPARE_MINUTES: i64 = 10;
/// How often it looks for one.
const PREPARE_EVERY: std::time::Duration = std::time::Duration::from_secs(5);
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
        // The day view: a mix or a meeting picked is no slot.
        if self
            .studio
            .row_pick
            .as_ref()
            .is_some_and(|k| !k.starts_with("slot:"))
        {
            return None;
        }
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
        if code != KeyCode::Char('H') {
            self.speaker_confirm = None;
        }
        let utc = self.clock.utc();
        match code {
            KeyCode::Up
            | KeyCode::Down
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Home
            | KeyCode::End => {
                // The day view: every row (mixes, slots, meetings).
                let (rows, _) = crate::day_view::rows(&self.station, &self.studio, utc);
                let keys: Vec<String> = rows.iter().filter_map(|r| r.key.clone()).collect();
                if !keys.is_empty() {
                    let at = crate::day_view::picked(&rows, &self.studio)
                        .and_then(|p| keys.iter().position(|k| *k == p))
                        .unwrap_or(0) as i64;
                    let to = match code {
                        KeyCode::Up => at - 1,
                        KeyCode::Down => at + 1,
                        KeyCode::PageUp => at - 10,
                        KeyCode::PageDown => at + 10,
                        KeyCode::Home => 0,
                        _ => keys.len() as i64 - 1,
                    };
                    let k = keys[to.clamp(0, keys.len() as i64 - 1) as usize].clone();
                    self.studio.slot_pick = k.strip_prefix("slot:").map(str::to_string);
                    self.studio.row_pick = Some(k);
                    self.studio.detail_scroll = 0;
                    self.studio.timeline_follow = true;
                    self.studio.timeline_scroll = 0;
                    return Some(vec![]);
                }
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
            // o: listen to it yourself (not aired).
            KeyCode::Char('o') => {
                let id = self.picked_slot()?;
                Some(match self.slot_jingle(&id).filter(|j| j.voiced()) {
                    Some(j) => self.act(crate::studio::Action::Preview { key: j.key }),
                    None => {
                        self.station
                            .say(format!("{id}: not voiced yet, nothing to listen to"));
                        vec![]
                    }
                })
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
            KeyCode::Char('H') => {
                let id = self.picked_slot()?;
                self.swap_speaker(&id);
                Some(vec![])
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

    /// H: the next cast member reads the slot, pinned
    /// (docs/cast-design.md 9.3). A slot with a script is written again
    /// as them, with its hand-off neighbours (their texts name the old
    /// speaker). A locked slot (the user's text) asks for a second H.
    pub(super) fn swap_speaker(&mut self, id: &str) {
        let utc = self.clock.utc();
        let Some(s) = self
            .station
            .slots
            .as_ref()
            .and_then(|d| d.slot(id))
            .cloned()
        else {
            return;
        };
        let cast = self.station.cast().clone();
        let at = hm_local(s.at);
        if s.locked
            && s.script_id.is_some()
            && !s.state.closed()
            && self.speaker_confirm.as_deref() != Some(id)
        {
            let to = match (&s.speaker, &s.cohost) {
                (Some(_), Some(co)) => co.clone(),
                (Some(lead), None) => cast.next_after(lead).unwrap_or(lead).to_string(),
                (None, _) => cast
                    .lead()
                    .and_then(|l| cast.next_after(l))
                    .unwrap_or_default()
                    .to_string(),
            };
            self.speaker_confirm = Some(id.to_string());
            self.station.say(format!(
                "{at}: you edited this text; H again rewrites it as {} (your edit goes), any other key keeps it",
                cast.call(&to)
            ));
            return;
        }
        self.speaker_confirm = None;
        let Some(desk) = self.station.slots.as_mut() else {
            return;
        };
        let swap = match desk.swap_speaker(id, utc) {
            Ok(w) => w,
            Err(e) => {
                self.station.say(e);
                return;
            }
        };
        let who = match &swap.cohost {
            Some(co) => format!("{} (with {})", cast.call(&swap.to), cast.call(co)),
            None => cast.call(&swap.to).to_string(),
        };
        let mut rewrite: Vec<String> = vec![];
        if swap.regenerate {
            rewrite.push(id.to_string());
        }
        rewrite.extend(swap.neighbours.iter().cloned());
        let times: Vec<String> = rewrite
            .iter()
            .filter_map(|r| self.station.slots.as_ref()?.slot(r).map(|x| hm_local(x.at)))
            .collect();
        for r in &rewrite {
            self.fill_slot(r, true);
        }
        let mut said = if times.is_empty() {
            format!("{who} will read {at} (chosen by you)")
        } else {
            format!("{who} will read {at}; rewriting {}", times.join(" and "))
        };
        // Both ends of a hand-off now share a speaker: the link went.
        let unlinked: Vec<String> = swap
            .unlinked
            .iter()
            .filter_map(|u| self.station.slots.as_ref()?.slot(u).map(|x| hm_local(x.at)))
            .collect();
        if !unlinked.is_empty() {
            said += &format!(
                "; no hand-off from {} now (same speaker)",
                unlinked.join(" or ")
            );
        }
        self.station.say(said);
        self.station.slots_soon();
    }

    /// A hand-off whose source did not air (skipped, missed): the target,
    /// written and not on air yet, is written again so it does not thank
    /// a host nobody heard (docs/cast-design.md 6.3). Less than 3 minutes
    /// before it airs it stays as it is. Each target once.
    pub fn retake_dangling(&mut self) {
        let utc = self.clock.utc();
        let Some(desk) = self.station.slots.as_ref() else {
            return;
        };
        let mut todo = vec![];
        for a in desk.slots() {
            let Some(b) = a.handoff_to.as_deref().and_then(|b| desk.slot(b)) else {
                continue;
            };
            if matches!(a.state, SlotState::Skipped | SlotState::Missed)
                && b.script_id.is_some()
                && matches!(b.state, SlotState::Voicing | SlotState::Ready)
                && !b.locked
                && b.at - utc >= TimeDelta::minutes(3)
                && !self.retaken.contains(&b.id)
            {
                todo.push((a.at, b.id.clone(), b.at));
            }
        }
        for (a_at, b, b_at) in todo {
            self.retaken.insert(b.clone());
            self.fill_slot(&b, true);
            self.station.say(format!(
                "{} did not air: rewriting {} so it thanks nobody",
                hm_local(a_at),
                hm_local(b_at)
            ));
        }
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
            // Aired: Enter plays its recording again from the history, for the listener
            // only: nothing new airs, the RUNDOWN and the log stay as they are.
            return match self.slot_jingle(id).filter(|j| j.voiced()) {
                Some(j) => self.act(crate::studio::Action::Preview { key: j.key }),
                None => {
                    self.station
                        .say(format!("{id}: its audio is gone, nothing to replay"));
                    vec![]
                }
            };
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
    pub(super) fn slot_jingle(&self, id: &str) -> Option<crate::jingles::Jingle> {
        let s = self.station.slots.as_ref()?.slot(id)?;
        crate::slots::migrate::jingle_for(s, &self.studio.list).cloned()
    }

    /// F / R: `radio-writer plan --slot ID [--regenerate]`. F on a slot
    /// whose studio write failed (a jingle added at a place) writes it
    /// again in its row.
    /// The station prepares its jingles by itself: an empty slot due within
    /// [`PREPARE_MINUTES`] (or late but still inside its window) is collected,
    /// written and voiced; it then airs at its time. One writer run at a
    /// time; each slot is started once (a skip or a failure stays as the
    /// writer left it). Looked at every few seconds.
    /// After a restart for a new build: breaking news about what changed
    /// since the last build (the commits' subjects), a minute from now.
    pub fn breaking_after_update(&mut self) {
        if !self.station.slots_on() || self.station.slots.is_none() {
            return;
        }
        let Some(commit) = self.station.after_update.take() else {
            return;
        };
        let changes = crate::build_news::changes(self.studio.repo.as_deref(), &commit);
        let Some(brief) = crate::build_news::brief(&commit, &changes) else {
            return;
        };
        let utc = self.clock.utc();
        let at = utc + TimeDelta::minutes(1);
        let made = self.station.slots.as_mut().and_then(|desk| {
            desk.add_user(
                at,
                "breaking",
                None,
                Hardness::Hard,
                Some(&brief),
                None,
                utc,
            )
        });
        if let Some(id) = made {
            self.station.say(format!(
                "{id}: breaking news about the new build at {}: {} change(s)",
                hm_local(at),
                changes.len()
            ));
            self.station.slots_soon();
            self.prepared.insert(id.clone());
            self.fill_slot(&id, false);
        }
    }

    pub fn prepare_due(&mut self) {
        let now = Instant::now();
        if self
            .prepare_seen
            .is_some_and(|t| now.saturating_duration_since(t) < PREPARE_EVERY)
        {
            return;
        }
        self.prepare_seen = Some(now);
        if self.studio.jobs.any_running() || !self.station.slots_on() {
            return;
        }
        let utc = self.clock.utc();
        let due = self.station.slots.as_ref().and_then(|d| {
            d.slots()
                .iter()
                .filter(|s| s.state == SlotState::Empty && !s.locked)
                .filter(|s| s.at <= utc + TimeDelta::minutes(PREPARE_MINUTES) && s.deadline() > utc)
                .filter(|s| !self.prepared.contains(&s.id))
                .min_by_key(|s| s.at)
                .map(|s| s.id.clone())
        });
        if let Some(id) = due {
            self.prepared.insert(id.clone());
            self.fill_slot(&id, false);
        }
    }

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
                .say(format!("{id} already aired: r gets it again"));
            return;
        }
        if s.locked && !regenerate && s.state != SlotState::Empty {
            self.station
                .say(format!("{id} is locked: r writes it again"));
            return;
        }
        if let Some(desk) = self.station.slots.as_mut() {
            desk.reopen(id, utc);
        }
        // Its row says "writing…" from this frame on (the RUNDOWN and the
        // studio list), whatever the writer has put in the day file yet.
        let kind = JobKind::Plan(id.to_string(), regenerate);
        let aired = s.state == SlotState::Aired;
        let text = match self.studio.fill_slot(&s, regenerate) {
            Ok(()) if aired => format!(
                "{id}: getting it again: a new version to listen to (⏎ play again); it does not air again"
            ),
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
                .say(format!("{id} has no text yet: r fills it"));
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
        // The day view: always a new news slot (a row click selects its
        // jingle in the hidden studio; that is no request to air it again).
        let jingle = match &self.studio.selected {
            Some(Sel::Jingle(key)) if !self.day_mode() => {
                self.studio.find(key).filter(|j| j.voiced()).cloned()
            }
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
            // The day view picks by row: the new slot is the picked row.
            self.studio.row_pick = Some(format!("slot:{id}"));
            self.studio.slot_pick = Some(id.clone());
            self.studio.detail_scroll = 0;
            self.studio.timeline_follow = true;
            self.station.slots_soon();
            // A new jingle: written now, its row says so from this frame.
            if jingle.is_none() {
                self.fill_slot(&id, false);
            }
        }
        vec![]
    }

    /// B: collect breaking news now. A hard BREAKING slot a few minutes
    /// ahead (time to collect, write and voice it); the writer fills it at
    /// once and it airs by itself at its time (the user asked for it).
    pub(super) fn breaking_now(&mut self) -> Vec<Out> {
        let utc = self.clock.utc();
        let at = utc + TimeDelta::minutes(BREAKING_LEAD_MINUTES);
        let Some(desk) = self.station.slots.as_mut() else {
            return vec![];
        };
        let made = desk.add_user(
            at,
            "breaking",
            None,
            Hardness::Hard,
            // No brief: the writer collects the focus repo's newest items.
            None,
            None,
            utc,
        );
        if let Some(id) = made {
            self.station.say(format!(
                "{id}: breaking news at {}: collecting, writing and voicing it now (Enter: air it as soon as it is ready)",
                hm_local(at)
            ));
            self.studio.row_pick = Some(format!("slot:{id}"));
            self.studio.slot_pick = Some(id.clone());
            self.studio.detail_scroll = 0;
            self.studio.timeline_follow = true;
            self.focus(Focus::Timeline);
            self.station.slots_soon();
            self.fill_slot(&id, false);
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

/// "10:00", local.
/// B: how far ahead the breaking slot goes (collect, write, voice).
const BREAKING_LEAD_MINUTES: i64 = 2;

fn hm_local(t: DateTime<chrono::Utc>) -> String {
    crate::timefmt::hm(t.with_timezone(&chrono::Local))
}

/// To the whole minute.
fn round_minute(t: DateTime<chrono::Utc>) -> DateTime<chrono::Utc> {
    t - TimeDelta::seconds(i64::from(chrono::Timelike::second(&t)))
        - TimeDelta::nanoseconds(i64::from(chrono::Timelike::nanosecond(&t)))
}

use crate::player_settings::AirMode;
