//! The small menus: a right-click on a row, `i` and `r` (which routine,
//! which retro), a new jingle at a place.

use ratatui::crossterm::event::KeyCode;

use crate::kind::ROUTINES;

use super::*;

/// What a menu item does.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuDo {
    /// Airs this jingle now.
    AirNow(String),
    /// Presses a studio key on the selection.
    Key(KeyCode),
    /// Opens the schedule dialog; the new time replaces entry `n`.
    Reschedule(u64),
    /// Carries out an action.
    Act(Action),
    /// Opens the write dialog for a new jingle at this place.
    WriteAt(Slot),
    /// Says something (an item that is not available yet).
    Note(String),
}

/// A small menu at a place on the screen (a right-click).
#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    pub x: u16,
    pub y: u16,
    pub title: String,
    pub items: Vec<(String, MenuDo)>,
    pub choice: usize,
    /// Drawn in the middle of the screen (opened by a key, not a click).
    pub centered: bool,
}

impl Menu {
    /// A menu in the middle of the screen.
    pub fn centered(title: &str, items: Vec<(String, MenuDo)>) -> Self {
        Self {
            x: 0,
            y: 0,
            title: title.to_string(),
            items,
            choice: 0,
            centered: true,
        }
    }

    /// `i`: which routine to write (`slot`: where it lands).
    pub fn routines(slot: Option<Slot>) -> Self {
        let items = ROUTINES
            .iter()
            .map(|(label, value)| {
                (
                    (*label).to_string(),
                    MenuDo::Act(Action::Generate {
                        what: Gen::Routine((*value).to_string()),
                        slot: slot.clone(),
                    }),
                )
            })
            .collect();
        Self::centered("WRITE A ROUTINE JINGLE", items)
    }

    /// `r`: a retro of today or this week.
    pub fn retros(slot: Option<Slot>) -> Self {
        let items = [("today", "day"), ("this week", "week")]
            .iter()
            .map(|(label, p)| {
                (
                    (*label).to_string(),
                    MenuDo::Act(Action::Generate {
                        what: Gen::Retro((*p).to_string()),
                        slot: slot.clone(),
                    }),
                )
            })
            .collect();
        Self::centered("WRITE A RETRO", items)
    }

    /// A new jingle at a place in the timeline: which kind.
    pub fn add_at(slot: Slot) -> Self {
        let mut items = vec![(
            "news (git news; the writer decides news or breaking)".to_string(),
            MenuDo::Act(Action::Generate {
                what: Gen::News,
                slot: Some(slot.clone()),
            }),
        )];
        for (label, value) in ROUTINES {
            items.push((
                format!("routine: {label}"),
                MenuDo::Act(Action::Generate {
                    what: Gen::Routine(value.to_string()),
                    slot: Some(slot.clone()),
                }),
            ));
        }
        for (label, p) in [("today", "day"), ("this week", "week")] {
            items.push((
                format!("retro: {label}"),
                MenuDo::Act(Action::Generate {
                    what: Gen::Retro(p.to_string()),
                    slot: Some(slot.clone()),
                }),
            ));
        }
        items.push((
            "reminder from the calendar (later)".to_string(),
            MenuDo::Note("reminders come from the calendar: not available yet".into()),
        ));
        items.push(("write my own…".to_string(), MenuDo::WriteAt(slot.clone())));
        Self::centered(&format!("ADD A JINGLE {}", slot.said), items)
    }

    /// The menu for a jingle (and its schedule entry, if any).
    pub fn for_jingle(x: u16, y: u16, title: &str, key: &str, entry: Option<u64>) -> Self {
        let mut items = vec![
            ("▶ air now".to_string(), MenuDo::AirNow(key.to_string())),
            (
                "o preview (listen, not aired)".to_string(),
                MenuDo::Act(Action::Preview {
                    key: key.to_string(),
                }),
            ),
            (
                "R regenerate text".to_string(),
                MenuDo::Act(Action::Regenerate {
                    key: key.to_string(),
                }),
            ),
            (
                "v voice / re-voice".to_string(),
                MenuDo::Key(KeyCode::Char('v')),
            ),
            ("e edit text".to_string(), MenuDo::Key(KeyCode::Char('e'))),
        ];
        match entry {
            Some(n) => {
                items.push((
                    "t reschedule (after track / in N min / at HH:MM)".to_string(),
                    MenuDo::Reschedule(n),
                ));
                items.push((
                    "[ 1 min earlier".to_string(),
                    MenuDo::Key(KeyCode::Char('[')),
                ));
                items.push(("] 1 min later".to_string(), MenuDo::Key(KeyCode::Char(']'))));
                items.push((
                    "x remove from the schedule".to_string(),
                    MenuDo::Key(KeyCode::Char('x')),
                ));
            }
            None => {
                items.push(("t schedule".to_string(), MenuDo::Key(KeyCode::Char('t'))));
                items.push(("x delete".to_string(), MenuDo::Key(KeyCode::Char('x'))));
            }
        }
        Self {
            x,
            y,
            title: title.to_string(),
            items,
            choice: 0,
            centered: false,
        }
    }
}

impl Studio {
    /// A key while a right-click menu is up: ↑/↓ choose, enter runs the
    /// item (returned), esc closes.
    pub fn menu_key(&mut self, code: KeyCode) -> Option<MenuDo> {
        let Some(Dialog::Menu(m)) = &mut self.dialog else {
            return None;
        };
        match code {
            KeyCode::Up => m.choice = m.choice.saturating_sub(1),
            KeyCode::Down | KeyCode::Tab => {
                m.choice = (m.choice + 1).min(m.items.len().saturating_sub(1))
            }
            KeyCode::Enter => {
                let item = m.items.get(m.choice).map(|(_, d)| d.clone());
                self.dialog = None;
                return item;
            }
            KeyCode::Esc => self.dialog = None,
            _ => {}
        }
        None
    }
}
