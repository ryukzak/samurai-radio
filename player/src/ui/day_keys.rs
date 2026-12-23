//! The day view's keys (the program clock on the wide screen): one map for
//! the whole screen. Listening keys always work; the row keys act on the
//! picked RUNDOWN row (DETAIL shows them as buttons); the station keys open
//! its panels. Keys of the older screens (episode list, studio column, free
//! schedule) do nothing here.

use std::time::Instant;

use chrono::TimeDelta;
use ratatui::crossterm::event::{KeyCode, KeyModifiers};

use super::*;
use crate::slots::SlotState;

/// The `?` list: (key, what it does), by group.
pub const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "LISTENING",
        &[
            ("space", "pause / resume"),
            ("← / →", "time-shift 1 min back / on (shift: 10 min)"),
            ("l", "back to live"),
            ("[ / ]", "the song: 1 min back / on (live only)"),
            (
                "n",
                "next song (the playlist's first, else the feed's next)",
            ),
            ("m", "mute"),
            ("+ / -", "volume"),
        ],
    ),
    (
        "THE PICKED ROW",
        &[
            ("↑ ↓ PgUp PgDn Home End", "pick a row"),
            ("⏎", "air now · play again · end a meeting's silence"),
            ("o", "listen (not aired)"),
            (
                "esc · ⏎ · o (while it plays)",
                "stop the replay / listen, back to the radio",
            ),
            ("r", "write it · write again · get again"),
            ("e", "edit the text"),
            ("t", "change its time · a meeting: 5 more minutes"),
            ("d", "drop it · a meeting: no silence"),
            ("h", "the other host reads it"),
            ("a", "add a jingle after it"),
            ("k", "skip the jingle on air"),
        ],
    ),
    (
        "THE MUSIC ROW (▶ music)",
        &[
            ("⏎", "choose a song: the playlist, then every episode"),
            ("↑ ↓ PgUp PgDn Home End", "move in the songs"),
            ("⏎ (in the songs)", "play it now"),
            ("a / d", "add to / take off the playlist"),
            ("esc", "back to the rows"),
        ],
    ),
    (
        "THE PROGRAM ROW (p, the top of the RUNDOWN)",
        &[
            ("p", "pick it, the keys in its form (⏎ on the row too)"),
            (
                "↑ ↓",
                "a field: Ends, News, Host, apply, cancel, a program, Starts, Length",
            ),
            (
                "← → · click ◀ ▶",
                "the end ±1 h, the news, the host: pending, not written yet",
            ),
            (
                "← → (Starts, Length)",
                "the picked program: now or later today ±15 min, 1–12 h ±30 min",
            ),
            ("⏎ (on a value or apply)", "apply: the rest of today's run"),
            ("esc · cancel", "drop the pending changes"),
            (
                "⏎ / start (on a program)",
                "start it at Starts for Length (⏎ again to switch)",
            ),
            (
                "S / H (on a program)",
                "start by itself on its days / its hosts (config)",
            ),
            (
                "x · stop",
                "stop the program on air (or call off a later one)",
            ),
        ],
    ),
    (
        "THE LOG PANEL",
        &[
            (
                "all · player · writer · voice",
                "click: whose lines it shows (one list, newest at the bottom)",
            ),
            (
                "wheel · PgUp PgDn",
                "scroll the log (the keys: after a click on it)",
            ),
            (
                "End · [↓ newest]",
                "back to the newest line (Home: the oldest)",
            ),
        ],
    ),
    (
        "STATION",
        &[
            ("b", "breaking news now"),
            ("B", "where breaking news comes from"),
            ("p", "the program: its end, news, host; start / stop"),
            ("s", "settings"),
            ("?", "this list"),
            ("q", "quit"),
        ],
    ),
];

/// [`HELP`] as plain text (for `--help`): a heading per group, then
/// "key  what it does" lines.
pub fn help_text() -> String {
    let mut out = String::new();
    for (group, keys) in HELP {
        out.push_str(&format!("  {group}\n"));
        let w = keys
            .iter()
            .map(|(k, _)| k.chars().count())
            .max()
            .unwrap_or(0);
        for (k, what) in *keys {
            let pad = w - k.chars().count();
            out.push_str(&format!("      {k}{}  {what}\n", " ".repeat(pad)));
        }
    }
    out
}

impl Ui {
    /// The day view is on screen (wide, the program clock).
    pub(super) fn day_mode(&self) -> bool {
        self.wide() && self.station.slots_on()
    }

    /// The picked row is a meeting.
    fn meeting_picked(&self) -> bool {
        self.studio
            .row_pick
            .as_deref()
            .is_some_and(|k| k.starts_with("block:"))
    }

    fn log_by(&mut self, by: i32, lines: usize) -> Vec<Out> {
        self.studio.scroll_log(by, lines);
        vec![]
    }

    /// A key on the day view (no dialog open). `None`: the player's own
    /// keys take it (space, volume, quit).
    pub(super) fn day_key(&mut self, code: KeyCode, mods: KeyModifiers) -> Option<Vec<Out>> {
        let shift = mods.contains(KeyModifiers::SHIFT);
        if self.help {
            // The list is up: any key (q too) closes it.
            self.help = false;
            return Some(vec![]);
        }
        // The LOG panel, once clicked: PgUp/PgDn scroll the log,
        // Home/End go to its oldest/newest line. Any other key is the
        // rundown's again.
        if self.studio.focus == Focus::Log {
            let lines = crate::log_story::count(&self.station, self.studio.log_filter);
            let page = 6;
            match code {
                KeyCode::PageUp => return Some(self.log_by(page, lines)),
                KeyCode::PageDown => return Some(self.log_by(-page, lines)),
                KeyCode::Home => return Some(self.log_by(i32::MAX / 2, lines)),
                KeyCode::End => {
                    self.studio.log_scroll = 0;
                    return Some(vec![]);
                }
                _ => {}
            }
        }
        self.studio.focus = Focus::Timeline;
        // Moving a row (t): its own keys (↑/↓, shift, enter, esc).
        if self.studio.slot_move.is_some() {
            return Some(self.schedule_key(code, mods).unwrap_or_default());
        }
        // The PROGRAM row's form, while that row is picked.
        if let Some(outs) = self.program_form_key(code) {
            return Some(outs);
        }
        // The music: [ ] n, and the music row's song list.
        if let Some(outs) = self.music_key(code) {
            return Some(outs);
        }
        // The picked row's own replay (or listen) on: esc, ⏎ or o stops
        // it, back to the radio.
        if matches!(code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('o'))
            && !self.meeting_picked()
            && let Some(outs) = self.cancel_picked_replay()
        {
            return Some(outs);
        }
        let row =
            |me: &mut Self, c: char| me.schedule_key(KeyCode::Char(c), mods).unwrap_or_default();
        Some(match code {
            // Listening. The mixer is off while muted.
            KeyCode::Char('+' | '=' | '-' | '_') if self.station.muted => {
                self.station.say("muted: the mixer is off (m unmutes)");
                vec![]
            }
            KeyCode::Char(' ' | '+' | '=' | '-' | '_' | 'q' | 'Q') => return None,
            KeyCode::Left | KeyCode::Right => {
                let m = if shift { 10 } else { 1 };
                let by = TimeDelta::minutes(if code == KeyCode::Left { -m } else { m });
                let at = self.listening_at() + by;
                self.replay_to(at)
            }
            KeyCode::Char('l') => {
                let outs = self.go_live();
                if self.station.replay.is_none() && outs.is_empty() {
                    self.station.say("live already");
                }
                outs
            }
            KeyCode::Char('m') => self.station.toggle_mute(Instant::now()),
            // The picked row.
            KeyCode::Up
            | KeyCode::Down
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Home
            | KeyCode::End => self.schedule_key(code, mods).unwrap_or_default(),
            KeyCode::Enter if self.meeting_picked() => self.meeting_key('E'),
            KeyCode::Enter => self.schedule_key(code, mods).unwrap_or_default(),
            KeyCode::Char('o') => row(self, 'o'),
            KeyCode::Char('r') => {
                // Empty, skipped or missed: write it; else write it again.
                let again = self
                    .picked_slot()
                    .and_then(|id| self.station.slots.as_ref()?.slot(&id).cloned())
                    .is_some_and(|s| {
                        !matches!(
                            s.state,
                            SlotState::Empty | SlotState::Skipped | SlotState::Missed
                        )
                    });
                row(self, if again { 'R' } else { 'F' })
            }
            KeyCode::Char('e') => row(self, 'e'),
            KeyCode::Char('t') if self.meeting_picked() => self.meeting_key('>'),
            KeyCode::Char('t') => row(self, 'm'),
            KeyCode::Char('d') if self.meeting_picked() => self.meeting_key('C'),
            KeyCode::Char('d') => row(self, 'X'),
            KeyCode::Char('h') => row(self, 'H'),
            KeyCode::Char('a') => row(self, 'a'),
            KeyCode::Char('k') => self.station.skip_jingle(Instant::now()),
            // The station.
            KeyCode::Char('b') => self.breaking_now(),
            KeyCode::Char('B') => self.toggle_breaking_src(),
            KeyCode::Char('p' | 'P') => self.pick_program_row(),
            KeyCode::Char('s') => {
                self.form.rediscover_missing();
                self.studio.dialog = Some(Dialog::Settings);
                vec![]
            }
            KeyCode::Char('?') => {
                self.help = true;
                vec![]
            }
            // Anything else (the older screens' keys): nothing.
            _ => vec![],
        })
    }
}

/// The `?` panel.
pub fn draw_help(frame: &mut Frame, area: ratatui::layout::Rect) {
    use ratatui::style::{Color, Modifier, Style};
    use ratatui::text::{Line, Span};
    use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
    use unicode_width::UnicodeWidthStr;
    // The key column fits the longest key, so no key runs into its text.
    let kw = HELP
        .iter()
        .flat_map(|(_, keys)| keys.iter())
        .map(|(k, _)| k.width())
        .max()
        .unwrap_or(0)
        + 2;
    let mut lines = vec![];
    for (group, keys) in HELP {
        lines.push(Line::from(Span::styled(
            *group,
            Style::default().add_modifier(Modifier::BOLD),
        )));
        for (k, what) in *keys {
            lines.push(Line::from(vec![
                Span::styled(
                    format!("  {k}{}", " ".repeat(kw - k.width())),
                    Style::default().fg(Color::Yellow),
                ),
                Span::raw(*what),
            ]));
        }
        lines.push(Line::from(""));
    }
    lines.push(Line::from(Span::styled(
        "any key closes this",
        Style::default().add_modifier(Modifier::DIM),
    )));
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::default()
                .title(" KEYS ")
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded),
        ),
        area,
    );
}
