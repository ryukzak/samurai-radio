//! The one position line, in NOW (wide and compact screens alike), and
//! the jingle's rolling headline under it.
//!
//! Music: "▶ #80 Title  ████████░░░░  23:10 / 1:04:07". While a jingle
//! airs: "JINGLE · NEWS · Kaede Yūgure · 0:07 / 0:18  ██████░░░░" (the
//! speaker when the segment names one; a duet follows its line times),
//! and the line under it scrolls the jingle's headline right to left
//! ([`marquee`]), opening with who reads it ("KAEDE · ..."). A click or
//! drag on the bar seeks the music, or the jingle while one airs.

use std::time::{Duration, Instant};

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::mouse::{Target, hot_line};
use crate::station::Station;
use crate::style::fit;
use crate::style::{self, BOLD};
use crate::timefmt::clock;

/// How fast the headline scrolls, in columns a second.
pub const MARQUEE_CPS: f64 = 8.;
/// Between the end of the headline and its start again.
pub const MARQUEE_GAP: &str = "  ·  ";
/// The bar is never narrower than this (else the title goes).
const MIN_BAR: usize = 8;

/// `text` (one line) in exactly `width` display columns, scrolled
/// `elapsed × MARQUEE_CPS` columns to the left and looping with
/// [`MARQUEE_GAP`]. Text that fits does not move. A wide character cut
/// by either edge shows as a space, so the width is always exact.
pub fn marquee(text: &str, width: usize, elapsed: Duration) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.width() <= width {
        return fit(&text, width);
    }
    // The loop's columns: a character on its first column, None on the
    // second column of a wide one. Zero-width marks ride with the
    // character before them.
    let mut cols: Vec<Option<String>> = vec![];
    for c in text.chars().chain(MARQUEE_GAP.chars()) {
        match c.width().unwrap_or(0) {
            0 => {
                if let Some(Some(last)) = cols.iter_mut().rev().find(|c| c.is_some()) {
                    last.push(c);
                }
            }
            w => {
                cols.push(Some(c.to_string()));
                cols.extend(std::iter::repeat_n(None, w - 1));
            }
        }
    }
    let total = cols.len();
    let offset = (elapsed.as_secs_f64() * MARQUEE_CPS) as usize % total;
    let mut out = String::new();
    let mut i = 0;
    while i < width {
        match &cols[(offset + i) % total] {
            // The second half of a wide character cut by the left edge.
            None => {
                out.push(' ');
                i += 1;
            }
            Some(s) => {
                let w = s.width().max(1);
                if i + w > width {
                    // A wide character cut by the right edge.
                    out.push_str(&" ".repeat(width - i));
                    break;
                }
                out.push_str(s);
                i += w;
            }
        }
    }
    out
}

/// "Kenta Ikazuchi, with Kaede" -> "Kenta, with Kaede": the speaker by
/// the first word of the name.
fn short_who(s: &str) -> String {
    let (name, rest) = s.split_once(", ").map_or((s, None), |(a, b)| (a, Some(b)));
    let first = name.split_whitespace().next().unwrap_or(name);
    match rest {
        Some(r) => format!("{first}, {r}"),
        None => first.to_string(),
    }
}

fn bar(ratio: f64, width: usize) -> (String, String) {
    let filled = ((ratio.clamp(0., 1.) * width as f64).round() as usize).min(width);
    ("█".repeat(filled), "░".repeat(width - filled))
}

/// Draws the position line in `area` (one row) and registers the bar as
/// the seek target.
pub fn draw_position(frame: &mut Frame, station: &Station, area: Rect) {
    draw_position_with(frame, station, area, false);
}

/// The same line; `thin`: a slim `━━━●────` bar (the day view's header,
/// where a solid block would touch the volume bar above).
pub fn draw_position_with(frame: &mut Frame, station: &Station, area: Rect, thin: bool) {
    let width = area.width as usize;
    let red = style::red();
    let empty = style::dim();
    let mut parts: Vec<(Span<'static>, Option<Target>)> = vec![];
    let (prefix_w, time, ratio) = if let Some(j) = station.jingle_now() {
        let room = width.saturating_sub(MIN_BAR + 2).max(1);
        let label_with = |who: String| {
            format!(
                " JINGLE · {} · {who}{} / {} · ←/→ ±5 s · k skip ",
                j.kind.replace('_', " ").to_uppercase(),
                clock(j.position),
                clock(j.duration)
            )
        };
        // The time stays whole: a long name gives way first ("Kenta
        // Ikazuchi, with Kaede" -> "Kenta, with Kaede"), then the key hints.
        let whos = j.speaker.as_deref().map_or(vec![String::new()], |s| {
            vec![format!("{s} · "), format!("{} · ", short_who(s))]
        });
        let full = label_with(whos[0].clone());
        let label = whos
            .iter()
            .map(|w| label_with(w.clone()))
            .find(|l| {
                let keep = l.find(" · ←/→").unwrap_or(l.len());
                l[..keep].width() < room
            })
            .unwrap_or(full);
        let label = fit(&label, room);
        let label = label.trim_end().to_string() + " ";
        let w = label.width();
        parts.push((Span::styled(label, style::on_air()), None));
        parts.push((Span::raw(" "), None));
        let ratio = if j.duration > 0. {
            j.position / j.duration
        } else {
            0.
        };
        (w + 1, String::new(), ratio)
    } else {
        let app = &station.app;
        let total = app.duration.map(clock).unwrap_or_else(|| "--:--".into());
        let time = format!("  {} / {}", clock(app.position), total);
        let play = if app.paused { "⏸ " } else { "▶ " };
        let title = app.now_playing();
        // The title gets what the bar and the time leave, at most 2/5.
        let room = width.saturating_sub(2 + 2 + time.width() + MIN_BAR);
        let title_w = title.width().min(room).min(width * 2 / 5);
        parts.push((
            Span::styled(play, red.add_modifier(BOLD)),
            Some(Target::PlayPause),
        ));
        let mut used = 2;
        if title_w > 0 {
            let t = fit(&title, title_w);
            used += t.width() + 2;
            parts.push((Span::styled(t, Style::default().add_modifier(BOLD)), None));
            parts.push((Span::raw("  "), None));
        }
        (used, time, app.ratio())
    };
    let bar_w = width.saturating_sub(prefix_w + time.width());
    let (done, left) = if thin {
        let n =
            ((ratio.clamp(0., 1.) * bar_w as f64).round() as usize).min(bar_w.saturating_sub(1));
        (
            format!("{}●", "━".repeat(n)),
            "─".repeat(bar_w.saturating_sub(n + 1)),
        )
    } else {
        bar(ratio, bar_w)
    };
    let target = Target::Progress {
        x: area.x + prefix_w as u16,
        width: bar_w as u16,
    };
    parts.push((Span::styled(done, red), None));
    parts.push((Span::styled(left, empty), None));
    if !time.is_empty() {
        parts.push((Span::raw(time), None));
    }
    let line = hot_line(area, parts);
    // One target over the whole bar.
    crate::mouse::add(
        Rect {
            x: area.x + prefix_w as u16,
            width: bar_w as u16,
            height: 1.min(area.height),
            ..area
        },
        target,
    );
    frame.render_widget(Paragraph::new(line), area);
}

/// Draws the jingle's rolling headline in `area` (one row), or nothing
/// while music plays.
pub fn draw_headline(frame: &mut Frame, station: &Station, area: Rect, now: Instant) {
    let Some(j) = station.jingle_now() else {
        return;
    };
    let text = marquee(
        &j.headline,
        area.width as usize,
        now.saturating_duration_since(j.started),
    );
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            text,
            Style::default().fg(Color::Yellow).add_modifier(BOLD),
        ))),
        area,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn a_long_name_shortens_to_its_first_word() {
        assert_eq!(short_who("Kenta Ikazuchi, with Kaede"), "Kenta, with Kaede");
        assert_eq!(short_who("Kaede Yūgure"), "Kaede");
        assert_eq!(short_who("kenta"), "kenta");
    }

    #[test]
    fn short_text_does_not_scroll() {
        for ms in [0, 1000, 60_000] {
            assert_eq!(marquee("Short news", 14, at(ms)), "Short news    ");
        }
        // Exactly the width: still still.
        assert_eq!(marquee("abcd", 4, at(5000)), "abcd");
    }

    #[test]
    fn long_text_scrolls_eight_columns_a_second_and_loops() {
        let text = "Merged: the timeline shows asap news";
        let w = 10;
        assert_eq!(marquee(text, w, at(0)), "Merged: th");
        // 1/8 s: one column.
        assert_eq!(marquee(text, w, at(125)), "erged: the");
        assert_eq!(marquee(text, w, at(1000)), "the timeli");
        // Frame time, not ticks: 0.999 s is still 7 columns.
        assert_eq!(marquee(text, w, at(999)), " the timel");
        // The end, the gap, the start again.
        let total = text.width() + MARQUEE_GAP.width();
        let near_end = (text.width() - 4) as u64 * 125;
        assert_eq!(marquee(text, w, at(near_end)), "news  ·  M");
        // One full loop later it is back where it began.
        assert_eq!(marquee(text, w, at(total as u64 * 125)), "Merged: th");
        assert_eq!(marquee(text, w, at(total as u64 * 125 + 125)), "erged: the");
        // Newlines and runs of spaces read as one space.
        assert_eq!(marquee("a\n\nb   c", 5, at(0)), "a b c");
    }

    #[test]
    fn wide_characters_keep_the_width_exact() {
        let text = "Новости 📻 радио 日本語のニュース and more words";
        for w in [1, 2, 3, 7, 10, 11, 25] {
            for step in 0..120 {
                let s = marquee(text, w, at(step * 125));
                assert_eq!(s.width(), w, "{w} cols at step {step}: {s:?}");
            }
        }
        // A wide character cut by the left edge shows as a space.
        let s = marquee("日本語のニュース速報です", 6, at(125));
        assert_eq!(s, " 本語 ");
        // Cyrillic is one column a letter.
        assert_eq!(
            marquee("Добрый вечер, дамы и господа", 6, at(250)),
            "брый в"
        );
    }

    #[test]
    fn zero_width_or_tiny_areas_are_safe() {
        assert_eq!(marquee("anything long", 0, at(300)), "");
        assert_eq!(marquee("", 5, at(300)), "     ");
    }
}
