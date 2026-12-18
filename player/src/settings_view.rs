//! Draws the settings screen: tabs per track, the form grouped by
//! "group", the selected setting's help, and what is playing (the music
//! keeps going while you tune).

use std::time::Instant;

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};

use crate::form::{Form, Source};
use crate::settings::{Kind, Setting, SettingValue};
use crate::station::Station;

const BOLD: Modifier = Modifier::BOLD;
const SLIDER: usize = 21;

fn dim() -> Style {
    Style::default().fg(Color::DarkGray)
}

/// `━━━━━━━●─────────────`: where `n` sits between min and max.
pub fn slider(s: &Setting, n: f64) -> String {
    let (min, max) = (s.min.unwrap_or(0.), s.max.unwrap_or(1.));
    let t = if max > min {
        ((n - min) / (max - min)).clamp(0., 1.)
    } else {
        0.
    };
    let at = (t * (SLIDER - 1) as f64).round() as usize;
    (0..SLIDER)
        .map(|i| match i.cmp(&at) {
            std::cmp::Ordering::Less => '━',
            std::cmp::Ordering::Equal => '●',
            std::cmp::Ordering::Greater => '─',
        })
        .collect()
}

/// The control column for a setting.
fn control(s: &Setting, v: &SettingValue, editing: Option<&str>) -> String {
    match (s.kind, v) {
        (Kind::Number, SettingValue::Number(n)) => slider(s, *n),
        (Kind::Bool, SettingValue::Bool(b)) => if *b { "[x]" } else { "[ ]" }.into(),
        (Kind::Choice, SettingValue::Text(t)) => format!("‹ {t} ›"),
        (Kind::Text, SettingValue::Text(t)) => match editing {
            Some(e) => format!("\"{e}▏\""),
            None => format!("\"{t}\""),
        },
        _ => String::new(),
    }
}

pub fn draw(frame: &mut Frame, form: &Form, station: &Station, now: Instant) {
    draw_in(frame, frame.area(), form, station, now);
}

/// The settings screen inside `whole` (a centered dialog on the wide
/// screen).
pub fn draw_in(frame: &mut Frame, whole: Rect, form: &Form, station: &Station, now: Instant) {
    let outer = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(Color::Red));
    let area = outer.inner(whole);
    frame.render_widget(ratatui::widgets::Clear, whole);
    frame.render_widget(outer, whole);
    let [header, playing, _, tabs, _, body, _, help, note, keys] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
        Constraint::Length(2),
        Constraint::Length(1),
        Constraint::Length(2),
    ])
    .horizontal_margin(2)
    .areas(area);

    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "SAMURAI RADIO · SETTINGS",
            Style::default().fg(Color::Red).add_modifier(BOLD),
        )))
        .alignment(Alignment::Center),
        header,
    );
    frame.render_widget(Paragraph::new(crate::tui::now_line(station, now)), playing);
    draw_tabs(frame, form, tabs);

    let tab = form.current_tab();
    match &tab.source {
        Source::Missing(why) => {
            let lines = vec![
                Line::from(Span::styled(
                    format!("{} is not installed.", tab.title()),
                    Style::default().add_modifier(BOLD),
                )),
                Line::from(""),
                Line::from(Span::styled(why.clone(), dim())),
                Line::from(""),
                Line::from(Span::styled(
                    format!(
                        "Build it, put radio-{} on PATH or set {}, then open settings again (s).",
                        tab.track,
                        crate::settings::bin_env(&tab.track)
                    ),
                    dim(),
                )),
            ];
            frame.render_widget(Paragraph::new(lines), body);
        }
        Source::Ready {
            descriptor,
            config,
            broken,
            ..
        } => {
            let order = descriptor.screen_order();
            let selected = order.get(form.row).copied();
            let mut lines: Vec<Line> = vec![];
            let mut selected_line = 0;
            // The label column fits the longest label (26 at least).
            let label_w = descriptor
                .settings
                .iter()
                .map(|s| s.label.chars().count())
                .max()
                .unwrap_or(0)
                .clamp(26, 40);
            if let Some(why) = broken {
                lines.push(Line::from(Span::styled(
                    format!("config file unreadable, showing defaults: {why}"),
                    Style::default().fg(Color::Red),
                )));
            }
            for (group, list) in descriptor.groups() {
                if !lines.is_empty() {
                    lines.push(Line::from(""));
                }
                let title = if group.is_empty() {
                    "General".into()
                } else {
                    group
                };
                lines.push(Line::from(Span::styled(
                    title,
                    Style::default().fg(Color::Red).add_modifier(BOLD),
                )));
                for i in list {
                    let s = &descriptor.settings[i];
                    let v = config.value(s);
                    let is_selected = Some(i) == selected;
                    if is_selected {
                        selected_line = lines.len();
                    }
                    let editing = form.editing.as_deref().filter(|_| is_selected);
                    let changed = config.is_set(s) && v != s.default_value();
                    let mut value_style = if changed {
                        Style::default().add_modifier(BOLD)
                    } else {
                        dim()
                    };
                    let mut row_style = Style::default();
                    if is_selected {
                        row_style = row_style.add_modifier(Modifier::REVERSED);
                        value_style = value_style.add_modifier(Modifier::REVERSED);
                    }
                    let marker = if is_selected { "▸ " } else { "  " };
                    lines.push(Line::from(vec![
                        Span::styled(format!("{marker}{:<label_w$}", s.label), row_style),
                        Span::styled(
                            format!(" {:<width$} ", control(s, &v, editing), width = SLIDER),
                            row_style,
                        ),
                        Span::styled(format!("{:<10}", s.show(&v)), value_style),
                        Span::styled(
                            if s.live == Some(true) { " live" } else { "" },
                            Style::default().fg(Color::Green),
                        ),
                    ]));
                }
            }
            let height = body.height as usize;
            let offset = if lines.len() <= height {
                0
            } else {
                selected_line
                    .saturating_sub(height / 2)
                    .min(lines.len() - height)
            };
            frame.render_widget(
                Paragraph::new(
                    lines
                        .into_iter()
                        .skip(offset)
                        .take(height)
                        .collect::<Vec<_>>(),
                ),
                body,
            );
            if let Some(i) = selected {
                let s = &descriptor.settings[i];
                let mut about = vec![
                    Span::styled(s.label.clone(), Style::default().add_modifier(BOLD)),
                    Span::raw(format!(": {}", s.help)),
                ];
                about.push(Span::styled(
                    format!(
                        "  default {}{}",
                        s.show(&s.default_value()),
                        match s.live {
                            Some(true) => " · heard at once",
                            Some(false) => " · from the next jingle",
                            None => "",
                        }
                    ),
                    dim(),
                ));
                frame.render_widget(
                    Paragraph::new(Line::from(about)).wrap(ratatui::widgets::Wrap { trim: true }),
                    help,
                );
            }
        }
    }

    let note_text = form.note(now).or(station.note(now));
    if let Some(n) = note_text {
        frame.render_widget(
            Paragraph::new(Span::styled(
                n.to_string(),
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Yellow)
                    .add_modifier(BOLD),
            )),
            note,
        );
    }
    let key = |k: &'static str| Span::styled(k, Style::default().add_modifier(BOLD));
    let lines = if form.editing.is_some() {
        vec![Line::from(vec![
            Span::raw("typing: "),
            key("enter"),
            Span::raw(" save  "),
            key("esc"),
            Span::raw(" cancel  "),
            key("backspace"),
            Span::raw(" delete"),
        ])]
    } else {
        vec![
            Line::from(vec![
                key("↑/↓"),
                Span::raw(" choose  "),
                key("←/→"),
                Span::raw(" change  "),
                key("enter"),
                Span::raw(" toggle/edit  "),
                key("r"),
                Span::raw(" default  "),
                key("v"),
                Span::raw(if form.current_tab().track == "player" {
                    " hear the radio sound  "
                } else {
                    " preview  "
                }),
                key("tab"),
                Span::raw(" next track"),
            ]),
            Line::from(vec![
                key("s/esc"),
                Span::raw(" back  "),
                key("space"),
                Span::raw(" play/pause  "),
                key("+/-"),
                Span::raw(" volume  "),
                key("q"),
                Span::raw(" quit   "),
                Span::styled("saved to config/<track>.toml at once", dim()),
            ]),
        ]
    };
    frame.render_widget(Paragraph::new(lines), keys);
}

fn draw_tabs(frame: &mut Frame, form: &Form, area: Rect) {
    let mut spans = vec![];
    for (i, tab) in form.tabs.iter().enumerate() {
        let mut text = format!(" {} ", tab.title());
        if !tab.installed() {
            text = format!(" {} (not installed) ", tab.title());
        }
        let mut style = if tab.installed() {
            Style::default()
        } else {
            dim()
        };
        if i == form.tab {
            style = Style::default()
                .fg(Color::Black)
                .bg(Color::Red)
                .add_modifier(BOLD);
        }
        spans.push(Span::styled(text, style));
        spans.push(Span::raw("  "));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::form::FormKey;
    use crate::form::tests::form_in;
    use crate::settings::tests::temp_dir;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    pub(crate) fn screen_of(form: &Form, station: &Station, w: u16, h: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        terminal
            .draw(|f| draw(f, form, station, Instant::now()))
            .unwrap();
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect::<Vec<_>>()
            .chunks(w as usize)
            .map(|row| row.concat() + "\n")
            .collect()
    }

    fn station() -> Station {
        crate::tui::tests::station_of(crate::tui::tests::app())
    }

    #[test]
    fn the_player_tab_shows_groups_sliders_and_help() {
        let dir = temp_dir("view-player");
        let mut form = form_in(&dir);
        form.key(FormKey::Right);
        let s = screen_of(&form, &station(), 100, 40);
        for part in [
            "SAMURAI RADIO · SETTINGS",
            "▶ Episode 78: Artist 78",
            " Player ",
            " Writer (not installed) ",
            " Voice ",
            "Radio sound",
            "▸ Hiss",
            "0.40",
            "live",
            "Band low cut",
            "300 Hz",
            "Band high cut",
            "3400 Hz",
            "Wow and flutter",
            "On air",
            "Min gap between jingles",
            "Music under a jingle",
            "15 %",
            "Playback",
            "Fade time",
            "0.7 s",
            "Hiss: Pink tube-radio hiss",
            "default 0.35 · heard at once",
            "Hiss = 0.40",
            "Breaking news skips the minimum gap",
            "←/→ change",
        ] {
            assert!(s.contains(part), "missing {part:?} in\n{s}");
        }
        // Hiss at 0.40: the knob at 8 of 20.
        assert!(s.contains("━━━━━━━━●────────────"), "{s}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_and_voice_tabs() {
        let dir = temp_dir("view-tabs");
        let mut form = form_in(&dir);
        form.key(FormKey::NextTab);
        let s = screen_of(&form, &station(), 100, 30);
        assert!(s.contains("Writer is not installed."), "{s}");
        assert!(s.contains("RADIO_WRITER_BIN"), "{s}");
        form.key(FormKey::NextTab);
        for _ in 0..4 {
            form.key(FormKey::Down);
        }
        let s = screen_of(&form, &station(), 100, 30);
        for part in [
            "Delivery",
            "Talking speed",
            "1.08 x",
            "Timing",
            "▸ Intro and outro stings",
            "[x]",
            "on",
        ] {
            assert!(s.contains(part), "missing {part:?} in\n{s}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_short_terminal_scrolls_to_the_selection() {
        let dir = temp_dir("view-scroll");
        let mut form = form_in(&dir);
        for _ in 0..13 {
            form.key(FormKey::Down);
        }
        let s = screen_of(&form, &station(), 100, 22);
        assert!(s.contains("▸ Fade time"), "{s}");
        assert!(!s.contains("Hiss  "), "scrolled past the top:\n{s}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
