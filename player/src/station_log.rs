//! The LOG kept for two days: every line the station says is appended to
//! `$RADIO_HOME/logs/player-log.jsonl` (`{"at": rfc3339, "text": ...}`,
//! one per line), and the last 48 hours are read back at start (older
//! lines are dropped from the file then).

use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, TimeDelta, Utc};

/// How long a line is kept.
pub const KEEP: TimeDelta = TimeDelta::hours(48);

/// `$RADIO_HOME/logs/player-log.jsonl`.
pub fn default_path() -> PathBuf {
    crate::home::radio_home()
        .join("logs")
        .join("player-log.jsonl")
}

/// Appends one line (creates the folder and file).
pub fn append(path: &Path, at: DateTime<Local>, text: &str) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let line = serde_json::json!({"at": at.to_rfc3339(), "text": text}).to_string();
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{line}");
    }
}

/// The lines of the last 48 hours before `now`, oldest first. When the
/// file holds older (or unreadable) lines, it is rewritten without them
/// (`.tmp`, then rename).
pub fn load(path: &Path, now: DateTime<Utc>) -> Vec<(DateTime<Local>, String)> {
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
                Some((at.with_timezone(&Local), v["text"].as_str()?.to_string()))
            });
        match line {
            Some((at, text)) if at.with_timezone(&Utc) >= from => {
                kept_raw.push_str(raw);
                kept_raw.push('\n');
                kept.push((at, text));
            }
            _ => dropped = true,
        }
    }
    if dropped {
        let _ = crate::home::write_atomically(path, kept_raw.as_bytes());
    }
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
    fn no_file_is_an_empty_log() {
        let dir = home("none");
        assert!(load(&dir.join("logs/player-log.jsonl"), Utc::now()).is_empty());
        assert!(!dir.exists(), "loading creates nothing");
    }
}
