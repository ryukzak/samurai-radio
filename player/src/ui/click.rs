//! The mouse: a left click dispatches on its target (one handler each),
//! drags, the right-click menu and the wheel.

use super::*;

/// A timeline row's hit, as drawn.
struct TimelineHit {
    index: usize,
    entry: Option<u64>,
    jingle: Option<String>,
    episode: Option<usize>,
    id: String,
}

impl Ui {
    /// A mouse event, read against the last drawn screen.
    pub fn mouse(&mut self, ev: MouseEvent, time_pos: Option<f64>, now: Instant) -> Vec<Out> {
        let (x, y) = (ev.column, ev.row);
        match ev.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let Some((rect, target)) = self.hits.rect_at(x, y).map(|(r, t)| (r, t.clone()))
                else {
                    return vec![];
                };
                if let Target::MixBar(mix) = target {
                    let (x0, width) = (rect.x + 1, rect.width.saturating_sub(2));
                    self.last_click = None;
                    self.drag = Some(Drag::Mix { mix, x: x0, width });
                    self.drag_column = Some(x);
                    return self.set_mix(mix, mouse::volume_at(x, x0, width));
                }
                if let Target::DayBar { x: x0, width } = target {
                    self.last_click = None;
                    self.drag = Some(Drag::Day { x: x0, width });
                    self.drag_column = Some(x);
                    return self.replay_at_column(x, x0, width);
                }
                if target == Target::VolumeBar {
                    // The cells sit between the two edges.
                    let (x0, width) = (rect.x + 1, rect.width.saturating_sub(2));
                    self.last_click = None;
                    self.drag = Some(Drag::Volume { x: x0, width });
                    self.drag_column = Some(x);
                    return self.station.set_volume(
                        mouse::volume_at(x, x0, width),
                        time_pos,
                        Instant::now(),
                    );
                }
                let double = self.last_click.as_ref().is_some_and(|(t, at)| {
                    *t == target && now.saturating_duration_since(*at) < DOUBLE_CLICK
                });
                self.last_click = if double {
                    None
                } else {
                    Some((target.clone(), now))
                };
                self.click(target, x, double, time_pos)
            }
            MouseEventKind::Down(MouseButton::Right) => {
                let target = self.hits.at(x, y).cloned();
                self.right_click(target, x, y);
                vec![]
            }
            // A drag seeks once per column it moves (not per motion report).
            MouseEventKind::Drag(MouseButton::Left) if self.drag_column == Some(x) => vec![],
            MouseEventKind::Drag(MouseButton::Left)
                if matches!(self.drag, Some(Drag::Row { .. })) =>
            {
                vec![]
            }
            MouseEventKind::Drag(MouseButton::Left) => match self.drag {
                Some(Drag::Progress { x: x0, width }) => {
                    self.drag_column = Some(x);
                    self.seek_at(x, x0, width, time_pos)
                }
                Some(Drag::Slider { x: x0, width }) => {
                    self.drag_column = Some(x);
                    let out = self.form.set_fraction(fraction(x, x0, width));
                    self.form_out(out)
                }
                Some(Drag::Day { x: x0, width }) => {
                    self.drag_column = Some(x);
                    self.replay_at_column(x, x0, width)
                }
                Some(Drag::Mix { mix, x: x0, width }) => {
                    self.drag_column = Some(x);
                    self.set_mix(mix, mouse::volume_at(x, x0, width))
                }
                Some(Drag::Volume { x: x0, width }) => {
                    self.drag_column = Some(x);
                    let v = mouse::volume_at(x, x0, width);
                    self.station.set_volume(v, time_pos, Instant::now())
                }
                _ => vec![],
            },
            MouseEventKind::Up(_) => {
                let drag = self.drag.take();
                self.drag_column = None;
                if let Some(Drag::Row { n, index }) = drag
                    && let Some(Target::TimelineRow { index: to, .. }) = self.hits.at(x, y).cloned()
                    && to != index
                {
                    return self.move_to_row(n, to);
                }
                vec![]
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let up = ev.kind == MouseEventKind::ScrollUp;
                self.wheel(x, y, up, time_pos)
            }
            _ => vec![],
        }
    }

    /// The day scrubber pressed or dragged at `column`.
    fn replay_at_column(&mut self, column: u16, x: u16, width: u16) -> Vec<Out> {
        let utc = self.clock_utc();
        let col = column.saturating_sub(x) as usize;
        let at = crate::day_bar::time_at(&self.station, utc, col, width as usize);
        // The last column is live.
        if col + 1 >= width as usize {
            return self.go_live();
        }
        self.replay_to(at)
    }

    fn seek_at(&mut self, column: u16, x: u16, width: u16, time_pos: Option<f64>) -> Vec<Out> {
        // While a jingle airs the bar is the jingle's.
        if let Some(j) = self.station.jingle_now() {
            if j.duration <= 0. {
                return vec![];
            }
            return self
                .station
                .segment_seek(fraction(column, x, width) * j.duration);
        }
        let Some(d) = self.station.app.duration.filter(|d| *d > 0.) else {
            return vec![];
        };
        let target = fraction(column, x, width) * d;
        self.station.seek_to(target, time_pos, Instant::now())
    }

    pub(super) fn focus(&mut self, focus: Focus) {
        if self.wide() {
            self.studio.focus = focus;
        }
    }

    /// A left click on `target` (at column `x`): one handler per target.
    fn click(&mut self, target: Target, x: u16, double: bool, time_pos: Option<f64>) -> Vec<Out> {
        let none = KeyModifiers::NONE;
        match target {
            Target::Pane(pane) => self.click_pane(pane),
            Target::Key(code) => self.key(code, none, time_pos),
            Target::Ctrl(c) => self.key(KeyCode::Char(c), KeyModifiers::CONTROL, time_pos),
            Target::StudioKey(code) => {
                self.focus(Focus::Studio);
                self.key(code, none, time_pos)
            }
            Target::Progress { x: x0, width } => {
                self.drag = Some(Drag::Progress { x: x0, width });
                self.drag_column = Some(x);
                self.seek_at(x, x0, width, time_pos)
            }
            Target::PlayPause => {
                self.station
                    .key(Key::PlayPause, time_pos, self.page, Instant::now())
            }
            Target::Volume => {
                self.station
                    .say("volume: click or drag the bar, scroll the wheel on it (or +/-)");
                vec![]
            }
            // Handled in `mouse` (it needs the rectangle).
            Target::VolumeBar => vec![],
            Target::TimelineRow {
                index,
                entry,
                jingle,
                episode,
                id,
            } => self.click_timeline_row(
                TimelineHit {
                    index,
                    entry,
                    jingle,
                    episode,
                    id,
                },
                double,
                time_pos,
            ),
            Target::StudioRow(sel) => self.click_studio_row(sel, double),
            Target::PlaylistRow(i) => self.click_playlist_row(i, double, time_pos),
            Target::Tab(i) => {
                self.form.select_tab(i);
                vec![]
            }
            Target::SettingRow(row) => {
                self.form.select_row(row);
                vec![]
            }
            Target::Slider { row, x: x0, width } => {
                self.form.select_row(row);
                self.drag = Some(Drag::Slider { x: x0, width });
                self.drag_column = Some(x);
                let out = self.form.set_fraction(fraction(x, x0, width));
                self.form_out(out)
            }
            Target::SettingToggle(row) => {
                self.form.select_row(row);
                let out = self.form.key(FormKey::Enter);
                self.form_out(out)
            }
            Target::Preview => {
                let out = self.form.key(FormKey::Preview);
                self.form_out(out)
            }
            Target::Cancel => {
                self.click_outside();
                vec![]
            }
            Target::WriteKind(i) => {
                if let Some(Dialog::Write(ed)) = &mut self.studio.dialog {
                    ed.kind = i;
                    ed.field = crate::studio::Field::Kind;
                }
                vec![]
            }
            Target::WriteText => {
                if let Some(Dialog::Write(ed)) = &mut self.studio.dialog {
                    ed.field = crate::studio::Field::Text;
                }
                vec![]
            }
            Target::PickerChoice(i) => {
                if let Some(Dialog::Schedule(p)) = &mut self.studio.dialog {
                    p.choice = i;
                }
                if double {
                    return self.key(KeyCode::Enter, none, time_pos);
                }
                vec![]
            }
            Target::PickerMinutes(more) => {
                if let Some(Dialog::Schedule(p)) = &mut self.studio.dialog {
                    p.choice = 1;
                }
                let code = if more { KeyCode::Right } else { KeyCode::Left };
                self.key(code, none, time_pos)
            }
            Target::SlotRow(id) => self.click_slot_row(id, double),
            // The wheel moves it; a click on the cells is handled on press.
            Target::MixLabel(_) | Target::MixBar(_) => vec![],
            // Pressed (and dragged) in `mouse`.
            Target::DayBar { .. } => vec![],
            Target::Live => self.go_live(),
            Target::MusicBar { x: x0, width } => {
                if self.music_waits() {
                    return vec![];
                }
                if self.station.replay.is_some() {
                    self.station.say("live only (l)");
                    return vec![];
                }
                let Some(d) = self.station.app.duration.filter(|d| *d > 0.) else {
                    return vec![];
                };
                let target = fraction(x, x0, width) * d;
                self.station.seek_to(target, time_pos, Instant::now())
            }
            Target::MusicSong(i) => {
                self.focus(Focus::Timeline);
                self.studio.music_cursor = Some(i);
                if double {
                    return self.play_song(i);
                }
                vec![]
            }
            Target::RundownRow(k) => {
                self.studio.detail_scroll = 0;
                self.studio.row_pick = Some(k.clone());
                if k != crate::program_form::ROW {
                    self.leave_program_row();
                }
                match k.strip_prefix("slot:") {
                    Some(id) => self.click_slot_row(id.to_string(), double),
                    None => {
                        self.studio.slot_pick = None;
                        self.studio.focus = crate::studio::Focus::Timeline;
                        vec![]
                    }
                }
            }
            // The " b breaking " button again: closes the open panel.
            Target::ScheduleKey(KeyCode::Char('b')) if self.breaking_src.is_some() => {
                self.breaking_src = None;
                vec![]
            }
            Target::ScheduleKey(code) => {
                self.focus(Focus::Timeline);
                self.key(code, none, time_pos)
            }
            Target::BreakingRow(row) => self.click_breaking_row(row),
            Target::ProgramForm(h) => {
                self.focus(Focus::Timeline);
                self.form_hit(h)
            }
            Target::LogFilter(f) => {
                self.focus(Focus::Log);
                self.studio.log_filter = f;
                self.studio.log_scroll = 0;
                vec![]
            }
            Target::LogNewest => {
                self.focus(Focus::Log);
                self.studio.log_scroll = 0;
                vec![]
            }
            Target::AddAt(index) => {
                self.focus(Focus::Timeline);
                self.add_here(Some(index));
                vec![]
            }
            Target::MenuItem(i) => {
                let item = match &self.studio.dialog {
                    Some(Dialog::Menu(m)) => m.items.get(i).map(|(_, d)| d.clone()),
                    _ => None,
                };
                match item {
                    Some(item) => self.menu_do(item, time_pos),
                    None => vec![],
                }
            }
        }
    }

    /// A pane focuses it (the wide screen).
    fn click_pane(&mut self, pane: Pane) -> Vec<Out> {
        match pane {
            Pane::Timeline => self.focus(Focus::Timeline),
            Pane::Studio => self.focus(Focus::Studio),
            Pane::Detail => {}
            Pane::Log => self.focus(Focus::Log),
            _ => {}
        }
        vec![]
    }

    /// A timeline row: picks it (the studio shows its jingle's text); a
    /// held button on a planned jingle may drag it; a double-click plays
    /// it now (an episode, else a jingle).
    fn click_timeline_row(
        &mut self,
        hit: TimelineHit,
        double: bool,
        time_pos: Option<f64>,
    ) -> Vec<Out> {
        let TimelineHit {
            index,
            entry,
            jingle,
            episode,
            id,
        } = hit;
        self.focus(Focus::Timeline);
        self.studio.timeline_follow = false;
        let plan = self.plan();
        if let Some(i) = plan.rows.iter().position(|r| r.id == id) {
            self.pick_row(&plan, i);
        } else {
            self.studio.timeline_pick = Some(Pick { id, entry });
            match (entry, &jingle) {
                (Some(n), _) => self.studio.select(Sel::Entry(n)),
                (None, Some(k)) => self.studio.select(Sel::Jingle(k.clone())),
                _ => {}
            }
        }
        if let Some(n) = entry {
            self.drag = Some(Drag::Row { n, index });
        }
        if double {
            self.drag = None;
            if let Some(i) = episode {
                return self.play_episode(i, time_pos);
            }
            if let Some(key) = jingle {
                return self.air_now(key, entry);
            }
        }
        vec![]
    }

    /// A studio row: selects it; a double-click airs it (a schedule row
    /// airs once: its planned airing goes).
    fn click_studio_row(&mut self, sel: Sel, double: bool) -> Vec<Out> {
        self.focus(Focus::Studio);
        let entry = match &sel {
            Sel::Entry(n) => Some(*n),
            Sel::Jingle(_) | Sel::Pending(_) => None,
        };
        self.studio.select(sel);
        if !double {
            return vec![];
        }
        match self.studio.selected_jingle(&self.station) {
            Some(j) => {
                let key = j.key.clone();
                self.air_now(key, entry)
            }
            None => vec![],
        }
    }

    /// A playlist row: chooses it; a double-click plays it (and closes
    /// the playlist dialog).
    fn click_playlist_row(&mut self, i: usize, double: bool, time_pos: Option<f64>) -> Vec<Out> {
        self.station.app.list.jump_to(i);
        if !double {
            return vec![];
        }
        let outs = self
            .station
            .key(Key::Enter, time_pos, self.page, Instant::now());
        if self.studio.dialog == Some(Dialog::Playlist) {
            self.studio.dialog = None;
        }
        outs
    }

    /// Outside the dialog: cancels an edit in the settings, closes the
    /// write dialog (keeping the draft), else closes the dialog.
    fn click_outside(&mut self) {
        match self.studio.dialog {
            Some(Dialog::Settings) if self.form.editing.is_some() => {
                self.form.key(FormKey::Cancel);
            }
            Some(Dialog::Write(_)) => self.studio.close_write(),
            _ => {
                self.studio.dialog = None;
                self.reschedule = None;
            }
        }
    }

    /// A double-clicked episode plays now; the one on now resumes if
    /// it is paused (with the fade), and goes on if it is playing.
    fn play_episode(&mut self, index: usize, time_pos: Option<f64>) -> Vec<Out> {
        let app = &self.station.app;
        if index >= app.episodes.len() {
            return vec![];
        }
        let finished = matches!(
            app.state,
            crate::app::State::Ended | crate::app::State::Error(_)
        );
        if index == app.current && !finished {
            if app.paused {
                return self
                    .station
                    .key(Key::PlayPause, time_pos, self.page, Instant::now());
            }
            self.station.say("already playing");
            return vec![];
        }
        self.station.app.list.jump_to(index);
        // The rows move as the old episode joins the past: no stale pick.
        self.studio.timeline_pick = None;
        self.station
            .key(Key::Enter, time_pos, self.page, Instant::now())
    }

    /// A double-clicked jingle airs now (with the break-in). One that is
    /// not voiced yet goes the same way as `Enter`: the station puts it on
    /// the timeline, says it waits, keeps the music, and airs it once voiced.
    /// A planned row (schedule entry `entry`) airs once: a voiced one airs
    /// now and its planned airing goes; one not voiced yet has its entry
    /// moved to now, so it airs when voiced and not again later.
    fn air_now(&mut self, key: String, entry: Option<u64>) -> Vec<Out> {
        let planned = entry.filter(|n| {
            self.station
                .schedule
                .entries
                .iter()
                .any(|e| e.n == *n && e.jingle == key)
        });
        let voiced = self.studio.find(&key).is_some_and(|j| j.voiced());
        if let Some(n) = planned
            && !voiced
        {
            self.station.schedule.set_when(
                n,
                When::At {
                    at: self.clock.utc(),
                },
                "now (when voiced)",
            );
        }
        let outs = self.act(Action::AirNow { key });
        let refused = outs
            .iter()
            .any(|o| matches!(o, Out::Log(v) if v.get("refused").is_some()));
        if let Some(n) = planned
            && voiced
            && !refused
        {
            self.station.schedule.remove(n);
        }
        outs
    }

    /// A right-click: the menu for the jingle under it (a timeline row or
    /// a studio row); else nothing.
    fn right_click(&mut self, target: Option<Target>, x: u16, y: u16) {
        let (entry, key) = match target {
            Some(Target::TimelineRow {
                entry,
                jingle: Some(k),
                id,
                ..
            }) => {
                self.focus(Focus::Timeline);
                self.studio.timeline_pick = Some(Pick { id, entry });
                // The menu's keys act on this row.
                match entry {
                    Some(n) => self.studio.select(Sel::Entry(n)),
                    None => self.studio.select(Sel::Jingle(k.clone())),
                }
                (entry, k)
            }
            Some(Target::StudioRow(sel)) => {
                self.focus(Focus::Studio);
                self.studio.select(sel.clone());
                let Some(j) = self.studio.selected_jingle(&self.station) else {
                    return;
                };
                let entry = match sel {
                    Sel::Entry(n) => Some(n),
                    Sel::Jingle(_) | Sel::Pending(_) => None,
                };
                (entry, j.key.clone())
            }
            _ => return,
        };
        let Some(j) = self.studio.find(&key).cloned() else {
            return;
        };
        self.studio.select(match entry {
            Some(n) => Sel::Entry(n),
            None => Sel::Jingle(key.clone()),
        });
        self.studio.dialog = Some(Dialog::Menu(Menu::for_jingle(x, y, &j.title, &key, entry)));
    }

    /// The wheel over (x, y): scrolls what is under it.
    fn wheel(&mut self, x: u16, y: u16, up: bool, time_pos: Option<f64>) -> Vec<Out> {
        let by = if up { 1 } else { -1 };
        match self.hits.wheel_at(x, y) {
            Some(Wheel::Mix(mix)) => {
                let v = self.mix_level(mix) as i64 + 5 * by as i64;
                return self.set_mix(mix, v.clamp(0, 100) as u32);
            }
            Some(Wheel::Volume) => {
                let key = if up { Key::VolumeUp } else { Key::VolumeDown };
                return self.station.key(key, time_pos, self.page, Instant::now());
            }
            Some(Wheel::Pane(Pane::Timeline)) => {
                self.studio.timeline_follow = false;
                self.studio.timeline_scroll += 2 * by
            }
            Some(Wheel::Pane(Pane::Studio)) => self.studio.step(&self.station, -by),
            Some(Wheel::Pane(Pane::Detail)) => {
                self.studio.detail_scroll = (i32::from(self.studio.detail_scroll) - 3 * by)
                    .clamp(0, i32::from(u16::MAX))
                    as u16;
            }
            Some(Wheel::Pane(Pane::Log)) => self.studio.scroll_log(
                2 * by,
                crate::log_story::count(&self.station, self.studio.log_filter),
            ),
            Some(Wheel::Pane(Pane::Playlist)) => {
                let key = if up { Key::Up } else { Key::Down };
                return self.station.key(key, time_pos, self.page, Instant::now());
            }
            Some(Wheel::Pane(Pane::Settings)) if self.form.editing.is_none() => {
                self.form.key(if up { FormKey::Up } else { FormKey::Down });
            }
            _ => {}
        }
        vec![]
    }
}
