//! Where the listener left off: `$RADIO_HOME/state/player.json`, saved on
//! exit and every few seconds, read at start to resume.
//!
//! This file is the player's own (no other track reads it), so it is not a
//! contract. Example:
//! `{"v":1,"episode":78,"title":"Datassette","position_seconds":1390.2,"volume":70,"saved_at_unix":1797590270}`

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};

use crate::feed::Episode;

/// Resuming starts this many seconds before the saved position, so the
/// listener hears the last moments again.
pub const REWIND: f64 = 3.;

/// How often the resume point is saved while playing.
pub const SAVE_EVERY: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub v: u32,
    /// The episode number (80 for "Episode 80").
    pub episode: u32,
    /// For people reading the file; not used to resume.
    #[serde(default)]
    pub title: String,
    pub position_seconds: f64,
    pub volume: u32,
    #[serde(default)]
    pub saved_at_unix: u64,
}

impl Saved {
    pub fn new(episode: &Episode, position: f64, volume: u32) -> Self {
        Self {
            v: 1,
            episode: episode.number,
            title: episode.title.clone(),
            position_seconds: (position.max(0.) * 10.).round() / 10.,
            volume: volume.min(100),
            saved_at_unix: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        }
    }
}

/// `$RADIO_HOME/state/player.json`.
pub fn default_path() -> PathBuf {
    crate::home::radio_home().join("state").join("player.json")
}

/// The saved state; None if there is none or it cannot be read (a broken
/// file is ignored, not fatal: the player starts fresh).
pub fn load(path: &Path) -> Option<Saved> {
    let bytes = std::fs::read(path).ok()?;
    let saved: Saved = serde_json::from_slice(&bytes).ok()?;
    (saved.v == 1 && saved.position_seconds.is_finite()).then_some(saved)
}

/// Writes the state atomically (tmp + rename).
pub fn save(path: &Path, saved: &Saved) -> Result<()> {
    let mut json = serde_json::to_vec(saved)?;
    json.push(b'\n');
    crate::home::write_atomically(path, &json)
        .with_context(|| format!("cannot write {}", path.display()))
}

/// Where to resume in `episodes`: the saved episode's index and the
/// position to start from (REWIND seconds early, never below 0). None if
/// that episode is no longer in the list.
pub fn resume_point(saved: &Saved, episodes: &[Episode]) -> Option<(usize, f64)> {
    let index = episodes.iter().position(|e| e.number == saved.episode)?;
    Some((index, (saved.position_seconds - REWIND).max(0.)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn episode(number: u32) -> Episode {
        Episode {
            number,
            title: format!("Artist {number}"),
            url: format!("https://example.invalid/{number}.mp3"),
            length_bytes: 0,
            duration_seconds: Some(3600),
        }
    }

    fn temp_path(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("radio-player-state-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("state").join("player.json")
    }

    #[test]
    fn round_trip_through_the_file() {
        let path = temp_path("round-trip");
        assert_eq!(load(&path), None, "no file yet");
        let saved = Saved::new(&episode(78), 1390.249, 70);
        save(&path, &saved).unwrap();
        let read = load(&path).unwrap();
        assert_eq!(read, saved);
        assert_eq!(read.episode, 78);
        assert_eq!(read.position_seconds, 1390.2);
        assert_eq!(read.volume, 70);
        assert_eq!(read.title, "Artist 78");
        assert!(
            !path.with_extension("json.tmp").exists(),
            "tmp renamed away"
        );
        // Overwrite.
        save(&path, &Saved::new(&episode(77), 5., 100)).unwrap();
        assert_eq!(load(&path).unwrap().episode, 77);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(r#"{"v":1,"episode":77,"#), "{text}");
        std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap()).unwrap();
    }

    #[test]
    fn junk_is_ignored() {
        let path = temp_path("junk");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        for junk in [
            "",
            "{",
            r#"{"v":2,"episode":1,"position_seconds":1,"volume":5}"#,
            r#"{"v":1,"episode":"x","position_seconds":1,"volume":5}"#,
        ] {
            std::fs::write(&path, junk).unwrap();
            assert_eq!(load(&path), None, "{junk}");
        }
        // Optional fields may be missing.
        std::fs::write(
            &path,
            r#"{"v":1,"episode":3,"position_seconds":1.5,"volume":5}"#,
        )
        .unwrap();
        assert_eq!(load(&path).unwrap().episode, 3);
        std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap()).unwrap();
    }

    #[test]
    fn resumes_a_little_before_the_saved_position() {
        let list = [episode(80), episode(79), episode(78)];
        let at = |n, pos| Saved::new(&episode(n), pos, 50);
        assert_eq!(resume_point(&at(78, 1390.), &list), Some((2, 1387.)));
        assert_eq!(resume_point(&at(80, 2.), &list), Some((0, 0.)));
        assert_eq!(
            resume_point(&at(12, 99.), &list),
            None,
            "gone from the feed"
        );
    }

    #[test]
    fn values_are_kept_in_range() {
        let s = Saved::new(&episode(1), -5., 400);
        assert_eq!((s.position_seconds, s.volume), (0., 100));
    }
}
