//! The player's brain, without a terminal or an mpv: it takes player
//! events and keys, keeps what the screen shows, and answers with commands
//! for mpv. The TUI and headless mode both drive it, and tests drive it
//! alone.

use std::time::{Duration, Instant};

use crate::feed::Episode;
use crate::mpv::{End, Event};
use crate::playlist::{self, ListView, SEEK_STEP};
use crate::state::Saved;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Loading,
    Playing,
    Paused,
    Buffering,
    Ended,
    Error(String),
}

impl State {
    pub fn label(&self) -> String {
        match self {
            State::Loading => "LOADING".into(),
            State::Playing => "PLAYING".into(),
            State::Paused => "PAUSED".into(),
            State::Buffering => "BUFFERING".into(),
            State::Ended => "ENDED".into(),
            State::Error(e) => format!("ERROR: {e}"),
        }
    }
}

/// What the user asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    PlayPause,
    Forward,
    Back,
    Next,
    Previous,
    VolumeUp,
    VolumeDown,
    ToggleList,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    /// Play the selected episode.
    Enter,
    /// Select the playing episode again.
    Current,
    Quit,
}

/// What mpv should do.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Load `url` and play it from `start` seconds.
    Play {
        url: String,
        start: f64,
    },
    /// Jump to this position (already clamped).
    SeekTo(f64),
    SetPaused(bool),
    SetVolume(u32),
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// Now playing, with the episode list under it when there is room.
    NowPlaying,
    /// The episode list on the whole screen.
    List,
}

/// How long a sent seek counts as unfinished if mpv never confirms it.
pub const SEEK_PATIENCE: Duration = Duration::from_secs(2);

/// After this many episodes fail to load in a row, the player stops
/// skipping (the network is probably down).
pub const MAX_FAILURES: u32 = 3;

/// How long a "+30s" / "volume 70" note stays on screen.
pub const FLASH_FOR: Duration = Duration::from_millis(1500);

#[derive(Clone, Debug)]
pub struct App {
    /// Newest first.
    pub episodes: Vec<Episode>,
    /// The index of the episode on (or loading).
    pub current: usize,
    /// Playing a single URL, not the feed: no list, no saving, no
    /// auto-advance.
    pub single_url: bool,
    pub list: ListView,
    pub view: View,
    /// Where the list came from ("feed: cached 2h ago").
    pub source: String,
    pub state: State,
    pub position: f64,
    pub duration: Option<f64>,
    pub paused: bool,
    buffering: bool,
    loaded: bool,
    pub volume: u32,
    /// The last error mpv logged.
    pub last_error: Option<String>,
    flash: Option<(String, Instant)>,
    /// Where the current load starts (shown until mpv reports a position).
    start_at: f64,
    /// A seek mpv has not finished yet, and when it was sent: the next
    /// ←/→ counts from it. It lapses after [`SEEK_PATIENCE`].
    pending_seek: Option<(f64, Instant)>,
    /// Episodes that failed to load one after the other.
    pub failures_in_row: u32,
    /// The playlist: episode URLs to play next, in order (the first is
    /// taken off as it starts). Empty: the feed's next older episode.
    pub up_next: Vec<String>,
}

impl App {
    /// The feed's episodes (newest first), `current` about to play.
    pub fn new(episodes: Vec<Episode>, current: usize, source: String, volume: u32) -> Self {
        assert!(!episodes.is_empty(), "no episodes");
        let current = current.min(episodes.len() - 1);
        let duration = hint(&episodes[current]);
        Self {
            list: ListView::new(episodes.len(), current),
            episodes,
            current,
            single_url: false,
            view: View::NowPlaying,
            source,
            state: State::Loading,
            position: 0.,
            duration,
            paused: false,
            buffering: false,
            loaded: false,
            volume: volume.min(playlist::MAX_VOLUME),
            last_error: None,
            flash: None,
            start_at: 0.,
            pending_seek: None,
            failures_in_row: 0,
            up_next: vec![],
        }
    }

    /// The episode to play after the current one: the playlist's first
    /// entry (taken off it; entries no longer in the feed are dropped),
    /// else the feed's next older episode.
    pub fn take_next(&mut self) -> usize {
        while !self.up_next.is_empty() {
            let url = self.up_next.remove(0);
            if let Some(i) = self.index_of(&url) {
                return i;
            }
        }
        playlist::next_index(self.current, self.episodes.len())
    }

    /// The episode with this URL, if the feed has it.
    pub fn index_of(&self, url: &str) -> Option<usize> {
        self.episodes.iter().position(|e| e.url == url)
    }

    /// The next `n` episodes as they will play (the playlist, then the feed).
    pub fn upcoming(&self, n: usize) -> Vec<usize> {
        let mut out: Vec<usize> = self
            .up_next
            .iter()
            .filter_map(|u| self.index_of(u))
            .take(n)
            .collect();
        let mut at = out.last().copied().unwrap_or(self.current);
        while out.len() < n && !self.episodes.is_empty() {
            at = playlist::next_index(at, self.episodes.len());
            out.push(at);
        }
        out
    }

    /// Just one URL or file.
    pub fn single(url: &str, volume: u32) -> Self {
        let episode = Episode {
            number: 0,
            title: url.to_string(),
            url: url.to_string(),
            length_bytes: 0,
            duration_seconds: None,
        };
        let mut app = Self::new(vec![episode], 0, String::new(), volume);
        app.single_url = true;
        app
    }

    pub fn episode(&self) -> &Episode {
        &self.episodes[self.current]
    }

    /// "Episode 80: Nicolas Tilly", or the URL.
    pub fn now_playing(&self) -> String {
        label(self.episode(), self.single_url)
    }

    /// 1-based place of the current episode in the list, and the list's
    /// length: (3, 80) for "3 of 80".
    pub fn place(&self) -> (usize, usize) {
        (self.current + 1, self.episodes.len())
    }

    /// "#78 · 3rd newest of 80" ("#80 · newest of 80" for the first).
    pub fn place_text(&self) -> String {
        let (place, total) = self.place();
        let number = self.episode().number;
        if place == 1 {
            format!("#{number} · newest of {total}")
        } else {
            format!("#{number} · {} newest of {total}", ordinal(place))
        }
    }

    pub fn loaded(&self) -> bool {
        self.loaded
    }

    /// The note to show now, if any.
    pub fn flash(&self, now: Instant) -> Option<&str> {
        self.flash
            .as_ref()
            .filter(|(_, at)| now.saturating_duration_since(*at) < FLASH_FOR)
            .map(|(text, _)| text.as_str())
    }

    fn note(&mut self, text: impl Into<String>) {
        self.flash = Some((text.into(), Instant::now()));
    }

    /// Plays the current episode from `start` seconds (the first command).
    pub fn start(&mut self, start: f64) -> Command {
        self.play_index(self.current, start)
    }

    /// Switches to episode `index` from `start` seconds.
    pub fn play_index(&mut self, index: usize, start: f64) -> Command {
        self.current = index.min(self.episodes.len() - 1);
        self.list.jump_to(self.current);
        self.start_at = start.max(0.);
        self.position = self.start_at;
        self.duration = hint(self.episode());
        self.state = State::Loading;
        self.loaded = false;
        self.last_error = None;
        self.pending_seek = None;
        Command::Play {
            url: self.episode().url.clone(),
            start: self.start_at,
        }
    }

    fn settled(&self) -> State {
        if self.buffering {
            State::Buffering
        } else if self.paused {
            State::Paused
        } else {
            State::Playing
        }
    }

    /// Takes in a player event; returns a command when the event calls for
    /// one (the next episode when one ends).
    pub fn apply(&mut self, event: &Event) -> Option<Command> {
        match event {
            Event::Loading => {
                self.loaded = false;
                self.position = self.start_at;
                self.state = State::Loading;
            }
            Event::Playing => {
                self.loaded = true;
                self.failures_in_row = 0;
                self.pending_seek = None;
                self.state = self.settled();
            }
            Event::Paused(p) => {
                self.paused = *p;
                if self.loaded {
                    self.state = self.settled();
                }
            }
            Event::Buffering(b) => {
                self.buffering = *b;
                if self.loaded {
                    self.state = self.settled();
                }
            }
            Event::Position(s) => {
                if self.pending_seek().is_none() {
                    self.position = *s;
                }
            }
            Event::Duration(d) => self.duration = Some(*d),
            Event::Ended(End::Finished) => {
                self.loaded = false;
                self.state = State::Ended;
                if !self.single_url {
                    let next = self.take_next();
                    let command = self.play_index(next, 0.);
                    self.note(format!("next: {}", self.now_playing()));
                    return Some(command);
                }
            }
            Event::Ended(End::Stopped) => {
                // Replaced by another episode (its Loading follows), or
                // stopped.
                self.loaded = false;
            }
            Event::Ended(End::Failed(why)) => {
                self.loaded = false;
                let why = self.last_error.clone().unwrap_or_else(|| why.clone());
                self.failures_in_row += 1;
                if self.single_url || self.failures_in_row >= MAX_FAILURES {
                    let why = if self.single_url {
                        why
                    } else {
                        format!("{why} ({} failed in a row, stopped)", self.failures_in_row)
                    };
                    self.state = State::Error(why);
                } else {
                    let failed = self.episode().number;
                    let next = self.take_next();
                    let command = self.play_index(next, 0.);
                    self.note(format!("#{failed} failed ({why}), skipped"));
                    return Some(command);
                }
            }
            Event::Error(message) => self.last_error = Some(message.clone()),
            Event::Exited(words) => {
                self.loaded = false;
                self.state = State::Error(format!(
                    "mpv exited{}",
                    words
                        .as_deref()
                        .map(|w| format!(": {w}"))
                        .unwrap_or_default()
                ));
            }
        }
        None
    }

    /// Takes in a key. `now` is mpv's exact position, when known (seeks
    /// count from it). `page` is how many list rows a page is.
    pub fn key(&mut self, key: Key, now: Option<f64>, page: usize) -> Option<Command> {
        if matches!(key, Key::PlayPause | Key::Next | Key::Previous | Key::Enter) {
            // The listener chose: a fresh count of failures.
            self.failures_in_row = 0;
        }
        match key {
            Key::Quit => Some(Command::Quit),
            Key::PlayPause => match self.state {
                // Ended or failed: start the episode again.
                State::Ended | State::Error(_) => Some(self.play_index(self.current, 0.)),
                _ => Some(Command::SetPaused(!self.paused)),
            },
            Key::Forward => self.seek(SEEK_STEP, now),
            Key::Back => self.seek(-SEEK_STEP, now),
            Key::Next | Key::Previous if self.single_url => None,
            Key::Next => {
                let next = self.take_next();
                Some(self.play_index(next, 0.))
            }
            Key::Previous => match playlist::previous_index(self.current) {
                Some(i) => Some(self.play_index(i, 0.)),
                None => {
                    self.note("already the newest");
                    None
                }
            },
            Key::VolumeUp | Key::VolumeDown => {
                self.volume = playlist::step_volume(self.volume, key == Key::VolumeUp);
                self.note(format!("volume {}", self.volume));
                Some(Command::SetVolume(self.volume))
            }
            Key::ToggleList => {
                self.view = match self.view {
                    View::NowPlaying => View::List,
                    View::List => View::NowPlaying,
                };
                None
            }
            Key::Up => {
                self.list.up();
                None
            }
            Key::Down => {
                self.list.down();
                None
            }
            Key::PageUp => {
                self.list.page_up(page);
                None
            }
            Key::PageDown => {
                self.list.page_down(page);
                None
            }
            Key::Home => {
                self.list.home();
                None
            }
            Key::End => {
                self.list.end();
                None
            }
            Key::Current => {
                self.list.jump_to(self.current);
                None
            }
            Key::Enter => {
                let selected = self.list.selected;
                let finished = matches!(self.state, State::Ended | State::Error(_));
                if selected == self.current && !finished {
                    self.note("already playing");
                    None
                } else {
                    Some(self.play_index(selected, 0.))
                }
            }
        }
    }

    /// A seek by `delta` seconds, from the pending seek if mpv has not
    /// finished one yet, else from mpv's exact position.
    fn seek(&mut self, delta: f64, now: Option<f64>) -> Option<Command> {
        if !self.loaded {
            self.note("not playing yet");
            return None;
        }
        let from = self.pending_seek().or(now).unwrap_or(self.position);
        let target = playlist::seek_target(from, delta, self.duration);
        let sign = if delta > 0. { "+" } else { "-" };
        let mut text = format!("{sign}{}s", delta.abs() as u64);
        if (target - (from + delta)).abs() > 0.5 {
            text.push_str(if delta > 0. { " (end)" } else { " (start)" });
        }
        self.note(text);
        self.pending_seek = Some((target, Instant::now()));
        self.position = target;
        Some(Command::SeekTo(target))
    }

    /// Sets the volume (a click or a drag on the volume slider); None
    /// when it does not change.
    pub fn set_volume(&mut self, volume: u32) -> Option<Command> {
        let volume = volume.min(playlist::MAX_VOLUME);
        if volume == self.volume {
            return None;
        }
        self.volume = volume;
        self.note(format!("volume {volume}"));
        Some(Command::SetVolume(volume))
    }

    /// A seek to `target` seconds (clamped like the arrow seeks): a click
    /// or a drag on the progress bar.
    pub fn seek_abs(&mut self, target: f64) -> Option<Command> {
        if !self.loaded {
            self.note("not playing yet");
            return None;
        }
        let target = playlist::seek_target(0., target.max(0.), self.duration);
        self.note(format!("seek {}", crate::timefmt::clock(target)));
        self.pending_seek = Some((target, Instant::now()));
        self.position = target;
        Some(Command::SeekTo(target))
    }

    fn pending_seek(&self) -> Option<f64> {
        self.pending_seek
            .filter(|(_, sent)| sent.elapsed() < SEEK_PATIENCE)
            .map(|(target, _)| target)
    }

    /// What to save: the episode, where it is, the volume. None for a
    /// single URL. `now` is mpv's exact position, when known.
    pub fn snapshot(&self, now: Option<f64>) -> Option<Saved> {
        if self.single_url {
            return None;
        }
        let position = if self.loaded {
            self.pending_seek().or(now).unwrap_or(self.position)
        } else {
            self.position
        };
        Some(Saved::new(self.episode(), position, self.volume))
    }

    /// How far along the bar is, 0–1.
    pub fn ratio(&self) -> f64 {
        match self.duration {
            Some(d) if d > 0. => (self.position / d).clamp(0., 1.),
            _ => 0.,
        }
    }
}

/// 1st, 2nd, 3rd, 4th, 11th, 12th, 13th, 21st...
pub fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

fn hint(episode: &Episode) -> Option<f64> {
    episode.duration_seconds.map(|d| d as f64)
}

fn label(episode: &Episode, single_url: bool) -> String {
    if single_url {
        episode.title.clone()
    } else {
        episode.label()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn episodes(n: u32) -> Vec<Episode> {
        (1..=n)
            .rev()
            .map(|number| Episode {
                number,
                title: format!("Artist {number}"),
                url: format!("https://example.invalid/{number}.mp3"),
                length_bytes: 0,
                duration_seconds: Some(3600 + u64::from(number)),
            })
            .collect()
    }

    fn playing(app: &mut App) {
        app.apply(&Event::Loading);
        app.apply(&Event::Paused(false));
        app.apply(&Event::Playing);
    }

    fn play_of(c: Option<Command>) -> (String, f64) {
        match c {
            Some(Command::Play { url, start }) => (url, start),
            other => panic!("not a Play: {other:?}"),
        }
    }

    #[test]
    fn states_follow_events() {
        let mut a = App::new(episodes(80), 0, "feed: fetched now".into(), 100);
        assert_eq!(a.state, State::Loading);
        a.apply(&Event::Paused(false));
        assert_eq!(a.state, State::Loading, "not loaded yet");
        a.apply(&Event::Playing);
        assert_eq!(a.state, State::Playing);
        a.apply(&Event::Position(12.3));
        a.apply(&Event::Paused(true));
        assert_eq!(a.state, State::Paused);
        a.apply(&Event::Paused(false));
        a.apply(&Event::Buffering(true));
        assert_eq!(a.state, State::Buffering);
        a.apply(&Event::Buffering(false));
        assert_eq!(a.state, State::Playing);
        a.apply(&Event::Error("Failed to open x".into()));
        let skip = a.apply(&Event::Ended(End::Failed("loading failed".into())));
        assert!(matches!(skip, Some(Command::Play { .. })), "skipped");
        assert_eq!(
            a.flash(Instant::now()),
            Some("#80 failed (Failed to open x), skipped")
        );
        assert_eq!(a.current, 1);
        a.apply(&Event::Loading);
        assert_eq!(a.state, State::Loading);
        assert_eq!(a.position, 0.);
        a.apply(&Event::Exited(Some("bye".into())));
        assert_eq!(a.state, State::Error("mpv exited: bye".into()));
    }

    #[test]
    fn an_ended_episode_advances_to_the_next_older_one() {
        let mut a = App::new(episodes(80), 0, String::new(), 100);
        assert_eq!(
            play_of(Some(a.start(0.))).0,
            "https://example.invalid/80.mp3"
        );
        playing(&mut a);
        a.apply(&Event::Position(3600.));
        // Replacing a track ends it with "stop": no advance.
        assert_eq!(a.apply(&Event::Ended(End::Stopped)), None);
        assert_eq!(a.current, 0);
        let (url, start) = play_of(a.apply(&Event::Ended(End::Finished)));
        assert_eq!(
            (url.as_str(), start),
            ("https://example.invalid/79.mp3", 0.)
        );
        assert_eq!(a.current, 1);
        assert_eq!(a.place(), (2, 80));
        assert_eq!(a.list.selected, 1, "the list follows");
        assert_eq!(a.position, 0.);
        assert_eq!(a.duration, Some(3679.), "the feed's length until mpv says");
        assert_eq!(a.flash(Instant::now()), Some("next: Episode 79: Artist 79"));
        // The oldest is followed by the newest.
        a.play_index(79, 0.);
        playing(&mut a);
        let (url, _) = play_of(a.apply(&Event::Ended(End::Finished)));
        assert_eq!(url, "https://example.invalid/80.mp3");
        assert_eq!(a.current, 0);
    }

    #[test]
    fn a_single_url_stops_at_its_end() {
        let mut a = App::single("/tmp/x.m4a", 100);
        a.start(0.);
        playing(&mut a);
        assert_eq!(a.apply(&Event::Ended(End::Finished)), None);
        assert_eq!(a.state, State::Ended);
        assert_eq!(a.key(Key::Next, None, 10), None);
        assert_eq!(a.snapshot(Some(3.)), None, "nothing to save");
        assert_eq!(a.now_playing(), "/tmp/x.m4a");
        // Space replays it.
        assert_eq!(play_of(a.key(Key::PlayPause, None, 10)).1, 0.);
    }

    #[test]
    fn seeks_count_from_the_exact_position_and_clamp() {
        let mut a = App::new(episodes(3), 0, String::new(), 100);
        a.start(0.);
        assert_eq!(a.key(Key::Forward, Some(5.), 10), None, "not loaded yet");
        playing(&mut a);
        a.apply(&Event::Duration(600.));
        a.apply(&Event::Position(100.));
        assert_eq!(
            a.key(Key::Forward, Some(100.6), 10),
            Some(Command::SeekTo(130.6))
        );
        assert_eq!(a.flash(Instant::now()), Some("+30s"));
        assert_eq!(a.position, 130.6, "shown at once");
        // Before mpv lands the first seek, the second counts from it.
        assert_eq!(
            a.key(Key::Forward, Some(100.7), 10),
            Some(Command::SeekTo(160.6))
        );
        a.apply(&Event::Position(100.9)); // stale: ignored while seeking
        assert_eq!(a.position, 160.6);
        a.apply(&Event::Playing);
        a.apply(&Event::Position(160.7));
        assert_eq!(a.position, 160.7);
        assert_eq!(
            a.key(Key::Back, Some(160.8), 10),
            Some(Command::SeekTo(130.8))
        );
        assert_eq!(a.flash(Instant::now()), Some("-30s"));
        a.apply(&Event::Playing);
        // A seek mpv never confirms lapses: positions count again.
        a.key(Key::Forward, Some(160.8), 10);
        a.pending_seek = a.pending_seek.map(|(t, at)| (t, at - SEEK_PATIENCE));
        a.apply(&Event::Position(161.));
        assert_eq!(a.position, 161.);
        assert_eq!(a.key(Key::Back, Some(20.), 10), Some(Command::SeekTo(0.)));
        assert_eq!(a.flash(Instant::now()), Some("-30s (start)"));
        a.apply(&Event::Playing);
        assert_eq!(
            a.key(Key::Forward, Some(590.), 10),
            Some(Command::SeekTo(597.))
        );
        assert_eq!(a.flash(Instant::now()), Some("+30s (end)"));
        assert!(
            a.flash(Instant::now() + FLASH_FOR).is_none(),
            "the note fades"
        );
    }

    #[test]
    fn an_absolute_seek_clamps_to_the_end_margin() {
        let mut a = App::new(episodes(3), 0, String::new(), 100);
        a.start(0.);
        assert_eq!(a.seek_abs(100.), None, "not loaded yet");
        playing(&mut a);
        a.apply(&Event::Duration(600.));
        assert_eq!(a.seek_abs(300.), Some(Command::SeekTo(300.)));
        assert_eq!(a.flash(Instant::now()), Some("seek 5:00"));
        assert_eq!(a.position, 300.);
        assert_eq!(a.seek_abs(9999.), Some(Command::SeekTo(597.)));
        assert_eq!(a.seek_abs(-5.), Some(Command::SeekTo(0.)));
    }

    #[test]
    fn next_previous_and_the_list() {
        let mut a = App::new(episodes(80), 2, String::new(), 100);
        a.start(0.);
        assert_eq!(a.place(), (3, 80));
        assert_eq!(
            play_of(a.key(Key::Next, None, 10)).0,
            "https://example.invalid/77.mp3"
        );
        assert_eq!(
            play_of(a.key(Key::Previous, None, 10)).0,
            "https://example.invalid/78.mp3"
        );
        a.key(Key::Previous, None, 10);
        a.key(Key::Previous, None, 10);
        assert_eq!(a.current, 0);
        assert_eq!(a.key(Key::Previous, None, 10), None, "the newest");
        assert_eq!(a.flash(Instant::now()), Some("already the newest"));

        playing(&mut a);
        a.key(Key::Down, None, 10);
        a.key(Key::Down, None, 10);
        a.key(Key::PageDown, None, 10);
        assert_eq!(a.list.selected, 12);
        assert_eq!(
            a.current, 0,
            "moving the selection does not change the episode"
        );
        assert_eq!(
            play_of(a.key(Key::Enter, None, 10)).0,
            "https://example.invalid/68.mp3"
        );
        assert_eq!(a.current, 12);
        playing(&mut a);
        assert_eq!(a.key(Key::Enter, None, 10), None, "already playing");
        a.key(Key::End, None, 10);
        assert_eq!(a.list.selected, 79);
        a.key(Key::Current, None, 10);
        assert_eq!(a.list.selected, 12);
        a.key(Key::Home, None, 10);
        a.key(Key::Up, None, 10);
        a.key(Key::PageUp, None, 10);
        assert_eq!(a.list.selected, 0);
        assert_eq!(a.view, View::NowPlaying);
        a.key(Key::ToggleList, None, 10);
        assert_eq!(a.view, View::List);
        a.key(Key::ToggleList, None, 10);
        assert_eq!(a.view, View::NowPlaying);
    }

    #[test]
    fn space_pauses_and_replays() {
        let mut a = App::new(episodes(3), 0, String::new(), 100);
        a.start(0.);
        playing(&mut a);
        assert_eq!(
            a.key(Key::PlayPause, None, 10),
            Some(Command::SetPaused(true))
        );
        a.apply(&Event::Paused(true));
        assert_eq!(
            a.key(Key::PlayPause, None, 10),
            Some(Command::SetPaused(false))
        );
        for _ in 0..MAX_FAILURES {
            a.apply(&Event::Ended(End::Failed("x".into())));
        }
        assert_eq!(
            play_of(a.key(Key::PlayPause, None, 10)).0,
            "https://example.invalid/1.mp3"
        );
        assert_eq!(a.key(Key::Quit, None, 10), Some(Command::Quit));
    }

    #[test]
    fn failed_episodes_are_skipped_until_three_in_a_row() {
        let mut a = App::new(episodes(80), 0, String::new(), 100);
        a.start(0.);
        let fail = |a: &mut App| a.apply(&Event::Ended(End::Failed("loading failed".into())));
        assert_eq!(play_of(fail(&mut a)).0, "https://example.invalid/79.mp3");
        assert_eq!(play_of(fail(&mut a)).0, "https://example.invalid/78.mp3");
        assert_eq!(fail(&mut a), None, "the third in a row stops");
        assert_eq!(
            a.state,
            State::Error("loading failed (3 failed in a row, stopped)".into())
        );
        assert_eq!(a.current, 2);
        // n starts a fresh count.
        a.key(Key::Next, None, 10);
        assert!(fail(&mut a).is_some());
        // One that plays resets it too.
        a.apply(&Event::Playing);
        assert_eq!(a.failures_in_row, 0);
        // A single URL never skips.
        let mut one = App::single("/tmp/x.m4a", 100);
        one.start(0.);
        assert_eq!(fail(&mut one), None);
        assert_eq!(one.state, State::Error("loading failed".into()));
    }

    #[test]
    fn place_and_ordinals() {
        let ord: Vec<String> = [1, 2, 3, 4, 11, 12, 13, 21, 22, 23, 80, 101, 111]
            .map(ordinal)
            .into();
        assert_eq!(
            ord,
            [
                "1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "22nd", "23rd", "80th",
                "101st", "111th"
            ]
        );
        let mut a = App::new(episodes(80), 2, String::new(), 100);
        assert_eq!(a.place_text(), "#78 · 3rd newest of 80");
        a.play_index(0, 0.);
        assert_eq!(a.place_text(), "#80 · newest of 80");
    }

    #[test]
    fn volume_keys() {
        let mut a = App::new(episodes(3), 0, String::new(), 98);
        assert_eq!(
            a.key(Key::VolumeUp, None, 10),
            Some(Command::SetVolume(100))
        );
        assert_eq!(
            a.key(Key::VolumeUp, None, 10),
            Some(Command::SetVolume(100))
        );
        assert_eq!(
            a.key(Key::VolumeDown, None, 10),
            Some(Command::SetVolume(95))
        );
        assert_eq!(a.flash(Instant::now()), Some("volume 95"));
        assert_eq!(App::new(episodes(1), 0, String::new(), 300).volume, 100);
    }

    #[test]
    fn snapshots_for_resume() {
        let mut a = App::new(episodes(80), 0, String::new(), 70);
        // Resuming at 1387 s: until mpv plays, the start is what counts.
        let cmd = a.play_index(2, 1387.);
        assert_eq!(
            cmd,
            Command::Play {
                url: "https://example.invalid/78.mp3".into(),
                start: 1387.
            }
        );
        a.apply(&Event::Loading);
        let s = a.snapshot(None).unwrap();
        assert_eq!((s.episode, s.position_seconds, s.volume), (78, 1387., 70));
        a.apply(&Event::Playing);
        a.apply(&Event::Position(1390.));
        let s = a.snapshot(Some(1392.46)).unwrap();
        assert_eq!((s.episode, s.position_seconds), (78, 1392.5));
        assert_eq!(s.title, "Artist 78");
    }
}
