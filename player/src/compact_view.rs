//! The compact screen (under [`crate::studio_view::WIDE_FROM`] columns):
//! what is on and how far along, the episode list, and the key help. The
//! rules live in [`crate::app`]; this module only draws them.

use std::time::Instant;

use chrono::{DateTime, Utc};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Cell, Paragraph, Row, Table};

use crate::app::{App, View};
use crate::mouse::{self, Pane, Target};
use crate::schedule::When;
use crate::station::Station;
use crate::style::{self, BOLD, dim, red, state_color};
use crate::timefmt::clock;

/// "23:10 / 1:04:07".
fn progress_text(app: &App) -> String {
    let total = app.duration.map(clock).unwrap_or_else(|| "--:--".into());
    format!("{} / {}", clock(app.position), total)
}

/// "next: weather after this track", "next: news at 14:30".
/// A timed entry due before this track ends comes first (as in the
/// timeline), else the first after-track entry.
pub fn next_text(station: &Station, now: DateTime<Utc>) -> Option<String> {
    if let Some(desk) = &station.slots {
        // The program clock: the next slot that may still air.
        let s = crate::slots::next_up(desk, now)?;
        let how = match s.state {
            crate::slots::SlotState::Ready
                if !crate::schedule_view::airs_by_itself(s, station.settings.air_mode) =>
            {
                "ready, waits for you".to_string()
            }
            st => st.word().to_string(),
        };
        return Some(format!(
            "next: {} {} {how}",
            crate::timefmt::hm(s.at.with_timezone(&chrono::Local)),
            s.badge()
        ));
    }
    let app = &station.app;
    let left = app.duration.unwrap_or(app.position).max(app.position) - app.position;
    let track_end = if station.between_tracks() {
        now
    } else {
        now + chrono::TimeDelta::milliseconds((left.max(0.) * 1000.) as i64)
    };
    let timed = station.schedule.timed().into_iter().next();
    let after = station.schedule.after_track().into_iter().next();
    let e = match (timed, after) {
        (Some(t), Some(a)) => match t.when {
            When::At { at } if at <= track_end => t,
            _ => a,
        },
        (t, a) => t.or(a)?,
    };
    Some(match e.when {
        When::AfterTrack => format!("next: {} after this track", e.title),
        When::BeforeEpisode { ref label, .. } => format!("next: {} before {label}", e.title),
        When::At { at } => format!("next: {} at {}", e.title, crate::timefmt::hm(at)),
    })
}

/// The list needs this many rows (with its border) to be worth showing
/// under now playing.
const MIN_LIST_ROWS: u16 = 5;

/// Draws the screen. Returns how many list rows were visible (0 when the
/// list is hidden), for paging.
pub fn draw(frame: &mut Frame, station: &mut Station, now: Instant) -> usize {
    draw_at(frame, station, now, Utc::now())
}

/// [`draw`] with the wall clock at `utc`.
pub fn draw_at(
    frame: &mut Frame,
    station: &mut Station,
    now: Instant,
    utc: DateTime<Utc>,
) -> usize {
    let outer = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(red());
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
        Span::styled("SAMURAI RADIO", red().add_modifier(BOLD)),
        Span::raw("  "),
        Span::styled(
            station.settings.air_mode.label(),
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(BOLD),
        ),
    ];
    let program = crate::schedule_view::compact_title(station, utc);
    if let Some(p) = &program {
        title.push(Span::styled(
            format!("  {p}"),
            Style::default().fg(Color::Magenta).add_modifier(BOLD),
        ));
    }
    if station.silence().is_none()
        && let Some(next) = next_text(station, utc)
    {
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
    let [kicker, position, headline, _, status, error, air] = Layout::vertical([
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
    crate::nowline::draw_position(frame, station, position);
    crate::nowline::draw_headline(frame, station, headline, now);
    frame.render_widget(
        Paragraph::new(mouse::hot_line(status, status_parts(app, now))),
        status,
    );
    frame.render_widget(Paragraph::new(air_line(station, now)), air);
    if let Some(e) = &app.last_error {
        frame.render_widget(
            Paragraph::new(Span::styled(format!("mpv: {e}"), red())),
            error,
        );
    }
}

/// "state: PLAYING   vol ▕███████░░░▏ 70   +30s" (the slider takes
/// clicks, drags and the wheel).
fn status_parts(app: &App, now: Instant) -> Vec<(Span<'static>, Option<Target>)> {
    let mut parts = vec![
        (Span::raw("state: "), None),
        (
            Span::styled(
                app.state.label(),
                Style::default()
                    .fg(state_color(&app.state))
                    .add_modifier(BOLD),
            ),
            None,
        ),
        (Span::raw("   "), None),
    ];
    parts.extend(mouse::volume_parts(app.volume, Style::default()));
    if let Some(note) = app.flash(now) {
        parts.push((Span::raw("  "), None));
        parts.push((
            Span::styled(
                note.to_string(),
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Yellow)
                    .add_modifier(BOLD),
            ),
            None,
        ));
    }
    parts
}

fn status_line(app: &App, now: Instant) -> Line<'static> {
    Line::from(
        status_parts(app, now)
            .into_iter()
            .map(|(s, _)| s)
            .collect::<Vec<_>>(),
    )
}

/// "ON AIR · breaking fx-001-breaking · radio effect", or what the
/// station waits for, or its latest note.
pub(crate) fn air_line(station: &Station, now: Instant) -> Line<'static> {
    if let Some(item) = station.on_air() {
        let mut spans = vec![
            Span::styled(" ON AIR ", style::on_air()),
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
            Span::styled("▶ ", red().add_modifier(BOLD)),
            Span::styled(app.now_playing(), Style::default().add_modifier(BOLD)),
            Span::raw(format!("   {}   ", progress_text(app))),
        ],
    );
    if let Some(item) = station.on_air() {
        line.spans.push(Span::raw("   "));
        line.spans.push(Span::styled(
            format!(" ON AIR {} ", item.id),
            style::on_air(),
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
    mouse::add(area, Target::Pane(Pane::Playlist));
    let rows_shown = inner.height as usize;
    let range = app.list.layout(rows_shown);
    for (y, i) in range.clone().enumerate() {
        mouse::add(
            Rect {
                y: inner.y + y as u16,
                height: 1,
                ..inner
            },
            Target::PlaylistRow(i),
        );
    }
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
    // Every key label is clickable.
    let bold = Style::default().add_modifier(BOLD);
    let key = |k: &'static str| mouse::key_parts(k, bold, mouse::code_of);
    let text = |t: &'static str| vec![(Span::raw(t), None)];
    let [first, second] =
        Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(area);
    let lines = vec![
        mouse::hot_line(
            first,
            [
                key("space"),
                text(" play/pause  "),
                key("←/→"),
                text(" -30s/+30s  "),
                key("n/b"),
                text(" next/prev  "),
                key("+/-"),
                text(" volume  "),
                key("j"),
                text(" studio"),
            ]
            .concat(),
        ),
        mouse::hot_line(
            second,
            [
                key("↑/↓"),
                text(" select "),
                key("enter"),
                text(" play it  "),
                key("l/p"),
                text(" list  "),
                key("s"),
                text(" settings  "),
                key("q"),
                text(" quit  "),
                vec![(Span::styled(app.source.clone(), dim()), None)],
            ]
            .concat(),
        ),
    ];
    frame.render_widget(Paragraph::new(lines), area);
}

/// The terminal height from which the list shows under now playing.
pub(crate) fn list_fits_from() -> u16 {
    // Borders 2, header 1, blank 1, now playing 7, help 2.
    13 + MIN_LIST_ROWS
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::app::Key;
    use crate::app::tests::episodes;
    use crate::mpv::Event;
    use crate::player_settings::PlayerSettings;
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
                "vol ▕███████░░░▏ 70",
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
}
