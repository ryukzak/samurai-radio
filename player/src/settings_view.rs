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
use crate::mouse::{self, Target, hot_line, key_parts};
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
            // The setting each line shows: (place in the screen order, kind).
            let mut line_rows: Vec<Option<(usize, Kind)>> = vec![];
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
                line_rows.push(None);
            }
            for (group, list) in descriptor.groups() {
                if !lines.is_empty() {
                    lines.push(Line::from(""));
                    line_rows.push(None);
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
                line_rows.push(None);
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
                    line_rows.push(order.iter().position(|&o| o == i).map(|p| (p, s.kind)));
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
            // The Writer tab: the repos the news comes from ([[writer.repos]]).
            if let Some(repos) = form.repos() {
                lines.push(Line::from(""));
                line_rows.push(None);
                lines.push(Line::from(vec![
                    Span::styled(
                        "Repos",
                        Style::default().fg(Color::Red).add_modifier(BOLD),
                    ),
                    Span::styled(
                        "  github = GitHub news, paths = local clones (globs ok); enter edit, x remove",
                        dim(),
                    ),
                ]));
                line_rows.push(None);
                let first = descriptor.settings.len();
                let picked = form.selected_repo();
                for i in 0..=repos.len() {
                    let is_selected = picked == Some(i);
                    if is_selected {
                        selected_line = lines.len();
                    }
                    let marker = if is_selected { "▸ " } else { "  " };
                    let mut style = Style::default();
                    if is_selected {
                        style = style.add_modifier(Modifier::REVERSED);
                    }
                    let editing = form
                        .editing
                        .as_deref()
                        .filter(|_| is_selected && form.editing_repo == Some(i));
                    let spans = match (editing, repos.get(i)) {
                        (Some(e), _) => vec![Span::styled(format!("{marker}{e}▏"), style)],
                        (None, Some(r)) => vec![
                            Span::styled(
                                format!(
                                    "{marker}{:<label_w$}",
                                    r.github.as_deref().unwrap_or("(local only)")
                                ),
                                style.add_modifier(BOLD),
                            ),
                            Span::styled(
                                format!(
                                    " {}",
                                    if r.paths.is_empty() {
                                        "no local clone".to_string()
                                    } else {
                                        r.paths.join(", ")
                                    }
                                ),
                                if is_selected { style } else { dim() },
                            ),
                            // Is each local path a git repo?
                            match r.check() {
                                Ok(ok) if ok.is_empty() => Span::raw(""),
                                Ok(ok) => Span::styled(
                                    format!("  {ok}"),
                                    Style::default().fg(Color::Green),
                                ),
                                Err(why) => Span::styled(
                                    format!("  ✗ {why}"),
                                    Style::default().fg(Color::Red),
                                ),
                            },
                        ],
                        (None, None) => vec![Span::styled(
                            format!("{marker}[+] add a repo (owner/name: ~/src/clone, …)"),
                            style.fg(Color::Green),
                        )],
                    };
                    line_rows.push(Some((first + i, Kind::Text)));
                    lines.push(Line::from(spans));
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
            // Clicks: the row selects; the control changes (a slider by
            // where it is clicked or dragged).
            for (y, row) in line_rows.iter().skip(offset).take(height).enumerate() {
                let Some((place, kind)) = *row else { continue };
                let line = Rect {
                    y: body.y + y as u16,
                    height: 1,
                    ..body
                };
                mouse::add(line, Target::SettingRow(place));
                let x = line.x + 2 + label_w as u16 + 1;
                let control = Rect {
                    x,
                    width: (SLIDER as u16).min(line.right().saturating_sub(x)),
                    ..line
                };
                mouse::add(
                    control,
                    match kind {
                        Kind::Number => Target::Slider {
                            row: place,
                            x: control.x,
                            width: control.width,
                        },
                        _ => Target::SettingToggle(place),
                    },
                );
            }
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
    // Every key label is clickable; [Preview] too.
    let bold = Style::default().add_modifier(BOLD);
    let key = |k: &'static str| key_parts(k, bold, mouse::code_of);
    let text = |t: &'static str| vec![(Span::raw(t), None)];
    let [first, second] =
        Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(keys);
    let lines = if form.editing.is_some() {
        vec![hot_line(
            first,
            [
                text("typing: "),
                key("enter"),
                text(" save  "),
                key("esc"),
                text(" cancel  "),
                key("backspace"),
                text(" delete"),
            ]
            .concat(),
        )]
    } else {
        vec![
            hot_line(
                first,
                [
                    key("↑/↓"),
                    text(" choose  "),
                    key("←/→"),
                    text(" change  "),
                    key("enter"),
                    text(" toggle/edit  "),
                    key("r"),
                    text(" default  "),
                    key("v"),
                    text(if form.current_tab().track == "player" {
                        " hear the radio sound  "
                    } else {
                        " preview  "
                    }),
                    key("tab"),
                    text(" next track  "),
                    vec![(
                        Span::styled(
                            "[Preview]",
                            Style::default().fg(Color::Black).bg(Color::Gray),
                        ),
                        Some(Target::Preview),
                    )],
                ]
                .concat(),
            ),
            hot_line(
                second,
                [
                    key("s/esc"),
                    text(" back  "),
                    key("space"),
                    text(" play/pause  "),
                    key("+/-"),
                    text(" volume  "),
                    key("q"),
                    text(" quit   "),
                    vec![match &form.file_status {
                        Some((text, true)) => (
                            Span::styled(format!("saved to config.toml at once · {text}"), dim()),
                            None,
                        ),
                        Some((text, false)) => (
                            Span::styled(
                                text.clone(),
                                Style::default().fg(Color::Black).bg(Color::Red),
                            ),
                            None,
                        ),
                        None => (Span::styled("saved to config.toml at once", dim()), None),
                    }],
                ]
                .concat(),
            ),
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
        spans.push((Span::styled(text, style), Some(Target::Tab(i))));
        spans.push((Span::raw("  "), None));
    }
    frame.render_widget(Paragraph::new(hot_line(area, spans)), area);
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
        for _ in 0..15 {
            form.key(FormKey::Down);
        }
        let s = screen_of(&form, &station(), 100, 22);
        assert!(s.contains("▸ Fade time"), "{s}");
        assert!(!s.contains("Hiss  "), "scrolled past the top:\n{s}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
