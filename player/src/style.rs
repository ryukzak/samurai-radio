//! The screens' shared colors and text styles, and text fitted to a
//! width, so a label looks the same wherever it is drawn.

use ratatui::style::{Color, Modifier, Style};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::State;

pub const BOLD: Modifier = Modifier::BOLD;

/// Secondary text: hints, past rows, notes.
pub fn dim() -> Style {
    Style::default().fg(Color::DarkGray)
}

/// Errors and warnings.
pub fn red() -> Style {
    Style::default().fg(Color::Red)
}

/// The ON AIR lamp: bold white on red.
pub fn on_air() -> Style {
    Style::default()
        .fg(Color::White)
        .bg(Color::Red)
        .add_modifier(BOLD)
}

/// The player state's color: PLAYING green, PAUSED cyan, an error red.
pub fn state_color(state: &State) -> Color {
    match state {
        State::Loading | State::Buffering => Color::Yellow,
        State::Playing => Color::Green,
        State::Paused => Color::Cyan,
        State::Ended => Color::Gray,
        State::Error(_) => Color::Red,
    }
}

/// `s` cut to `width` display columns (with "…") and padded to it.
pub fn fit(s: &str, width: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    let total = s.width();
    for c in s.chars() {
        let w = c.width().unwrap_or(0);
        if total > width && used + w + 1 > width {
            out.push('…');
            used += 1;
            break;
        }
        if used + w > width {
            break;
        }
        out.push(c);
        used += w;
    }
    out.push_str(&" ".repeat(width.saturating_sub(used)));
    out
}
