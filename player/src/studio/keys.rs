//! The keys on the main screen (no dialog open): moving focus and
//! scrolling ([`Studio::nav_key`]), then one entry per letter in
//! [`LETTERS`], the key-to-action table.

use std::time::Instant;

use chrono::Local;
use ratatui::crossterm::event::KeyCode;

use super::*;

/// What a letter key sees: the jingle it is about.
struct Keyed {
    /// The selected jingle, else the first one in the list.
    selected: Option<Jingle>,
    /// The jingle chosen on purpose (R and x never fall back to the first
    /// jingle in the list).
    chosen: Option<Jingle>,
    /// The selected row.
    row: Option<Sel>,
}

type LetterFn = fn(&mut Studio, &Keyed) -> Handled;

/// The letter keys: what each one does.
const LETTERS: &[(char, LetterFn)] = &[
    ('g', |_, _| Handled::Act(Action::GitNews)),
    ('i', |s, _| s.open(Dialog::Menu(Menu::routines(None)))),
    ('r', |s, _| s.open(Dialog::Menu(Menu::retros(None)))),
    ('o', |_, k| on_selected(k, |key| Action::Preview { key })),
    ('R', Studio::regenerate_key),
    ('h', Studio::hide_aired_key),
    ('f', Studio::kind_filter_key),
    ('w', Studio::write_key),
    ('e', Studio::edit_key),
    ('v', |_, k| on_selected(k, |key| Action::Voice { key })),
    ('t', Studio::schedule_key),
    ('x', Studio::delete_key),
    ('p', |s, _| s.open(Dialog::Playlist)),
];

/// `action` on the selected jingle (nothing without one).
fn on_selected(k: &Keyed, action: fn(String) -> Action) -> Handled {
    match &k.selected {
        Some(j) => Handled::Act(action(j.key.clone())),
        None => Handled::Yes,
    }
}

impl Studio {
    /// A key on the main screen (no dialog open). `wide`: the two-column
    /// screen.
    pub fn key(&mut self, code: KeyCode, station: &Station, wide: bool) -> Handled {
        let keyed = Keyed {
            selected: self.selected_jingle(station).cloned(),
            chosen: self.chosen_jingle(station).cloned(),
            row: self.selected.clone(),
        };
        if let Some(h) = self.nav_key(code, station, wide, &keyed) {
            return h;
        }
        match code {
            KeyCode::Char(c) => match LETTERS.iter().find(|(l, _)| *l == c) {
                Some((_, f)) => f(self, &keyed),
                None => Handled::No,
            },
            _ => Handled::No,
        }
    }

    /// Focus, scrolling and Enter (None: not one of these here).
    fn nav_key(
        &mut self,
        code: KeyCode,
        station: &Station,
        wide: bool,
        k: &Keyed,
    ) -> Option<Handled> {
        let focus_studio =
            (wide && self.focus == Focus::Studio) || self.dialog == Some(Dialog::Overlay);
        match code {
            KeyCode::Tab | KeyCode::BackTab if wide => {
                let forward = code == KeyCode::Tab;
                self.focus = match (self.focus, forward) {
                    (Focus::Timeline, true) | (Focus::Log, false) => Focus::Studio,
                    (Focus::Studio, true) | (Focus::Timeline, false) => Focus::Log,
                    (Focus::Log, true) | (Focus::Studio, false) => Focus::Timeline,
                };
            }
            KeyCode::Char('j') => {
                if wide {
                    self.focus = Focus::Studio;
                } else {
                    self.dialog = Some(Dialog::Overlay);
                }
            }
            KeyCode::Esc if self.dialog == Some(Dialog::Overlay) => self.dialog = None,
            KeyCode::Esc if focus_studio || (wide && self.focus == Focus::Log) => {
                self.focus = Focus::Timeline;
            }
            KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown
                if wide && self.focus == Focus::Log =>
            {
                let by = match code {
                    KeyCode::Up => 1,
                    KeyCode::Down => -1,
                    KeyCode::PageUp => 5,
                    _ => -5,
                };
                self.scroll_log(by, crate::log_story::count(station, self.log_filter));
            }
            KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown if focus_studio => {
                let by = match code {
                    KeyCode::Up => -1,
                    KeyCode::Down => 1,
                    KeyCode::PageUp => -10,
                    _ => 10,
                };
                self.step(station, by);
            }
            KeyCode::Up | KeyCode::Down if wide => {
                self.timeline_scroll += if code == KeyCode::Up { 1 } else { -1 };
            }
            KeyCode::Enter if focus_studio => {
                return Some(match &k.selected {
                    Some(j) => Handled::Act(Action::AirNow { key: j.key.clone() }),
                    None => Handled::Yes,
                });
            }
            _ => return None,
        }
        Some(Handled::Yes)
    }

    /// Opens a dialog.
    fn open(&mut self, dialog: Dialog) -> Handled {
        self.dialog = Some(dialog);
        Handled::Yes
    }

    /// Says `text` (the key did nothing else).
    fn note(&mut self, text: String) -> Handled {
        self.flash_reason(text);
        Handled::Yes
    }

    /// `R`: writes the chosen jingle again (a voiced one asks first); on a
    /// failed placeholder, the same write again.
    fn regenerate_key(&mut self, k: &Keyed) -> Handled {
        if let Some(Sel::Pending(id)) = &k.row {
            return Handled::Act(Action::RetryPending { id: *id });
        }
        match &k.chosen {
            // A voiced jingle loses its voice: press again to confirm.
            Some(j) if j.voiced() && !self.confirmed('R', &j.key) => self.note(format!(
                "press R again to write {} again (its voice is dropped)",
                j.title
            )),
            Some(j) => Handled::Act(Action::Regenerate { key: j.key.clone() }),
            None => self.note(PICK_FIRST.into()),
        }
    }

    /// `h`: aired jingles hidden or shown.
    fn hide_aired_key(&mut self, _: &Keyed) -> Handled {
        self.hide_aired = !self.hide_aired;
        self.note(if self.hide_aired {
            "studio: aired jingles hidden (h shows them)".into()
        } else {
            "studio: aired jingles shown".into()
        })
    }

    /// `f`: the next kind shown.
    fn kind_filter_key(&mut self, _: &Keyed) -> Handled {
        self.kind_filter = (self.kind_filter + 1) % Kind::FILTER.len();
        let text = format!(
            "studio: {}",
            self.kind_shown().map_or("all kinds", |k| k.as_str())
        );
        self.note(text)
    }

    /// `w`: the write dialog (the kept draft, if any).
    fn write_key(&mut self, _: &Keyed) -> Handled {
        let ed = match self.take_draft(None) {
            Some(d) => Editor::from_draft(d),
            None => Editor::new(None, "WRITE A JINGLE".into(), 0, String::new()),
        };
        self.open(Dialog::Write(ed))
    }

    /// `e`: the edit dialog on the selected jingle's script.
    fn edit_key(&mut self, k: &Keyed) -> Handled {
        match &k.selected {
            Some(j) if j.editable() => {
                let ed = match self.take_draft(Some(&j.key)) {
                    Some(d) => Editor::from_draft(d),
                    None => Editor::new(
                        Some(j.key.clone()),
                        format!("EDIT {}", j.id),
                        KINDS
                            .iter()
                            .position(|k| *k == j.info.kind.as_str())
                            .unwrap_or(0),
                        j.text.clone(),
                    ),
                };
                self.open(Dialog::Write(ed))
            }
            Some(j) => self.note(format!(
                "{} has no script to edit (library and voice-only items cannot be edited)",
                j.title
            )),
            None => Handled::Yes,
        }
    }

    /// `t`: the schedule dialog, with the time suggested for its kind.
    fn schedule_key(&mut self, k: &Keyed) -> Handled {
        let Some(j) = &k.selected else {
            return Handled::Yes;
        };
        let (choice, minutes, clock) = suggest(j, Local::now());
        self.open(Dialog::Schedule(Picker {
            key: j.key.clone(),
            title: j.title.clone(),
            kind: j.info.badge(),
            choice,
            minutes,
            clock,
            error: None,
            minutes_typed: false,
        }))
    }

    /// `x`: a schedule row is unscheduled; a jingle is deleted on the
    /// second press.
    fn delete_key(&mut self, k: &Keyed) -> Handled {
        match (&k.row, &k.chosen) {
            (Some(Sel::Entry(n)), _) => Handled::Act(Action::Unschedule { n: *n }),
            (Some(Sel::Pending(id)), _) => match self.drop_pending_key(*id) {
                Some(a) => Handled::Act(a),
                None => Handled::Yes,
            },
            (_, Some(j)) if !j.deletable() => self.note(format!(
                "{} is in the library and cannot be deleted",
                j.title
            )),
            (_, Some(j)) => {
                if self.confirmed('x', &j.key) {
                    Handled::Act(Action::Delete { key: j.key.clone() })
                } else {
                    self.note(format!("press x again to delete {}", j.title))
                }
            }
            _ => self.note(PICK_FIRST.into()),
        }
    }

    /// x on a write's row: the first press asks, the second (within
    /// [`CONFIRM_FOR`]) drops this write (by its id, whatever finished
    /// meanwhile).
    pub fn drop_pending_key(&mut self, id: u64) -> Option<Action> {
        let Some(p) = self.pending.iter().find(|p| p.id == id) else {
            self.flash_reason("that write is gone".into());
            return None;
        };
        let what = format!("{} for {}", p.job.name(), p.place());
        if self.confirmed('x', &format!("pending:{id}")) {
            Some(Action::DropPending { id })
        } else {
            self.flash_reason(format!("press x again to drop {what}"));
            None
        }
    }

    /// True when `key` was pressed on this jingle a moment ago (the second
    /// press of a destructive key); else this press is the first.
    fn confirmed(&mut self, key: char, jingle: &str) -> bool {
        let again = self
            .confirm
            .as_ref()
            .is_some_and(|(c, k, at)| *c == key && k == jingle && at.elapsed() < CONFIRM_FOR);
        self.confirm = if again {
            None
        } else {
            Some((key, jingle.to_string(), Instant::now()))
        };
        again
    }
}
