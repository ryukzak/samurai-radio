//! The terminal UI's state and input, without a terminal or an mpv: the
//! station, the studio and the settings form, the keys, and the mouse.
//! [`crate::event_loop::run`] draws it on the real terminal and runs the outs on
//! mpv; tests draw it on a test buffer and inject keys and mouse events.

use std::path::Path;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use chrono::Utc;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

use crate::app::{Key, View};
use crate::compact_view::draw;
use crate::deck::{PreviewResult, spawn_preview};
use crate::form::{Form, FormKey, FormOut};
use crate::home::news_repo;
use crate::keys::{form_key_of, key_of};
use crate::mouse::{self, Hits, Pane, Target, Wheel, fraction};
use crate::player_settings::{self, PlayerSettings};
use crate::schedule::When;
use crate::settings_view;
use crate::station::{Out, Station};
use crate::status::Status;
use crate::studio::{
    Action, Dialog, Editor, Focus, Handled, Menu, MenuDo, Pick, Sel, Slot, Studio,
};
use crate::studio_view::{View as WideView, WIDE_FROM, draw_dialogs, draw_wide, plan_at};
use crate::timeline::Plan;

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
    /// A planned jingle (schedule entry `n`, timeline row `index`) being
    /// dragged to another row.
    Row {
        n: u64,
        index: usize,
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
    /// The status files as last read ([`Ui::sense`]): the screen draws
    /// from this, never from the disk.
    pub status: Status,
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
            status: Status::default(),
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

    /// Reads the status files under `home` (once per tick, before
    /// [`Ui::draw`]). The voice worker is read by [`Studio::tick`].
    pub fn sense(&mut self, home: &Path) {
        self.status = Status::read(home, Utc::now());
    }

    /// Draws the screen for the frame's size and keeps its clickable
    /// places, from state only (see [`Ui::sense`]).
    pub fn draw(&mut self, f: &mut Frame) {
        let area = f.area();
        self.size = (area.width, area.height);
        let wide = self.wide();
        mouse::begin();
        let view = WideView {
            form: &self.form,
            now: Instant::now(),
            local: chrono::Local::now(),
            status: &self.status,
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

    /// config.toml changed on disk (an editor, another program): every
    /// tab re-reads its table and the player applies its own at once. A
    /// broken file or a value that does not fit keeps the last good values
    /// and is said in the LOG; unknown keys are warned about once.
    pub fn reload_config(&mut self, warned: &mut std::collections::HashSet<String>) -> Vec<Out> {
        let (errors, unknown) = self.form.reload_all();
        for e in &errors {
            self.station.say(format!("config.toml: {e}"));
        }
        for k in unknown {
            if warned.insert(k.clone()) {
                self.station
                    .say(format!("config.toml: unknown key {k} (ignored)"));
            }
        }
        let Some(config) = self.form.config("player") else {
            return vec![];
        };
        let new = PlayerSettings::from_config(&player_settings::descriptor(), config);
        if new == self.station.settings {
            if errors.is_empty() {
                self.station.say("config.toml: reloaded (no player change)");
            }
            return vec![];
        }
        let outs = self.station.set_settings(new, Instant::now());
        self.studio.repo = news_repo(&self.station.settings.news_repo);
        self.station
            .say("config.toml: reloaded, player settings applied");
        outs
    }

    /// The outs of a settings form answer (a changed player setting is
    /// applied at once).
    fn form_out(&mut self, out: FormOut) -> Vec<Out> {
        match out {
            FormOut::Nothing => vec![],
            FormOut::Changed { track, .. } => {
                // One file for every track: any save is our own write.
                self.own_write = true;
                if track == "player"
                    && let Some(config) = self.form.config("player")
                {
                    let new = PlayerSettings::from_config(&player_settings::descriptor(), config);
                    let outs = self.station.set_settings(new, Instant::now());
                    self.studio.repo = news_repo(&self.station.settings.news_repo);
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

    /// The timeline as planned now.
    pub fn plan(&self) -> Plan {
        plan_at(
            &self.station,
            &self.studio,
            Instant::now(),
            chrono::Local::now(),
            3,
        )
    }

    /// The timeline row picked now (by key or click), in `plan`.
    fn picked_index(&self, plan: &Plan) -> Option<usize> {
        let p = self.studio.timeline_pick.as_ref()?;
        plan.rows.iter().position(|r| r.id == p.id)
    }

    /// Picks timeline row `i`: the studio shows its jingle (or, for an
    /// aired row, the text that aired).
    pub fn pick_row(&mut self, plan: &Plan, i: usize) {
        let Some(row) = plan.rows.get(i) else { return };
        self.studio.timeline_pick = Some(Pick {
            id: row.id.clone(),
            entry: row.entry,
        });
        match (row.entry, &row.jingle) {
            (Some(n), _) => self.studio.select(Sel::Entry(n)),
            (None, Some(k)) => self.studio.select(Sel::Jingle(k.clone())),
            _ => {}
        }
        if row.entry.is_none() {
            self.studio.aired_view = row.aired.clone();
        }
    }

    /// The timeline is focused (wide screen): its keys act on the ▸ row.
    fn timeline_focused(&self) -> bool {
        self.wide() && self.studio.focus == Focus::Timeline
    }

    /// Makes the studio selection the ▸ row's jingle, so the keys that act
    /// on "the selected jingle" ([ ] { } x R v o e t) act on the row the
    /// timeline shows as picked, even after another action (adding a
    /// jingle at a slot) moved the selection. A picked music row selects
    /// nothing; a picked entry that is gone leaves the selection alone.
    fn sync_pick(&mut self) {
        if self.studio.timeline_pick.is_none() || !self.timeline_focused() {
            return;
        }
        let plan = self.plan();
        let Some(i) = self.picked_index(&plan) else {
            return;
        };
        let row = &plan.rows[i];
        let sel = match (row.entry, &row.jingle) {
            (Some(n), _) => Some(Sel::Entry(n)),
            (None, Some(k)) => Some(Sel::Jingle(k.clone())),
            _ => None,
        };
        if sel != self.studio.selected {
            let aired = self.studio.aired_view.take();
            self.studio.selected = sel;
            if row.entry.is_none() {
                self.studio.aired_view = row.aired.clone().or(aired);
            }
        }
    }

    /// With the LOG focused, the jingle keys ([ ] { } R v o e x t) refuse.
    /// With the timeline focused, they act on the ▸ row only. On a music row, a row that is gone, or with
    /// no pick, they refuse (true) and touch nothing: never the first
    /// jingle in the studio list.
    fn refuse_without_pick(&mut self, code: KeyCode) -> bool {
        let jingle_key = matches!(
            code,
            KeyCode::Char('[' | ']' | '{' | '}' | 'R' | 'v' | 'o' | 'e' | 'x' | 't')
        );
        if !jingle_key || self.studio.dialog.is_some() {
            return false;
        }
        // The LOG has no jingles: these keys never reach past it to the
        // studio's selection.
        if self.wide() && self.studio.focus == Focus::Log {
            self.station
                .say("the LOG is focused: tab to the timeline or the studio, then pick a jingle");
            return true;
        }
        if !self.timeline_focused() {
            return false;
        }
        let plan = self.plan();
        let ok = self.picked_index(&plan).is_some_and(|i| {
            let r = &plan.rows[i];
            r.jingle.is_some()
                || r.entry.is_some()
                || (code == KeyCode::Char('x') && r.pending.is_some())
        });
        if !ok {
            self.station.say(crate::studio::PICK_FIRST);
        }
        !ok
    }

    /// Opens "add a jingle here" for the picked row's place (else after
    /// this track).
    fn add_here(&mut self, index: Option<usize>) {
        let plan = self.plan();
        let row = index
            .or_else(|| self.picked_index(&plan))
            .and_then(|i| plan.rows.get(i));
        let slot = row.and_then(|r| r.slot.clone());
        match slot {
            Some(when) => {
                let boundary = matches!(when, When::BeforeEpisode { .. });
                let mut menu = Menu::add_at(Slot::of(when));
                // Name the place: its clock time and the row it lands before
                // (a track boundary already names its track).
                if let Some(r) = row {
                    let time = r.time.map(|t| format!("~{}", t.format("%H:%M")));
                    let before: String = r.text.chars().take(40).collect();
                    menu.title = match (boundary, time) {
                        (true, Some(t)) => format!("{} · {t}", menu.title),
                        (true, None) => menu.title,
                        (false, t) => format!(
                            "{} · {}before {before}",
                            menu.title,
                            t.map(|t| format!("{t}, ")).unwrap_or_default()
                        ),
                    };
                }
                self.studio.dialog = Some(Dialog::Menu(menu));
            }
            None if index.is_some() || self.studio.timeline_pick.is_some() => {
                self.station
                    .say("that row is in the past: pick a planned row, a track boundary or now");
            }
            None => {
                self.studio.dialog = Some(Dialog::Menu(Menu::add_at(Slot::of(When::AfterTrack))));
            }
        }
    }

    /// Moves the selected schedule entry `minutes` earlier (negative) or
    /// later; an "after this track" entry becomes timed at its planned
    /// time ± the minutes. Never into the past.
    fn move_selected(&mut self, minutes: i64) -> Vec<Out> {
        let Some(Sel::Entry(n)) = self.studio.selected.clone() else {
            self.station
                .say("[ ] { } move a scheduled jingle: pick one in the timeline first");
            return vec![];
        };
        let Some(e) = self
            .station
            .schedule
            .entries
            .iter()
            .find(|e| e.n == n)
            .cloned()
        else {
            return vec![];
        };
        let plan = self.plan();
        let planned = plan
            .rows
            .iter()
            .find(|r| r.entry == Some(n))
            .and_then(|r| r.time)
            .map(|t| t.with_timezone(&Utc));
        let base = match e.when {
            When::At { at } => planned.unwrap_or(at).max(at),
            When::AfterTrack | When::BeforeEpisode { .. } => planned.unwrap_or_else(Utc::now),
        };
        let at = (base + chrono::TimeDelta::minutes(minutes))
            .max(Utc::now() + chrono::TimeDelta::seconds(5));
        self.act(Action::Move {
            n,
            when: When::At { at },
        })
    }

    /// Moves entry `n` to timeline row `to`'s place (a drag).
    fn move_to_row(&mut self, n: u64, to: usize) -> Vec<Out> {
        let plan = self.plan();
        match plan.rows.get(to).and_then(|r| r.slot.clone()) {
            Some(when) => {
                let outs = self.act(Action::Move { n, when });
                self.studio.timeline_pick = Some(Pick {
                    id: format!("entry:{n}"),
                    entry: Some(n),
                });
                outs
            }
            None => {
                self.station.say("cannot move a jingle into the past");
                vec![]
            }
        }
    }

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
                self.sync_pick();
                if self.refuse_without_pick(code) {
                    return vec![];
                }
                if code == KeyCode::Char('s') {
                    self.form.rediscover_missing();
                    self.studio.dialog = Some(Dialog::Settings);
                    return vec![];
                }
                match code {
                    KeyCode::Char('k') => return self.station.skip_jingle(Instant::now()),
                    KeyCode::Char('[') => return self.move_selected(-1),
                    KeyCode::Char(']') => return self.move_selected(1),
                    KeyCode::Char('{') => return self.move_selected(-5),
                    KeyCode::Char('}') => return self.move_selected(5),
                    KeyCode::Char('a') => {
                        let timeline = wide && self.studio.focus == Focus::Timeline;
                        if !timeline {
                            self.studio.timeline_pick = None;
                        }
                        self.add_here(None);
                        return vec![];
                    }
                    _ => {}
                }
                if wide
                    && self.studio.focus == Focus::Timeline
                    && self.studio.dialog.is_none()
                    && let Some(outs) = self.timeline_key(code)
                {
                    return outs;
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
                        return vec![];
                    }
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
            && self.size.1 < crate::compact_view::list_fits_from()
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
                id,
            } => {
                self.focus(Focus::Timeline);
                self.studio.timeline_follow = false;
                // The studio shows the picked jingle's text.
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
                // A held button on a planned jingle may drag it.
                if let Some(n) = entry {
                    self.drag = Some(Drag::Row { n, index });
                }
                if double {
                    self.drag = None;
                    // Play it now: an episode, else a jingle.
                    if let Some(i) = episode {
                        return self.play_episode(i, time_pos);
                    }
                    if let Some(key) = jingle {
                        return self.air_now(key, entry);
                    }
                }
            }
            Target::StudioRow(sel) => {
                self.focus(Focus::Studio);
                // A schedule row airs once (its planned airing goes).
                let entry = match &sel {
                    Sel::Entry(n) => Some(*n),
                    Sel::Jingle(_) => None,
                };
                self.studio.select(sel);
                if double {
                    return match self.studio.selected_jingle(&self.station) {
                        Some(j) => {
                            let key = j.key.clone();
                            self.air_now(key, entry)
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
                Some(Dialog::Write(_)) => self.studio.close_write(),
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
            Target::AddAt(index) => {
                self.focus(Focus::Timeline);
                self.add_here(Some(index));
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
            self.station
                .schedule
                .set_when(n, When::At { at: Utc::now() }, "now (when voiced)");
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
            Some(Wheel::Pane(Pane::Timeline)) => {
                self.studio.timeline_follow = false;
                self.studio.timeline_scroll += 2 * by
            }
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
        /// What the event loop reads once per tick before it draws: the
        /// voice worker (read by [`Studio::tick`] there) and the status
        /// files.
        fn sense(&mut self) {
            self.ui.studio.sense_worker();
            let home = self.home.clone();
            self.ui.sense(&home);
        }

        /// Draws on a 170 × 60 buffer; returns the screen as text.
        fn draw(&mut self) -> String {
            let mut terminal = Terminal::new(TestBackend::new(170, 60)).unwrap();
            self.sense();
            terminal.draw(|f| self.ui.draw(f)).unwrap();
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
                "written by hand · text only",
                Target::TimelineRow {
                    index: 0,
                    entry: None,
                    jingle: None,
                    episode: None,
                    id: String::new(),
                },
            ),
            ("[g news]", Target::StudioKey(KeyCode::Char('g'))),
            ("[▶ air]", Target::StudioKey(KeyCode::Enter)),
            ("[R regen]", Target::StudioKey(KeyCode::Char('R'))),
            ("[r retro]", Target::StudioKey(KeyCode::Char('r'))),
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
    fn jingle_keys_refuse_while_the_log_is_focused() {
        let mut r = rig("log-keys");
        let (x, y) = r.locate("JINGLE STUDIO");
        r.click(x, y + 1);
        let (x, y) = r.locate("station-id (library)");
        r.click(x, y);
        assert!(r.ui.studio.selected.is_some());
        let before = r.ui.station.schedule.entries.clone();
        let (x, y) = r.locate("LOG");
        r.click(x, y + 2);
        assert_eq!(r.ui.studio.focus, Focus::Log);
        for k in ['R', 'x', 'v', 't', 'e', 'o'] {
            r.press(KeyCode::Char(k));
            assert!(r.ui.studio.dialog.is_none(), "{k} opened nothing");
        }
        assert!(says(&r.ui, "the LOG is focused"));
        assert!(!r.ui.studio.jobs.any_running(), "R wrote nothing");
        assert_eq!(r.ui.station.schedule.entries, before);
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
        let (x, y) = r.locate("written by hand · text only");
        r.click(x, y);
        assert_eq!(r.ui.studio.focus, Focus::Timeline);
        let screen = r.draw();
        assert!(
            screen.contains("▸ ♪  NEWS  written by hand"),
            "picked:\n{screen}"
        );
        assert!(matches!(r.ui.studio.selected, Some(Sel::Entry(_))));
        assert!(
            screen.contains(" NEWS  written by hand · hand-"),
            "its text:\n{screen}"
        );
        println!("  -> timeline row picked; the studio shows its text");
    }

    #[test]
    fn double_click_plays_and_right_click_opens_the_menu() {
        println!("double-click and the right-click menu:");
        let mut r = rig("menu");
        let (x, y) = r.locate("ROUTINE·station id  station-id · voiced");
        let outs = r.double(x, y);
        assert!(
            says(&r.ui, "air now: station-id"),
            "{:?}",
            r.ui.station.log_lines
        );
        println!("  -> {} outs, log: air now: station-id", outs.len());
        // Right-click the timed jingle: the menu.
        let entries = r.ui.station.schedule.entries.len();
        let (x, y) = r.locate("written by hand · text only");
        r.right(x + 4, y);
        let screen = r.draw();
        for item in [
            "air now",
            "preview (listen, not aired)",
            "regenerate text",
            "voice",
            "edit",
            "reschedule",
            "1 min earlier",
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
        let (x, y) = r.locate("NEWS  written by hand · text only");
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
        // Not voiced, planned at 17:55: the hotfix path. Its row moves to
        // now (one airing, not a second one later), it says it waits, and
        // the music goes on.
        let planned = |r: &Rig, title: &str| -> Vec<(u64, String)> {
            r.ui.station
                .schedule
                .entries
                .iter()
                .filter(|e| e.title == title)
                .map(|e| (e.n, e.said.clone()))
                .collect()
        };
        let before = planned(&r, "written by hand");
        assert_eq!(before.len(), 1, "{before:?}");
        let (x, y) = r.locate("♪  NEWS  written by hand");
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
        assert_eq!(
            planned(&r, "written by hand"),
            [(before[0].0, "now (when voiced)".to_string())],
            "its own entry moved to now: no second airing"
        );
        println!("  -> waiting for written by hand to be voiced (on the timeline now)");
        // Voiced, planned after this track: on air now, with the break-in
        // (the music ducks), and its planned airing goes.
        assert_eq!(planned(&r, "station-id").len(), 1);
        let (x, y) = r.locate("♪  ROUTINE·station id  station-id");
        assert!(r.click(x, y).is_empty(), "a single click only picks");
        let outs = r.double(x, y);
        assert!(says(&r.ui, "air now: station-id"));
        assert!(
            planned(&r, "station-id").is_empty(),
            "aired now, not again after this track"
        );
        assert!(
            outs.iter()
                .any(|o| matches!(o, Out::Log(v) if v["event"] == "air_now")),
            "{outs:?}"
        );
        println!("  -> air now: station-id ({} outs)", outs.len());
    }

    #[test]
    fn double_click_on_a_voiced_timed_jingle_airs_it_once() {
        println!("double-click on a voiced jingle planned at a time:");
        let mut r = rig("dbl-timed");
        let dirs = r.ui.studio.dirs.clone();
        let j =
            r.ui.studio
                .list
                .iter()
                .find(|j| j.title == "written by hand")
                .expect("the hand-written jingle")
                .clone();
        crate::jingles::tests::voice(&dirs, &j.id);
        r.ui.studio.refresh();
        let entries = |r: &Rig| {
            r.ui.station
                .schedule
                .entries
                .iter()
                .filter(|e| e.jingle == j.key)
                .count()
        };
        assert_eq!(entries(&r), 1, "planned at a time");
        let (x, y) = r.locate("♪  NEWS  written by hand · voiced");
        assert!(r.click(x, y).is_empty(), "a single click only picks");
        let outs = r.double(x, y);
        assert!(
            outs.iter()
                .any(|o| matches!(o, Out::Log(v) if v["event"] == "air_now")),
            "{outs:?}"
        );
        assert!(says(&r.ui, "air now: written by hand"));
        assert_eq!(entries(&r), 0, "aired now, not again at its time");
        println!("  -> air now: written by hand, its planned airing removed");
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
        // The worker is idle: it found nothing it will voice (these are
        // newer than its last look, or ones it skips), so no badge and
        // nothing shown as queued.
        voice_status(&r.home, None, 34.6, 0);
        let screen = r.draw();
        assert!(!screen.contains("🎙"), "idle worker: no badge\n{screen}");
        assert!(!screen.contains("queued #"), "{screen}");
        assert!(
            screen.contains("NEWS  written by hand · text only"),
            "{screen}"
        );
        println!("  idle worker -> no badge, nothing queued");
        // It voices the breaking one: voicing with the estimate.
        voice_status(&r.home, Some(&breaking), 34.6, 0);
        r.ui.studio.tick(&mut r.ui.station, Instant::now());
        let screen = r.draw();
        for want in [
            " 🎙 voicing 1 · 1 waiting ",
            "⠼ voicing 14 s (≈35 s)",
            "NEWS  written by hand · queued #1",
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
            "NEWS  written by hand · ⠼ voicing 14 s (≈35 s)",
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
            "NEWS  written by hand · voiced 0:02",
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
            screen.contains("NEWS  written by hand · voice failed: error: o"),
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
        let (x, y) = r.locate("NEWS  written by hand");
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
            crate::timefmt::clock(at),
            crate::timefmt::clock(d)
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
        println!("  -> scrub to {}", crate::timefmt::clock(at));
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
            r.sense();
            terminal.draw(|f| r.ui.draw(f)).unwrap();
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
            r.sense();
            terminal.draw(|f| r.ui.draw(f)).unwrap();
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
            r.sense();
            terminal.draw(|f| r.ui.draw(f)).unwrap();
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
        let (x, y) = r.locate("JINGLES (2/2)");
        r.wheel(x, y, false);
        assert_eq!(r.ui.studio.index(&r.ui.station), before.map(|i| i + 1));
        println!("  -> timeline +2, log 2 back, studio selection one down");
    }

    #[test]
    fn studio_buttons_and_the_dialogs() {
        println!("studio buttons, the write and schedule dialogs:");
        let mut r = rig("dialogs");
        let (x, y) = r.locate("[w my own]");
        r.click(x + 1, y);
        assert!(matches!(r.ui.studio.dialog, Some(Dialog::Write(_))));
        // A kind by click.
        let (x, y) = r.locate("  retro  ");
        r.click(x + 3, y);
        let Some(Dialog::Write(ed)) = &r.ui.studio.dialog else {
            panic!()
        };
        assert_eq!(ed.kind(), "retro");
        // Outside the dialog: cancel.
        r.click(2, 58);
        assert_eq!(r.ui.studio.dialog, None);
        println!("  -> write dialog: kind retro by click, closed by a click outside");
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
        let file = std::fs::read_to_string(r.home.join("config.toml")).unwrap();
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
        r.sense();
        terminal.draw(|f| r.ui.draw(f)).unwrap();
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

    /// tui-5, tui-3: a stray click outside the write dialog (or Esc) keeps
    /// the typed text as a draft that w brings back; a player that exits
    /// with the dialog open opens it again on the next start.
    #[test]
    fn a_draft_survives_a_stray_click_esc_and_a_restart() {
        let mut r = rig("draft");
        let typed = |r: &mut Rig, text: &str| {
            for c in text.chars() {
                r.ui.key(KeyCode::Char(c), KeyModifiers::NONE, None);
            }
        };
        let text = |r: &Rig| match &r.ui.studio.dialog {
            Some(Dialog::Write(ed)) => Some(ed.text.clone()),
            _ => None,
        };
        r.ui.key(KeyCode::Char('w'), KeyModifiers::NONE, None);
        typed(&mut r, "my precious draft");
        r.draw();
        r.click(5, 58);
        assert_eq!(text(&r), None, "the click closed the dialog");
        r.ui.key(KeyCode::Char('w'), KeyModifiers::NONE, None);
        assert_eq!(text(&r).as_deref(), Some("my precious draft"));
        typed(&mut r, "!");
        r.ui.key(KeyCode::Esc, KeyModifiers::NONE, None);
        assert_eq!(text(&r), None);
        r.ui.key(KeyCode::Char('w'), KeyModifiers::NONE, None);
        assert_eq!(text(&r).as_deref(), Some("my precious draft!"));
        // The player exits (a restart) with the dialog open.
        assert!(r.ui.studio.stash_draft(true));
        r.ui.studio.dialog = None;
        r.ui.studio.reopen_draft();
        assert_eq!(text(&r).as_deref(), Some("my precious draft!"));
        // An empty new dialog closed with Esc keeps nothing.
        r.ui.studio.dialog = None;
        let _ = std::fs::remove_file(r.home.join("state/player-draft.json"));
        r.ui.key(KeyCode::Char('w'), KeyModifiers::NONE, None);
        r.ui.key(KeyCode::Esc, KeyModifiers::NONE, None);
        assert!(!r.home.join("state/player-draft.json").exists());
    }

    /// tui-1, tui-2: a click on a row of a scrolled list selects that row
    /// and the list stays put; the schedule scrolls to keep its selection
    /// in view.
    #[test]
    fn scrolled_lists_stay_put_under_a_click_and_follow_the_selection() {
        let mut r = rig("scroll");
        let dirs = r.ui.studio.dirs.clone();
        let t0 = Utc::now();
        for i in 0..60 {
            let at = t0 + chrono::TimeDelta::seconds(i);
            crate::jingles::write_script(&dirs, "aside", &format!("number {i} on the air"), at)
                .unwrap();
        }
        for i in 0..20 {
            let at = t0 + chrono::TimeDelta::minutes(30 + i);
            r.ui.station.schedule.add(
                "lib:lib-station-id-B",
                &format!("t{i}"),
                "station_id",
                crate::schedule::When::At { at },
                "at",
                t0,
            );
        }
        r.ui.studio.refresh();
        r.ui.studio.focus = Focus::Studio;
        for _ in 0..70 {
            r.ui.key(KeyCode::Down, KeyModifiers::NONE, None);
        }
        r.draw();
        let first = |r: &Rig| {
            r.ui.hits
                .find_by(|t| matches!(t, Target::StudioRow(Sel::Jingle(_))))
                .unwrap()
        };
        let (rect, top_row) = first(&r);
        let Target::StudioRow(sel) = top_row.clone() else {
            unreachable!()
        };
        assert_ne!(Some(&sel), r.ui.studio.selected.as_ref(), "scrolled down");
        r.click(rect.x + 2, rect.y);
        assert_eq!(r.ui.studio.selected.as_ref(), Some(&sel), "the clicked row");
        assert_eq!(first(&r), (rect, top_row), "the list did not move");
        // The schedule: going up to its last entries keeps the selection shown.
        for _ in 0..200 {
            r.ui.key(KeyCode::Up, KeyModifiers::NONE, None);
        }
        r.ui.key(KeyCode::Down, KeyModifiers::NONE, None);
        let screen = r.draw();
        assert!(screen.contains("▸ "), "the selection is shown:\n{screen}");
        for _ in 0..20 {
            r.ui.key(KeyCode::Down, KeyModifiers::NONE, None);
        }
        let screen = r.draw();
        assert!(
            screen
                .lines()
                .any(|l| l.contains("▸ ") && l.contains("t19")),
            "the last entry, scrolled into view:\n{screen}"
        );
    }

    // ---- P3d: jingles managed in the timeline (fake writer and voice) ----

    fn fake(tool: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("demo/fake-bin")
            .join(format!("radio-{tool}"))
    }

    fn with_fakes(name: &str) -> Rig {
        let mut r = rig(name);
        r.ui.studio.jobs.bins.insert("writer", fake("writer"));
        r.ui.studio.jobs.bins.insert("voice", fake("voice"));
        r.ui.studio.repo = Some(r.home.clone());
        r
    }

    impl Rig {
        /// Ticks the studio until no job runs (writer, then voice).
        fn settle(&mut self) {
            let until = Instant::now() + Duration::from_secs(20);
            loop {
                self.ui.studio.tick(&mut self.ui.station, Instant::now());
                if !self.ui.studio.jobs.any_running() {
                    break;
                }
                assert!(Instant::now() < until, "the jobs did not finish");
                std::thread::sleep(Duration::from_millis(20));
            }
            self.ui.studio.refresh();
            self.draw();
        }

        fn press(&mut self, code: KeyCode) -> Vec<Out> {
            let outs = self.ui.key(code, KeyModifiers::NONE, None);
            if let Some(n) = self.ui.studio.take_note() {
                self.ui.station.say(n);
            }
            self.draw();
            outs
        }

        /// The plan row for schedule entry `n`.
        fn row_of(&self, n: u64) -> crate::timeline::Row {
            self.ui
                .plan()
                .rows
                .into_iter()
                .find(|r| r.entry == Some(n))
                .expect("planned")
        }

        /// Picks (▸) the timeline row of schedule entry `n`, as a click does.
        fn pick_entry(&mut self, n: u64) {
            let plan = self.ui.plan();
            let i = plan
                .rows
                .iter()
                .position(|r| r.entry == Some(n))
                .expect("planned");
            self.ui.studio.focus = Focus::Timeline;
            self.ui.pick_row(&plan, i);
        }

        fn entry_of(&self, key_prefix: &str) -> crate::schedule::Entry {
            self.ui
                .station
                .schedule
                .entries
                .iter()
                .find(|e| e.jingle.starts_with(key_prefix))
                .cloned()
                .unwrap_or_else(|| panic!("{key_prefix}: {:?}", self.ui.station.schedule.entries))
        }

        /// Picks the menu item containing `label` and runs it.
        fn menu_pick(&mut self, label: &str) -> Vec<Out> {
            let Some(Dialog::Menu(m)) = &mut self.ui.studio.dialog else {
                panic!("no menu: {:?}", self.ui.studio.dialog);
            };
            let i = m
                .items
                .iter()
                .position(|(l, _)| l.contains(label))
                .unwrap_or_else(|| panic!("{label} not in {:?}", m.items));
            m.choice = i;
            self.press(KeyCode::Enter)
        }
    }

    fn log_has(ui: &Ui, text: &str) -> bool {
        says(ui, text)
    }

    #[test]
    fn regenerate_replaces_the_text_and_resets_the_voice() {
        println!("regenerate (fake writer and voice):");
        let mut r = with_fakes("regen");
        let dirs = r.ui.studio.dirs.clone();
        // A routine intro the writer wrote, voiced and scheduled.
        let fx = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../contracts/fixtures/scripts/fx-006-routine-intro.script.json");
        let script = std::fs::read_to_string(fx)
            .unwrap()
            .replace("fx-006-routine-intro", "intro-1");
        std::fs::write(dirs.scripts.join("intro-1.script.json"), &script).unwrap();
        crate::jingles::tests::voice(&dirs, "intro-1");
        r.ui.studio.refresh();
        let old = r.ui.studio.find("script:intro-1").unwrap().clone();
        assert!(old.voiced() && old.text.starts_with("Good morning"));
        let now = Utc::now();
        r.ui.station.schedule.add(
            "script:intro-1",
            "intro",
            "routine",
            crate::schedule::in_minutes(3, now),
            "in 3 min",
            now,
        );
        let n = r.entry_of("script:intro-1").n;
        r.pick_entry(n);
        // It is voiced: the first R asks, the second writes it again.
        r.press(KeyCode::Char('R'));
        assert!(log_has(&r.ui, "press R again to write intro again"));
        assert!(r.ui.studio.find("script:intro-1").unwrap().voiced());
        r.press(KeyCode::Char('R'));
        let screen = r.draw();
        assert!(
            screen.contains("writing"),
            "the row says writing:\n{screen}"
        );
        println!("  R on the timeline row: {}", r.row_of(n).plain());
        r.settle();
        let new = r.ui.studio.find("script:intro-1").unwrap().clone();
        println!("  new text: {}", new.text);
        assert!(new.text.starts_with("(intro, "), "{}", new.text);
        assert!(!new.voiced(), "text only again");
        assert_eq!(new.info.badge(), "ROUTINE·intro");
        let row = r.row_of(n);
        assert!(row.plain().contains("text only"), "{}", row.plain());
        assert_eq!(r.ui.station.schedule.entries.len(), 3, "still scheduled");
        // The old script and voice are in state/replaced/<stamp>/.
        let replaced: Vec<PathBuf> = std::fs::read_dir(dirs.state.join("replaced"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(replaced.len(), 1);
        let kept: Vec<String> = std::fs::read_dir(&replaced[0])
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        println!("  state/replaced/: {kept:?}");
        for f in [
            "intro-1.script.json",
            "intro-1-seg.segment.json",
            "intro-1.m4a",
        ] {
            assert!(kept.contains(&f.to_string()), "{f} in {kept:?}");
        }
        assert!(
            !dirs.state.join("regen/intro-1").exists(),
            "the work dir is gone"
        );
        assert!(log_has(&r.ui, "regenerated intro-1: new text, text only"));
        // v voices it again.
        r.press(KeyCode::Char('v'));
        r.settle();
        assert!(r.ui.studio.find("script:intro-1").unwrap().voiced());
        assert!(
            r.row_of(n).plain().contains("voiced 0:02"),
            "{}",
            r.row_of(n).plain()
        );
        println!("  v: {}", r.row_of(n).plain());
        // Hand-written and library jingles are not regenerated.
        let hand = r.entry_of("script:hand-").n;
        r.pick_entry(hand);
        r.press(KeyCode::Char('R'));
        assert!(log_has(&r.ui, "was written by hand: e edits it"));
        let lib = r.entry_of("lib:").n;
        r.pick_entry(lib);
        r.press(KeyCode::Char('R'));
        r.press(KeyCode::Char('R'));
        assert!(log_has(
            &r.ui,
            "is in the library: it cannot be regenerated"
        ));
        println!("  hand-written and library: refused with a reason");
    }

    #[test]
    fn move_a_planned_jingle_by_keys() {
        println!("move ±1 / ±5 min and after this track:");
        let mut r = rig("move");
        let hand = r.entry_of("script:hand-");
        let crate::schedule::When::At { at: t0 } = hand.when else {
            panic!()
        };
        r.pick_entry(hand.n);
        let mins = |r: &Rig| match r.entry_of("script:hand-").when {
            crate::schedule::When::At { at } => (at - t0).num_seconds() as f64 / 60.,
            _ => f64::NAN,
        };
        for (key, want) in [(']', 1.), ('}', 6.), ('[', 5.), ('{', 0.)] {
            r.press(KeyCode::Char(key));
            let row = r.row_of(hand.n);
            println!(
                "  {key}: {} {}",
                row.time.unwrap().format("%H:%M"),
                row.plain()
            );
            assert!((mins(&r) - want).abs() < 0.02, "{key}: {} min", mins(&r));
            // The timeline re-planned: the row sits at the new time.
            let crate::schedule::When::At { at } = r.entry_of("script:hand-").when else {
                panic!()
            };
            assert_eq!(row.time.unwrap(), at.with_timezone(&chrono::Local));
        }
        // An "after this track" jingle moves around its planned time.
        let lib = r.entry_of("lib:");
        let planned = r.row_of(lib.n).time.unwrap();
        r.pick_entry(lib.n);
        r.press(KeyCode::Char(']'));
        let crate::schedule::When::At { at } = r.entry_of("lib:").when else {
            panic!("timed now")
        };
        let d = (at.with_timezone(&chrono::Local) - planned).num_seconds();
        assert!((59..=61).contains(&d), "{d}");
        println!(
            "  ] on the after-track jingle: at {}",
            at.with_timezone(&chrono::Local).format("%H:%M")
        );
        // t, then "after this track": back between the tracks, same entry
        // count.
        r.press(KeyCode::Char('t'));
        let Some(Dialog::Schedule(p)) = &mut r.ui.studio.dialog else {
            panic!()
        };
        p.choice = 0;
        r.press(KeyCode::Enter);
        assert_eq!(r.entry_of("lib:").when, crate::schedule::When::AfterTrack);
        assert_eq!(r.ui.station.schedule.entries.len(), 2);
        println!("  t + after this track: back after the track");
    }

    #[test]
    fn add_a_jingle_at_a_place_in_the_timeline() {
        println!("generate at a place in the timeline:");
        let mut r = with_fakes("add");
        let plan = r.ui.plan();
        let ep = plan
            .rows
            .iter()
            .position(|row| row.tone == crate::timeline::Tone::Episode)
            .unwrap();
        r.ui.pick_row(&plan, ep);
        r.press(KeyCode::Char('a'));
        let screen = r.draw();
        assert!(screen.contains("ADD A JINGLE after this track"), "{screen}");
        let Some(Dialog::Menu(m)) = &r.ui.studio.dialog else {
            panic!()
        };
        println!("  title: {}", m.title);
        assert!(
            m.title.contains(" before #"),
            "names the place: {}",
            m.title
        );
        for item in [
            "news (git news",
            "routine: time check",
            "retro: today",
            "reminder from the calendar",
            "write my own",
        ] {
            assert!(screen.contains(item), "{item}:\n{screen}");
        }
        r.menu_pick("routine: time check");
        // Writing: a placeholder row at that place.
        let plan = r.ui.plan();
        let row = plan
            .rows
            .iter()
            .find(|row| row.pending.is_some())
            .expect("placeholder");
        println!("  placeholder: {}", row.plain());
        assert!(
            row.plain().starts_with("ROUTINE·time check writing…"),
            "{}",
            row.plain()
        );
        assert_eq!(row.slot, Some(crate::schedule::When::AfterTrack));
        r.settle();
        let e = r.entry_of("script:time-check-");
        assert_eq!(e.when, crate::schedule::When::AfterTrack);
        let j = r.ui.studio.find(&e.jingle).unwrap().clone();
        assert!(j.voiced(), "voiced by the fake voice");
        println!("  landed: {}", r.row_of(e.n).plain());
        assert!(r.row_of(e.n).plain().contains("voiced 0:02"));
        assert!(log_has(&r.ui, "after this track (voicing…)"));
        // A timed place: the music after the hand-written jingle.
        let plan = r.ui.plan();
        let music = plan
            .rows
            .iter()
            .position(|row| row.tone == crate::timeline::Tone::Music)
            .unwrap();
        let Some(crate::schedule::When::At { at: want }) = plan.rows[music].slot.clone() else {
            panic!()
        };
        r.ui.pick_row(&plan, music);
        r.press(KeyCode::Char('a'));
        r.menu_pick("retro: this week");
        r.settle();
        let e = r.entry_of("script:retro-week-");
        assert_eq!(
            e.when,
            crate::schedule::When::At { at: want },
            "exactly there"
        );
        assert_eq!(r.row_of(e.n).badge.as_ref().unwrap().0, "RETRO·this week");
        println!(
            "  retro at {}: {}",
            want.with_timezone(&chrono::Local).format("%H:%M:%S"),
            r.row_of(e.n).plain()
        );
        // Write my own at a place: saved, voiced, scheduled there.
        let plan = r.ui.plan();
        let ep = plan
            .rows
            .iter()
            .position(|row| row.tone == crate::timeline::Tone::Episode)
            .unwrap();
        r.ui.pick_row(&plan, ep);
        r.press(KeyCode::Char('a'));
        r.menu_pick("write my own");
        assert!(matches!(&r.ui.studio.dialog, Some(Dialog::Write(ed)) if ed.slot.is_some()));
        for c in "¡Hola! Добрый вечер.".chars() {
            r.press(KeyCode::Char(c));
        }
        r.ui.key(KeyCode::Char('s'), KeyModifiers::CONTROL, None);
        r.settle();
        let e = r.entry_of("script:hand-2");
        let mine =
            r.ui.station
                .schedule
                .entries
                .iter()
                .filter(|e| e.when == crate::schedule::When::AfterTrack)
                .count();
        assert_eq!(
            mine, 3,
            "library + time check + mine after the track: {:?}",
            r.ui.station.log_lines
        );
        assert!(r.ui.studio.find(&e.jingle).is_some());
        println!(
            "  write my own: {}",
            r.row_of(r.ui.station.schedule.entries.last().unwrap().n)
                .plain()
        );
    }

    #[test]
    fn an_older_writer_says_command_not_available() {
        let mut r = with_fakes("old-writer");
        let old = r.home.join("old-writer");
        std::fs::write(
            &old,
            "#!/bin/sh\necho \"error: unrecognized subcommand '$1'\" >&2\nexit 2\n",
        )
        .unwrap();
        std::fs::set_permissions(&old, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        r.ui.studio.jobs.bins.insert("writer", old);
        r.press(KeyCode::Char('r'));
        r.menu_pick("today");
        r.settle();
        assert!(
            log_has(&r.ui, "writer: command not available (retro day)"),
            "{:?}",
            r.ui.station.log_lines
        );
        // At a place: the row says failed, and x removes it.
        r.press(KeyCode::Char('a'));
        r.menu_pick("routine: closing");
        r.settle();
        let plan = r.ui.plan();
        let i = plan
            .rows
            .iter()
            .position(|row| row.pending.is_some())
            .unwrap();
        println!("  failed placeholder: {}", plan.rows[i].plain());
        assert!(
            plan.rows[i]
                .plain()
                .contains("failed: writer: command not available (routine closing)")
        );
        r.ui.studio.focus = Focus::Timeline;
        r.ui.pick_row(&plan, i);
        // x asks first, the second x drops it.
        r.press(KeyCode::Char('x'));
        assert_eq!(r.ui.studio.pending.len(), 1, "the first x only asks");
        r.press(KeyCode::Char('x'));
        assert!(r.ui.studio.pending.is_empty());
    }

    /// The fake writer, slowed per command: `routine` sleeps `routine_s`,
    /// every other command `other_s` (FAKE_WRITER_SLEEP).
    fn slow_writer(r: &Rig, routine_s: &str, other_s: &str) -> PathBuf {
        let path = r.home.join("slow-writer");
        std::fs::write(
            &path,
            format!(
                "#!/bin/sh\ncase \"$1\" in routine) FAKE_WRITER_SLEEP={routine_s} ;; *) FAKE_WRITER_SLEEP={other_s} ;; esac\nexport FAKE_WRITER_SLEEP\nexec '{}' \"$@\"\n",
                fake("writer").display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        path
    }

    /// Starts "routine: time check" after this track and "retro: this
    /// week" before the episode after next. Returns that slot.
    fn two_writes_at_slots(r: &mut Rig) -> crate::schedule::When {
        r.ui.studio.focus = Focus::Timeline;
        let plan = r.ui.plan();
        let eps: Vec<usize> = plan
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.tone == crate::timeline::Tone::Episode)
            .map(|(i, _)| i)
            .collect();
        r.ui.pick_row(&plan, eps[0]);
        r.press(KeyCode::Char('a'));
        r.menu_pick("routine: time check");
        let plan = r.ui.plan();
        let later = plan
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.tone == crate::timeline::Tone::Episode)
            .map(|(i, _)| i)
            .nth(1)
            .unwrap();
        let slot = plan.rows[later].slot.clone().unwrap();
        assert!(matches!(slot, crate::schedule::When::BeforeEpisode { .. }));
        r.ui.pick_row(&plan, later);
        r.press(KeyCode::Char('a'));
        r.menu_pick("retro: this week");
        assert_eq!(r.ui.studio.pending.len(), 2, "{:?}", r.ui.station.log_lines);
        slot
    }

    #[test]
    fn a_pending_pick_survives_an_earlier_write_finishing() {
        let mut r = with_fakes("pending-pick");
        let slow = slow_writer(&r, "0.2", "3");
        r.ui.studio.jobs.bins.insert("writer", slow);
        let _ = two_writes_at_slots(&mut r);
        // Pick the second write's row (the retro, still writing).
        let plan = r.ui.plan();
        let retro = r.ui.studio.pending[1].id;
        let i = plan
            .rows
            .iter()
            .position(|row| row.pending == Some(retro))
            .unwrap();
        r.ui.pick_row(&plan, i);
        let picked = plan.rows[i].id.clone();
        // The time check finishes first: its row goes.
        let until = Instant::now() + Duration::from_secs(10);
        while r.ui.studio.pending.len() == 2 {
            assert!(Instant::now() < until, "the time check did not finish");
            r.ui.studio.tick(&mut r.ui.station, Instant::now());
            std::thread::sleep(Duration::from_millis(20));
        }
        r.draw();
        let plan = r.ui.plan();
        let at = r.ui.picked_index(&plan).expect("the pick is still there");
        println!(
            "  after the time check landed, ▸ {} = {}",
            picked,
            plan.rows[at].plain()
        );
        assert_eq!(plan.rows[at].pending, Some(retro), "still the retro's row");
        assert!(plan.rows[at].plain().contains("RETRO"));
        // x asks, x again drops the retro: never the landed time check.
        r.press(KeyCode::Char('x'));
        assert_eq!(r.ui.studio.pending.len(), 1);
        assert!(
            says(&r.ui, "press x again to drop retro week"),
            "{:?}",
            r.ui.station.log_lines
        );
        r.press(KeyCode::Char('x'));
        assert!(r.ui.studio.pending.is_empty());
        let e = r.entry_of("script:time-check-");
        assert_eq!(e.when, crate::schedule::When::AfterTrack);
        r.settle();
        assert!(
            !r.ui
                .station
                .schedule
                .entries
                .iter()
                .any(|e| e.jingle.starts_with("script:retro-week-")),
            "the dropped write is never scheduled"
        );
        let gen_dir = r.ui.studio.dirs.state.join("gen");
        let left: Vec<_> = std::fs::read_dir(&gen_dir)
            .map(|d| d.filter_map(|e| e.ok()).map(|e| e.path()).collect())
            .unwrap_or_default();
        assert!(left.is_empty(), "its dir is gone: {left:?}");
    }

    #[test]
    fn two_overlapping_writes_schedule_their_own_scripts() {
        let mut r = with_fakes("overlap");
        // Both write for 1 s; the studio looks only after both are done,
        // so both new scripts are there when it does.
        let slow = slow_writer(&r, "1", "1");
        r.ui.studio.jobs.bins.insert("writer", slow);
        let later = two_writes_at_slots(&mut r);
        std::thread::sleep(Duration::from_millis(2500));
        r.settle();
        let tc = r.entry_of("script:time-check-");
        let retro = r.entry_of("script:retro-week-");
        println!(
            "  time check: {:?}\n  retro week: {:?}",
            tc.when, retro.when
        );
        assert_eq!(tc.when, crate::schedule::When::AfterTrack);
        assert_eq!(retro.when, later);
        let written = |prefix: &str| {
            r.ui.station
                .schedule
                .entries
                .iter()
                .filter(|e| e.jingle.starts_with(prefix))
                .count()
        };
        assert_eq!(
            (written("script:time-check-"), written("script:retro-week-")),
            (1, 1),
            "each scheduled once: {:?}",
            r.ui.station.schedule.entries
        );
        // Both moved into scripts/; no write dir left behind.
        let gen_dir = r.ui.studio.dirs.state.join("gen");
        let left: Vec<_> = std::fs::read_dir(&gen_dir)
            .map(|d| d.filter_map(|e| e.ok()).map(|e| e.path()).collect())
            .unwrap_or_default();
        assert!(left.is_empty(), "{left:?}");
        assert!(
            r.ui.studio.find(&tc.jingle).is_some() && r.ui.studio.find(&retro.jingle).is_some()
        );
    }

    #[test]
    fn drag_a_jingle_to_another_row_and_the_plus_button() {
        println!("mouse: drag a planned jingle, [+]:");
        let mut r = rig("drag");
        let (x, y) = r.locate("♪  NEWS  written by hand");
        println!("  press   ({x:>3},{y:>2}) on {:?}", r.ui.hits.at(x, y));
        r.event(MouseEventKind::Down(MouseButton::Left), x, y);
        r.event(MouseEventKind::Drag(MouseButton::Left), x, y + 3);
        let (x2, y2) = r.locate("#77 Artist 77 (1:01:17)");
        println!("  release ({x2:>3},{y2:>2}) on {:?}", r.ui.hits.at(x2, y2));
        r.event(MouseEventKind::Up(MouseButton::Left), x2, y2);
        assert_eq!(
            r.entry_of("script:hand-").when,
            crate::schedule::When::AfterTrack
        );
        assert!(log_has(&r.ui, "moved written by hand after this track"));
        println!("  -> moved to after this track");
        // [+] on the next episode row: the add menu for its place.
        let (rect, t) = r.find(|t| matches!(t, Target::AddAt(_)));
        println!("  click   ({:>3},{:>2}) on {t:?}", rect.x, rect.y);
        r.click(rect.x + 1, rect.y);
        assert!(
            matches!(&r.ui.studio.dialog, Some(Dialog::Menu(m)) if m.title.starts_with("ADD A JINGLE")),
            "{:?}",
            r.ui.studio.dialog
        );
    }

    #[test]
    fn timeline_keys_act_on_the_picked_row_after_generating_at_a_slot() {
        println!("▸ row A, generate at another slot, then ] and x act on A:");
        let mut r = with_fakes("pick-sync");
        r.ui.studio.focus = Focus::Timeline;
        let a = r.entry_of("script:hand-");
        let crate::schedule::When::At { at: t0 } = a.when else {
            panic!()
        };
        let plan = r.ui.plan();
        let ia = plan
            .rows
            .iter()
            .position(|row| row.entry == Some(a.n))
            .unwrap();
        r.ui.pick_row(&plan, ia);
        println!("  ▸ {}", plan.rows[ia].plain());
        // [+] on another row (the mouse), not A's.
        r.draw();
        let (rect, t) = r.find(|t| matches!(t, Target::AddAt(i) if *i != ia));
        println!("  [+] {t:?}");
        r.click(rect.x + 1, rect.y);
        r.menu_pick("routine: time check");
        r.settle();
        let b = r.entry_of("script:time-check-");
        let b_when = b.when.clone();
        assert_eq!(
            r.ui.studio.selected,
            Some(Sel::Entry(b.n)),
            "the new jingle is selected in the studio"
        );
        assert_eq!(r.ui.studio.timeline_pick.as_ref().unwrap().entry, Some(a.n));
        // ] moves A (the ▸ row), not the new jingle.
        r.press(KeyCode::Char(']'));
        let crate::schedule::When::At { at } = r.entry_of("script:hand-").when else {
            panic!("A is still timed")
        };
        let d = (at - t0).num_seconds();
        assert!((59..=61).contains(&d), "A moved {d} s");
        assert_eq!(r.entry_of("script:time-check-").when, b_when, "B stays");
        println!(
            "  ]: A {} -> {}, the time check stays {:?}",
            t0.with_timezone(&chrono::Local).format("%H:%M:%S"),
            at.with_timezone(&chrono::Local).format("%H:%M:%S"),
            b_when
        );
        // x removes A, not the new jingle.
        r.press(KeyCode::Char('x'));
        let left: Vec<u64> = r.ui.station.schedule.entries.iter().map(|e| e.n).collect();
        assert!(!left.contains(&a.n), "A is unscheduled: {left:?}");
        assert!(left.contains(&b.n), "B stays: {left:?}");
        assert!(
            log_has(&r.ui, "unscheduled written by hand"),
            "{:?}",
            r.ui.station.log_lines
        );
        println!("  x: unscheduled written by hand; the time check stays");
        // ▸ on a music row: x and ] touch no jingle.
        let plan = r.ui.plan();
        let m = plan
            .rows
            .iter()
            .position(|row| row.tone == crate::timeline::Tone::Music && row.slot.is_some())
            .unwrap();
        r.ui.pick_row(&plan, m);
        let before = r.ui.station.schedule.entries.clone();
        r.press(KeyCode::Char(']'));
        r.press(KeyCode::Char('x'));
        assert_eq!(
            r.ui.station.schedule.entries, before,
            "a music row moves nothing"
        );
        println!("  ▸ on a music row: ] and x leave the schedule alone");
    }

    #[test]
    fn on_a_music_row_the_jingle_keys_refuse_and_touch_nothing() {
        println!("▸ on a music row (or no pick): R v o e x t [ ] refuse:");
        let mut r = with_fakes("music-row");
        let dirs = r.ui.studio.dirs.clone();
        // A voiced routine intro, scheduled: what R and x hit before.
        let fx = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../contracts/fixtures/scripts/fx-006-routine-intro.script.json");
        let script = std::fs::read_to_string(fx)
            .unwrap()
            .replace("fx-006-routine-intro", "intro-1");
        std::fs::write(dirs.scripts.join("intro-1.script.json"), &script).unwrap();
        crate::jingles::tests::voice(&dirs, "intro-1");
        r.ui.studio.refresh();
        let now = Utc::now();
        r.ui.station.schedule.add(
            "script:intro-1",
            "intro",
            "routine",
            crate::schedule::in_minutes(3, now),
            "in 3 min",
            now,
        );
        let files = |d: &Path| {
            let mut v: Vec<String> = std::fs::read_dir(d)
                .map(|rd| {
                    rd.map(|e| e.unwrap().file_name().to_string_lossy().to_string())
                        .collect()
                })
                .unwrap_or_default();
            v.sort();
            v
        };
        let snapshot = |r: &Rig| {
            (
                r.ui.station.schedule.entries.clone(),
                files(&dirs.scripts),
                files(&dirs.segments),
                dirs.state.join("replaced").exists(),
                r.ui.studio.list.len(),
            )
        };
        let before = snapshot(&r);
        r.ui.studio.focus = Focus::Timeline;
        let plan = r.ui.plan();
        let m = plan
            .rows
            .iter()
            .position(|row| row.tone == crate::timeline::Tone::Music)
            .expect("a music row");
        r.ui.pick_row(&plan, m);
        println!("  ▸ {}", plan.rows[m].plain());
        // The studio shows no ▸ of its own (not the first jingle).
        let screen = r.draw();
        let marks: Vec<&str> = screen.lines().filter(|l| l.contains('▸')).collect();
        assert_eq!(marks.len(), 1, "only the timeline's ▸: {marks:#?}");
        assert!(marks[0].contains("continues"), "{marks:?}");
        for picked in ["a music row", "no pick"] {
            if picked == "no pick" {
                r.ui.studio.timeline_pick = None;
            }
            for key in ['R', 'R', 'x', 'x', 'v', 'o', 'e', 't', ']', '{'] {
                r.ui.station.log_lines.clear();
                let outs = r.press(KeyCode::Char(key));
                r.settle();
                assert!(outs.is_empty(), "{picked}, {key}: {outs:?}");
                assert!(
                    r.ui.studio.dialog.is_none(),
                    "{picked}, {key}: {:?}",
                    r.ui.studio.dialog
                );
                assert!(
                    log_has(&r.ui, "pick a jingle in the timeline first"),
                    "{picked}, {key}: {:?}",
                    r.ui.station.log_lines
                );
                assert_eq!(snapshot(&r), before, "{picked}, {key} touched something");
            }
            println!(
                "  {picked}: R R x x v o e t ] {{ -> 'pick a jingle in the timeline first', nothing changed"
            );
        }
        // The studio pane with nothing chosen: R and x do not fall back to
        // the first jingle in the list either.
        r.ui.studio.focus = Focus::Studio;
        r.ui.studio.selected = None;
        for key in ['R', 'x', 'R', 'x'] {
            r.press(KeyCode::Char(key));
            r.settle();
            assert_eq!(snapshot(&r), before, "studio, {key}");
        }
        println!("  studio pane, nothing chosen: R x refuse too");
        // On the intro's own row: the first R asks, nothing moves yet.
        let n = r.entry_of("script:intro-1").n;
        r.pick_entry(n);
        r.press(KeyCode::Char('R'));
        assert!(log_has(&r.ui, "press R again to write intro again"));
        assert_eq!(snapshot(&r), before);
        println!("  ▸ on the voiced intro: R asks first (press R again ...)");
    }

    #[test]
    fn the_studio_marks_aired_jingles_and_filters_by_kind() {
        println!("aired marks, ×N, h and f:");
        let mut r = rig("aired");
        let dirs = r.ui.studio.dirs.clone();
        let lib = r.ui.studio.find("lib:lib-station-id-B").unwrap().clone();
        let seg = lib.ready.as_ref().unwrap().segment.clone();
        let t1 = Utc::now() - chrono::TimeDelta::minutes(30);
        let t2 = Utc::now() - chrono::TimeDelta::minutes(5);
        crate::segments::write_aired(&dirs.aired, &seg, t1, 2.9, true).unwrap();
        crate::segments::write_aired(&dirs.aired, &seg, t2, 1.2, false).unwrap();
        r.ui.studio.refresh();
        let screen = r.draw();
        let hhmm = t2.with_timezone(&chrono::Local).format("%H:%M").to_string();
        assert!(screen.contains(&format!("✓ aired {hhmm} ×2")), "{screen}");
        // The timeline: two past rows, dimmed, with how they aired.
        assert!(
            screen.contains("ROUTINE·station id “You're listening to Samurai…” · aired"),
            "{screen}"
        );
        // The left column cuts the row; the start is what matters.
        assert!(screen.contains("· skipped at"), "{screen}");
        println!("  ✓ aired {hhmm} ×2; timeline rows for both airings");
        // h hides aired jingles; f cycles the kind.
        r.ui.studio.focus = Focus::Studio;
        r.press(KeyCode::Char('h'));
        let keys: Vec<String> =
            r.ui.studio
                .visible()
                .iter()
                .map(|j| j.key.clone())
                .collect();
        assert!(
            !keys.contains(&"lib:lib-station-id-B".to_string()),
            "{keys:?}"
        );
        assert!(r.draw().contains("h aired hidden"));
        r.press(KeyCode::Char('h'));
        r.press(KeyCode::Char('f'));
        assert_eq!(r.ui.studio.kind_shown(), Some(crate::kind::Kind::Routine));
        let keys: Vec<String> =
            r.ui.studio
                .visible()
                .iter()
                .map(|j| j.key.clone())
                .collect();
        assert_eq!(keys, ["lib:lib-station-id-B"]);
        r.press(KeyCode::Char('f'));
        let keys: Vec<String> =
            r.ui.studio
                .visible()
                .iter()
                .map(|j| j.key.clone())
                .collect();
        assert_eq!(keys.len(), 1, "news: the hand-written one");
        assert!(r.draw().contains("f news"));
        for _ in 0..3 {
            r.press(KeyCode::Char('f'));
        }
        assert_eq!(r.ui.studio.kind_shown(), None, "all again");
        println!("  h hides aired; f: routine → news → breaking → retro → all");
        // A restart (a new studio on the same folders) shows them too.
        let again = crate::studio::Studio::new(
            dirs.clone(),
            crate::jobs::Jobs::new(r.home.join("logs"), dirs.scripts.clone()),
            None,
        );
        let plan = crate::studio_view::plan_at(
            &r.ui.station,
            &again,
            Instant::now(),
            chrono::Local::now(),
            1,
        );
        let past: Vec<String> = plan
            .rows
            .iter()
            .filter(|row| row.aired.is_some())
            .map(|row| row.plain())
            .collect();
        println!("  after a restart: {past:?}");
        assert_eq!(past.len(), 2);
        // Picking an aired row shows its full text in the studio.
        let i = plan
            .rows
            .iter()
            .position(|row| row.aired.is_some())
            .unwrap();
        let plan = r.ui.plan();
        r.ui.pick_row(&plan, i);
        assert!(r.ui.studio.aired_view.as_ref().unwrap().0.contains("aired"));
        assert!(r.draw().contains("· aired "));
    }

    #[test]
    fn kind_badges_render_wide_and_compact() {
        let mut r = rig("badges");
        let dirs = r.ui.studio.dirs.clone();
        let fx = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../contracts/fixtures/scripts");
        for f in [
            "fx-001-breaking",
            "fx-006-routine-intro",
            "fx-007-news",
            "fx-008-retro-day",
            "fx-009-reminder",
        ] {
            std::fs::copy(
                fx.join(format!("{f}.script.json")),
                dirs.scripts.join(format!("{f}.script.json")),
            )
            .unwrap();
        }
        r.ui.studio.refresh();
        let screen = r.draw();
        for b in [
            "BREAKING",
            "ROUTINE·intro",
            "NEWS",
            "RETRO·today",
            "REMINDER ",
            "ROUTINE·station id",
        ] {
            assert!(screen.contains(b), "{b}:\n{screen}");
        }
        for line in screen.lines() {
            assert_eq!(line.width(), 170, "{line}");
        }
        // The reminder shows its event.
        r.ui.studio
            .select(Sel::Jingle("script:fx-009-reminder".into()));
        assert!(r.draw().contains("event: Daily stand-up"));
        // Compact, with the studio overlay.
        r.ui.size = (100, 34);
        r.ui.studio.dialog = Some(Dialog::Overlay);
        let mut terminal = Terminal::new(TestBackend::new(100, 34)).unwrap();
        r.sense();
        terminal.draw(|f| r.ui.draw(f)).unwrap();
        let buf = terminal.backend().buffer().clone();
        let text: String = (0..34)
            .map(|y| {
                (0..100)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
                    + "\n"
            })
            .collect();
        for b in ["BREAKING", "ROUTINE·intro", "RETRO·today", "REMINDER"] {
            assert!(text.contains(b), "{b}:\n{text}");
        }
    }

    #[test]
    fn schedule_suggestions_per_kind() {
        use crate::studio::suggest;
        let r = rig("suggest");
        let mut j = r.ui.studio.find("lib:lib-station-id-B").unwrap().clone();
        let now = chrono::Local::now();
        assert_eq!(suggest(&j, now).0, 0, "station id: after this track");
        j.info = crate::kind::KindInfo::of("routine");
        j.info.routine = Some("closing".into());
        assert_eq!(suggest(&j, now), (2, 5, "17:30".into()));
        j.info = crate::kind::KindInfo::of("retro");
        assert_eq!(suggest(&j, now).2, crate::studio::RETRO_AT);
        j.info = crate::kind::KindInfo::of("breaking");
        assert_eq!(suggest(&j, now).0..suggest(&j, now).1 as usize, 1..1);
        j.info = crate::kind::KindInfo::of("routine");
        j.info.routine = Some("reminder".into());
        j.info.event = Some(crate::kind::EventInfo {
            starts_at: Some(Utc::now() + chrono::TimeDelta::minutes(30)),
            ..Default::default()
        });
        let (choice, _, clock) = suggest(&j, now);
        let want = (now + chrono::TimeDelta::minutes(25))
            .format("%H:%M")
            .to_string();
        assert_eq!((choice, clock), (2, want), "5 min before the event");
    }

    #[test]
    fn the_writer_tab_edits_the_repos_list() {
        println!("writer tab: repos list ([[writer.repos]]):");
        let mut r = rig("repos");
        // `~` is a temp home with two sansara clones (hermetic: the real
        // home is never read).
        for d in ["src/sansara", "src/sansara-2"] {
            std::fs::create_dir_all(r.home.join(d).join(".git")).unwrap();
        }
        crate::config::TEST_HOME.with(|h| *h.borrow_mut() = Some(r.home.clone()));
        let fixture = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../contracts/fixtures/config/config.toml"),
        )
        .unwrap();
        std::fs::write(r.home.join("config.toml"), &fixture).unwrap();
        // A writer that describes one setting (languages).
        let mut d =
            crate::settings::Descriptor::parse(&crate::settings::tests::voice_fixture()).unwrap();
        d.track = "writer".into();
        d.settings.truncate(1);
        d.settings[0].key = "languages".into();
        d.settings[0].label = "Team languages".into();
        d.settings[0].kind = crate::settings::Kind::Text;
        d.settings[0].min = None;
        d.settings[0].max = None;
        d.settings[0].unit = None;
        d.settings[0].default = serde_json::json!("ru,es");
        d.check().unwrap();
        r.ui.form.tabs[1] = crate::form::Tab::ready(d, &r.home.join("config.toml"), None);
        r.press(KeyCode::Char('s'));
        r.press(KeyCode::Tab);
        let screen = r.draw();
        for l in screen
            .lines()
            .filter(|l| l.contains("Repos") || l.contains("/s") || l.contains("add a repo"))
        {
            println!("  |{}", l.trim_end());
        }
        assert!(screen.contains("HealthSamurai/sansara"), "{screen}");
        assert!(screen.contains("~/src/sansara, ~/src/sansara-*"));
        assert!(screen.contains("2 git clones ✓"), "{screen}");
        assert!(screen.contains("[+] add a repo"));
        // Click [+], type, enter: a new entry at the end of the list.
        let (x, y) = r.locate("[+] add a repo");
        r.click(x, y);
        r.press(KeyCode::Enter);
        for c in "healthsamurai/aidbox: ~/src/aidbox".chars() {
            r.press(KeyCode::Char(c));
        }
        let screen = r.draw();
        assert!(
            screen.contains("healthsamurai/aidbox: ~/src/aidbox▏"),
            "{screen}"
        );
        r.press(KeyCode::Enter);
        let text = std::fs::read_to_string(r.home.join("config.toml")).unwrap();
        assert!(
            text.contains(
                "[[writer.repos]]\ngithub = \"healthsamurai/aidbox\"\npaths = [\"~/src/aidbox\"]"
            ),
            "{text}"
        );
        println!("  -> added healthsamurai/aidbox: ~/src/aidbox");
        // Edit the 2nd (atomic-ehr/codegen): give it a local clone.
        let (x, y) = r.locate("atomic-ehr/codegen");
        r.click(x, y);
        r.press(KeyCode::Enter);
        for c in ": ~/src/codegen".chars() {
            r.press(KeyCode::Char(c));
        }
        r.press(KeyCode::Enter);
        // Remove the 3rd (ryukzak/samurai-radio).
        let (x, y) = r.locate("ryukzak/samurai-radio");
        r.click(x, y);
        r.press(KeyCode::Char('x'));
        let text = std::fs::read_to_string(r.home.join("config.toml")).unwrap();
        let repos =
            crate::config::Repo::list(&crate::config::track_table(&text, "writer").unwrap());
        let got: Vec<String> = repos.iter().map(|r| r.text()).collect();
        println!("  -> {got:?}");
        assert_eq!(
            got,
            [
                "HealthSamurai/sansara: ~/src/sansara, ~/src/sansara-*",
                "atomic-ehr/codegen: ~/src/codegen",
                "healthsamurai/aidbox: ~/src/aidbox"
            ]
        );
        // Everything else in the file is as it was (comments included).
        assert!(text.contains("# every local clone; globs allowed"));
        assert!(text.contains("[writer.sources.blog]"));
        assert_eq!(
            crate::config::track_table(&text, "voice").unwrap(),
            crate::config::track_table(&fixture, "voice").unwrap()
        );
        // A bad name is refused and stays in the editor.
        let (x, y) = r.locate("[+] add a repo");
        r.click(x, y);
        r.press(KeyCode::Enter);
        for c in "not-a-repo".chars() {
            r.press(KeyCode::Char(c));
        }
        r.press(KeyCode::Enter);
        assert!(r.ui.form.editing.is_some());
        let screen = r.draw();
        assert!(screen.contains("is not owner/name"), "{screen}");
        println!("  -> \"not-a-repo\" refused: not owner/name");
    }

    #[test]
    fn an_outside_edit_of_config_toml_applies_live() {
        println!("config.toml edited outside (as the 1 s watch sees it):");
        let mut r = rig("reload");
        let path = r.home.join("config.toml");
        let mut warned = Default::default();
        std::fs::write(&path, "[player]\nhiss = 0.2 # quieter\nvolume_knob = 11\n").unwrap();
        r.ui.reload_config(&mut warned);
        assert_eq!(r.ui.station.settings.radio.hiss, 0.2);
        let log: Vec<String> =
            r.ui.station
                .log_lines
                .iter()
                .map(|(_, t)| t.clone())
                .collect();
        println!("  LOG: {log:?}");
        assert!(
            log.iter()
                .any(|l| l == "config.toml: unknown key [player] volume_knob (ignored)")
        );
        assert!(
            log.iter()
                .any(|l| l == "config.toml: reloaded, player settings applied")
        );
        // Warned once only.
        r.ui.reload_config(&mut warned);
        let n =
            r.ui.station
                .log_lines
                .iter()
                .filter(|(_, t)| t.contains("volume_knob"))
                .count();
        assert_eq!(n, 1);
        // Broken: the last good values stay; the settings screen says why.
        std::fs::write(&path, "[player]\nhiss = 0.9\nwow = [\n").unwrap();
        r.ui.reload_config(&mut warned);
        assert_eq!(r.ui.station.settings.radio.hiss, 0.2);
        r.press(KeyCode::Char('s'));
        let screen = r.draw();
        let line = screen
            .lines()
            .find(|l| l.contains("q quit"))
            .unwrap_or("")
            .trim();
        println!("  settings: {line}");
        assert!(
            line.contains("config.toml: not valid TOML: TOML parse error at line 3, column 8"),
            "{screen}"
        );
        std::fs::write(&path, "[player]\nhiss = 0.6\n").unwrap();
        r.ui.reload_config(&mut warned);
        assert_eq!(r.ui.station.settings.radio.hiss, 0.6);
        let screen = r.draw();
        let line = screen
            .lines()
            .find(|l| l.contains("q quit"))
            .unwrap_or("")
            .trim();
        println!("  settings: {line}");
        assert!(line.contains("· config.toml: reloaded "), "{screen}");
    }

    /// R0 safety net: the whole screen at 80 x 24 and 170 x 60, compared with
    /// tests/snapshots/ui-<w>x<h>.txt after the clock is masked (`HH:MM`
    /// digits, "N min ago"). `UPDATE_SNAPSHOTS=1 cargo test --lib snapshot`
    /// rewrites them; a refactor must leave them byte-identical.
    #[test]
    fn screen_snapshots_at_80x24_and_170x60() {
        for (w, h) in [(80u16, 24u16), (170, 60)] {
            let mut r = rig(&format!("snapshot-{w}"));
            r.ui.size = (w, h);
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            r.sense();
            terminal.draw(|f| r.ui.draw(f)).unwrap();
            let buf = terminal.backend().buffer().clone();
            let mut screen = String::new();
            for y in 0..h {
                let mut skip = 0;
                let mut line = String::new();
                for x in 0..w {
                    if skip > 0 {
                        skip -= 1;
                        continue;
                    }
                    let sym = buf[(x, y)].symbol();
                    skip = sym.width().saturating_sub(1);
                    line.push_str(sym);
                }
                screen.push_str(line.trim_end());
                screen.push('\n');
            }
            let screen = mask_clock(&screen);
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("tests/snapshots/ui-{w}x{h}.txt"));
            if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, &screen).unwrap();
            }
            let want = std::fs::read_to_string(&path).unwrap_or_else(|e| {
                panic!("{}: {e} (UPDATE_SNAPSHOTS=1 writes it)", path.display())
            });
            assert!(
                screen == want,
                "{w}x{h} screen differs from {}:\n{screen}",
                path.display()
            );
        }
    }

    /// Masks what depends on the wall clock: every digit of an `H:MM` or
    /// `HH:MM(:SS)` time and of a date-time stamp in an id becomes `#`.
    fn mask_clock(s: &str) -> String {
        let c: Vec<char> = s.chars().collect();
        let mut out = c.clone();
        let digit = |i: usize| c.get(i).is_some_and(|d| d.is_ascii_digit());
        for i in 0..c.len() {
            if c[i] == ':' && digit(i + 1) && digit(i + 2) && i > 0 && digit(i - 1) {
                let mut j = i;
                while j > 0 && digit(j - 1) && i - (j - 1) <= 2 {
                    j -= 1;
                    out[j] = '#';
                }
                out[i + 1] = '#';
                out[i + 2] = '#';
            }
        }
        // Ids stamped with the date and time: hand-20261218-205329.
        for (i, &ch) in c.iter().enumerate() {
            if ch == '-' && i >= 8 && (i - 8..i).all(digit) && (i + 1..i + 7).all(digit) {
                for k in (i - 8..i).chain(i + 1..i + 7) {
                    out[k] = '#';
                }
            }
        }
        out.into_iter().collect()
    }
}
