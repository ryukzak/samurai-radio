//! The day view (wide screen, program clock on): a plain RUNDOWN on the
//! left, one line per item (music, jingles, meetings), with a scrollbar,
//! and a DETAIL pane on the right for the picked row: the mix, the
//! jingle's text, how it is written and voiced, what it is written from.

use std::time::Instant;

use chrono::{DateTime, Local, TimeDelta, Utc};
use ratatui::Frame;
use ratatui::layout::{Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState, Wrap,
};
use serde_json::Value;
use unicode_width::UnicodeWidthStr;

use crate::mouse::{self, Target};
use crate::schedule_view::{glyph_style, handoff_source, how_it_airs, kind_color, live};
use crate::slots::program::Block as RBlock;
use crate::slots::{Slot, SlotState};
use crate::station::{How, Past, Station};
use crate::studio::{Focus, Studio};
use crate::style::{BOLD, dim, fit};
use crate::timefmt::clock;

/// One rundown row. `key` names what it is (see [`Row::slot_id`]);
/// rows without a key (the "now" rule) cannot be picked.
pub struct Row {
    pub key: Option<String>,
    pub at: DateTime<Utc>,
    pub what: What,
}

/// What a row stands for.
#[derive(Clone)]
pub enum What {
    Slot(String),
    /// A mix that played today (an index into the station's history).
    Played(usize),
    /// The mix on now.
    OnNow,
    /// Music still to come: a time interval (between jingles, after a meeting),
    /// not a song; the songs are in DETAIL.
    Music {
        until: Option<DateTime<Utc>>,
    },
    Meeting(String),
    /// Merge news being written or voiced (no slot yet).
    Merge(String),
    /// A jingle on air that has no slot (the studio, the library).
    Airing(String),
    Now,
    /// The program on air (or none): pinned at the top of the RUNDOWN,
    /// its DETAIL the program form (program_form.rs).
    Program,
}

impl Row {
    pub fn slot_id(&self) -> Option<&str> {
        match &self.what {
            What::Slot(id) => Some(id),
            _ => None,
        }
    }
}

fn hm(t: DateTime<Utc>) -> String {
    t.with_timezone(&Local).format("%H:%M").to_string()
}

/// The short tag of a slot: NEWS, ID, WEATHER, REMIND, …
pub fn tag(s: &Slot) -> &'static str {
    match (s.kind.as_str(), s.routine.as_deref()) {
        ("news", _) => "NEWS",
        ("breaking", _) => "BREAKING",
        ("retro", _) => "RETRO",
        (_, Some("station_id" | "time_check")) => "ID",
        (_, Some("weather")) => "WEATHER",
        (_, Some("meeting_before" | "reminder")) => "REMIND",
        (_, Some("meeting_after")) => "WELCOME",
        (_, Some("sign_on")) => "SIGN-ON",
        (_, Some("sign_off")) => "SIGN-OFF",
        (_, Some("tease")) => "LATER",
        (_, Some("day_retro" | "week_retro")) => "RETRO",
        _ => "JINGLE",
    }
}

/// The few words after the tag.
fn title(s: &Slot) -> String {
    if s.state == SlotState::Skipped || s.reason.is_some() && s.state.closed() {
        return s.summary();
    }
    s.headline
        .clone()
        .or_else(|| s.label.clone())
        .or_else(|| s.brief.clone())
        .unwrap_or_else(|| match s.routine.as_deref() {
            Some("station_id" | "time_check") => "station id + time".into(),
            Some("weather") => "repo & CI weather".into(),
            Some("meeting_before" | "reminder") => "meeting reminder".into(),
            Some("meeting_after") => "welcome back".into(),
            Some("sign_off") => "sign-off".into(),
            _ if s.kind == "news" => "news, if there is any".into(),
            _ => String::new(),
        })
}

/// The slot whose jingle is on air now, if any.
pub fn airing_slot(station: &Station) -> Option<String> {
    let item = station.on_air()?;
    let script = item.ready.as_ref().map(|r| r.segment.script_id.clone());
    station.slots.as_ref()?.slots().iter().find_map(|s| {
        let hit = s.segment_id.as_deref() == Some(item.id.as_str())
            || (script.is_some() && s.script_id == script);
        hit.then(|| s.id.clone())
    })
}

/// The slot whose own recording plays now as a preview (a replay of an
/// aired slot, a listen to one not aired yet), matched by its audio file:
/// its row is marked in place, nothing goes under the "now" line.
pub fn previewing_slot(station: &Station, studio: &Studio) -> Option<String> {
    let item = station.on_air()?;
    if item.how != How::Preview {
        return None;
    }
    station.slots.as_ref()?.slots().iter().find_map(|s| {
        let j = crate::slots::migrate::jingle_for(s, &studio.list)?;
        (j.ready.as_ref()?.audio_path == item.audio).then(|| s.id.clone())
    })
}

/// The day's rows in time order, and the index of the "now" rule.
pub fn rows(station: &Station, studio: &Studio, utc: DateTime<Utc>) -> (Vec<Row>, usize) {
    let mut items: Vec<(DateTime<Utc>, u8, What)> = vec![];
    let hide = studio.slot_hide_past;
    let local = utc.with_timezone(&Local);
    // The jingle on air now sits under the "now" line, whatever its time
    // (a slot's own replay or listen: marked in its place instead).
    let on_air = station.on_air();
    let airing_slot = airing_slot(station);
    let previewing = previewing_slot(station, studio).is_some();
    match (&airing_slot, on_air) {
        (Some(id), _) => items.push((utc, 3, What::Slot(id.clone()))),
        (None, Some(item)) if !previewing => items.push((utc, 3, What::Airing(item.title.clone()))),
        _ => {}
    }
    if let Some(desk) = &station.slots {
        if let Some(day) = desk.day.as_ref() {
            for b in &day.blocks {
                if (hide && b.ends_at < utc) || !b.silence() {
                    continue;
                }
                items.push((b.starts_at, 1, What::Meeting(b.id.clone())));
            }
        }
        for s in desk.slots() {
            if hide && s.state.closed() && s.at < utc {
                continue;
            }
            if airing_slot.as_deref() == Some(s.id.as_str()) {
                continue;
            }
            // Late but still open (being written, voiced, waiting to air): under the now
            // line, with the rest of what is still to come.
            let place = if !s.state.closed() && s.at <= utc {
                (utc, 5)
            } else {
                (s.at, 1)
            };
            items.push((place.0, place.1, What::Slot(s.id.clone())));
        }
    }
    let day_start = local
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|t| t.and_local_timezone(Local).earliest())
        .map(|t| t.with_timezone(&Utc))
        .unwrap_or(utc);
    // Music in the history: back-to-back entries of the same piece (a restart, a pause)
    // are one row; the run still playing shows once, as the activity under "now".
    if !hide {
        let mut runs: Vec<(usize, DateTime<Utc>, u32)> = vec![];
        let mut open = false;
        for (i, p) in station.history.iter().enumerate() {
            match p {
                Past::Music {
                    started, number, ..
                } => {
                    let started = started.with_timezone(&Utc);
                    // One row per stretch of music (until a jingle), whatever songs.
                    if !open {
                        runs.push((i, started, *number));
                    } else if let Some(last) = runs.last_mut() {
                        last.2 = *number;
                    }
                    open = true;
                }
                Past::Jingle { .. } => open = false,
                Past::Pause { .. } => {}
            }
        }
        let playing_now = open && !station.app.episodes.is_empty();
        if playing_now {
            runs.pop();
        }
        for (i, started, _) in runs {
            if started >= day_start {
                items.push((started, 0, What::Played(i)));
            }
        }
    }
    items.push((utc, 2, What::Now));
    for text in &station.asap.placeholders {
        items.push((utc, 2, What::Merge(text.clone())));
    }
    let app = &station.app;
    if !app.episodes.is_empty() {
        items.push((utc, 4, What::OnNow));
        // After each jingle and meeting to come, music until the next one.
        let (starts, _) = music_bounds(station, utc);
        for t in starts {
            items.push((
                t,
                6,
                What::Music {
                    until: music_until(station, utc, t),
                },
            ));
        }
    }
    items.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    // The PROGRAM row first (the RUNDOWN pins it at the top).
    if let Some(desk) = &station.slots {
        let at = desk.program_on_air(utc).map_or(utc, |p| p.started_at);
        items.insert(0, (at, 0, What::Program));
    }
    let mut now_at = 0;
    let rows = items
        .into_iter()
        .enumerate()
        .map(|(i, (at, _, what))| {
            let key = match &what {
                What::Slot(id) => Some(format!("slot:{id}")),
                What::Played(i) => Some(format!("played:{i}")),
                What::OnNow => Some("onnow".into()),
                What::Music { .. } => Some(format!("music:{}", at.timestamp())),
                What::Meeting(id) => Some(format!("block:{id}")),
                What::Merge(t) => Some(format!("merge:{t}")),
                What::Airing(t) => Some(format!("airing:{t}")),
                What::Program => Some(crate::program_form::ROW.into()),
                What::Now => {
                    now_at = i;
                    None
                }
            };
            // A slot shows its own time wherever it sits.
            let at = match &what {
                What::Slot(id) => station
                    .slots
                    .as_ref()
                    .and_then(|d| d.slot(id))
                    .map_or(at, |s| s.at),
                _ => at,
            };
            Row { key, at, what }
        })
        .collect();
    (rows, now_at)
}

/// The picked row's key: the user's pick, else the picked slot, else the
/// mix on now.
pub fn picked(rows: &[Row], studio: &Studio) -> Option<String> {
    let has = |k: &str| rows.iter().any(|r| r.key.as_deref() == Some(k));
    if let Some(k) = &studio.row_pick
        && has(k)
    {
        return Some(k.clone());
    }
    if let Some(id) = &studio.slot_pick {
        let k = format!("slot:{id}");
        if has(&k) {
            return Some(k);
        }
    }
    rows.iter()
        .find(|r| matches!(r.what, What::OnNow))
        .and_then(|r| r.key.clone())
}

fn block_of<'a>(station: &'a Station, id: &str) -> Option<&'a RBlock> {
    station
        .slots
        .as_ref()?
        .day
        .as_ref()?
        .blocks
        .iter()
        .find(|b| b.id == id)
}

/// One row as one line: `▸14:07 ● NEWS     Merged: program presets   Ke`.
fn line(
    station: &Station,
    studio: &Studio,
    row: &Row,
    picked: bool,
    utc: DateTime<Utc>,
    width: usize,
) -> Line<'static> {
    // A slot replayed (or listened to) now: marked in its place.
    let previewing = previewing_slot(station, studio);
    let past = match &row.what {
        What::Slot(id) if previewing.as_ref() == Some(id) => false,
        What::Slot(id) => station
            .slots
            .as_ref()
            .and_then(|d| d.slot(id))
            .is_some_and(|s| s.state.closed() && s.at < utc),
        What::OnNow | What::Now | What::Program => false,
        _ => row.at < utc,
    };
    let base = if picked {
        Style::default().add_modifier(Modifier::REVERSED)
    } else if past {
        dim()
    } else {
        Style::default()
    };
    let mark = if picked { "▸" } else { " " };
    let time = Span::styled(
        format!("{mark}{} ", hm(row.at)),
        if past || picked {
            base
        } else {
            base.fg(Color::Cyan)
        },
    );
    let tagged = |glyph: &str, gstyle: Style, tag: &str, tstyle: Style, rest: String| {
        let head = format!("{tag:<9}");
        let used = 7 + 2 + head.width();
        // The picked row is one plain reversed bar (no coloured blocks in it).
        let (g, t) = if picked {
            (base, base.add_modifier(BOLD))
        } else {
            (gstyle.patch(base), tstyle.patch(base))
        };
        Line::from(vec![
            time.clone(),
            Span::styled(format!("{glyph} "), g),
            Span::styled(head, t),
            Span::styled(fit(&rest, width.saturating_sub(used)), base),
        ])
    };
    let music = Style::default().fg(Color::Green);
    match &row.what {
        What::Program => {
            let magenta = Style::default().fg(Color::Magenta).add_modifier(BOLD);
            let Some(desk) = station.slots.as_ref() else {
                return Line::default();
            };
            let on = desk.program_on_air(utc).is_some();
            let mut l = tagged(
                if on { "▶" } else { " " },
                magenta,
                "PROGRAM",
                magenta,
                crate::program_form::row_text(desk, utc),
            );
            if !on {
                // No time: nothing started.
                l.spans[0] = Span::styled(
                    format!("{mark}      "),
                    if picked { base } else { Style::default() },
                );
            }
            l
        }
        What::Now => {
            let label = match station.silence() {
                Some(_) => format!(" ── now {} · meeting silence ", hm(utc)),
                None => format!(" ── now {} ", hm(utc)),
            };
            let rule = "─".repeat(width.saturating_sub(label.width()));
            Line::from(Span::styled(
                format!("{label}{rule}"),
                Style::default().fg(Color::Green).add_modifier(BOLD),
            ))
        }
        What::Played(i) => tagged(
            "✓",
            dim(),
            "music",
            dim(),
            played_span(station, *i)
                .map(|(a, b)| minutes(b - a))
                .unwrap_or_default(),
        ),
        What::Airing(title) => tagged(
            "▶",
            Style::default().fg(Color::Red).add_modifier(BOLD),
            "JINGLE",
            Style::default().fg(Color::Red).add_modifier(BOLD),
            format!("{title} · on air"),
        ),
        What::OnNow if station.on_air().is_some() => {
            let what = match previewing
                .as_deref()
                .and_then(|id| station.slots.as_ref()?.slot(id))
            {
                Some(s) if s.state == SlotState::Aired => "under the replay, back after it",
                Some(_) => "under the listen, back after it",
                None => "under the jingle, back after it",
            };
            tagged("♪", music, "music", music, what.into())
        }
        What::OnNow if station.silence().is_none() && !station.between_tracks() => {
            let glyph = if station.app.paused { "⏸" } else { "▶" };
            let until = music_until(station, utc, utc)
                .map(|u| format!("{} more · until {}", minutes(u - utc), hm(u)))
                .unwrap_or_default();
            tagged(glyph, music.add_modifier(BOLD), "music", music, until)
        }
        What::OnNow => {
            let what = if station.silence().is_some() {
                "paused for the meeting"
            } else if station.between_tracks() {
                "between tracks"
            } else {
                "on air"
            };
            tagged("▶", music.add_modifier(BOLD), "music", music, what.into())
        }
        What::Music { until } => tagged(
            "♪",
            music,
            "music",
            music,
            until
                .map(|u| format!("{} · until {}", minutes(u - row.at), hm(u)))
                .unwrap_or_default(),
        ),
        What::Merge(text) => tagged(
            "◐",
            Style::default().fg(Color::Yellow),
            "NEWS",
            Style::default().fg(Color::Cyan).add_modifier(BOLD),
            text.clone(),
        ),
        What::Meeting(id) => {
            let (name, until) = block_of(station, id)
                .map(|b| (b.name(), hm(b.ends_at)))
                .unwrap_or_default();
            tagged(
                "■",
                Style::default().fg(Color::Red),
                "MEETING",
                Style::default().fg(Color::Red).add_modifier(BOLD),
                format!("{name} · until {until}"),
            )
        }
        What::Slot(id) => {
            let Some(s) = station.slots.as_ref().and_then(|d| d.slot(id)) else {
                return Line::default();
            };
            let replay = (previewing.as_deref() == Some(s.id.as_str())).then(|| {
                if s.state == SlotState::Aired {
                    "replaying"
                } else {
                    "listening"
                }
            });
            let red = Style::default().fg(Color::Red).add_modifier(BOLD);
            let lv = replay.map(|text| crate::schedule_view::Live {
                glyph: "▶",
                text: text.into(),
                style: red,
            });
            let lv = lv.or_else(|| live(s, studio, utc)).or_else(|| {
                (airing_slot(station).as_deref() == Some(s.id.as_str())).then(|| {
                    crate::schedule_view::Live {
                        glyph: "▶",
                        text: "on air".into(),
                        style: Style::default().fg(Color::Red).add_modifier(BOLD),
                    }
                })
            });
            let (glyph, gstyle) = lv
                .as_ref()
                .map_or((s.state.glyph(), glyph_style(s.state)), |l| {
                    (l.glyph, l.style)
                });
            // An open slot past its time: late, and how late.
            let late = (!s.state.closed() && s.at < utc && lv.is_none())
                .then(|| (utc - s.at).num_minutes().max(1));
            let rest = match (late, replay) {
                // First, so a long title never cuts it off (as "late").
                (_, Some(how)) => format!("{how} · {}", title(s)),
                (Some(m), None) => format!("late {m} min · {}", title(s)),
                (None, None) => title(s),
            };
            // The reader's chip (docs/cast-design.md 9.1): the call name
            // ("Hanzō"), a duet "Han+Gog", "•" when pinned, hand-off arrows.
            let taken = handoff_source(station, &s.id).is_some();
            let (who, who_style) =
                crate::schedule_view::speaker_chip(s, station.cast(), taken).unwrap_or_default();
            let mut l = tagged(
                glyph,
                gstyle,
                tag(s),
                Style::default().fg(kind_color(s)).add_modifier(BOLD),
                rest,
            );
            if !who.is_empty() {
                // The reader at the right edge.
                let used: usize = l.spans.iter().map(|x| x.content.width()).sum();
                let room = width.saturating_sub(who.width() + 1);
                if used > room {
                    let last = l
                        .spans
                        .pop()
                        .map(|x| x.content.to_string())
                        .unwrap_or_default();
                    let keep = room.saturating_sub(used - last.width());
                    // Without fit's padding: "…" only when text is cut.
                    l.spans.push(Span::styled(fit(last.trim_end(), keep), base));
                }
                let used: usize = l.spans.iter().map(|x| x.content.width()).sum();
                l.spans.push(Span::styled(
                    format!(
                        "{}{who}",
                        " ".repeat(width.saturating_sub(used + who.width()))
                    ),
                    base.patch(who_style),
                ));
            }
            l
        }
    }
}

/// The RUNDOWN: one line per item, the picked one highlighted, a
/// scrollbar on the right edge.
pub fn draw_rundown(
    frame: &mut Frame,
    station: &Station,
    studio: &Studio,
    utc: DateTime<Utc>,
    area: Rect,
) {
    let focused = studio.focus == Focus::Timeline;
    let style = if focused {
        Style::default().fg(Color::Yellow)
    } else {
        dim()
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(if focused {
            BorderType::Thick
        } else {
            BorderType::Rounded
        })
        .border_style(style)
        .title(Span::styled(
            format!(" {} ", crate::schedule_view::title(station, utc)),
            Style::default()
                .fg(if focused { Color::Yellow } else { Color::Red })
                .add_modifier(BOLD),
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 2 || inner.width < 20 {
        return;
    }
    // The button on the bottom border: b, the breaking panel (air now,
    // where it comes from).
    let label = " b breaking ";
    let button = Rect {
        x: area.x + 2,
        y: area.y + area.height - 1,
        width: (label.width() as u16).min(area.width.saturating_sub(4)),
        height: 1,
    };
    frame.render_widget(
        Paragraph::new(Span::styled(
            label,
            Style::default()
                .fg(Color::Black)
                .bg(Color::Red)
                .add_modifier(BOLD),
        )),
        button,
    );
    mouse::add(
        button,
        Target::ScheduleKey(ratatui::crossterm::event::KeyCode::Char('b')),
    );
    // P: the Programs panel (pick, start, set up the day's program).
    let label = " p program ";
    let prog = Rect {
        x: button.x + button.width + 1,
        y: button.y,
        width: (label.width() as u16).min(area.width.saturating_sub(button.width + 6)),
        height: 1,
    };
    frame.render_widget(
        Paragraph::new(Span::styled(
            label,
            Style::default()
                .fg(Color::Black)
                .bg(Color::Gray)
                .add_modifier(BOLD),
        )),
        prog,
    );
    mouse::add(
        prog,
        Target::ScheduleKey(ratatui::crossterm::event::KeyCode::Char('p')),
    );
    // One column for the scrollbar.
    let width = inner.width.saturating_sub(1) as usize;
    let (mut rows, mut now_at) = rows(station, studio, utc);
    let pick = picked(&rows, studio);
    // The PROGRAM row: pinned on the first line, the rest scroll under it.
    let mut inner = inner;
    if rows
        .first()
        .is_some_and(|r| matches!(r.what, What::Program))
    {
        let r = rows.remove(0);
        now_at = now_at.saturating_sub(1);
        let rect = Rect {
            height: 1,
            width: width as u16,
            ..inner
        };
        let is = r.key.is_some() && r.key == pick;
        frame.render_widget(
            Paragraph::new(line(station, studio, &r, is, utc, width)),
            rect,
        );
        if let Some(k) = &r.key {
            mouse::add(rect, Target::RundownRow(k.clone()));
        }
        inner.y += 1;
        inner.height -= 1;
    }
    let height = inner.height as usize;
    let pick_at = pick
        .as_ref()
        .and_then(|k| rows.iter().position(|r| r.key.as_ref() == Some(k)));
    // "now" in the upper third; the wheel scrolls from there; a key pick
    // keeps the picked row in view.
    let max_top = rows.len().saturating_sub(height) as i64;
    let default_top = now_at.saturating_sub(height / 3) as i64;
    let mut top =
        (default_top - i64::from(studio.timeline_scroll)).clamp(0, max_top.max(0)) as usize;
    if studio.timeline_follow
        && let Some(p) = pick_at
    {
        if p < top {
            top = p;
        } else if p >= top + height {
            top = p + 1 - height;
        }
    }
    let shown: Vec<Line> = rows
        .iter()
        .skip(top)
        .take(height)
        .map(|r| {
            let is = r.key.is_some() && r.key == pick;
            line(station, studio, r, is, utc, width)
        })
        .collect();
    for (y, r) in rows.iter().skip(top).take(height).enumerate() {
        let rect = Rect {
            y: inner.y + y as u16,
            height: 1,
            width: width as u16,
            ..inner
        };
        if let Some(k) = &r.key {
            mouse::add(rect, Target::RundownRow(k.clone()));
        }
    }
    frame.render_widget(
        Paragraph::new(shown),
        Rect {
            width: width as u16,
            ..inner
        },
    );
    if rows.len() > height {
        let mut state = ScrollbarState::new(rows.len().saturating_sub(height)).position(top);
        frame.render_stateful_widget(
            Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .begin_symbol(Some("▲"))
                .end_symbol(Some("▼"))
                .track_symbol(Some("│"))
                .thumb_symbol("█"),
            area.inner(Margin {
                vertical: 1,
                horizontal: 0,
            }),
            &mut state,
        );
    }
}

/// A label and its value, wrapped under the label.
fn field(out: &mut Vec<Line<'static>>, label: &str, value: impl Into<String>) {
    let value = value.into();
    let mut first = true;
    for part in value.split('\n') {
        out.push(Line::from(vec![
            Span::styled(
                format!("{:<10}", if first { label } else { "" }),
                Style::default().fg(Color::Yellow),
            ),
            Span::raw(part.to_string()),
        ]));
        first = false;
    }
}

fn heading(out: &mut Vec<Line<'static>>, text: String, color: Color) {
    out.push(Line::from(Span::styled(
        text,
        Style::default().fg(color).add_modifier(BOLD),
    )));
    out.push(Line::default());
}

fn duration(seconds: f64) -> String {
    let s = seconds.round() as i64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// The script file as JSON (who wrote it: `origin`, `model`).
fn script_json(path: Option<&std::path::Path>) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path?).ok()?).ok()
}

fn writer_word(origin: &str) -> &str {
    match origin {
        "local" => "the local model",
        "claude" => "Claude",
        "template" => "a template (no model)",
        "hand" | "user" => "you, by hand",
        o => o,
    }
}

/// One source of a script: "git · Merge track/x into master (3 commits)".
fn source_line(v: &Value) -> String {
    let kind = v["type"].as_str().unwrap_or("source");
    let title = v["title"]
        .as_str()
        .or_else(|| v["summary"].as_str())
        .or_else(|| v["text"].as_str())
        .unwrap_or("");
    let repo = v["repo"]
        .as_str()
        .map(|r| format!(" ({r})"))
        .unwrap_or_default();
    let url = v["url"]
        .as_str()
        .map(|u| format!(" {u}"))
        .unwrap_or_default();
    if is_problem(v) {
        return format!("⚠ PROBLEM · {kind}: {title}");
    }
    format!("• {kind} · {title}{repo}{url}")
}

/// A source the writer could not read (`id` "problem:…"): shown in red.
fn is_problem(v: &Value) -> bool {
    v["id"].as_str().is_some_and(|i| i.starts_with("problem:"))
}

thread_local! {
    /// The DETAIL pane's text width while it is built (for the wraps).
    static WIDTH: std::cell::Cell<usize> = const { std::cell::Cell::new(80) };
}

/// `text` cut into lines of at most `width` columns, at spaces; its own
/// line breaks (paragraphs) are kept.
fn wrap(text: &str, width: usize) -> Vec<String> {
    text.split('\n')
        .flat_map(|para| wrap_one(para.trim_end(), width))
        .collect()
}

fn wrap_one(text: &str, width: usize) -> Vec<String> {
    let width = width.max(10);
    let mut lines = vec![];
    let mut cur = String::new();
    for word in text.split(' ') {
        if !cur.is_empty() && cur.width() + 1 + word.width() > width {
            lines.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
        while cur.width() > width {
            let cut: String = cur.chars().take(width).collect();
            let rest: String = cur.chars().skip(cut.chars().count()).collect();
            lines.push(cut);
            cur = rest;
        }
    }
    if !cur.is_empty() || lines.is_empty() {
        lines.push(cur);
    }
    lines
}

/// A time from a JSON field ("2026-12-21T12:44:16Z").
fn at_of(v: Option<&Value>, key: &str) -> Option<DateTime<Utc>> {
    v?.get(key)?.as_str()?.parse::<DateTime<Utc>>().ok()
}

/// One log entry: `13:44  WRITER   done in 42 s · the local model`, then
/// its body lines under it. A step still to come is dim.
fn step(
    out: &mut Vec<Line<'static>>,
    at: Option<DateTime<Utc>>,
    what: &str,
    color: Color,
    text: String,
    pending: bool,
) {
    let time = at.map(hm).unwrap_or_else(|| "  ·  ".into());
    let style = if pending { dim() } else { Style::default() };
    let room = WIDTH.with(|w| w.get()).saturating_sub(16);
    let mut parts = wrap(&text, room).into_iter();
    let text = parts.next().unwrap_or_default();
    let rest: Vec<String> = parts.collect();
    out.push(Line::from(vec![
        Span::styled(
            format!("{time}  "),
            if pending {
                dim()
            } else {
                Style::default().fg(Color::Cyan)
            },
        ),
        Span::styled(
            format!("{what:<8} "),
            if pending {
                dim()
            } else {
                Style::default().fg(color).add_modifier(BOLD)
            },
        ),
        Span::styled(text, style),
    ]));
    for r in rest {
        out.push(Line::from(Span::styled(format!("{:16}{r}", ""), style)));
    }
}

/// A body line under a log entry (indented past the time and the step).
fn body(out: &mut Vec<Line<'static>>, text: String, style: Style) {
    let room = WIDTH.with(|w| w.get()).saturating_sub(16);
    for r in wrap(&text, room) {
        out.push(Line::from(Span::styled(format!("{:16}{r}", ""), style)));
    }
}

fn took(a: DateTime<Utc>, b: DateTime<Utc>) -> String {
    let s = (b - a).num_seconds().max(0);
    if s < 90 {
        format!("{s} s")
    } else {
        format!("{} min", (s + 30) / 60)
    }
}

/// The picked slot as a log: what went in, the writer, the words, the
/// voice, the air.
fn slot_detail(
    station: &Station,
    studio: &Studio,
    s: &Slot,
    utc: DateTime<Utc>,
) -> Vec<Line<'static>> {
    let mut out = vec![];
    let from = match s.origin.word() {
        "clock" => " · program clock".to_string(),
        w => format!(" · {w}"),
    };
    let state = match live(s, studio, utc) {
        Some(l) => l.text,
        None => s.state.word().to_string(),
    };
    out.push(Line::from(vec![
        Span::styled(
            format!("{} · {}{from}", tag(s), hm(s.at)),
            Style::default().fg(kind_color(s)).add_modifier(BOLD),
        ),
        Span::styled(
            format!("   {} {state}", s.state.glyph()),
            glyph_style(s.state),
        ),
    ]));
    let cast = station.cast();
    let j = crate::slots::migrate::jingle_for(s, &studio.list);
    let ids: Vec<String> = match (&s.speaker, j) {
        (Some(_), _) => s.speaker.iter().chain(s.cohost.iter()).cloned().collect(),
        (None, Some(j)) => j.speakers.clone(),
        _ => vec![],
    };
    let readers: Vec<String> = ids
        .iter()
        .map(|id| match cast.get(id) {
            Some(sp) => format!("{} (voice {})", sp.name, sp.voice),
            None => id.clone(),
        })
        .collect();
    if !readers.is_empty() {
        out.push(Line::from(Span::styled(
            format!("read by {}", readers.join(" + ")),
            dim(),
        )));
    }
    out.push(Line::default());
    let script = j.and_then(|j| script_json(j.script.as_deref()));
    let segment = j.and_then(|j| script_json(j.segment_json.as_deref()));

    // 1. INPUT: what the writer got, and when it was collected.
    let mut inputs: Vec<String> = vec![];
    // The station's own news of a new build: its commits are the input.
    let build = s.brief.as_deref().and_then(crate::build_news::parse);
    if let Some(b) = s.brief.as_ref().filter(|_| build.is_none()) {
        inputs.push(format!("brief: {b}"));
    }
    if let Some(p) = &s.program {
        let dp = s
            .daypart
            .as_ref()
            .map(|d| format!(" · {d}"))
            .unwrap_or_default();
        inputs.push(format!("program: {p}{dp}"));
    }
    if let Some(p) = s.policy {
        inputs.push(
            match p {
                crate::slots::Policy::Always => "policy: always airs",
                crate::slots::Policy::IfNews => "policy: airs only if there is news",
                crate::slots::Policy::IfDue => "policy: airs if due",
            }
            .into(),
        );
    }
    let sources: Vec<&Value> = j
        .map(|j| {
            j.sources
                .iter()
                .filter(|v| v["type"].as_str() != Some("station"))
                .collect()
        })
        .unwrap_or_default();
    let collected = at_of(script.as_ref(), "collected_at");
    let problems = sources.iter().filter(|v| is_problem(v)).count();
    let sources: Vec<&Value> = {
        // Problems first.
        let (mut a, b): (Vec<&Value>, Vec<&Value>) =
            sources.into_iter().partition(|v| is_problem(v));
        a.extend(b);
        a
    };
    let head = match (sources.len() - problems, s.source_ids.len()) {
        (0, 0) if let Some((b, items)) = &build => format!(
            "the new build {b}: {} commit(s) since the last build told",
            items.len()
        ),
        (0, 0) => match s.routine.as_deref() {
            Some("station_id" | "time_check") => "the clock: station name + the time".to_string(),
            Some("weather") => "CI runs, pull requests and commits in the watched repos".into(),
            Some("meeting_before" | "meeting_after") => "the calendar meeting".into(),
            Some("sign_on") => "the program, the calendar and the rundown".into(),
            _ if j.is_some_and(|j| j.hand) => "written by hand in the studio".into(),
            _ => "nothing collected yet".into(),
        },
        (0, n) => format!("{n} item(s): {}", s.source_ids.join(", ")),
        (n, _) => format!("{n} item(s) collected"),
    };
    let head = match problems {
        0 => head,
        1 => format!("{head} · 1 problem"),
        n => format!("{head} · {n} problems"),
    };
    step(&mut out, collected, "INPUT", Color::Blue, head, false);
    for v in &sources {
        let when = at_of(Some(v), "at")
            .map(|t| format!("{} ", hm(t)))
            .unwrap_or_default();
        body(
            &mut out,
            format!("{when}{}", source_line(v)),
            if is_problem(v) {
                Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            },
        );
    }
    for c in build.iter().flat_map(|(_, items)| items) {
        body(&mut out, format!("commit: {c}"), Style::default());
    }
    for i in &inputs {
        body(&mut out, i.clone(), dim());
    }

    // 2. WRITER: start, end, who, the words.
    let origin = script
        .as_ref()
        .and_then(|v| v["origin"].as_str().map(str::to_string));
    let model = script
        .as_ref()
        .and_then(|v| v["model"].as_str().map(str::to_string));
    let started = at_of(script.as_ref(), "started_at");
    let written = j.and_then(|j| j.created);
    match (started, written) {
        (Some(a), _) => step(
            &mut out,
            Some(a),
            "WRITER",
            Color::Magenta,
            "started".into(),
            false,
        ),
        (None, None) if s.state == SlotState::Writing => step(
            &mut out,
            s.updated_at,
            "WRITER",
            Color::Magenta,
            live(s, studio, utc).map_or("writing…".into(), |l| l.text),
            false,
        ),
        _ => {}
    }
    match written {
        Some(t) => {
            let who = origin
                .as_deref()
                .map(|w| {
                    format!(
                        " by {}{}",
                        writer_word(w),
                        model
                            .as_ref()
                            .map(|m| format!(" ({m})"))
                            .unwrap_or_default()
                    )
                })
                .unwrap_or_default();
            let how_long = started
                .map(|a| format!(" in {}", took(a, t)))
                .unwrap_or_default();
            let aim = script
                .as_ref()
                .and_then(|v| v["target_seconds"].as_f64())
                .map(|x| format!(" · aimed at ~{} s", x.round()))
                .unwrap_or_default();
            step(
                &mut out,
                Some(t),
                "WRITER",
                Color::Magenta,
                format!("done{how_long}{who}{aim}"),
                false,
            );
            // The words.
            match j {
                Some(j) if !j.lines.is_empty() => {
                    for (who, text) in &j.lines {
                        let name = cast
                            .get(who)
                            .map(|sp| {
                                sp.name
                                    .split_whitespace()
                                    .next()
                                    .unwrap_or("")
                                    .to_uppercase()
                            })
                            .unwrap_or_else(|| who.to_uppercase());
                        body(&mut out, format!("{name}: {text}"), Style::default());
                    }
                }
                Some(j) => body(&mut out, format!("“{}”", j.text), Style::default()),
                None => {}
            }
        }
        None if s.state != SlotState::Writing => step(
            &mut out,
            None,
            "WRITER",
            Color::Magenta,
            match s.state {
                SlotState::Empty | SlotState::Planned => {
                    "waits: the writer fills it before it airs (r writes it now)".into()
                }
                _ if s.script_id.is_some() => "the script is not in the spool any more".into(),
                _ => "no script: the station's own words".into(),
            },
            true,
        ),
        None => {}
    }

    // 3. VOICE: start, end, how long, which voice.
    let v_started = at_of(segment.as_ref(), "started_at");
    let voiced = j.filter(|j| j.voiced()).and_then(|j| j.voiced_at);
    if let Some(a) = v_started {
        step(
            &mut out,
            Some(a),
            "VOICE",
            Color::Green,
            "started".into(),
            false,
        );
    }
    match (voiced, j) {
        (Some(t), Some(j)) => {
            let voice = segment
                .as_ref()
                .and_then(|v| v["voice"].as_str().map(|x| format!(" · voice {x}")))
                .or_else(|| {
                    ids.first()
                        .and_then(|id| cast.get(id))
                        .map(|sp| format!(" · voice {}", sp.voice))
                })
                .unwrap_or_default();
            let len = j
                .duration()
                .map(|d| format!(" · {} long", duration(d)))
                .unwrap_or_default();
            let lufs = segment
                .as_ref()
                .and_then(|v| v["loudness_lufs"].as_f64())
                .map(|l| format!(" · {l:.1} LUFS"))
                .unwrap_or_default();
            let how_long = v_started
                .map(|a| format!(" in {}", took(a, t)))
                .unwrap_or_default();
            step(
                &mut out,
                Some(t),
                "VOICE",
                Color::Green,
                format!("done{how_long}{len}{voice}{lufs}"),
                false,
            );
        }
        _ if s.state == SlotState::Voicing => step(
            &mut out,
            s.updated_at,
            "VOICE",
            Color::Green,
            live(s, studio, utc).map_or("voicing…".into(), |l| l.text),
            false,
        ),
        _ => step(
            &mut out,
            None,
            "VOICE",
            Color::Green,
            if j.is_some() {
                "waiting for the voice"
            } else {
                "after the words are written"
            }
            .into(),
            true,
        ),
    }

    // 4. AIR.
    let how = how_it_airs(s, station, studio, utc);
    match s.aired_at {
        Some(a) => step(&mut out, Some(a), "AIR", Color::Red, how, false),
        None => step(
            &mut out,
            Some(s.at),
            "AIR",
            Color::Red,
            match s.reason {
                Some(_) if s.state.closed() => {
                    format!(
                        "{} · {}",
                        s.state.word(),
                        s.reason_text().unwrap_or_default()
                    )
                }
                _ => how,
            },
            !s.state.closed(),
        ),
    }
    if let Some(to) = &s.handoff_to {
        body(
            &mut out,
            format!("hands the microphone to the slot {to}"),
            dim(),
        );
    }
    if let Some(src) = handoff_source(station, &s.id) {
        body(
            &mut out,
            format!("takes the microphone from {} {}", hm(src.at), tag(src)),
            dim(),
        );
    }
    if let Some(j) = j {
        out.push(Line::default());
        out.push(Line::from(Span::styled(format!("id {}", j.id), dim())));
    }
    out
}

/// Where music starts (after each jingle and meeting to come) and stops
/// (at each jingle and meeting to come), after `utc`.
fn music_bounds(station: &Station, utc: DateTime<Utc>) -> (Vec<DateTime<Utc>>, Vec<DateTime<Utc>>) {
    let (mut starts, mut stops) = (vec![], vec![]);
    if let Some(desk) = &station.slots {
        for s in desk.slots() {
            if s.at > utc && !s.state.closed() {
                starts.push(s.at);
                stops.push(s.at);
            }
        }
        for b in desk.day.iter().flat_map(|d| &d.blocks) {
            if b.silence() && b.ends_at > utc {
                if b.starts_at > utc {
                    stops.push(b.starts_at);
                }
                starts.push(b.ends_at);
            }
        }
    }
    starts.sort();
    starts.dedup();
    // Music between two meetings that touch, or under a meeting, is no interval.
    starts.retain(|t| {
        !station
            .slots
            .iter()
            .flat_map(|d| d.day.iter())
            .flat_map(|d| &d.blocks)
            .any(|b| b.silence() && b.starts_at <= *t && *t < b.ends_at)
    });
    stops.sort();
    (starts, stops)
}

/// "8 min", "1 h 20 min": how long a stretch of music lasts.
fn minutes(d: TimeDelta) -> String {
    let m = (d.num_seconds().max(0) + 59) / 60;
    match (m / 60, m % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// Until when music that starts at `from` plays: the next jingle or meeting.
pub fn music_until(
    station: &Station,
    utc: DateTime<Utc>,
    from: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    music_bounds(station, utc).1.into_iter().find(|t| *t > from)
}

/// When a stretch of music that played (history entry `i` to the next jingle) began and ended.
fn played_span(station: &Station, i: usize) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let mut span: Option<(DateTime<Utc>, DateTime<Utc>)> = None;
    for p in station.history.iter().skip(i) {
        match p {
            Past::Music {
                from, to, started, ..
            } => {
                let a = started.with_timezone(&Utc);
                let b = a + TimeDelta::milliseconds(((to - from).max(0.) * 1000.) as i64);
                span = Some(span.map_or((a, b), |(x, y)| (x.min(a), y.max(b))));
            }
            Past::Jingle { .. } => break,
            Past::Pause { .. } => {}
        }
    }
    span
}

/// A stretch of music that played (from history entry `i` to the next jingle):
/// its songs.
fn played_detail(station: &Station, i: usize) -> Vec<Line<'static>> {
    let mut out = vec![];
    let mut songs: Vec<String> = vec![];
    let (mut first, mut last) = (None, None);
    for p in station.history.iter().skip(i) {
        match p {
            Past::Music {
                number,
                label,
                from,
                to,
                started,
            } => {
                first.get_or_insert(*started);
                last =
                    Some(*started + TimeDelta::milliseconds(((to - from).max(0.) * 1000.) as i64));
                let n = if *number > 0 {
                    format!("#{number} ")
                } else {
                    String::new()
                };
                songs.push(format!(
                    "{} {n}{label} · {}–{}",
                    started.format("%H:%M"),
                    clock(*from),
                    clock(*to)
                ));
            }
            Past::Jingle { .. } => break,
            Past::Pause { .. } => {}
        }
    }
    let span = match (first, last) {
        (Some(a), Some(b)) => format!(" · {}–{}", a.format("%H:%M"), b.format("%H:%M")),
        _ => String::new(),
    };
    heading(&mut out, format!("MUSIC · played{span}"), Color::Green);
    field(&mut out, "Songs", songs.join("\n"));
    out
}

/// Buttons on `area`'s top border, right-aligned: each presses its key.
pub fn border_buttons(
    frame: &mut Frame,
    area: Rect,
    buttons: &[(&str, ratatui::crossterm::event::KeyCode, Color)],
) {
    let mut x = area.x + area.width.saturating_sub(2);
    for (label, code, color) in buttons.iter().rev() {
        let w = label.width() as u16;
        x = x.saturating_sub(w + 1);
        if x <= area.x + 10 {
            break;
        }
        let rect = Rect {
            x,
            y: area.y,
            width: w,
            height: 1,
        };
        frame.render_widget(
            Paragraph::new(Span::styled(
                *label,
                Style::default()
                    .fg(Color::Black)
                    .bg(*color)
                    .add_modifier(BOLD),
            )),
            rect,
        );
        mouse::add(rect, Target::ScheduleKey(*code));
    }
}

/// The DETAIL pane: everything about the picked row.
pub fn draw_detail(
    frame: &mut Frame,
    station: &Station,
    studio: &Studio,
    utc: DateTime<Utc>,
    area: Rect,
) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(dim())
        .title(Span::styled(
            " DETAIL ",
            Style::default().fg(Color::Red).add_modifier(BOLD),
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    WIDTH.with(|w| w.set(inner.width as usize));
    let (rows, _) = rows(station, studio, utc);
    let pick = picked(&rows, studio);
    let row = pick
        .as_ref()
        .and_then(|k| rows.iter().find(|r| r.key.as_ref() == Some(k)));
    let app = &station.app;
    // The program on air: its form (program_form.rs).
    if matches!(row.map(|r| &r.what), Some(What::Program)) {
        crate::program_form::draw(frame, station, studio, utc, area, inner);
        return;
    }
    // The music on now: the song list (day_music.rs).
    if matches!(row.map(|r| &r.what), Some(What::OnNow | What::Music { .. }))
        && !app.episodes.is_empty()
    {
        crate::day_music::draw(frame, station, studio, area, inner);
        return;
    }
    // The picked slot's own jingle playing (a replay, a listen, or on
    // air): its timeline on top. The loop draws every tick (<= 200 ms),
    // so the playhead moves without a faster wake-up.
    let timeline = match row.map(|r| &r.what) {
        Some(What::Slot(id)) => station
            .slots
            .as_ref()
            .and_then(|d| d.slot(id))
            .and_then(|s| {
                let j = crate::slots::migrate::jingle_for(s, &studio.list)?;
                crate::jingle_timeline::of(station, j, s.state, inner.width as usize)
            }),
        _ => None,
    };
    let cancel = timeline.as_ref().is_some_and(|t| t.cancel);
    let lines = match row.map(|r| &r.what) {
        Some(What::Slot(id)) => match station.slots.as_ref().and_then(|d| d.slot(id)) {
            Some(s) => {
                let mut lines = timeline.map(|t| t.lines).unwrap_or_default();
                lines.extend(slot_detail(station, studio, s, utc));
                lines
            }
            None => vec![],
        },
        Some(What::Played(i)) => played_detail(station, *i),
        Some(What::Meeting(id)) => match block_of(station, id) {
            Some(b) => {
                let mut out = vec![];
                heading(
                    &mut out,
                    format!("MEETING · {}–{}", hm(b.starts_at), hm(b.ends_at)),
                    Color::Red,
                );
                field(&mut out, "Title", b.name());
                field(&mut out, "Plan", "silence: the music fades out, no jingles");
                field(&mut out, "State", b.state.word().to_string());
                field(
                    &mut out,
                    "Keys",
                    // The day view's keys on a meeting row (ui/day_keys.rs).
                    "⏎ end now (welcome back) · t 5 more minutes · d remove it: the program goes on from now",
                );
                out
            }
            None => vec![],
        },
        Some(What::Merge(t)) => {
            let mut out = vec![];
            heading(&mut out, "NEWS · merge news".into(), Color::Cyan);
            field(
                &mut out,
                "State",
                "being written and voiced; airs as soon as it is ready",
            );
            field(&mut out, "About", t.clone());
            out
        }
        _ => vec![Line::from(Span::styled(
            "pick a row in the RUNDOWN (↑/↓)",
            dim(),
        ))],
    };
    // A meeting's actions, as buttons on the top border.
    if let Some(What::Meeting(id)) = row.map(|r| &r.what)
        && block_of(station, id).is_some_and(|b| b.silence() && b.ends_at > utc)
    {
        use ratatui::crossterm::event::KeyCode;
        border_buttons(
            frame,
            area,
            &[
                (" ⏎ end now ", KeyCode::Enter, Color::Red),
                (" t +5 min ", KeyCode::Char('t'), Color::Gray),
                (" d remove ", KeyCode::Char('d'), Color::Gray),
            ],
        );
    }
    // A slot's actions, as buttons on the top border.
    if let Some(What::Slot(id)) = row.map(|r| &r.what)
        && let Some(s) = station.slots.as_ref().and_then(|d| d.slot(id))
        && (!s.state.closed() || s.state == SlotState::Aired)
    {
        use ratatui::crossterm::event::KeyCode;
        let voiced = crate::slots::migrate::jingle_for(s, &studio.list).is_some_and(|j| j.voiced());
        let mut buttons: Vec<(&str, KeyCode, Color)> = if s.state == SlotState::Aired {
            vec![
                (" ⏎ play again ", KeyCode::Enter, Color::Red),
                (" r get again ", KeyCode::Char('r'), Color::Gray),
            ]
        } else {
            let air = if s.state == SlotState::Ready {
                " ⏎ air now "
            } else {
                " ⏎ air when ready "
            };
            let mut b = vec![(air, KeyCode::Enter, Color::Red)];
            if voiced {
                b.push((" o listen ", KeyCode::Char('o'), Color::Gray));
            }
            // r on an empty slot writes it (day_keys.rs), else again.
            let write = if s.state == SlotState::Empty {
                " r write it "
            } else {
                " r write again "
            };
            b.extend([
                (write, KeyCode::Char('r'), Color::Gray),
                (" e edit ", KeyCode::Char('e'), Color::Gray),
                (" t time ", KeyCode::Char('t'), Color::Gray),
                (" d drop ", KeyCode::Char('d'), Color::Gray),
            ]);
            b
        };
        if cancel {
            // Its replay (or listen) plays: ⏎, esc, o and the button stop it.
            buttons.retain(|b| b.1 != KeyCode::Char('o'));
            buttons[0] = (" ⏎/esc cancel ", KeyCode::Esc, Color::Yellow);
        }
        border_buttons(frame, area, &buttons);
    }
    // The wheel scrolls it; never past its end. "▼ more" when it goes on.
    let max = lines.len().saturating_sub(inner.height as usize) as u16;
    let top = studio.detail_scroll.min(max);
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .scroll((top, 0)),
        inner,
    );
    if top < max {
        let label = " ▼ more · scroll ";
        frame.render_widget(
            Paragraph::new(Span::styled(label, Style::default().fg(Color::Yellow))),
            Rect {
                x: area.x + area.width.saturating_sub(label.width() as u16 + 2),
                y: area.y + area.height - 1,
                width: label.width() as u16,
                height: 1,
            },
        );
    }
    let _ = Instant::now();
}

/// The header's rolling line: the jingle on air, a banner ("back on air after
/// update"), then the day's headlines, newest first (aired, then ready).
pub fn ticker(station: &Station, utc: DateTime<Utc>, now: std::time::Instant) -> String {
    let mut parts: Vec<String> = vec![];
    if let Some(j) = station.jingle_now() {
        parts.push(format!("ON AIR · {}", j.headline));
    }
    if let Some(b) = station.banner(now) {
        parts.push(b.to_string());
    }
    if let Some(d) = station.slots.as_ref() {
        let mut heads: Vec<&Slot> = d
            .slots()
            .iter()
            .filter(|s| s.at <= utc + TimeDelta::hours(1))
            .filter(|s| matches!(s.state, SlotState::Aired | SlotState::Ready))
            .filter(|s| s.headline.as_deref().is_some_and(|h| !h.trim().is_empty()))
            .collect();
        // Aired first (newest first), then what is ready next.
        heads.sort_by_key(|s| (s.state != SlotState::Aired, std::cmp::Reverse(s.at)));
        for s in heads.into_iter().take(8) {
            let h = s.headline.clone().unwrap_or_default();
            let when = if s.state == SlotState::Aired {
                hm(s.aired_at.unwrap_or(s.at))
            } else {
                format!("next {}", hm(s.at))
            };
            parts.push(format!("{when} {} {h}", tag(s)));
        }
    }
    if parts.is_empty() {
        parts.push("Samurai Radio · music for programming".into());
    }
    parts.join("   ·   ")
}
