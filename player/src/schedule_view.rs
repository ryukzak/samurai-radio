//! The SCHEDULE panel (docs/slots-design.md 7.1): the TIMELINE's place
//! on the wide screen, on the program clock. One row per slot (time, state
//! glyph, kind badge, HARD and origin when not a plain clock slot, the
//! state and headline or the reason, `locked`), the music between them as
//! one dim line per mix, the played day above a `── now ──` rule. The
//! picked row gets a second line: how it will air. Two lines at the bottom:
//! the glyph legend and the slot keys (clickable).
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

use crate::mouse::{self, Target, hot_line};
use crate::player_settings::AirMode;
use crate::slots::{Hardness, Origin, Slot, SlotState};
use crate::station::{Past, Station};
use crate::studio::{Focus, SPINNER, Studio};
use crate::style::{BOLD, dim, fit};
use crate::timefmt::clock;

/// The slot keys, as the panel's bottom line shows them.
pub const KEYS: [(&str, char, &str); 8] = [
    ("Enter", '\n', "air now"),
    ("F", 'F', "fill"),
    ("R", 'R', "regen"),
    ("e", 'e', "edit"),
    ("L", 'L', "lock"),
    ("X", 'X', "skip"),
    ("m", 'm', "move"),
    ("a", 'a', "add"),
];

/// One line of the panel: the slot it shows (None: music, the now rule).
pub struct SLine {
    pub slot: Option<String>,
    pub line: Line<'static>,
}

/// A kind's colour (as the studio's badges).
fn kind_color(s: &Slot) -> Color {
    match s.kind.as_str() {
        "routine" if s.routine.as_deref() == Some("reminder") => Color::Green,
        "routine" => Color::Blue,
        "news" => Color::Cyan,
        "breaking" => Color::Red,
        "retro" => Color::Magenta,
        _ => Color::Gray,
    }
}

fn glyph_style(state: SlotState) -> Style {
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
    mode == AirMode::Auto || matches!(s.origin, Origin::Merge | Origin::User | Origin::Migrated)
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
            if armed {
                parts.push("armed".into());
            } else if !airs_by_itself(s, mode) {
                parts.push("waits for you (MANUAL)".into());
            }
        }
    }
    parts.join(" · ")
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
                Some(Label::Failed(why)) => failed(&format!("voice: {why}"), "R writes it again"),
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

/// A slot's row: `HH:MM G BADGE [HARD origin] state · headline   locked`.
fn slot_line(
    s: &Slot,
    live: Option<Live>,
    width: usize,
    picked: bool,
    now: DateTime<Utc>,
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
        Span::styled(
            format!("{mark}{} ", hm(s.at)),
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
    /// Merge news being written or voiced (no slot yet).
    Merge(String),
}

/// Merge news on its way, as a SCHEDULE row right under now: `  now  ◐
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
    if let Some(desk) = &station.slots {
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
    for (_, _, item) in items {
        match item {
            Item::Slot(s) => {
                let picked = pick.as_deref() == Some(s.id.as_str());
                out.push(SLine {
                    slot: Some(s.id.clone()),
                    line: slot_line(s, live(s, studio, utc), width, picked, utc),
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
                let label = format!("── now {} ", local.format("%H:%M"));
                let rule = "─".repeat(width.saturating_sub(label.width() + 1));
                out.push(SLine {
                    slot: None,
                    line: Line::from(Span::styled(
                        format!(" {label}{rule}"),
                        Style::default().fg(Color::Green).add_modifier(BOLD),
                    )),
                });
            }
        }
    }
    (out, now_at)
}

/// The panel's title: `SCHEDULE · Fri 18 Dec · clock 09-18 · lead 45 min`.
pub fn title(station: &Station, utc: DateTime<Utc>) -> String {
    let local = utc.with_timezone(&Local);
    let Some(desk) = &station.slots else {
        return "SCHEDULE".into();
    };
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
        "SCHEDULE · {} · {clock} · lead {} min",
        local.format("%a %-d %b"),
        c.lead_minutes
    )
}

/// The SCHEDULE panel in `area`.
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
                "✓aired ●ready ◐writing/voicing ○planned ·empty –skipped ✗missed",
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
}

/// The NOW panel's "next" line on the program clock: the next slot that
/// may still air, its state and how.
pub fn next_line(station: &Station, utc: DateTime<Utc>) -> Option<Line<'static>> {
    let s = crate::slots::next_up(station.slots.as_ref()?, utc)?;
    let mode = station.settings.air_mode;
    let how = match s.state {
        SlotState::Ready if !airs_by_itself(s, mode) => {
            "ready · waits for you (MANUAL), Enter airs it".to_string()
        }
        SlotState::Ready => "ready".to_string(),
        st => st.word().to_string(),
    };
    Some(Line::from(vec![
        Span::raw("next slot "),
        Span::styled(hm(s.at), Style::default().add_modifier(BOLD)),
        Span::raw(" "),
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
