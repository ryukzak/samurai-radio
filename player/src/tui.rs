//! The terminal UI: what is on and how far along, the episode list, and
//! the keys. The rules live in [`crate::app`]; this module draws them and
//! runs mpv's commands.

use std::path::Path;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::Utc;
use ratatui::Frame;
use ratatui::crossterm::event::{self, Event as TermEvent, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Cell, Gauge, Paragraph, Row, Table};

pub use crate::app::{App, State};
use crate::app::{Key, View};
use crate::deck::{Deck, Events, PreviewResult, spawn_preview};
use crate::form::{Form, FormKey, FormOut};
use crate::player_settings::{self, PlayerSettings};
use crate::settings::FileWatch;
use crate::settings_view;
use crate::station::{Out, Station};
use crate::studio::{Dialog, Handled, Studio};
use crate::studio_view::{View as WideView, WIDE_FROM, draw_dialogs, draw_wide};

/// How often the resume point is saved while playing.
pub const SAVE_EVERY: Duration = Duration::from_secs(10);

fn state_color(state: &State) -> Color {
    match state {
        State::Loading | State::Buffering => Color::Yellow,
        State::Playing => Color::Green,
        State::Paused => Color::Cyan,
        State::Ended => Color::Gray,
        State::Error(_) => Color::Red,
    }
}

/// "1:04:07" / "4:05".
pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.).floor() as u64;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// "23:10 / 1:04:07".
fn progress_text(app: &App) -> String {
    let total = app.duration.map(clock).unwrap_or_else(|| "--:--".into());
    format!("{} / {}", clock(app.position), total)
}

/// The key a terminal key press means, if any.
pub fn key_of(code: KeyCode, modifiers: KeyModifiers) -> Option<Key> {
    Some(match code {
        KeyCode::Char('c') if modifiers.contains(KeyModifiers::CONTROL) => Key::Quit,
        KeyCode::Char('q') | KeyCode::Char('Q') => Key::Quit,
        KeyCode::Char(' ') => Key::PlayPause,
        KeyCode::Right => Key::Forward,
        KeyCode::Left => Key::Back,
        KeyCode::Char('n') => Key::Next,
        KeyCode::Char('b') => Key::Previous,
        KeyCode::Char('+') | KeyCode::Char('=') => Key::VolumeUp,
        KeyCode::Char('-') | KeyCode::Char('_') => Key::VolumeDown,
        KeyCode::Char('l') | KeyCode::Tab | KeyCode::BackTab => Key::ToggleList,
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        KeyCode::Enter => Key::Enter,
        KeyCode::Char('c') => Key::Current,
        _ => return None,
    })
}

const BOLD: Modifier = Modifier::BOLD;

fn dim() -> Style {
    Style::default().fg(Color::DarkGray)
}

/// The list needs this many rows (with its border) to be worth showing
/// under now playing.
const MIN_LIST_ROWS: u16 = 5;

/// Draws the screen. Returns how many list rows were visible (0 when the
/// list is hidden), for paging.
pub fn draw(frame: &mut Frame, station: &mut Station, now: Instant) -> usize {
    let outer = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(Color::Red));
    let area = outer.inner(frame.area());
    frame.render_widget(outer, frame.area());

    let [header, body, help] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(2),
    ])
    .horizontal_margin(2)
    .areas(area);

    let mut title = vec![
        Span::styled(
            "SAMURAI RADIO",
            Style::default().fg(Color::Red).add_modifier(BOLD),
        ),
        Span::raw("  "),
        Span::styled(
            station.settings.air_mode.label(),
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(BOLD),
        ),
    ];
    if let Some(next) = crate::studio_view::next_text(station) {
        title.push(Span::styled(
            format!("  {next}"),
            Style::default().fg(Color::Yellow),
        ));
    }
    frame.render_widget(
        Paragraph::new(Line::from(title)).alignment(Alignment::Center),
        header,
    );
    draw_help(frame, &station.app, help);

    let list_area = match station.app.view {
        View::NowPlaying => {
            let [_, now_area, list_area] = Layout::vertical([
                Constraint::Length(1),
                Constraint::Length(7),
                Constraint::Min(0),
            ])
            .areas(body);
            draw_now_playing(frame, station, now_area, now);
            (list_area.height >= MIN_LIST_ROWS && !station.app.single_url).then_some(list_area)
        }
        View::List => {
            let [_, line, list_area] = Layout::vertical([
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Min(0),
            ])
            .areas(body);
            frame.render_widget(Paragraph::new(now_line(station, now)), line);
            Some(list_area)
        }
    };
    match list_area {
        Some(area) => draw_list(frame, &mut station.app, area),
        None => 0,
    }
}

fn draw_now_playing(frame: &mut Frame, station: &Station, area: Rect, now: Instant) {
    let app = &station.app;
    let [kicker, title, _, bar, status, error, air] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);
    let mut top = vec![Span::styled("NOW PLAYING · music for programming", dim())];
    if !app.single_url {
        top.push(Span::styled(format!("   {}", app.place_text()), dim()));
    }
    frame.render_widget(Paragraph::new(Line::from(top)), kicker);
    frame.render_widget(
        Paragraph::new(Span::styled(
            app.now_playing(),
            Style::default().add_modifier(BOLD),
        )),
        title,
    );
    frame.render_widget(
        Gauge::default()
            .gauge_style(Style::default().fg(Color::Red).bg(Color::Black))
            .ratio(app.ratio())
            .label(progress_text(app)),
        bar,
    );
    frame.render_widget(Paragraph::new(status_line(app, now)), status);
    frame.render_widget(Paragraph::new(air_line(station, now)), air);
    if let Some(e) = &app.last_error {
        frame.render_widget(
            Paragraph::new(Span::styled(
                format!("mpv: {e}"),
                Style::default().fg(Color::Red),
            )),
            error,
        );
    }
}

/// "state: PLAYING   vol 70   +30s".
fn status_line(app: &App, now: Instant) -> Line<'static> {
    let mut spans = vec![
        Span::raw("state: "),
        Span::styled(
            app.state.label(),
            Style::default()
                .fg(state_color(&app.state))
                .add_modifier(BOLD),
        ),
        Span::raw(format!("   vol {}", app.volume)),
    ];
    if let Some(note) = app.flash(now) {
        spans.push(Span::raw("   "));
        spans.push(Span::styled(
            note.to_string(),
            Style::default()
                .fg(Color::Black)
                .bg(Color::Yellow)
                .add_modifier(BOLD),
        ));
    }
    Line::from(spans)
}

/// "ON AIR · breaking fx-001-breaking · radio effect", or what the
/// station waits for, or its latest note.
pub(crate) fn air_line(station: &Station, now: Instant) -> Line<'static> {
    if let Some(item) = station.on_air() {
        let mut spans = vec![
            Span::styled(
                " ON AIR ",
                Style::default()
                    .fg(Color::White)
                    .bg(Color::Red)
                    .add_modifier(BOLD),
            ),
            Span::raw(format!(" {} · {}", item.kind, item.id)),
        ];
        if item.effect {
            spans.push(Span::styled(" · 1930s radio effect", dim()));
        }
        spans.push(Span::styled(
            format!(" · music at {:.0} %", station.settings.duck_level * 100.),
            dim(),
        ));
        return Line::from(spans);
    }
    let text = station
        .note(now)
        .map(str::to_string)
        .or_else(|| station.hold.clone().map(|h| format!("jingles: {h}")));
    Line::from(Span::styled(text.unwrap_or_default(), dim()))
}

/// One line about what is on (the list view and the settings screen).
pub fn now_line(station: &Station, now: Instant) -> Line<'static> {
    let app = &station.app;
    let mut line = status_line(app, now);
    line.spans.splice(
        0..0,
        [
            Span::styled("▶ ", Style::default().fg(Color::Red).add_modifier(BOLD)),
            Span::styled(app.now_playing(), Style::default().add_modifier(BOLD)),
            Span::raw(format!("   {}   ", progress_text(app))),
        ],
    );
    if let Some(item) = station.on_air() {
        line.spans.push(Span::raw("   "));
        line.spans.push(Span::styled(
            format!(" ON AIR {} ", item.id),
            Style::default()
                .fg(Color::White)
                .bg(Color::Red)
                .add_modifier(BOLD),
        ));
    }
    line
}

pub(crate) fn draw_list(frame: &mut Frame, app: &mut App, area: Rect) -> usize {
    let block = Block::default()
        .borders(Borders::TOP)
        .border_style(dim())
        .title(Span::styled(
            format!(" EPISODES · newest first · playing {} ", app.place_text()),
            dim(),
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let rows_shown = inner.height as usize;
    let range = app.list.layout(rows_shown);
    let progress = progress_text(app);
    let rows: Vec<Row> = range
        .map(|i| {
            let episode = &app.episodes[i];
            let is_current = i == app.current;
            let length = episode
                .duration_seconds
                .map(|d| clock(d as f64))
                .unwrap_or_default();
            let (marker, right) = if is_current {
                ("▶", format!("now {progress}"))
            } else {
                (" ", length)
            };
            let mut style = Style::default();
            if is_current {
                style = style.fg(Color::Red).add_modifier(BOLD);
            }
            if i == app.list.selected {
                style = style.add_modifier(Modifier::REVERSED);
            }
            Row::new(vec![
                Cell::from(marker),
                Cell::from(
                    Line::from(format!("{:>2}", episode.number)).alignment(Alignment::Right),
                ),
                Cell::from(episode.title.clone()),
                Cell::from(Line::from(right).alignment(Alignment::Right)),
            ])
            .style(style)
        })
        .collect();
    let table = Table::new(
        rows,
        [
            Constraint::Length(1),
            Constraint::Length(3),
            Constraint::Fill(1),
            Constraint::Length(22),
        ],
    )
    .column_spacing(1);
    frame.render_widget(table, inner);
    rows_shown
}

fn draw_help(frame: &mut Frame, app: &App, area: Rect) {
    let key = |k: &'static str| Span::styled(k, Style::default().add_modifier(BOLD));
    let lines = vec![
        Line::from(vec![
            key("space"),
            Span::raw(" play/pause  "),
            key("←/→"),
            Span::raw(" -30s/+30s  "),
            key("n/b"),
            Span::raw(" next/prev  "),
            key("+/-"),
            Span::raw(" volume  "),
            key("j"),
            Span::raw(" studio"),
        ]),
        Line::from(vec![
            key("↑/↓ home/end"),
            Span::raw(" select  "),
            key("enter"),
            Span::raw(" play it  "),
            key("l/p"),
            Span::raw(" list  "),
            key("s"),
            Span::raw(" settings  "),
            key("q"),
            Span::raw(" quit   "),
            Span::styled(app.source.clone(), dim()),
        ]),
    ];
    frame.render_widget(Paragraph::new(lines), area);
}

fn save(station: &Station, deck: &Deck, state_path: Option<&Path>) {
    if let (Some(path), Some(saved)) = (state_path, station.app.snapshot(deck.music.time_pos())) {
        // Losing a resume point is not worth stopping the music for.
        let _ = crate::state::save(path, &saved);
    }
}

/// The settings form's key for a terminal key, while the form is up.
pub fn form_key_of(code: KeyCode, editing: bool) -> Option<FormKey> {
    if editing {
        return Some(match code {
            KeyCode::Char(c) => FormKey::Char(c),
            KeyCode::Backspace => FormKey::Backspace,
            KeyCode::Enter => FormKey::Enter,
            KeyCode::Esc => FormKey::Cancel,
            _ => return None,
        });
    }
    Some(match code {
        KeyCode::Up | KeyCode::Char('k') => FormKey::Up,
        KeyCode::Down | KeyCode::Char('j') => FormKey::Down,
        KeyCode::Left | KeyCode::Char('h') => FormKey::Left,
        KeyCode::Right | KeyCode::Char('l') => FormKey::Right,
        KeyCode::Enter => FormKey::Enter,
        KeyCode::Tab => FormKey::NextTab,
        KeyCode::BackTab => FormKey::PrevTab,
        KeyCode::Char('r') => FormKey::Reset,
        KeyCode::Char('v') => FormKey::Preview,
        _ => return None,
    })
}

/// How often the player's config file is checked for outside changes.
const WATCH_EVERY: Duration = Duration::from_secs(1);

/// The repo `g` reads: the News repo setting, else the start folder's
/// git top level.
pub fn news_repo(settings: &PlayerSettings) -> Option<std::path::PathBuf> {
    if settings.news_repo.is_empty() {
        crate::home::git_toplevel()
    } else {
        Some(std::path::PathBuf::from(&settings.news_repo))
    }
}

/// Runs the UI until q, starting the current episode at `start` seconds.
/// Saves the resume point to `state_path` every [`SAVE_EVERY`] and on the
/// way out. `ratatui::init` puts the terminal back on panic; the terminal
/// is also restored on every return path here.
pub fn run(
    deck: &Deck,
    events: &Events,
    mut station: Station,
    mut form: Form,
    start: f64,
    state_path: Option<&Path>,
) -> Result<()> {
    let mut logs = vec![];
    let run_all = |outs: Vec<Out>, logs: &mut Vec<serde_json::Value>| -> Result<bool> {
        for out in &outs {
            if !deck.run(out, logs)? {
                return Ok(false);
            }
        }
        Ok(true)
    };
    run_all(station.start(start, Instant::now()), &mut logs)?;
    let (preview_tx, preview_rx) = channel::<PreviewResult>();
    let player_toml = crate::settings::config_path("player");
    let mut watch = FileWatch::new(&player_toml);
    let mut last_watch = Instant::now();
    let mut studio = Studio::default_dirs(news_repo(&station.settings));
    let home = crate::home::radio_home();
    let mut terminal = ratatui::init();
    let mut last_save = Instant::now();
    let mut page = 10;
    let result = (|| -> Result<()> {
        loop {
            let now = Instant::now();
            while let Ok(event) = events.music.try_recv() {
                let outs = station.music_event(&event);
                run_all(outs, &mut logs)?;
            }
            while let Ok(event) = events.segment.try_recv() {
                let outs = station.segment_event(&event, Instant::now());
                run_all(outs, &mut logs)?;
            }
            while let Ok((track, result)) = preview_rx.try_recv() {
                let outs = match result {
                    Ok(path) => station.preview(&track, path, false, Instant::now()),
                    Err(why) => {
                        form.say_now(format!("preview failed: {why}"));
                        vec![]
                    }
                };
                run_all(outs, &mut logs)?;
            }
            if last_watch.elapsed() >= WATCH_EVERY {
                last_watch = Instant::now();
                if watch.changed(&player_toml) {
                    form.reload("player");
                    let outs = station.set_settings(PlayerSettings::load(), Instant::now());
                    run_all(outs, &mut logs)?;
                    studio.repo = news_repo(&station.settings);
                }
            }
            studio.tick(&mut station, Instant::now());
            if let Some(note) = studio.take_note() {
                station.say(note);
            }
            run_all(station.tick(Instant::now(), Utc::now()), &mut logs)?;
            // The deck's verdicts on filter changes: shown as a note.
            for log in logs.drain(..) {
                if log["mpv"].as_str().is_some_and(|v| v != "success") {
                    form.say_now(format!("mpv refused a filter change: {}", log["mpv"]));
                }
            }
            if last_save.elapsed() >= SAVE_EVERY {
                save(&station, deck, state_path);
                last_save = Instant::now();
            }
            let wide = terminal.size()?.width >= WIDE_FROM;
            terminal.draw(|f| {
                let view = WideView {
                    form: &form,
                    now: Instant::now(),
                    local: chrono::Local::now(),
                    home: &home,
                };
                let shown = if wide {
                    draw_wide(f, &mut station, &studio, &view)
                } else if studio.dialog == Some(Dialog::Settings) {
                    settings_view::draw(f, &form, &station, Instant::now());
                    0
                } else {
                    let shown = draw(f, &mut station, Instant::now());
                    let dialog = draw_dialogs(f, &mut station, &studio, &view);
                    if studio.dialog == Some(Dialog::Playlist) {
                        dialog
                    } else {
                        shown
                    }
                };
                if shown > 0 {
                    page = shown.saturating_sub(1).max(1);
                }
            })?;
            let wait = if station.busy(now) || studio.jobs.any_running() {
                RAMP_TICK
            } else {
                IDLE_TICK
            };
            if !event::poll(wait)? {
                continue;
            }
            let TermEvent::Key(press) = event::read()? else {
                continue;
            };
            if press.kind != KeyEventKind::Press {
                continue;
            }
            let ctrl_c =
                press.code == KeyCode::Char('c') && press.modifiers.contains(KeyModifiers::CONTROL);
            let mut action = None;
            match studio.dialog.clone() {
                _ if ctrl_c => {}
                Some(Dialog::Settings) => {
                    if let Some(k) = form_key_of(press.code, form.editing.is_some()) {
                        match form.key(k) {
                            FormOut::Nothing => {}
                            FormOut::Changed { track, .. } => {
                                if track == "player"
                                    && let Some(config) = form.config("player")
                                {
                                    let new = PlayerSettings::from_config(
                                        &player_settings::descriptor(),
                                        config,
                                    );
                                    let outs = station.set_settings(new, Instant::now());
                                    run_all(outs, &mut logs)?;
                                    studio.repo = news_repo(&station.settings);
                                    watch.changed(&player_toml); // our own write
                                }
                            }
                            FormOut::Preview { track, argv } => {
                                form.say_now(format!("rendering a {track} preview..."));
                                spawn_preview(track, argv, preview_tx.clone());
                            }
                            FormOut::PreviewEffect => {
                                match crate::segments::latest_effect_audio(&station.spool.segments) {
                                    Some(audio) => {
                                        let outs =
                                            station.preview("player", audio, true, Instant::now());
                                        run_all(outs, &mut logs)?;
                                    }
                                    None => form.say_now(
                                        "no am_1930s segment in segments/ to preview the radio sound with",
                                    ),
                                }
                            }
                        }
                        continue;
                    }
                    if form.editing.is_some() {
                        continue;
                    }
                    if matches!(press.code, KeyCode::Esc | KeyCode::Char('s')) {
                        studio.dialog = None;
                        continue;
                    }
                }
                Some(Dialog::Write(_)) => {
                    if let Handled::Act(a) = studio.editor_key(press.code, press.modifiers) {
                        action = Some(a);
                    } else {
                        continue;
                    }
                }
                Some(Dialog::Schedule(_)) => {
                    if let Handled::Act(a) = studio.picker_key(press.code, Utc::now()) {
                        action = Some(a);
                    } else {
                        continue;
                    }
                }
                Some(Dialog::Playlist) => {
                    if matches!(press.code, KeyCode::Esc | KeyCode::Char('p')) {
                        studio.dialog = None;
                        continue;
                    }
                    if press.code == KeyCode::Enter {
                        let outs =
                            station.key(Key::Enter, deck.music.time_pos(), page, Instant::now());
                        studio.dialog = None;
                        run_all(outs, &mut logs)?;
                        continue;
                    }
                }
                Some(Dialog::Overlay) | None => {
                    if press.code == KeyCode::Char('s') {
                        form.rediscover_missing();
                        studio.dialog = Some(Dialog::Settings);
                        continue;
                    }
                    match studio.key(press.code, &station, wide) {
                        Handled::Yes => continue,
                        Handled::Act(a) => action = Some(a),
                        Handled::No => {}
                    }
                }
            }
            if let Some(a) = action {
                let (outs, _) = studio.act(a, &mut station, Instant::now(), Utc::now());
                run_all(outs, &mut logs)?;
                continue;
            }
            let Some(key) = key_of(press.code, press.modifiers) else {
                continue;
            };
            let in_dialog = studio.dialog.is_some();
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
                Key::Up
                    | Key::Down
                    | Key::PageUp
                    | Key::PageDown
                    | Key::Home
                    | Key::End
                    | Key::Current
            );
            if in_dialog && !music_key && !(studio.dialog == Some(Dialog::Playlist) && list_key) {
                continue;
            }
            if wide && !in_dialog && (list_key || key == Key::Enter || key == Key::ToggleList) {
                // On the wide screen the episode list lives in the playlist dialog.
                if key == Key::ToggleList {
                    studio.dialog = Some(Dialog::Playlist);
                }
                continue;
            }
            // The list keys open the list when it does not fit under now
            // playing.
            if !wide
                && matches!(key, Key::Up | Key::Down | Key::Home | Key::End | Key::Enter)
                && station.app.view == View::NowPlaying
                && !station.app.single_url
                && terminal.size()?.height < list_fits_from()
            {
                station.app.view = View::List;
                continue;
            }
            let outs = station.key(key, deck.music.time_pos(), page, Instant::now());
            if !run_all(outs, &mut logs)? {
                return Ok(());
            }
        }
    })();
    save(&station, deck, state_path);
    let _ = run_all(station.shutdown(Instant::now()), &mut logs);
    ratatui::restore();
    result
}

/// Poll timeouts: fast while a volume ramp runs, else a few times a second.
const RAMP_TICK: Duration = Duration::from_millis(30);
const IDLE_TICK: Duration = Duration::from_millis(200);

/// The terminal height from which the list shows under now playing.
fn list_fits_from() -> u16 {
    // Borders 2, header 1, blank 1, now playing 7, help 2.
    13 + MIN_LIST_ROWS
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::app::tests::episodes;
    use crate::mpv::Event;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    pub(crate) fn app() -> App {
        let mut a = App::new(episodes(80), 2, "feed: fetched now".into(), 70);
        a.start(0.);
        a.apply(&Event::Playing);
        a.apply(&Event::Duration(3847.2));
        a.apply(&Event::Position(1390.));
        a
    }

    pub(crate) fn station_of(app: App) -> Station {
        let spool = crate::station::Spool {
            segments: "/nonexistent/segments".into(),
            aired: "/nonexistent/aired".into(),
        };
        Station::new(app, PlayerSettings::default(), spool, Instant::now())
    }

    fn screen(app: &mut App, w: u16, h: u16) -> String {
        let mut station = station_of(app.clone());
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        terminal
            .draw(|f| {
                draw(f, &mut station, Instant::now());
            })
            .unwrap();
        *app = station.app;
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect::<Vec<_>>()
            .chunks(w as usize)
            .map(|row| row.concat() + "\n")
            .collect()
    }

    fn assert_shows(screen: &str, expected: &[&str]) {
        for e in expected {
            assert!(screen.contains(e), "missing {e:?} in\n{screen}");
        }
    }

    #[test]
    fn clocks() {
        assert_eq!(clock(0.), "0:00");
        assert_eq!(clock(65.9), "1:05");
        assert_eq!(clock(3847.), "1:04:07");
        assert_eq!(clock(-3.), "0:00");
    }

    #[test]
    fn now_playing_with_the_list_under_it() {
        let mut a = app();
        let s = screen(&mut a, 80, 30);
        assert_shows(
            &s,
            &[
                "SAMURAI RADIO",
                "Episode 78: Artist 78",
                "#78 · 3rd newest of 80",
                "23:10 / 1:04:07",
                "state: PLAYING",
                "vol 70",
                "EPISODES · newest first · playing #78 · 3rd newest of 80",
                "s settings",
                "▶  78 Artist 78",
                "now 23:10 / 1:04:07",
                "80 Artist 80",
                "1:01:20",
                "space play/pause",
                "←/→ -30s/+30s",
                "n/b next/prev",
                "j studio",
                "MANUAL",
                "+/- volume",
                "enter play it",
                "l/p list",
                "q quit",
                "feed: fetched now",
            ],
        );
    }

    #[test]
    fn a_seek_flashes() {
        let mut a = app();
        a.key(Key::Forward, Some(1390.), 10);
        assert_shows(&screen(&mut a, 80, 30), &["+30s", "23:40 / 1:04:07"]);
    }

    #[test]
    fn the_list_view_scrolls_to_the_selection_and_keeps_the_marker() {
        let mut a = app();
        a.key(Key::ToggleList, None, 10);
        a.key(Key::End, None, 10);
        let s = screen(&mut a, 80, 20);
        assert_shows(
            &s,
            &["▶ Episode 78: Artist 78", "23:10 / 1:04:07", "  1 Artist 1"],
        );
        assert!(
            !s.contains("now 23:10"),
            "the current row scrolled away:\n{s}"
        );
        a.key(Key::Current, None, 10);
        let s = screen(&mut a, 80, 20);
        assert_shows(&s, &["▶  78 Artist 78", "now 23:10 / 1:04:07"]);
    }

    #[test]
    fn a_short_terminal_hides_the_list_under_now_playing() {
        let mut a = app();
        let s = screen(&mut a, 80, 16);
        assert_shows(&s, &["Episode 78: Artist 78", "23:10 / 1:04:07", "q quit"]);
        assert!(!s.contains("EPISODES"), "{s}");
        assert!(screen(&mut a, 80, list_fits_from()).contains("EPISODES"));
        assert!(!screen(&mut a, 80, list_fits_from() - 1).contains("EPISODES"));
    }

    #[test]
    fn keys() {
        let none = KeyModifiers::NONE;
        assert_eq!(key_of(KeyCode::Right, none), Some(Key::Forward));
        assert_eq!(key_of(KeyCode::Left, none), Some(Key::Back));
        assert_eq!(key_of(KeyCode::Char('='), none), Some(Key::VolumeUp));
        assert_eq!(key_of(KeyCode::Char('+'), none), Some(Key::VolumeUp));
        assert_eq!(key_of(KeyCode::Char('-'), none), Some(Key::VolumeDown));
        assert_eq!(key_of(KeyCode::Tab, none), Some(Key::ToggleList));
        assert_eq!(key_of(KeyCode::Char('l'), none), Some(Key::ToggleList));
        assert_eq!(
            key_of(KeyCode::Char('c'), KeyModifiers::CONTROL),
            Some(Key::Quit)
        );
        assert_eq!(key_of(KeyCode::Char('c'), none), Some(Key::Current));
        assert_eq!(key_of(KeyCode::Char('x'), none), None);
        assert_eq!(key_of(KeyCode::Char('b'), none), Some(Key::Previous));
        assert_eq!(key_of(KeyCode::Esc, none), None, "esc no longer quits");
        assert_eq!(key_of(KeyCode::Char('j'), none), None, "j is the studio");
    }
}
