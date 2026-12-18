//! The terminal UI's state and input, without a terminal or an mpv: the
//! station, the studio and the settings form, the keys, and the mouse.
//! [`crate::tui::run`] draws it on the real terminal and runs the outs on
//! mpv; tests draw it on a test buffer and inject keys and mouse events.

use std::path::Path;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use chrono::Utc;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

use crate::app::{Key, View};
use crate::deck::{PreviewResult, spawn_preview};
use crate::form::{Form, FormKey, FormOut};
use crate::mouse::{self, Hits, Pane, Target, Wheel, fraction};
use crate::player_settings::{self, PlayerSettings};
use crate::settings_view;
use crate::station::{Out, Station};
use crate::studio::{Action, Dialog, Focus, Handled, Menu, MenuDo, Pick, Sel, Studio};
use crate::studio_view::{View as WideView, WIDE_FROM, draw_dialogs, draw_wide};
use crate::tui::{draw, form_key_of, key_of, news_repo};

/// Two clicks on the same thing within this long are a double-click.
pub const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// What a held left button drags.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    Progress {
        x: u16,
        width: u16,
    },
    Slider {
        x: u16,
        width: u16,
    },
    /// The volume slider's cells.
    Volume {
        x: u16,
        width: u16,
    },
}

pub struct Ui {
    pub station: Station,
    pub studio: Studio,
    pub form: Form,
    /// The terminal's size (columns, rows), as last drawn.
    pub size: (u16, u16),
    /// List rows per page, from the last draw.
    pub page: usize,
    /// The clickable places of the last drawn screen.
    pub hits: Hits,
    /// A settings change was saved by us (the file watch should not
    /// reload it as an outside change).
    pub own_write: bool,
    preview_tx: Sender<PreviewResult>,
    last_click: Option<(Target, Instant)>,
    drag: Option<Drag>,
    /// The column a drag last acted on.
    drag_column: Option<u16>,
    /// The schedule entry a "reschedule" replaces once the new time is
    /// chosen.
    reschedule: Option<u64>,
}

impl Ui {
    pub fn new(
        station: Station,
        studio: Studio,
        form: Form,
        size: (u16, u16),
        preview_tx: Sender<PreviewResult>,
    ) -> Self {
        Self {
            station,
            studio,
            form,
            size,
            page: 10,
            hits: Hits::default(),
            own_write: false,
            preview_tx,
            last_click: None,
            drag: None,
            drag_column: None,
            reschedule: None,
        }
    }

    pub fn wide(&self) -> bool {
        self.size.0 >= WIDE_FROM
    }

    /// Draws the screen for the frame's size and keeps its clickable
    /// places.
    pub fn draw(&mut self, f: &mut Frame, home: &Path) {
        let area = f.area();
        self.size = (area.width, area.height);
        let wide = self.wide();
        mouse::begin();
        let view = WideView {
            form: &self.form,
            now: Instant::now(),
            local: chrono::Local::now(),
            home,
        };
        let station = &mut self.station;
        let studio = &self.studio;
        let shown = if wide {
            draw_wide(f, station, studio, &view)
        } else if studio.dialog == Some(Dialog::Settings) {
            settings_view::draw(f, &self.form, station, Instant::now());
            0
        } else {
            let shown = draw(f, station, Instant::now());
            let dialog = draw_dialogs(f, station, studio, &view);
            if studio.dialog == Some(Dialog::Playlist) {
                dialog
            } else {
                shown
            }
        };
        if shown > 0 {
            self.page = shown.saturating_sub(1).max(1);
        }
        self.hits = mouse::take();
    }

    /// The outs of a settings form answer (a changed player setting is
    /// applied at once).
    fn form_out(&mut self, out: FormOut) -> Vec<Out> {
        match out {
            FormOut::Nothing => vec![],
            FormOut::Changed { track, .. } => {
                if track == "player"
                    && let Some(config) = self.form.config("player")
                {
                    let new = PlayerSettings::from_config(&player_settings::descriptor(), config);
                    let outs = self.station.set_settings(new, Instant::now());
                    self.studio.repo = news_repo(&self.station.settings);
                    self.own_write = true;
                    return outs;
                }
                vec![]
            }
            FormOut::Preview { track, argv } => {
                self.form.say_now(format!("rendering a {track} preview..."));
                spawn_preview(track, argv, self.preview_tx.clone());
                vec![]
            }
            FormOut::PreviewEffect => {
                match crate::segments::latest_effect_audio(&self.station.spool.segments) {
                    Some(audio) => self.station.preview("player", audio, true, Instant::now()),
                    None => {
                        self.form.say_now(
                            "no am_1930s segment in segments/ to preview the radio sound with",
                        );
                        vec![]
                    }
                }
            }
        }
    }

    /// Carries out a studio action (a reschedule also drops the old entry).
    fn act(&mut self, a: Action) -> Vec<Out> {
        let replaces = match &a {
            Action::Schedule { .. } => self.reschedule.take(),
            _ => None,
        };
        let (mut outs, _) = self
            .studio
            .act(a, &mut self.station, Instant::now(), Utc::now());
        if let Some(n) = replaces {
            let (more, _) = self.studio.act(
                Action::Unschedule { n },
                &mut self.station,
                Instant::now(),
                Utc::now(),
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
        let mut action = None;
        match self.studio.dialog.clone() {
            _ if ctrl_c => {}
            Some(Dialog::Settings) => {
                if let Some(k) = form_key_of(code, self.form.editing.is_some()) {
                    let out = self.form.key(k);
                    return self.form_out(out);
                }
                if self.form.editing.is_some() {
                    return vec![];
                }
                if matches!(code, KeyCode::Esc | KeyCode::Char('s')) {
                    self.studio.dialog = None;
                    return vec![];
                }
            }
            Some(Dialog::Write(_)) => {
                if let Handled::Act(a) = self.studio.editor_key(code, mods) {
                    action = Some(a);
                } else {
                    return vec![];
                }
            }
            Some(Dialog::Schedule(_)) => {
                if let Handled::Act(a) = self.studio.picker_key(code, Utc::now()) {
                    action = Some(a);
                } else {
                    return vec![];
                }
            }
            Some(Dialog::Menu(_)) => {
                if matches!(
                    code,
                    KeyCode::Up | KeyCode::Down | KeyCode::Tab | KeyCode::Enter | KeyCode::Esc
                ) {
                    return match self.studio.menu_key(code) {
                        Some(item) => self.menu_do(item, time_pos),
                        None => vec![],
                    };
                }
            }
            Some(Dialog::Playlist) => {
                if matches!(code, KeyCode::Esc | KeyCode::Char('p')) {
                    self.studio.dialog = None;
                    return vec![];
                }
                if code == KeyCode::Enter {
                    let outs = self
                        .station
                        .key(Key::Enter, time_pos, self.page, Instant::now());
                    self.studio.dialog = None;
                    return outs;
                }
            }
            Some(Dialog::Overlay) | None => {
                if code == KeyCode::Char('s') {
                    self.form.rediscover_missing();
                    self.studio.dialog = Some(Dialog::Settings);
                    return vec![];
                }
                match self.studio.key(code, &self.station, wide) {
                    Handled::Yes => return vec![],
                    Handled::Act(a) => action = Some(a),
                    Handled::No => {}
                }
            }
        }
        if let Some(a) = action {
            return self.act(a);
        }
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
            && self.size.1 < crate::tui::list_fits_from()
        {
            self.station.app.view = View::List;
            return vec![];
        }
        self.station.key(key, time_pos, self.page, Instant::now())
    }

    /// Runs a menu item.
    fn menu_do(&mut self, item: MenuDo, time_pos: Option<f64>) -> Vec<Out> {
        self.studio.dialog = None;
        match item {
            MenuDo::AirNow(key) => self.act(Action::AirNow { key }),
            MenuDo::Key(code) => self.key(code, KeyModifiers::NONE, time_pos),
            MenuDo::Reschedule(n) => {
                let outs = self.key(KeyCode::Char('t'), KeyModifiers::NONE, time_pos);
                if matches!(self.studio.dialog, Some(Dialog::Schedule(_))) {
                    self.reschedule = Some(n);
                }
                outs
            }
        }
    }

    /// A mouse event, read against the last drawn screen.
    pub fn mouse(&mut self, ev: MouseEvent, time_pos: Option<f64>, now: Instant) -> Vec<Out> {
        let (x, y) = (ev.column, ev.row);
        match ev.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let Some((rect, target)) = self.hits.rect_at(x, y).map(|(r, t)| (r, t.clone()))
                else {
                    return vec![];
                };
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
                Some(Drag::Volume { x: x0, width }) => {
                    self.drag_column = Some(x);
                    let v = mouse::volume_at(x, x0, width);
                    self.station.set_volume(v, time_pos, Instant::now())
                }
                None => vec![],
            },
            MouseEventKind::Up(_) => {
                self.drag = None;
                self.drag_column = None;
                vec![]
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let up = ev.kind == MouseEventKind::ScrollUp;
                self.wheel(x, y, up, time_pos)
            }
            _ => vec![],
        }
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

    fn focus(&mut self, focus: Focus) {
        if self.wide() {
            self.studio.focus = focus;
        }
    }

    fn click(&mut self, target: Target, x: u16, double: bool, time_pos: Option<f64>) -> Vec<Out> {
        let none = KeyModifiers::NONE;
        match target {
            Target::Pane(Pane::Timeline) => self.focus(Focus::Timeline),
            Target::Pane(Pane::Studio) => self.focus(Focus::Studio),
            Target::Pane(Pane::Log) => self.focus(Focus::Log),
            Target::Pane(_) => {}
            Target::Key(code) => return self.key(code, none, time_pos),
            Target::Ctrl(c) => return self.key(KeyCode::Char(c), KeyModifiers::CONTROL, time_pos),
            Target::StudioKey(code) => {
                self.focus(Focus::Studio);
                return self.key(code, none, time_pos);
            }
            Target::Progress { x: x0, width } => {
                self.drag = Some(Drag::Progress { x: x0, width });
                self.drag_column = Some(x);
                return self.seek_at(x, x0, width, time_pos);
            }
            Target::PlayPause => {
                return self
                    .station
                    .key(Key::PlayPause, time_pos, self.page, Instant::now());
            }
            Target::Volume => self
                .station
                .say("volume: click or drag the bar, scroll the wheel on it (or +/-)"),
            // Handled in `mouse` (it needs the rectangle).
            Target::VolumeBar => {}
            Target::TimelineRow {
                index,
                entry,
                jingle,
                episode,
            } => {
                self.focus(Focus::Timeline);
                self.studio.timeline_pick = Some(Pick { index, entry });
                // The studio shows the picked jingle's text.
                match (entry, &jingle) {
                    (Some(n), _) => self.studio.select(Sel::Entry(n)),
                    (None, Some(k)) => self.studio.select(Sel::Jingle(k.clone())),
                    _ => {}
                }
                if double {
                    // Play it now: an episode, else a jingle.
                    if let Some(i) = episode {
                        return self.play_episode(i, time_pos);
                    }
                    if let Some(key) = jingle {
                        return self.air_now(key);
                    }
                }
            }
            Target::StudioRow(sel) => {
                self.focus(Focus::Studio);
                self.studio.select(sel);
                if double {
                    return match self.studio.selected_jingle(&self.station) {
                        Some(j) => {
                            let key = j.key.clone();
                            self.air_now(key)
                        }
                        None => vec![],
                    };
                }
            }
            Target::PlaylistRow(i) => {
                self.station.app.list.jump_to(i);
                if double {
                    let outs = self
                        .station
                        .key(Key::Enter, time_pos, self.page, Instant::now());
                    if self.studio.dialog == Some(Dialog::Playlist) {
                        self.studio.dialog = None;
                    }
                    return outs;
                }
            }
            Target::Tab(i) => self.form.select_tab(i),
            Target::SettingRow(row) => self.form.select_row(row),
            Target::Slider { row, x: x0, width } => {
                self.form.select_row(row);
                self.drag = Some(Drag::Slider { x: x0, width });
                self.drag_column = Some(x);
                let out = self.form.set_fraction(fraction(x, x0, width));
                return self.form_out(out);
            }
            Target::SettingToggle(row) => {
                self.form.select_row(row);
                let out = self.form.key(FormKey::Enter);
                return self.form_out(out);
            }
            Target::Preview => {
                let out = self.form.key(FormKey::Preview);
                return self.form_out(out);
            }
            Target::Cancel => match self.studio.dialog {
                Some(Dialog::Settings) if self.form.editing.is_some() => {
                    self.form.key(FormKey::Cancel);
                }
                _ => {
                    self.studio.dialog = None;
                    self.reschedule = None;
                }
            },
            Target::WriteKind(i) => {
                if let Some(Dialog::Write(ed)) = &mut self.studio.dialog {
                    ed.kind = i;
                    ed.field = crate::studio::Field::Kind;
                }
            }
            Target::WriteText => {
                if let Some(Dialog::Write(ed)) = &mut self.studio.dialog {
                    ed.field = crate::studio::Field::Text;
                }
            }
            Target::PickerChoice(i) => {
                if let Some(Dialog::Schedule(p)) = &mut self.studio.dialog {
                    p.choice = i;
                }
                if double {
                    return self.key(KeyCode::Enter, none, time_pos);
                }
            }
            Target::PickerMinutes(more) => {
                if let Some(Dialog::Schedule(p)) = &mut self.studio.dialog {
                    p.choice = 1;
                }
                let code = if more { KeyCode::Right } else { KeyCode::Left };
                return self.key(code, none, time_pos);
            }
            Target::MenuItem(i) => {
                let item = match &self.studio.dialog {
                    Some(Dialog::Menu(m)) => m.items.get(i).map(|(_, d)| d.clone()),
                    _ => None,
                };
                if let Some(item) = item {
                    return self.menu_do(item, time_pos);
                }
            }
        }
        vec![]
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
    fn air_now(&mut self, key: String) -> Vec<Out> {
        self.act(Action::AirNow { key })
    }

    /// A right-click: the menu for the jingle under it (a timeline row or
    /// a studio row); else nothing.
    fn right_click(&mut self, target: Option<Target>, x: u16, y: u16) {
        let (entry, key) = match target {
            Some(Target::TimelineRow {
                index,
                entry,
                jingle: Some(k),
                ..
            }) => {
                self.focus(Focus::Timeline);
                self.studio.timeline_pick = Some(Pick { index, entry });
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
                    Sel::Jingle(_) => None,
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
            Some(Wheel::Volume) => {
                let key = if up { Key::VolumeUp } else { Key::VolumeDown };
                return self.station.key(key, time_pos, self.page, Instant::now());
            }
            Some(Wheel::Pane(Pane::Timeline)) => self.studio.timeline_scroll += 2 * by,
            Some(Wheel::Pane(Pane::Studio)) => self.studio.step(&self.station, -by),
            Some(Wheel::Pane(Pane::Log)) => self.studio.scroll_log(2 * by),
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

#[cfg(test)]
mod tests {
    //! Event-injection tests on a 170 × 60 test buffer: draw, find a
    //! target in the drawn layout, inject the mouse event there, check
    //! the state (and the screen). Each prints what it did (the demo shows
    //! this transcript).
    use super::*;
    use crate::app::Command;
    use crate::mouse::Target;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::layout::Rect;
    use std::path::PathBuf;
    use unicode_width::UnicodeWidthStr;

    struct Rig {
        ui: Ui,
        home: PathBuf,
        t: Instant,
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.home);
        }
    }

    fn rig(name: &str) -> Rig {
        let (home, station, studio) = crate::studio_view::tests::rig(&format!("ui-{name}"));
        let form = crate::form::tests::form_in(&home);
        let (tx, _rx) = std::sync::mpsc::channel();
        let ui = Ui::new(station, studio, form, (170, 60), tx);
        let mut r = Rig {
            ui,
            home,
            t: Instant::now(),
        };
        r.draw();
        r
    }

    impl Rig {
        /// Draws on a 170 × 60 buffer; returns the screen as text.
        fn draw(&mut self) -> String {
            let mut terminal = Terminal::new(TestBackend::new(170, 60)).unwrap();
            let home = self.home.clone();
            terminal.draw(|f| self.ui.draw(f, &home)).unwrap();
            let buf = terminal.backend().buffer().clone();
            let mut out = String::new();
            for y in 0..60 {
                let mut skip = 0;
                for x in 0..170 {
                    if skip > 0 {
                        skip -= 1;
                        continue;
                    }
                    let sym = buf[(x, y)].symbol();
                    skip = sym.width().saturating_sub(1);
                    out.push_str(sym);
                }
                out.push('\n');
            }
            out
        }

        fn event(&mut self, kind: MouseEventKind, x: u16, y: u16) -> Vec<Out> {
            // Far enough apart not to be double-clicks unless asked.
            self.t += Duration::from_secs(1);
            let ev = MouseEvent {
                kind,
                column: x,
                row: y,
                modifiers: KeyModifiers::NONE,
            };
            let outs = self
                .ui
                .mouse(ev, Some(self.ui.station.app.position), self.t);
            self.draw();
            outs
        }

        fn click(&mut self, x: u16, y: u16) -> Vec<Out> {
            println!("  click   ({x:>3},{y:>2}) on {:?}", self.ui.hits.at(x, y));
            self.event(MouseEventKind::Down(MouseButton::Left), x, y)
        }

        fn double(&mut self, x: u16, y: u16) -> Vec<Out> {
            println!("  double  ({x:>3},{y:>2}) on {:?}", self.ui.hits.at(x, y));
            self.event(MouseEventKind::Down(MouseButton::Left), x, y);
            self.t -= Duration::from_millis(1200); // the second click 200 ms later
            self.event(MouseEventKind::Down(MouseButton::Left), x, y)
        }

        fn right(&mut self, x: u16, y: u16) -> Vec<Out> {
            println!("  right   ({x:>3},{y:>2}) on {:?}", self.ui.hits.at(x, y));
            self.event(MouseEventKind::Down(MouseButton::Right), x, y)
        }

        fn wheel(&mut self, x: u16, y: u16, up: bool) -> Vec<Out> {
            println!(
                "  wheel {} ({x:>3},{y:>2}) over {:?}",
                if up { "up  " } else { "down" },
                self.ui.hits.wheel_at(x, y)
            );
            let kind = if up {
                MouseEventKind::ScrollUp
            } else {
                MouseEventKind::ScrollDown
            };
            self.event(kind, x, y)
        }

        /// The first drawn target matching `f`, and its rectangle.
        fn find(&self, f: impl Fn(&Target) -> bool) -> (Rect, Target) {
            self.ui
                .hits
                .find_by(f)
                .unwrap_or_else(|| panic!("no such target in {:#?}", self.ui.hits))
        }

        /// Where `text` is on the screen (its first column, row).
        fn locate(&mut self, text: &str) -> (u16, u16) {
            let screen = self.draw();
            for (y, line) in screen.lines().enumerate() {
                if let Some(at) = line.find(text) {
                    return (line[..at].width() as u16, y as u16);
                }
            }
            panic!("{text:?} is not on the screen:\n{screen}");
        }
    }

    fn mid(r: Rect) -> (u16, u16) {
        (r.x + r.width / 2, r.y)
    }

    fn says(ui: &Ui, text: &str) -> bool {
        ui.station.log_lines.iter().any(|(_, t)| t.contains(text))
    }

    #[test]
    fn hit_testing_reads_the_drawn_layout() {
        println!("hit-testing the drawn 170x60 layout:");
        let mut r = rig("hits");
        let checks: Vec<(&str, Target)> = vec![
            ("SAMURAI RADIO", Target::Pane(Pane::Header)),
            ("vol ▕███████░░░▏ 70", Target::Volume),
            (
                "written by hand · in 12 min",
                Target::TimelineRow {
                    index: 0,
                    entry: None,
                    jingle: None,
                    episode: None,
                },
            ),
            ("[g news]", Target::StudioKey(KeyCode::Char('g'))),
            ("[▶ play]", Target::StudioKey(KeyCode::Enter)),
            ("[x delete]", Target::StudioKey(KeyCode::Char('x'))),
            (
                "station-id (library)",
                Target::StudioRow(Sel::Jingle("lib:lib-station-id-B".into())),
            ),
            ("p playlist", Target::Key(KeyCode::Char('p'))),
            ("q quit", Target::Key(KeyCode::Char('q'))),
        ];
        for (text, want) in checks {
            let (x, y) = r.locate(text);
            let got = r.ui.hits.at(x, y).cloned();
            println!("  {text:<30} at ({x:>3},{y:>2}) -> {got:?}");
            match (&want, &got) {
                (Target::TimelineRow { .. }, Some(Target::TimelineRow { entry, jingle, .. })) => {
                    assert!(
                        entry.is_some()
                            && jingle.as_deref().is_some_and(|k| k.starts_with("script:"))
                    );
                }
                _ => assert_eq!(got.as_ref(), Some(&want), "{text}"),
            }
        }
        // The one progress bar is NOW's position line (the header has
        // none): the row under NOW's state line, inside the left column.
        let (bar, _) = r.find(|t| matches!(t, Target::Progress { .. }));
        assert_eq!(bar.y, 5);
        assert!(
            bar.x > 2 && bar.x + bar.width < crate::studio_view::LEFT_COLUMNS,
            "{bar:?}"
        );
        assert!(bar.width >= 16, "{bar:?}");
        // ←/→ in the key bar are two targets.
        let (x, y) = r.locate("←/→");
        assert_eq!(r.ui.hits.at(x, y), Some(&Target::Key(KeyCode::Left)));
        assert_eq!(r.ui.hits.at(x + 2, y), Some(&Target::Key(KeyCode::Right)));
    }

    #[test]
    fn clicks_focus_panes_and_select_rows() {
        println!("focus and select:");
        let mut r = rig("select");
        let (x, y) = r.locate("LOG");
        r.click(x, y + 2);
        assert_eq!(r.ui.studio.focus, Focus::Log);
        let (x, y) = r.locate("JINGLE STUDIO");
        r.click(x, y + 1);
        assert_eq!(r.ui.studio.focus, Focus::Studio);
        // A studio row: selected, its text shown.
        let (x, y) = r.locate("station-id (library)");
        r.click(x, y);
        assert_eq!(
            r.ui.studio.selected,
            Some(Sel::Jingle("lib:lib-station-id-B".into()))
        );
        // A timeline row: focus, picked, and the studio shows its text.
        let (x, y) = r.locate("written by hand · in 12 min");
        r.click(x, y);
        assert_eq!(r.ui.studio.focus, Focus::Timeline);
        let screen = r.draw();
        assert!(
            screen.contains("▸ ♪ aside · written by hand"),
            "picked:\n{screen}"
        );
        assert!(matches!(r.ui.studio.selected, Some(Sel::Entry(_))));
        assert!(
            screen.contains("aside · written by hand · hand-"),
            "its text:\n{screen}"
        );
        println!("  -> timeline row picked; the studio shows its text");
    }

    #[test]
    fn double_click_plays_and_right_click_opens_the_menu() {
        println!("double-click and the right-click menu:");
        let mut r = rig("menu");
        let (x, y) = r.locate("♪ station_id · station-id · after this track");
        let outs = r.double(x, y);
        assert!(
            says(&r.ui, "air now: station-id"),
            "{:?}",
            r.ui.station.log_lines
        );
        println!("  -> {} outs, log: air now: station-id", outs.len());
        // Right-click the timed jingle: the menu.
        let entries = r.ui.station.schedule.entries.len();
        let (x, y) = r.locate("written by hand · in 12 min");
        r.right(x + 4, y);
        let screen = r.draw();
        for item in [
            "play now",
            "voice",
            "edit",
            "reschedule",
            "remove from the schedule",
        ] {
            assert!(screen.contains(item), "{item} missing:\n{screen}");
        }
        // Reschedule: the schedule dialog, [Schedule] = after this track.
        let (x, y) = r.locate("t reschedule");
        r.click(x, y);
        assert!(matches!(r.ui.studio.dialog, Some(Dialog::Schedule(_))));
        let (x, y) = r.locate("[Schedule]");
        r.click(x + 1, y);
        assert_eq!(r.ui.studio.dialog, None);
        assert_eq!(
            r.ui.station.schedule.entries.len(),
            entries,
            "moved, not added"
        );
        assert!(says(&r.ui, "scheduled written by hand after this track"));
        assert!(says(&r.ui, "unscheduled written by hand (in 12 min)"));
        println!("  -> rescheduled: in 12 min -> after this track");
        // Right-click it again, remove.
        let (x, y) = r.locate("♪ aside · written by hand · after this track");
        r.right(x, y);
        let (x, y) = r.locate("x remove from the schedule");
        r.click(x, y);
        assert_eq!(r.ui.station.schedule.entries.len(), entries - 1);
        println!("  -> removed from the schedule");
        // A click outside a menu closes it.
        let (x, y) = r.locate("station-id (library)");
        r.right(x, y);
        assert!(matches!(r.ui.studio.dialog, Some(Dialog::Menu(_))));
        r.click(1, 58);
        assert_eq!(r.ui.studio.dialog, None);
    }

    #[test]
    fn double_click_on_a_timeline_row_plays_it_now() {
        println!("double-click on timeline rows:");
        let mut r = rig("dbl-timeline");
        let plays = |outs: &[Out]| {
            outs.iter()
                .any(|o| matches!(o, Out::Music(Command::Play { .. })))
        };
        // A single click on a planned episode only picks it.
        let (x, y) = r.locate("#77 Artist 77 (");
        let outs = r.click(x, y);
        assert!(!plays(&outs), "a single click does not play: {outs:?}");
        assert_eq!(r.ui.station.app.current, 2);
        // Two clicks more than 400 ms apart: still not a double-click.
        let outs = r.click(x, y);
        assert!(!plays(&outs), "{outs:?}");
        assert_eq!(r.ui.station.app.current, 2);
        // A double-click plays it.
        let outs = r.double(x, y);
        assert!(plays(&outs), "{outs:?}");
        assert_eq!(r.ui.station.app.episode().number, 77);
        println!("  -> #77 plays");
        // The row on now: paused, a double-click resumes it (with the fade).
        r.ui.station
            .key(Key::PlayPause, None, r.ui.page, Instant::now());
        r.ui.station.app.paused = true;
        let (x, y) = r.locate("▶ #77 Artist 77");
        let outs = r.double(x + 3, y);
        assert!(!plays(&outs), "resumed, not restarted: {outs:?}");
        assert!(
            outs.iter().any(
                |o| matches!(o, Out::Log(v) if v["event"] == "fade" && v["direction"] == "in")
            ),
            "{outs:?}"
        );
        println!("  -> the paused episode on now resumes");
        // Playing: a double-click on it goes on.
        r.ui.station.app.paused = false;
        let outs = r.double(x + 3, y);
        assert!(outs.is_empty(), "{outs:?}");
        assert!(says(&r.ui, "already playing"));
    }

    #[test]
    fn double_click_on_a_jingle_row_airs_it_or_waits_for_its_voice() {
        println!("double-click on timeline jingle rows:");
        let mut r = rig("dbl-jingle");
        // Not voiced: the hotfix path. It goes on the timeline now, says
        // it waits, and the music goes on.
        let (x, y) = r.locate("♪ aside · written by hand · in 12 min");
        let outs = r.click(x, y);
        assert!(outs.is_empty());
        let outs = r.double(x, y);
        assert!(
            outs.iter().all(|o| matches!(o, Out::Log(v) if v["event"] == "air_now" && v["waiting"] == "not voiced")),
            "only the waiting note, nothing touches the music: {outs:?}"
        );
        assert!(!outs.is_empty(), "the air_now (waiting) log line");
        assert!(
            says(&r.ui, "waiting for written by hand to be voiced"),
            "{:?}",
            r.ui.station.log_lines
        );
        assert!(r.ui.station.on_air().is_none());
        assert!(
            r.ui.station
                .schedule
                .entries
                .iter()
                .any(|e| e.title == "written by hand" && e.said == "now (when voiced)"),
            "on the timeline now"
        );
        println!("  -> waiting for written by hand to be voiced (on the timeline now)");
        // Voiced: on air now, with the break-in (the music ducks).
        let (x, y) = r.locate("♪ station_id · station-id · after this track");
        assert!(r.click(x, y).is_empty(), "a single click only picks");
        let outs = r.double(x, y);
        assert!(says(&r.ui, "air now: station-id"));
        assert!(
            outs.iter()
                .any(|o| matches!(o, Out::Log(v) if v["event"] == "air_now")),
            "{outs:?}"
        );
        println!("  -> air now: station-id ({} outs)", outs.len());
    }

    /// The contract's voice status fixture, made fresh and pointed at
    /// `current` (None: idle).
    fn voice_status(home: &Path, current: Option<&str>, last: f64, failed: u64) {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../contracts/fixtures/status/voice.status.json");
        let mut v: serde_json::Value =
            serde_json::from_slice(&std::fs::read(fixture).unwrap()).unwrap();
        v["updated_at"] =
            serde_json::json!(Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
        v["counters"]["last_render_s"] = serde_json::json!(last);
        v["counters"]["failed_today"] = serde_json::json!(failed);
        match current {
            Some(id) => {
                v["state"] = serde_json::json!("working");
                v["current"] = serde_json::json!(id);
                v["message"] = serde_json::json!(format!("rendering {id} (14 s), 1 queued"));
            }
            None => {
                v["state"] = serde_json::json!("idle");
                v.as_object_mut().unwrap().remove("current");
                v["message"] = serde_json::json!("watching scripts/, 3 rendered today");
            }
        }
        std::fs::create_dir_all(home.join("status")).unwrap();
        std::fs::write(home.join("status/voice.status.json"), v.to_string()).unwrap();
    }

    #[test]
    fn the_voice_queue_shows_in_the_header_studio_and_timeline() {
        println!("the voice queue (status/voice.status.json):");
        let mut r = rig("voice-queue");
        let screen = r.draw();
        assert!(!screen.contains("🎙"), "no worker: no badge");
        // A breaking script: higher priority, so the worker takes it
        // first though it is newer.
        let dirs = r.ui.studio.dirs.clone();
        crate::jingles::write_script(
            &dirs,
            "breaking",
            "A second one.",
            Utc::now() + chrono::TimeDelta::seconds(5),
        )
        .unwrap();
        r.ui.studio.refresh();
        let id_of = |r: &Rig, kind: &str| {
            r.ui.studio
                .list
                .iter()
                .find(|j| j.script.is_some() && j.kind == kind)
                .unwrap()
                .id
                .clone()
        };
        let (breaking, aside) = (id_of(&r, "breaking"), id_of(&r, "aside"));
        // The worker is idle but both wait: queued #1 (breaking) and #2.
        voice_status(&r.home, None, 34.6, 0);
        let screen = r.draw();
        assert!(screen.contains(" 🎙 2 waiting "), "{screen}");
        assert!(screen.contains("breaking   written by hand"), "{screen}");
        for want in [
            "queued #1",
            "queued #2",
            "♪ aside · written by hand · in 12 min · queued #2",
        ] {
            assert!(screen.contains(want), "{want}:\n{screen}");
        }
        println!("  idle worker -> badge \"🎙 2 waiting\", queued #1 (breaking) / #2 (aside)");
        // It voices the breaking one: voicing with the estimate.
        voice_status(&r.home, Some(&breaking), 34.6, 0);
        r.ui.studio.tick(&mut r.ui.station, Instant::now());
        let screen = r.draw();
        for want in [
            " 🎙 voicing 1 · 1 waiting ",
            "⠼ voicing 14 s (≈35 s)",
            "♪ aside · written by hand · in 12 min · queued #1",
        ] {
            assert!(screen.contains(want), "{want}:\n{screen}");
        }
        println!(
            "  working -> \"🎙 voicing 1 · 1 waiting\", ⠼ voicing 14 s (≈35 s), aside queued #1"
        );
        // It fails: the worker moves on to the aside and counts a failure.
        voice_status(&r.home, Some(&aside), 34.6, 1);
        r.ui.studio.tick(&mut r.ui.station, Instant::now());
        let screen = r.draw();
        for want in [
            "voice failed: see the voice log",
            " 🎙 voicing 1 ",
            "♪ aside · written by hand · in 12 min · ⠼ voicing 14 s (≈35 s)",
        ] {
            assert!(screen.contains(want), "{want}:\n{screen}");
        }
        println!("  breaking failed -> voice failed: ...; aside voicing");
        // The aside is voiced: ready to air, logged once.
        crate::jingles::tests::voice(&dirs, &aside);
        voice_status(&r.home, None, 30.0, 1);
        let logs =
            r.ui.studio
                .tick(&mut r.ui.station, Instant::now() + Duration::from_secs(5));
        assert!(
            logs.iter()
                .any(|l| l["event"] == "ready_to_air" && l["jingle"] == format!("script:{aside}")),
            "{logs:?}"
        );
        assert!(
            says(&r.ui, "ready to air: written by hand"),
            "{:?}",
            r.ui.station.log_lines
        );
        let logs =
            r.ui.studio
                .tick(&mut r.ui.station, Instant::now() + Duration::from_secs(10));
        assert!(!logs.iter().any(|l| l["event"] == "ready_to_air"), "once");
        let screen = r.draw();
        for want in [
            "♪ aside · written by hand · in 12 min · voiced 0:02",
            "ready to air: written by hand",
            "voice failed: see the voice log",
        ] {
            assert!(screen.contains(want), "{want}:\n{screen}");
        }
        assert!(
            !screen.contains("🎙"),
            "only a failed one is left: no badge\n{screen}"
        );
        println!("  voiced -> LOG \"ready to air: written by hand\", badge gone");
    }

    #[test]
    fn a_failed_v_render_shows_why() {
        let mut r = rig("voice-failed");
        let id =
            r.ui.studio
                .list
                .iter()
                .find(|j| j.script.is_some())
                .unwrap()
                .id
                .clone();
        let bin = r.home.join("failing-voice");
        std::fs::write(&bin, "#!/bin/sh\necho 'error: out of memory' >&2\nexit 1\n").unwrap();
        std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        r.ui.studio.jobs.render_available = Some(true);
        r.ui.studio
            .jobs
            .start_bin(crate::jobs::JobKind::Render(id), bin, vec![])
            .unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        while !r.ui.studio.jobs.rendering().is_empty() && Instant::now() < until {
            r.ui.studio.tick(&mut r.ui.station, Instant::now());
            std::thread::sleep(Duration::from_millis(10));
        }
        let screen = r.draw();
        assert!(
            screen.contains("♪ aside · written by hand · in 12 min · voice failed: error: o"),
            "{screen}"
        );
        assert!(
            screen.contains("voice failed: error: out of memory"),
            "{screen}"
        );
    }

    #[test]
    fn a_double_clicked_unvoiced_jingle_airs_once_it_is_voiced() {
        println!("double-click on a jingle not voiced yet, then its voice lands:");
        let mut r = rig("dbl-wait");
        // The station reads the rig's own spool.
        let seg_dir = r.ui.station.dirs.segments.clone();
        std::fs::create_dir_all(&seg_dir).unwrap();
        r.ui.station.spool.segments = seg_dir.clone();
        r.ui.station.spool.aired = r.home.join("aired");
        std::fs::create_dir_all(&r.ui.station.spool.aired).unwrap();
        let (x, y) = r.locate("♪ aside · written by hand · in 12 min");
        r.click(x, y);
        let key =
            r.ui.station
                .schedule
                .entries
                .iter()
                .find(|e| e.title == "written by hand")
                .map(|e| e.jingle.clone())
                .expect("the aside's key");
        let j = r.ui.studio.find(&key).cloned().expect("the aside");
        assert!(!j.voiced());
        let outs = r.double(x, y);
        assert!(
            outs.iter()
                .any(|o| matches!(o, Out::Log(v) if v["waiting"] == "not voiced")),
            "{outs:?}"
        );
        // A while later, still not voiced: the music is untouched.
        let t0 = Instant::now();
        let mut out = vec![];
        for k in 0..100u64 {
            out.extend(
                r.ui.station
                    .tick(t0 + Duration::from_millis(30 * k), Utc::now()),
            );
        }
        assert!(!out.contains(&Out::StaticStart), "{out:?}");
        assert!(r.ui.station.on_air().is_none());
        // Its voice lands (what the voice worker writes): it airs.
        let fx = crate::segments::tests::fixtures();
        let mut seg: serde_json::Value = serde_json::from_slice(
            &std::fs::read(fx.join("fx-003-station-id.segment.json")).unwrap(),
        )
        .unwrap();
        seg["id"] = serde_json::json!(j.id);
        seg["script_id"] = serde_json::json!(j.id);
        seg["audio"] = serde_json::json!(format!("{}.m4a", j.id));
        std::fs::copy(
            fx.join("fx-003-station-id.m4a"),
            seg_dir.join(format!("{}.m4a", j.id)),
        )
        .unwrap();
        std::fs::write(
            seg_dir.join(format!("{}.segment.json", j.id)),
            seg.to_string(),
        )
        .unwrap();
        let mut out = vec![];
        for k in 100..600u64 {
            out.extend(
                r.ui.station
                    .tick(t0 + Duration::from_millis(30 * k), Utc::now()),
            );
            if r.ui.station.on_air().is_some() {
                break;
            }
        }
        assert!(out.contains(&Out::StaticStart), "the break-in: {out:?}");
        assert_eq!(
            r.ui.station.on_air().map(|i| i.id.clone()),
            Some(j.id.clone())
        );
        println!("  -> {} on air once voiced", j.id);
    }

    #[test]
    fn the_now_line_seeks_scrubs_and_the_header_pauses_and_sets_the_volume() {
        println!("NOW line: seek, scrub; header: play/pause, volume:");
        let mut r = rig("header");
        let (bar, _) = r.find(|t| matches!(t, Target::Progress { .. }));
        let seek = |outs: &[Out]| {
            outs.iter().find_map(|o| match o {
                Out::Music(Command::SeekTo(t)) => Some(*t),
                _ => None,
            })
        };
        let (x, y) = mid(bar);
        let at = seek(&r.click(x, y)).expect("a seek");
        let d = r.ui.station.app.duration.unwrap();
        // Within a column of the middle.
        let col = 1. / f64::from(bar.width);
        assert!((at / d - 0.5).abs() <= col, "{at} of {d}");
        println!(
            "  -> seek to {} of {}",
            crate::tui::clock(at),
            crate::tui::clock(d)
        );
        // Drag to a quarter, then release.
        let quarter = bar.x + bar.width / 4;
        println!("  drag    ({quarter:>3},{y:>2})");
        let at =
            seek(&r.event(MouseEventKind::Drag(MouseButton::Left), quarter, y)).expect("scrub");
        assert!(
            r.event(MouseEventKind::Drag(MouseButton::Left), quarter, y)
                .is_empty(),
            "the same column: no second seek"
        );
        assert!((at / d - 0.25).abs() <= col, "{at}");
        println!("  -> scrub to {}", crate::tui::clock(at));
        r.event(MouseEventKind::Up(MouseButton::Left), quarter, y);
        assert!(
            r.event(MouseEventKind::Drag(MouseButton::Left), bar.x, y)
                .is_empty(),
            "released"
        );
        // ▶: pause with the fade.
        let (x, y) = r.locate("▶ Episode 78");
        let outs = r.click(x, y);
        assert!(
            outs.iter().any(
                |o| matches!(o, Out::Log(v) if v["event"] == "fade" && v["direction"] == "out")
            ),
            "{outs:?}"
        );
        println!("  -> fade out (pause)");
        // The wheel on the volume.
        let (x, y) = r.locate("vol ▕███████░░░▏ 70");
        r.wheel(x, y, true);
        assert_eq!(r.ui.station.app.volume, 75);
        r.wheel(x, y, false);
        r.wheel(x, y, false);
        assert_eq!(r.ui.station.app.volume, 65);
        println!("  -> volume 70 -> 75 -> 65");
    }

    /// Clicks and drags the volume slider of the screen drawn last
    /// (`redraw` draws the screen again after each event).
    fn slider_by_mouse(r: &mut Rig, redraw: &dyn Fn(&mut Rig)) {
        let set = |outs: &[Out]| {
            outs.iter()
                .find_map(|o| match o {
                    Out::SegmentVolume(v) => Some(*v as u32),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("no volume out in {outs:?}"))
        };
        let (bar, _) = r.find(|t| *t == Target::VolumeBar);
        let (x0, y) = (bar.x + 1, bar.y);
        let ev = |r: &mut Rig, kind, x| {
            r.t += Duration::from_secs(1);
            let outs = r.ui.mouse(
                MouseEvent {
                    kind,
                    column: x,
                    row: y,
                    modifiers: KeyModifiers::NONE,
                },
                None,
                r.t,
            );
            redraw(r);
            outs
        };
        // A click on the 4th cell: 40.
        println!("  click   ({:>3},{y:>2}) on the 4th cell", x0 + 3);
        let v = set(&ev(r, MouseEventKind::Down(MouseButton::Left), x0 + 3));
        assert_eq!((v, r.ui.station.app.volume), (40, 40));
        // Drag right to the last cell (and off the end): 100.
        println!("  drag    ({:>3},{y:>2}) the last cell", x0 + 9);
        let v = set(&ev(r, MouseEventKind::Drag(MouseButton::Left), x0 + 9));
        assert_eq!(v, 100);
        assert!(
            ev(r, MouseEventKind::Drag(MouseButton::Left), x0 + 9).is_empty(),
            "the same column: nothing"
        );
        println!("  drag    ({:>3},{y:>2}) past the left edge", x0 - 3);
        let v = set(&ev(r, MouseEventKind::Drag(MouseButton::Left), x0 - 3));
        assert_eq!(v, 0, "dragged past the left edge: mute");
        println!("  drag    ({:>3},{y:>2}) the 7th cell", x0 + 6);
        set(&ev(r, MouseEventKind::Drag(MouseButton::Left), x0 + 6));
        ev(r, MouseEventKind::Up(MouseButton::Left), x0 + 6);
        assert_eq!(r.ui.station.app.volume, 70);
        assert!(
            ev(r, MouseEventKind::Drag(MouseButton::Left), x0).is_empty(),
            "released"
        );
        // The wheel on the bar still steps by 5.
        r.t += Duration::from_secs(1);
        r.ui.mouse(
            MouseEvent {
                kind: MouseEventKind::ScrollUp,
                column: x0 + 2,
                row: y,
                modifiers: KeyModifiers::NONE,
            },
            None,
            r.t,
        );
        assert_eq!(r.ui.station.app.volume, 75);
        println!("  -> volume 40 -> 100 -> 0 -> 70, wheel 75");
    }

    #[test]
    fn the_volume_slider_clicks_and_drags_on_the_wide_header() {
        println!("the volume slider, 170x60 header:");
        let mut r = rig("vol-wide");
        assert!(r.draw().contains("vol ▕███████░░░▏ 70   "));
        slider_by_mouse(&mut r, &|r| {
            r.draw();
        });
        let screen = r.draw();
        assert!(screen.contains("vol ▕████████░░▏ 75 "), "{screen}");
    }

    #[test]
    fn the_volume_slider_clicks_and_drags_on_the_compact_screen() {
        println!("the volume slider, 80x30:");
        let mut r = rig("vol-compact");
        let draw80 = |r: &mut Rig| {
            r.ui.size = (80, 30);
            let mut terminal = Terminal::new(TestBackend::new(80, 30)).unwrap();
            let home = r.home.clone();
            terminal.draw(|f| r.ui.draw(f, &home)).unwrap();
        };
        draw80(&mut r);
        let (bar, _) = r.find(|t| *t == Target::VolumeBar);
        assert!(bar.x + bar.width <= 80, "{bar:?}");
        slider_by_mouse(&mut r, &draw80);
    }

    #[test]
    fn the_now_bar_seeks_the_jingle_while_one_airs() {
        println!("NOW bar while a jingle airs:");
        for (w, h) in [(170u16, 60u16), (80, 30)] {
            let mut r = rig(&format!("jingle-seek-{w}"));
            r.ui.size = (w, h);
            crate::studio_view::tests::put_on_air(
                &mut r.ui.station,
                "news",
                Some("Merged: a headline"),
                "Text.",
                2.,
                20.,
            );
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            let home = r.home.clone();
            terminal.draw(|f| r.ui.draw(f, &home)).unwrap();
            let (bar, _) = r.find(|t| matches!(t, Target::Progress { .. }));
            let col = 1. / f64::from(bar.width);
            let at = |outs: &[Out]| {
                assert!(
                    !outs.iter().any(|o| matches!(o, Out::Music(_))),
                    "the music stays: {outs:?}"
                );
                outs.iter().find_map(|o| match o {
                    Out::SegmentSeek(t) => Some(*t),
                    _ => None,
                })
            };
            let (x, y) = mid(bar);
            let t = at(&r.ui.mouse(
                MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: x,
                    row: y,
                    modifiers: KeyModifiers::NONE,
                },
                None,
                Instant::now(),
            ))
            .expect("a jingle seek");
            assert!((t / 20. - 0.5).abs() <= col, "{t}");
            println!("  {w}x{h}: click ({x},{y}) -> jingle at {t:.1} s of 20");
            // Drag to the end: the rest is skipped (mpv ends the segment).
            let end = bar.x + bar.width - 1;
            let t = at(&r.ui.mouse(
                MouseEvent {
                    kind: MouseEventKind::Drag(MouseButton::Left),
                    column: end,
                    row: y,
                    modifiers: KeyModifiers::NONE,
                },
                None,
                Instant::now(),
            ))
            .expect("a jingle scrub");
            assert!(t >= 20. * (1. - 2. * col) && t <= 20., "{t}");
            println!("  {w}x{h}: drag to ({end},{y}) -> jingle at {t:.1} s of 20");
            // Once it ended the same bar seeks the music again.
            r.ui.station.air = crate::station::Air::Idle;
            terminal.draw(|f| r.ui.draw(f, &home)).unwrap();
            let (bar, _) = r.find(|t| matches!(t, Target::Progress { .. }));
            let outs = r.ui.mouse(
                MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: bar.x,
                    row: bar.y,
                    modifiers: KeyModifiers::NONE,
                },
                None,
                Instant::now(),
            );
            assert!(outs.contains(&Out::Music(Command::SeekTo(0.))), "{outs:?}");
        }
    }

    #[test]
    fn the_wheel_scrolls_what_is_under_it() {
        println!("the wheel:");
        let mut r = rig("wheel");
        for i in 0..30 {
            r.ui.station.say(format!("line {i}"));
        }
        let (x, y) = r.locate("TIMELINE");
        r.wheel(x, y + 3, true);
        assert_eq!(r.ui.studio.timeline_scroll, 2);
        let (x, y) = r.locate("LOG");
        r.wheel(x, y + 2, true);
        assert_eq!(r.ui.studio.log_scroll, 2);
        assert!(r.draw().contains("LOG · 2 newer below"));
        let before = r.ui.studio.index(&r.ui.station);
        let (x, y) = r.locate("JINGLES (2)");
        r.wheel(x, y, false);
        assert_eq!(r.ui.studio.index(&r.ui.station), before.map(|i| i + 1));
        println!("  -> timeline +2, log 2 back, studio selection one down");
    }

    #[test]
    fn studio_buttons_and_the_dialogs() {
        println!("studio buttons, the write and schedule dialogs:");
        let mut r = rig("dialogs");
        let (x, y) = r.locate("[w write]");
        r.click(x + 1, y);
        assert!(matches!(r.ui.studio.dialog, Some(Dialog::Write(_))));
        // A kind by click.
        let (x, y) = r.locate("  roundup  ");
        r.click(x + 3, y);
        let Some(Dialog::Write(ed)) = &r.ui.studio.dialog else {
            panic!()
        };
        assert_eq!(ed.kind(), "roundup");
        // Outside the dialog: cancel.
        r.click(2, 58);
        assert_eq!(r.ui.studio.dialog, None);
        println!("  -> write dialog: kind roundup by click, closed by a click outside");
        // Schedule the library jingle in 6 minutes by clicks.
        let (x, y) = r.locate("station-id (library)");
        r.click(x, y);
        let (x, y) = r.locate("[t schedule]");
        r.click(x + 1, y);
        assert!(matches!(r.ui.studio.dialog, Some(Dialog::Schedule(_))));
        let (x, y) = r.locate("minutes (over the music)");
        r.click(x, y);
        let (rect, _) = r.find(|t| *t == Target::PickerMinutes(true));
        r.click(rect.x, rect.y);
        let (x, y) = r.locate("[Schedule]");
        r.click(x + 1, y);
        assert_eq!(r.ui.studio.dialog, None);
        assert!(
            says(&r.ui, "scheduled station-id in 6 min"),
            "{:?}",
            r.ui.station.log_lines
        );
        println!("  -> scheduled station-id in 6 min");
        // [x delete] on a library jingle: refused, as with x.
        let (x, y) = r.locate("[x delete]");
        r.click(x + 1, y);
    }

    #[test]
    fn the_key_bar_and_the_playlist() {
        println!("the key bar and the playlist:");
        let mut r = rig("keys");
        let (x, y) = r.locate("p playlist");
        r.click(x, y);
        assert_eq!(r.ui.studio.dialog, Some(Dialog::Playlist));
        let (rect, _) = r.find(|t| *t == Target::PlaylistRow(5));
        r.click(rect.x + 4, rect.y);
        assert_eq!(r.ui.station.app.list.selected, 5);
        r.wheel(rect.x + 4, rect.y, false);
        assert_eq!(r.ui.station.app.list.selected, 6);
        let (rect, _) = r.find(|t| *t == Target::PlaylistRow(6));
        let outs = r.double(rect.x + 4, rect.y);
        assert!(
            outs.iter()
                .any(|o| matches!(o, Out::Music(Command::Play { .. }))),
            "{outs:?}"
        );
        assert_eq!(r.ui.studio.dialog, None);
        assert_eq!(r.ui.station.app.current, 6);
        println!("  -> episode {} plays", r.ui.station.app.episode().number);
        let (x, y) = r.locate("q quit");
        let outs = r.click(x, y);
        assert!(outs.contains(&Out::Music(Command::Quit)));
        println!("  -> quit");
    }

    #[test]
    fn settings_by_mouse() {
        println!("settings: tabs, sliders, toggles:");
        let mut r = rig("settings");
        let (x, y) = r.locate("s settings");
        r.click(x, y);
        assert_eq!(r.ui.studio.dialog, Some(Dialog::Settings));
        // Hiss: click the slider's far end, then drag it to the start.
        let (rect, _) = r.find(|t| matches!(t, Target::Slider { row: 0, .. }));
        r.click(rect.x + rect.width - 1, rect.y);
        assert_eq!(r.ui.station.settings.radio.hiss, 1.);
        println!("  -> hiss 1.00 (heard at once)");
        println!("  drag    ({:>3},{:>2})", rect.x, rect.y);
        r.event(MouseEventKind::Drag(MouseButton::Left), rect.x, rect.y);
        assert_eq!(r.ui.station.settings.radio.hiss, 0.);
        r.event(MouseEventKind::Up(MouseButton::Left), rect.x, rect.y);
        println!("  -> hiss 0.00");
        // The breaking-news toggle.
        let (x, y) = r.locate("Breaking news skips the minimum gap");
        let (rect, _) =
            r.ui.hits
                .0
                .iter()
                .find(|(rc, t)| rc.y == y && matches!(t, Target::SettingToggle(_)))
                .cloned()
                .expect("the toggle");
        assert!(rect.x > x);
        assert!(r.ui.station.settings.breaking_skips_gap);
        r.click(rect.x + 1, rect.y);
        assert!(!r.ui.station.settings.breaking_skips_gap);
        let file = std::fs::read_to_string(r.home.join("config/player.toml")).unwrap();
        assert!(file.contains("breaking_skips_gap = false"), "{file}");
        println!("  -> breaking_skips_gap = false (saved)");
        // The mouse setting can turn the mouse off (the wheel scrolls to it).
        let (body, _) = r.find(|t| matches!(t, Target::SettingRow(_)));
        println!(
            "  wheel down x30 ({:>3},{:>2}) over the settings",
            body.x, body.y
        );
        for _ in 0..30 {
            r.event(MouseEventKind::ScrollDown, body.x, body.y);
        }
        assert_eq!(r.ui.form.selected().unwrap().0.key, "mouse");
        let (rect, _) =
            r.ui.hits
                .0
                .iter()
                .rev()
                .find(|(_, t)| matches!(t, Target::SettingToggle(_)))
                .cloned()
                .unwrap();
        r.click(rect.x + 1, rect.y);
        assert!(!r.ui.station.settings.mouse);
        println!("  -> mouse = off");
        // A tab, then a click outside closes the settings.
        let (x, y) = r.locate(" Voice ");
        r.click(x + 1, y);
        assert_eq!(r.ui.form.current_tab().track, "voice");
        r.click(0, 0);
        assert_eq!(r.ui.studio.dialog, None);
        println!("  -> Voice tab; closed by a click outside");
    }

    #[test]
    fn the_compact_screen_has_clickable_keys_and_a_seek_bar() {
        let mut r = rig("compact");
        r.ui.size = (100, 34);
        let mut terminal = Terminal::new(TestBackend::new(100, 34)).unwrap();
        let home = r.home.clone();
        terminal.draw(|f| r.ui.draw(f, &home)).unwrap();
        let (bar, _) = r.find(|t| matches!(t, Target::Progress { .. }));
        let outs = r.ui.mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: bar.x,
                row: bar.y,
                modifiers: KeyModifiers::NONE,
            },
            None,
            Instant::now(),
        );
        assert!(outs.contains(&Out::Music(Command::SeekTo(0.))), "{outs:?}");
        let (j, _) = r.find(|t| *t == Target::Key(KeyCode::Char('j')));
        assert!(j.y > 30, "the help line at the bottom");
    }
}
