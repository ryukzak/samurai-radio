//! Choosing the music: one playlist shared by every program (episode URLs
//! to play next, kept in `$RADIO_HOME/state/playlist.json`, player-private),
//! a minute back or on in the song, an episode now, the next song.

use super::*;

/// `$RADIO_HOME/state/playlist.json`.
pub fn playlist_path() -> PathBuf {
    crate::home::radio_home()
        .join("state")
        .join("playlist.json")
}

/// The playlist file: `{"v": 1, "urls": [...]}`; missing or broken: empty.
pub fn read_playlist(path: &std::path::Path) -> Vec<String> {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| serde_json::from_value::<Vec<String>>(v["urls"].clone()).ok())
        .unwrap_or_default()
}

impl Station {
    /// The same station, keeping its playlist in `path` (read now).
    pub fn with_playlist(mut self, path: PathBuf) -> Self {
        self.keep_playlist_in(path);
        self
    }

    /// Keeps the playlist in `path` from now on (read now).
    pub fn keep_playlist_in(&mut self, path: PathBuf) {
        self.app.up_next = read_playlist(&path);
        self.playlist_path = Some(path);
    }

    /// Writes the playlist (`.tmp`, then rename), when it is kept on disk.
    pub fn save_playlist(&self) {
        let Some(path) = &self.playlist_path else {
            return;
        };
        if let Ok(bytes) = serde_json::to_vec(&json!({"v": 1, "urls": self.app.up_next})) {
            let _ = crate::home::write_atomically(path, &bytes);
        }
    }

    /// `[` / `]`: the song `by` seconds back or on (within the song).
    pub fn seek_music_by(&mut self, by: f64, now: Instant) -> Vec<Out> {
        let from = self.app.position;
        let target = match self.app.duration {
            Some(d) if d > 0. => (from + by).clamp(0., d),
            _ => (from + by).max(0.),
        };
        let out = self.seek_to(target, None, now);
        if !out.is_empty() {
            let sign = if by < 0. { "back" } else { "on" };
            self.say(format!(
                "music: a minute {sign}, at {}",
                crate::timefmt::clock(self.app.position)
            ));
        }
        out
    }

    /// Plays episode `index` from its start now.
    pub fn play_episode(&mut self, index: usize, now: Instant) -> Vec<Out> {
        if index >= self.app.episodes.len() {
            return vec![];
        }
        let before = self.before();
        self.app.failures_in_row = 0;
        let command = self.app.play_index(index, 0.);
        let out = self.command_out(Some(command), before, None, now);
        self.say(format!("music: playing {}", self.app.now_playing()));
        out
    }

    /// `n`: the next song now (the playlist's first, else the feed's next).
    pub fn next_song(&mut self, now: Instant) -> Vec<Out> {
        if self.app.single_url {
            self.say("one URL only: no next song");
            return vec![];
        }
        let out = self.key(Key::Next, None, 1, now);
        self.say(format!("music: next, {}", self.app.now_playing()));
        out
    }

    /// Adds episode `index` to the end of the playlist (once).
    pub fn queue_add(&mut self, index: usize) {
        let Some(e) = self.app.episodes.get(index) else {
            return;
        };
        let (url, number) = (e.url.clone(), e.number);
        if self.app.up_next.contains(&url) {
            self.say(format!("#{number} is in the playlist already"));
            return;
        }
        self.app.up_next.push(url);
        self.save_playlist();
        self.say(format!(
            "playlist: #{number} added ({} up next)",
            self.app.up_next.len()
        ));
    }

    /// Takes `url` off the playlist.
    pub fn queue_remove(&mut self, url: &str) {
        let before = self.app.up_next.len();
        self.app.up_next.retain(|u| u != url);
        if self.app.up_next.len() == before {
            self.say("not in the playlist");
            return;
        }
        self.save_playlist();
        self.say(format!(
            "playlist: removed ({} up next)",
            self.app.up_next.len()
        ));
    }
}
