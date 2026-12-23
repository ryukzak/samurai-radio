//! The DETAIL pane's timeline of the picked slot's own jingle while it
//! plays: as a replay or a listen (a preview, only the listener hears it;
//! esc cancels it) or airing live. A progress bar with the playhead and
//! elapsed / total, a duet's lines as spans under it (one colour per
//! speaker), how it plays (static in, voice, tail, music back), then the
//! words with their start times, the line spoken now picked out.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use crate::cast::Cast;
use crate::jingles::Jingle;
use crate::segments::Segment;
use crate::slots::SlotState;
use crate::station::{How, Playing, Station};
use crate::style::{BOLD, dim, fit};
use crate::timefmt::clock;

/// One colour per speaker, lead first.
const COLORS: [Color; 4] = [Color::Cyan, Color::Magenta, Color::Yellow, Color::Green];

/// The timeline for slot `s`, if its jingle is the one playing.
pub struct Timeline {
    pub lines: Vec<Line<'static>>,
    /// It plays as a preview: esc (⏎, o) cancels it.
    pub cancel: bool,
}

/// The timeline of `j` (the picked slot's jingle, in `state`), `width`
/// columns wide; None when it is not coming or on air.
pub fn of(station: &Station, j: &Jingle, state: SlotState, width: usize) -> Option<Timeline> {
    let ready = j.ready.as_ref()?;
    let p = station.playing(&ready.audio_path)?;
    let lines = draw(
        &p,
        &ready.segment,
        &j.text,
        station.cast(),
        state,
        width.max(20),
    );
    Some(Timeline {
        lines,
        cancel: p.how == How::Preview,
    })
}

/// The line spoken at `position`: the last one started by then.
fn line_now(seg: &Segment, position: f64) -> Option<usize> {
    let mut now = None;
    for (i, l) in seg.lines.iter().enumerate() {
        match l.start_seconds {
            Some(t) if t <= position => now = Some(i),
            Some(_) => break,
            None => {}
        }
    }
    now
}

fn draw(
    p: &Playing,
    seg: &Segment,
    text: &str,
    cast: &Cast,
    state: SlotState,
    width: usize,
) -> Vec<Line<'static>> {
    let mut out = vec![];
    let total = Some(seg.duration_seconds)
        .filter(|d| *d > 0.)
        .or(p.length)
        .unwrap_or(0.)
        .max(p.position);
    let pos = p.position;
    let speakers = seg.speakers();
    let color_of = |id: &str| {
        let i = speakers.iter().position(|s| *s == id).unwrap_or(0);
        COLORS[i % COLORS.len()]
    };
    // The heading: what plays, and the time.
    let (what, color) = match (p.how, state) {
        (How::Preview, SlotState::Aired) => {
            ("▶ REPLAY · only you hear it, not aired", Color::Yellow)
        }
        (How::Preview, _) => ("▶ LISTEN · only you hear it, not aired", Color::Yellow),
        _ => ("● ON AIR", Color::Red),
    };
    let time = if p.coming {
        format!("coming · 0:00 / {}", clock(total))
    } else {
        format!("{} / {}", clock(pos), clock(total))
    };
    let pad = width.saturating_sub(what.width() + time.width());
    out.push(Line::from(vec![
        Span::styled(what, Style::default().fg(color).add_modifier(BOLD)),
        Span::raw(" ".repeat(pad)),
        Span::styled(time, Style::default().add_modifier(BOLD)),
    ]));
    // The bar: played cells heavy, the rest light; a duet's cells take
    // the colour of the line they fall in.
    let span_at = |t: f64| {
        seg.lines
            .iter()
            .find_map(|l| match (l.start_seconds, l.end_seconds) {
                (Some(a), Some(b)) if a <= t && t < b => Some(color_of(&l.speaker)),
                _ => None,
            })
    };
    let head = if total > 0. {
        ((pos / total * width as f64) as usize).min(width - 1)
    } else {
        0
    };
    let mut bar = vec![];
    for i in 0..width {
        let t = (i as f64 + 0.5) / width as f64 * total;
        let c = span_at(t).unwrap_or(if seg.lines.is_empty() {
            Color::Red
        } else {
            Color::Gray
        });
        let (sym, style) = if i == head && !p.coming {
            ("●", Style::default().fg(Color::White).add_modifier(BOLD))
        } else if i < head && !p.coming {
            ("━", Style::default().fg(c).add_modifier(BOLD))
        } else {
            ("─", Style::default().fg(c).add_modifier(Modifier::DIM))
        };
        bar.push(Span::styled(sym, style));
    }
    out.push(Line::from(bar));
    // A duet: who speaks where, under the bar.
    let timed: Vec<_> = seg
        .lines
        .iter()
        .filter_map(|l| Some((l, l.start_seconds?, l.end_seconds?)))
        .collect();
    if total > 0. && !timed.is_empty() {
        let mut row = vec![];
        let mut x = 0;
        for (l, a, b) in timed {
            let c0 = ((a / total * width as f64) as usize).min(width);
            let c1 = ((b / total * width as f64) as usize).clamp(c0, width);
            if c0 < x || c1 <= c0 {
                continue;
            }
            row.push(Span::raw(" ".repeat(c0 - x)));
            let name = format!("▏{}", cast.call(&l.speaker).to_uppercase());
            row.push(Span::styled(
                fit(&name, c1 - c0).trim_end().to_string(),
                Style::default().fg(color_of(&l.speaker)).add_modifier(BOLD),
            ));
            x = c0 + fit(&name, c1 - c0).trim_end().width();
        }
        out.push(Line::from(row));
    }
    // How it plays; the phase it is in now, picked out.
    let phases: [&str; 4] = if p.break_in {
        ["static in", "voice", "static tail", "music back"]
    } else {
        ["music down", "voice", "music back", ""]
    };
    let now = if p.coming { 0 } else { 1 };
    let mut row = vec![];
    for (i, ph) in phases.iter().filter(|x| !x.is_empty()).enumerate() {
        if i > 0 {
            row.push(Span::styled(" › ", dim()));
        }
        row.push(if i == now {
            Span::styled(
                ph.to_uppercase(),
                Style::default()
                    .fg(Color::Black)
                    .bg(color)
                    .add_modifier(BOLD),
            )
        } else {
            Span::styled(ph.to_string(), dim())
        });
    }
    out.push(Line::from(row));
    out.push(Line::default());
    // The words: a duet line by line with its start time, else the text.
    let at = if p.coming { None } else { line_now(seg, pos) };
    if seg.lines.is_empty() {
        let words = Some(text)
            .filter(|t| !t.trim().is_empty())
            .unwrap_or(&seg.transcript);
        for part in textwrap(&format!("“{}”", words.trim()), width) {
            out.push(Line::from(part));
        }
    } else {
        for (i, l) in seg.lines.iter().enumerate() {
            let start = l
                .start_seconds
                .map_or("  -  ".to_string(), |t| format!("{:>5}", clock(t)));
            let who = format!("{:<7}", cast.call(&l.speaker).to_uppercase());
            let lead = format!("{} {start}  {who} ", if at == Some(i) { "▶" } else { " " });
            let room = width.saturating_sub(lead.width()).max(10);
            let style = if at == Some(i) {
                Style::default().fg(color_of(&l.speaker)).add_modifier(BOLD)
            } else {
                Style::default()
            };
            for (k, part) in textwrap(&l.text, room).into_iter().enumerate() {
                let head = if k == 0 {
                    lead.clone()
                } else {
                    " ".repeat(lead.width())
                };
                out.push(Line::from(vec![
                    Span::styled(head, style.fg(color_of(&l.speaker))),
                    Span::styled(part, style),
                ]));
            }
        }
    }
    out.push(Line::default());
    out.push(Line::from(Span::styled(
        if p.how == How::Preview {
            "esc · ⏎ cancel: stop it, back to the radio"
        } else {
            "k skips it (aired/ records where it was cut)"
        },
        Style::default().fg(Color::Yellow),
    )));
    out.push(Line::from(Span::styled("─".repeat(width), dim())));
    out
}

/// `text` wrapped at spaces to `width` columns.
fn textwrap(text: &str, width: usize) -> Vec<String> {
    let mut out = vec![];
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.width() + 1 + word.width() > width {
            out.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        out.push(line);
    }
    out
}
