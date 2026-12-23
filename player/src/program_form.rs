//! The day view's PROGRAM row (the top of the RUNDOWN, `p`) and its DETAIL:
//! a small form for the rest of the program on air (its end, its news, its
//! host) and the programs to start or stop: the picked one (not on air)
//! with its Starts (now, or later today in 15-min steps) and Length (1 h to
//! 12 h in 30-min steps; its own by default), pending until [start].
//!
//! ◀ ▶ (a click, or ←/→ on the field chosen with ↑/↓ once ⏎ entered the
//! form) change PENDING values only; "Changes" previews what apply would do
//! on a copy of the day file ([`crate::slots::Desk::preview_rest`]);
//! nothing is written until [apply]. [cancel] / esc drops them. The keys
//! are in ui/programs.rs.

use chrono::{DateTime, TimeDelta, Utc};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use crate::cast::Cast;
use crate::mouse::{self, Target};
use crate::slots::Desk;
use crate::slots::program::{self, BlockKind, floor_minute, hm};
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
    /// The picked program's start (now, or later today).
    Starts,
    /// The picked program's length.
    Length,
    /// [start] under them.
    Go,
}

/// The pending start of the picked program (nothing is written until
/// [start]); the default is today's: now, for its own length.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StartPlan {
    /// A later start today (None: now).
    pub at: Option<DateTime<Utc>>,
    /// Its length in minutes (None: its own, from the start).
    pub minutes: Option<i64>,
}

/// Starts: a later start moves by this many minutes.
pub const START_STEP: i64 = 15;
/// Length: 30-min steps, from 1 h to 12 h.
pub const LENGTH_STEP: i64 = 30;
pub const LENGTH_MIN: i64 = 60;
pub const LENGTH_MAX: i64 = 12 * 60;

impl StartPlan {
    /// When it starts: the planned time, or now (a planned time that has
    /// come is now).
    pub fn starts(&self, utc: DateTime<Utc>) -> DateTime<Utc> {
        floor_minute(self.at.filter(|a| *a > utc).unwrap_or(utc))
    }

    /// When `p` ends started so: the start plus the length, or its own end.
    pub fn ends(&self, p: &program::Program, utc: DateTime<Utc>) -> DateTime<Utc> {
        let s = self.starts(utc);
        match self.minutes {
            Some(m) => s + TimeDelta::minutes(m),
            None => p.ends(s),
        }
    }

    /// Its length in minutes for `p`.
    pub fn length(&self, p: &program::Program, utc: DateTime<Utc>) -> i64 {
        (self.ends(p, utc) - self.starts(utc)).num_minutes()
    }

    /// The end to start with: None when it is `p`'s own.
    pub fn ends_override(&self, p: &program::Program, utc: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.minutes.map(|_| self.ends(p, utc))
    }
}

/// ◀ ▶ on Starts: now → the next quarter hour → … the last of today.
pub fn step_start(
    at: Option<DateTime<Utc>>,
    more: bool,
    utc: DateTime<Utc>,
) -> Result<Option<DateTime<Utc>>, String> {
    let step = START_STEP * 60;
    let to = match (at.filter(|a| *a > utc), more) {
        (None, false) => return Err("not earlier than now".into()),
        (None, true) => {
            let q = (utc.timestamp().div_euclid(step) + 1) * step;
            DateTime::from_timestamp(q, 0).unwrap_or(utc)
        }
        (Some(t), true) => t + TimeDelta::minutes(START_STEP),
        (Some(t), false) => t - TimeDelta::minutes(START_STEP),
    };
    if to <= utc {
        return Ok(None);
    }
    if crate::slots::local_date(to) != crate::slots::local_date(utc) {
        return Err(format!(
            "today only: {} is the last start",
            hm(to - TimeDelta::minutes(START_STEP))
        ));
    }
    Ok(Some(to))
}

/// ◀ ▶ on Length: to the next 30 minutes, 1 h to 12 h.
pub fn step_length(minutes: i64, more: bool) -> Result<i64, String> {
    let to = if more {
        (minutes.div_euclid(LENGTH_STEP) + 1) * LENGTH_STEP
    } else {
        ((minutes - 1).div_euclid(LENGTH_STEP) * LENGTH_STEP).min(LENGTH_MAX)
    };
    if more && to > LENGTH_MAX {
        Err("12 h at most".into())
    } else if !more && to < LENGTH_MIN {
        Err("1 h at least".into())
    } else {
        Ok(to.max(LENGTH_MIN))
    }
}

/// "8 h", "3 h 53".
pub fn length_text(minutes: i64) -> String {
    match minutes % 60 {
        0 => format!("{} h", minutes / 60),
        m => format!("{} h {m:02}", minutes / 60),
    }
}

/// "22:30", "02:30 tomorrow": an end as the form shows it.
fn end_text(ends: DateTime<Utc>, utc: DateTime<Utc>) -> String {
    let later = crate::slots::local_date(ends) > crate::slots::local_date(utc);
    format!("{}{}", hm(ends), if later { " tomorrow" } else { "" })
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
    /// Its pending Starts and Length.
    pub plan: StartPlan,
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
        self.plan = StartPlan::default();
    }

    /// Picks program `i` (another one: its start plan is the default).
    pub fn pick(&mut self, i: usize) {
        if self.pick != i {
            self.plan = StartPlan::default();
        }
        self.pick = i;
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

/// The picked program when it is not the one on air (Starts and Length
/// are for it).
pub fn to_start(desk: &Desk, pick: usize, utc: DateTime<Utc>) -> Option<&program::Program> {
    let on = desk.program_on_air(utc).map(|p| p.name.as_str());
    desk.programs
        .all()
        .get(pick)
        .copied()
        .filter(|p| Some(p.name()) != on)
}

/// The form's fields in ↑/↓ order: the rest of the program on air (if
/// any), then every program, the picked one followed by its Starts,
/// Length and [start] (when it is not on air).
pub fn fields(desk: &Desk, utc: DateTime<Utc>, pick: usize) -> Vec<Field> {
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
    let plan = to_start(desk, pick, utc).is_some();
    for i in 0..desk.programs.all().len() {
        out.push(Field::Program(i));
        if plan && i == pick {
            out.extend([Field::Starts, Field::Length, Field::Go]);
        }
    }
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

/// The Host field's value now: the single host's id, or `random` when the
/// writer draws the readers (else None: turns, by daypart).
pub fn host_choice(desk: &Desk, utc: DateTime<Utc>) -> Option<String> {
    match hosts_now(desk, utc) {
        (m, _) if m == program::RANDOM => Some(m),
        _ => single_host(desk, utc),
    }
}

/// The Host field's choices: every speaker, then `random` (2+ speakers).
pub fn host_choices(desk: &Desk) -> Vec<String> {
    let mut ids: Vec<String> = desk.cast.speakers.iter().map(|s| s.id.clone()).collect();
    if ids.len() > 1 {
        ids.push(program::RANDOM.into());
    }
    ids
}

/// The host value as the form shows it.
fn host_value(desk: &Desk, pending: Option<&str>, utc: DateTime<Utc>) -> String {
    if let Some(h) = pending {
        if h == program::RANDOM {
            return "at random".into();
        }
        return desk.cast.name(h).to_string();
    }
    match single_host(desk, utc) {
        Some(h) => desk.cast.name(&h).to_string(),
        None => match hosts_now(desk, utc) {
            (m, _) if m == program::RANDOM => "at random".into(),
            (m, h) => desk.cast.hosts_text(&m, h.as_deref()),
        },
    }
}

/// "turns", "by part", "Hanzō/Gogo · random", "Hanzō": a program's hosts.
fn hosts_cell(p: &program::Program, cast: &Cast) -> String {
    match p.hosts() {
        "alternate" => "turns".into(),
        program::RANDOM => {
            let calls: Vec<&str> = cast.speakers.iter().map(|s| s.call()).collect();
            format!("{} · random", calls.join("/"))
        }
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
        return match desk.program_pending(utc) {
            Some(n) => format!(
                "none on air · {} at {}–{}",
                n.name,
                hm(n.started_at),
                hm(n.ends_at)
            ),
            None => "none on air · p to start one".into(),
        };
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

/// A field line: label, ◀ value ▶, note.
fn field_line(
    cursor: Option<Field>,
    f: Field,
    label: &str,
    value: String,
    pending: bool,
    note: String,
) -> Vec<Seg> {
    let style = if cursor == Some(f) {
        on_style()
    } else if pending {
        Style::default().fg(Color::Yellow).add_modifier(BOLD)
    } else {
        Style::default()
    };
    vec![
        seg(
            format!("  {label:<10}"),
            Style::default().fg(Color::Yellow),
            Some(Hit::Pick(f)),
        ),
        seg("◀", key_style(), Some(Hit::Step(f, false))),
        seg(
            format!(" {} ", centered(&value, 17)),
            style,
            Some(Hit::Pick(f)),
        ),
        seg("▶", key_style(), Some(Hit::Step(f, true))),
        seg(format!("   {note}"), dim(), None),
    ]
}

/// The picked program's Starts, Length and [start] (not on air).
fn start_lines(desk: &Desk, form: &ProgramForm, utc: DateTime<Utc>, width: usize) -> Vec<Vec<Seg>> {
    let Some(p) = to_start(desk, form.pick, utc) else {
        return vec![];
    };
    let cursor = form.cursor;
    let plan = &form.plan;
    let starts = plan.starts(utc);
    let ends = plan.ends(p, utc);
    let later = plan.at.is_some_and(|a| a > utc);
    let rule = format!("── start {} ", p.name());
    let room = width.saturating_sub(4).min(40);
    let mut out = vec![vec![seg(
        format!("  {rule}{}", "─".repeat(room.saturating_sub(rule.width()))),
        dim(),
        None,
    )]];
    let start_note = if later {
        let m = (starts - floor_minute(utc)).num_minutes();
        match (m / 60, m % 60) {
            (0, m) => format!("in {m} min"),
            (h, 0) => format!("in {h} h"),
            (h, m) => format!("in {h} h {m} min"),
        }
    } else {
        hm(starts)
    };
    out.push(field_line(
        cursor,
        Field::Starts,
        "Starts",
        if later { hm(starts) } else { "now".into() },
        later,
        start_note,
    ));
    let mut note = vec![format!("ends {}", end_text(ends, utc))];
    if plan.minutes.is_none() {
        note.push("its own length".into());
    }
    if let Some(m) = meetings_past(desk, ends) {
        note.push(m);
    }
    out.push(field_line(
        cursor,
        Field::Length,
        "Length",
        length_text(plan.length(p, utc)),
        plan.minutes.is_some(),
        note.join(" · "),
    ));
    let style = if cursor == Some(Field::Go) {
        on_style().add_modifier(Modifier::UNDERLINED)
    } else {
        Style::default()
            .fg(Color::Black)
            .bg(Color::Red)
            .add_modifier(BOLD)
    };
    out.push(vec![
        seg(" ".repeat(12), Style::default(), None),
        seg(" start ", style, Some(Hit::Start)),
    ]);
    out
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
            let field_line = |f, label: &str, value, pending, note| {
                field_line(cursor, f, label, value, pending, note)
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
            let text = match desk.program_pending(utc) {
                Some(n) => format!(
                    "  the [schedule] clock runs until {} starts at {} (until {}) · x calls it off",
                    n.name,
                    hm(n.started_at),
                    end_text(n.ends_at, utc)
                ),
                None => {
                    "  the [schedule] clock runs the day · pick a program below and start it".into()
                }
            };
            lines.push(vec![seg(text, dim(), None)]);
        }
    }
    if let Some(c) = &form.confirm {
        let stop = match (on_air, desk.program_pending(utc)) {
            (Some(p), _) => format!("stop {}", p.name),
            (None, Some(n)) => format!("call off {} at {}", n.name, hm(n.started_at)),
            (None, None) => "stop it".into(),
        };
        let when = form
            .plan
            .at
            .filter(|a| *a > utc)
            .map(|a| format!(" at {}", hm(a)));
        lines.push(vec![seg(
            format!(
                "  ⏎ / start again: {stop} and start {c}{}",
                when.unwrap_or_default()
            ),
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
        if let Some(n) = desk.program_pending(utc).filter(|n| n.name == p.name()) {
            tail.push(format!("starts at {}", hm(n.started_at)));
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
        if picked {
            if let Some(j) = [Field::Starts, Field::Length, Field::Go]
                .iter()
                .position(|f| cursor == Some(*f))
            {
                cursor_line = Some(lines.len() + 1 + j);
            }
            lines.extend(start_lines(desk, form, utc, width));
        }
    }
    if let Some(e) = &desk.programs.error {
        lines.push(vec![seg(format!("  {e}"), crate::style::red(), None)]);
    }
    lines.push(vec![seg(
        "  ⏎ start · ◀ ▶ its Starts / Length · S starts by itself on its days · H its hosts (config.toml) · x stop",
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
