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
use crate::station::{Past, Station};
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
    /// A mix still to come: its index in the playlist and when it starts.
    Next {
        index: usize,
        ends: Option<DateTime<Utc>>,
    },
    Meeting(String),
    /// Merge news being written or voiced (no slot yet).
    Merge(String),
    Now,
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

/// The day's rows in time order, and the index of the "now" rule.
pub fn rows(station: &Station, studio: &Studio, utc: DateTime<Utc>) -> (Vec<Row>, usize) {
    let mut items: Vec<(DateTime<Utc>, u8, What)> = vec![];
    let hide = studio.slot_hide_past;
    let local = utc.with_timezone(&Local);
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
            items.push((s.at, 1, What::Slot(s.id.clone())));
        }
    }
    let day_start = local
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|t| t.and_local_timezone(Local).earliest())
        .map(|t| t.with_timezone(&Utc))
        .unwrap_or(utc);
    if !hide {
        for (i, p) in station.history.iter().enumerate() {
            if let Past::Music { started, .. } = p {
                let started = started.with_timezone(&Utc);
                if started >= day_start {
                    items.push((started, 0, What::Played(i)));
                }
            }
        }
    }
    items.push((utc, 2, What::Now));
    for text in &station.asap.placeholders {
        items.push((utc, 2, What::Merge(text.clone())));
    }
    let app = &station.app;
    if !app.episodes.is_empty() {
        items.push((utc, 3, What::OnNow));
        let left = app.duration.unwrap_or(app.position).max(app.position) - app.position;
        let mut end = utc + TimeDelta::milliseconds((left.max(0.) * 1000.) as i64);
        let mut index = app.current;
        for _ in 0..3 {
            index = crate::playlist::next_index(index, app.episodes.len());
            let start = end;
            let ends = app.episodes[index]
                .duration_seconds
                .map(|d| start + TimeDelta::seconds(d as i64));
            items.push((start, 0, What::Next { index, ends }));
            match ends {
                Some(e) => end = e,
                None => break,
            }
        }
    }
    items.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut now_at = 0;
    let rows = items
        .into_iter()
        .enumerate()
        .map(|(i, (at, _, what))| {
            let key = match &what {
                What::Slot(id) => Some(format!("slot:{id}")),
                What::Played(i) => Some(format!("played:{i}")),
                What::OnNow => Some("onnow".into()),
                What::Next { index, .. } => Some(format!("next:{index}")),
                What::Meeting(id) => Some(format!("block:{id}")),
                What::Merge(t) => Some(format!("merge:{t}")),
                What::Now => {
                    now_at = i;
                    None
                }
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
    let past = row.at < utc && !matches!(row.what, What::OnNow | What::Now);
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
        Line::from(vec![
            time.clone(),
            Span::styled(format!("{glyph} "), gstyle.patch(base)),
            Span::styled(head, tstyle.patch(base)),
            Span::styled(fit(&rest, width.saturating_sub(used)), base),
        ])
    };
    let music = Style::default().fg(Color::Green);
    match &row.what {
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
        What::Played(_) => tagged("✓", dim(), "music", dim(), String::new()),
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
        What::Next { .. } => tagged("♪", music, "music", music, String::new()),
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
            let lv = live(s, studio, utc);
            let (glyph, gstyle) = lv
                .as_ref()
                .map_or((s.state.glyph(), glyph_style(s.state)), |l| {
                    (l.glyph, l.style)
                });
            let rest = title(s);
            let who = s
                .speaker
                .as_deref()
                .and_then(|w| station.cast().get(w))
                .map(|sp| sp.name.split_whitespace().next().unwrap_or("").to_string())
                .unwrap_or_default();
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
                    l.spans.push(Span::styled(fit(&last, keep), base));
                }
                let used: usize = l.spans.iter().map(|x| x.content.width()).sum();
                l.spans.push(Span::styled(
                    format!(
                        "{}{who}",
                        " ".repeat(width.saturating_sub(used + who.width()))
                    ),
                    base.add_modifier(Modifier::DIM),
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
    // One column for the scrollbar.
    let width = inner.width.saturating_sub(1) as usize;
    let height = inner.height as usize;
    let (rows, now_at) = rows(station, studio, utc);
    let pick = picked(&rows, studio);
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
    format!("• {kind} · {title}{repo}{url}")
}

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
    heading(
        &mut out,
        format!("{} · {}{from}", tag(s), hm(s.at)),
        kind_color(s),
    );
    let state = match live(s, studio, utc) {
        Some(l) => l.text,
        None => s.state.word().to_string(),
    };
    field(&mut out, "State", format!("{} {state}", s.state.glyph()));
    if let Some(r) = s.reason {
        field(&mut out, "Why", r.text().to_string());
    }
    field(&mut out, "Airs", how_it_airs(s, station, studio, utc));
    if let Some(a) = s.aired_at {
        field(&mut out, "Aired", hm(a));
    }
    let cast = station.cast();
    let mut readers = vec![];
    let j0 = crate::slots::migrate::jingle_for(s, &studio.list);
    let ids: Vec<String> = match (&s.speaker, j0) {
        (Some(_), _) => s.speaker.iter().chain(s.cohost.iter()).cloned().collect(),
        (None, Some(j)) => j.speakers.clone(),
        _ => vec![],
    };
    for id in &ids {
        match cast.get(id) {
            Some(sp) => readers.push(format!("{} (voice {})", sp.name, sp.voice)),
            None => readers.push(id.clone()),
        }
    }
    if !readers.is_empty() {
        field(&mut out, "Read by", readers.join(" + "));
    }
    if let Some(to) = &s.handoff_to {
        field(&mut out, "Hands off", format!("to the slot {to}"));
    }
    if let Some(src) = handoff_source(station, &s.id) {
        field(
            &mut out,
            "Taken from",
            format!("{} {}", hm(src.at), tag(src)),
        );
    }
    out.push(Line::default());
    let j = crate::slots::migrate::jingle_for(s, &studio.list);
    // The words.
    match j {
        Some(j) if !j.lines.is_empty() => {
            out.push(Line::from(Span::styled(
                "Text",
                Style::default().fg(Color::Yellow),
            )));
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
                out.push(Line::from(vec![
                    Span::styled(format!("  {name}: "), Style::default().add_modifier(BOLD)),
                    Span::raw(text.clone()),
                ]));
            }
        }
        Some(j) => {
            out.push(Line::from(Span::styled(
                "Text",
                Style::default().fg(Color::Yellow),
            )));
            out.push(Line::from(Span::raw(format!("  {}", j.text))));
        }
        None => {
            let why = match s.state {
                SlotState::Empty => "not written yet (empty slot: F writes it)",
                SlotState::Planned => "not written yet (planned)",
                SlotState::Writing => "being written…",
                _ if s.script_id.is_some() => "the script file is not in the spool any more",
                _ => "no script (the station's own words)",
            };
            field(&mut out, "Text", why);
        }
    }
    out.push(Line::default());
    // How it is written.
    let script = j.and_then(|j| script_json(j.script.as_deref()));
    let writer = script
        .as_ref()
        .and_then(|v| v["origin"].as_str().map(str::to_string));
    let model = script
        .as_ref()
        .and_then(|v| v["model"].as_str().map(str::to_string));
    let written = match (&writer, j.and_then(|j| j.created)) {
        (Some(w), Some(t)) => format!(
            "{} by {}{}",
            hm(t),
            writer_word(w),
            model.map(|m| format!(" ({m})")).unwrap_or_default()
        ),
        (None, Some(t)) => hm(t),
        (Some(w), None) => writer_word(w).to_string(),
        (None, None) => match s.state {
            SlotState::Empty | SlotState::Planned => {
                "not yet: the writer fills it before it airs".into()
            }
            _ => "—".into(),
        },
    };
    field(&mut out, "Written", written);
    if let Some(j) = j {
        if j.hand {
            field(&mut out, "", "written by hand in the studio");
        }
        if let Some(sec) = script.as_ref().and_then(|v| v["target_seconds"].as_f64()) {
            field(&mut out, "Length", format!("aimed at ~{} s", sec.round()));
        }
    }
    // What it is written from.
    let mut inputs: Vec<String> = vec![];
    if let Some(b) = &s.brief {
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
        inputs.push(format!(
            "policy: {}",
            match p {
                crate::slots::Policy::Always => "always airs",
                crate::slots::Policy::IfNews => "airs only if there is news (else skipped)",
                crate::slots::Policy::IfDue => "airs if due (else skipped)",
            }
        ));
    }
    let sources: Vec<String> = j
        .map(|j| j.sources.iter().map(source_line).collect())
        .unwrap_or_default();
    if !s.source_ids.is_empty() && sources.is_empty() {
        inputs.push(format!(
            "{} source(s): {}",
            s.source_ids.len(),
            s.source_ids.join(", ")
        ));
    }
    if inputs.is_empty() && sources.is_empty() {
        inputs.push(match s.routine.as_deref() {
            Some("station_id" | "time_check") => "the clock: station name + the time".into(),
            Some("weather") => "CI runs, pull requests and commits in the watched repos".into(),
            Some("meeting_before" | "meeting_after") => "the calendar meeting".into(),
            _ => "nothing yet".into(),
        });
    }
    field(&mut out, "From", inputs.join("\n"));
    for l in sources {
        out.push(Line::from(Span::raw(format!("          {l}"))));
    }
    out.push(Line::default());
    // How it is voiced.
    let voiced = match j {
        Some(j) if j.voiced() => format!(
            "{}{}",
            j.voiced_at.map(hm).unwrap_or_else(|| "voiced".into()),
            j.duration()
                .map(|d| format!(" · {}", duration(d)))
                .unwrap_or_default()
        ),
        Some(_) if s.state == SlotState::Voicing => "being voiced…".into(),
        Some(_) => "waiting for the voice".into(),
        None => "after it is written".into(),
    };
    field(&mut out, "Voiced", voiced);
    if let Some(j) = j {
        field(&mut out, "Id", j.id.clone());
    }
    out
}

fn music_detail(
    station: &Station,
    title: &str,
    number: u32,
    url: Option<&str>,
    length: Option<f64>,
    when: String,
    head: &str,
) -> Vec<Line<'static>> {
    let mut out = vec![];
    heading(&mut out, format!("MUSIC · {head}"), Color::Green);
    let (artist, name) = match title.split_once(": ") {
        Some((a, b)) => (Some(a.to_string()), b.to_string()),
        None => (None, title.to_string()),
    };
    field(&mut out, "Artist", name);
    if let Some(a) = artist {
        field(&mut out, "Episode", a);
    }
    if number > 0 {
        field(&mut out, "Number", format!("#{number}"));
    }
    field(&mut out, "When", when);
    if let Some(l) = length {
        field(&mut out, "Length", duration(l));
    }
    if let Some(u) = url {
        field(&mut out, "Source", u.to_string());
    }
    let _ = station;
    out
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
    let (rows, _) = rows(station, studio, utc);
    let pick = picked(&rows, studio);
    let row = pick
        .as_ref()
        .and_then(|k| rows.iter().find(|r| r.key.as_ref() == Some(k)));
    let app = &station.app;
    let lines = match row.map(|r| &r.what) {
        Some(What::Slot(id)) => match station.slots.as_ref().and_then(|d| d.slot(id)) {
            Some(s) => slot_detail(station, studio, s, utc),
            None => vec![],
        },
        Some(What::OnNow) if !app.episodes.is_empty() => {
            let e = app.episode();
            let when = format!(
                "{} / {}",
                clock(app.position),
                app.duration.map(clock).unwrap_or_else(|| "?".into())
            );
            music_detail(
                station,
                &e.title,
                e.number,
                Some(&e.url),
                app.duration.or(e.duration_seconds.map(|d| d as f64)),
                when,
                "on air now",
            )
        }
        Some(What::Next { index, ends }) => {
            let e = &app.episodes[*index];
            let at = row.map(|r| r.at).unwrap_or(utc);
            let when = match ends {
                Some(end) => format!("~{}–{} (estimate)", hm(at), hm(*end)),
                None => format!("~{} (estimate)", hm(at)),
            };
            music_detail(
                station,
                &e.title,
                e.number,
                Some(&e.url),
                e.duration_seconds.map(|d| d as f64),
                when,
                "coming up",
            )
        }
        Some(What::Played(i)) => match station.history.get(*i) {
            Some(Past::Music {
                number,
                label,
                from,
                to,
                started,
            }) => music_detail(
                station,
                label,
                *number,
                None,
                None,
                format!(
                    "{} · played {}–{}",
                    started.format("%H:%M"),
                    clock(*from),
                    clock(*to)
                ),
                "played",
            ),
            _ => vec![],
        },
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
                    "E end now · > extend 5 min · C cancel the silence",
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
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .scroll((studio.detail_scroll, 0)),
        inner,
    );
    let _ = Instant::now();
}
