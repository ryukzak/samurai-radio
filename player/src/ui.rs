//! The terminal UI's state and input, without a terminal or an mpv: the
//! station, the studio and the settings form, the keys, and the mouse.
//! [`crate::event_loop::run`] draws it on the real terminal and runs the outs on
//! mpv; tests draw it on a test buffer and inject keys and mouse events.

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use chrono::Utc;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

use crate::app::{Key, View};
use crate::clock::{Clock, SystemClock};
use crate::compact_view::draw_at;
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
    /// The wall clock (pinned in tests, see [`Ui::with_clock`]).
    clock: Arc<dyn Clock>,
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
            clock: Arc::new(SystemClock),
        }
    }

    /// The same UI reading the time from `clock`.
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    pub fn wide(&self) -> bool {
        self.size.0 >= WIDE_FROM
    }

    /// Reads the status files under `home` (once per tick, before
    /// [`Ui::draw`]). The voice worker is read by [`Studio::tick`].
    pub fn sense(&mut self, home: &Path) {
        self.status = Status::read(home, self.clock.utc());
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
            local: self.clock.local(),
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
            let shown = draw_at(f, station, Instant::now(), self.clock.utc());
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
            self.clock.local(),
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
            When::AfterTrack | When::BeforeEpisode { .. } => {
                planned.unwrap_or_else(|| self.clock.utc())
            }
        };
        let at = (base + chrono::TimeDelta::minutes(minutes))
            .max(self.clock.utc() + chrono::TimeDelta::seconds(5));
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
                if let Handled::Act(a) = self.studio.picker_key(code, self.clock.utc()) {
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
mod tests;
