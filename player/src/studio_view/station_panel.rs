//! The LOG panel: one STATION line on top (what the writer, the voice and
//! the player do now, a trouble in red), then ONE list of the last two
//! days, in time order, from all three parts, each line tagged `player` /
//! `writer` / `voice` in its own color ([`crate::log_story`]). The newest
//! line is at the bottom; the wheel (or PgUp/PgDn once clicked) scrolls
//! back, [↓ newest] returns. The border's buttons filter: all · player ·
//! writer · voice.

use std::time::Duration;

use chrono::NaiveDate;

use super::*;
use crate::jobs::JobKind;
use crate::log_story::{Filter, rows_rev};
use crate::slots::{Slot, SlotState};
use crate::station_log::Source;
use unicode_width::UnicodeWidthStr;

/// The panel: its pane, its buttons, the STATION line, then the list.
pub fn draw_station_log(
    frame: &mut Frame,
    station: &Station,
    studio: &Studio,
    view: &View,
    area: Rect,
) {
    mouse::add(area, Target::Pane(Pane::Log));
    let focused = studio.focus == Focus::Log;
    let border = if focused {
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
        .border_style(border);
    let inner = block.inner(area).inner(ratatui::layout::Margin::new(1, 0));
    frame.render_widget(block, area);
    let filter = studio.log_filter;
    let back = studio.log_scroll;
    let rows = station_rows(
        station_line_parts(station, studio, view),
        inner.width as usize,
    );
    let [top, rest] =
        Layout::vertical([Constraint::Length(rows.len() as u16), Constraint::Min(0)]).areas(inner);
    draw_station_line(frame, rows, top);
    let shown_back = draw_log(frame, station, view, filter, back, rest);
    draw_buttons(frame, filter, shown_back, focused, area);
}

/// The color of a source's tag.
pub fn source_color(s: Source) -> Color {
    match s {
        Source::Player => Color::Cyan,
        Source::Writer => Color::Magenta,
        Source::Voice => Color::Green,
    }
}

/// The border's buttons: ` all · player · writer · voice ` (the shown one
/// lit), "N newer below" while scrolled back, and [↓ newest] at the right.
fn draw_buttons(frame: &mut Frame, filter: Filter, back: usize, focused: bool, area: Rect) {
    if area.width < 30 || area.height < 2 {
        return;
    }
    let mut x = area.x + 2;
    let end = area.x + area.width - 1;
    let put = |frame: &mut Frame, x: &mut u16, text: &str, style: Style, t: Option<Target>| {
        let w = (text.width() as u16).min(end.saturating_sub(*x));
        if w == 0 {
            return;
        }
        let r = Rect {
            x: *x,
            y: area.y,
            width: w,
            height: 1,
        };
        frame.render_widget(Paragraph::new(Span::styled(text.to_string(), style)), r);
        if let Some(t) = t {
            mouse::add(r, t);
        }
        *x += w;
    };
    put(
        frame,
        &mut x,
        " LOG ",
        Style::default().add_modifier(BOLD),
        None,
    );
    for (i, f) in Filter::ALL.into_iter().enumerate() {
        if i > 0 {
            put(frame, &mut x, "·", dim(), None);
        }
        let style = if f == filter {
            Style::default()
                .fg(Color::Black)
                .bg(if focused { Color::Yellow } else { Color::Red })
                .add_modifier(BOLD)
        } else {
            match f {
                Filter::Only(s) => Style::default().fg(source_color(s)),
                Filter::All => Style::default().fg(Color::Gray),
            }
        };
        put(
            frame,
            &mut x,
            &format!(" {} ", f.label()),
            style,
            Some(Target::LogFilter(f)),
        );
    }
    if back == 0 {
        return;
    }
    put(
        frame,
        &mut x,
        &format!(" {back} newer below "),
        Style::default().fg(Color::Yellow),
        None,
    );
    let newest = "[↓ newest]";
    let w = newest.width() as u16;
    if x + w + 1 < end {
        let mut at = end - w - 1;
        put(
            frame,
            &mut at,
            newest,
            Style::default().fg(Color::Black).bg(Color::Gray),
            Some(Target::LogNewest),
        );
    }
}

/// The STATION line: its parts joined by " · ", a trouble in red; one
/// row, two when the panel is narrow ([`station_rows`]).
fn draw_station_line(frame: &mut Frame, rows: Vec<Vec<(String, bool)>>, area: Rect) {
    let lines: Vec<Line> = rows
        .into_iter()
        .map(|row| {
            let mut spans = vec![];
            for (i, (text, ok)) in row.into_iter().enumerate() {
                if i > 0 {
                    spans.push(Span::styled(" · ", dim()));
                }
                let style = if ok {
                    Style::default()
                } else {
                    red().add_modifier(BOLD)
                };
                spans.push(Span::styled(text, style));
            }
            Line::from(spans)
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), area);
}

/// The STATION line's parts laid out in `width` columns: all on one row
/// if they fit; else without the build; else wrapped between parts onto
/// a second row. A part longer than its row, or the second row's last
/// that has no room, ends in "…" (never cut silently).
pub fn station_rows(parts: Vec<(String, bool)>, width: usize) -> Vec<Vec<(String, bool)>> {
    const SEP: usize = 3; // " · "
    let wide = |ps: &[(String, bool)]| -> usize {
        ps.iter().map(|p| p.0.width()).sum::<usize>() + SEP * ps.len().saturating_sub(1)
    };
    if wide(&parts) <= width {
        return vec![parts];
    }
    let parts: Vec<(String, bool)> = parts
        .into_iter()
        .filter(|p| !(p.1 && p.0.starts_with("build ")))
        .collect();
    if wide(&parts) <= width {
        return vec![parts];
    }
    let cut = |text: &str, w: usize| crate::style::fit(text, w).trim_end().to_string();
    let mut rows: Vec<Vec<(String, bool)>> = vec![vec![]];
    let mut used = 0;
    for (text, ok) in parts {
        let gap = if used == 0 { 0 } else { SEP };
        let w = text.width();
        if used + gap + w <= width {
            used += gap + w;
            rows.last_mut().unwrap().push((text, ok));
            continue;
        }
        if used == 0 || rows.len() == 1 {
            // Too long for any row: cut. Else a new row for it.
            if used > 0 {
                rows.push(vec![]);
            }
            let text = if w > width { cut(&text, width) } else { text };
            used = text.width();
            rows.last_mut().unwrap().push((text, ok));
            continue;
        }
        // The last row: what room is left, with "…"; none: the end.
        let room = width.saturating_sub(used + gap);
        if room >= 2 {
            rows.last_mut().unwrap().push((cut(&text, room), ok));
        } else if let Some(last) = rows.last_mut().unwrap().last_mut() {
            let w = last.0.width();
            last.0 = cut(&format!("{} …", last.0), w.max(1));
        }
        break;
    }
    rows
}

/// The STATION line's parts, (text, fine): "writer: writing 12:55
/// BREAKING", "voice: idle · 3 jingles today", "player: music · next …",
/// "build a2ba17e"; the station supervisor's trouble first, when it has one.
pub fn station_line_parts(station: &Station, studio: &Studio, view: &View) -> Vec<(String, bool)> {
    let mut parts = vec![];
    if let Some(why) = &view.status.supervisor {
        parts.push((format!("station: {why}"), false));
    }
    for (label, text, ok) in station_lines(station, studio, view).into_iter().skip(1) {
        parts.push((format!("{label}: {text}"), ok));
    }
    if let Some(b) = &view.status.build {
        parts.push((format!("build {b}"), true));
    }
    parts
}

/// The list, newest at the bottom, `back` lines scrolled back (at most to
/// the oldest). A line from an earlier day shows its date. Returns how far
/// back it is shown.
fn draw_log(
    frame: &mut Frame,
    station: &Station,
    view: &View,
    filter: Filter,
    back: usize,
    area: Rect,
) -> usize {
    let n = area.height as usize;
    if n == 0 {
        return 0;
    }
    let width = (area.width as usize).max(1);
    let today = view.local.date_naive();
    let slots = slots_of(station);
    let total = if back > 0 {
        crate::log_story::count(station, filter)
    } else {
        0
    };
    let back = back.min(total.saturating_sub(1));
    let mut used = 0;
    let mut lines: Vec<Line> = vec![];
    for row in rows_rev(station, filter).skip(back) {
        let stamp = if row.at.date_naive() >= today {
            row.at.format("%H:%M:%S  ").to_string()
        } else {
            row.at.format("%a %d %H:%M:%S  ").to_string()
        };
        let tag = format!("{:<8}", row.source.as_str());
        let text = name_ids(&row.text, slots, today);
        let h = wrapped_height(&format!("{stamp}{tag}{text}"), width);
        if used + h > n && !lines.is_empty() {
            break;
        }
        used += h;
        lines.push(Line::from(vec![
            Span::styled(stamp, dim()),
            Span::styled(tag, Style::default().fg(source_color(row.source))),
            Span::raw(text),
        ]));
    }
    lines.reverse();
    // The newest line sits at the bottom.
    let used = used.min(n) as u16;
    let r = Rect {
        y: area.y + area.height - used,
        height: used,
        ..area
    };
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), r);
    back
}

fn slots_of(station: &Station) -> &[Slot] {
    station.slots.as_ref().map(|d| d.slots()).unwrap_or(&[])
}

/// "12:45 NEWS": a slot as the rundown names it.
pub fn slot_name(s: &Slot) -> String {
    format!("{} {}", timefmt::hm(s.at), crate::day_view::tag(s))
}

/// What each part does now, (label, text, fine): station, writer, voice,
/// player. Plain words; slots by time and kind, never their ids. The
/// panel shows them as one line ([`station_line_parts`]).
pub fn station_lines(
    station: &Station,
    studio: &Studio,
    view: &View,
) -> Vec<(&'static str, String, bool)> {
    let slots = slots_of(station);
    let today = view.local.date_naive();
    vec![
        {
            let (t, ok) = station_line(station, view);
            ("station", t, ok)
        },
        {
            let (t, ok) = writer_line(studio, view, slots, today);
            ("writer", t, ok)
        },
        {
            let (t, ok) = voice_line(studio, view, slots, today);
            ("voice", t, ok)
        },
        {
            let (t, ok) = player_line(station, view, slots, today);
            ("player", t, ok)
        },
    ]
}

fn station_line(station: &Station, view: &View) -> (String, bool) {
    let since = if station.booted.with_timezone(&Local).date_naive() >= view.local.date_naive() {
        timefmt::hm(station.booted)
    } else {
        station
            .booted
            .with_timezone(&Local)
            .format("%a %d %H:%M")
            .to_string()
    };
    let mut text = format!("on air since {since}");
    if let Some(b) = &view.status.build {
        text.push_str(&format!(" · build {b}"));
    }
    match &view.status.supervisor {
        Some(why) => (format!("{text} · {why}"), false),
        None => (text, true),
    }
}

/// "0:40": minutes and seconds.
fn m_ss(d: Duration) -> String {
    let s = d.as_secs();
    format!("{}:{:02}", s / 60, s % 60)
}

/// The slot a script id belongs to, by name; else the id made readable.
fn script_name(id: &str, slots: &[Slot], today: NaiveDate) -> String {
    slots
        .iter()
        .find(|s| s.script_id.as_deref() == Some(id) || s.id == id)
        .map(slot_name)
        .unwrap_or_else(|| name_ids(id, slots, today))
}

fn writer_line(studio: &Studio, view: &View, slots: &[Slot], today: NaiveDate) -> (String, bool) {
    let jobs: Vec<String> = studio
        .jobs
        .running_for(view.now)
        .into_iter()
        .filter(|(k, _)| k.tool() == "writer")
        .map(|(k, d)| {
            let what = match &k {
                JobKind::Plan(id, _) | JobKind::Regenerate(id) => script_name(id, slots, today),
                JobKind::GitNews => "git news".into(),
                JobKind::Routine(r) => r.replace('_', " "),
                JobKind::Retro(p) => format!("retro ({p})"),
                JobKind::Render(id) => script_name(id, slots, today),
            };
            if studio.jobs.waits_for_voice(&k) {
                format!("{what} waits for the voice")
            } else {
                format!("{what} ({})", m_ss(d))
            }
        })
        .collect();
    if !jobs.is_empty() {
        return (format!("writing {}", jobs.join(", ")), true);
    }
    let writing: Vec<String> = slots
        .iter()
        .filter(|s| s.state == SlotState::Writing)
        .map(slot_name)
        .collect();
    if !writing.is_empty() {
        return (format!("writing {}", writing.join(", ")), true);
    }
    if let Some(why) = &view.status.writer {
        return (why.clone(), false);
    }
    // The latest script written for today's slots.
    let written = |s: &Slot| {
        let id = s.script_id.as_deref()?;
        studio
            .list
            .iter()
            .find(|j| j.id == id)
            .and_then(|j| j.created)
            .or(s.updated_at)
    };
    let last = slots
        .iter()
        .filter_map(|s| Some((written(s)?, s)))
        .max_by_key(|(at, _)| *at);
    match last {
        Some((at, s)) => (
            format!("idle · last: {} written {}", slot_name(s), timefmt::hm(at)),
            true,
        ),
        None => ("idle".into(), true),
    }
}

fn voice_line(studio: &Studio, view: &View, slots: &[Slot], today: NaiveDate) -> (String, bool) {
    let q = studio.voice_queue(view.now);
    let mut now: Vec<String> = q
        .voicing
        .keys()
        .map(|id| script_name(id, slots, today))
        .collect();
    now.sort();
    // The worker's queue, else today's slots waiting for their voice.
    let waiting = q.waiting.len().max(
        slots
            .iter()
            .filter(|s| s.state == SlotState::Voicing)
            .filter(|s| {
                !s.script_id
                    .as_ref()
                    .is_some_and(|id| q.voicing.contains_key(id))
            })
            .count(),
    );
    if !now.is_empty() {
        let more = if waiting > 0 {
            format!(" · {waiting} waiting")
        } else {
            String::new()
        };
        return (format!("recording {}{more}", now.join(", ")), true);
    }
    if let Some(why) = &view.status.voice {
        return (why.clone(), false);
    }
    let done = view.status.rendered_today.unwrap_or_else(|| {
        slots
            .iter()
            .filter(|s| s.segment_id.is_some())
            .filter(|s| matches!(s.state, SlotState::Ready | SlotState::Aired))
            .count() as u64
    });
    let word = if done == 1 { "jingle" } else { "jingles" };
    let mut text = format!("idle · {done} {word} today");
    if waiting > 0 {
        text.push_str(&format!(" · {waiting} waiting"));
    }
    (text, true)
}

fn player_line(station: &Station, view: &View, slots: &[Slot], today: NaiveDate) -> (String, bool) {
    if let crate::app::State::Error(e) = &station.app.state {
        return (format!("error · {e}"), false);
    }
    if station.muted {
        return ("muted".into(), true);
    }
    if station.user_paused() {
        return ("paused".into(), true);
    }
    if let Some(item) = station.on_air() {
        return (
            format!("jingle on air: {}", name_ids(&item.title, slots, today)),
            true,
        );
    }
    let mut text = String::from("music");
    if station.replay.is_some() {
        text.push_str(" (time-shift)");
    }
    let utc = view.local.with_timezone(&Utc);
    let next = slots
        .iter()
        .filter(|s| {
            !s.state.closed()
                && s.state != SlotState::Empty
                && s.at >= utc - chrono::TimeDelta::minutes(5)
        })
        .min_by_key(|s| s.at);
    if let Some(s) = next {
        text.push_str(&format!(" · next {} ({})", slot_name(s), s.state.word()));
    }
    (text, true)
}

/// `text` with raw slot and script ids ("20261222-1245-news",
/// "slot-20261222-1245-news-r4") named as the rundown does ("12:45
/// NEWS"): today's slots by their tag, other ids by their shape (with the
/// day when it is not `today`).
pub fn name_ids(text: &str, slots: &[Slot], today: NaiveDate) -> String {
    if !text.bytes().any(|b| b.is_ascii_digit()) {
        return text.to_string();
    }
    let mut out = text.to_string();
    let mut by_len: Vec<&Slot> = slots.iter().collect();
    by_len.sort_by_key(|s| std::cmp::Reverse(s.id.len()));
    for s in by_len {
        if !out.contains(s.id.as_str()) {
            continue;
        }
        let name = slot_name(s);
        if let Some(script) = s.script_id.as_deref() {
            out = out.replace(script, &name);
        }
        out = out.replace(&format!("slot-{}", s.id), &name);
        out = out.replace(s.id.as_str(), &name);
    }
    // Ids of slots not in today's file: by their shape.
    let mut done = String::with_capacity(out.len());
    let mut word = String::new();
    let flush = |word: &mut String, done: &mut String| {
        done.push_str(&shape_name(word, today).unwrap_or_else(|| word.clone()));
        word.clear();
    };
    for c in out.chars() {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            word.push(c);
        } else {
            flush(&mut word, &mut done);
            done.push(c);
        }
    }
    flush(&mut word, &mut done);
    done
}

/// "20261221-1245-news" -> "Mon 21 12:45 NEWS" (no day when `today`).
fn shape_name(word: &str, today: NaiveDate) -> Option<String> {
    let id = word.strip_prefix("slot-").unwrap_or(word);
    let (date, rest) = id.split_once('-')?;
    let (hhmm, what) = rest.split_once('-').unwrap_or((rest, ""));
    if date.len() != 8 || hhmm.len() != 4 || !hhmm.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let day = NaiveDate::parse_from_str(date, "%Y%m%d").ok()?;
    let tag = match what.split('-').next().unwrap_or("") {
        "news" => "NEWS",
        "breaking" => "BREAKING",
        "retro" => "RETRO",
        "user" => "JINGLE",
        "reminder" if what.ends_with("-after") => "WELCOME",
        "reminder" => "REMIND",
        "routine" => match what.trim_start_matches("routine-") {
            r if r.starts_with("station_id") || r.starts_with("time_check") => "ID",
            r if r.starts_with("weather") => "WEATHER",
            r if r.starts_with("sign_on") => "SIGN-ON",
            r if r.starts_with("sign_off") => "SIGN-OFF",
            r if r.starts_with("tease") => "LATER",
            _ => "JINGLE",
        },
        _ => "JINGLE",
    };
    let time = format!("{}:{}", &hhmm[..2], &hhmm[2..]);
    Some(if day == today {
        format!("{time} {tag}")
    } else {
        format!("{} {time} {tag}", day.format("%a %d"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_named_by_their_shape() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        assert_eq!(
            name_ids(
                "voiced slot-20261222-1245-news-r4, aired 20261222-1100-routine-time_check.",
                &[],
                today
            ),
            "voiced 12:45 NEWS, aired 11:00 ID."
        );
        assert_eq!(
            name_ids("20261221-1030-reminder-020a08f4-after aired", &[], today),
            "Mon 21 10:30 WELCOME aired"
        );
        assert_eq!(
            name_ids("volume 40 · 12:00", &[], today),
            "volume 40 · 12:00"
        );
    }
}
