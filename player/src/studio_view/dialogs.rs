//! The dialogs over either screen: settings, the playlist, write,
//! schedule, the right-click menu and the studio overlay.

use super::*;
use crate::studio::{Editor, Picker};

/// The dialogs over either screen. Returns the playlist's visible rows.
pub fn draw_dialogs(
    frame: &mut Frame,
    station: &mut Station,
    studio: &Studio,
    view: &View,
) -> usize {
    let area = frame.area();
    if studio.dialog.is_some() {
        // Outside the dialog: a click closes it.
        mouse::add(area, Target::Cancel);
    }
    match &studio.dialog {
        Some(Dialog::Settings) => draw_settings(frame, station, view, area),
        Some(Dialog::Playlist) => return draw_playlist(frame, station, area),
        Some(Dialog::Write(ed)) => draw_write(frame, ed, area),
        Some(Dialog::Schedule(p)) => draw_schedule(frame, p, area),
        Some(Dialog::Menu(m)) => draw_menu(frame, m, area),
        Some(Dialog::Overlay) => {
            let r = area.inner(ratatui::layout::Margin::new(1, 1));
            mouse::add(r, Target::Pane(Pane::Studio));
            frame.render_widget(Clear, r);
            draw_studio(frame, station, studio, view, r, true);
        }
        None => {}
    }
    0
}

fn draw_settings(frame: &mut Frame, station: &Station, view: &View, area: Rect) {
    let r = centered(area, 124, 44);
    mouse::add(r, Target::Pane(Pane::Settings));
    crate::settings_view::draw_in(frame, r, view.form, station, view.now);
}

/// The episode list. Returns its visible rows.
fn draw_playlist(frame: &mut Frame, station: &mut Station, area: Rect) -> usize {
    let r = centered(area, 110, 40);
    mouse::add(r, Target::Pane(Pane::Playlist));
    frame.render_widget(Clear, r);
    let block = panel(
        "PLAYLIST · ↑/↓ choose · enter play · c current · esc close",
        true,
    );
    let inner = block.inner(r);
    frame.render_widget(block, r);
    crate::compact_view::draw_list(frame, &mut station.app, inner)
}

/// The write dialog: the kind, the text with its cursor, the buttons.
fn draw_write(frame: &mut Frame, ed: &Editor, area: Rect) {
    let r = centered(area, 96, 22);
    mouse::add(r, Target::Pane(Pane::Dialog));
    frame.render_widget(Clear, r);
    let block = panel(&ed.title, true);
    let inner = block.inner(r);
    frame.render_widget(block, r);
    let [kind, _, text, help] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(2),
    ])
    .horizontal_margin(1)
    .areas(inner);
    let kind_line = write_kind_line(ed, kind);
    frame.render_widget(Paragraph::new(kind_line), kind);
    draw_write_text(frame, ed, text);
    draw_write_help(frame, ed, help);
}

/// "kind: news" for a jingle being edited; else every kind, the chosen
/// one marked, reversed while the kind field has focus, each clickable.
fn write_kind_line(ed: &Editor, kind: Rect) -> Line<'static> {
    if ed.key.is_some() {
        return Line::from(vec![Span::styled("kind: ", dim()), Span::raw(ed.kind())]);
    }
    let mut v: Vec<(Span<'static>, Option<Target>)> = vec![(Span::styled("kind: ", dim()), None)];
    for (i, k) in crate::jingles::KINDS.iter().enumerate() {
        let on = i == ed.kind % crate::jingles::KINDS.len();
        let style = match (on, ed.field == Field::Kind) {
            (true, true) => Style::default().add_modifier(Modifier::REVERSED | BOLD),
            (true, false) => Style::default().add_modifier(BOLD | Modifier::UNDERLINED),
            _ => dim(),
        };
        v.push((
            Span::styled(
                if on {
                    format!("‹ {k} ›")
                } else {
                    format!("  {k}  ")
                },
                style,
            ),
            Some(Target::WriteKind(i)),
        ));
        v.push((Span::raw(" "), None));
    }
    v.push((
        Span::styled(
            if ed.field == Field::Kind {
                "  ←/→, first letter or click"
            } else {
                "  tab or click to change"
            },
            dim(),
        ),
        None,
    ));
    hot_line(kind, v)
}

/// The text with the cursor drawn at its place, scrolled to keep the
/// cursor in view.
fn draw_write_text(frame: &mut Frame, ed: &Editor, text: Rect) {
    let at = ed
        .text
        .char_indices()
        .nth(ed.cursor)
        .map(|(b, _)| b)
        .unwrap_or(ed.text.len());
    let mark = if ed.field == Field::Text { "▏" } else { "" };
    let shown = format!("{}{mark}{}", &ed.text[..at], &ed.text[at..]);
    let body: Vec<Line> = shown
        .split('\n')
        .map(|l| Line::from(l.to_string()))
        .collect();
    let w = text.width.saturating_sub(1).max(1) as usize;
    let upto = wrapped_height(&ed.text[..at], w);
    let scroll = upto.saturating_sub(text.height as usize) as u16;
    mouse::add(text, Target::WriteText);
    frame.render_widget(
        Paragraph::new(body)
            .wrap(Wrap { trim: false })
            .scroll((scroll, 0))
            .block(Block::default().borders(Borders::LEFT).border_style(dim())),
        text,
    );
}

/// The character count, then the Save and Cancel buttons and the keys.
fn draw_write_help(frame: &mut Frame, ed: &Editor, help: Rect) {
    let hint = match ed.field {
        Field::Text if ed.key.is_none() => {
            "type · arrows/home/end move · enter new line · tab kind · ctrl+s save · esc cancel"
        }
        Field::Text => "type · arrows/home/end move · enter new line · ctrl+s save · esc cancel",
        Field::Kind => "←/→ kind · enter save · tab back to the text · esc cancel",
    };
    let [count_row, hint_row] =
        Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(help);
    let buttons = hot_line(
        hint_row,
        vec![
            (button("Save"), Some(Target::Ctrl('s'))),
            (Span::raw(" "), None),
            (button("Cancel"), Some(Target::Key(KeyCode::Esc))),
            (Span::raw("  "), None),
            (
                Span::styled(hint, Style::default().add_modifier(BOLD)),
                None,
            ),
        ],
    );
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            format!(
                "{} characters · the script is written to scripts/ (text only until voiced)",
                ed.text.chars().count()
            ),
            dim(),
        ))),
        count_row,
    );
    frame.render_widget(Paragraph::new(buttons), hint_row);
}

/// The schedule dialog: after this track, in N minutes, at HH:MM.
fn draw_schedule(frame: &mut Frame, p: &Picker, area: Rect) {
    let r = centered(area, 64, 11);
    mouse::add(r, Target::Pane(Pane::Dialog));
    frame.render_widget(Clear, r);
    let block = panel(&format!("ADD TO RUNDOWN {} · {}", p.kind, p.title), true);
    let inner = block.inner(r);
    frame.render_widget(block, r);
    let mut lines = picker_choices(p);
    let body = inner.inner(ratatui::layout::Margin::new(1, 0));
    add_picker_hits(p, body);
    if body.height > 3 {
        lines.push(hot_line(
            Rect {
                y: body.y + 3,
                height: 1,
                ..body
            },
            vec![
                (button("Schedule"), Some(Target::Key(KeyCode::Enter))),
                (Span::raw(" "), None),
                (button("Cancel"), Some(Target::Key(KeyCode::Esc))),
            ],
        ));
    } else {
        lines.push(Line::from(""));
    }
    if let Some(e) = &p.error {
        lines.push(Line::from(Span::styled(e.clone(), red())));
    } else {
        lines.push(Line::from(""));
    }
    lines.push(Line::from(Span::styled(
        "↑/↓ choose · ←/→ or digits minutes · type HH:MM · enter schedule · esc cancel",
        dim(),
    )));
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), body);
}

/// The three choices, the chosen one marked and reversed.
fn picker_choices(p: &Picker) -> Vec<Line<'static>> {
    let mark = |i: usize| if p.choice == i { "▸ " } else { "  " };
    let style = |i: usize| {
        if p.choice == i {
            Style::default().add_modifier(BOLD | Modifier::REVERSED)
        } else {
            Style::default()
        }
    };
    vec![
        Line::from(Span::styled(
            format!("{}after this track (between episodes)", mark(0)),
            style(0),
        )),
        Line::from(Span::styled(
            format!("{}in ‹ {} › minutes (over the music)", mark(1), p.minutes),
            style(1),
        )),
        Line::from(Span::styled(
            format!(
                "{}at {}{} (over the music)",
                mark(2),
                p.clock,
                if p.choice == 2 { "▏" } else { "" }
            ),
            style(2),
        )),
    ]
}

/// The choices' rows, and ‹ and › around the minutes, are clickable.
fn add_picker_hits(p: &Picker, body: Rect) {
    let mark = |i: usize| if p.choice == i { "▸ " } else { "  " };
    for i in 0..3u16 {
        if i < body.height {
            mouse::add(
                Rect {
                    y: body.y + i,
                    height: 1,
                    ..body
                },
                Target::PickerChoice(i as usize),
            );
        }
    }
    if body.height > 1 {
        let before = format!("{}in ", mark(1)).width() as u16;
        let less = Rect {
            x: body.x + before,
            y: body.y + 1,
            width: 1,
            height: 1,
        };
        let more_at = format!("{}in ‹ {} ", mark(1), p.minutes).width() as u16;
        let more = Rect {
            x: body.x + more_at,
            ..less
        };
        mouse::add(less, Target::PickerMinutes(false));
        mouse::add(more, Target::PickerMinutes(true));
    }
}

/// A menu title longer than this is shortened (tui-7).
const MENU_TITLE_MAX: usize = 34;

/// A right-click menu at its place, kept on the screen.
fn draw_menu(frame: &mut Frame, m: &Menu, area: Rect) {
    let w = m
        .items
        .iter()
        .map(|(l, _)| l.width())
        .chain([m.title.width().min(MENU_TITLE_MAX)])
        .max()
        .unwrap_or(10) as u16
        + 6;
    let h = m.items.len() as u16 + 2;
    let w = w.min(area.width);
    let h = h.min(area.height);
    let r = if m.centered {
        centered(area, w, h)
    } else {
        Rect {
            x: m.x.min(area.x + area.width - w),
            y: m.y.min(area.y + area.height - h),
            width: w,
            height: h,
        }
    };
    mouse::add(r, Target::Pane(Pane::Dialog));
    frame.render_widget(Clear, r);
    let title = fit(&m.title, (w as usize).saturating_sub(4));
    let block = panel(title.trim_end(), true);
    let inner = block.inner(r);
    frame.render_widget(block, r);
    let mut lines = vec![];
    for (i, (label, _)) in m.items.iter().enumerate() {
        let on = i == m.choice;
        let style = if on {
            Style::default().add_modifier(Modifier::REVERSED | BOLD)
        } else {
            Style::default()
        };
        lines.push(Line::from(Span::styled(
            fit(&format!(" {label}"), inner.width as usize),
            style,
        )));
        if (i as u16) < inner.height {
            mouse::add(
                Rect {
                    y: inner.y + i as u16,
                    height: 1,
                    ..inner
                },
                Target::MenuItem(i),
            );
        }
    }
    frame.render_widget(Paragraph::new(lines), inner);
}
