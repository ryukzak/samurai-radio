//! What the other tracks' status files say (`status/*.status.json`), read
//! once per tick by the event loop into state the screens draw from, so
//! drawing never touches the disk.

use std::path::Path;

use chrono::{DateTime, Utc};

use crate::timefmt;

/// What the STATION panel needs from the status files, as last read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Status {
    /// The station supervisor's trouble (an error, or no word for 5 min):
    /// a short why. None when it is fine or not running.
    pub supervisor: Option<String>,
    /// The running build's commit (short): `state/player-build.json`, else
    /// the supervisor's `state/station.json`.
    pub build: Option<String>,
    /// The writer's trouble ([`worker_problem`]).
    pub writer: Option<String>,
    /// The voice's trouble ([`worker_problem`]).
    pub voice: Option<String>,
    /// Jingles the voice rendered today (`counters.rendered_today`).
    pub rendered_today: Option<u64>,
}

impl Status {
    /// Reads every status file under `home` as of `now`.
    pub fn read(home: &Path, now: DateTime<Utc>) -> Self {
        Self {
            supervisor: supervisor_problem(home, now),
            build: build_commit(home),
            writer: worker_problem(home, "writer", now),
            voice: worker_problem(home, "voice", now),
            rendered_today: read_json(&home.join("status/voice.status.json"))
                .and_then(|v| v["counters"]["rendered_today"].as_u64()),
        }
    }
}

fn read_json(path: &Path) -> Option<serde_json::Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// The running build: the commit the player last told about
/// (`state/player-build.json`), else the supervisor's last start.
pub fn build_commit(home: &Path) -> Option<String> {
    let state = home.join("state");
    let told = read_json(&state.join("player-build.json"))
        .and_then(|v| v["commit"].as_str().map(String::from));
    let started = || {
        read_json(&state.join("station.json"))
            .and_then(|v| v["last_commit"].as_str().map(String::from))
    };
    told.or_else(started)
        .filter(|c| !c.is_empty())
        .map(|c| c.chars().take(7).collect())
}

/// A worker's trouble from `status/<track>.status.json` (or
/// `<track>.json`): "error · why", or "stale · no word for 5 min". None
/// when there is no file (it runs on demand) or all is well.
pub fn worker_problem(home: &Path, track: &str, now: DateTime<Utc>) -> Option<String> {
    let dir = home.join("status");
    let v = [format!("{track}.status.json"), format!("{track}.json")]
        .into_iter()
        .find_map(|n| read_json(&dir.join(n)))?;
    let state = v["state"].as_str().unwrap_or("?");
    let message = v["message"].as_str().unwrap_or("");
    if state == "error" {
        return Some(format!("error · {}", short_why(message)));
    }
    if state == "stopped" {
        return None;
    }
    let age = age_of(&v, now)?;
    (age > 90).then(|| format!("stale · no word for {}", timefmt::minutes_text(age as f64)))
}

/// The station supervisor's trouble: its error, or no word for 5 min.
pub fn supervisor_problem(home: &Path, now: DateTime<Utc>) -> Option<String> {
    let v = read_json(&home.join("status/station.status.json"))?;
    let state = v["state"].as_str().unwrap_or("?");
    if state == "stopped" {
        return None;
    }
    if state == "error" {
        let message = v["message"].as_str().unwrap_or("");
        return Some(format!("error · {}", short_why(message)));
    }
    age_of(&v, now)
        .filter(|a| *a > 300)
        .map(|_| "the station supervisor is not answering".into())
}

fn age_of(v: &serde_json::Value, now: DateTime<Utc>) -> Option<i64> {
    v["updated_at"]
        .as_str()
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        .map(|t| (now - t.with_timezone(&Utc)).num_seconds())
}

/// A message, up to its first line break or ";", at most 80 characters.
fn short_why(message: &str) -> String {
    let first = message.split(['\n', ';']).next().unwrap_or("").trim();
    if first.is_empty() {
        "no reason given".into()
    } else {
        first.chars().take(80).collect()
    }
}

/// What `status/voice.status.json` says about the automatic voice worker.
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceWorker {
    /// Its state is `working` (not `idle`).
    pub working: bool,
    /// The script being voiced now.
    pub current: Option<String>,
    /// Seconds spent on it so far (from the worker's message).
    pub seconds: u64,
    /// Scripts waiting after it.
    pub queue: u64,
    /// How long its last render took (counters.last_render_s).
    pub last_render_s: Option<f64>,
    /// Scripts it could not voice today (counters.failed_today).
    pub failed_today: u64,
}

impl VoiceWorker {
    /// None when there is no worker, it stopped, failed, or its status is stale.
    pub fn read(home: &std::path::Path, now: chrono::DateTime<chrono::Utc>) -> Option<Self> {
        let bytes = std::fs::read(home.join("status/voice.status.json")).ok()?;
        let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        let state = v["state"].as_str()?;
        if !matches!(state, "working" | "idle") {
            return None;
        }
        let at = chrono::DateTime::parse_from_rfc3339(v["updated_at"].as_str()?).ok()?;
        if (now - at.with_timezone(&chrono::Utc)).num_seconds() > 90 {
            return None;
        }
        let message = v["message"].as_str().unwrap_or("");
        let seconds = message
            .split_once(" (")
            .and_then(|(_, t)| t.split_once(" s)"))
            .and_then(|(n, _)| n.trim().parse().ok())
            .unwrap_or(0);
        Some(Self {
            working: state == "working",
            current: v["current"]
                .as_str()
                .filter(|_| state == "working")
                .map(String::from),
            seconds,
            queue: v["counters"]["queue"].as_u64().unwrap_or(0),
            last_render_s: v["counters"]["last_render_s"].as_f64(),
            failed_today: v["counters"]["failed_today"].as_u64().unwrap_or(0),
        })
    }
}

#[cfg(test)]
mod voice_worker_tests {
    use super::VoiceWorker;

    fn write(home: &std::path::Path, body: &str) {
        std::fs::create_dir_all(home.join("status")).unwrap();
        std::fs::write(home.join("status/voice.status.json"), body).unwrap();
    }

    #[test]
    fn reads_a_fresh_working_worker_and_ignores_stale_or_stopped() {
        let home = std::env::temp_dir().join(format!("vw-{}", std::process::id()));
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-18T13:00:30Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        write(
            &home,
            r#"{"v":1,"track":"voice","state":"working","message":"rendering fx-007-news (16 s), 1 queued","updated_at":"2026-12-18T13:00:00Z","counters":{"queue":1,"last_render_s":34.6,"failed_today":2},"current":"fx-007-news"}"#,
        );
        assert_eq!(
            VoiceWorker::read(&home, now),
            Some(VoiceWorker {
                working: true,
                current: Some("fx-007-news".into()),
                seconds: 16,
                queue: 1,
                last_render_s: Some(34.6),
                failed_today: 2,
            })
        );
        let later = now + chrono::TimeDelta::seconds(120);
        assert_eq!(VoiceWorker::read(&home, later), None, "stale");
        write(
            &home,
            r#"{"v":1,"track":"voice","state":"stopped","message":"","updated_at":"2026-12-18T13:00:00Z"}"#,
        );
        assert_eq!(VoiceWorker::read(&home, now), None, "stopped");
        let _ = std::fs::remove_dir_all(&home);
    }
}

#[cfg(test)]
mod status_tests {
    use super::Status;

    #[test]
    fn the_build_and_troubles_are_read_plainly() {
        let home = std::env::temp_dir().join(format!("status-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-22T12:00:30Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        assert_eq!(
            Status::read(&home, now),
            Status::default(),
            "no files: all fine"
        );
        std::fs::create_dir_all(home.join("status")).unwrap();
        std::fs::create_dir_all(home.join("state")).unwrap();
        std::fs::write(
            home.join("state/station.json"),
            r#"{"last_commit":"673c8abda6c4823b","last_start":"2026-12-22T11:44:32Z"}"#,
        )
        .unwrap();
        std::fs::write(
            home.join("status/station.status.json"),
            r#"{"v":1,"state":"idle","message":"station: on air, watching master at 673c8abda","updated_at":"2026-12-22T12:00:00Z"}"#,
        )
        .unwrap();
        std::fs::write(
            home.join("status/voice.status.json"),
            r#"{"v":1,"state":"idle","message":"","updated_at":"2026-12-22T11:50:00Z","counters":{"rendered_today":20}}"#,
        )
        .unwrap();
        let s = Status::read(&home, now);
        assert_eq!(
            s.build.as_deref(),
            Some("673c8ab"),
            "the supervisor's start"
        );
        assert_eq!(s.supervisor, None, "watching master is not shown");
        assert_eq!(s.voice.as_deref(), Some("stale · no word for 11 min"));
        assert_eq!(s.rendered_today, Some(20));
        std::fs::write(
            home.join("state/player-build.json"),
            r#"{"commit":"5f5b9e0358706604","v":1}"#,
        )
        .unwrap();
        std::fs::write(
            home.join("status/station.status.json"),
            r#"{"v":1,"state":"error","message":"build failed; see logs","updated_at":"2026-12-22T12:00:00Z"}"#,
        )
        .unwrap();
        let s = Status::read(&home, now);
        assert_eq!(s.build.as_deref(), Some("5f5b9e0"), "the last told build");
        assert_eq!(s.supervisor.as_deref(), Some("error · build failed"));
        let _ = std::fs::remove_dir_all(&home);
    }
}
