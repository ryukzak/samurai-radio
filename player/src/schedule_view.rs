//! The RUNDOWN panel (docs/rundown-design.md Part B 7.1, P7.4): the
//! TIMELINE's place on the wide screen, on the program clock. One row per slot (time, state
//! glyph, kind badge, HARD and origin when not a plain clock slot, the
//! state and headline or the reason, `locked`), the music between them as
//! one dim line per mix, the played day above a `── now ──` rule. The
//! picked row gets a second line: how it will air. Two lines at the bottom:
//! the glyph legend and the slot keys (clickable).
//!
//! With a program on air (Part A): the title names it and its talk cap, a
//! day ribbon sits on top (─ music, ░ quiet, █ meeting, ▲ now), a rule
//! line starts each daypart, a quiet block is one `░ QUIET` row, and a
//! meeting is a bracket (`┌ 14:00–14:45 MEETING …`) around the rows it
//! holds, closed by its welcome back (`└`). The Programs picker
//! ([`draw_programs`]) is drawn here too.
//!
//! Draws from state only (the station's cached day file).

use std::time::Instant;

use chrono::{DateTime, Local, TimeDelta, Utc};
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};
use unicode_width::UnicodeWidthStr;

use crate::cast::Cast;
use crate::mouse::{self, Target, hot_line};
use crate::player_settings::AirMode;
use crate::slots::program::{self, Block as RBlock, BlockKind, BlockState};
use crate::slots::{Hardness, Origin, Slot, SlotState};
use crate::station::{Past, Station};
use crate::studio::{Focus, SPINNER, Studio};
use crate::style::{BOLD, dim, fit};
use crate::timefmt::clock;

/// The slot keys, as the panel's bottom line shows them.
pub const KEYS: [(&str, char, &str); 9] = [
    ("Enter", '\n', "air now"),
    ("F", 'F', "fill"),
    ("R", 'R', "regen"),
    ("e", 'e', "edit"),
    ("L", 'L', "lock"),
    ("X", 'X', "skip"),
    ("m", 'm', "move"),
    ("a", 'a', "add"),
    ("H", 'H', "host"),
];

/// One line of the panel: the slot it shows (None: music, the now rule).
pub struct SLine {
    pub slot: Option<String>,
    pub line: Line<'static>,
}

/// A kind's colour (as the studio's badges).
pub(crate) fn kind_color(s: &Slot) -> Color {
    match s.kind.as_str() {
        "routine" if s.routine.as_deref() == Some("reminder") => Color::Green,
        "routine" => Color::Blue,
        "news" => Color::Cyan,
        "breaking" => Color::Red,
        "retro" => Color::Magenta,
        _ => Color::Gray,
    }
}

/// The meeting keys (with a program on air), as the panel's last line
/// shows them.
pub const MEETING_KEYS: [(&str, char, &str); 4] = [
    ("E", 'E', "end now"),
    (">", '>', "extend"),
    ("C", 'C', "cancel silence"),
    ("P", 'P', "programs"),
];

pub(crate) fn glyph_style(state: SlotState) -> Style {
    match state {
        SlotState::Aired => Style::default().fg(Color::Green),
        SlotState::Ready => Style::default().fg(Color::Green).add_modifier(BOLD),
        SlotState::Writing | SlotState::Voicing => Style::default().fg(Color::Yellow),
        SlotState::Planned => Style::default().fg(Color::Cyan),
        SlotState::Empty | SlotState::Skipped => dim(),
        SlotState::Missed => Style::default().fg(Color::Red),
    }
}

fn hm(t: DateTime<Utc>) -> String {
    t.with_timezone(&Local).format("%H:%M").to_string()
}

/// True when the mode lets this slot air by itself.
pub fn airs_by_itself(s: &Slot, mode: AirMode) -> bool {
    mode == AirMode::Auto
        || matches!(s.origin, Origin::Merge | Origin::User | Origin::Migrated)
        || program::meeting_routine(s)
}

/// The picked row's second line: how it will air (or did).
pub fn how_it_airs(s: &Slot, station: &Station, studio: &Studio, utc: DateTime<Utc>) -> String {
    let mode = station.settings.air_mode;
    let armed = station
        .slots
        .as_ref()
        .is_some_and(|d| d.entry_of(&s.id).is_some());
    let mut parts = vec![];
    match s.state {
        SlotState::Aired => {
            if let Some(a) = s.aired_at {
                parts.push(format!(
                    "aired {}",
                    crate::timefmt::hms(a.with_timezone(&Local))
                ));
            }
            if let Some(n) = &s.note {
                parts.push(n.clone());
            }
        }
        _ if studio
            .pending_for_slot(&s.id)
            .is_some_and(|p| p.failed.is_some()) =>
        {
            parts.push("F writes it again (the writer failed: the reason is above)".into());
        }
        SlotState::Skipped | SlotState::Missed => {
            parts.push(s.summary());
            parts.push("F fills it again".into());
        }
        _ => {
            if let Some(a) = &s.anchor {
                parts.push(match &a.label {
                    Some(l) => format!("before {l}"),
                    None => "after this track".into(),
                });
            } else if s.hardness == Hardness::Hard {
                parts.push(format!("HARD · breaks in at {}", hm(s.at)));
            } else {
                let end = s.at + s.window();
                parts.push(format!("soft until {}", hm(end)));
                parts.push(match station.episode_end(utc) {
                    Some(e) if e >= s.at.max(utc) && e <= end => {
                        format!("at the {} mix change", hm(e))
                    }
                    _ => "over the mix".into(),
                });
            }
            if let Some(n) = s.note.as_deref().filter(|n| n.starts_with("held:")) {
                parts.push(format!("{n} · airs after the welcome back"));
            } else if s.routine.as_deref() == Some("meeting_after") {
                parts.push("airs over the silence, then the music fades in".into());
            } else if armed {
                parts.push("armed".into());
            } else if !airs_by_itself(s, mode) {
                parts.push("waits for you (MANUAL)".into());
            }
        }
    }
    let mut all = speaker_notes(s, station);
    all.extend(parts);
    all.join(" · ")
}

/// The picked row's cast notes: "Kaede Yūgure (chosen by you)", "with
/// Kenta", "hand-off to 10:00 (Kaede)", "takes it from 09:45 (Kenta)".
fn speaker_notes(s: &Slot, station: &Station) -> Vec<String> {
    let cast = station.cast();
    let Some(id) = s.speaker.as_deref() else {
        return vec![];
    };
    let mut v = vec![];
    let mut who = cast.name(id).to_string();
    if let Some(c) = &s.cohost {
        who.push_str(&format!(" with {}", cast.call(c)));
    }
    if s.speaker_pinned == Some(true) {
        who.push_str(" (chosen by you)");
    } else if !speaker_final(s, handoff_source(station, &s.id).is_some()) {
        who.push_str(" (tentative)");
    }
    v.push(who);
    let desk = station.slots.as_ref();
    if let Some(t) = s.handoff_to.as_deref().and_then(|t| desk?.slot(t)) {
        let to = t.speaker.as_deref().map(|x| cast.call(x)).unwrap_or("?");
        v.push(format!("hand-off to {} ({to})", hm(t.at)));
    }
    if let Some(a) = handoff_source(station, &s.id) {
        let from = a.speaker.as_deref().map(|x| cast.call(x)).unwrap_or("?");
        v.push(format!("takes it from {} ({from})", hm(a.at)));
    }
    v
}

/// A spinner frame for `secs` seconds (ten frames a second).
fn spin(millis: i64) -> &'static str {
    SPINNER[(millis.max(0) / 100) as usize % SPINNER.len()]
}

/// "⠋ 12 s" since `since` (None: nothing known).
fn ticking(since: Option<DateTime<Utc>>, utc: DateTime<Utc>) -> String {
    match since {
        Some(t) => {
            let ms = (utc - t).num_milliseconds().max(0);
            format!(" {} {} s", spin(ms), ms / 1000)
        }
        None => String::new(),
    }
}

/// What a slot being made shows live, instead of its state word: the
/// glyph, the words, their colour.
pub struct Live {
    pub glyph: &'static str,
    pub text: String,
    pub style: Style,
}

/// The live state of a slot being written or voiced: "writing… ⠋ 3 s"
/// from the key press on (a studio write or fill runs for it, whatever
/// the day file says yet), "voicing… ⠋ 12 s" / "voicing… queued #2",
/// or "failed: <why>" (the picked row's second line: F writes it again).
/// None: its state word says it all.
pub fn live(s: &Slot, studio: &Studio, utc: DateTime<Utc>) -> Option<Live> {
    let writing = |text: String| Live {
        glyph: SlotState::Writing.glyph(),
        text,
        style: Style::default().fg(Color::Yellow),
    };
    let failed = |why: &str, retry: &str| Live {
        glyph: SlotState::Missed.glyph(),
        text: if retry.is_empty() {
            format!("failed: {why}")
        } else {
            format!("failed: {why} · {retry}")
        },
        style: Style::default().fg(Color::Red),
    };
    if let Some(p) = studio.pending_for_slot(&s.id) {
        if let Some(why) = &p.failed {
            // The picked row's second line says F writes it again.
            return Some(failed(why, ""));
        }
        if !matches!(s.state, SlotState::Voicing | SlotState::Aired) {
            let secs = Instant::now().saturating_duration_since(p.started);
            return Some(writing(format!(
                "writing… {} {} s",
                SPINNER[(secs.as_millis() / 100) as usize % SPINNER.len()],
                secs.as_secs()
            )));
        }
    }
    match s.state {
        SlotState::Writing => Some(writing(format!("writing…{}", ticking(s.updated_at, utc)))),
        SlotState::Voicing => {
            use crate::voicing::Label;
            let j = crate::slots::migrate::jingle_for(s, &studio.list);
            let label = j.map(|j| studio.voice_queue(Instant::now()).label(j));
            Some(match label {
                Some(Label::Voicing { seconds, .. }) => Live {
                    glyph: SlotState::Voicing.glyph(),
                    text: format!(
                        "voicing… {} {seconds} s",
                        SPINNER[seconds as usize % SPINNER.len()]
                    ),
                    style: Style::default().fg(Color::Yellow),
                },
                Some(Label::Queued(n)) => Live {
                    glyph: SlotState::Voicing.glyph(),
                    text: format!("voicing… queued #{n}"),
                    style: Style::default().fg(Color::Yellow),
                },
                Some(Label::Failed(why)) => failed(&format!("voice: {why}"), "r writes it again"),
                _ => Live {
                    glyph: SlotState::Voicing.glyph(),
                    text: format!("voicing…{}", ticking(s.updated_at, utc)),
                    style: Style::default().fg(Color::Yellow),
                },
            })
        }
        _ => None,
    }
}

/// A speaker's colour: the lead amber, the second magenta, more cyan.
pub fn speaker_color(cast: &Cast, id: &str) -> Color {
    match cast.index(id) {
        Some(0) => Color::LightYellow,
        Some(1) => Color::LightMagenta,
        Some(_) => Color::LightCyan,
        None => Color::Gray,
    }
}

/// The slot's speaker final (docs/cast-design.md 2): written or later,
/// pinned, or named by a hand-off (`taken`). Else tentative (dim).
pub fn speaker_final(s: &Slot, taken: bool) -> bool {
    taken
        || s.speaker_pinned == Some(true)
        || !matches!(
            s.state,
            SlotState::Empty | SlotState::Planned | SlotState::Skipped | SlotState::Missed
        )
}

/// The RUNDOWN row's speaker (section 9.1): "Kenta", a duet "Ken+Kae",
/// "•" when pinned, "→" before a hand-off target (`taken`) and after a
/// hand-off source. None: the slot names no speaker.
pub fn speaker_chip(s: &Slot, cast: &Cast, taken: bool) -> Option<(String, Style)> {
    let id = s.speaker.as_deref()?;
    let mut t = String::new();
    if taken {
        t.push_str("→ ");
    }
    if s.speaker_pinned == Some(true) {
        t.push('•');
    }
    match &s.cohost {
        Some(c) => t.push_str(&cast.duet(id, c)),
        None => t.push_str(cast.call(id)),
    }
    if s.handoff_to.is_some() {
        t.push_str(" →");
    }
    let mut style = Style::default().fg(speaker_color(cast, id));
    if !speaker_final(s, taken) {
        style = style.add_modifier(Modifier::DIM);
    }
    Some((t, style))
}

/// A slot's row: `HH:MM G BADGE [HARD origin] speaker state · headline   locked`
/// (`bracket`: "│ " or "└ " inside a meeting).
#[allow(clippy::too_many_arguments)]
fn slot_line(
    s: &Slot,
    live: Option<Live>,
    width: usize,
    picked: bool,
    now: DateTime<Utc>,
    bracket: &str,
    cast: &Cast,
    taken: bool,
) -> Line<'static> {
    let past = s.at < now && s.state.closed();
    let base = if picked {
        Style::default().add_modifier(Modifier::REVERSED)
    } else if past {
        dim()
    } else {
        Style::default()
    };
    let mark = if picked { "▸" } else { " " };
    let mut spans = vec![
        Span::styled(mark, base),
        Span::styled(bracket.to_string(), base.fg(Color::Red)),
        Span::styled(
            format!("{} ", hm(s.at)),
            if past || picked {
                base
            } else {
                base.fg(Color::Cyan)
            },
        ),
        Span::styled(
            format!("{} ", live.as_ref().map_or(s.state.glyph(), |l| l.glyph)),
            live.as_ref()
                .map_or(glyph_style(s.state), |l| l.style)
                .patch(base),
        ),
        Span::styled(s.badge(), base.fg(kind_color(s)).add_modifier(BOLD)),
    ];
    let mut extra = String::new();
    if s.hardness == Hardness::Hard {
        extra.push_str(" HARD");
    }
    if s.origin != Origin::Clock {
        extra.push(' ');
        extra.push_str(s.origin.word());
    }
    if !extra.is_empty() {
        spans.push(Span::styled(extra, base.fg(Color::Yellow)));
    }
    if let Some((chip, style)) = speaker_chip(s, cast, taken) {
        spans.push(Span::styled(
            format!(" {chip}"),
            if picked { base } else { style.patch(base) },
        ));
    }
    let right = if s.state == SlotState::Aired {
        s.aired_at
            .map(|a| format!("aired {}", hm(a)))
            .unwrap_or_else(|| "aired".into())
    } else if s.locked {
        "locked".into()
    } else {
        String::new()
    };
    let used: usize = spans.iter().map(|x| x.content.width()).sum();
    let room = width.saturating_sub(used + right.width() + 2);
    match live {
        Some(l) => {
            let what = s
                .headline
                .clone()
                .or_else(|| s.label.clone())
                .or_else(|| s.brief.clone())
                .map(|w| format!(" · {w}"))
                .unwrap_or_default();
            let text = fit(&l.text, room.min(l.text.width()));
            let rest = room.saturating_sub(text.width());
            spans.push(Span::styled(
                format!(" {text}"),
                if picked { base } else { l.style },
            ));
            spans.push(Span::styled(fit(&what, rest), base));
        }
        None => spans.push(Span::styled(format!(" {}", fit(&s.summary(), room)), base)),
    }
    spans.push(Span::styled(
        format!(" {right}"),
        base.add_modifier(Modifier::DIM),
    ));
    Line::from(spans)
}

/// A mix's dim line: `      ♪ #79 Sarah Davachi · mix ~14:34–15:31`.
fn music_line(text: &str, width: usize, style: Style) -> Line<'static> {
    Line::from(Span::styled(fit(&format!("       ♪ {text}"), width), style))
}

enum Item<'a> {
    Slot(&'a Slot),
    Music(String, Style),
    Now,
    /// A daypart's rule line.
    Rule(String),
    /// A quiet block's row, or a cancelled meeting's.
    Block(&'a RBlock),
    /// A meeting's `┌` line.
    Open(&'a RBlock),
    /// A meeting's `└` line when it has no welcome back.
    Close(&'a RBlock),
    /// Merge news being written or voiced (no slot yet).
    Merge(String),
}

/// The live meeting whose bracket `s` sits in: the rows it holds (by
/// `block_id` or time) and its welcome back.
fn bracket_of<'a>(s: &Slot, blocks: &'a [RBlock]) -> Option<&'a RBlock> {
    if s.routine.as_deref() == Some("meeting_before") {
        return None;
    }
    blocks.iter().filter(|b| b.silence()).find(|b| {
        s.block_id.as_deref() == Some(b.id.as_str())
            && s.reason != Some(crate::slots::Reason::Quiet)
            || b.covers(s.at)
            || s.at == b.ends_at && s.routine.as_deref() == Some("meeting_after")
    })
}

/// The slot that passes the microphone to `id`, if any.
pub fn handoff_source<'a>(station: &'a Station, id: &str) -> Option<&'a Slot> {
    station
        .slots
        .as_ref()?
        .slots()
        .iter()
        .find(|x| x.handoff_to.as_deref() == Some(id))
}

/// "Afternoon 13:30–17:00 · news :30 · weather 15:00" (a daypart's rule).
fn daypart_text(station: &Station, d: &program::DayPart, utc: DateTime<Utc>) -> String {
    let mut t = format!("{} {}–{}", d.name, hm(d.from), hm(d.to));
    if d.quiet == Some(true) {
        t.push_str(" · quiet, music only");
        return t;
    }
    if let Some(desk) = station.slots.as_ref()
        && let Some(p) = desk.day.as_ref().and_then(|x| x.program.as_ref())
        && p.hosts.as_deref() == Some("by_daypart")
        && let Some((hosts, host)) = p.hosts_at(d.from)
    {
        t.push_str(&format!(" · {}", desk.cast.on_air_text(hosts, host)));
    }
    if let Some(p) = station.slots.as_ref().and_then(|desk| desk.running(utc)) {
        let part = p.part(Some(&d.name));
        let news = match station.slots.as_ref().and_then(|x| x.news_override(utc)) {
            Some(n) if d.to > utc => crate::slots::rest::news_text(n),
            _ => part.news_text(),
        };
        t.push_str(&format!(" · news {news}"));
        if let Some(w) = part.weather_at.as_ref().filter(|w| !w.is_empty()) {
            t.push_str(&format!(" · weather {}", w.join(" ")));
        }
    }
    t
}

/// Merge news on its way, as a RUNDOWN row right under now: `  now  ◐
/// NEWS HARD merge writing… ⠋ 12 s` (its slot comes when it is voiced).
fn merge_line(
    text: &str,
    asked: Option<DateTime<Utc>>,
    utc: DateTime<Utc>,
    width: usize,
) -> Line<'static> {
    let rest = text.strip_prefix("merge news: ").unwrap_or(text);
    let rest = if rest == "writing…" {
        format!("writing…{}", ticking(asked, utc))
    } else {
        rest.to_string()
    };
    let used = 6 + 2 + 4 + 11;
    Line::from(vec![
        Span::styled("  now ", Style::default().fg(Color::Cyan)),
        Span::styled(
            format!("{} ", SlotState::Writing.glyph()),
            Style::default().fg(Color::Yellow),
        ),
        Span::styled("NEWS", Style::default().fg(Color::Cyan).add_modifier(BOLD)),
        Span::styled(" HARD merge", Style::default().fg(Color::Yellow)),
        Span::styled(
            format!(" {}", fit(&rest, width.saturating_sub(used + 1))),
            Style::default().fg(Color::Yellow),
        ),
    ])
}

/// The panel's lines (unscrolled) and the index of the now rule.
pub fn lines(
    station: &Station,
    studio: &Studio,
    utc: DateTime<Utc>,
    width: usize,
) -> (Vec<SLine>, usize) {
    let local = utc.with_timezone(&Local);
    let mut items: Vec<(DateTime<Utc>, u8, Item)> = vec![];
    let hide = studio.slot_hide_past;
    let blocks: &[RBlock] = station
        .slots
        .as_ref()
        .and_then(|d| d.day.as_ref())
        .map(|d| d.blocks.as_slice())
        .unwrap_or(&[]);
    if let Some(desk) = &station.slots {
        if let Some(p) = desk.day.as_ref().and_then(|d| d.program.as_ref()) {
            for d in &p.dayparts {
                if !(hide && d.to < utc) {
                    let text = daypart_text(station, d, utc);
                    items.push((d.from, 0, Item::Rule(text)));
                }
            }
        }
        for b in blocks {
            if hide && b.ends_at < utc {
                continue;
            }
            if b.silence() {
                items.push((b.starts_at, 1, Item::Open(b)));
                let welcome = desk.slots().iter().any(|s| {
                    s.block_id.as_deref() == Some(b.id.as_str())
                        && s.routine.as_deref() == Some("meeting_after")
                });
                if !welcome {
                    items.push((b.ends_at, 1, Item::Close(b)));
                }
            } else {
                items.push((b.starts_at, 1, Item::Block(b)));
            }
        }
        for s in desk.slots() {
            if hide && s.state.closed() && s.at < utc {
                continue;
            }
            items.push((s.at, 1, Item::Slot(s)));
        }
    }
    let day_start = local
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|t| t.and_local_timezone(Local).earliest())
        .map(|t| t.with_timezone(&Utc))
        .unwrap_or(utc);
    if !hide {
        for p in &station.history {
            if let Past::Music {
                number,
                label,
                from,
                to,
                started,
            } = p
            {
                let started = started.with_timezone(&Utc);
                if started < day_start {
                    continue;
                }
                let title = label.split_once(": ").map_or(label.as_str(), |(_, t)| t);
                let n = if *number > 0 {
                    format!("#{number} ")
                } else {
                    String::new()
                };
                items.push((
                    started,
                    0,
                    Item::Music(
                        format!("{n}{title} · played {}–{}", clock(*from), clock(*to)),
                        dim(),
                    ),
                ));
            }
        }
    }
    items.push((utc, 2, Item::Now));
    for text in &station.asap.placeholders {
        items.push((utc, 2, Item::Merge(text.clone())));
    }
    // The mix on now, then the next two.
    let app = &station.app;
    if !app.episodes.is_empty() {
        let left = app.duration.unwrap_or(app.position).max(app.position) - app.position;
        let mut end = utc + TimeDelta::milliseconds((left.max(0.) * 1000.) as i64);
        let ep = app.episode();
        let n = if ep.number > 0 {
            format!("#{} ", ep.number)
        } else {
            String::new()
        };
        let tail = if station.between_tracks() {
            "between tracks".to_string()
        } else if app.duration.is_some() {
            format!("mix on now, ends ~{}", hm(end))
        } else {
            "on now".to_string()
        };
        items.push((
            utc,
            3,
            Item::Music(
                format!("{n}{} · {tail}", ep.title),
                Style::default().fg(Color::Gray),
            ),
        ));
        let mut index = app.current;
        for _ in 0..2 {
            index = crate::playlist::next_index(index, app.episodes.len());
            let e = &app.episodes[index];
            let n = if e.number > 0 {
                format!("#{} ", e.number)
            } else {
                String::new()
            };
            let start = end;
            let text = match e.duration_seconds {
                Some(d) => {
                    end = start + TimeDelta::seconds(d as i64);
                    format!("{n}{} · mix ~{}–{}", e.title, hm(start), hm(end))
                }
                None => format!("{n}{} · mix ~{}", e.title, hm(start)),
            };
            items.push((start, 0, Item::Music(text, dim())));
            if e.duration_seconds.is_none() {
                break;
            }
        }
    }
    items.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    // Nothing picked yet: the next slot shows picked (the keys start there).
    let pick = studio
        .slot_pick
        .clone()
        .filter(|p| station.slots.as_ref().is_some_and(|d| d.slot(p).is_some()))
        .or_else(|| crate::slots::next_up(station.slots.as_ref()?, utc).map(|s| s.id.clone()));
    let mut out = vec![];
    let mut now_at = 0;
    let silence = station.silence();
    for (_, _, item) in items {
        match item {
            Item::Slot(s) => {
                let picked = pick.as_deref() == Some(s.id.as_str());
                let bracket = match bracket_of(s, blocks) {
                    Some(_) if s.routine.as_deref() == Some("meeting_after") => "└ ",
                    Some(_) => "│ ",
                    None => "",
                };
                let taken = handoff_source(station, &s.id).is_some();
                out.push(SLine {
                    slot: Some(s.id.clone()),
                    line: slot_line(
                        s,
                        live(s, studio, utc),
                        width,
                        picked,
                        utc,
                        bracket,
                        station.cast(),
                        taken,
                    ),
                });
                if picked {
                    let how = how_it_airs(s, station, studio, utc);
                    let moving = studio
                        .slot_move
                        .as_ref()
                        .filter(|(id, _)| *id == s.id)
                        .map(|_| {
                            "MOVE: ↑/↓ ±5 min, shift ±1, enter done, esc cancel · ".to_string()
                        })
                        .unwrap_or_default();
                    out.push(SLine {
                        slot: Some(s.id.clone()),
                        line: Line::from(Span::styled(
                            fit(&format!("       {moving}{how}"), width),
                            Style::default().fg(Color::Yellow),
                        )),
                    });
                }
            }
            Item::Merge(text) => out.push(SLine {
                slot: None,
                line: merge_line(&text, station.asap.asked, utc, width),
            }),
            Item::Music(text, style) => out.push(SLine {
                slot: None,
                line: music_line(&text, width, style),
            }),
            Item::Now => {
                now_at = out.len();
                let (lead, label) = match silence {
                    Some(sil) => (
                        " │ ",
                        format!(
                            "── now {} · silence · music paused at {} ",
                            local.format("%H:%M"),
                            clock(sil.paused_at)
                        ),
                    ),
                    None => (" ", format!("── now {} ", local.format("%H:%M"))),
                };
                let rule = "─".repeat(width.saturating_sub(label.width() + lead.width()));
                out.push(SLine {
                    slot: None,
                    line: Line::from(Span::styled(
                        format!("{lead}{label}{rule}"),
                        Style::default().fg(Color::Green).add_modifier(BOLD),
                    )),
                });
            }
            Item::Rule(text) => {
                let label = format!(" ── {text} ");
                let rule = "─".repeat(width.saturating_sub(label.width()));
                out.push(SLine {
                    slot: None,
                    line: Line::from(Span::styled(
                        fit(&format!("{label}{rule}"), width),
                        Style::default().fg(Color::Magenta),
                    )),
                });
            }
            Item::Block(b) => out.push(SLine {
                slot: None,
                line: block_line(b, width, utc),
            }),
            Item::Open(b) => {
                let state = if silence.is_some_and(|s| s.block == b.id) {
                    "active".to_string()
                } else {
                    b.state.word().to_string()
                };
                let label = format!(
                    " ┌ {}–{} MEETING {} · silence · {state} ",
                    hm(b.starts_at),
                    hm(b.ends_at),
                    b.name()
                );
                let rule = "─".repeat(width.saturating_sub(label.width()));
                let style = if b.state == BlockState::Done {
                    dim()
                } else {
                    Style::default().fg(Color::Red).add_modifier(BOLD)
                };
                out.push(SLine {
                    slot: None,
                    line: Line::from(Span::styled(fit(&format!("{label}{rule}"), width), style)),
                });
            }
            Item::Close(b) => out.push(SLine {
                slot: None,
                line: Line::from(Span::styled(
                    fit(
                        &format!(
                            " └ {} end of the meeting · the music comes back",
                            hm(b.ends_at)
                        ),
                        width,
                    ),
                    Style::default().fg(Color::Red),
                )),
            }),
        }
    }
    (out, now_at)
}

/// A quiet block's row (`12:30 ░ QUIET  Lunch · music only   done`), or a
/// cancelled meeting's.
fn block_line(b: &RBlock, width: usize, utc: DateTime<Utc>) -> Line<'static> {
    let (glyph, badge, what, color) = match b.kind {
        BlockKind::Quiet => ("░", "QUIET", "music only".to_string(), Color::Blue),
        BlockKind::Meeting => (
            "–",
            "MEETING",
            format!("{}–{} · no silence", hm(b.starts_at), hm(b.ends_at)),
            Color::Red,
        ),
    };
    let past = b.ends_at < utc || !b.live();
    let base = if past { dim() } else { Style::default() };
    let left = format!(" {} {glyph} ", hm(b.starts_at));
    let right = b.state.word().to_string();
    let used = left.width() + badge.width() + right.width() + 3;
    Line::from(vec![
        Span::styled(left, base.fg(Color::Cyan)),
        Span::styled(badge, base.fg(color).add_modifier(BOLD)),
        Span::styled(
            format!(
                "  {}",
                fit(
                    &format!("{} · {what}", b.name()),
                    width.saturating_sub(used)
                )
            ),
            base,
        ),
        Span::styled(format!(" {right}"), base.add_modifier(Modifier::DIM)),
    ])
}

/// The day ribbon of the program on air: `09 ──░░█▲██── 18` and the
/// dayparts under it.
pub fn ribbon(station: &Station, utc: DateTime<Utc>, width: usize) -> Option<[Line<'static>; 2]> {
    let desk = station.slots.as_ref()?;
    let day = desk.day.as_ref()?;
    let p = day.program.as_ref().filter(|p| p.on_air(utc))?;
    let left = format!(" {} ", p.started_at.with_timezone(&Local).format("%H"));
    let right = format!(" {}", p.ends_at.with_timezone(&Local).format("%H"));
    let cells = width
        .saturating_sub(left.width() + right.width() + 1)
        .max(1);
    let span = (p.ends_at - p.started_at).num_seconds().max(1) as f64;
    let at = |i: usize| p.started_at + TimeDelta::seconds((span * i as f64 / cells as f64) as i64);
    let now_cell = (((utc - p.started_at).num_seconds() as f64 / span) * cells as f64) as usize;
    let mut spans = vec![Span::styled(left, dim())];
    for i in 0..cells {
        let (a, b) = (at(i), at(i + 1));
        let over = |x: &RBlock| x.live() && x.starts_at < b && a < x.ends_at;
        let (c, style) = if i == now_cell.min(cells - 1) {
            ("▲", Style::default().fg(Color::Green).add_modifier(BOLD))
        } else if day.blocks.iter().any(|x| x.silence() && over(x)) {
            ("█", Style::default().fg(Color::Red))
        } else if day
            .blocks
            .iter()
            .any(|x| x.kind == BlockKind::Quiet && over(x))
        {
            ("░", Style::default().fg(Color::Blue))
        } else {
            ("─", dim())
        };
        spans.push(Span::styled(c, style));
    }
    spans.push(Span::styled(right, dim()));
    let parts: Vec<String> = p
        .dayparts
        .iter()
        .map(|d| {
            let q = if d.quiet == Some(true) { "░ " } else { "" };
            format!("{q}{} {}–{}", d.name, hm(d.from), hm(d.to))
        })
        .collect();
    let under = if parts.is_empty() {
        "█ meeting (silence)   ░ quiet (music only)   ▲ now".to_string()
    } else {
        parts.join(" · ")
    };
    Some([
        Line::from(spans),
        Line::from(Span::styled(fit(&format!("    {under}"), width), dim())),
    ])
}

/// The panel's title: `RUNDOWN · Fri 18 Dec · clock 09-18 · lead 45 min`,
/// or with a program on air `RUNDOWN · Fri 8 Jan · Workday 09:00–18:00 ·
/// talk cap 4 min/h`.
pub fn title(station: &Station, utc: DateTime<Utc>) -> String {
    let local = utc.with_timezone(&Local);
    let Some(desk) = &station.slots else {
        return "RUNDOWN".into();
    };
    if let Some(p) = desk.program_on_air(utc) {
        let cap = desk
            .part_at(utc, utc)
            .map(|part| part.talk_cap_seconds() / 60.)
            .unwrap_or(program::DEFAULT_TALK_CAP);
        return format!(
            "RUNDOWN · {} · {} {}–{} · talk cap {} min/h",
            local.format("%a %-d %b"),
            p.name,
            hm(p.started_at),
            hm(p.ends_at),
            cap
        );
    }
    let c = &desk.config;
    let hours = crate::slots::clock::parse_hours(&c.hours)
        .map(|(a, b)| format!("{:02}-{:02}", a / 60, b / 60))
        .unwrap_or_else(|| c.hours.clone());
    let clock = if c.enabled {
        format!("clock {hours}")
    } else {
        "clock off".into()
    };
    format!(
        "RUNDOWN · {} · {clock} · lead {} min",
        local.format("%a %-d %b"),
        c.lead_minutes
    )
}

/// The RUNDOWN panel in `area`.
pub fn draw(frame: &mut Frame, station: &Station, studio: &Studio, utc: DateTime<Utc>, area: Rect) {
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
            format!(" {} ", title(station, utc)),
            Style::default()
                .fg(if focused { Color::Yellow } else { Color::Red })
                .add_modifier(BOLD),
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 3 || inner.width < 10 {
        return;
    }
    let width = inner.width as usize;
    let on_air = station
        .slots
        .as_ref()
        .is_some_and(|d| d.program_on_air(utc).is_some());
    let ribbon = ribbon(station, utc, width).filter(|_| inner.height >= 12);
    let top_h: u16 = if ribbon.is_some() { 2 } else { 0 };
    let bottom_h: u16 = if on_air { 3 } else { 2 };
    if let Some(r) = ribbon {
        frame.render_widget(Paragraph::new(r.to_vec()), Rect { height: 2, ..inner });
    }
    let inner = Rect {
        y: inner.y + top_h,
        height: inner.height - top_h - bottom_h + 2,
        ..inner
    };
    let list_h = inner.height.saturating_sub(2) as usize;
    let (lines, now_at) = lines(station, studio, utc, width);
    // "now" in the upper third; the wheel scrolls from there; keys keep
    // the picked row in view.
    let default_top = now_at.saturating_sub(list_h / 3) as i64;
    let max_top = lines.len().saturating_sub(list_h) as i64;
    let mut top =
        (default_top - i64::from(studio.timeline_scroll)).clamp(0, max_top.max(0)) as usize;
    if studio.timeline_follow
        && let Some(p) = lines
            .iter()
            .position(|l| l.slot.is_some() && l.slot == studio.slot_pick)
    {
        let last = p + 1; // the picked row has its detail line under it
        if p < top {
            top = p;
        } else if last >= top + list_h {
            top = (last + 1).saturating_sub(list_h);
        }
    }
    let shown: Vec<&SLine> = lines.iter().skip(top).take(list_h).collect();
    let mut drawn: Vec<Line> = shown.iter().map(|l| l.line.clone()).collect();
    // ▲ / ▼ when there is more.
    if top > 0 && !drawn.is_empty() {
        drawn[0] = Line::from(Span::styled(
            fit(
                &format!(
                    "  ▲ {} earlier   [h] {} past",
                    top + 1,
                    if studio.slot_hide_past {
                        "show"
                    } else {
                        "hide"
                    }
                ),
                width,
            ),
            dim(),
        ));
    }
    let below = lines.len().saturating_sub(top + list_h);
    if below > 0
        && let Some(last) = drawn.last_mut()
    {
        let later: Vec<String> = lines[top + list_h - 1..]
            .iter()
            .filter_map(|l| l.slot.as_ref())
            .filter_map(|id| station.slots.as_ref()?.slot(id))
            .map(|s| format!("{} {}", hm(s.at), s.badge()))
            .collect();
        let span = match (later.first(), later.last()) {
            (Some(a), Some(b)) if later.len() > 1 => format!(" ({a} … {b})"),
            (Some(a), _) => format!(" ({a})"),
            _ => String::new(),
        };
        *last = Line::from(Span::styled(
            fit(&format!("  ▼ {} later{span}", below + 1), width),
            dim(),
        ));
    }
    for (y, l) in shown.iter().enumerate() {
        let row = Rect {
            y: inner.y + y as u16,
            height: 1,
            ..inner
        };
        let scrolled_off = (y == 0 && top > 0) || (y + 1 == shown.len() && below > 0);
        match &l.slot {
            Some(id) if !scrolled_off => mouse::add(row, Target::SlotRow(id.clone())),
            _ if y == 0 && top > 0 => mouse::add(row, Target::ScheduleKey(KeyCode::Char('h'))),
            _ => {}
        }
    }
    frame.render_widget(
        Paragraph::new(drawn),
        Rect {
            height: list_h as u16,
            ..inner
        },
    );
    // The legend and the keys.
    let legend = Rect {
        y: inner.y + inner.height - 2,
        height: 1,
        ..inner
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            fit(
                "✓aired ●ready ◐writing/voicing ○planned ·empty –skipped/held ✗missed",
                width,
            ),
            dim(),
        ))),
        legend,
    );
    let keys = Rect {
        y: inner.y + inner.height - 1,
        height: 1,
        ..inner
    };
    let key_style = Style::default().fg(Color::Black).bg(Color::Gray);
    let mut parts = vec![];
    for (label, c, what) in KEYS {
        let code = if c == '\n' {
            KeyCode::Enter
        } else {
            KeyCode::Char(c)
        };
        parts.push((
            Span::styled(label, key_style),
            Some(Target::ScheduleKey(code)),
        ));
        parts.push((
            Span::raw(format!(" {what} ")),
            Some(Target::ScheduleKey(code)),
        ));
    }
    frame.render_widget(Paragraph::new(hot_line(keys, parts)), keys);
    if on_air {
        let row = Rect {
            y: inner.y + inner.height,
            height: 1,
            ..inner
        };
        let mut parts = vec![(Span::raw("on a MEETING: "), None)];
        for (label, c, what) in MEETING_KEYS {
            let code = KeyCode::Char(c);
            if c == 'P' {
                parts.push((Span::raw("  "), None));
            }
            parts.push((
                Span::styled(label, key_style),
                Some(Target::ScheduleKey(code)),
            ));
            parts.push((
                Span::raw(format!(" {what} ")),
                Some(Target::ScheduleKey(code)),
            ));
        }
        frame.render_widget(Paragraph::new(hot_line(row, parts)), row);
    }
}

/// The NOW panel's "next" line on the program clock: the next slot that
/// may still air, its state and how.
pub fn next_line(station: &Station, utc: DateTime<Utc>) -> Option<Line<'static>> {
    let s = crate::slots::next_up(station.slots.as_ref()?, utc)?;
    let how = match s.state {
        SlotState::Empty => "being prepared soon".to_string(),
        st => st.word().to_string(),
    };
    // Past its time but still in its window: late, said so.
    let late = (s.at < utc).then(|| (utc - s.at).num_minutes().max(1));
    let red = Style::default().fg(Color::Red).add_modifier(BOLD);
    Some(Line::from(vec![
        match late {
            Some(_) => Span::styled("late ", red),
            None => Span::raw("next "),
        },
        Span::styled(hm(s.at), Style::default().add_modifier(BOLD)),
        match late {
            Some(m) => Span::styled(format!(" ({m} min ago) "), red),
            None => Span::raw(" "),
        },
        Span::styled(
            format!(" {} ", s.badge()),
            Style::default()
                .fg(Color::Black)
                .bg(kind_color(s))
                .add_modifier(BOLD),
        ),
        Span::styled(format!(" {how}"), dim()),
    ]))
}

/// The header's "slots: 2 ready, 1 voicing, 1 writing".
pub fn header_counts(station: &Station) -> Option<String> {
    let desk = station.slots.as_ref()?;
    let count = |st: &[SlotState]| {
        desk.slots()
            .iter()
            .filter(|s| st.contains(&s.state))
            .count()
    };
    let mut parts = vec![];
    for (n, w) in [
        (count(&[SlotState::Ready]), "ready"),
        (count(&[SlotState::Voicing]), "voicing"),
        (count(&[SlotState::Writing, SlotState::Planned]), "writing"),
    ] {
        if n > 0 {
            parts.push(format!("{n} {w}"));
        }
    }
    Some(if parts.is_empty() {
        "slots: none waiting".into()
    } else {
        format!("slots: {}", parts.join(", "))
    })
}

/// The header's program part: "ON AIR: Workday · Afternoon (Kaede) · until
/// 17:00" (the hosts when the day file names them),
/// during a meeting "■ MEETING Sprint review · silent until 14:45", and
/// "talk 0:28 / 4:00 this hour" (a click on the program opens the picker).
pub fn header_parts(station: &Station, utc: DateTime<Utc>) -> Vec<(Span<'static>, Option<Target>)> {
    let mut out = vec![];
    let Some(desk) = station.slots.as_ref() else {
        return out;
    };
    let Some(p) = desk.program_on_air(utc) else {
        return out;
    };
    let (mut part, until) = match p.daypart_at(utc) {
        Some(d) => (format!(" · {}", d.name), d.to),
        None => (String::new(), p.ends_at),
    };
    if let Some((hosts, host)) = desk.hosts_at(utc) {
        part.push_str(&format!(
            " ({})",
            desk.cast.on_air_text(&hosts, host.as_deref())
        ));
    }
    out.push((Span::raw("  "), None));
    out.push((
        Span::styled(
            format!(" PROGRAM: {}{part} · until {} ", p.name, hm(until)),
            Style::default()
                .fg(Color::Black)
                .bg(Color::Magenta)
                .add_modifier(BOLD),
        ),
        Some(Target::Key(KeyCode::Char('P'))),
    ));
    if let Some(s) = station.silence() {
        out.push((Span::raw("  "), None));
        out.push((
            Span::styled(
                format!("■ MEETING {} · until {}", s.title, hm(s.ends_at)),
                Style::default().fg(Color::Red).add_modifier(BOLD),
            ),
            Some(Target::Pane(crate::mouse::Pane::Timeline)),
        ));
    }
    if let (Some(day), Some(part)) = (desk.day.as_ref(), desk.part_at(utc, utc)) {
        out.push((Span::raw("  "), None));
        out.push((
            Span::styled(
                format!(
                    "talk {}/{} this hour",
                    program::mmss(program::aired_talk(day, utc)),
                    program::mmss(part.talk_cap_seconds())
                ),
                Style::default().fg(Color::Cyan),
            ),
            None,
        ));
    }
    out
}

/// NOW's two lines during a meeting's silence (instead of the jingle line
/// and the next slot).
pub fn silence_lines(
    station: &Station,
    utc: DateTime<Utc>,
    width: usize,
) -> Option<[Line<'static>; 2]> {
    let s = station.silence()?;
    let day = station.slots.as_ref()?.day.as_ref()?;
    let total = (s.ends_at - s.starts_at).num_seconds().max(1);
    let gone = (utc - s.starts_at).num_seconds().clamp(0, total);
    let first = format!(
        "■ SILENCE · {} {}–{} · {}/{} min · paused at {}",
        s.title,
        hm(s.starts_at),
        hm(s.ends_at),
        gone / 60,
        total / 60,
        clock(s.paused_at)
    );
    let welcome = day.slots.iter().find(|x| {
        x.block_id.as_deref() == Some(s.block.as_str())
            && x.routine.as_deref() == Some("meeting_after")
    });
    let held = day
        .slots
        .iter()
        .filter(|x| {
            x.note
                .as_deref()
                .is_some_and(|n| n.starts_with("held: meeting"))
        })
        .count();
    let mut second = format!(
        "{} welcome back ({}) → music",
        hm(s.ends_at),
        welcome.map(|w| w.state.word()).unwrap_or("none")
    );
    if held > 0 {
        second.push_str(&format!(" → {held} held"));
    }
    second.push_str(" · E end  > +5  C cancel");
    Some([
        Line::from(Span::styled(
            fit(&first, width),
            Style::default().fg(Color::Red).add_modifier(BOLD),
        )),
        Line::from(Span::styled(
            fit(&second, width),
            Style::default().fg(Color::Yellow),
        )),
    ])
}

/// The Programs picker's state (`P`, docs/rundown-design.md P8.2).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProgramPicker {
    /// The row picked: presets first, then the user's programs.
    pub pick: usize,
    /// Enter was pressed once on this program while another is on air:
    /// the next Enter switches.
    pub confirm: Option<String>,
    /// What the last key did (S, a refusal).
    pub said: Option<String>,
}

/// "every 2h", "15:00", "+0:05 +2:05", "–": the program's weather.
fn weather_text(p: &program::Program) -> String {
    let mut parts: Vec<String> = vec![];
    let base = p.base();
    if let Some(w) = &base.weather_at {
        parts.extend(w.iter().cloned());
    } else if let Some(n) = base.weather_every.filter(|n| *n > 0) {
        parts.push(format!("every {n}h"));
    }
    for d in p.dayparts() {
        if let Some(w) = &d.part.weather_at {
            parts.extend(w.iter().cloned());
        }
    }
    parts.dedup();
    if parts.is_empty() {
        "–".into()
    } else {
        parts.join(" ")
    }
}

/// ":15 :45 / :30": the program's news minutes (its dayparts' too).
fn news_text(p: &program::Program) -> String {
    let mut parts = vec![p.base().news_text()];
    for d in p.dayparts().iter().filter(|d| d.quiet != Some(true)) {
        let t = p.part(Some(&d.name)).news_text();
        if !parts.contains(&t) {
            parts.push(t);
        }
    }
    parts.join(" / ")
}

/// The picker's hosts column: "Kenta", "turns", "by part".
fn hosts_cell(p: &program::Program, cast: &Cast) -> String {
    match p.hosts() {
        "alternate" => "turns".into(),
        "by_daypart" => "by part".into(),
        _ => cast
            .call(p.cfg.part.host.as_deref().or(cast.lead()).unwrap_or(""))
            .to_string(),
    }
}

fn picker_row(p: &program::Program, cast: &Cast, picked: bool, width: usize) -> Line<'static> {
    let name = match (&p.preset, p.builtin) {
        (Some(id), false) => format!("{} ({id})", p.name()),
        _ => p.name().to_string(),
    };
    let auto = if p.auto() { " · auto" } else { "" };
    let text = format!(
        "{} {:<24}{:<13}{:<16}{:<14}{:<10}{:<9}{}{auto}",
        if picked { "▸" } else { " " },
        fit(&name, 23),
        fit(&p.span_text(), 12),
        fit(&news_text(p), 15),
        fit(&weather_text(p), 13),
        format!("{} min/h", p.base().talk_cap_seconds() / 60.),
        p.meetings(),
        fit(&hosts_cell(p, cast), 8)
    );
    let style = if picked {
        Style::default().add_modifier(Modifier::REVERSED)
    } else {
        Style::default()
    };
    Line::from(Span::styled(fit(&format!("  {text}"), width), style))
}

/// The picked program's plan for today: its dayparts, quiet blocks,
/// today's meetings (from the day file), the retro and the sign-off.
fn picker_plan(
    station: &Station,
    p: &program::Program,
    utc: DateTime<Utc>,
    width: usize,
) -> Vec<Line<'static>> {
    let mut out = vec![];
    let days = p
        .cfg
        .days
        .as_ref()
        .map(|d| d.join(" "))
        .unwrap_or_else(|| "every day".into());
    out.push(Line::from(Span::styled(
        fit(
            &format!("  {} · {days} · {}", p.name(), p.span_text()),
            width,
        ),
        Style::default().add_modifier(BOLD),
    )));
    let cast = station.cast();
    out.push(Line::from(Span::raw(fit(
        &format!(
            "    hosts: {} · H changes it",
            cast.hosts_text(p.hosts(), p.cfg.part.host.as_deref())
        ),
        width,
    ))));
    let e = p.expand(utc, program::StartedBy::User);
    let mut rows: Vec<(DateTime<Utc>, String)> = vec![];
    if let Some(s) = e
        .slots
        .iter()
        .find(|s| s.routine.as_deref() == Some("sign_on"))
    {
        rows.push((s.at, "sign-on (today's meetings)".into()));
    }
    for d in &e.program.dayparts {
        let what = if d.quiet == Some(true) {
            format!("{} {}–{} · quiet, music only", d.name, hm(d.from), hm(d.to))
        } else {
            let part = p.part(Some(&d.name));
            let who = if p.hosts() == "by_daypart" && d.host.is_some() {
                format!(
                    " · {}",
                    cast.hosts_text(d.hosts.as_deref().unwrap_or("one"), d.host.as_deref())
                )
            } else {
                String::new()
            };
            format!(
                "{} {}–{} · news {}{who}",
                d.name,
                hm(d.from),
                hm(d.to),
                part.news_text()
            )
        };
        rows.push((d.from, what));
    }
    for b in e.blocks.iter().filter(|b| b.daypart.is_none()) {
        rows.push((
            b.starts_at,
            format!("QUIET {} {}–{}", b.name(), hm(b.starts_at), hm(b.ends_at)),
        ));
    }
    let blocks = station
        .slots
        .as_ref()
        .and_then(|d| d.day.as_ref())
        .map(|d| d.blocks.clone())
        .unwrap_or_default();
    let before = i64::from(p.meeting_before_minutes());
    for b in blocks
        .iter()
        .filter(|b| b.kind == BlockKind::Meeting && b.live() && b.ends_at > utc)
    {
        let what = match p.meetings() {
            "silence" => format!(
                "MEETING {} {}–{} · silence · reminder {} · welcome back {}",
                b.name(),
                hm(b.starts_at),
                hm(b.ends_at),
                hm(b.starts_at - TimeDelta::minutes(before)),
                hm(b.ends_at)
            ),
            "remind" => format!("MEETING {} {} · reminder only", b.name(), hm(b.starts_at)),
            _ => format!("MEETING {} {} · ignored", b.name(), hm(b.starts_at)),
        };
        rows.push((b.starts_at, what));
    }
    for s in e
        .slots
        .iter()
        .filter(|s| s.kind == "retro" || s.routine.as_deref() == Some("sign_off"))
    {
        let what = if s.kind == "retro" {
            format!("retro ({})", s.label.as_deref().unwrap_or("end of day"))
        } else {
            format!("sign-off, then {}", p.after_end())
        };
        rows.push((s.at, what));
    }
    rows.sort_by_key(|r| r.0);
    for (at, what) in rows {
        out.push(Line::from(Span::raw(fit(
            &format!("    {} {what}", hm(at)),
            width,
        ))));
    }
    out
}

/// "THE REST OF TODAY'S PROGRAM": the end, the news and the host of the
/// program on air from now, and the keys that change them.
fn rest_lines(
    desk: &crate::slots::Desk,
    v: &crate::slots::rest::RestView,
    utc: DateTime<Utc>,
    width: usize,
) -> Vec<Line<'static>> {
    let left = (v.ends_at - utc).num_minutes().max(0);
    let news = match v.news_every {
        Some(0) => "no news".to_string(),
        Some(n) => format!("news every {n} min ({})", v.news_text),
        None => format!("news at {}", v.news_text),
    };
    let host = desk.cast.hosts_text(&v.hosts, v.host.as_deref());
    let mut out = vec![
        Line::from(""),
        Line::from(Span::styled(
            fit(
                "  THE REST OF TODAY'S PROGRAM (today only, not config.toml)",
                width,
            ),
            Style::default().fg(Color::Magenta).add_modifier(BOLD),
        )),
    ];
    for row in [
        format!(
            "    until {} ({} h {:02} min more) · + an hour later  - an hour earlier",
            hm(v.ends_at),
            left / 60,
            left % 60
        ),
        format!("    {news} · n: every 15, 30, 60 min, none"),
        format!("    read by {host} · h: the next host"),
    ] {
        out.push(Line::from(Span::raw(fit(&row, width))));
    }
    out
}

/// The Programs picker over `area` (the right column on the wide screen).
pub fn draw_programs(
    frame: &mut Frame,
    station: &Station,
    picker: &ProgramPicker,
    utc: DateTime<Utc>,
    area: Rect,
) {
    use ratatui::widgets::Clear;
    frame.render_widget(Clear, area);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Thick)
        .border_style(Style::default().fg(Color::Yellow))
        .title(Span::styled(
            " PROGRAMS ",
            Style::default().fg(Color::Yellow).add_modifier(BOLD),
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    mouse::add(area, Target::Pane(crate::mouse::Pane::Studio));
    let width = inner.width as usize;
    let Some(desk) = station.slots.as_ref() else {
        frame.render_widget(
            Paragraph::new("the program clock is off (RADIO_SLOTS=0)"),
            inner,
        );
        return;
    };
    let all = desk.programs.all();
    let mut lines = vec![Line::from("")];
    let on_air = desk.program_on_air(utc);
    lines.push(Line::from(Span::styled(
        fit(
            &match on_air {
                Some(p) => {
                    let now = p
                        .daypart_at(utc)
                        .map(|d| format!(" · now: {} until {}", d.name, hm(d.to)))
                        .unwrap_or_default();
                    let by = match p.started_by {
                        program::StartedBy::Auto => "auto start",
                        program::StartedBy::User => "picked here",
                    };
                    format!(
                        "  ON AIR  {} · started {} ({by}) · ends {}{now}",
                        p.name,
                        hm(p.started_at),
                        hm(p.ends_at)
                    )
                }
                None => "  ON AIR  no program · the [schedule] clock".into(),
            },
            width,
        ),
        Style::default().fg(Color::Magenta).add_modifier(BOLD),
    )));
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        fit(
            &format!(
                "  PRESETS {:<18}{:<13}{:<16}{:<14}{:<10}{:<9}hosts",
                "", "length", "news", "weather", "talk cap", "meetings"
            ),
            width,
        ),
        dim(),
    )));
    let n_presets = desk.programs.presets.len();
    for (i, p) in all.iter().enumerate() {
        if i == n_presets {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                fit("  YOURS (config.toml [[program]])", width),
                dim(),
            )));
        }
        lines.push(picker_row(p, &desk.cast, i == picker.pick, width));
    }
    if desk.programs.user.is_empty() {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            fit(
                "  YOURS: none yet · S on Workday copies it into config.toml with auto = true",
                width,
            ),
            dim(),
        )));
    }
    if let Some(e) = &desk.programs.error {
        lines.push(Line::from(Span::styled(
            fit(&format!("  {e}"), width),
            crate::style::red(),
        )));
    }
    lines.push(Line::from(""));
    let picked = all.get(picker.pick).copied();
    if let Some(p) = picked {
        lines.extend(picker_plan(station, p, utc, width));
    }
    let rest = desk
        .rest_view(utc)
        .filter(|v| picked.is_some_and(|p| p.name() == v.name));
    if let Some(v) = &rest {
        lines.extend(rest_lines(desk, v, utc, width));
    }
    lines.push(Line::from(""));
    if let Some(c) = &picker.confirm {
        let on = on_air.map(|p| p.name.as_str()).unwrap_or("it");
        lines.push(Line::from(Span::styled(
            fit(&format!("  Enter again: stop {on} and start {c}"), width),
            Style::default()
                .fg(Color::Black)
                .bg(Color::Yellow)
                .add_modifier(BOLD),
        )));
    } else if let Some(s) = &picker.said {
        lines.push(Line::from(Span::styled(
            fit(&format!("  {s}"), width),
            Style::default().fg(Color::Yellow),
        )));
    }
    let h = inner.height as usize;
    if lines.len() > h.saturating_sub(1) {
        lines.truncate(h.saturating_sub(1));
    }
    frame.render_widget(Paragraph::new(lines), inner);
    // The keys, on the last row.
    let keys = Rect {
        y: inner.y + inner.height.saturating_sub(1),
        height: 1,
        ..inner
    };
    let key_style = Style::default().fg(Color::Black).bg(Color::Gray);
    let ends = picked
        .map(|p| hm(p.ends(program::floor_minute(utc))))
        .unwrap_or_default();
    let start = picked.map(|p| p.start().to_string()).unwrap_or_default();
    let parts = vec![
        (Span::raw("  "), None),
        (
            Span::styled("Enter", key_style),
            Some(Target::Key(KeyCode::Enter)),
        ),
        (
            Span::raw(format!(" start now (ends {ends})  ")),
            Some(Target::Key(KeyCode::Enter)),
        ),
        (
            Span::styled("S", key_style),
            Some(Target::Key(KeyCode::Char('S'))),
        ),
        (
            Span::raw(format!(" start at {start} (auto)  ")),
            Some(Target::Key(KeyCode::Char('S'))),
        ),
        (
            Span::styled("H", key_style),
            Some(Target::Key(KeyCode::Char('H'))),
        ),
        (Span::raw(" hosts  "), Some(Target::Key(KeyCode::Char('H')))),
    ];
    let mut parts = parts;
    if rest.is_some() {
        for (k, what) in [
            ('+', "/"),
            ('-', " end  "),
            ('n', " news  "),
            ('h', " host  "),
        ] {
            parts.push((
                Span::styled(k.to_string(), key_style),
                Some(Target::Key(KeyCode::Char(k))),
            ));
            parts.push((Span::raw(what), Some(Target::Key(KeyCode::Char(k)))));
        }
    }
    parts.extend([
        (
            Span::styled("x", key_style),
            Some(Target::Key(KeyCode::Char('x'))),
        ),
        (
            Span::raw(" stop the program  "),
            Some(Target::Key(KeyCode::Char('x'))),
        ),
        (
            Span::styled("Esc", key_style),
            Some(Target::Key(KeyCode::Esc)),
        ),
        (Span::raw(" close"), Some(Target::Key(KeyCode::Esc))),
    ]);
    frame.render_widget(Paragraph::new(hot_line(keys, parts)), keys);
}

/// The compact header's program: "Workday · Afternoon", during a meeting
/// "Workday · ■ MEETING until 14:45".
pub fn compact_title(station: &Station, utc: DateTime<Utc>) -> Option<String> {
    let p = station.slots.as_ref()?.program_on_air(utc)?;
    Some(match (station.silence(), p.daypart_at(utc)) {
        (Some(s), _) => format!("{} · ■ MEETING until {}", p.name, hm(s.ends_at)),
        (None, Some(d)) => format!("{} · {}", p.name, d.name),
        (None, None) => format!("{} until {}", p.name, hm(p.ends_at)),
    })
}
