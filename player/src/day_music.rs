//! The day view's music DETAIL (the music row on now picked): the song on
//! air with a bar to click, the playlist (UP NEXT), then every episode of
//! the feed, newest first. ⏎ takes a cursor into the list: ↑/↓ move it,
//! ⏎ plays the song now, `a` adds it to the playlist, `d` takes it off,
//! esc leaves; `n` the next song, `[`/`]` a minute back / on.
//!
//! While a meeting holds the music (its silence), the pane says so and
//! offers only the playlist: ⏎ still opens the list, `a` / `d` change
//! the playlist for later, but nothing plays now (⏎ on a song, `n`,
//! `[`/`]` say the music waits for the meeting's end).

use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use crate::app::App;
use crate::mouse::{self, Target};
use crate::station::Station;
use crate::studio::Studio;
use crate::style::{BOLD, dim, fit};
use crate::timefmt::clock;

/// The meeting holds the music now: "paused for Sprint review until
/// 14:45". None: the music is the listener's (no silence, or Space gave
/// it back).
pub fn held_by_meeting(station: &Station) -> Option<String> {
    let s = station.silence().filter(|s| s.music_held)?;
    Some(format!(
        "paused for {} until {}",
        s.title,
        crate::slots::program::hm(s.ends_at)
    ))
}

/// One place in the song list.
#[derive(Clone, Debug, PartialEq)]
pub enum Song {
    /// A playlist entry: its URL and the episode (None: gone from the feed).
    Queued { url: String, index: Option<usize> },
    /// An episode of the feed (its index, newest first).
    Episode(usize),
}

impl Song {
    /// The episode it plays, if the feed has it.
    pub fn index(&self) -> Option<usize> {
        match self {
            Song::Queued { index, .. } => *index,
            Song::Episode(i) => Some(*i),
        }
    }
}

/// The list the cursor moves in: the playlist, then every episode.
pub fn songs(app: &App) -> Vec<Song> {
    let mut out: Vec<Song> = app
        .up_next
        .iter()
        .map(|u| Song::Queued {
            url: u.clone(),
            index: app.index_of(u),
        })
        .collect();
    if !app.single_url {
        out.extend((0..app.episodes.len()).map(Song::Episode));
    }
    out
}

fn label(app: &App, index: usize) -> String {
    let e = &app.episodes[index];
    let length = e
        .duration_seconds
        .map(|d| format!("  {}", clock(d as f64)))
        .unwrap_or_default();
    if e.number > 0 {
        format!("#{} {}{length}", e.number, e.title)
    } else {
        format!("{}{length}", e.title)
    }
}

/// Draws the pane's content in `inner` and its buttons on `area`'s top border.
pub fn draw(frame: &mut Frame, station: &Station, studio: &Studio, area: Rect, inner: Rect) {
    let app = &station.app;
    let width = inner.width as usize;
    let cursor = studio.music_cursor;
    let green = Style::default().fg(Color::Green);
    let mut lines: Vec<(Line<'static>, Option<Target>)> = vec![];
    let head = |t: &str| {
        Line::from(Span::styled(
            t.to_string(),
            Style::default().fg(Color::Green).add_modifier(BOLD),
        ))
    };
    let held = held_by_meeting(station);
    lines.push((
        head(match &held {
            Some(_) => "MUSIC · paused for the meeting",
            None => "MUSIC · on air now",
        }),
        None,
    ));
    lines.push((
        Line::from(Span::styled(
            fit(&app.now_playing(), width),
            Style::default().add_modifier(BOLD),
        )),
        None,
    ));
    // The bar: a click seeks there.
    let time = format!(
        "  {} / {}",
        clock(app.position),
        app.duration.map(clock).unwrap_or_else(|| "--:--".into())
    );
    let bar_w = width.saturating_sub(time.width()).min(60);
    let n = ((app.ratio() * bar_w as f64).round() as usize).min(bar_w.saturating_sub(1));
    lines.push((
        Line::from(vec![
            Span::styled(
                format!("{}●", "━".repeat(n)),
                Style::default().fg(Color::Red),
            ),
            Span::styled("─".repeat(bar_w.saturating_sub(n + 1)), dim()),
            Span::raw(time),
        ]),
        Some(Target::MusicBar {
            x: inner.x,
            width: bar_w as u16,
        }),
    ));
    let hint = match &held {
        Some(why) => format!("{why} · ⏎ on the meeting row ends it early"),
        None => "[ / ] a minute back / on · click the bar · n next song".into(),
    };
    lines.push((Line::from(Span::styled(fit(&hint, width), dim())), None));
    lines.push((Line::from(""), None));
    let list = songs(app);
    let queued = app.up_next.len();
    let row = |i: usize, text: String, style: Style| {
        let picked = cursor == Some(i);
        let mark = if picked { "▸ " } else { "  " };
        let style = if picked {
            style.fg(Color::Black).bg(Color::Yellow)
        } else {
            style
        };
        (
            Line::from(Span::styled(fit(&format!("{mark}{text}"), width), style)),
            Some(Target::MusicSong(i)),
        )
    };
    lines.push((head("UP NEXT (playlist)"), None));
    if queued == 0 {
        let then = app
            .upcoming(1)
            .first()
            .map(|&i| label(app, i))
            .unwrap_or_default();
        lines.push((
            Line::from(Span::styled(
                fit(
                    &format!("  empty: the feed's next plays, {then} · a adds a song"),
                    width,
                ),
                dim(),
            )),
            None,
        ));
    }
    let mut cursor_line = None;
    for (i, s) in list.iter().enumerate().take(queued) {
        if cursor == Some(i) {
            cursor_line = Some(lines.len());
        }
        let text = match s {
            Song::Queued {
                index: Some(ix), ..
            } => format!("{}. {}", i + 1, label(app, *ix)),
            Song::Queued { url, .. } => format!("{}. {url} (not in the feed)", i + 1),
            Song::Episode(ix) => label(app, *ix),
        };
        lines.push(row(i, text, Style::default()));
    }
    lines.push((Line::from(""), None));
    lines.push((
        head(&format!(
            "ALL EPISODES ({}, newest first)",
            app.episodes.len()
        )),
        None,
    ));
    for (i, s) in list.iter().enumerate().skip(queued) {
        let Some(ix) = s.index() else { continue };
        if cursor == Some(i) {
            cursor_line = Some(lines.len());
        }
        let mut text = label(app, ix);
        let mut style = Style::default();
        if ix == app.current {
            text.push_str("  ♪ on now");
            style = green;
        } else if app.up_next.contains(&app.episodes[ix].url) {
            text.push_str("  · in the playlist");
        }
        lines.push(row(i, text, style));
    }
    // The cursor stays in view; else the wheel's scroll.
    let height = inner.height as usize;
    let max = lines.len().saturating_sub(height);
    let mut top = (studio.detail_scroll as usize).min(max);
    if let Some(c) = cursor_line {
        if c < top {
            top = c;
        } else if c >= top + height {
            top = c + 1 - height;
        }
    }
    for (y, (line, target)) in lines.into_iter().skip(top).take(height).enumerate() {
        let rect = Rect {
            y: inner.y + y as u16,
            height: 1,
            ..inner
        };
        frame.render_widget(Paragraph::new(line), rect);
        if let Some(t) = target {
            let r = match t {
                Target::MusicBar { x, width } => Rect { x, width, ..rect },
                _ => rect,
            };
            mouse::add(r, t);
        }
    }
    let buttons: Vec<(&str, KeyCode, Color)> = if held.is_some() {
        if cursor.is_some() {
            vec![
                (" a add to playlist ", KeyCode::Char('a'), Color::Gray),
                (" d remove ", KeyCode::Char('d'), Color::Gray),
                (" esc back ", KeyCode::Esc, Color::Gray),
            ]
        } else {
            vec![(" ⏎ playlist for later ", KeyCode::Enter, Color::Gray)]
        }
    } else if cursor.is_some() {
        vec![
            (" ⏎ play now ", KeyCode::Enter, Color::Red),
            (" a add to playlist ", KeyCode::Char('a'), Color::Gray),
            (" d remove ", KeyCode::Char('d'), Color::Gray),
            (" n next song ", KeyCode::Char('n'), Color::Gray),
            (" esc back ", KeyCode::Esc, Color::Gray),
        ]
    } else {
        vec![
            (" ⏎ choose a song ", KeyCode::Enter, Color::Red),
            (" n next song ", KeyCode::Char('n'), Color::Gray),
            (" [ -1 min ", KeyCode::Char('['), Color::Gray),
            (" ] +1 min ", KeyCode::Char(']'), Color::Gray),
        ]
    };
    crate::day_view::border_buttons(frame, area, &buttons);
}
