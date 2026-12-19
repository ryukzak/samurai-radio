//! The wide screen (from 120 columns; drawn for 170 × 60): a full-width
//! header (no position bar: that is NOW's, [`crate::nowline`]), NOW and the TIMELINE on the left, the JINGLE STUDIO, STATION
//! and LOG on the right, a key bar at the bottom. Settings, write,
//! schedule and the playlist open as centered dialogs. Below 120 columns
//! the compact screen ([`crate::tui::draw`]) is used, with the studio as
//! an overlay on `j`.
//!
//! Widths are display widths (`unicode-width`), so Cyrillic, accents and
//! ¡ ¿ line up and wrap.

use std::path::Path;
use std::time::Instant;

use chrono::{DateTime, Local, Utc};
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::State;
use crate::form::Form;
use crate::jingles::{Jingle, Origin};
use crate::kind::Kind;
use crate::mouse::{self, Pane, Target, hot_line, key_parts};
use crate::schedule::When;
use crate::station::Station;
use crate::studio::{Dialog, Field, Focus, Menu, Sel, Studio};
use crate::timeline::{self, Plan, Tone};

/// From this many columns the wide screen is drawn.
pub const WIDE_FROM: u16 = 120;
/// The left column's width on the wide screen.
pub const LEFT_COLUMNS: u16 = 72;

const BOLD: Modifier = Modifier::BOLD;

fn dim() -> Style {
    Style::default().fg(Color::DarkGray)
}

fn red() -> Style {
    Style::default().fg(Color::Red)
}

/// `s` cut to `width` display columns (with "…") and padded to it.
pub fn fit(s: &str, width: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    let total = s.width();
    for c in s.chars() {
        let w = c.width().unwrap_or(0);
        if total > width && used + w + 1 > width {
            out.push('…');
            used += 1;
            break;
        }
        if used + w > width {
            break;
        }
        out.push(c);
        used += w;
    }
    out.push_str(&" ".repeat(width.saturating_sub(used)));
    out
}

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

fn spinner(now: Instant, since: Instant) -> &'static str {
    let tick = now.saturating_duration_since(since).as_millis() / 100;
    SPINNER[tick as usize % SPINNER.len()]
}

fn panel(title: &str, focused: bool) -> Block<'static> {
    let style = if focused {
        Style::default().fg(Color::Yellow)
    } else {
        dim()
    };
    Block::default()
        .borders(Borders::ALL)
        .border_type(if focused {
            BorderType::Thick
        } else {
            BorderType::Rounded
        })
        .border_style(style)
        .title(Span::styled(
            format!(" {title} "),
            Style::default()
                .fg(if focused { Color::Yellow } else { Color::Red })
                .add_modifier(BOLD),
        ))
}

/// A centered rectangle, at most `w` × `h`.
pub fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    }
}

/// A kind's colour: routine blue, news cyan, breaking red, retro magenta,
/// a reminder green, other grey.
pub fn kind_color(kind: Kind, badge: &str) -> Color {
    match kind {
        Kind::Routine if badge.starts_with("REMINDER") => Color::Green,
        Kind::Routine => Color::Blue,
        Kind::News => Color::Cyan,
        Kind::Breaking => Color::Red,
        Kind::Retro => Color::Magenta,
        Kind::Other => Color::Gray,
    }
}

/// A kind badge as a span: " NEWS " on its colour.
pub fn badge_span(badge: &str, kind: Kind) -> Span<'static> {
    Span::styled(
        format!(" {badge} "),
        Style::default()
            .fg(Color::Black)
            .bg(kind_color(kind, badge))
            .add_modifier(BOLD),
    )
}

/// "next: weather after this track", "next: news at 14:30".
/// A timed entry due before this track ends comes first (as in the
/// timeline), else the first after-track entry.
pub fn next_text(station: &Station) -> Option<String> {
    let app = &station.app;
    let left = app.duration.unwrap_or(app.position).max(app.position) - app.position;
    let track_end = if station.between_tracks() {
        Utc::now()
    } else {
        Utc::now() + chrono::TimeDelta::milliseconds((left.max(0.) * 1000.) as i64)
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
        When::At { at } => format!(
            "next: {} at {}",
            e.title,
            at.with_timezone(&Local).format("%H:%M")
        ),
    })
}

/// Everything the wide screen needs besides the station and studio.
pub struct View<'a> {
    pub form: &'a Form,
    pub now: Instant,
    pub local: DateTime<Local>,
    pub home: &'a Path,
}

/// Plans the timeline for the screen.
pub fn plan_of(station: &Station, studio: &Studio, view: &View) -> Plan {
    plan_at(station, studio, view.now, view.local, 3)
}

/// Plans the timeline at a moment, `ahead` episodes after this one.
pub fn plan_at(
    station: &Station,
    studio: &Studio,
    now: Instant,
    local: DateTime<Local>,
    ahead: usize,
) -> Plan {
    let progress = studio.progress(now);
    let pending = studio.pending_rows(now);
    let mut plan = timeline::plan(&timeline::Input {
        now: local,
        history: &station.history,
        aired: &studio.aired,
        app: &station.app,
        on_air: station.on_air(),
        between: station.between_tracks(),
        schedule: &station.schedule,
        jingles: &studio.list,
        progress: &progress,
        pending: &pending,
        episodes_ahead: ahead,
        age_hours: station.settings.jingle_age_relative_hours,
    });
    timeline::add_placeholders(&mut plan, &station.asap.placeholders);
    plan
}

/// The wide screen. Returns the playlist dialog's visible rows (0 when it
/// is closed), for paging.
pub fn draw_wide(frame: &mut Frame, station: &mut Station, studio: &Studio, view: &View) -> usize {
    let [header, body, keys] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    mouse::add(header, Target::Pane(Pane::Header));
    let badge = studio.voice_queue(view.now).badge();
    draw_header(frame, station, view, badge, header);
    let [left, right] =
        Layout::horizontal([Constraint::Length(LEFT_COLUMNS), Constraint::Min(0)]).areas(body);
    // Left: NOW, TIMELINE, then STATION and LOG; right: the JINGLE STUDIO.
    let [now_area, timeline_area, station_area, log_area] = Layout::vertical([
        Constraint::Length(8),
        Constraint::Min(10),
        Constraint::Length(
            5 + u16::from(update_line(view.home, view.local.with_timezone(&Utc)).is_some()),
        ),
        Constraint::Length(10),
    ])
    .areas(left);
    let studio_area = right;
    let plan = plan_of(station, studio, view);
    mouse::add(now_area, Target::Pane(Pane::Now));
    mouse::add(timeline_area, Target::Pane(Pane::Timeline));
    draw_now(frame, station, &plan, view, now_area);
    draw_timeline(frame, &plan, studio, timeline_area);
    mouse::add(studio_area, Target::Pane(Pane::Studio));
    mouse::add(station_area, Target::Pane(Pane::Station));
    mouse::add(log_area, Target::Pane(Pane::Log));
    draw_studio(
        frame,
        station,
        studio,
        view.now,
        studio_area,
        studio.focus == Focus::Studio,
    );
    draw_station(frame, station, studio, view, station_area);
    draw_log(frame, station, studio, log_area);
    draw_keys(frame, keys);
    draw_dialogs(frame, station, studio, view)
}

/// The dialogs over either screen. Returns the playlist's visible rows.
pub fn draw_dialogs(
    frame: &mut Frame,
    station: &mut Station,
    studio: &Studio,
    view: &View,
) -> usize {
    let area = frame.area();
    if studio.dialog.is_some() {
        // Outside the dialog: a click closes it.
        mouse::add(area, Target::Cancel);
    }
    match &studio.dialog {
        Some(Dialog::Settings) => {
            let r = centered(area, 124, 44);
            mouse::add(r, Target::Pane(Pane::Settings));
            crate::settings_view::draw_in(frame, r, view.form, station, view.now);
        }
        Some(Dialog::Playlist) => {
            let r = centered(area, 110, 40);
            mouse::add(r, Target::Pane(Pane::Playlist));
            frame.render_widget(Clear, r);
            let block = panel(
                "PLAYLIST · ↑/↓ choose · enter play · c current · esc close",
                true,
            );
            let inner = block.inner(r);
            frame.render_widget(block, r);
            return crate::tui::draw_list(frame, &mut station.app, inner);
        }
        Some(Dialog::Write(ed)) => {
            let r = centered(area, 96, 22);
            mouse::add(r, Target::Pane(Pane::Dialog));
            frame.render_widget(Clear, r);
            let block = panel(&ed.title, true);
            let inner = block.inner(r);
            frame.render_widget(block, r);
            let [kind, _, text, help] = Layout::vertical([
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Min(0),
                Constraint::Length(2),
            ])
            .horizontal_margin(1)
            .areas(inner);
            let kind_line = if ed.key.is_some() {
                Line::from(vec![Span::styled("kind: ", dim()), Span::raw(ed.kind())])
            } else {
                // Every kind, the chosen one marked; reversed while the
                // kind field has focus. Each one is clickable.
                let mut v: Vec<(Span<'static>, Option<Target>)> =
                    vec![(Span::styled("kind: ", dim()), None)];
                for (i, k) in crate::jingles::KINDS.iter().enumerate() {
                    let on = i == ed.kind % crate::jingles::KINDS.len();
                    let style = match (on, ed.field == Field::Kind) {
                        (true, true) => Style::default().add_modifier(Modifier::REVERSED | BOLD),
                        (true, false) => Style::default().add_modifier(BOLD | Modifier::UNDERLINED),
                        _ => dim(),
                    };
                    v.push((
                        Span::styled(
                            if on {
                                format!("‹ {k} ›")
                            } else {
                                format!("  {k}  ")
                            },
                            style,
                        ),
                        Some(Target::WriteKind(i)),
                    ));
                    v.push((Span::raw(" "), None));
                }
                v.push((
                    Span::styled(
                        if ed.field == Field::Kind {
                            "  ←/→, first letter or click"
                        } else {
                            "  tab or click to change"
                        },
                        dim(),
                    ),
                    None,
                ));
                hot_line(kind, v)
            };
            frame.render_widget(Paragraph::new(kind_line), kind);
            // The text with the cursor drawn at its place.
            let at = ed
                .text
                .char_indices()
                .nth(ed.cursor)
                .map(|(b, _)| b)
                .unwrap_or(ed.text.len());
            let mark = if ed.field == Field::Text { "▏" } else { "" };
            let shown = format!("{}{mark}{}", &ed.text[..at], &ed.text[at..]);
            let body: Vec<Line> = shown
                .split('\n')
                .map(|l| Line::from(l.to_string()))
                .collect();
            // Keep the cursor in view.
            let w = text.width.saturating_sub(1).max(1) as usize;
            let upto = wrapped_height(&ed.text[..at], w);
            let scroll = upto.saturating_sub(text.height as usize) as u16;
            mouse::add(text, Target::WriteText);
            frame.render_widget(
                Paragraph::new(body)
                    .wrap(Wrap { trim: false })
                    .scroll((scroll, 0))
                    .block(Block::default().borders(Borders::LEFT).border_style(dim())),
                text,
            );
            let hint = match ed.field {
                Field::Text if ed.key.is_none() => {
                    "type · arrows/home/end move · enter new line · tab kind · ctrl+s save · esc cancel"
                }
                Field::Text => {
                    "type · arrows/home/end move · enter new line · ctrl+s save · esc cancel"
                }
                Field::Kind => "←/→ kind · enter save · tab back to the text · esc cancel",
            };
            let [count_row, hint_row] =
                Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(help);
            let buttons = hot_line(
                hint_row,
                vec![
                    (button("Save"), Some(Target::Ctrl('s'))),
                    (Span::raw(" "), None),
                    (button("Cancel"), Some(Target::Key(KeyCode::Esc))),
                    (Span::raw("  "), None),
                    (
                        Span::styled(hint, Style::default().add_modifier(BOLD)),
                        None,
                    ),
                ],
            );
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    format!("{} characters · the script is written to scripts/ (text only until voiced)", ed.text.chars().count()),
                    dim(),
                ))),
                count_row,
            );
            frame.render_widget(Paragraph::new(buttons), hint_row);
        }
        Some(Dialog::Schedule(p)) => {
            let r = centered(area, 64, 11);
            mouse::add(r, Target::Pane(Pane::Dialog));
            frame.render_widget(Clear, r);
            let block = panel(&format!("SCHEDULE {} · {}", p.kind, p.title), true);
            let inner = block.inner(r);
            frame.render_widget(block, r);
            let mark = |i: usize| if p.choice == i { "▸ " } else { "  " };
            let style = |i: usize| {
                if p.choice == i {
                    Style::default().add_modifier(BOLD | Modifier::REVERSED)
                } else {
                    Style::default()
                }
            };
            let mut lines = vec![
                Line::from(Span::styled(
                    format!("{}after this track (between episodes)", mark(0)),
                    style(0),
                )),
                Line::from(Span::styled(
                    format!("{}in ‹ {} › minutes (over the music)", mark(1), p.minutes),
                    style(1),
                )),
                Line::from(Span::styled(
                    format!(
                        "{}at {}{} (over the music)",
                        mark(2),
                        p.clock,
                        if p.choice == 2 { "▏" } else { "" }
                    ),
                    style(2),
                )),
            ];
            let body = inner.inner(ratatui::layout::Margin::new(1, 0));
            for i in 0..3u16 {
                if i < body.height {
                    mouse::add(
                        Rect {
                            y: body.y + i,
                            height: 1,
                            ..body
                        },
                        Target::PickerChoice(i as usize),
                    );
                }
            }
            if body.height > 1 {
                // ‹ and › around the minutes.
                let before = format!("{}in ", mark(1)).width() as u16;
                let less = Rect {
                    x: body.x + before,
                    y: body.y + 1,
                    width: 1,
                    height: 1,
                };
                let more_at = format!("{}in ‹ {} ", mark(1), p.minutes).width() as u16;
                let more = Rect {
                    x: body.x + more_at,
                    ..less
                };
                mouse::add(less, Target::PickerMinutes(false));
                mouse::add(more, Target::PickerMinutes(true));
            }
            if body.height > 3 {
                lines.push(hot_line(
                    Rect {
                        y: body.y + 3,
                        height: 1,
                        ..body
                    },
                    vec![
                        (button("Schedule"), Some(Target::Key(KeyCode::Enter))),
                        (Span::raw(" "), None),
                        (button("Cancel"), Some(Target::Key(KeyCode::Esc))),
                    ],
                ));
            } else {
                lines.push(Line::from(""));
            }
            if let Some(e) = &p.error {
                lines.push(Line::from(Span::styled(e.clone(), red())));
            } else {
                lines.push(Line::from(""));
            }
            lines.push(Line::from(Span::styled(
                "↑/↓ choose · ←/→ or digits minutes · type HH:MM · enter schedule · esc cancel",
                dim(),
            )));
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), body);
        }
        Some(Dialog::Menu(m)) => draw_menu(frame, m, area),
        Some(Dialog::Overlay) => {
            let r = area.inner(ratatui::layout::Margin::new(1, 1));
            mouse::add(r, Target::Pane(Pane::Studio));
            frame.render_widget(Clear, r);
            draw_studio(frame, station, studio, view.now, r, true);
        }
        None => {}
    }
    0
}

/// "[Save]": a clickable button's look.
fn button(label: &str) -> Span<'static> {
    Span::styled(
        format!("[{label}]"),
        Style::default().fg(Color::Black).bg(Color::Gray),
    )
}

/// A menu title longer than this is shortened (tui-7).
const MENU_TITLE_MAX: usize = 34;

/// A right-click menu at its place, kept on the screen.
fn draw_menu(frame: &mut Frame, m: &Menu, area: Rect) {
    let w = m
        .items
        .iter()
        .map(|(l, _)| l.width())
        .chain([m.title.width().min(MENU_TITLE_MAX)])
        .max()
        .unwrap_or(10) as u16
        + 6;
    let h = m.items.len() as u16 + 2;
    let w = w.min(area.width);
    let h = h.min(area.height);
    let r = if m.centered {
        centered(area, w, h)
    } else {
        Rect {
            x: m.x.min(area.x + area.width - w),
            y: m.y.min(area.y + area.height - h),
            width: w,
            height: h,
        }
    };
    mouse::add(r, Target::Pane(Pane::Dialog));
    frame.render_widget(Clear, r);
    let title = fit(&m.title, (w as usize).saturating_sub(4));
    let block = panel(title.trim_end(), true);
    let inner = block.inner(r);
    frame.render_widget(block, r);
    let mut lines = vec![];
    for (i, (label, _)) in m.items.iter().enumerate() {
        let on = i == m.choice;
        let style = if on {
            Style::default().add_modifier(Modifier::REVERSED | BOLD)
        } else {
            Style::default()
        };
        lines.push(Line::from(Span::styled(
            fit(&format!(" {label}"), inner.width as usize),
            style,
        )));
        if (i as u16) < inner.height {
            mouse::add(
                Rect {
                    y: inner.y + i as u16,
                    height: 1,
                    ..inner
                },
                Target::MenuItem(i),
            );
        }
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

/// How many rows `text` takes wrapped at `width` (roughly, by words).
fn wrapped_height(text: &str, width: usize) -> usize {
    text.split('\n')
        .map(|l| (l.width() + 1).div_ceil(width).max(1))
        .sum()
}

fn draw_header(
    frame: &mut Frame,
    station: &Station,
    view: &View,
    voice_badge: Option<String>,
    area: Rect,
) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(red());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [top] = Layout::vertical([Constraint::Length(1)])
        .horizontal_margin(1)
        .areas(inner);
    let app = &station.app;
    let lamp = if let Some(item) = station.on_air() {
        Span::styled(
            format!(" ON AIR · {} ", item.title),
            Style::default()
                .fg(Color::White)
                .bg(Color::Red)
                .add_modifier(BOLD),
        )
    } else {
        Span::styled(" off air ", dim())
    };
    let mode = station.settings.air_mode.label();
    let clock_text = view.local.format("%H:%M:%S").to_string();
    // ▶ while playing, ⏸ while paused: a click toggles (with the fade).
    let play = if app.paused { "⏸ " } else { "▶ " };
    let mut left = vec![
        (
            Span::styled("SAMURAI RADIO", red().add_modifier(BOLD)),
            None,
        ),
        (Span::raw("   "), None),
        (
            Span::styled(play, red().add_modifier(BOLD)),
            Some(Target::PlayPause),
        ),
        (
            Span::styled(app.now_playing(), Style::default().add_modifier(BOLD)),
            None,
        ),
        (Span::raw("   "), None),
        (lamp, None),
        (Span::raw("   "), None),
        (
            Span::styled(
                mode,
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(BOLD),
            ),
            None,
        ),
    ];
    if let Some(banner) = station.banner(view.now) {
        left.push((Span::raw("   "), None));
        left.push((
            Span::styled(
                format!(" {banner} "),
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Green)
                    .add_modifier(BOLD),
            ),
            None,
        ));
    }
    // "🎙 voicing 1 · 2 waiting" while the voice works.
    if let Some(badge) = voice_badge {
        left.push((Span::raw("   "), None));
        left.push((
            Span::styled(
                format!(" {badge} "),
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Yellow)
                    .add_modifier(BOLD),
            ),
            Some(Target::Pane(Pane::Studio)),
        ));
    }
    if let Some(next) = next_text(station) {
        left.push((Span::raw("   "), None));
        left.push((Span::styled(next, Style::default().fg(Color::Yellow)), None));
    }
    // The volume slider and the clock on the right.
    let mut right = mouse::volume_parts(app.volume, Style::default().fg(Color::Cyan));
    right.push((Span::raw("  "), None));
    right.push((
        Span::styled(clock_text, Style::default().add_modifier(BOLD)),
        None,
    ));
    let right_w = right.iter().map(|(s, _)| s.content.width()).sum::<usize>() as u16;
    let room = top.width.saturating_sub(right_w + 1);
    let left_area = Rect { width: room, ..top };
    frame.render_widget(Paragraph::new(hot_line(left_area, left)), left_area);
    let right_area = Rect {
        x: top.x + top.width.saturating_sub(right_w),
        width: right_w.min(top.width),
        ..top
    };
    let right = hot_line(right_area, right);
    frame.render_widget(Paragraph::new(right), right_area);
}

fn draw_now(frame: &mut Frame, station: &Station, plan: &Plan, view: &View, area: Rect) {
    let block = panel("NOW", false);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let app = &station.app;
    let [state, position, headline, next, episode, air, _] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
    ])
    .horizontal_margin(1)
    .areas(inner);
    let label = if station.between_tracks() {
        "BETWEEN TRACKS".to_string()
    } else {
        app.state.label()
    };
    let color = match app.state {
        State::Playing => Color::Green,
        State::Paused => Color::Cyan,
        State::Error(_) => Color::Red,
        _ => Color::Yellow,
    };
    let mut spans = vec![
        (
            Span::styled(label, Style::default().fg(color).add_modifier(BOLD)),
            Some(Target::PlayPause),
        ),
        (Span::raw("   "), None),
        (
            Span::raw(format!("vol {}", app.volume)),
            Some(Target::Volume),
        ),
    ];
    if !app.single_url {
        spans.push((
            Span::styled(format!("   {}", app.place_text()), dim()),
            None,
        ));
    }
    if let Some(note) = app.flash(view.now) {
        spans.push((Span::raw("   "), None));
        spans.push((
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
    frame.render_widget(Paragraph::new(hot_line(state, spans)), state);
    crate::nowline::draw_position(frame, station, position);
    crate::nowline::draw_headline(frame, station, headline, view.now);
    let next_line = match &plan.next_jingle {
        Some((at, badge, title)) => {
            let kind = plan
                .rows
                .iter()
                .find(|r| r.time == Some(*at) && r.badge.as_ref().is_some_and(|b| &b.0 == badge))
                .and_then(|r| r.badge.as_ref().map(|b| b.1))
                .unwrap_or(Kind::Other);
            Line::from(vec![
                Span::raw("next jingle "),
                Span::styled(
                    timeline::relative(*at, view.local),
                    Style::default().add_modifier(BOLD),
                ),
                Span::raw(" · "),
                badge_span(badge, kind),
                Span::styled(format!(" {title} · {}", at.format("%H:%M")), dim()),
            ])
        }
        None => Line::from(Span::styled(
            "no jingle planned · a adds one here · j studio, t schedules",
            dim(),
        )),
    };
    frame.render_widget(Paragraph::new(next_line), next);
    let episode_line = match &plan.next_episode {
        Some((at, label)) => Line::from(vec![
            Span::raw("next episode "),
            Span::styled(
                timeline::relative(*at, view.local),
                Style::default().add_modifier(BOLD),
            ),
            Span::styled(format!(" · {label} · {}", at.format("%H:%M")), dim()),
        ]),
        None => Line::from(""),
    };
    frame.render_widget(Paragraph::new(episode_line), episode);
    frame.render_widget(Paragraph::new(crate::tui::air_line(station, view.now)), air);
}

fn draw_timeline(frame: &mut Frame, plan: &Plan, studio: &Studio, area: Rect) {
    let block = panel("TIMELINE", studio.focus == Focus::Timeline);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let mut lines: Vec<Line> = vec![];
    // The plan row each line shows.
    let mut line_rows: Vec<usize> = vec![];
    let mut current_line = 0;
    let mut picked_line = None;
    for (i, row) in plan.rows.iter().enumerate() {
        if i == plan.current {
            current_line = lines.len();
        }
        let picked = studio
            .timeline_pick
            .as_ref()
            .is_some_and(|p| p.id == row.id);
        let time = row
            .time
            .map(|t| t.format("%H:%M").to_string())
            .unwrap_or_else(|| "     ".into());
        let (style, mark) = match row.tone {
            Tone::Past => (dim(), "  "),
            Tone::Now => (
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Green)
                    .add_modifier(BOLD),
                "▶ ",
            ),
            Tone::Jingle => (Style::default().fg(Color::Yellow), "  "),
            Tone::Music => (Style::default().fg(Color::Gray), "  "),
            Tone::Episode => (Style::default().add_modifier(BOLD), "  "),
        };
        let time_style = if row.tone == Tone::Past {
            dim()
        } else {
            Style::default().fg(Color::Cyan)
        };
        let (style, mark) = if picked {
            (style.add_modifier(Modifier::REVERSED), "▸ ")
        } else {
            (style, mark)
        };
        if picked {
            picked_line = Some(lines.len());
        }
        let mut spans = vec![
            Span::styled(format!("{time} "), time_style),
            Span::styled(mark.to_string(), style),
        ];
        if let Some((badge, kind)) = &row.badge {
            let mut b = badge_span(badge, *kind);
            if row.tone == Tone::Past {
                // Past rows: dimmed but readable.
                b.style = Style::default()
                    .fg(kind_color(*kind, badge))
                    .add_modifier(BOLD);
                b.content = badge.clone().into();
            } else {
                spans.push(Span::styled("♪ ", style));
            }
            spans.push(b);
            spans.push(Span::styled(" ", style));
        }
        spans.push(Span::styled(row.text.clone(), style));
        lines.push(Line::from(spans));
        line_rows.push(i);
        if let Some(d) = &row.detail {
            lines.push(Line::from(Span::styled(
                format!("         “{d}”"),
                dim().add_modifier(Modifier::ITALIC),
            )));
            line_rows.push(i);
        }
    }
    let height = inner.height as usize;
    let past_room = (height / 4).max(1);
    // Everything fits: start at the top, the first history row too (tui-10).
    let default_top = if lines.len() <= height {
        0
    } else {
        current_line.saturating_sub(past_room) as i64
    };
    let max_top = lines.len().saturating_sub(1) as i64;
    let mut top = (default_top - i64::from(studio.timeline_scroll)).clamp(0, max_top.max(0)) as u16;
    // Keys moved the pick: keep it in view.
    if studio.timeline_follow
        && let Some(p) = picked_line
    {
        let p = p as u16;
        let h = inner.height.max(1);
        if p < top {
            top = p;
        } else if p >= top + h {
            top = p + 1 - h;
        }
    }
    let mut last_row = None;
    for (y, &i) in line_rows.iter().skip(top as usize).take(height).enumerate() {
        let row = &plan.rows[i];
        let line = Rect {
            y: inner.y + y as u16,
            height: 1,
            ..inner
        };
        mouse::add(
            line,
            Target::TimelineRow {
                index: i,
                entry: row.entry,
                jingle: row.jingle.clone(),
                episode: row.episode,
                id: row.id.clone(),
            },
        );
        // [+] at the right of each place a jingle can be added.
        if row.slot.is_some() && last_row != Some(i) && line.width > 4 {
            mouse::add(
                Rect {
                    x: line.x + line.width - 3,
                    width: 3,
                    ..line
                },
                Target::AddAt(i),
            );
        }
        last_row = Some(i);
    }
    frame.render_widget(Paragraph::new(lines).scroll((top, 0)), inner);
    // The [+] buttons, drawn over the row ends.
    let mut last_row = None;
    for (y, &i) in line_rows.iter().skip(top as usize).take(height).enumerate() {
        if plan.rows[i].slot.is_some() && last_row != Some(i) && inner.width > 4 {
            frame.render_widget(
                Paragraph::new(Span::styled("[+]", dim())),
                Rect {
                    x: inner.x + inner.width - 3,
                    y: inner.y + y as u16,
                    width: 3,
                    height: 1,
                },
            );
        }
        last_row = Some(i);
    }
}

/// "voiced 0:11", "⠋ voicing 4 s", "⠋ writing 3 s", "failed (see LOG)",
/// "text only - press v".
/// The text pane's "written 14:05 (25 min ago) · voiced 14:06 (just
/// now)": clock times, with the age while it is under `hours`; "~" marks
/// a time taken from the file. Empty when neither is known.
fn times_of(j: &Jingle, now: DateTime<Local>, hours: f64) -> String {
    let one = |what: &str, at: Option<DateTime<Utc>>, guessed: bool| {
        at.map(|t| {
            let clock = timeline::clock_time(t, now);
            let age = timeline::written(t, now, hours);
            let mark = timeline::guess_mark(guessed);
            if age == clock {
                format!("{what} {mark}{clock}")
            } else {
                format!("{what} {mark}{clock} ({age})")
            }
        })
    };
    [
        one("written", j.created, j.created_guessed),
        one("voiced", j.voiced_at, j.voiced_guessed),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

/// "⠋ writing 3 s", "voiced 0:11", "⠋ voicing 4 s (≈35 s)", "queued #2",
/// "voice failed: ...", "failed (see LOG)", "text only - press v", with
/// its colour.
fn state_of(
    j: &Jingle,
    studio: &Studio,
    voice: &crate::voicing::Queue,
    now: Instant,
) -> (String, Style) {
    use crate::voicing::Label;
    if let Some(since) = studio.jobs.regenerating().get(&j.id) {
        return (
            format!(
                "{} writing {} s",
                spinner(now, *since),
                now.saturating_duration_since(*since).as_secs()
            ),
            Style::default().fg(Color::Yellow),
        );
    }
    let label = voice.label(j);
    if label == Label::TextOnly && studio.failed.contains_key(&j.id) {
        return ("failed (see LOG)".into(), red());
    }
    let color = match label {
        Label::Voiced { .. } => Color::Green,
        Label::Voicing { .. } => Color::Yellow,
        Label::Queued(_) => Color::Cyan,
        Label::Failed(_) => Color::Red,
        Label::TextOnly => Color::Magenta,
    };
    (label.text(), Style::default().fg(color))
}

/// The studio panel: schedule, jingles, the selected text, key hints.
/// A list's first shown row: the last one, moved only as far as needed to
/// show `sel`, and never past the end.
fn scroll_top(
    top: &std::cell::Cell<usize>,
    sel: Option<usize>,
    visible: usize,
    len: usize,
) -> usize {
    let mut t = top.get().min(len.saturating_sub(visible));
    if let Some(i) = sel {
        if i < t {
            t = i;
        } else if visible > 0 && i >= t + visible {
            t = i + 1 - visible;
        }
    }
    top.set(t);
    t
}

pub fn draw_studio(
    frame: &mut Frame,
    station: &Station,
    studio: &Studio,
    now: Instant,
    area: Rect,
    focused: bool,
) {
    let block = panel("JINGLE STUDIO", focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let entries = &station.schedule.entries;
    // At most a quarter of the panel (3 rows or more); it scrolls (tui-2).
    let sched_cap = (inner.height / 4).max(3) as usize;
    let schedule_rows = entries.len().clamp(1, sched_cap) as u16 + 1;
    let text_rows = (inner.height / 3).clamp(4, 12);
    let [sched, _, list, sep, text, jobs, hints] = Layout::vertical([
        Constraint::Length(schedule_rows),
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(text_rows),
        Constraint::Length(1),
        Constraint::Length(3),
    ])
    .horizontal_margin(1)
    .areas(inner);
    let width = inner.width.saturating_sub(2) as usize;
    let voice = studio.voice_queue(now);
    let index = studio.index(station);
    let rows = studio.rows(station);
    // The timeline ▸ on a music row selects nothing: no studio ▸ either
    // (not the first jingle as a stand-in).
    let selected = if studio.selected.is_none() && studio.timeline_pick.is_some() {
        None
    } else {
        index.and_then(|i| rows.get(i).cloned())
    };
    let sel_style = |on: bool| {
        if on && focused {
            Style::default().add_modifier(Modifier::REVERSED | BOLD)
        } else if on {
            Style::default().add_modifier(BOLD)
        } else {
            Style::default()
        }
    };

    // SCHEDULE
    let mut lines = vec![Line::from(Span::styled(
        format!("SCHEDULE ({})", entries.len()),
        Style::default().add_modifier(BOLD),
    ))];
    if entries.is_empty() {
        lines.push(Line::from(Span::styled(
            "  nothing scheduled · t on a jingle, or a in the timeline to add one there",
            dim(),
        )));
    }
    let local_now = Local::now();
    let hours = station.settings.jingle_age_relative_hours;
    let sched_visible = sched.height.saturating_sub(1) as usize;
    let sel_entry = entries
        .iter()
        .position(|e| selected == Some(Sel::Entry(e.n)));
    let sched_top = scroll_top(
        &studio.schedule_top,
        sel_entry,
        sched_visible,
        entries.len(),
    );
    for (k, e) in entries
        .iter()
        .enumerate()
        .skip(sched_top)
        .take(sched_visible)
    {
        let y = 1 + (k - sched_top) as u16;
        if y < sched.height {
            mouse::add(
                Rect {
                    y: sched.y + y,
                    height: 1,
                    ..sched
                },
                Target::StudioRow(Sel::Entry(e.n)),
            );
        }
        let on = selected == Some(Sel::Entry(e.n));
        // The stored time, and how far it is (live, never the stored
        // "in 5 min").
        let when = match e.when {
            When::AfterTrack => "after this track".to_string(),
            When::BeforeEpisode { ref label, .. } => format!("before {label}"),
            When::At { at } => {
                let at = at.with_timezone(&Local);
                // Another day says so (tui-8): "at 16:00 tomorrow (in 23 h)".
                let day = match (at.date_naive() - local_now.date_naive()).num_days() {
                    0 => String::new(),
                    1 => " tomorrow".into(),
                    _ => format!(" {}", at.format("%b %-d")),
                };
                format!(
                    "at {}{day} ({})",
                    at.format("%H:%M"),
                    timeline::relative(at, local_now)
                )
            }
        };
        let j = studio.find(&e.jingle);
        let (state, state_style) = j
            .map(|j| state_of(j, studio, &voice, now))
            .unwrap_or(("missing".into(), dim()));
        let info = j
            .map(|j| j.info.clone())
            .unwrap_or_else(|| crate::kind::KindInfo::of(&e.kind));
        let badge = info.badge();
        let head = format!("{}{} ", if on { "▸ " } else { "  " }, fit(&when, 22));
        let used = head.width() + badge.width() + 3 + state.width() + 3;
        lines.push(Line::from(vec![
            Span::styled(head, sel_style(on)),
            badge_span(&badge, info.kind),
            Span::styled(
                format!(" {} ", fit(&e.title, width.saturating_sub(used))),
                sel_style(on),
            ),
            Span::styled(format!(" {state}"), state_style),
        ]));
    }
    frame.render_widget(Paragraph::new(lines), sched);

    // JINGLES
    let [list_title, list_rows] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(list);
    let shown = studio.visible();
    let filter = studio.kind_shown().map_or("all kinds", |k| k.as_str());
    frame.render_widget(
        Paragraph::new(hot_line(
            list_title,
            vec![
                (
                    Span::styled(
                        format!("JINGLES ({}/{})", shown.len(), studio.list.len()),
                        Style::default().add_modifier(BOLD),
                    ),
                    None,
                ),
                (
                    Span::styled("  newest first · library last · ", dim()),
                    None,
                ),
                (
                    Span::styled(format!("f {filter}"), Style::default().fg(Color::Cyan)),
                    Some(Target::StudioKey(KeyCode::Char('f'))),
                ),
                (Span::styled(" · ", dim()), None),
                (
                    Span::styled(
                        if studio.hide_aired {
                            "h aired hidden"
                        } else {
                            "h aired shown"
                        },
                        Style::default().fg(Color::Cyan),
                    ),
                    Some(Target::StudioKey(KeyCode::Char('h'))),
                ),
            ],
        )),
        list_title,
    );
    let visible = list_rows.height as usize;
    let sel_jingle = match &selected {
        Some(Sel::Jingle(k)) => shown.iter().position(|j| &j.key == k),
        _ => None,
    };
    // The list keeps its scroll; it moves only to keep the selection in
    // view, so a click does not shift the rows under the mouse (tui-1).
    let top = scroll_top(&studio.list_top, sel_jingle, visible, shown.len());
    let state_w = 31;
    let kind_w = 20;
    let mark_w = 17;
    let title_w = width.saturating_sub(state_w + kind_w + mark_w + 5);
    let mut lines = vec![];
    if shown.is_empty() {
        lines.push(Line::from(Span::styled(
            if studio.list.is_empty() {
                "  no jingles yet · g news · i routine · r retro · w write your own"
            } else {
                "  none of this kind (f) or all aired (h)"
            },
            dim(),
        )));
    }
    for (i, j) in shown.iter().enumerate().skip(top).take(visible) {
        mouse::add(
            Rect {
                y: list_rows.y + (i - top) as u16,
                height: 1,
                ..list_rows
            },
            Target::StudioRow(Sel::Jingle(j.key.clone())),
        );
        let on = sel_jingle == Some(i);
        let (state, state_style) = state_of(j, studio, &voice, now);
        let mut title = j.title.clone();
        if j.origin == Origin::Library {
            title.push_str(" (library)");
        }
        let badge = j.info.badge();
        let mut b = badge_span(&fit(&badge, kind_w - 2), j.info.kind);
        b.content = fit(&b.content, kind_w).into();
        lines.push(Line::from(vec![
            Span::styled(if on { "▸ " } else { "  " }, sel_style(on)),
            b,
            Span::raw(" "),
            Span::styled(fit(&title, title_w), sel_style(on)),
            Span::raw(" "),
            // Aired: when (✓). Not yet: when it was voiced (♪), else
            // written (✎), relative under the jingle_age_relative_hours
            // setting; "~" marks a time taken from the file.
            match (
                studio.aired_mark(j),
                timeline::voiced_label(j, local_now, hours)
                    .map(|v| format!("♪ {v}"))
                    .or_else(|| {
                        timeline::written_label(j, local_now, hours).map(|w| format!("✎ {w}"))
                    }),
            ) {
                (m, Some(age)) if m.is_empty() => Span::styled(fit(&age, mark_w), dim()),
                (m, _) => Span::styled(fit(&m, mark_w), Style::default().fg(Color::Green)),
            },
            Span::raw(" "),
            Span::styled(fit(&state, state_w), state_style),
        ]));
    }
    frame.render_widget(Paragraph::new(lines), list_rows);
    frame.render_widget(Paragraph::new(Span::styled("─".repeat(width), dim())), sep);

    // The selected item's text (or the text of an aired row picked in
    // the timeline).
    let lines = match (&studio.aired_view, studio.selected_jingle(station)) {
        (Some((head, text)), _) => {
            let mut v = vec![Line::from(Span::styled(
                head.clone(),
                Style::default().add_modifier(BOLD),
            ))];
            v.extend(text.split('\n').map(|l| Line::from(l.to_string())));
            v
        }
        (None, Some(j)) => {
            let mut v = vec![Line::from(vec![
                badge_span(&j.info.badge(), j.info.kind),
                Span::styled(
                    format!(" {} ", j.title),
                    Style::default().add_modifier(BOLD),
                ),
                Span::styled(format!("· {} ", j.id), dim()),
                Span::styled(studio.aired_mark(j), Style::default().fg(Color::Green)),
            ])];
            let times = times_of(j, local_now, hours);
            if !times.is_empty() {
                v.push(Line::from(Span::styled(times, dim())));
            }
            if let Some(ev) = &j.info.event {
                v.push(Line::from(Span::styled(
                    format!(
                        "event: {} · {}{}",
                        ev.title.clone().unwrap_or_else(|| "(private)".into()),
                        ev.starts_at
                            .map(|t| t.with_timezone(&Local).format("%H:%M").to_string())
                            .unwrap_or_default(),
                        ev.calendar
                            .as_ref()
                            .map(|c| format!(" · {c}"))
                            .unwrap_or_default()
                    ),
                    dim(),
                )));
            }
            v.extend(j.text.split('\n').map(|l| Line::from(l.to_string())));
            v
        }
        (None, None) => vec![Line::from(Span::styled(
            "select a jingle to read its text",
            dim(),
        ))],
    };
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), text);

    // Running jobs.
    let running: Vec<String> = studio.jobs.summary(now);
    // Else the latest result or error (the compact screen has no LOG pane).
    let fresh = station
        .log_lines
        .back()
        .filter(|(at, _)| (Local::now() - *at).num_seconds() < RESULT_FOR_SECS);
    let jobs_line = if running.is_empty() {
        match (fresh, studio.jobs.render_available) {
            (Some((_, text)), _) => Line::from(Span::styled(
                format!("› {text}"),
                Style::default().fg(Color::Yellow),
            )),
            (None, Some(false)) => Line::from(Span::styled(crate::jobs::NO_RENDER, red())),
            _ => Line::from(""),
        }
    } else {
        Line::from(Span::styled(
            format!(
                "{} running: {}",
                SPINNER[(now.elapsed().as_millis() / 100) as usize % 10],
                running.join(" · ")
            ),
            Style::default().fg(Color::Yellow),
        ))
    };
    frame.render_widget(Paragraph::new(jobs_line).wrap(Wrap { trim: true }), jobs);
    // The key hints are buttons: what to write, then what to do with
    // the selected jingle.
    let [buttons_row, buttons2_row, keys_row] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(hints);
    let mut buttons = vec![(Span::styled("write: ", dim()), None)];
    for (label, code) in [
        ("g news", KeyCode::Char('g')),
        ("i routine", KeyCode::Char('i')),
        ("r retro", KeyCode::Char('r')),
        ("w my own", KeyCode::Char('w')),
    ] {
        buttons.push((button(label), Some(Target::StudioKey(code))));
        buttons.push((Span::raw(" "), None));
    }
    let mut buttons2 = vec![(Span::styled("item:  ", dim()), None)];
    for (label, code) in [
        ("▶ air", KeyCode::Enter),
        ("o listen", KeyCode::Char('o')),
        ("t schedule", KeyCode::Char('t')),
        ("e edit", KeyCode::Char('e')),
        ("v voice", KeyCode::Char('v')),
        ("R regen", KeyCode::Char('R')),
        ("x delete", KeyCode::Char('x')),
    ] {
        buttons2.push((button(label), Some(Target::StudioKey(code))));
        buttons2.push((Span::raw(" "), None));
    }
    let key = |k: &'static str| Span::styled(k, Style::default().add_modifier(BOLD));
    let keys = hot_line(
        keys_row,
        vec![
            (key("enter"), Some(Target::StudioKey(KeyCode::Enter))),
            (Span::raw(" air now  "), None),
            (key("↑"), Some(Target::StudioKey(KeyCode::Up))),
            (key("/"), None),
            (key("↓"), Some(Target::StudioKey(KeyCode::Down))),
            (Span::raw(" choose  "), None),
            (key("x"), Some(Target::StudioKey(KeyCode::Char('x')))),
            (Span::raw(" on a schedule row unschedules  "), None),
            (key("esc"), Some(Target::Key(KeyCode::Esc))),
            (Span::raw(" back"), None),
        ],
    );
    frame.render_widget(
        Paragraph::new(vec![
            hot_line(buttons_row, buttons),
            hot_line(buttons2_row, buttons2),
            keys,
        ]),
        hints,
    );
}

/// One line per worker from `status/<track>.status.json` (or
/// `<track>.json`), else "ready (on demand)".
pub fn worker_line(home: &Path, track: &str, now: DateTime<Utc>) -> (String, bool) {
    let dir = home.join("status");
    let file = [format!("{track}.status.json"), format!("{track}.json")]
        .into_iter()
        .map(|n| dir.join(n))
        .find(|p| p.is_file());
    let Some(v) = file
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
    else {
        return ("ready (on demand)".into(), true);
    };
    let state = v["state"].as_str().unwrap_or("?");
    let message = match v["counters"]["queue"].as_u64() {
        Some(q) => {
            let m = v["message"].as_str().unwrap_or("");
            // The voice says ", N queued" itself; the queue is shown up front instead.
            let m = m
                .rsplit_once(", ")
                .filter(|(_, t)| t.ends_with(" queued"))
                .map_or(m, |(h, _)| h);
            format!("queue {q} · {m}")
        }
        None => v["message"].as_str().unwrap_or("").to_string(),
    };
    let age = v["updated_at"]
        .as_str()
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        .map(|t| (now - t.with_timezone(&Utc)).num_seconds());
    match age {
        Some(a) if a > 90 => (
            format!(
                "stale: {state} · {message} ({} ago)",
                timeline::minutes_text(a as f64)
            ),
            false,
        ),
        Some(a) => (format!("{state} · {message} ({a} s ago)"), state != "error"),
        None => (format!("{state} · {message}"), state != "error"),
    }
}

fn draw_station(frame: &mut Frame, station: &Station, studio: &Studio, view: &View, area: Rect) {
    let block = panel("STATION", false);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let utc = view.local.with_timezone(&Utc);
    let width = inner.width.saturating_sub(12) as usize;
    let mut lines = vec![];
    if let Some((text, ok)) = update_line(view.home, utc) {
        lines.push(Line::from(vec![
            Span::styled(fit("update", 8), Style::default().add_modifier(BOLD)),
            Span::styled(fit(&text, width), if ok { Style::default() } else { red() }),
        ]));
    }
    for track in ["writer", "voice"] {
        let (mut text, ok) = worker_line(view.home, track, utc);
        let running: Vec<String> = studio
            .jobs
            .summary(view.now)
            .into_iter()
            .filter(|s| {
                let writer = !s.starts_with("render ");
                (track == "writer") == writer
            })
            .collect();
        if !running.is_empty() {
            text = format!("working: {}", running.join(", "));
        }
        lines.push(Line::from(vec![
            Span::styled(fit(track, 8), Style::default().add_modifier(BOLD)),
            Span::styled(fit(&text, width), if ok { Style::default() } else { red() }),
        ]));
    }
    let player = format!(
        "{} · {} · {} scheduled{}",
        station.app.state.label().to_lowercase(),
        station.settings.air_mode.label().to_lowercase(),
        station.schedule.entries.len(),
        station
            .hold
            .as_ref()
            .map(|h| format!(" · {h}"))
            .unwrap_or_default()
    );
    lines.push(Line::from(vec![
        Span::styled(fit("player", 8), Style::default().add_modifier(BOLD)),
        Span::raw(fit(&player, width)),
    ]));
    frame.render_widget(
        Paragraph::new(lines)
            .block(Block::default())
            .wrap(Wrap { trim: true }),
        inner.inner(ratatui::layout::Margin::new(1, 0)),
    );
}

/// How long the studio shows the latest result line.
const RESULT_FOR_SECS: i64 = 20;

fn draw_log(frame: &mut Frame, station: &Station, studio: &Studio, area: Rect) {
    let back = studio
        .log_scroll
        .min(station.log_lines.len().saturating_sub(1));
    let title = if back > 0 {
        format!("LOG · {back} newer below")
    } else {
        "LOG".to_string()
    };
    let block = panel(&title, studio.focus == Focus::Log);
    let inner = block.inner(area).inner(ratatui::layout::Margin::new(1, 0));
    frame.render_widget(block, area);
    let n = inner.height as usize;
    let width = (inner.width as usize).max(1);
    // Newest last; long lines wrap, so take as many as fit wrapped.
    let mut used = 0;
    let mut lines: Vec<Line> = vec![];
    for (at, text) in station.log_lines.iter().rev().skip(back) {
        let line = format!("{} {text}", at.format("%H:%M:%S"));
        let h = wrapped_height(&line, width);
        if used + h > n && !lines.is_empty() {
            break;
        }
        used += h;
        lines.push(Line::from(vec![
            Span::styled(format!("{} ", at.format("%H:%M:%S")), dim()),
            Span::raw(text.clone()),
        ]));
    }
    lines.reverse();
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn draw_keys(frame: &mut Frame, area: Rect) {
    let style = Style::default().fg(Color::Black).bg(Color::Gray);
    let mut spans = vec![];
    for (k, what) in [
        ("space", "play/pause"),
        ("←/→", "seek (jingle ±5s)"),
        ("k", "skip jingle"),
        ("n/b", "next/prev"),
        ("+/-", "vol"),
        ("p", "playlist"),
        ("j", "studio"),
        ("tab", "focus"),
        ("↑/↓", "pick"),
        ("a", "add here"),
        ("[/]", "±1 min"),
        ("s", "settings"),
        ("q", "quit"),
    ] {
        spans.extend(key_parts(k, style, mouse::code_of));
        spans.push((Span::raw(format!(" {what}  ")), None));
    }
    frame.render_widget(Paragraph::new(hot_line(area, spans)), area);
}

/// The live station (make station): "on master a71ee43 since 14:33 · building 5d1c2e0…",
/// "error: build failed …". None when the station supervisor is not running.
pub fn update_line(home: &Path, now: DateTime<Utc>) -> Option<(String, bool)> {
    let bytes = std::fs::read(home.join("status/station.status.json")).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let state = v["state"].as_str().unwrap_or("?");
    if state == "stopped" {
        return None;
    }
    let message = v["message"].as_str().unwrap_or("");
    let since = std::fs::read(home.join("state/station.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .map(|s| {
            let commit: String = s["last_commit"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(7)
                .collect();
            let at = s["last_start"]
                .as_str()
                .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
                .map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string())
                .unwrap_or_default();
            format!("master {commit} since {at} · ")
        })
        .unwrap_or_default();
    let age = v["updated_at"]
        .as_str()
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        .map(|t| (now - t.with_timezone(&Utc)).num_seconds())
        .unwrap_or(0);
    let stale = if age > 300 {
        " (station not answering)"
    } else {
        ""
    };
    Some((
        format!("{since}{state} · {message}{stale}"),
        state != "error" && stale.is_empty(),
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::jingles::tests::{seed, voice};
    use crate::jobs::Jobs;
    use crate::schedule::{Schedule, in_minutes};
    use crate::studio::Studio;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    pub(crate) fn render(
        station: &mut Station,
        studio: &Studio,
        home: &Path,
        w: u16,
        h: u16,
    ) -> String {
        let form = Form::new(vec![]);
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        terminal
            .draw(|f| {
                let view = View {
                    form: &form,
                    now: Instant::now(),
                    local: Local::now(),
                    home,
                };
                if w >= WIDE_FROM {
                    draw_wide(f, station, studio, &view);
                } else {
                    crate::tui::draw(f, station, Instant::now());
                    draw_dialogs(f, station, studio, &view);
                }
            })
            .unwrap();
        let buf = terminal.backend().buffer().clone();
        let mut out = String::new();
        for y in 0..h {
            let mut skip = 0;
            for x in 0..w {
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

    pub(crate) fn rig(name: &str) -> (std::path::PathBuf, Station, Studio) {
        let (home, dirs) = seed(name);
        let (id, _) = crate::jingles::write_script(
            &dirs,
            "aside",
            "¡Buenas noches, señoras y señores! ¿Listos para la música?\nДобрый вечер, дамы и господа. Это Самурай Радио, и сейчас прозвучит новая песня для программистов.",
            Utc::now(),
        )
        .unwrap();
        let mut station = crate::tui::tests::station_of(crate::tui::tests::app());
        station.dirs = dirs.clone();
        station.schedule = Schedule::default();
        let now = Utc::now();
        station.schedule.add(
            "lib:lib-station-id-B",
            "station-id",
            "station_id",
            When::AfterTrack,
            "after this track",
            now,
        );
        station.schedule.add(
            &format!("script:{id}"),
            "written by hand",
            "aside",
            in_minutes(12, now),
            "in 12 min",
            now,
        );
        station.say("ready");
        let studio = Studio::new(
            dirs.clone(),
            Jobs::new(home.join("logs"), dirs.scripts.clone()),
            None,
        );
        let _ = voice;
        (home, station, studio)
    }

    #[test]
    fn the_wide_screen_at_170_by_60() {
        let (home, mut station, mut studio) = rig("wide");
        studio.focus = Focus::Studio;
        let s = render(&mut station, &studio, &home, 170, 60);
        for part in [
            "SAMURAI RADIO",
            "MANUAL",
            "next: written by hand at ",
            "NOW",
            "PLAYING",
            "next jingle in 12 min",
            "TIMELINE",
            "♪  NEWS  written by hand · text only - press v · ✎ just now",
            "“¡Buenas noches, señoras y señores! ¿Listos para la música?”",
            "#78 continues from 35:",
            "♪  ROUTINE·station id  station-id · voiced 0:02 (library)",
            "next episode in ",
            "[+]",
            "at ",
            "(in 12 min)",
            "JINGLES (2/2)",
            "f all kinds",
            "[R regen]",
            "#77 Artist 77 (1:01:17)",
            "JINGLE STUDIO",
            "SCHEDULE (2)",
            "station-id (library)",
            // When a not-yet-aired jingle was written (relative under 4 h).
            "✎ just now",
            "(just now)",
            "text only - press v",
            "Добрый вечер, дамы и господа.",
            "STATION",
            "ready (on demand)",
            "LOG",
            "ready",
            "p playlist",
        ] {
            assert!(s.contains(part), "missing {part:?} in\n{s}");
        }
        for l in s
            .lines()
            .filter(|l| l.contains('✎') || l.contains("· written"))
        {
            println!("{}", l.split('┃').nth(1).unwrap_or(l).trim_end());
        }
        // Every row is exactly 170 columns wide (wide characters counted).
        for line in s.lines() {
            assert_eq!(line.width(), 170, "{line}");
        }
        std::fs::remove_dir_all(home).unwrap();
    }

    /// Puts a voiced jingle on air at `position` of `duration` seconds.
    /// It "started" in the future so the headline sits at its start
    /// (elapsed 0) however slow the test runs.
    pub(crate) fn put_on_air(
        station: &mut Station,
        kind: &str,
        title: Option<&str>,
        transcript: &str,
        position: f64,
        duration: f64,
    ) {
        use crate::segments::{Ready, Segment};
        use crate::station::{Air, OnAir};
        let segment = Segment {
            v: 1,
            id: "seg-roll".into(),
            script_id: "seg-roll".into(),
            kind: kind.into(),
            priority: 50,
            expires_at: "2099-01-01T00:00:00Z".into(),
            audio: "seg-roll.wav".into(),
            duration_seconds: duration,
            loudness_lufs: -16.,
            transcript: transcript.into(),
            effect: None,
            title: title.map(str::to_string),
            routine: None,
            covers: None,
            event: None,
            created_at: None,
            voiced_at: None,
        };
        station.air = Air::Airing {
            item: OnAir {
                id: "seg-roll".into(),
                kind: kind.into(),
                transcript: transcript.into(),
                audio: "seg-roll.wav".into(),
                effect: true,
                ready: Some(Ready {
                    segment,
                    audio_path: "seg-roll.wav".into(),
                    expires: Utc::now() + chrono::TimeDelta::hours(1),
                }),
                title: "seg-roll".into(),
                entry: None,
                between: false,
                how: "air now".into(),
            },
            aired_at: Utc::now(),
            played: position,
            position,
            length: None,
            started: Instant::now() + std::time::Duration::from_secs(3600),
            skip: None,
            sound: None,
        };
    }

    /// The row without the header's volume slider (vol ▕███░░▏ 70),
    /// which is not a position bar.
    fn no_vol(l: &str) -> String {
        match (l.find("vol ▕"), l.find('▏')) {
            (Some(a), Some(b)) if b > a => format!("{}{}", &l[..a], &l[b..]),
            _ => l.to_string(),
        }
    }

    /// The rows of NOW's position line and headline: the row holding
    /// `marker`, and the one under it.
    fn now_rows<'a>(s: &'a str, marker: &str) -> (&'a str, &'a str) {
        let lines: Vec<&str> = s.lines().collect();
        let i = lines
            .iter()
            .position(|l| l.contains(marker))
            .unwrap_or_else(|| panic!("no {marker:?} in\n{s}"));
        (lines[i], lines[i + 1])
    }

    #[test]
    fn the_position_line_lives_in_now_and_rolls_the_jingle_headline() {
        let headline =
            "Merged: the timeline shows asap news five seconds after voicing, oldest first";
        for (w, h) in [(170u16, 60u16), (80, 30)] {
            let (home, mut station, studio) = rig(&format!("roll-{w}"));
            station.app.position = 600.;
            station.app.duration = Some(1200.);
            let s = render(&mut station, &studio, &home, w, h);
            println!("music mode at {w}x{h}:\n{s}");
            // No bar in the header (its first rows).
            let header: Vec<&str> = s.lines().take(3).collect();
            for l in &header {
                let l = no_vol(l);
                assert!(!l.contains('█') && !l.contains('░'), "{l}");
                assert!(!l.contains("10:00 / 20:00"), "{l}");
            }
            // The NOW line: ▶, the title, a half-full bar, the time.
            let (line, _) = now_rows(&s, "10:00 / 20:00");
            assert!(line.contains("▶ "), "{line}");
            assert!(
                line.contains("Episode 78") || line.contains("#78"),
                "{line}"
            );
            let full = line.matches('█').count();
            let empty = line.matches('░').count();
            assert!(full >= 4 && full.abs_diff(empty) <= 1, "{line}");
            // One bar on the whole screen (the timeline's "now" row shows
            // the time too, without a bar).
            assert_eq!(
                s.lines().filter(|l| no_vol(l).contains('█')).count(),
                1,
                "one bar"
            );
            assert!(!s.contains("JINGLE ·"), "{s}");

            // A jingle airs: the line is the jingle's.
            put_on_air(
                &mut station,
                "news",
                Some(headline),
                "Text read on air.",
                7.,
                18.,
            );
            let s = render(&mut station, &studio, &home, w, h);
            println!("jingle mode at {w}x{h}:\n{s}");
            let (line, under) = now_rows(&s, "JINGLE · NEWS · 0:07 / 0:18");
            assert!(line.contains('█') && line.contains('░'), "{line}");
            assert!(!line.contains("10:00 / 20:00"), "the music line is gone");
            assert_eq!(
                s.lines().filter(|l| no_vol(l).contains('█')).count(),
                1,
                "one bar"
            );
            // The headline window: its start, cut to the row.
            assert!(under.contains("Merged: the timeline"), "{under}");
            assert!(!under.contains("oldest first"), "too long to fit: {under}");
            for l in s.lines() {
                assert_eq!(l.width(), w as usize, "{l}");
            }
            // No segment title: the first words of the text; a short one
            // does not scroll.
            put_on_air(
                &mut station,
                "breaking",
                None,
                "Экстренный выпуск 📻 today",
                0.,
                9.,
            );
            let s = render(&mut station, &studio, &home, w, h);
            let (_, under) = now_rows(&s, "JINGLE · BREAKING · 0:00 / 0:09");
            assert!(under.contains("Экстренный выпуск 📻 today"), "{under}");
            for l in s.lines() {
                assert_eq!(l.width(), w as usize, "{l}");
            }
            // It ends: back to the music line.
            station.air = crate::station::Air::Idle;
            let s = render(&mut station, &studio, &home, w, h);
            assert!(
                s.contains("10:00 / 20:00") && !s.contains("JINGLE ·"),
                "{s}"
            );
            std::fs::remove_dir_all(home).unwrap();
        }
    }

    #[test]
    fn jingle_ages_at_170_by_60() {
        let (home, mut station, mut studio) = rig("ages");
        let dirs = station.dirs.clone();
        // Written 25 min ago, voiced by an older voice (no voiced_at: the
        // file's mtime, "~"); and one written 5 h ago, text only.
        let now = Utc::now();
        let (id, _) = crate::jingles::write_script(
            &dirs,
            "aside",
            "Twenty-five minutes old.",
            now - chrono::TimeDelta::minutes(25),
        )
        .unwrap();
        voice(&dirs, &id);
        let (old, _) = crate::jingles::write_script(
            &dirs,
            "aside",
            "Five hours old.",
            now - chrono::TimeDelta::hours(5),
        )
        .unwrap();
        station.schedule.add(
            &format!("script:{old}"),
            "five hours old",
            "aside",
            in_minutes(30, now),
            "in 30 min",
            now,
        );
        studio.refresh();
        studio.focus = Focus::Studio;
        let five_h = timeline::clock_time(now - chrono::TimeDelta::hours(5), Local::now());
        let s = render(&mut station, &studio, &home, 170, 60);
        for part in [
            // The studio list: voiced, else written.
            "♪ ~just now",
            "✎ just now",
            &format!("✎ {five_h}"),
            // The timeline: when it was written (its first word: between 00:00 and 05:00
            // it is "yesterday 20:50", which the 170-column timeline cuts after "yesterday").
            &format!(
                "five hours old · text only - press v · ✎ {}",
                five_h.split(' ').next().unwrap_or_default()
            ),
        ] {
            assert!(s.contains(part), "missing {part:?} in\n{s}");
        }
        for l in s.lines().filter(|l| l.contains('✎') || l.contains("♪ ~")) {
            println!("{}", l.split('┃').nth(1).unwrap_or(l).trim_end());
        }
        // The text pane of the voiced one: clock times and ages.
        studio.select(crate::studio::Sel::Jingle(format!("script:{id}")));
        let s = render(&mut station, &studio, &home, 170, 60);
        let head = s
            .lines()
            .find(|l| l.contains("written ") && l.contains(" · voiced "))
            .unwrap_or_else(|| panic!("no text-pane header in\n{s}"));
        println!("{}", head.trim_end());
        assert!(head.contains("(25 min ago) · voiced ~"), "{head}");
        assert!(head.contains("(just now)"), "{head}");
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn compact_screen_with_the_studio_overlay_and_the_write_dialog() {
        use crate::studio::{Dialog, Editor};
        let (home, mut station, mut studio) = rig("compact");
        let s = render(&mut station, &studio, &home, 100, 34);
        assert!(s.contains("MANUAL") && s.contains("j studio"), "{s}");
        assert!(!s.contains("JINGLE STUDIO"), "{s}");
        studio.dialog = Some(Dialog::Overlay);
        let s = render(&mut station, &studio, &home, 100, 34);
        for part in [
            "JINGLE STUDIO",
            "station-id (library)",
            "¿Listos para la música?",
        ] {
            assert!(s.contains(part), "missing {part:?} in\n{s}");
        }
        studio.dialog = Some(Dialog::Write(Editor::new(
            None,
            "WRITE A JINGLE".into(),
            0,
            "Экстренный выпуск! ¡Atención, por favor! ".repeat(4),
        )));
        let s = render(&mut station, &studio, &home, 170, 60);
        for part in [
            "WRITE A JINGLE",
            "‹ news ›",
            "Экстренный выпуск! ¡Atención",
            "ctrl+s save",
        ] {
            assert!(s.contains(part), "missing {part:?} in\n{s}");
        }
        for line in s.lines() {
            assert_eq!(line.width(), 170, "{line}");
        }
        std::fs::remove_dir_all(home).unwrap();
    }

    fn picker(studio: &mut Studio, choice: usize) {
        studio.dialog = Some(Dialog::Schedule(crate::studio::Picker {
            key: "lib:lib-station-id-B".into(),
            title: "station-id".into(),
            kind: "station_id".into(),
            choice,
            minutes: 5,
            clock: String::new(),
            error: None,
            minutes_typed: false,
        }));
    }

    fn typed(studio: &mut Studio, keys: &str) -> Option<crate::studio::Action> {
        use ratatui::crossterm::event::KeyCode;
        let mut act = None;
        for c in keys.chars() {
            let code = if c == '\n' {
                KeyCode::Enter
            } else {
                KeyCode::Char(c)
            };
            if let crate::studio::Handled::Act(a) = studio.picker_key(code, Utc::now()) {
                act = Some(a);
            }
        }
        act
    }

    #[test]
    fn at_hh_mm_takes_the_colon_typed_or_not() {
        let (home, _station, mut studio) = rig("picker-clock");
        for keys in ["13:41", "1341", "9:05"] {
            picker(&mut studio, 2);
            let Some(crate::studio::Action::Schedule { said, .. }) =
                typed(&mut studio, &format!("{keys}\n"))
            else {
                panic!("{keys}: not scheduled: {:?}", studio.dialog);
            };
            let want = if keys == "1341" { "13:41" } else { keys };
            assert_eq!(said, format!("at {want}"), "{keys}");
        }
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn typed_minutes_replace_the_preset() {
        let (home, _station, mut studio) = rig("picker-minutes");
        for (keys, want) in [("1", "in 1 min"), ("12", "in 12 min"), ("", "in 5 min")] {
            picker(&mut studio, 1);
            let Some(crate::studio::Action::Schedule { said, .. }) =
                typed(&mut studio, &format!("{keys}\n"))
            else {
                panic!("not scheduled");
            };
            assert_eq!(said, want, "{keys}");
        }
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn the_write_dialog_moves_its_cursor() {
        use crate::studio::{Editor, Handled};
        use ratatui::crossterm::event::{KeyCode, KeyModifiers};
        let (home, _station, mut studio) = rig("editor");
        studio.dialog = Some(Dialog::Write(Editor::new(
            None,
            "W".into(),
            2,
            String::new(),
        )));
        let none = KeyModifiers::NONE;
        let mut key = |code| studio.editor_key(code, none);
        for c in "Добрый вечер".chars() {
            key(KeyCode::Char(c));
        }
        key(KeyCode::Enter);
        for c in "¿qué?".chars() {
            key(KeyCode::Char(c));
        }
        // Up to the first line, its start, and a word in front.
        key(KeyCode::Up);
        key(KeyCode::Home);
        for c in "¡Hola! ".chars() {
            key(KeyCode::Char(c));
        }
        // To the end of the second line, delete back one.
        key(KeyCode::Down);
        key(KeyCode::End);
        key(KeyCode::Backspace);
        key(KeyCode::Left);
        key(KeyCode::Delete);
        // Tab to the kind, pick by first letter.
        key(KeyCode::Tab);
        key(KeyCode::Char('b'));
        let Handled::Act(crate::studio::Action::Write { kind, text, .. }) =
            studio.editor_key(KeyCode::Char('s'), KeyModifiers::CONTROL)
        else {
            panic!("not saved");
        };
        assert_eq!(kind, "breaking");
        assert_eq!(text, "¡Hola! Добрый вечер\n¿qu");
        std::fs::remove_dir_all(home).unwrap();
    }
}
