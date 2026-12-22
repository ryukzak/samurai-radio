//! The wide screen (from 120 columns; drawn for 170 × 60): a full-width
//! header (no position bar: that is NOW's, [`crate::nowline`]), NOW and the TIMELINE on the left, the JINGLE STUDIO, STATION
//! and LOG on the right, a key bar at the bottom. Settings, write,
//! schedule and the playlist open as centered dialogs. Below 120 columns
//! the compact screen ([`crate::compact_view::draw`]) is used, with the studio as
//! an overlay on `j`.
//!
//! Widths are display widths (`unicode-width`), so Cyrillic, accents and
//! ¡ ¿ line up and wrap.

use std::time::Instant;

use chrono::{DateTime, Local, Utc};
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};
use unicode_width::UnicodeWidthStr;

use crate::app::State;
use crate::compact_view::next_text;
use crate::form::Form;
use crate::jingles::{Jingle, Origin};
use crate::kind::Kind;
use crate::mouse::{self, Pane, Target, hot_line, key_parts};
use crate::schedule::When;
use crate::station::Station;
use crate::status::Status;
use crate::studio::{Dialog, Field, Focus, Menu, Sel, Studio};
use crate::style::{self, BOLD, dim, fit, red};
use crate::timefmt;
use crate::timeline::{self, Plan, Tone};

/// From this many columns the wide screen is drawn.
mod dialogs;
mod studio_panel;

pub use dialogs::draw_dialogs;
pub use studio_panel::draw_studio;

pub const WIDE_FROM: u16 = 120;
/// The left column's width on the wide screen.
pub const LEFT_COLUMNS: u16 = 72;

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

/// Everything the wide screen needs besides the station and studio.
pub struct View<'a> {
    pub form: &'a Form,
    pub now: Instant,
    pub local: DateTime<Local>,
    /// The status files, as last read ([`Status::read`]).
    pub status: &'a Status,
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
    // The day view folds NOW into the header: two more lines.
    let day = station.slots_on();
    let [header, body, keys] = Layout::vertical([
        Constraint::Length(if day { 5 } else { 3 }),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    mouse::add(header, Target::Pane(Pane::Header));
    let badge = studio.voice_queue(view.now).badge();
    draw_header(frame, station, view, badge, header);
    if day {
        return draw_day(frame, station, studio, view, header, body, keys);
    }
    let [left, right] =
        Layout::horizontal([Constraint::Length(LEFT_COLUMNS), Constraint::Min(0)]).areas(body);
    // Left: NOW, TIMELINE, then STATION and LOG; right: the JINGLE STUDIO.
    let [now_area, timeline_area, station_area, log_area] = Layout::vertical([
        Constraint::Length(8),
        Constraint::Min(10),
        Constraint::Length(5 + u16::from(view.status.update.is_some())),
        Constraint::Length(10),
    ])
    .areas(left);
    let studio_area = right;
    let plan = plan_of(station, studio, view);
    mouse::add(now_area, Target::Pane(Pane::Now));
    mouse::add(timeline_area, Target::Pane(Pane::Timeline));
    draw_now(frame, station, &plan, view, now_area);
    if station.slots_on() {
        // The program clock: the RUNDOWN takes the TIMELINE's place.
        crate::schedule_view::draw(
            frame,
            station,
            studio,
            view.local.with_timezone(&Utc),
            timeline_area,
        );
    } else {
        draw_timeline(frame, &plan, studio, timeline_area);
    }
    mouse::add(studio_area, Target::Pane(Pane::Studio));
    mouse::add(station_area, Target::Pane(Pane::Station));
    mouse::add(log_area, Target::Pane(Pane::Log));
    draw_studio(
        frame,
        station,
        studio,
        view,
        studio_area,
        studio.focus == Focus::Studio,
    );
    draw_station(frame, station, studio, view, station_area);
    draw_log(frame, station, studio, log_area);
    draw_keys(frame, keys, station.slots_on());
    draw_dialogs(frame, station, studio, view)
}

/// The day view (program clock on): left the NOW panel and a plain
/// RUNDOWN, one line per item; right the picked row's DETAIL (the JINGLE
/// STUDIO instead while it has the focus), then STATION and LOG.
fn draw_day(
    frame: &mut Frame,
    station: &mut Station,
    studio: &Studio,
    view: &View,
    header: Rect,
    body: Rect,
    keys: Rect,
) -> usize {
    let [left, right] =
        Layout::horizontal([Constraint::Length(LEFT_COLUMNS), Constraint::Min(0)]).areas(body);
    let rundown_area = left;
    // NOW: the header's second and third lines, left of the mixer.
    let inner_w = header.width.saturating_sub(4);
    let mixer_x = header.x + 2 + inner_w.saturating_sub(MIXER_RIGHT);
    let now_area = Rect {
        x: header.x + 2,
        y: header.y + 2,
        // Up to the mixer, with a gap.
        width: mixer_x.saturating_sub(header.x + 2 + 4),
        height: header.height.saturating_sub(3),
    };
    draw_mixer(frame, station, mixer_x, header.y + 2);
    let [detail_area, station_area, log_area] = Layout::vertical([
        Constraint::Min(10),
        Constraint::Length(5 + u16::from(view.status.update.is_some())),
        Constraint::Length(8),
    ])
    .areas(right);
    let utc = view.local.with_timezone(&Utc);
    mouse::add(now_area, Target::Pane(Pane::Now));
    mouse::add(rundown_area, Target::Pane(Pane::Timeline));
    draw_now_small(frame, station, view, now_area);
    crate::day_view::draw_rundown(frame, station, studio, utc, rundown_area);
    if studio.focus == Focus::Studio {
        mouse::add(detail_area, Target::Pane(Pane::Studio));
        draw_studio(frame, station, studio, view, detail_area, true);
    } else {
        mouse::add(detail_area, Target::Pane(Pane::Detail));
        crate::day_view::draw_detail(frame, station, studio, utc, detail_area);
    }
    mouse::add(station_area, Target::Pane(Pane::Station));
    mouse::add(log_area, Target::Pane(Pane::Log));
    draw_station(frame, station, studio, view, station_area);
    draw_log(frame, station, studio, log_area);
    draw_keys(frame, keys, true);
    draw_dialogs(frame, station, studio, view)
}

/// "[Save]": a clickable button's look.
fn button(label: &str) -> Span<'static> {
    Span::styled(
        format!("[{label}]"),
        Style::default().fg(Color::Black).bg(Color::Gray),
    )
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
        Span::styled(format!(" ON AIR · {} ", item.title), style::on_air())
    } else {
        Span::styled(" off air ", dim())
    };
    let clock_text = view.local.format("%H:%M:%S").to_string();
    // ▶ while playing, ⏸ while paused: a click toggles (with the fade).
    let play = if app.paused { "⏸ " } else { "▶ " };
    let mut left = vec![
        (
            Span::styled("SAMURAI RADIO", red().add_modifier(BOLD)),
            None,
        ),
        (Span::raw("   "), None),
    ];
    // The day view: the clock right after the name (the mixer has the right edge).
    let day = area.height >= 5;
    if day {
        left.push((
            Span::styled(clock_text.clone(), Style::default().add_modifier(BOLD)),
            None,
        ));
        left.push((Span::raw("   "), None));
        let utc_now = view.local.with_timezone(&Utc);
        let replay = station.replay.as_ref().map(|r| {
            let b = r
                .behind(std::time::Instant::now(), utc_now)
                .num_seconds()
                .max(0);
            format!(" ⏪ {}:{:02} BEHIND ", b / 60, b % 60)
        });
        let (badge, style): (String, Style) = if let Some(b) = replay {
            (
                b,
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(BOLD),
            )
        } else if app.paused {
            (
                " ⏸ PAUSED ".into(),
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Gray)
                    .add_modifier(BOLD),
            )
        } else {
            (
                " ● ON AIR ".into(),
                Style::default()
                    .fg(Color::White)
                    .bg(Color::Red)
                    .add_modifier(BOLD),
            )
        };
        left.push((
            Span::styled(badge, style),
            station.replay.is_some().then_some(Target::Live),
        ));
        left.push((Span::raw("   "), None));
    }
    if !day {
        left.push((
            Span::styled(play, red().add_modifier(BOLD)),
            Some(Target::PlayPause),
        ));
    }
    // With a program on air its line takes the room of the episode's
    // title (NOW has it) and of the "off air" lamp.
    let program = station
        .slots
        .as_ref()
        .is_some_and(|d| d.program_on_air(view.local.with_timezone(&Utc)).is_some());
    // The day view has the title on the progress line under it.
    if !program && !day {
        left.push((
            Span::styled(app.now_playing(), Style::default().add_modifier(BOLD)),
            None,
        ));
        left.push((Span::raw("   "), None));
    }
    if !day && (!program || station.on_air().is_some()) {
        left.push((lamp, None));
        left.push((Span::raw("   "), None));
    }
    // The day view: a rolling line of the day's headlines instead (below).
    if !day {
        left.extend(crate::schedule_view::header_parts(
            station,
            view.local.with_timezone(&Utc),
        ));
        if let Some(counts) = crate::schedule_view::header_counts(station) {
            left.push((Span::raw("   "), None));
            left.push((
                Span::styled(counts, Style::default().fg(Color::Green)),
                Some(Target::Pane(Pane::Timeline)),
            ));
        }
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
        // The day view says the next slot on its own line (under the day bar).
        if let Some(next) = next_text(station, view.local.with_timezone(&Utc)).filter(|_| !day) {
            left.push((Span::raw("   "), None));
            left.push((Span::styled(next, Style::default().fg(Color::Yellow)), None));
        }
    }
    // The volume slider and the clock on the right (the day view: the
    // mixer's first row, ALL; MUSIC and JINGLES sit under it).
    let mut right = if area.height >= 5 {
        // ALL: the volume and the mute (the station stays on air).
        let mut parts = mixer_row(
            "ALL",
            app.volume,
            station.muted,
            Target::Volume,
            Target::VolumeBar,
        );
        parts.push((
            if station.muted {
                Span::styled(
                    " MUTE ",
                    Style::default()
                        .fg(Color::Black)
                        .bg(Color::Yellow)
                        .add_modifier(BOLD),
                )
            } else {
                Span::styled(" mute ", dim())
            },
            Some(Target::ScheduleKey(KeyCode::Char('m'))),
        ));
        parts
    } else {
        mouse::volume_parts(app.volume, Style::default().fg(Color::Cyan))
    };
    if !day {
        right.push((Span::raw("  "), None));
        right.push((
            Span::styled(clock_text, Style::default().add_modifier(BOLD)),
            None,
        ));
    }
    let right_w = right.iter().map(|(s, _)| s.content.width()).sum::<usize>() as u16;
    let room = top.width.saturating_sub(right_w + 3);
    if day {
        let used: usize = left.iter().map(|(s, _)| s.content.width()).sum();
        let width = (room as usize).saturating_sub(used + 1);
        let text = crate::day_view::ticker(station, view.local.with_timezone(&Utc), view.now);
        let elapsed = std::time::Duration::from_millis(
            view.local.timestamp_millis().rem_euclid(1 << 40) as u64,
        );
        left.push((
            Span::styled(
                crate::nowline::marquee(&text, width, elapsed),
                Style::default().fg(Color::Yellow),
            ),
            None,
        ));
    }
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

/// The mixer's column, from its left edge to the header's right edge: a
/// slider row.
const MIXER_RIGHT: u16 = 30;

/// The mixer's MUSIC and JINGLES rows (ALL is the header's first line).
/// A mixer row; muted: dimmed and not clickable (only the mute button is).
fn mixer_row(
    label: &str,
    value: u32,
    muted: bool,
    label_target: Target,
    bar_target: Target,
) -> Vec<(Span<'static>, Option<Target>)> {
    if !muted {
        return mouse::mixer_parts(
            label,
            value,
            Style::default().fg(Color::Cyan),
            label_target,
            bar_target,
        );
    }
    mouse::mixer_parts(label, value, dim(), label_target, bar_target)
        .into_iter()
        .map(|(s, _)| (s, None))
        .collect()
}

fn draw_mixer(frame: &mut Frame, station: &Station, x: u16, y: u16) {
    let rows = [
        (
            "MUSIC",
            station.settings.music_level,
            crate::mouse::Mix::Music,
        ),
        (
            "JINGLES",
            station.settings.jingle_level,
            crate::mouse::Mix::Jingle,
        ),
    ];
    for (i, (label, level, mix)) in rows.into_iter().enumerate() {
        let area = Rect {
            x,
            y: y + i as u16,
            width: MIXER_RIGHT,
            height: 1,
        };
        let mut parts = mixer_row(
            label,
            (level * 100.).round() as u32,
            station.muted,
            Target::MixLabel(mix),
            Target::MixBar(mix),
        );
        // Under ALL's mute toggle.
        parts.push((Span::raw("      "), None));
        frame.render_widget(Paragraph::new(hot_line(area, parts)), area);
    }
}

/// The day view's NOW, inside the header: two lines. The track and its progress, then the
/// meeting silence or the next jingle (the RUNDOWN and DETAIL say the rest).
fn draw_now_small(frame: &mut Frame, station: &Station, view: &View, area: Rect) {
    let [position, next] =
        Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(area);
    let utc = view.local.with_timezone(&Utc);
    // The day scrubber: today from its first sound to now; the playhead is
    // where the listener is (live: the right end).
    // With a program on air: the program, start to end (the part to come dim).
    let (start, end) = crate::day_bar::range(station, utc);
    let left = format!("{} ", start.with_timezone(&chrono::Local).format("%H:%M"));
    let end_label = crate::day_bar::program_span(station, utc)
        .map(|_| format!(" {}", end.with_timezone(&chrono::Local).format("%H:%M")))
        .unwrap_or_default();
    let at = station
        .replay
        .as_ref()
        .map(|r| r.position(std::time::Instant::now()));
    let right = match at {
        Some(_) => format!(" {} ⏭ LIVE ", view.local.format("%H:%M")),
        None => format!(" {} LIVE", view.local.format("%H:%M")),
    };
    let width =
        (position.width as usize).saturating_sub(left.width() + end_label.width() + right.width());
    let mut spans = vec![Span::styled(left.clone(), dim())];
    spans.extend(crate::day_bar::bar(station, utc, width, at));
    spans.push(Span::styled(end_label.clone(), dim()));
    let live_style = match at {
        Some(_) => Style::default()
            .fg(Color::Black)
            .bg(Color::Yellow)
            .add_modifier(BOLD),
        None => Style::default().fg(Color::Yellow).add_modifier(BOLD),
    };
    spans.push(Span::styled(right.clone(), live_style));
    frame.render_widget(Paragraph::new(Line::from(spans)), position);
    let bar_x = position.x + left.width() as u16;
    crate::mouse::add(
        Rect {
            x: bar_x,
            width: width as u16,
            ..position
        },
        Target::DayBar {
            x: bar_x,
            width: width as u16,
        },
    );
    crate::mouse::add(
        Rect {
            x: bar_x + (width + end_label.width()) as u16,
            width: right.width() as u16,
            ..position
        },
        Target::Live,
    );
    // Time-shifted: what the listener hears, instead of what is next.
    if let (Some(at), Some(r)) = (at, station.replay.as_ref()) {
        let what = match r.spot_now() {
            Some(s) => format!("jingle {}", s.title),
            None => "music".to_string(),
        };
        let line = Line::from(vec![
            Span::styled(
                format!(
                    "⏪ replaying {} ",
                    at.with_timezone(&chrono::Local).format("%H:%M:%S")
                ),
                Style::default().fg(Color::Cyan).add_modifier(BOLD),
            ),
            Span::raw(what),
            Span::styled("  · ←/→ ±1 min · l live · click the bar", dim()),
        ]);
        frame.render_widget(Paragraph::new(line), next);
        return;
    }
    let line = match crate::schedule_view::silence_lines(station, utc, next.width as usize) {
        Some([a, _]) => a,
        None => crate::schedule_view::next_line(station, utc)
            .unwrap_or_else(|| Line::from(Span::styled("no jingle ahead today", dim()))),
    };
    frame.render_widget(Paragraph::new(line), next);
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
    let silence = crate::schedule_view::silence_lines(
        station,
        view.local.with_timezone(&Utc),
        headline.width as usize,
    );
    let silent = silence.is_some();
    if let Some([a, b]) = silence {
        // A meeting's silence: what is held and what comes after it.
        frame.render_widget(Paragraph::new(a), headline);
        frame.render_widget(Paragraph::new(b), next);
    } else {
        crate::nowline::draw_headline(frame, station, headline, view.now);
    }
    let slot_line = crate::schedule_view::next_line(station, view.local.with_timezone(&Utc));
    let next_line = match &plan.next_jingle {
        _ if station.slots_on() => slot_line.unwrap_or_else(|| {
            Line::from(Span::styled(
                "no slot ahead today · a adds one in the RUNDOWN",
                dim(),
            ))
        }),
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
                    timefmt::relative(*at, view.local),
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
    if !silent {
        frame.render_widget(Paragraph::new(next_line), next);
    }
    let episode_line = match &plan.next_episode {
        Some((at, label)) => Line::from(vec![
            Span::raw("next episode "),
            Span::styled(
                timefmt::relative(*at, view.local),
                Style::default().add_modifier(BOLD),
            ),
            Span::styled(format!(" · {label} · {}", at.format("%H:%M")), dim()),
        ]),
        None => Line::from(""),
    };
    frame.render_widget(Paragraph::new(episode_line), episode);
    frame.render_widget(
        Paragraph::new(crate::compact_view::air_line(station, view.now)),
        air,
    );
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

fn draw_station(frame: &mut Frame, station: &Station, studio: &Studio, view: &View, area: Rect) {
    let block = panel("STATION", false);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let width = inner.width.saturating_sub(12) as usize;
    let mut lines = vec![];
    if let Some((text, ok)) = view.status.update.clone() {
        lines.push(Line::from(vec![
            Span::styled(fit("update", 8), Style::default().add_modifier(BOLD)),
            Span::styled(fit(&text, width), if ok { Style::default() } else { red() }),
        ]));
    }
    for track in ["writer", "voice"] {
        let (mut text, ok) = view.status.worker(track).clone();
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

fn draw_keys(frame: &mut Frame, area: Rect, slots: bool) {
    let style = Style::default().fg(Color::Black).bg(Color::Gray);
    let mut spans = vec![];
    // The day view: listening and station keys (the row keys are DETAIL's buttons).
    let clock_keys = [
        ("space", "pause"),
        ("←/→", "time-shift"),
        ("l", "live"),
        ("[/]", "±1 min"),
        ("n", "next song"),
        ("m", "mute"),
        ("+/-", "vol"),
        ("↑/↓", "pick"),
        ("b", "breaking"),
        ("B", "source"),
        ("p", "program"),
        ("s", "settings"),
        ("?", "keys"),
        ("q", "quit"),
    ];
    let keys: &[(&'static str, &str)] = if slots { &clock_keys } else { &FREE_KEYS };
    for (k, what) in keys.iter().copied() {
        spans.extend(key_parts(k, style, mouse::code_of));
        spans.push((Span::raw(format!(" {what}  ")), None));
    }
    frame.render_widget(Paragraph::new(hot_line(area, spans)), area);
}

/// The key bar on the free schedule (no program clock).
const FREE_KEYS: [(&str, &str); 13] = [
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
];

#[cfg(test)]
pub(crate) mod tests;
