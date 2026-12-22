//! The day view's PROGRAM row (the top of the RUNDOWN, `p`) and its DETAIL:
//! a small form for the rest of the program on air (its end, its news, its
//! host) and the programs to start or stop.
//!
//! ◀ ▶ (a click, or ←/→ on the field chosen with ↑/↓ once ⏎ entered the
//! form) change PENDING values only; "Changes" previews what apply would do
//! on a copy of the day file ([`crate::slots::Desk::preview_rest`]);
//! nothing is written until [apply]. [cancel] / esc drops them. The keys
//! are in ui/programs.rs.

use chrono::{DateTime, Utc};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use crate::cast::Cast;
use crate::mouse::{self, Target};
use crate::slots::Desk;
use crate::slots::program::{self, BlockKind, hm};
use crate::slots::rest::{self, RestChange};
use crate::station::Station;
use crate::studio::Studio;
use crate::style::{BOLD, dim, fit};

/// The RUNDOWN key of the PROGRAM row.
pub const ROW: &str = "program";

/// A place in the form (↑/↓ order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Ends,
    News,
    Host,
    Apply,
    Cancel,
    /// A program of the list (its place in `programs.all()`).
    Program(usize),
}

/// A click in the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// The field (a program: picks it).
    Pick(Field),
    /// ◀ (false) or ▶ (true) on a field.
    Step(Field, bool),
    Apply,
    Cancel,
    Start,
    Stop,
}

/// The form's state (in the studio, so DETAIL draws it).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProgramForm {
    /// The keys are in the form (⏎ on the row, `p`): the field they are on.
    pub cursor: Option<Field>,
    /// The pending values (nothing is written until apply).
    pub change: RestChange,
    /// The program run the pending values are for (its name, its start).
    pub of: Option<(String, DateTime<Utc>)>,
    /// The program [start] starts (its place in `programs.all()`).
    pub pick: usize,
    /// ⏎ / [start] once on this program while another is on air: the
    /// next one switches.
    pub confirm: Option<String>,
    /// What the last action did (apply, a refusal).
    pub said: Option<String>,
}

impl ProgramForm {
    /// Drops the pending values (and a switch waiting for its confirm).
    pub fn drop_pending(&mut self) {
        self.change = RestChange::default();
        self.of = None;
        self.confirm = None;
    }

    /// The pending values, if they are for the program on air (a program
    /// that stopped or changed takes them with it).
    pub fn pending(&self, desk: &Desk, utc: DateTime<Utc>) -> RestChange {
        let on = desk
            .program_on_air(utc)
            .map(|p| (p.name.clone(), p.started_at));
        if on.is_some() && on == self.of {
            self.change.clone()
        } else {
            RestChange::default()
        }
    }
}

/// The form's fields in ↑/↓ order: the rest of the program on air (if
/// any), then every program.
pub fn fields(desk: &Desk, utc: DateTime<Utc>) -> Vec<Field> {
    let mut out = vec![];
    if desk.program_on_air(utc).is_some() {
        out.extend([
            Field::Ends,
            Field::News,
            Field::Host,
            Field::Apply,
            Field::Cancel,
        ]);
    }
    out.extend((0..desk.programs.all().len()).map(Field::Program));
    out
}

/// The program's own news minutes now (":15 :45").
pub fn own_news_text(desk: &Desk, utc: DateTime<Utc>) -> String {
    let Some(p) = desk.program_on_air(utc) else {
        return "–".into();
    };
    desk.running(utc)
        .map(|r| r.part(p.daypart_at(utc).map(|d| d.name.as_str())))
        .unwrap_or_default()
        .filled()
        .news_text()
}

/// The news value: "as planned", "every 30 min", "none"; and its minutes.
fn news_value(desk: &Desk, n: Option<u32>, utc: DateTime<Utc>) -> (String, String) {
    match n {
        None => ("as planned".into(), own_news_text(desk, utc)),
        Some(0) => ("none".into(), "–".into()),
        Some(n) => (format!("every {n} min"), rest::news_text(n)),
    }
}

/// Who announces now: the day file's hosts mode and host (none named:
/// the cast's lead alone).
fn hosts_now(desk: &Desk, utc: DateTime<Utc>) -> (String, Option<String>) {
    desk.hosts_at(utc).unwrap_or_else(|| ("one".into(), None))
}

/// The host reading the rest now (its cast id): the single host, if one.
pub fn single_host(desk: &Desk, utc: DateTime<Utc>) -> Option<String> {
    match hosts_now(desk, utc) {
        (m, h) if m == "one" => h
            .as_deref()
            .or(desk.cast.lead())
            .map(|h| desk.cast.canon(h)),
        _ => None,
    }
}

/// The host value as the form shows it.
fn host_value(desk: &Desk, pending: Option<&str>, utc: DateTime<Utc>) -> String {
    if let Some(h) = pending {
        return desk.cast.name(h).to_string();
    }
    match single_host(desk, utc) {
        Some(h) => desk.cast.name(&h).to_string(),
        None => {
            let (m, h) = hosts_now(desk, utc);
            desk.cast.hosts_text(&m, h.as_deref())
        }
    }
}

/// "turns", "by part", "Hanzō": a program's hosts.
fn hosts_cell(p: &program::Program, cast: &Cast) -> String {
    match p.hosts() {
        "alternate" => "turns".into(),
        "by_daypart" => "by part".into(),
        _ => cast
            .call(p.cfg.part.host.as_deref().or(cast.lead()).unwrap_or(""))
            .to_string(),
    }
}

/// ":15 :45 / :30": a program's news minutes (its dayparts' too).
pub fn program_news_text(p: &program::Program) -> String {
    let mut parts = vec![p.base().news_text()];
    for d in p.dayparts().iter().filter(|d| d.quiet != Some(true)) {
        let t = p.part(Some(&d.name)).news_text();
        if !parts.contains(&t) {
            parts.push(t);
        }
    }
    parts.join(" / ")
}

/// "6h · Hanzō · until 14:08 · 2 h 55 min left": the PROGRAM row's text.
pub fn row_text(desk: &Desk, utc: DateTime<Utc>) -> String {
    let Some(p) = desk.program_on_air(utc) else {
        return "none on air · p to start one".into();
    };
    let left = (p.ends_at - utc).num_minutes().max(0);
    let (m, h) = hosts_now(desk, utc);
    format!(
        "{} · {} · until {} · {} h {:02} min left",
        p.name,
        desk.cast.on_air_text(&m, h.as_deref()),
        hm(p.ends_at),
        left / 60,
        left % 60
    )
}

/// "meeting 14:00–15:00 runs past it": the meetings `ends` cuts.
fn meetings_past(desk: &Desk, ends: DateTime<Utc>) -> Option<String> {
    let day = desk.day.as_ref()?;
    let cut: Vec<String> = day
        .blocks
        .iter()
        .filter(|b| b.kind == BlockKind::Meeting && b.live())
        .filter(|b| b.starts_at < ends && b.ends_at > ends)
        .map(|b| {
            format!(
                "meeting {} {}–{} runs past it",
                b.name(),
                hm(b.starts_at),
                hm(b.ends_at)
            )
        })
        .collect();
    (!cut.is_empty()).then(|| cut.join(" · "))
}

/// `s` centered in `width` columns (cut with … when longer).
fn centered(s: &str, width: usize) -> String {
    let s = fit(s, width).trim_end().to_string();
    let pad = width.saturating_sub(s.width());
    format!("{}{s}{}", " ".repeat(pad / 2), " ".repeat(pad - pad / 2))
}

/// `text` in lines of at most `width` columns, broken between words.
fn textwrap_words(text: &str, width: usize) -> Vec<String> {
    let mut out = vec![];
    let mut line = String::new();
    for w in text.split(' ') {
        if !line.is_empty() && line.width() + 1 + w.width() > width {
            out.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(w);
    }
    out.push(line);
    out
}

/// One piece of a form line, and what a click on it does.
struct Seg {
    text: String,
    style: Style,
    hit: Option<Hit>,
}

fn seg(text: impl Into<String>, style: Style, hit: Option<Hit>) -> Seg {
    Seg {
        text: text.into(),
        style,
        hit,
    }
}

fn key_style() -> Style {
    Style::default().fg(Color::Black).bg(Color::Gray)
}

fn on_style() -> Style {
    Style::default()
        .fg(Color::Black)
        .bg(Color::Yellow)
        .add_modifier(BOLD)
}

/// The "Changes" line: what apply would do, or none pending.
pub fn preview_text(
    desk: &Desk,
    change: &RestChange,
    utc: DateTime<Utc>,
) -> Result<String, String> {
    if change.is_empty() {
        return Ok("none · ◀ ▶ change a value, then apply".into());
    }
    let o = desk.preview_rest(change, utc)?;
    let host = change.host.as_deref().map(|h| desk.cast.call(h));
    Ok(format!(
        "{} → {}",
        desk.change_text(change, utc),
        o.text(host)
    ))
}

/// Draws the form in `inner` and its buttons on `area`'s top border.
pub fn draw(
    frame: &mut Frame,
    station: &Station,
    studio: &Studio,
    utc: DateTime<Utc>,
    area: Rect,
    inner: Rect,
) {
    let width = inner.width as usize;
    let Some(desk) = station.slots.as_ref() else {
        frame.render_widget(
            Paragraph::new("the program clock is off (RADIO_SLOTS=0)"),
            inner,
        );
        return;
    };
    let form = &studio.program_form;
    let cursor = form.cursor;
    let change = form.pending(desk, utc);
    let magenta = Style::default().fg(Color::Magenta).add_modifier(BOLD);
    let yellow = Style::default().fg(Color::Yellow);
    let changed = Style::default().fg(Color::Yellow).add_modifier(BOLD);
    let mut lines: Vec<Vec<Seg>> = vec![];
    let on_air = desk.program_on_air(utc);
    match on_air {
        Some(p) => {
            lines.push(vec![seg(
                format!("PROGRAM · {} · on air since {}", p.name, hm(p.started_at)),
                magenta,
                None,
            )]);
            lines.push(vec![]);
            // A field line: label, ◀ value ▶, note.
            let field_line = |f: Field, label: &str, value: String, pending: bool, note: String| {
                let picked = cursor == Some(f);
                let style = if picked {
                    on_style()
                } else if pending {
                    changed
                } else {
                    Style::default()
                };
                vec![
                    seg(format!("  {label:<10}"), yellow, Some(Hit::Pick(f))),
                    seg("◀", key_style(), Some(Hit::Step(f, false))),
                    seg(
                        format!(" {} ", centered(&value, 17)),
                        style,
                        Some(Hit::Pick(f)),
                    ),
                    seg("▶", key_style(), Some(Hit::Step(f, true))),
                    seg(format!("   {note}"), dim(), None),
                ]
            };
            let ends = change.ends.unwrap_or(p.ends_at);
            let mut note = vec![];
            if change.ends.is_some() {
                note.push(format!(
                    "{}, was {}",
                    rest::delta_text(p.ends_at, ends),
                    hm(p.ends_at)
                ));
            }
            if let Some(m) = meetings_past(desk, ends) {
                note.push(m);
            }
            lines.push(field_line(
                Field::Ends,
                "Ends",
                hm(ends),
                change.ends.is_some(),
                note.join(" · "),
            ));
            let news = change.news_every.unwrap_or(p.news_every);
            let (value, minutes) = news_value(desk, news, utc);
            lines.push(field_line(
                Field::News,
                "News",
                value,
                change.news_every.is_some(),
                minutes,
            ));
            lines.push(field_line(
                Field::Host,
                "Host",
                host_value(desk, change.host.as_deref(), utc),
                change.host.is_some(),
                String::new(),
            ));
            let cap = desk
                .part_at(utc, utc)
                .map(|part| format!("{} min / hour", part.talk_cap_seconds() / 60.))
                .unwrap_or_else(|| "–".into());
            lines.push(vec![
                seg(format!("  {:<10}", "Talk cap"), yellow, None),
                seg(format!("  {cap}"), Style::default(), None),
            ]);
            lines.push(vec![seg(
                format!("  {}", "─".repeat(width.saturating_sub(4).min(40))),
                dim(),
                None,
            )]);
            let (text, style) = match preview_text(desk, &change, utc) {
                Ok(t) if change.is_empty() => (t, dim()),
                Ok(t) => (t, changed),
                Err(e) => (e, crate::style::red()),
            };
            // Wrapped under its label.
            let room = width.saturating_sub(13).max(20);
            for (i, part) in textwrap_words(&text, room).into_iter().enumerate() {
                let label = if i == 0 { "Changes" } else { "" };
                lines.push(vec![
                    seg(format!("  {label:<10}"), yellow, None),
                    seg(part, style, None),
                ]);
            }
            let button = |label: &str, f: Field, hit: Hit, color: Color| {
                let style = if cursor == Some(f) {
                    on_style().add_modifier(Modifier::UNDERLINED)
                } else {
                    Style::default()
                        .fg(Color::Black)
                        .bg(color)
                        .add_modifier(BOLD)
                };
                seg(label, style, Some(hit))
            };
            let apply_color = if change.is_empty() {
                Color::DarkGray
            } else {
                Color::Green
            };
            lines.push(vec![
                seg(" ".repeat(12), Style::default(), None),
                button(" apply ", Field::Apply, Hit::Apply, apply_color),
                seg("  ", Style::default(), None),
                button(" cancel ", Field::Cancel, Hit::Cancel, Color::Gray),
            ]);
        }
        None => {
            lines.push(vec![seg("PROGRAM · none on air", magenta, None)]);
            lines.push(vec![seg(
                "  the [schedule] clock runs the day · pick a program below and start it",
                dim(),
                None,
            )]);
        }
    }
    if let Some(c) = &form.confirm {
        let on = on_air.map(|p| p.name.as_str()).unwrap_or("it");
        lines.push(vec![seg(
            format!("  ⏎ / start again: stop {on} and start {c}"),
            on_style(),
            None,
        )]);
    } else if let Some(s) = &form.said {
        lines.push(vec![seg(format!("  {s}"), yellow, None)]);
    }
    lines.push(vec![]);
    lines.push(vec![
        seg("PROGRAMS  ", magenta, None),
        seg(
            " start ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Red)
                .add_modifier(BOLD),
            Some(Hit::Start),
        ),
        seg(" ", Style::default(), None),
        seg(
            " stop ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Gray)
                .add_modifier(BOLD),
            Some(Hit::Stop),
        ),
    ]);
    let mut cursor_line = None;
    for (i, p) in desk.programs.all().iter().enumerate() {
        let f = Field::Program(i);
        if cursor == Some(f) {
            cursor_line = Some(lines.len());
        }
        let picked = form.pick == i;
        let mark = if picked { "▸" } else { " " };
        let mut tail = vec![];
        if p.auto() {
            tail.push("starts by itself".to_string());
        }
        if on_air.is_some_and(|o| o.name == p.name()) {
            tail.push("on air".into());
        }
        let tail = if tail.is_empty() {
            String::new()
        } else {
            format!(" · {}", tail.join(" · "))
        };
        let text = format!(
            "  {mark} {:<16} {:<12} news {:<14} {}{tail}",
            fit(p.name(), 16),
            fit(&p.span_text(), 12),
            fit(&program_news_text(p), 14),
            hosts_cell(p, &desk.cast)
        );
        let style = if cursor == Some(f) {
            on_style()
        } else if picked {
            Style::default().add_modifier(Modifier::REVERSED)
        } else {
            Style::default()
        };
        lines.push(vec![seg(fit(&text, width), style, Some(Hit::Pick(f)))]);
    }
    if let Some(e) = &desk.programs.error {
        lines.push(vec![seg(format!("  {e}"), crate::style::red(), None)]);
    }
    lines.push(vec![seg(
        "  ⏎ start · S starts by itself on its days · H its hosts (config.toml) · x stop",
        dim(),
        None,
    )]);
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
    } else if cursor.is_some() {
        top = 0;
    }
    for (y, segs) in lines.into_iter().skip(top).take(height).enumerate() {
        let y = inner.y + y as u16;
        let mut x = inner.x;
        let end = inner.x + inner.width;
        let mut spans = vec![];
        for s in segs {
            let w = (s.text.width() as u16).min(end.saturating_sub(x));
            if w == 0 {
                break;
            }
            if let Some(h) = s.hit {
                mouse::add(
                    Rect {
                        x,
                        y,
                        width: w,
                        height: 1,
                    },
                    Target::ProgramForm(h),
                );
            }
            spans.push(Span::styled(fit(&s.text, w as usize), s.style));
            x += w;
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)),
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
        );
    }
    use ratatui::crossterm::event::KeyCode;
    let buttons: Vec<(&str, KeyCode, Color)> = match cursor {
        None => vec![(" ⏎ change ", KeyCode::Enter, Color::Red)],
        Some(_) => vec![
            (" ↑↓ field ", KeyCode::Down, Color::Gray),
            (" ←→ change ", KeyCode::Right, Color::Gray),
            (" esc cancel ", KeyCode::Esc, Color::Gray),
        ],
    };
    crate::day_view::border_buttons(frame, area, &buttons);
}
