//! The terminal UI's state and input, without a terminal or an mpv: the
//! station, the studio and the settings form, the keys, and the mouse.
//! [`crate::tui::run`] draws it on the real terminal and runs the outs on
//! mpv; tests draw it on a test buffer and inject keys and mouse events.

use std::path::Path;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use chrono::Utc;
use ratatui::Frame;
use ratatui::crossterm::event::{
    KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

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
    Progress { x: u16, width: u16 },
    Slider { x: u16, width: u16 },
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
        let (mut outs, _) = self.studio.act(a, &mut self.station, Instant::now(), Utc::now());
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
                if matches!(code, KeyCode::Up | KeyCode::Down | KeyCode::Tab | KeyCode::Enter | KeyCode::Esc) {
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
                    let outs = self.station.key(Key::Enter, time_pos, self.page, Instant::now());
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
            Key::Quit | Key::PlayPause | Key::VolumeUp | Key::VolumeDown | Key::Next | Key::Previous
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
                let Some(target) = self.hits.at(x, y).cloned() else {
                    return vec![];
                };
                let double = self
                    .last_click
                    .as_ref()
                    .is_some_and(|(t, at)| *t == target && now.saturating_duration_since(*at) < DOUBLE_CLICK);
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
            MouseEventKind::Drag(MouseButton::Left) => match self.drag {
                Some(Drag::Progress { x: x0, width }) => self.seek_at(x, x0, width, time_pos),
                Some(Drag::Slider { x: x0, width }) => {
                    let out = self.form.set_fraction(fraction(x, x0, width));
                    self.form_out(out)
                }
                None => vec![],
            },
            MouseEventKind::Up(_) => {
                self.drag = None;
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
                return self.seek_at(x, x0, width, time_pos);
            }
            Target::PlayPause => {
                return self.station.key(Key::PlayPause, time_pos, self.page, Instant::now());
            }
            Target::Volume => self.station.say("volume: scroll the wheel on it (or +/-)"),
            Target::TimelineRow { index, entry, jingle } => {
                self.focus(Focus::Timeline);
                self.studio.timeline_pick = Some(Pick { index, entry });
                // The studio shows the picked jingle's text.
                match (entry, &jingle) {
                    (Some(n), _) => self.studio.select(Sel::Entry(n)),
                    (None, Some(k)) => self.studio.select(Sel::Jingle(k.clone())),
                    _ => {}
                }
                if double && let Some(key) = jingle {
                    return self.act(Action::AirNow { key });
                }
            }
            Target::StudioRow(sel) => {
                self.focus(Focus::Studio);
                self.studio.select(sel);
                if double {
                    return match self.studio.selected_jingle(&self.station) {
                        Some(j) => {
                            let key = j.key.clone();
                            self.act(Action::AirNow { key })
                        }
                        None => vec![],
                    };
                }
            }
            Target::PlaylistRow(i) => {
                self.station.app.list.jump_to(i);
                if double {
                    let outs = self.station.key(Key::Enter, time_pos, self.page, Instant::now());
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

    /// A right-click: the menu for the jingle under it (a timeline row or
    /// a studio row); else nothing.
    fn right_click(&mut self, target: Option<Target>, x: u16, y: u16) {
        let (entry, key) = match target {
            Some(Target::TimelineRow { index, entry, jingle: Some(k) }) => {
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
            Some(Wheel::Pane(Pane::Settings)) => {
                if self.form.editing.is_none() {
                    self.form.key(if up { FormKey::Up } else { FormKey::Down });
                }
            }
            _ => {}
        }
        vec![]
    }
}
