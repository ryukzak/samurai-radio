//! The day view's music keys: `[`/`]` a minute back / on in the song, `n`
//! the next song, and on the music row's DETAIL the song list (⏎ goes
//! in; ↑/↓ move, ⏎ plays, `a` adds to the playlist, `d` takes off, esc
//! leaves). See [`crate::day_music`].

use super::*;
use crate::day_music::{Song, songs};

/// `[` / `]` move this far in the song.
pub const MUSIC_STEP: f64 = 60.;

impl Ui {
    /// The music on now is the picked RUNDOWN row.
    pub(super) fn music_picked(&self) -> bool {
        let (rows, _) = crate::day_view::rows(&self.station, &self.studio, self.clock.utc());
        crate::day_view::picked(&rows, &self.studio).as_deref() == Some("onnow")
            && !self.station.app.episodes.is_empty()
    }

    /// A meeting holds the music: nothing plays now (the playlist still
    /// changes, for later). True: the LOG says so and the key does nothing.
    pub(super) fn music_waits(&mut self) -> bool {
        let Some(why) = crate::day_music::held_by_meeting(&self.station) else {
            return false;
        };
        self.station.say(format!(
            "the music is {why}: it waits for the meeting's end (⏎ on the meeting row ends the silence)"
        ));
        true
    }

    /// `[` / `]`: live only (time-shifted, the music heard is the past's).
    pub(super) fn seek_music(&mut self, by: f64) -> Vec<Out> {
        if self.music_waits() {
            return vec![];
        }
        if self.station.replay.is_some() {
            self.station.say("live only (l)");
            return vec![];
        }
        self.station.seek_music_by(by, Instant::now())
    }

    /// A music key on the day view; None: not one (the day keys go on).
    pub(super) fn music_key(&mut self, code: KeyCode) -> Option<Vec<Out>> {
        match code {
            KeyCode::Char('[') => return Some(self.seek_music(-MUSIC_STEP)),
            KeyCode::Char(']') => return Some(self.seek_music(MUSIC_STEP)),
            KeyCode::Char('n') if self.music_waits() => return Some(vec![]),
            KeyCode::Char('n') => return Some(self.station.next_song(Instant::now())),
            _ => {}
        }
        if !self.music_picked() {
            self.studio.music_cursor = None;
            return None;
        }
        let list = songs(&self.station.app);
        let Some(at) = self.studio.music_cursor else {
            if code != KeyCode::Enter {
                return None;
            }
            // In: on the playlist's first, else on the song on now.
            let app = &self.station.app;
            let start = if app.up_next.is_empty() {
                app.up_next.len() + app.current
            } else {
                0
            };
            self.studio.music_cursor = Some(start.min(list.len().saturating_sub(1)));
            return Some(vec![]);
        };
        let last = list.len().saturating_sub(1);
        let at = at.min(last);
        let to = |c: usize| Some(c.min(last));
        match code {
            KeyCode::Up => self.studio.music_cursor = to(at.saturating_sub(1)),
            KeyCode::Down => self.studio.music_cursor = to(at + 1),
            KeyCode::PageUp => self.studio.music_cursor = to(at.saturating_sub(10)),
            KeyCode::PageDown => self.studio.music_cursor = to(at + 10),
            KeyCode::Home => self.studio.music_cursor = to(0),
            KeyCode::End => self.studio.music_cursor = to(last),
            KeyCode::Esc => self.studio.music_cursor = None,
            KeyCode::Enter => return Some(self.play_song(at)),
            KeyCode::Char('a') => {
                if let Some(Song::Episode(i)) = list.get(at) {
                    self.station.queue_add(*i);
                    // The playlist grew above: stay on the same episode.
                    let q = self.station.app.up_next.len();
                    self.studio.music_cursor = Some(q + i);
                } else {
                    self.station.say("in the playlist already");
                }
            }
            KeyCode::Char('d') => {
                let url = match list.get(at) {
                    Some(Song::Queued { url, .. }) => Some(url.clone()),
                    Some(Song::Episode(i)) => Some(self.station.app.episodes[*i].url.clone()),
                    None => None,
                };
                if let Some(url) = url {
                    let was_queued = matches!(list.get(at), Some(Song::Queued { .. }));
                    self.station.queue_remove(&url);
                    let q = self.station.app.up_next.len();
                    self.studio.music_cursor = match list.get(at) {
                        Some(Song::Episode(i)) => Some(q + i),
                        _ if was_queued => Some(at.min(songs(&self.station.app).len() - 1)),
                        _ => Some(at),
                    };
                }
            }
            _ => return None,
        }
        Some(vec![])
    }

    /// Plays song `at` of the list now (a playlist entry comes off it).
    pub(super) fn play_song(&mut self, at: usize) -> Vec<Out> {
        if self.music_waits() {
            return vec![];
        }
        let list = songs(&self.station.app);
        let Some(song) = list.get(at) else {
            return vec![];
        };
        let Some(index) = song.index() else {
            self.station
                .say("that song is no longer in the feed (d takes it off)");
            return vec![];
        };
        if let Song::Queued { url, .. } = song {
            let url = url.clone();
            self.station.app.up_next.retain(|u| *u != url);
            self.station.save_playlist();
        }
        let outs = self.station.play_episode(index, Instant::now());
        let q = self.station.app.up_next.len();
        self.studio.music_cursor = Some(q + index);
        outs
    }
}
