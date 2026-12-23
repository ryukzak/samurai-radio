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

mod click;
mod day_keys;

/// The day view's keys as plain text: the `?` panel's list, for `--help`.
pub fn keys_help() -> String {
    day_keys::help_text()
}
mod keys;
mod music;
mod programs;
mod slots;

/// Two clicks on the same thing within this long are a double-click.
pub const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// What a held left button drags.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    /// The day scrubber (time-shift).
    Day {
        x: u16,
        width: u16,
    },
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
    /// A mixer slider's cells.
    Mix {
        mix: crate::mouse::Mix,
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
    /// `H` on a locked slot waits for a second `H` (its text is the
    /// user's): the slot id.
    pub speaker_confirm: Option<String>,
    /// Hand-off targets already rewritten because their source did not
    /// air (docs/cast-design.md 6.3), so each is asked for once.
    pub retaken: std::collections::HashSet<String>,
    /// The breaking-news source panel (`W`), while it is open.
    pub breaking_src: Option<crate::breaking_src::Picker>,
    /// The `?` list of keys is up.
    pub help: bool,
    /// Slots the station started preparing by itself (each once), and when it last looked.
    prepared: std::collections::HashSet<String>,
    prepare_seen: Option<Instant>,
    /// When the breaking chip was last read from the writer.
    chip_read: Option<Instant>,
    /// The breaking-news chip being asked of the writer (a thread).
    chip_rx: Option<std::sync::mpsc::Receiver<Option<String>>>,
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
            speaker_confirm: None,
            retaken: std::collections::HashSet::new(),
            breaking_src: None,
            help: false,
            prepared: Default::default(),
            prepare_seen: None,
            chip_read: None,
            chip_rx: None,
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
        self.station.read_voice_log();
        // Where breaking news comes from: asked of the writer every 30 s.
        if self.station.slots_on()
            && self
                .chip_read
                .is_none_or(|t| t.elapsed() > Duration::from_secs(30))
        {
            self.chip_read = Some(Instant::now());
            // Off the UI thread: the writer may take a while to answer.
            let (tx, rx) = std::sync::mpsc::channel();
            let home = home.to_path_buf();
            std::thread::spawn(move || {
                let _ = tx.send(
                    crate::breaking_src::focus_json(&home)
                        .ok()
                        .map(|v| crate::breaking_src::chip(&v)),
                );
            });
            self.chip_rx = Some(rx);
        }
        if let Some(chip) = self.chip_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.studio.breaking_chip = chip;
            self.chip_rx = None;
        }
    }

    /// The spool root (config, state).
    /// Time-shift: hear the day again from `at` (now or later: live).
    pub fn replay_to(&mut self, at: chrono::DateTime<chrono::Utc>) -> Vec<Out> {
        let utc = self.clock.utc();
        let now = Instant::now();
        if at >= utc - chrono::TimeDelta::seconds(crate::replay::LIVE_SECONDS) {
            return self.go_live();
        }
        let at = at.max(crate::day_bar::bar_start(&self.station, utc));
        let mut outs = vec![];
        match &mut self.station.replay {
            Some(r) => {
                let by = at - r.position(now);
                r.shift(by, now);
            }
            None => {
                self.station.replay = Some(crate::replay::Replay::new(&self.station, at, now, utc));
                outs.extend(self.station.volumes_out(now));
            }
        }
        let behind = crate::timefmt::minutes_text((utc - at).num_seconds() as f64);
        self.station.say(format!(
            "time-shift: from {} ({behind} behind live) · ←/→ a minute back / on · l live",
            at.with_timezone(&chrono::Local).format("%H:%M:%S")
        ));
        outs.extend(self.replay_tick());
        outs
    }

    /// Back to live: the replay stops, the station is heard again.
    pub fn go_live(&mut self) -> Vec<Out> {
        if self.station.replay.take().is_none() {
            return vec![];
        }
        self.station.say("live again");
        let mut outs = vec![
            Out::Replay(crate::replay::ROut::MusicStop),
            Out::Replay(crate::replay::ROut::JingleStop),
            Out::Replay(crate::replay::ROut::Close),
        ];
        outs.extend(self.station.volumes_out(Instant::now()));
        outs
    }

    pub fn clock_utc(&self) -> chrono::DateTime<chrono::Utc> {
        self.clock.utc()
    }

    /// The listener's place in the day (live: now).
    pub fn listening_at(&self) -> chrono::DateTime<chrono::Utc> {
        match &self.station.replay {
            Some(r) => r.position(Instant::now()),
            None => self.clock.utc(),
        }
    }

    /// Runs the replay on (every loop turn).
    pub fn replay_tick(&mut self) -> Vec<Out> {
        let now = Instant::now();
        let utc = self.clock.utc();
        if self
            .station
            .replay
            .as_ref()
            .is_some_and(|r| r.caught_up(now, utc))
        {
            return self.go_live();
        }
        // Past the moment the plan was read: read the log again (what aired
        // since); with nothing more to hear, live (no endless silence).
        if self
            .station
            .replay
            .as_ref()
            .is_some_and(|r| r.past_plan(now))
            && let Some(mut r) = self.station.replay.take()
        {
            r.replan(&self.station, utc);
            let still = r.nothing_ahead(now);
            self.station.replay = Some(r);
            if still {
                return self.go_live();
            }
        }
        let (music, jingle, duck) = self.station.replay_levels();
        let graph = crate::station::jingle_graph(
            Some(self.station.settings.radio.graph()),
            self.station.settings.jingle_gain_db,
        );
        let Some(r) = &mut self.station.replay else {
            return vec![];
        };
        let outs = r.tick(now, music, duck, jingle, &graph);
        if let Some(note) = r.note.take() {
            self.station.say(note);
        }
        outs.into_iter().map(Out::Replay).collect()
    }

    fn home(&self) -> std::path::PathBuf {
        self.station
            .dirs
            .state
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(crate::home::radio_home)
    }

    /// W: opens (or closes) the breaking-news source panel.
    pub fn toggle_breaking_src(&mut self) -> Vec<Out> {
        if self.breaking_src.take().is_some() {
            return vec![];
        }
        let repos = self
            .form
            .config("writer")
            .map(|c| crate::config::Repo::list(&c.table))
            .unwrap_or_default();
        self.breaking_src = Some(crate::breaking_src::Picker::open(&repos, &self.home()));
        vec![]
    }

    /// The panel's keys.
    pub fn breaking_src_key(&mut self, code: KeyCode) -> Vec<Out> {
        let home = self.home();
        let Some(p) = self.breaking_src.as_mut() else {
            return vec![];
        };
        match code {
            KeyCode::Up => p.up(),
            KeyCode::Down => p.down(),
            KeyCode::Left => p.longer(-1),
            KeyCode::Right => p.longer(1),
            KeyCode::Enter => match p.apply(&home) {
                Ok(line) => {
                    self.studio.breaking_chip = p.info.as_ref().map(crate::breaking_src::chip);
                    self.station.say(line);
                    self.breaking_src = None;
                }
                Err(e) => {
                    p.error = Some(e.clone());
                    self.station.say(format!("breaking news source: {e}"));
                }
            },
            KeyCode::Esc | KeyCode::Char('W') | KeyCode::Char('q') => self.breaking_src = None,
            _ => {}
        }
        vec![]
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
        if let Some(p) = &self.breaking_src {
            let r = if wide {
                let x = crate::studio_view::LEFT_COLUMNS;
                ratatui::layout::Rect {
                    x,
                    y: 5,
                    width: area.width.saturating_sub(x),
                    height: area.height.saturating_sub(6),
                }
            } else {
                crate::studio_view::centered(area, area.width, area.height)
            };
            crate::breaking_src::draw(f, p, r);
        }
        if self.help && wide {
            let x = crate::studio_view::LEFT_COLUMNS;
            let r = ratatui::layout::Rect {
                x,
                y: 5,
                width: area.width.saturating_sub(x),
                height: area.height.saturating_sub(6),
            };
            day_keys::draw_help(f, r);
        }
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
        // The cast ([station]) is read again for names on screen.
        if let Some(desk) = self.station.slots.as_mut()
            && let Some(path) = desk.config_path.clone()
        {
            desk.cast = crate::cast::Cast::load(&path);
        }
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
    /// Sets a mixer level (0–100) and saves it in config.toml [player].
    pub fn set_mix(&mut self, mix: crate::mouse::Mix, value: u32) -> Vec<Out> {
        let v = f64::from(value.min(100));
        let out = self.form.set_setting(
            "player",
            mix.key(),
            crate::settings::SettingValue::Number(v),
        );
        self.form_out(out)
    }

    /// A mixer level now, 0–100.
    pub fn mix_level(&self, mix: crate::mouse::Mix) -> u32 {
        let l = match mix {
            crate::mouse::Mix::Music => self.station.settings.music_level,
            crate::mouse::Mix::Jingle => self.station.settings.jingle_level,
        };
        (l * 100.).round() as u32
    }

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
}

#[cfg(test)]
mod cast_tests;
#[cfg(test)]
mod music_tests;
#[cfg(test)]
mod placeholder_tests;
#[cfg(test)]
mod program_start_tests;
#[cfg(test)]
mod program_tests;
#[cfg(test)]
mod screenshots;
#[cfg(test)]
mod slot_tests;
#[cfg(test)]
mod station_panel_tests;
#[cfg(test)]
mod tests;
