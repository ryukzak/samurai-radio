//! Mouse hit-testing. While a screen is drawn, every clickable thing
//! records its rectangle and what a click on it means (a [`Target`]); the
//! drawn list ([`Hits`]) answers "what is under (x, y)?" as a pure
//! function. Later records sit on top (dialogs are drawn last), so the
//! topmost one wins. [`crate::ui::Ui::mouse`] turns the answer into the
//! same changes the keys make: the keyboard stays complete.

use std::cell::RefCell;

use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use crate::studio::Sel;

/// A part of the screen (clicks focus it, the wheel scrolls it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Header,
    Now,
    Timeline,
    Studio,
    Station,
    Log,
    /// The day view's DETAIL pane (the wheel scrolls it).
    Detail,
    /// The episode list (the playlist dialog or the compact screen's list).
    Playlist,
    Settings,
    /// A dialog's body: clicks there do nothing, and do not cancel it.
    Dialog,
}

/// What a click at a place means.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Pane(Pane),
    /// A key label or button: the same as pressing the key.
    Key(KeyCode),
    /// Ctrl + this key (the write dialog's [Save] is ctrl+s).
    Ctrl(char),
    /// A studio button: focuses the studio, then presses the key.
    StudioKey(KeyCode),
    /// The progress bar, `width` columns from `x`: seek there.
    Progress {
        x: u16,
        width: u16,
    },
    /// ▶/⏸: play/pause (with the fade).
    PlayPause,
    /// The volume: the wheel changes it.
    Volume,
    /// The volume slider `▕█████░░░░░▏`: a click sets it, a drag scrubs
    /// it (its cells are the rectangle less the two edges).
    VolumeBar,
    /// A timeline row: its index in the plan, the schedule entry, the
    /// jingle and the episode (list index) it is about.
    TimelineRow {
        index: usize,
        entry: Option<u64>,
        jingle: Option<String>,
        episode: Option<usize>,
        /// The row's identity ([`crate::timeline::Row::id`]).
        id: String,
    },
    /// A row of the studio's list.
    StudioRow(Sel),
    /// An episode in the list.
    PlaylistRow(usize),
    /// A settings tab.
    Tab(usize),
    /// A settings row (its place in the screen order).
    SettingRow(usize),
    /// A settings slider: `width` columns from `x`.
    Slider {
        row: usize,
        x: u16,
        width: u16,
    },
    /// A toggle, choice or text control.
    SettingToggle(usize),
    /// Settings [Preview].
    Preview,
    /// Outside an open dialog: closes it.
    Cancel,
    /// The write dialog's kind `i`.
    WriteKind(usize),
    /// The write dialog's text.
    WriteText,
    /// The schedule dialog's option `i`.
    PickerChoice(usize),
    /// ‹ (false) or › (true) around the schedule dialog's minutes.
    PickerMinutes(bool),
    /// A context menu's item `i`.
    MenuItem(usize),
    /// The [+] on timeline row `i`: add a jingle at its place.
    AddAt(usize),
    /// A RUNDOWN row: the slot (its id).
    SlotRow(String),
    /// A day-view RUNDOWN row (its `day_view::Row::key`).
    RundownRow(String),
    /// A RUNDOWN key or button: focuses the RUNDOWN, then presses it.
    ScheduleKey(KeyCode),
    /// The scrubber's LIVE: back to live (time-shift).
    Live,
    /// The header's day scrubber (its columns start at `x`).
    DayBar {
        x: u16,
        width: u16,
    },
    /// A mixer slider's label and number (the wheel moves it).
    MixLabel(Mix),
    /// A mixer slider's cells (click and drag).
    MixBar(Mix),
    /// The music DETAIL's bar for the song on now (its columns start at
    /// `x`): a click seeks the music there.
    MusicBar {
        x: u16,
        width: u16,
    },
    /// A song in the music DETAIL's list (its place, see
    /// [`crate::day_music::songs`]): a click puts the cursor on it, a
    /// double-click plays it.
    MusicSong(usize),
    /// A LOG panel border button: whose lines it shows.
    LogFilter(crate::log_story::Filter),
    /// The panel's [↓ newest]: the log back to its newest line.
    LogNewest,
    /// The PROGRAM row's form: a field, ◀ ▶, a button.
    ProgramForm(crate::program_form::Hit),
    /// A line of the breaking panel: its top line (None: air breaking
    /// news now) or a source row.
    BreakingRow(Option<usize>),
}

/// The mixer's own channels (the listener's volume is "ALL").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mix {
    Music,
    Jingle,
}

impl Mix {
    /// Its key in config.toml [player].
    pub fn key(self) -> &'static str {
        match self {
            Mix::Music => "music_level",
            Mix::Jingle => "jingle_level",
        }
    }
}

/// The clickable rectangles of one drawn screen, bottom first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hits(pub Vec<(Rect, Target)>);

/// What the wheel scrolls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wheel {
    Pane(Pane),
    Volume,
    Mix(Mix),
}

impl Hits {
    /// The topmost target at (x, y).
    pub fn at(&self, x: u16, y: u16) -> Option<&Target> {
        self.0
            .iter()
            .rev()
            .find(|(r, _)| r.contains(Position { x, y }))
            .map(|(_, t)| t)
    }

    /// What the wheel at (x, y) scrolls: the topmost pane (or volume)
    /// under it; nothing outside an open dialog.
    pub fn wheel_at(&self, x: u16, y: u16) -> Option<Wheel> {
        for (r, t) in self.0.iter().rev() {
            if !r.contains(Position { x, y }) {
                continue;
            }
            return Some(match t {
                Target::Cancel => return None,
                Target::Volume | Target::VolumeBar => Wheel::Volume,
                Target::MixLabel(m) | Target::MixBar(m) => Wheel::Mix(*m),
                Target::Pane(p) => Wheel::Pane(*p),
                Target::TimelineRow { .. }
                | Target::AddAt(_)
                | Target::SlotRow(_)
                | Target::RundownRow(_) => Wheel::Pane(Pane::Timeline),
                Target::StudioRow(_) => Wheel::Pane(Pane::Studio),
                Target::PlaylistRow(_) => Wheel::Pane(Pane::Playlist),
                Target::SettingRow(_) | Target::Slider { .. } | Target::SettingToggle(_) => {
                    Wheel::Pane(Pane::Settings)
                }
                _ => continue,
            });
        }
        None
    }

    /// The topmost target at (x, y) with its rectangle.
    pub fn rect_at(&self, x: u16, y: u16) -> Option<(Rect, &Target)> {
        self.0
            .iter()
            .rev()
            .find(|(r, _)| r.contains(Position { x, y }))
            .map(|(r, t)| (*r, t))
    }

    /// The rectangle of the first target equal to `t` (tests click it).
    pub fn find(&self, t: &Target) -> Option<Rect> {
        self.0.iter().find(|(_, x)| x == t).map(|(r, _)| *r)
    }

    /// The rectangle of the first target matching `f`.
    pub fn find_by(&self, f: impl Fn(&Target) -> bool) -> Option<(Rect, Target)> {
        self.0.iter().find(|(_, t)| f(t)).cloned()
    }
}

/// The fraction (0–1) a column is along a bar of `width` from `x`.
pub fn fraction(column: u16, x: u16, width: u16) -> f64 {
    if width <= 1 {
        return 0.;
    }
    (f64::from(column.saturating_sub(x)) / f64::from(width - 1)).clamp(0., 1.)
}

/// Cells in the volume slider (each is 10 %).
pub const VOLUME_CELLS: u16 = 10;

/// "vol ▕███████░░░▏ 70 ": the label and number take the wheel, the
/// bar takes clicks and drags. The number is padded so the bar does not
/// move as it changes.
pub fn volume_parts(volume: u32, style: Style) -> Vec<(Span<'static>, Option<Target>)> {
    let filled = (((volume.min(100) + 5) / 10) as usize).min(VOLUME_CELLS as usize);
    let bar = format!(
        "▕{}{}▏",
        "█".repeat(filled),
        "░".repeat(VOLUME_CELLS as usize - filled)
    );
    vec![
        (Span::styled("vol ", style), Some(Target::Volume)),
        (Span::styled(bar, style), Some(Target::VolumeBar)),
        (
            Span::styled(format!(" {volume:<3}"), style),
            Some(Target::Volume),
        ),
    ]
}

/// A mixer row: `LABEL  ▕███████░░░▏ 70 `; the label and number take the
/// wheel, the cells take clicks and drags.
pub fn mixer_parts(
    label: &str,
    value: u32,
    style: Style,
    label_target: Target,
    bar_target: Target,
) -> Vec<(Span<'static>, Option<Target>)> {
    // A thin line with a knob (solid blocks run together over three rows).
    let cells = VOLUME_CELLS as usize;
    let filled = (((value.min(100) + 5) / 10) as usize).min(cells);
    let knob = filled.saturating_sub(1).min(cells - 1);
    let bar = format!(" {}●{} ", "━".repeat(knob), "─".repeat(cells - 1 - knob));
    vec![
        (
            Span::styled(format!("{label:<8}"), style),
            Some(label_target.clone()),
        ),
        (Span::styled(bar, style), Some(bar_target)),
        (
            Span::styled(format!(" {value:<3}"), style),
            Some(label_target),
        ),
    ]
}

/// The volume a column means on a slider whose cells start at `x`:
/// left of the cells 0, cell i (i + 1) × 10 %, right of them 100.
pub fn volume_at(column: u16, x: u16, width: u16) -> u32 {
    if column < x || width == 0 {
        return 0;
    }
    (u32::from(column - x + 1) * 100 / u32::from(width)).min(100)
}

thread_local! {
    static RECORD: RefCell<Vec<(Rect, Target)>> = const { RefCell::new(Vec::new()) };
}

/// Starts recording a screen's targets (forgets the last one's).
pub fn begin() {
    RECORD.with(|r| r.borrow_mut().clear());
}

/// Records a target (later ones sit on top). Empty rectangles are left out.
pub fn add(rect: Rect, target: Target) {
    if rect.width > 0 && rect.height > 0 {
        RECORD.with(|r| r.borrow_mut().push((rect, target)));
    }
}

/// The targets recorded since [`begin`].
pub fn take() -> Hits {
    Hits(RECORD.with(|r| std::mem::take(&mut *r.borrow_mut())))
}

/// A left-aligned line drawn on `row`'s first line: records each part
/// that has a target at its columns (cut to the row), and returns the
/// line to draw.
pub fn hot_line(row: Rect, parts: Vec<(Span<'static>, Option<Target>)>) -> Line<'static> {
    let mut x = row.x;
    let end = row.x.saturating_add(row.width);
    let mut spans = vec![];
    for (span, target) in parts {
        let w = span.content.width() as u16;
        if let Some(t) = target {
            let width = w.min(end.saturating_sub(x));
            add(
                Rect {
                    x,
                    y: row.y,
                    width,
                    height: 1.min(row.height),
                },
                t,
            );
        }
        x = x.saturating_add(w);
        spans.push(span);
    }
    Line::from(spans)
}

/// A key label split at "/" ("←/→", "n/b"): each side its own target.
pub fn key_parts(
    label: &'static str,
    style: ratatui::style::Style,
    code: impl Fn(&str) -> Option<KeyCode>,
) -> Vec<(Span<'static>, Option<Target>)> {
    if label.chars().count() == 3 && label.chars().nth(1) == Some('/') {
        let (a, b) = (
            &label[..label.find('/').unwrap()],
            &label[label.find('/').unwrap() + 1..],
        );
        return vec![
            (Span::styled(a, style), code(a).map(Target::Key)),
            (Span::styled("/", style), None),
            (Span::styled(b, style), code(b).map(Target::Key)),
        ];
    }
    vec![(Span::styled(label, style), code(label).map(Target::Key))]
}

/// The key a label names ("space", "←", "q", "s/esc").
pub fn code_of(label: &str) -> Option<KeyCode> {
    Some(match label {
        "space" => KeyCode::Char(' '),
        "←" => KeyCode::Left,
        "→" => KeyCode::Right,
        "↑" => KeyCode::Up,
        "↓" => KeyCode::Down,
        "enter" => KeyCode::Enter,
        "esc" | "s/esc" => KeyCode::Esc,
        "tab" => KeyCode::Tab,
        "backspace" => KeyCode::Backspace,
        l if l.chars().count() == 1 => KeyCode::Char(l.chars().next()?),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: u16, y: u16, w: u16, h: u16) -> Rect {
        Rect::new(x, y, w, h)
    }

    #[test]
    fn the_topmost_target_wins_and_the_wheel_stops_at_a_dialog() {
        let hits = Hits(vec![
            (r(0, 0, 100, 50), Target::Pane(Pane::Timeline)),
            (
                r(2, 5, 50, 1),
                Target::TimelineRow {
                    index: 3,
                    entry: Some(7),
                    jingle: None,
                    episode: None,
                    id: "entry:7".into(),
                },
            ),
            (r(0, 0, 100, 50), Target::Cancel),
            (r(30, 10, 40, 10), Target::Pane(Pane::Dialog)),
            (r(32, 12, 10, 1), Target::PickerChoice(1)),
        ]);
        assert_eq!(hits.at(33, 12), Some(&Target::PickerChoice(1)));
        assert_eq!(hits.at(31, 11), Some(&Target::Pane(Pane::Dialog)));
        assert_eq!(
            hits.at(3, 5),
            Some(&Target::Cancel),
            "the dialog covers the timeline"
        );
        assert_eq!(hits.at(200, 5), None);
        assert_eq!(hits.wheel_at(3, 5), None, "no scrolling under a dialog");
        let open = Hits(hits.0[..2].to_vec());
        assert_eq!(
            open.at(3, 5),
            Some(&Target::TimelineRow {
                index: 3,
                entry: Some(7),
                jingle: None,
                episode: None,
                id: "entry:7".into(),
            })
        );
        assert_eq!(open.wheel_at(3, 5), Some(Wheel::Pane(Pane::Timeline)));
        assert_eq!(open.wheel_at(90, 40), Some(Wheel::Pane(Pane::Timeline)));
    }

    #[test]
    fn hot_lines_record_each_part_at_its_columns() {
        begin();
        let row = r(10, 3, 20, 1);
        let line = hot_line(
            row,
            vec![
                (Span::raw("ab "), None),
                (Span::raw("[ok]"), Some(Target::Key(KeyCode::Enter))),
                (Span::raw(" "), None),
                (
                    Span::raw("[a long button past the end]"),
                    Some(Target::Key(KeyCode::Esc)),
                ),
            ],
        );
        assert_eq!(line.spans.len(), 4);
        let hits = take();
        assert_eq!(
            hits.find(&Target::Key(KeyCode::Enter)),
            Some(r(13, 3, 4, 1))
        );
        assert_eq!(
            hits.find(&Target::Key(KeyCode::Esc)),
            Some(r(18, 3, 12, 1)),
            "cut to the row"
        );
        assert_eq!(take(), Hits::default(), "taken");
    }

    #[test]
    fn key_labels_split_at_the_slash() {
        let parts = key_parts("←/→", Style::default(), code_of);
        let targets: Vec<_> = parts.into_iter().map(|(_, t)| t).collect();
        assert_eq!(
            targets,
            [
                Some(Target::Key(KeyCode::Left)),
                None,
                Some(Target::Key(KeyCode::Right))
            ]
        );
        let parts = key_parts("space", Style::default(), code_of);
        assert_eq!(parts[0].1, Some(Target::Key(KeyCode::Char(' '))));
        assert_eq!(code_of("s/esc"), Some(KeyCode::Esc));
        assert_eq!(code_of("ctrl+s"), None);
    }

    #[test]
    fn the_volume_slider_draws_and_maps_columns() {
        begin();
        let row = r(20, 1, 40, 1);
        let line = hot_line(row, volume_parts(70, Style::default()));
        let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(text, "vol ▕███████░░░▏ 70 ");
        let hits = take();
        let bar = hits.find(&Target::VolumeBar).unwrap();
        assert_eq!(bar, r(24, 1, 12, 1), "the edges and 10 cells");
        assert_eq!(hits.wheel_at(25, 1), Some(Wheel::Volume));
        assert_eq!(hits.wheel_at(37, 1), Some(Wheel::Volume), "the number");
        let (x, w) = (bar.x + 1, bar.width - 2);
        assert_eq!(volume_at(bar.x, x, w), 0, "the left edge: mute");
        assert_eq!(volume_at(x, x, w), 10);
        assert_eq!(volume_at(x + 6, x, w), 70);
        assert_eq!(volume_at(x + 9, x, w), 100);
        assert_eq!(volume_at(x + 30, x, w), 100, "past the end");
        assert_eq!(volume_at(0, x, w), 0, "dragged far left");
        for (v, want) in [(0, "░░░░░░░░░░"), (5, "█░░░░░░░░░"), (100, "██████████")]
        {
            let parts = volume_parts(v, Style::default());
            assert_eq!(parts[1].0.content, format!("▕{want}▏"), "{v}");
        }
        assert_eq!(volume_parts(100, Style::default())[2].0.content, " 100");
    }

    #[test]
    fn fractions_along_a_bar() {
        assert_eq!(fraction(10, 10, 21), 0.);
        assert_eq!(fraction(20, 10, 21), 0.5);
        assert_eq!(fraction(30, 10, 21), 1.);
        assert_eq!(fraction(99, 10, 21), 1.);
        assert_eq!(fraction(3, 10, 21), 0.);
    }
}
