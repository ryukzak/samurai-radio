//! The write / edit dialog ([`Editor`], its draft kept on disk) and the
//! schedule dialog ([`Picker`], with its suggested time).

use std::path::PathBuf;

use chrono::{DateTime, Local, TimeDelta, Utc};
use ratatui::crossterm::event::{KeyCode, KeyModifiers};

use crate::jingles::{self, Jingle, KINDS};
use crate::kind::Kind;
use crate::schedule::{self, When};

use super::*;

/// "closing" suggests this time.
pub const CLOSING_AT: &str = "17:30";
/// "retro" suggests the end of the day (before the closing).
pub const RETRO_AT: &str = "17:15";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Text,
    Kind,
}

/// The write / edit dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct Editor {
    /// Editing this jingle's script (None: a new one).
    pub key: Option<String>,
    pub title: String,
    pub kind: usize,
    pub text: String,
    pub field: Field,
    /// The text cursor, in chars from the start.
    pub cursor: usize,
    /// The text it opened with (a draft is kept only when it differs).
    pub original: String,
    /// A new jingle for this place in the timeline (voiced and scheduled
    /// there once saved).
    pub slot: Option<Slot>,
}

/// An unsaved write / edit text (tui-3, tui-5), kept in
/// `state/player-draft.json` (player-private) when the dialog is closed
/// without saving or the player exits (a station restart) with it open.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Draft {
    /// The jingle being edited (None: a new one).
    pub key: Option<String>,
    pub title: String,
    pub kind: usize,
    pub text: String,
    pub original: String,
    /// The player exited with the dialog open: open it again on start.
    pub reopen: bool,
}

impl Editor {
    pub fn new(key: Option<String>, title: String, kind: usize, text: String) -> Self {
        let cursor = text.chars().count();
        Self {
            key,
            title,
            kind,
            text,
            field: Field::Text,
            cursor,
            original: String::new(),
            slot: None,
        }
        .pristine()
    }

    /// The text as it is now counts as unchanged.
    fn pristine(mut self) -> Self {
        self.original = self.text.clone();
        self
    }

    pub(super) fn from_draft(d: Draft) -> Self {
        let mut ed = Self::new(d.key, d.title, d.kind, d.text);
        ed.original = d.original;
        ed
    }

    pub fn kind(&self) -> &'static str {
        KINDS[self.kind % KINDS.len()]
    }

    /// The byte offset of char `n`.
    fn byte(&self, n: usize) -> usize {
        self.text
            .char_indices()
            .nth(n)
            .map(|(b, _)| b)
            .unwrap_or(self.text.len())
    }

    /// (line, column) of the cursor, in chars.
    pub fn line_col(&self) -> (usize, usize) {
        let before: String = self.text.chars().take(self.cursor).collect();
        let line = before.matches('\n').count();
        let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count());
        (line, col)
    }

    /// The cursor at (line, col), col clamped to the line.
    fn go(&mut self, line: usize, col: usize) {
        let mut n = 0;
        for (i, l) in self.text.split('\n').enumerate() {
            let len = l.chars().count();
            if i == line {
                self.cursor = n + col.min(len);
                return;
            }
            n += len + 1;
        }
    }

    fn insert(&mut self, c: char) {
        let b = self.byte(self.cursor);
        self.text.insert(b, c);
        self.cursor += 1;
    }

    /// A key in the text field.
    fn text_key(&mut self, code: KeyCode) {
        let chars = self.text.chars().count();
        self.cursor = self.cursor.min(chars);
        let (line, col) = self.line_col();
        let lines = self.text.split('\n').count();
        match code {
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(chars),
            KeyCode::Up if line > 0 => self.go(line - 1, col),
            KeyCode::Up => self.cursor = 0,
            KeyCode::Down if line + 1 < lines => self.go(line + 1, col),
            KeyCode::Down => self.cursor = chars,
            KeyCode::Home => self.go(line, 0),
            KeyCode::End => self.go(line, usize::MAX),
            KeyCode::Backspace if self.cursor > 0 => {
                let b = self.byte(self.cursor - 1);
                self.text.remove(b);
                self.cursor -= 1;
            }
            KeyCode::Delete if self.cursor < chars => {
                let b = self.byte(self.cursor);
                self.text.remove(b);
            }
            _ => {}
        }
    }
}

/// The schedule dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct Picker {
    pub key: String,
    pub title: String,
    pub kind: String,
    /// 0 after this track, 1 in N minutes, 2 at HH:MM.
    pub choice: usize,
    pub minutes: u32,
    pub clock: String,
    pub error: Option<String>,
    /// The minutes were typed (not the preset): digits add to them.
    pub minutes_typed: bool,
}

impl Studio {
    fn draft_path(&self) -> PathBuf {
        self.dirs.state.join("player-draft.json")
    }

    /// Keeps the write / edit dialog's text if it was changed; true if kept.
    pub fn stash_draft(&mut self, reopen: bool) -> bool {
        let Some(Dialog::Write(ed)) = &self.dialog else {
            return false;
        };
        if ed.text.trim().is_empty() || ed.text == ed.original {
            return false;
        }
        let d = Draft {
            key: ed.key.clone(),
            title: ed.title.clone(),
            kind: ed.kind,
            text: ed.text.clone(),
            original: ed.original.clone(),
            reopen,
        };
        let Ok(bytes) = serde_json::to_vec_pretty(&d) else {
            return false;
        };
        crate::home::write_atomically(&self.draft_path(), &bytes).is_ok()
    }

    /// Closes the write / edit dialog; a changed text is kept as a draft
    /// that `w` (or `e` on the same jingle) brings back.
    pub fn close_write(&mut self) {
        if self.stash_draft(false) {
            self.pending_note = Some("draft kept: press w (or e) again to go on".into());
        }
        self.dialog = None;
    }

    /// The draft for this jingle (None: a new one), taken from the file.
    pub(super) fn take_draft(&self, key: Option<&str>) -> Option<Draft> {
        let path = self.draft_path();
        let d: Draft = serde_json::from_slice(&std::fs::read(&path).ok()?).ok()?;
        if d.key.as_deref() != key {
            return None;
        }
        let _ = std::fs::remove_file(path);
        Some(d)
    }

    /// On start: a dialog that was open when the player exited opens again.
    pub fn reopen_draft(&mut self) {
        let path = self.draft_path();
        let Some(d) = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Draft>(&b).ok())
        else {
            return;
        };
        if d.reopen {
            let _ = std::fs::remove_file(path);
            self.dialog = Some(Dialog::Write(Editor::from_draft(d)));
        }
    }

    /// A key while the write / edit dialog is up.
    pub fn editor_key(&mut self, code: KeyCode, mods: KeyModifiers) -> Handled {
        let Some(Dialog::Write(ed)) = &mut self.dialog else {
            return Handled::No;
        };
        let save = (mods.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('s'))
            || (ed.field == Field::Kind && code == KeyCode::Enter);
        if save {
            let action = match &ed.key {
                Some(key) => Action::Edit {
                    key: key.clone(),
                    text: ed.text.clone(),
                },
                None => Action::Write {
                    kind: ed.kind().to_string(),
                    text: ed.text.clone(),
                    slot: ed.slot.clone(),
                },
            };
            if ed.text.trim().is_empty() {
                self.pending_note = Some("the text is empty".into());
                return Handled::Yes;
            }
            self.dialog = None;
            return Handled::Act(action);
        }
        match code {
            KeyCode::Esc => self.close_write(),
            KeyCode::Tab | KeyCode::BackTab => {
                ed.field = match ed.field {
                    Field::Text if ed.key.is_none() => Field::Kind,
                    _ => Field::Text,
                }
            }
            KeyCode::Left | KeyCode::Right if ed.field == Field::Kind => {
                let n = KINDS.len();
                ed.kind = if code == KeyCode::Left {
                    (ed.kind + n - 1) % n
                } else {
                    (ed.kind + 1) % n
                };
            }
            // In the kind field, a kind's first letter picks it.
            KeyCode::Char(c) if ed.field == Field::Kind => {
                if let Some(i) = KINDS.iter().position(|k| k.starts_with(c)) {
                    ed.kind = i;
                }
            }
            KeyCode::Enter if ed.text.chars().count() < jingles::MAX_TEXT => ed.insert('\n'),
            KeyCode::Char(c)
                if ed.field == Field::Text
                    && !mods.contains(KeyModifiers::CONTROL)
                    && ed.text.chars().count() < jingles::MAX_TEXT =>
            {
                ed.insert(c);
            }
            code if ed.field == Field::Text => ed.text_key(code),
            _ => {}
        }
        Handled::Yes
    }

    /// A key while the schedule dialog is up.
    pub fn picker_key(&mut self, code: KeyCode, utc: DateTime<Utc>) -> Handled {
        let Some(Dialog::Schedule(p)) = &mut self.dialog else {
            return Handled::No;
        };
        match code {
            KeyCode::Esc => self.dialog = None,
            KeyCode::Up => p.choice = p.choice.saturating_sub(1),
            KeyCode::Down | KeyCode::Tab => p.choice = (p.choice + 1).min(2),
            KeyCode::Left if p.choice == 1 => p.minutes = p.minutes.saturating_sub(1).max(1),
            KeyCode::Right if p.choice == 1 => p.minutes = (p.minutes + 1).min(24 * 60),
            KeyCode::Char(c) if p.choice == 1 && c.is_ascii_digit() => {
                // The first digit replaces the preset; later ones add.
                let typed = if p.minutes_typed {
                    format!("{}{c}", p.minutes)
                } else {
                    c.to_string()
                };
                p.minutes_typed = true;
                p.minutes = typed.parse::<u32>().unwrap_or(p.minutes).clamp(1, 24 * 60);
                p.error = None;
            }
            KeyCode::Backspace if p.choice == 1 => {
                p.minutes_typed = true;
                p.minutes = (p.minutes / 10).max(1);
            }
            KeyCode::Char(c) if p.choice == 2 && (c.is_ascii_digit() || c == ':') => {
                // A full "HH:MM" starts over on the next key.
                if p.clock.len() >= 5 {
                    p.clock.clear();
                }
                if c == ':' {
                    // One colon, after the hour: "9:" or "13:" (the colon
                    // after two digits is already there).
                    if !p.clock.is_empty() && !p.clock.contains(':') {
                        p.clock.push(':');
                    }
                } else {
                    p.clock.push(c);
                    if p.clock.len() == 2 && !p.clock.contains(':') {
                        p.clock.push(':');
                    }
                }
                p.error = None;
            }
            KeyCode::Backspace if p.choice == 2 => {
                p.clock.pop();
            }
            KeyCode::Enter => {
                let (when, said) = match p.choice {
                    0 => (When::AfterTrack, "after this track".to_string()),
                    1 => (
                        schedule::in_minutes(p.minutes, utc),
                        format!("in {} min", p.minutes),
                    ),
                    _ => match schedule::at_clock(&p.clock, utc) {
                        Ok(w) => (w, format!("at {}", p.clock.trim())),
                        Err(e) => {
                            p.error = Some(format!("{e:#}"));
                            return Handled::Yes;
                        }
                    },
                };
                let key = p.key.clone();
                self.dialog = None;
                return Handled::Act(Action::Schedule { key, when, said });
            }
            _ => {}
        }
        Handled::Yes
    }
}

/// The schedule dialog's suggestion for a jingle's kind: (choice,
/// minutes, HH:MM). Station id and time check: after this track; closing:
/// 17:30; retro: the end of the day; a reminder: 5 min before its event;
/// breaking: in 1 min; the rest after this track.
pub fn suggest(j: &Jingle, now: DateTime<Local>) -> (usize, u32, String) {
    let soon = (now + TimeDelta::minutes(10)).format("%H:%M").to_string();
    let info = &j.info;
    if info.is_reminder() {
        if let Some(t) = info.event.as_ref().and_then(|e| e.starts_at) {
            let at = t.with_timezone(&Local) - TimeDelta::minutes(5);
            if at > now {
                return (2, 5, at.format("%H:%M").to_string());
            }
        }
        return (1, 1, soon);
    }
    match (info.kind, info.routine.as_deref()) {
        (Kind::Routine, Some("closing")) => (2, 5, CLOSING_AT.into()),
        (Kind::Retro, _) => (2, 5, RETRO_AT.into()),
        (Kind::Breaking, _) => (1, 1, soon),
        _ => (0, 5, soon),
    }
}
