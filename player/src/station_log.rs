//! The LOG kept for two days: every line the station says, and the story
//! lines of the writer and the voice, are appended to
//! `$RADIO_HOME/logs/player-log.jsonl` (`{"at": rfc3339, "source":
//! "player|writer|voice", "text": ...}`, one per line; an old line without
//! `source` is the player's), and the last 48 hours are read back at start
//! (older lines are dropped from the file then).

use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, TimeDelta, Utc};

/// How long a line is kept.
pub const KEEP: TimeDelta = TimeDelta::hours(48);

/// Which part of the station a log line is about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Source {
    #[default]
    Player,
    Writer,
    Voice,
}

impl Source {
    pub const ALL: [Source; 3] = [Source::Player, Source::Writer, Source::Voice];

    pub fn as_str(self) -> &'static str {
        match self {
            Source::Player => "player",
            Source::Writer => "writer",
            Source::Voice => "voice",
        }
    }

    /// "writer", "voice"; anything else (or nothing) is the player.
    pub fn parse(s: Option<&str>) -> Self {
        match s {
            Some("writer") => Source::Writer,
            Some("voice") => Source::Voice,
            _ => Source::Player,
        }
    }
}

/// `$RADIO_HOME/logs/player-log.jsonl`.
pub fn default_path() -> PathBuf {
    crate::home::radio_home()
        .join("logs")
        .join("player-log.jsonl")
}

/// Appends one player line (creates the folder and file).
pub fn append(path: &Path, at: DateTime<Local>, text: &str) {
    append_from(path, at, Source::Player, text);
}

/// Appends one line from `source` (creates the folder and file).
pub fn append_from(path: &Path, at: DateTime<Local>, source: Source, text: &str) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let line = serde_json::json!({"at": at.to_rfc3339(), "source": source.as_str(), "text": text})
        .to_string();
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{line}");
    }
}

/// Drops the lines older than 48 hours before `now` from the file (the
/// station does this every hour, not only at start).
pub fn prune(path: &Path, now: DateTime<Utc>) {
    let _ = load_all(path, now);
}

/// The player's lines of the last 48 hours before `now`, oldest first
/// ([`load_all`]).
pub fn load(path: &Path, now: DateTime<Utc>) -> Vec<(DateTime<Local>, String)> {
    load_all(path, now)
        .into_iter()
        .filter(|l| l.1 == Source::Player)
        .map(|(at, _, text)| (at, text))
        .collect()
}

/// Every line of the last 48 hours before `now`, oldest first (by time:
/// backfilled voice lines may be appended after newer ones). When the
/// file holds older (or unreadable) lines, it is rewritten without them
/// (`.tmp`, then rename).
pub fn load_all(path: &Path, now: DateTime<Utc>) -> Vec<(DateTime<Local>, Source, String)> {
    let Ok(body) = std::fs::read_to_string(path) else {
        return vec![];
    };
    let from = now - KEEP;
    let mut kept = vec![];
    let mut kept_raw = String::new();
    let mut dropped = false;
    for raw in body.lines().filter(|l| !l.trim().is_empty()) {
        let line = serde_json::from_str::<serde_json::Value>(raw)
            .ok()
            .and_then(|v| {
                let at = DateTime::parse_from_rfc3339(v["at"].as_str()?).ok()?;
                Some((
                    at.with_timezone(&Local),
                    Source::parse(v["source"].as_str()),
                    v["text"].as_str()?.to_string(),
                ))
            });
        match line {
            Some((at, source, text)) if at.with_timezone(&Utc) >= from => {
                kept_raw.push_str(raw);
                kept_raw.push('\n');
                kept.push((at, source, text));
            }
            _ => dropped = true,
        }
    }
    if dropped {
        let _ = crate::home::write_atomically(path, kept_raw.as_bytes());
    }
    kept.sort_by_key(|l| l.0);
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("station-log-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn lines_round_trip_and_older_than_48_h_are_pruned() {
        let dir = home("round");
        let path = dir.join("logs/player-log.jsonl");
        let now = Utc::now();
        let old = (now - TimeDelta::hours(50)).with_timezone(&Local);
        let yesterday = (now - TimeDelta::hours(20)).with_timezone(&Local);
        let recent = (now - TimeDelta::minutes(3)).with_timezone(&Local);
        append(&path, old, "too old");
        append(&path, yesterday, "yesterday's line");
        append(&path, recent, "a recent \"quoted\" line");
        let lines = load(&path, now);
        assert_eq!(
            lines.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>(),
            ["yesterday's line", "a recent \"quoted\" line"]
        );
        assert_eq!(lines[0].0.timestamp(), yesterday.timestamp(), "real times");
        let body = std::fs::read_to_string(&path).unwrap();
        assert!(!body.contains("too old"), "pruned from the file:\n{body}");
        assert_eq!(body.lines().count(), 2);
        assert!(!path.with_extension("jsonl.tmp").exists());
        // Appending goes on after a prune.
        append(&path, Local::now(), "after");
        assert_eq!(load(&path, now + TimeDelta::seconds(1)).len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_prune_while_running_drops_lines_that_aged_past_48_h() {
        let dir = home("prune");
        let path = dir.join("logs/player-log.jsonl");
        let now = Utc::now();
        append(
            &path,
            (now - TimeDelta::hours(47)).with_timezone(&Local),
            "aging",
        );
        append(&path, now.with_timezone(&Local), "fresh");
        // Two hours later (the station prunes every hour).
        prune(&path, now + TimeDelta::hours(2));
        let body = std::fs::read_to_string(&path).unwrap();
        assert!(!body.contains("aging") && body.contains("fresh"), "{body}");
        let left: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(left.len(), 1, "no tmp left: {left:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sources_round_trip_and_old_lines_are_the_players() {
        let dir = home("sources");
        let path = dir.join("logs/player-log.jsonl");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let now = Utc::now();
        let at = |m: i64| (now - TimeDelta::minutes(m)).with_timezone(&Local);
        std::fs::write(
            &path,
            format!(
                "{}\n",
                serde_json::json!({"at": at(9).to_rfc3339(), "text": "old"})
            ),
        )
        .unwrap();
        append_from(&path, at(5), Source::Voice, "v");
        append_from(&path, at(7), Source::Writer, "w");
        append(&path, at(1), "p");
        let all = load_all(&path, now);
        let got: Vec<(Source, &str)> = all.iter().map(|l| (l.1, l.2.as_str())).collect();
        assert_eq!(
            got,
            [
                (Source::Player, "old"),
                (Source::Writer, "w"),
                (Source::Voice, "v"),
                (Source::Player, "p")
            ],
            "by time"
        );
        assert_eq!(load(&path, now).len(), 2, "the player's own");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_file_is_an_empty_log() {
        let dir = home("none");
        assert!(load(&dir.join("logs/player-log.jsonl"), Utc::now()).is_empty());
        assert!(!dir.exists(), "loading creates nothing");
    }
}
