//! What a terminal key press means: a player [`Key`], or a settings
//! [`FormKey`] while the form is up.

use ratatui::crossterm::event::{KeyCode, KeyModifiers};

use crate::app::Key;
use crate::form::FormKey;

/// The key a terminal key press means, if any.
pub fn key_of(code: KeyCode, modifiers: KeyModifiers) -> Option<Key> {
    Some(match code {
        KeyCode::Char('c') if modifiers.contains(KeyModifiers::CONTROL) => Key::Quit,
        KeyCode::Char('q') | KeyCode::Char('Q') => Key::Quit,
        KeyCode::Char(' ') => Key::PlayPause,
        KeyCode::Right => Key::Forward,
        KeyCode::Left => Key::Back,
        KeyCode::Char('n') => Key::Next,
        KeyCode::Char('b') => Key::Previous,
        KeyCode::Char('+') | KeyCode::Char('=') => Key::VolumeUp,
        KeyCode::Char('-') | KeyCode::Char('_') => Key::VolumeDown,
        KeyCode::Char('l') | KeyCode::Tab | KeyCode::BackTab => Key::ToggleList,
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        KeyCode::Enter => Key::Enter,
        KeyCode::Char('c') => Key::Current,
        _ => return None,
    })
}

/// The settings form's key for a terminal key, while the form is up.
pub fn form_key_of(code: KeyCode, editing: bool) -> Option<FormKey> {
    if editing {
        return Some(match code {
            KeyCode::Char(c) => FormKey::Char(c),
            KeyCode::Backspace => FormKey::Backspace,
            KeyCode::Enter => FormKey::Enter,
            KeyCode::Esc => FormKey::Cancel,
            _ => return None,
        });
    }
    Some(match code {
        KeyCode::Up | KeyCode::Char('k') => FormKey::Up,
        KeyCode::Down | KeyCode::Char('j') => FormKey::Down,
        KeyCode::Left | KeyCode::Char('h') => FormKey::Left,
        KeyCode::Right | KeyCode::Char('l') => FormKey::Right,
        KeyCode::Enter => FormKey::Enter,
        KeyCode::Tab => FormKey::NextTab,
        KeyCode::BackTab => FormKey::PrevTab,
        KeyCode::Char('r') => FormKey::Reset,
        KeyCode::Char('v') => FormKey::Preview,
        // Removes the selected repo on the Writer tab.
        KeyCode::Char('x') | KeyCode::Delete => FormKey::Char('x'),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let none = KeyModifiers::NONE;
        assert_eq!(key_of(KeyCode::Right, none), Some(Key::Forward));
        assert_eq!(key_of(KeyCode::Left, none), Some(Key::Back));
        assert_eq!(key_of(KeyCode::Char('='), none), Some(Key::VolumeUp));
        assert_eq!(key_of(KeyCode::Char('+'), none), Some(Key::VolumeUp));
        assert_eq!(key_of(KeyCode::Char('-'), none), Some(Key::VolumeDown));
        assert_eq!(key_of(KeyCode::Tab, none), Some(Key::ToggleList));
        assert_eq!(key_of(KeyCode::Char('l'), none), Some(Key::ToggleList));
        assert_eq!(
            key_of(KeyCode::Char('c'), KeyModifiers::CONTROL),
            Some(Key::Quit)
        );
        assert_eq!(key_of(KeyCode::Char('c'), none), Some(Key::Current));
        assert_eq!(key_of(KeyCode::Char('x'), none), None);
        assert_eq!(key_of(KeyCode::Char('b'), none), Some(Key::Previous));
        assert_eq!(key_of(KeyCode::Esc, none), None, "esc no longer quits");
        assert_eq!(key_of(KeyCode::Char('j'), none), None, "j is the studio");
    }
}
