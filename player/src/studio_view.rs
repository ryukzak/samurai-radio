//! The wide screen (from 120 columns; drawn for 170 × 60): a full-width
//! header, NOW and the TIMELINE on the left, the JINGLE STUDIO, STATION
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
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Gauge, Paragraph, Wrap};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::State;
use crate::form::Form;
use crate::jingles::{Jingle, Origin};
use crate::schedule::When;
use crate::station::Station;
use crate::studio::{Dialog, Field, Focus, Sel, Studio};
use crate::timeline::{self, Plan, Tone};
use crate::tui::clock;

/// From this many columns the wide screen is drawn.
pub const WIDE_FROM: u16 = 120;
/// The left column's width on the wide screen.
pub const LEFT_COLUMNS: u16 = 82;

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
    let voicing = studio.voicing(view.now);
    timeline::plan(&timeline::Input {
        now: view.local,
        history: &station.history,
        app: &station.app,
        on_air: station.on_air(),
        between: station.between_tracks(),
        schedule: &station.schedule,
        jingles: &studio.list,
        voicing: &voicing,
        episodes_ahead: 3,
    })
}

/// The wide screen. Returns the playlist dialog's visible rows (0 when it
/// is closed), for paging.
pub fn draw_wide(frame: &mut Frame, station: &mut Station, studio: &Studio, view: &View) -> usize {
    let [header, body, keys] = Layout::vertical([
        Constraint::Length(4),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    draw_header(frame, station, view, header);
    let [left, right] =
        Layout::horizontal([Constraint::Length(LEFT_COLUMNS), Constraint::Min(0)]).areas(body);
    let [now_area, timeline_area] =
        Layout::vertical([Constraint::Length(8), Constraint::Min(0)]).areas(left);
    let plan = plan_of(station, studio, view);
    draw_now(frame, station, &plan, view, now_area);
    draw_timeline(frame, &plan, studio, timeline_area);
    let [studio_area, station_area, log_area] = Layout::vertical([
        Constraint::Min(12),
        Constraint::Length(5),
        Constraint::Length(10),
    ])
    .areas(right);
    draw_studio(
        frame,
        station,
        studio,
        view.now,
        studio_area,
        studio.focus == Focus::Studio,
    );
    draw_station(frame, station, studio, view, station_area);
    draw_log(frame, station, log_area);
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
    match &studio.dialog {
        Some(Dialog::Settings) => {
            let r = centered(area, 124, 44);
            crate::settings_view::draw_in(frame, r, view.form, station, view.now);
        }
        Some(Dialog::Playlist) => {
            let r = centered(area, 110, 40);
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
                // kind field has focus.
                let mut v = vec![Span::styled("kind: ", dim())];
                for (i, k) in crate::jingles::KINDS.iter().enumerate() {
                    let on = i == ed.kind % crate::jingles::KINDS.len();
                    let style = match (on, ed.field == Field::Kind) {
                        (true, true) => Style::default().add_modifier(Modifier::REVERSED | BOLD),
                        (true, false) => Style::default().add_modifier(BOLD | Modifier::UNDERLINED),
                        _ => dim(),
                    };
                    v.push(Span::styled(
                        if on {
                            format!("‹ {k} ›")
                        } else {
                            format!("  {k}  ")
                        },
                        style,
                    ));
                    v.push(Span::raw(" "));
                }
                v.push(Span::styled(
                    if ed.field == Field::Kind {
                        "  ←/→ or first letter"
                    } else {
                        "  tab to change"
                    },
                    dim(),
                ));
                Line::from(v)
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
            frame.render_widget(
                Paragraph::new(vec![
                    Line::from(Span::styled(
                        format!("{} characters · the script is written to scripts/ (text only until voiced)", ed.text.chars().count()),
                        dim(),
                    )),
                    Line::from(Span::styled(hint, Style::default().add_modifier(BOLD))),
                ]),
                help,
            );
        }
        Some(Dialog::Schedule(p)) => {
            let r = centered(area, 64, 11);
            frame.render_widget(Clear, r);
            let block = panel(&format!("SCHEDULE {}", p.title), true);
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
                Line::from(""),
            ];
            if let Some(e) = &p.error {
                lines.push(Line::from(Span::styled(e.clone(), red())));
            } else {
                lines.push(Line::from(""));
            }
            lines.push(Line::from(Span::styled(
                "↑/↓ choose · ←/→ or digits minutes · type HH:MM · enter schedule · esc cancel",
                dim(),
            )));
            frame.render_widget(
                Paragraph::new(lines).wrap(Wrap { trim: false }),
                inner.inner(ratatui::layout::Margin::new(1, 0)),
            );
        }
        Some(Dialog::Overlay) => {
            let r = area.inner(ratatui::layout::Margin::new(1, 1));
            frame.render_widget(Clear, r);
            draw_studio(frame, station, studio, view.now, r, true);
        }
        None => {}
    }
    0
}

/// How many rows `text` takes wrapped at `width` (roughly, by words).
fn wrapped_height(text: &str, width: usize) -> usize {
    text.split('\n')
        .map(|l| (l.width() + 1).div_ceil(width).max(1))
        .sum()
}

fn draw_header(frame: &mut Frame, station: &Station, view: &View, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(red());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [top, bar] = Layout::vertical([Constraint::Length(1), Constraint::Length(1)])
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
    let mut left = vec![
        Span::styled("SAMURAI RADIO", red().add_modifier(BOLD)),
        Span::raw("   "),
        Span::styled("▶ ", red().add_modifier(BOLD)),
        Span::styled(app.now_playing(), Style::default().add_modifier(BOLD)),
        Span::raw("   "),
        lamp,
        Span::raw("   "),
        Span::styled(
            mode,
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(BOLD),
        ),
    ];
    if let Some(next) = next_text(station) {
        left.push(Span::raw("   "));
        left.push(Span::styled(next, Style::default().fg(Color::Yellow)));
    }
    frame.render_widget(Paragraph::new(Line::from(left)), top);
    frame.render_widget(
        Paragraph::new(Span::styled(
            clock_text,
            Style::default().add_modifier(BOLD),
        ))
        .alignment(Alignment::Right),
        top,
    );
    let total = app.duration.map(clock).unwrap_or_else(|| "--:--".into());
    frame.render_widget(
        Gauge::default()
            .gauge_style(Style::default().fg(Color::Red).bg(Color::Black))
            .ratio(app.ratio())
            .label(format!("{} / {}", clock(app.position), total)),
        bar,
    );
}

fn draw_now(frame: &mut Frame, station: &Station, plan: &Plan, view: &View, area: Rect) {
    let block = panel("NOW", false);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let app = &station.app;
    let [state, title, bar, next, air, _] = Layout::vertical([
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
        Span::styled(label, Style::default().fg(color).add_modifier(BOLD)),
        Span::raw(format!("   vol {}", app.volume)),
    ];
    if !app.single_url {
        spans.push(Span::styled(format!("   {}", app.place_text()), dim()));
    }
    if let Some(note) = app.flash(view.now) {
        spans.push(Span::raw("   "));
        spans.push(Span::styled(
            note.to_string(),
            Style::default()
                .fg(Color::Black)
                .bg(Color::Yellow)
                .add_modifier(BOLD),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), state);
    frame.render_widget(
        Paragraph::new(Span::styled(
            app.now_playing(),
            Style::default().add_modifier(BOLD),
        )),
        title,
    );
    let total = app.duration.map(clock).unwrap_or_else(|| "--:--".into());
    frame.render_widget(
        Gauge::default()
            .gauge_style(Style::default().fg(Color::Red).bg(Color::Black))
            .ratio(app.ratio())
            .label(format!("{} / {}", clock(app.position), total)),
        bar,
    );
    let next_line = match &plan.next_jingle {
        Some((at, title)) => {
            let secs = (*at - view.local).num_seconds().max(0);
            let when = if secs < 60 {
                format!("{secs} s")
            } else {
                format!("{} min", (secs + 30) / 60)
            };
            Line::from(vec![
                Span::raw("next jingle in "),
                Span::styled(when, Style::default().add_modifier(BOLD)),
                Span::styled(format!(" · {title} · {}", at.format("%H:%M")), dim()),
            ])
        }
        None => Line::from(Span::styled(
            "nothing scheduled · j studio, then t to schedule or enter to air now",
            dim(),
        )),
    };
    frame.render_widget(Paragraph::new(next_line), next);
    frame.render_widget(Paragraph::new(crate::tui::air_line(station, view.now)), air);
}

fn draw_timeline(frame: &mut Frame, plan: &Plan, studio: &Studio, area: Rect) {
    let block = panel("TIMELINE", studio.focus == Focus::Timeline);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let mut lines: Vec<Line> = vec![];
    let mut current_line = 0;
    for (i, row) in plan.rows.iter().enumerate() {
        if i == plan.current {
            current_line = lines.len();
        }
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
        lines.push(Line::from(vec![
            Span::styled(format!("{time} "), time_style),
            Span::styled(format!("{mark}{}", row.text), style),
        ]));
        if let Some(d) = &row.detail {
            lines.push(Line::from(Span::styled(
                format!("         “{d}”"),
                dim().add_modifier(Modifier::ITALIC),
            )));
        }
    }
    let height = inner.height as usize;
    let past_room = (height / 4).max(1);
    let default_top = current_line.saturating_sub(past_room) as i64;
    let max_top = lines.len().saturating_sub(1) as i64;
    let top = (default_top - i64::from(studio.timeline_scroll)).clamp(0, max_top.max(0)) as u16;
    frame.render_widget(Paragraph::new(lines).scroll((top, 0)), inner);
}

/// "voiced 0:11", "⠋ voicing 4 s", "text only - press v".
fn state_of(j: &Jingle, studio: &Studio, now: Instant) -> (String, Style) {
    if let Some(d) = j.duration() {
        return (
            format!("voiced {}", clock(d)),
            Style::default().fg(Color::Green),
        );
    }
    match studio.jobs.rendering().get(&j.id) {
        Some(since) => (
            format!(
                "{} voicing {} s",
                spinner(now, *since),
                now.saturating_duration_since(*since).as_secs()
            ),
            Style::default().fg(Color::Yellow),
        ),
        None => (
            "text only - press v".into(),
            Style::default().fg(Color::Magenta),
        ),
    }
}

/// The studio panel: schedule, jingles, the selected text, key hints.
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
    let schedule_rows = entries.len().max(1) as u16 + 1;
    let text_rows = (inner.height / 3).clamp(4, 12);
    let [sched, _, list, sep, text, jobs, hints] = Layout::vertical([
        Constraint::Length(schedule_rows),
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(text_rows),
        Constraint::Length(2),
        Constraint::Length(2),
    ])
    .horizontal_margin(1)
    .areas(inner);
    let width = inner.width.saturating_sub(2) as usize;
    let index = studio.index(station);
    let rows = studio.rows(station);
    let selected = index.and_then(|i| rows.get(i).cloned());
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
            "  nothing scheduled · t on a jingle: after this track, in N min, at HH:MM",
            dim(),
        )));
    }
    for e in entries {
        let on = selected == Some(Sel::Entry(e.n));
        let when = match e.when {
            When::AfterTrack => "after this track".to_string(),
            When::At { at } => format!(
                "at {} ({})",
                at.with_timezone(&Local).format("%H:%M:%S"),
                e.said
            ),
        };
        let j = studio.find(&e.jingle);
        let (state, _) = j
            .map(|j| state_of(j, studio, now))
            .unwrap_or(("missing".into(), dim()));
        let text = format!(
            "{}{} · {} · {} · {}",
            if on { "▸ " } else { "  " },
            fit(&when, 30).trim_end(),
            e.kind,
            e.title,
            state
        );
        lines.push(Line::from(Span::styled(fit(&text, width), sel_style(on))));
    }
    frame.render_widget(Paragraph::new(lines), sched);

    // JINGLES
    let [list_title, list_rows] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(list);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(
                format!("JINGLES ({})", studio.list.len()),
                Style::default().add_modifier(BOLD),
            ),
            Span::styled("  newest first · library last", dim()),
        ])),
        list_title,
    );
    let visible = list_rows.height as usize;
    let sel_jingle = match &selected {
        Some(Sel::Jingle(k)) => studio.list.iter().position(|j| &j.key == k),
        _ => None,
    };
    let top = match sel_jingle {
        Some(i) if i >= visible => i + 1 - visible,
        _ => 0,
    };
    let state_w = 22;
    let kind_w = 11;
    let title_w = width.saturating_sub(state_w + kind_w + 3);
    let mut lines = vec![];
    if studio.list.is_empty() {
        lines.push(Line::from(Span::styled(
            "  no jingles yet · g git news · i intro · w write your own",
            dim(),
        )));
    }
    for (i, j) in studio.list.iter().enumerate().skip(top).take(visible) {
        let on = sel_jingle == Some(i);
        let (state, state_style) = state_of(j, studio, now);
        let mut title = j.title.clone();
        if j.origin == Origin::Library {
            title.push_str(" (library)");
        }
        lines.push(Line::from(vec![
            Span::styled(if on { "▸ " } else { "  " }, sel_style(on)),
            Span::styled(fit(&j.kind, kind_w), sel_style(on).fg(Color::Cyan)),
            Span::styled(fit(&title, title_w), sel_style(on)),
            Span::raw(" "),
            Span::styled(fit(&state, state_w), state_style),
        ]));
    }
    frame.render_widget(Paragraph::new(lines), list_rows);
    frame.render_widget(Paragraph::new(Span::styled("─".repeat(width), dim())), sep);

    // The selected item's text.
    let lines = match studio.selected_jingle(station) {
        Some(j) => {
            let mut v = vec![Line::from(vec![
                Span::styled(
                    format!("{} · {} ", j.kind, j.title),
                    Style::default().add_modifier(BOLD),
                ),
                Span::styled(format!("· {}", j.id), dim()),
            ])];
            v.extend(j.text.split('\n').map(|l| Line::from(l.to_string())));
            v
        }
        None => vec![Line::from(Span::styled(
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
    let key = |k: &'static str| Span::styled(k, Style::default().add_modifier(BOLD));
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                key("enter"),
                Span::raw(" air now  "),
                key("t"),
                Span::raw(" schedule  "),
                key("v"),
                Span::raw(" voice  "),
                key("e"),
                Span::raw(" edit  "),
                key("x"),
                Span::raw(" delete/unschedule"),
            ]),
            Line::from(vec![
                key("g"),
                Span::raw(" git news  "),
                key("i"),
                Span::raw(" intro  "),
                key("w"),
                Span::raw(" write  "),
                key("↑/↓"),
                Span::raw(" choose  "),
                key("esc"),
                Span::raw(" back"),
            ]),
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
    let message = v["message"].as_str().unwrap_or("");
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
    for track in ["writer", "voice"] {
        let (mut text, ok) = worker_line(view.home, track, utc);
        let running: Vec<String> = studio
            .jobs
            .summary(view.now)
            .into_iter()
            .filter(|s| {
                let writer = s.starts_with("git-news") || s.starts_with("intro");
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

fn draw_log(frame: &mut Frame, station: &Station, area: Rect) {
    let block = panel("LOG", false);
    let inner = block.inner(area).inner(ratatui::layout::Margin::new(1, 0));
    frame.render_widget(block, area);
    let n = inner.height as usize;
    let width = (inner.width as usize).max(1);
    // Newest last; long lines wrap, so take as many as fit wrapped.
    let mut used = 0;
    let mut lines: Vec<Line> = vec![];
    for (at, text) in station.log_lines.iter().rev() {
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
    let key = |k: &'static str| Span::styled(k, Style::default().fg(Color::Black).bg(Color::Gray));
    let mut spans = vec![];
    for (k, what) in [
        ("space", "play/pause"),
        ("←/→", "-30s/+30s"),
        ("n/b", "next/prev episode"),
        ("+/-", "volume"),
        ("p", "playlist"),
        ("j", "studio"),
        ("tab", "focus"),
        ("↑/↓", "scroll/choose"),
        ("s", "settings"),
        ("q", "quit"),
    ] {
        spans.push(key(k));
        spans.push(Span::raw(format!(" {what}  ")));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

#[cfg(test)]
mod tests {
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
            "♪ aside · written by hand · in 12 min · text only - press v",
            "“¡Buenas noches, señoras y señores! ¿Listos para la música?”",
            "#78 continues from 35:",
            "♪ station_id · station-id · after this track · voiced 0:02 (library)",
            "#77 Artist 77 (1:01:17)",
            "JINGLE STUDIO",
            "SCHEDULE (2)",
            "JINGLES (2)",
            "station-id (library)",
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
        // Every row is exactly 170 columns wide (wide characters counted).
        for line in s.lines() {
            assert_eq!(line.width(), 170, "{line}");
        }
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
            "‹ breaking ›",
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
        let Handled::Act(crate::studio::Action::Write { kind, text }) =
            studio.editor_key(KeyCode::Char('s'), KeyModifiers::CONTROL)
        else {
            panic!("not saved");
        };
        assert_eq!(kind, "breaking");
        assert_eq!(text, "¡Hola! Добрый вечер\n¿qu");
        std::fs::remove_dir_all(home).unwrap();
    }
}
