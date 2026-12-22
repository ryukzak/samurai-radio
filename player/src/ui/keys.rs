//! The keys: each dialog reads its keys first ([`Step`]), then the screen
//! keys ([`SCREEN_KEYS`]), the timeline's, the studio's, and last the
//! player's own.

use super::*;

/// What a dialog's (or the screen's) key handler did with a key.
enum Step {
    /// Handled: these outs.
    Done(Vec<Out>),
    /// A studio action to carry out.
    Act(Action),
    /// Not this one's: the player's own keys next.
    Next,
}

/// A key on the screens (no dialog, or the studio overlay) that acts at
/// once.
#[derive(Clone, Copy)]
enum ScreenKey {
    /// `s`: the settings.
    Settings,
    /// `k`: skip the jingle on air.
    SkipJingle,
    /// `[` `]` `{` `}`: move the selected planned jingle by minutes.
    Move(i64),
    /// `a`: add a jingle here (the timeline's pick, else the studio's).
    AddHere,
}

const SCREEN_KEYS: [(char, ScreenKey); 7] = [
    ('s', ScreenKey::Settings),
    ('k', ScreenKey::SkipJingle),
    ('[', ScreenKey::Move(-1)),
    (']', ScreenKey::Move(1)),
    ('{', ScreenKey::Move(-5)),
    ('}', ScreenKey::Move(5)),
    ('a', ScreenKey::AddHere),
];

impl Ui {
    /// A key for the timeline (focused, wide screen), if it is one.
    fn timeline_key(&mut self, code: KeyCode) -> Option<Vec<Out>> {
        let plan = self.plan();
        match code {
            KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown => {
                let at = self.picked_index(&plan).unwrap_or(plan.current) as i64;
                let by = match code {
                    KeyCode::Up => -1,
                    KeyCode::Down => 1,
                    KeyCode::PageUp => -10,
                    _ => 10,
                };
                let to = (at + by).clamp(0, plan.rows.len() as i64 - 1) as usize;
                self.pick_row(&plan, to);
                self.studio.timeline_follow = true;
                self.studio.timeline_scroll = 0;
                Some(vec![])
            }
            KeyCode::Enter => {
                let key = self
                    .picked_index(&plan)
                    .and_then(|i| plan.rows[i].jingle.clone());
                Some(match key {
                    Some(key) => self.act(Action::AirNow { key }),
                    None => vec![],
                })
            }
            KeyCode::Char('x') => {
                let pending = self.picked_index(&plan).and_then(|i| plan.rows[i].pending);
                pending.map(|id| match self.studio.drop_pending_key(id) {
                    Some(action) => self.act(action),
                    None => vec![],
                })
            }
            _ => None,
        }
    }

    /// Carries out a studio action (a reschedule also drops the old entry).
    pub(super) fn act(&mut self, a: Action) -> Vec<Out> {
        let replaces = match &a {
            Action::Schedule { .. } => self.reschedule.take(),
            _ => None,
        };
        let (mut outs, _) = self
            .studio
            .act(a, &mut self.station, Instant::now(), self.clock.utc());
        if let Some(n) = replaces {
            let (more, _) = self.studio.act(
                Action::Unschedule { n },
                &mut self.station,
                Instant::now(),
                self.clock.utc(),
            );
            outs.extend(more);
        }
        outs
    }

    /// A key press. `time_pos` is the music's exact position. The outs
    /// go to mpv (a Quit among them ends the player).
    pub fn key(&mut self, code: KeyCode, mods: KeyModifiers, time_pos: Option<f64>) -> Vec<Out> {
        let outs = self.key_inner(code, mods, time_pos);
        if !matches!(self.studio.dialog, Some(Dialog::Schedule(_))) {
            // The schedule dialog closed without a new time.
            self.reschedule = None;
        }
        outs
    }

    fn key_inner(&mut self, code: KeyCode, mods: KeyModifiers, time_pos: Option<f64>) -> Vec<Out> {
        let wide = self.wide();
        let ctrl_c = code == KeyCode::Char('c') && mods.contains(KeyModifiers::CONTROL);
        // The Programs picker reads its keys first.
        if self.programs.is_some() && !ctrl_c {
            return self.programs_key(code);
        }
        // So does the breaking-news source panel.
        if self.breaking_src.is_some() && !ctrl_c {
            return self.breaking_src_key(code);
        }
        // Each dialog reads its keys first; ctrl+c always goes through.
        let step = match self.studio.dialog.clone() {
            _ if ctrl_c => Step::Next,
            Some(Dialog::Settings) => self.settings_key(code),
            Some(Dialog::Write(_)) => match self.studio.editor_key(code, mods) {
                Handled::Act(a) => Step::Act(a),
                _ => Step::Done(vec![]),
            },
            Some(Dialog::Schedule(_)) => match self.studio.picker_key(code, self.clock.utc()) {
                Handled::Act(a) => Step::Act(a),
                _ => Step::Done(vec![]),
            },
            Some(Dialog::Menu(_)) => self.menu_key(code, time_pos),
            Some(Dialog::Playlist) => self.playlist_key(code, time_pos),
            Some(Dialog::Overlay) | None => self.screen_key(code, mods, wide),
        };
        match step {
            Step::Done(outs) => outs,
            Step::Act(a) => self.act(a),
            Step::Next => self.station_key(code, mods, time_pos, wide),
        }
    }

    /// The settings dialog: the form's keys; `s` or esc closes it.
    fn settings_key(&mut self, code: KeyCode) -> Step {
        if let Some(k) = form_key_of(code, self.form.editing.is_some()) {
            let out = self.form.key(k);
            return Step::Done(self.form_out(out));
        }
        if self.form.editing.is_some() {
            return Step::Done(vec![]);
        }
        if matches!(code, KeyCode::Esc | KeyCode::Char('s')) {
            self.studio.dialog = None;
            return Step::Done(vec![]);
        }
        Step::Next
    }

    /// The right-click menu: arrows, tab, enter and esc.
    fn menu_key(&mut self, code: KeyCode, time_pos: Option<f64>) -> Step {
        if !matches!(
            code,
            KeyCode::Up | KeyCode::Down | KeyCode::Tab | KeyCode::Enter | KeyCode::Esc
        ) {
            return Step::Next;
        }
        Step::Done(match self.studio.menu_key(code) {
            Some(item) => self.menu_do(item, time_pos),
            None => vec![],
        })
    }

    /// The playlist dialog: `p` or esc closes it, enter plays the chosen
    /// episode (and closes it).
    fn playlist_key(&mut self, code: KeyCode, time_pos: Option<f64>) -> Step {
        if matches!(code, KeyCode::Esc | KeyCode::Char('p')) {
            self.studio.dialog = None;
            return Step::Done(vec![]);
        }
        if code == KeyCode::Enter {
            let outs = self
                .station
                .key(Key::Enter, time_pos, self.page, Instant::now());
            self.studio.dialog = None;
            return Step::Done(outs);
        }
        Step::Next
    }

    /// No dialog (or the studio overlay): the screen keys, then the
    /// timeline's (focused, wide), then the studio's.
    fn screen_key(&mut self, code: KeyCode, mods: KeyModifiers, wide: bool) -> Step {
        // The day view: its own map (ui/day_keys.rs).
        if self.day_mode() && self.studio.dialog.is_none() {
            return match self.day_key(code, mods) {
                Some(outs) => Step::Done(outs),
                None => Step::Next,
            };
        }
        // A: MANUAL / AUTO (no dialog open).
        if code == KeyCode::Char('A') && self.studio.dialog.is_none() {
            return Step::Done(self.toggle_air_mode());
        }
        // P: the Programs picker (no dialog open, on the program clock).
        if code == KeyCode::Char('P') && self.studio.dialog.is_none() && self.station.slots_on() {
            return Step::Done(self.toggle_programs());
        }
        // M: mute (the station stays on air).
        if code == KeyCode::Char('M') && self.studio.dialog.is_none() {
            return Step::Done(self.station.toggle_mute(Instant::now()));
        }
        // , / .: time-shift a minute back / on (on past now: live).
        if let KeyCode::Char(c @ (',' | '.')) = code
            && self.studio.dialog.is_none()
            && self.station.slots_on()
        {
            let by = chrono::TimeDelta::minutes(if c == ',' { -1 } else { 1 });
            let at = self.listening_at() + by;
            return Step::Done(self.replay_to(at));
        }
        // W: where breaking news comes from.
        if code == KeyCode::Char('W') && self.studio.dialog.is_none() && self.station.slots_on() {
            return Step::Done(self.toggle_breaking_src());
        }
        // B: breaking news now, from anywhere on the program clock.
        if code == KeyCode::Char('B') && self.studio.dialog.is_none() && self.station.slots_on() {
            return Step::Done(self.breaking_now());
        }
        // E / > / C during a meeting's silence act from anywhere.
        if let KeyCode::Char(c @ ('E' | '>' | 'C')) = code
            && self.studio.dialog.is_none()
            && self.station.silence().is_some()
        {
            return Step::Done(self.meeting_key(c));
        }
        // The RUNDOWN (program clock) has its own keys when focused.
        if self.schedule_focused()
            && let Some(outs) = self.schedule_key(code, mods)
        {
            return Step::Done(outs);
        }
        self.sync_pick();
        if self.refuse_without_pick(code) {
            return Step::Done(vec![]);
        }
        if let KeyCode::Char(c) = code
            && let Some((_, k)) = SCREEN_KEYS.iter().find(|(key, _)| *key == c)
        {
            return Step::Done(self.screen_do(*k, wide));
        }
        if wide
            && self.studio.focus == Focus::Timeline
            && self.studio.dialog.is_none()
            && let Some(outs) = self.timeline_key(code)
        {
            return Step::Done(outs);
        }
        let entry = match &self.studio.selected {
            Some(Sel::Entry(n)) => Some(*n),
            _ => None,
        };
        match self.studio.key(code, &self.station, wide) {
            Handled::Yes => {
                // t on a scheduled row: the new time replaces it.
                if code == KeyCode::Char('t')
                    && matches!(self.studio.dialog, Some(Dialog::Schedule(_)))
                {
                    self.reschedule = entry;
                }
                Step::Done(vec![])
            }
            Handled::Act(a) => Step::Act(a),
            Handled::No => Step::Next,
        }
    }

    /// Runs a screen key from [`SCREEN_KEYS`].
    fn screen_do(&mut self, k: ScreenKey, wide: bool) -> Vec<Out> {
        match k {
            ScreenKey::Settings => {
                self.form.rediscover_missing();
                self.studio.dialog = Some(Dialog::Settings);
                vec![]
            }
            ScreenKey::SkipJingle => self.station.skip_jingle(Instant::now()),
            ScreenKey::Move(minutes) => self.move_selected(minutes),
            ScreenKey::AddHere => {
                let timeline = wide && self.studio.focus == Focus::Timeline;
                if !timeline {
                    self.studio.timeline_pick = None;
                }
                self.add_here(None);
                vec![]
            }
        }
    }

    /// The player's own keys (music, the episode list), unless a dialog
    /// holds them.
    fn station_key(
        &mut self,
        code: KeyCode,
        mods: KeyModifiers,
        time_pos: Option<f64>,
        wide: bool,
    ) -> Vec<Out> {
        let Some(key) = key_of(code, mods) else {
            return vec![];
        };
        let in_dialog = self.studio.dialog.is_some();
        let music_key = matches!(
            key,
            Key::Quit
                | Key::PlayPause
                | Key::VolumeUp
                | Key::VolumeDown
                | Key::Next
                | Key::Previous
        );
        let list_key = matches!(
            key,
            Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Home | Key::End | Key::Current
        );
        if in_dialog && !music_key && !(self.studio.dialog == Some(Dialog::Playlist) && list_key) {
            return vec![];
        }
        if wide && !in_dialog && (list_key || key == Key::Enter || key == Key::ToggleList) {
            // On the wide screen the episode list lives in the playlist dialog.
            if key == Key::ToggleList {
                self.studio.dialog = Some(Dialog::Playlist);
            }
            return vec![];
        }
        // The list keys open the list when it does not fit under now
        // playing.
        if !wide
            && matches!(key, Key::Up | Key::Down | Key::Home | Key::End | Key::Enter)
            && self.station.app.view == View::NowPlaying
            && !self.station.app.single_url
            && self.size.1 < crate::compact_view::list_fits_from()
        {
            self.station.app.view = View::List;
            return vec![];
        }
        self.station.key(key, time_pos, self.page, Instant::now())
    }

    /// Runs a menu item.
    pub(super) fn menu_do(&mut self, item: MenuDo, time_pos: Option<f64>) -> Vec<Out> {
        self.studio.dialog = None;
        match item {
            MenuDo::AirNow(key) => self.act(Action::AirNow { key }),
            MenuDo::Key(code) => self.key(code, KeyModifiers::NONE, time_pos),
            MenuDo::Reschedule(n) => {
                self.studio.select(Sel::Entry(n));
                let outs = self.key(KeyCode::Char('t'), KeyModifiers::NONE, time_pos);
                if matches!(self.studio.dialog, Some(Dialog::Schedule(_))) {
                    self.reschedule = Some(n);
                }
                outs
            }
            MenuDo::Act(a) => self.act(a),
            MenuDo::WriteAt(slot) => {
                let mut ed = Editor::new(
                    None,
                    format!("WRITE A JINGLE {}", slot.said.to_uppercase()),
                    0,
                    String::new(),
                );
                ed.slot = Some(slot);
                self.studio.dialog = Some(Dialog::Write(ed));
                vec![]
            }
            MenuDo::Note(text) => {
                self.station.say(text);
                vec![]
            }
        }
    }
}
