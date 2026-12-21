//! The JINGLE STUDIO panel: the schedule, the jingle list, the selected
//! text, the running jobs and the key buttons.

use super::*;

/// "voiced 0:11", "⠋ voicing 4 s", "⠋ writing 3 s", "failed (see LOG)",
/// "text only - press v".
/// The text pane's "written 14:05 (25 min ago) · voiced 14:06 (just
/// now)": clock times, with the age while it is under `hours`; "~" marks
/// a time taken from the file. Empty when neither is known.
fn times_of(j: &Jingle, now: DateTime<Local>, hours: f64) -> String {
    let one = |what: &str, at: Option<DateTime<Utc>>, guessed: bool| {
        at.map(|t| {
            let clock = timefmt::clock_time(t, now);
            let age = timefmt::written(t, now, hours);
            let mark = timeline::guess_mark(guessed);
            if age == clock {
                format!("{what} {mark}{clock}")
            } else {
                format!("{what} {mark}{clock} ({age})")
            }
        })
    };
    [
        one("written", j.created, j.created_guessed),
        one("voiced", j.voiced_at, j.voiced_guessed),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

/// "⠋ writing 3 s", "voiced 0:11", "⠋ voicing 4 s (≈35 s)", "queued #2",
/// "voice failed: ...", "failed (see LOG)", "text only - press v", with
/// its colour.
fn state_of(
    j: &Jingle,
    studio: &Studio,
    voice: &crate::voicing::Queue,
    now: Instant,
) -> (String, Style) {
    use crate::voicing::Label;
    if let Some(since) = studio.jobs.regenerating().get(&j.id) {
        return (
            format!(
                "{} writing {} s",
                spinner(now, *since),
                now.saturating_duration_since(*since).as_secs()
            ),
            Style::default().fg(Color::Yellow),
        );
    }
    let label = voice.label(j);
    if label == Label::TextOnly && studio.failed.contains_key(&j.id) {
        return ("failed (see LOG)".into(), red());
    }
    let color = match label {
        Label::Voiced { .. } => Color::Green,
        Label::Voicing { .. } => Color::Yellow,
        Label::Queued(_) => Color::Cyan,
        Label::Failed(_) => Color::Red,
        Label::TextOnly => Color::Magenta,
    };
    (label.text(), Style::default().fg(color))
}

/// A list's first shown row: the last one, moved only as far as needed to
/// show `sel`, and never past the end.
fn scroll_top(
    top: &std::cell::Cell<usize>,
    sel: Option<usize>,
    visible: usize,
    len: usize,
) -> usize {
    let mut t = top.get().min(len.saturating_sub(visible));
    if let Some(i) = sel {
        if i < t {
            t = i;
        } else if visible > 0 && i >= t + visible {
            t = i + 1 - visible;
        }
    }
    top.set(t);
    t
}

/// What every part of the studio panel reads.
struct Panel<'a> {
    station: &'a Station,
    studio: &'a Studio,
    now: Instant,
    local_now: DateTime<Local>,
    focused: bool,
    /// The text width inside the margins.
    width: usize,
    voice: crate::voicing::Queue,
    /// The selected row (none while the timeline picks a music row).
    selected: Option<Sel>,
    /// Jingle ages are relative under this many hours.
    hours: f64,
}

impl Panel<'_> {
    fn sel_style(&self, on: bool) -> Style {
        if on && self.focused {
            Style::default().add_modifier(Modifier::REVERSED | BOLD)
        } else if on {
            Style::default().add_modifier(BOLD)
        } else {
            Style::default()
        }
    }
}

/// The studio panel: schedule, jingles, the selected text, key hints.
pub fn draw_studio(
    frame: &mut Frame,
    station: &Station,
    studio: &Studio,
    view: &View,
    area: Rect,
    focused: bool,
) {
    let block = panel("JINGLE STUDIO", focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let entries = &station.schedule.entries;
    // At most a quarter of the panel (3 rows or more); it scrolls (tui-2).
    let sched_cap = (inner.height / 4).max(3) as usize;
    let schedule_rows = entries.len().clamp(1, sched_cap) as u16 + 1;
    let text_rows = (inner.height / 3).clamp(4, 12);
    let [sched, _, list, sep, text, jobs, hints] = Layout::vertical([
        Constraint::Length(schedule_rows),
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(text_rows),
        Constraint::Length(1),
        Constraint::Length(3),
    ])
    .horizontal_margin(1)
    .areas(inner);
    let index = studio.index(station);
    let rows = studio.rows(station);
    // The timeline ▸ on a music row selects nothing: no studio ▸ either
    // (not the first jingle as a stand-in).
    let selected = if studio.selected.is_none() && studio.timeline_pick.is_some() {
        None
    } else {
        index.and_then(|i| rows.get(i).cloned())
    };
    let p = Panel {
        station,
        studio,
        now: view.now,
        local_now: view.local,
        focused,
        width: inner.width.saturating_sub(2) as usize,
        voice: studio.voice_queue(view.now),
        selected,
        hours: station.settings.jingle_age_relative_hours,
    };
    draw_schedule(frame, &p, sched);
    draw_jingles(frame, &p, list);
    frame.render_widget(
        Paragraph::new(Span::styled("─".repeat(p.width), dim())),
        sep,
    );
    draw_text(frame, &p, text);
    draw_jobs(frame, &p, jobs);
    draw_buttons(frame, hints);
}

/// RUNDOWN: the entries, each with its time and how far it is.
fn draw_schedule(frame: &mut Frame, p: &Panel, sched: Rect) {
    let (station, studio) = (p.station, p.studio);
    let entries = &station.schedule.entries;
    let mut lines = vec![Line::from(Span::styled(
        format!("RUNDOWN ({})", entries.len()),
        Style::default().add_modifier(BOLD),
    ))];
    if entries.is_empty() {
        lines.push(Line::from(Span::styled(
            "  nothing scheduled · t on a jingle, or a in the timeline to add one there",
            dim(),
        )));
    }
    let sched_visible = sched.height.saturating_sub(1) as usize;
    let sel_entry = entries
        .iter()
        .position(|e| p.selected == Some(Sel::Entry(e.n)));
    let sched_top = scroll_top(
        &studio.schedule_top,
        sel_entry,
        sched_visible,
        entries.len(),
    );
    for (k, e) in entries
        .iter()
        .enumerate()
        .skip(sched_top)
        .take(sched_visible)
    {
        let y = 1 + (k - sched_top) as u16;
        if y < sched.height {
            mouse::add(
                Rect {
                    y: sched.y + y,
                    height: 1,
                    ..sched
                },
                Target::StudioRow(Sel::Entry(e.n)),
            );
        }
        let on = p.selected == Some(Sel::Entry(e.n));
        let when = entry_when(&e.when, p.local_now);
        let j = studio.find(&e.jingle);
        let (state, state_style) = j
            .map(|j| state_of(j, studio, &p.voice, p.now))
            .unwrap_or(("missing".into(), dim()));
        let info = j
            .map(|j| j.info.clone())
            .unwrap_or_else(|| crate::kind::KindInfo::of(&e.kind));
        let badge = info.badge();
        let head = format!("{}{} ", if on { "▸ " } else { "  " }, fit(&when, 22));
        let used = head.width() + badge.width() + 3 + state.width() + 3;
        lines.push(Line::from(vec![
            Span::styled(head, p.sel_style(on)),
            badge_span(&badge, info.kind),
            Span::styled(
                format!(" {} ", fit(&e.title, p.width.saturating_sub(used))),
                p.sel_style(on),
            ),
            Span::styled(format!(" {state}"), state_style),
        ]));
    }
    frame.render_widget(Paragraph::new(lines), sched);
}

/// An entry's stored time, and how far it is (live, never the stored
/// "in 5 min").
fn entry_when(when: &When, local_now: DateTime<Local>) -> String {
    match when {
        When::AfterTrack => "after this track".to_string(),
        When::BeforeEpisode { label, .. } => format!("before {label}"),
        When::At { at } => {
            let at = at.with_timezone(&Local);
            // Another day says so (tui-8): "at 16:00 tomorrow (in 23 h)".
            let day = match (at.date_naive() - local_now.date_naive()).num_days() {
                0 => String::new(),
                1 => " tomorrow".into(),
                _ => format!(" {}", at.format("%b %-d")),
            };
            format!(
                "at {}{day} ({})",
                at.format("%H:%M"),
                timefmt::relative(at, local_now)
            )
        }
    }
}

/// A row of the JINGLES list: a jingle being written (its placeholder,
/// selectable: it turns into the jingle), one the writer or the station
/// is making by itself (a slot it fills, merge news: shown, not picked),
/// or a jingle.
enum Row<'a> {
    Pending(&'a crate::studio::Pending),
    Making {
        info: Box<crate::kind::KindInfo>,
        title: String,
        state: String,
    },
    Jingle(&'a Jingle),
}

/// What is being written without a studio job: RUNDOWN slots the writer
/// is writing (its own plan, a calendar reminder) and merge news.
fn making(p: &Panel) -> Vec<Row<'static>> {
    let utc = p.local_now.with_timezone(&Utc);
    let mut rows = vec![];
    for text in &p.station.asap.placeholders {
        if text.ends_with("writing…") {
            let secs = p.station.asap.asked.map(|t| (utc - t).num_seconds().max(0));
            rows.push(Row::Making {
                info: Box::new(crate::kind::KindInfo::of("news")),
                title: "merge news".into(),
                state: match secs {
                    Some(n) => format!("{} writing… {n} s", SPINNER[n as usize % SPINNER.len()]),
                    None => "writing…".into(),
                },
            });
        }
    }
    let kind = p.studio.kind_shown();
    if let Some(desk) = &p.station.slots {
        for s in desk.slots() {
            if s.state != crate::slots::SlotState::Writing
                || p.studio.pending_for_slot(&s.id).is_some()
                || crate::slots::migrate::jingle_for(s, &p.studio.list).is_some()
            {
                continue;
            }
            let info = crate::studio::slot_info(s);
            if kind.is_some_and(|k| info.kind != k) {
                continue;
            }
            let secs = s.updated_at.map(|t| (utc - t).num_seconds().max(0));
            rows.push(Row::Making {
                info: Box::new(info),
                title: format!(
                    "slot {} · {}",
                    timefmt::hm(s.at.with_timezone(&Local)),
                    s.headline
                        .clone()
                        .or_else(|| s.label.clone())
                        .unwrap_or_else(|| s.badge().to_lowercase()),
                ),
                state: match secs {
                    Some(n) => format!("{} writing… {n} s", SPINNER[n as usize % SPINNER.len()]),
                    None => "writing…".into(),
                },
            });
        }
    }
    rows
}

/// JINGLES: the title with the filters, then the list (it keeps its
/// scroll; it moves only to keep the selection in view, so a click does
/// not shift the rows under the mouse, tui-1). The jingles being written
/// come first, right above where the written jingle will be (newest
/// first).
fn draw_jingles(frame: &mut Frame, p: &Panel, list: Rect) {
    let studio = p.studio;
    let [list_title, list_rows] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(list);
    let shown = studio.visible();
    frame.render_widget(
        Paragraph::new(jingles_title(studio, shown.len(), list_title)),
        list_title,
    );
    // What the writer makes by itself first, then the studio's writes
    // (newest first): a write that lands is the first jingle, in its row.
    let mut rows: Vec<Row> = making(p);
    rows.extend(studio.visible_pending().into_iter().map(Row::Pending));
    rows.extend(shown.iter().map(|j| Row::Jingle(j)));
    let visible = list_rows.height as usize;
    let sel_row = rows.iter().position(|r| match (r, &p.selected) {
        (Row::Jingle(j), Some(Sel::Jingle(k))) => &j.key == k,
        (Row::Pending(w), Some(Sel::Pending(id))) => w.id == *id,
        _ => false,
    });
    let top = scroll_top(&studio.list_top, sel_row, visible, rows.len());
    let mut lines = vec![];
    if rows.is_empty() {
        lines.push(Line::from(Span::styled(
            if studio.list.is_empty() {
                "  no jingles yet · g news · i routine · r retro · w write your own"
            } else {
                "  none of this kind (f) or all aired (h)"
            },
            dim(),
        )));
    }
    for (i, row) in rows.iter().enumerate().skip(top).take(visible) {
        let area = Rect {
            y: list_rows.y + (i - top) as u16,
            height: 1,
            ..list_rows
        };
        let on = sel_row == Some(i);
        match row {
            Row::Jingle(j) => {
                mouse::add(area, Target::StudioRow(Sel::Jingle(j.key.clone())));
                lines.push(jingle_line(p, j, on));
            }
            Row::Pending(w) => {
                mouse::add(area, Target::StudioRow(Sel::Pending(w.id)));
                let style = if w.failed.is_some() {
                    red()
                } else {
                    Style::default().fg(Color::Yellow)
                };
                // No place: what it is says it all (room for a reason).
                let title = match (&w.slot, &w.slot_id) {
                    (None, None) => w.what(),
                    _ => format!("{} · {}", w.what(), place_of(p, w)),
                };
                lines.push(making_line(p, &w.info, &title, &w.state(p.now), style, on));
            }
            Row::Making { info, title, state } => {
                lines.push(making_line(
                    p,
                    info,
                    title,
                    state,
                    Style::default().fg(Color::Yellow),
                    false,
                ));
            }
        }
    }
    frame.render_widget(Paragraph::new(lines), list_rows);
}

/// Where a write goes: its slot's time now (a moved slot keeps its id),
/// else [`crate::studio::Pending::place`].
fn place_of(p: &Panel, w: &crate::studio::Pending) -> String {
    if w.slot.is_some() {
        return w.place();
    }
    w.slot_id
        .as_ref()
        .and_then(|id| p.station.slots.as_ref()?.slot(id))
        .map(|s| format!("slot {}", timefmt::hm(s.at.with_timezone(&Local))))
        .unwrap_or_else(|| w.place())
}

/// A row being written: the kind badge, what and where, its live state
/// (wider than a jingle's: the reason of a failure fits).
fn making_line(
    p: &Panel,
    info: &crate::kind::KindInfo,
    title: &str,
    state: &str,
    style: Style,
    on: bool,
) -> Line<'static> {
    let kind_w = 20;
    // The title as long as it is (up to the jingles' title and mark
    // columns), the rest for the state: a failure's reason fits.
    let title_w = title
        .width()
        .min(p.width.saturating_sub(kind_w + 28))
        .max(10);
    let state_w = p.width.saturating_sub(kind_w + title_w + 5);
    let badge = info.badge();
    let mut b = badge_span(&fit(&badge, kind_w - 2), info.kind);
    b.content = fit(&b.content, kind_w).into();
    Line::from(vec![
        Span::styled(if on { "▸ " } else { "  " }, p.sel_style(on)),
        b,
        Span::raw(" "),
        Span::styled(fit(title, title_w), p.sel_style(on)),
        Span::raw("  "),
        Span::styled(fit(state, state_w), style),
    ])
}

/// "JINGLES (2/2)  newest first · library last · f all kinds · h aired
/// shown", the filters clickable.
fn jingles_title(studio: &Studio, shown: usize, area: Rect) -> Line<'static> {
    let filter = studio.kind_shown().map_or("all kinds", |k| k.as_str());
    hot_line(
        area,
        vec![
            (
                Span::styled(
                    format!("JINGLES ({}/{})", shown, studio.list.len()),
                    Style::default().add_modifier(BOLD),
                ),
                None,
            ),
            (
                Span::styled("  newest first · library last · ", dim()),
                None,
            ),
            (
                Span::styled(format!("f {filter}"), Style::default().fg(Color::Cyan)),
                Some(Target::StudioKey(KeyCode::Char('f'))),
            ),
            (Span::styled(" · ", dim()), None),
            (
                Span::styled(
                    if studio.hide_aired {
                        "h aired hidden"
                    } else {
                        "h aired shown"
                    },
                    Style::default().fg(Color::Cyan),
                ),
                Some(Target::StudioKey(KeyCode::Char('h'))),
            ),
        ],
    )
}

/// One jingle row: the kind badge, the title, its age or aired mark, its
/// state.
fn jingle_line(p: &Panel, j: &Jingle, on: bool) -> Line<'static> {
    let state_w = 31;
    let kind_w = 20;
    let mark_w = 17;
    let title_w = p.width.saturating_sub(state_w + kind_w + mark_w + 5);
    let (state, state_style) = state_of(j, p.studio, &p.voice, p.now);
    let mut title = j.title.clone();
    if j.origin == Origin::Library {
        title.push_str(" (library)");
    }
    // Who reads it (cast): "Kaede · title", a duet "Ken+Kae · title".
    let cast = p.station.cast();
    let who = match j.speakers.as_slice() {
        [] => None,
        [one] => Some((cast.call(one).to_string(), one)),
        [lead, co, ..] => Some((cast.duet(lead, co), lead)),
    };
    let badge = j.info.badge();
    let mut b = badge_span(&fit(&badge, kind_w - 2), j.info.kind);
    b.content = fit(&b.content, kind_w).into();
    let (who_span, title_w) = match &who {
        Some((text, id)) => {
            let text = format!("{} ", fit(text, 8).trim_end());
            let w = text.width();
            (
                Span::styled(
                    text,
                    Style::default()
                        .fg(crate::schedule_view::speaker_color(cast, id))
                        .patch(p.sel_style(on)),
                ),
                title_w.saturating_sub(w),
            )
        }
        None => (Span::raw(""), title_w),
    };
    Line::from(vec![
        Span::styled(if on { "▸ " } else { "  " }, p.sel_style(on)),
        b,
        Span::raw(" "),
        who_span,
        Span::styled(fit(&title, title_w), p.sel_style(on)),
        Span::raw(" "),
        // Aired: when (✓). Not yet: when it was voiced (♪), else
        // written (✎), relative under the jingle_age_relative_hours
        // setting; "~" marks a time taken from the file.
        match (
            p.studio.aired_mark(j),
            timeline::voiced_label(j, p.local_now, p.hours)
                .map(|v| format!("♪ {v}"))
                .or_else(|| {
                    timeline::written_label(j, p.local_now, p.hours).map(|w| format!("✎ {w}"))
                }),
        ) {
            (m, Some(age)) if m.is_empty() => Span::styled(fit(&age, mark_w), dim()),
            (m, _) => Span::styled(fit(&m, mark_w), Style::default().fg(Color::Green)),
        },
        Span::raw(" "),
        Span::styled(fit(&state, state_w), state_style),
    ])
}

/// The selected item's text (or the text of an aired row picked in the
/// timeline).
fn draw_text(frame: &mut Frame, p: &Panel, text: Rect) {
    let studio = p.studio;
    let lines = match (&studio.aired_view, studio.selected_jingle(p.station)) {
        (Some((head, text)), _) => {
            let mut v = vec![Line::from(Span::styled(
                head.clone(),
                Style::default().add_modifier(BOLD),
            ))];
            v.extend(text.split('\n').map(|l| Line::from(l.to_string())));
            v
        }
        (None, Some(j)) => jingle_text(p, j),
        (None, None) if let Some(w) = p.selected.as_ref().and_then(|s| studio.pending_of(s)) => {
            vec![
                Line::from(vec![
                    badge_span(&w.info.badge(), w.info.kind),
                    Span::styled(
                        format!(" {} ", w.what()),
                        Style::default().add_modifier(BOLD),
                    ),
                    Span::styled(format!("· {}", place_of(p, w)), dim()),
                ]),
                Line::from(Span::styled(
                    w.state(p.now),
                    if w.failed.is_some() {
                        red()
                    } else {
                        Style::default().fg(Color::Yellow)
                    },
                )),
                Line::from(Span::styled(
                    if w.failed.is_some() {
                        "R writes it again · x removes the row"
                    } else {
                        "the text shows here when the writer is done · x drops it"
                    },
                    dim(),
                )),
            ]
        }
        (None, None) => vec![Line::from(Span::styled(
            "select a jingle to read its text",
            dim(),
        ))],
    };
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), text);
}

/// A jingle's head (badge, title, id, aired mark), its times, its event,
/// then its text.
fn jingle_text(p: &Panel, j: &Jingle) -> Vec<Line<'static>> {
    let mut v = vec![Line::from(vec![
        badge_span(&j.info.badge(), j.info.kind),
        Span::styled(
            format!(" {} ", j.title),
            Style::default().add_modifier(BOLD),
        ),
        Span::styled(format!("· {} ", j.id), dim()),
        Span::styled(p.studio.aired_mark(j), Style::default().fg(Color::Green)),
    ])];
    let times = times_of(j, p.local_now, p.hours);
    if !times.is_empty() {
        v.push(Line::from(Span::styled(times, dim())));
    }
    let cast = p.station.cast();
    if !j.speakers.is_empty() {
        let names: Vec<&str> = j.speakers.iter().map(|id| cast.name(id)).collect();
        v.push(Line::from(Span::styled(
            format!("read by {}", names.join(" & ")),
            Style::default().fg(crate::schedule_view::speaker_color(cast, &j.speakers[0])),
        )));
    }
    if !j.lines.is_empty() {
        // A duet: each line under its speaker's name.
        for (who, text) in &j.lines {
            v.push(Line::from(vec![
                Span::styled(
                    format!("{}: ", cast.call(who).to_uppercase()),
                    Style::default()
                        .fg(crate::schedule_view::speaker_color(cast, who))
                        .add_modifier(BOLD),
                ),
                Span::raw(text.clone()),
            ]));
        }
        return v;
    }
    if let Some(ev) = &j.info.event {
        v.push(Line::from(Span::styled(
            format!(
                "event: {} · {}{}",
                ev.title.clone().unwrap_or_else(|| "(private)".into()),
                ev.starts_at.map(timefmt::hm).unwrap_or_default(),
                ev.calendar
                    .as_ref()
                    .map(|c| format!(" · {c}"))
                    .unwrap_or_default()
            ),
            dim(),
        )));
    }
    v.extend(j.text.split('\n').map(|l| Line::from(l.to_string())));
    v
}

/// Running jobs; else the latest result or error (the compact screen has
/// no LOG pane).
fn draw_jobs(frame: &mut Frame, p: &Panel, jobs: Rect) {
    let studio = p.studio;
    let running: Vec<String> = studio.jobs.summary(p.now);
    let fresh = p
        .station
        .log_lines
        .back()
        .filter(|(at, _)| (p.local_now - *at).num_seconds() < RESULT_FOR_SECS);
    let jobs_line = if running.is_empty() {
        match (fresh, studio.jobs.render_available) {
            (Some((_, text)), _) => Line::from(Span::styled(
                format!("› {text}"),
                Style::default().fg(Color::Yellow),
            )),
            (None, Some(false)) => Line::from(Span::styled(crate::jobs::NO_RENDER, red())),
            _ => Line::from(""),
        }
    } else {
        Line::from(Span::styled(
            format!(
                "{} running: {}",
                SPINNER[(p.now.elapsed().as_millis() / 100) as usize % 10],
                running.join(" · ")
            ),
            Style::default().fg(Color::Yellow),
        ))
    };
    frame.render_widget(Paragraph::new(jobs_line).wrap(Wrap { trim: true }), jobs);
}

/// The key hints are buttons: what to write, then what to do with the
/// selected jingle.
fn draw_buttons(frame: &mut Frame, hints: Rect) {
    let [buttons_row, buttons2_row, keys_row] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(hints);
    let mut buttons = vec![(Span::styled("write: ", dim()), None)];
    for (label, code) in [
        ("g news", KeyCode::Char('g')),
        ("i routine", KeyCode::Char('i')),
        ("r retro", KeyCode::Char('r')),
        ("w my own", KeyCode::Char('w')),
    ] {
        buttons.push((button(label), Some(Target::StudioKey(code))));
        buttons.push((Span::raw(" "), None));
    }
    let mut buttons2 = vec![(Span::styled("item:  ", dim()), None)];
    for (label, code) in [
        ("▶ air", KeyCode::Enter),
        ("o listen", KeyCode::Char('o')),
        ("t schedule", KeyCode::Char('t')),
        ("e edit", KeyCode::Char('e')),
        ("v voice", KeyCode::Char('v')),
        ("R regen", KeyCode::Char('R')),
        ("x delete", KeyCode::Char('x')),
    ] {
        buttons2.push((button(label), Some(Target::StudioKey(code))));
        buttons2.push((Span::raw(" "), None));
    }
    let key = |k: &'static str| Span::styled(k, Style::default().add_modifier(BOLD));
    let keys = hot_line(
        keys_row,
        vec![
            (key("enter"), Some(Target::StudioKey(KeyCode::Enter))),
            (Span::raw(" air now  "), None),
            (key("↑"), Some(Target::StudioKey(KeyCode::Up))),
            (key("/"), None),
            (key("↓"), Some(Target::StudioKey(KeyCode::Down))),
            (Span::raw(" choose  "), None),
            (key("x"), Some(Target::StudioKey(KeyCode::Char('x')))),
            (Span::raw(" on a schedule row unschedules  "), None),
            (key("esc"), Some(Target::Key(KeyCode::Esc))),
            (Span::raw(" back"), None),
        ],
    );
    frame.render_widget(
        Paragraph::new(vec![
            hot_line(buttons_row, buttons),
            hot_line(buttons2_row, buttons2),
            keys,
        ]),
        hints,
    );
}
