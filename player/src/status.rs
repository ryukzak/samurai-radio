//! What the other tracks' status files say (`status/*.status.json`), read
//! once per tick by the event loop into state the screens draw from, so
//! drawing never touches the disk.

use std::path::Path;

use chrono::{DateTime, Utc};

use crate::timefmt;

/// The STATION panel's lines, as last read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Status {
    /// The live station's update line ([`update_line`]); None when its
    /// supervisor is not running.
    pub update: Option<(String, bool)>,
    /// The writer's line ([`worker_line`]).
    pub writer: (String, bool),
    /// The voice's line ([`worker_line`]).
    pub voice: (String, bool),
}

impl Status {
    /// Reads every status file under `home` as of `now`.
    pub fn read(home: &Path, now: DateTime<Utc>) -> Self {
        Self {
            update: update_line(home, now),
            writer: worker_line(home, "writer", now),
            voice: worker_line(home, "voice", now),
        }
    }

    /// The line for `track` ("writer" or "voice").
    pub fn worker(&self, track: &str) -> &(String, bool) {
        if track == "writer" {
            &self.writer
        } else {
            &self.voice
        }
    }
}

/// One line per worker from `status/<track>.status.json` (or
/// `<track>.json`), else "ready (on demand)".
pub fn worker_line(home: &Path, track: &str, now: DateTime<Utc>) -> (String, bool) {
    let dir = home.join("status");
    let file = [format!("{track}.status.json"), format!("{track}.json")]
        .into_iter()
        .map(|n| dir.join(n))
        .find(|p| p.is_file());
    let Some(v) = file
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
    else {
        return ("ready (on demand)".into(), true);
    };
    let state = v["state"].as_str().unwrap_or("?");
    let message = match v["counters"]["queue"].as_u64() {
        Some(q) => {
            let m = v["message"].as_str().unwrap_or("");
            // The voice says ", N queued" itself; the queue is shown up front instead.
            let m = m
                .rsplit_once(", ")
                .filter(|(_, t)| t.ends_with(" queued"))
                .map_or(m, |(h, _)| h);
            format!("queue {q} · {m}")
        }
        None => v["message"].as_str().unwrap_or("").to_string(),
    };
    let age = v["updated_at"]
        .as_str()
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        .map(|t| (now - t.with_timezone(&Utc)).num_seconds());
    match age {
        Some(a) if a > 90 => (
            format!(
                "stale: {state} · {message} ({} ago)",
                timefmt::minutes_text(a as f64)
            ),
            false,
        ),
        Some(a) => (format!("{state} · {message} ({a} s ago)"), state != "error"),
        None => (format!("{state} · {message}"), state != "error"),
    }
}

/// The live station (make station): "on master a71ee43 since 14:33 · building 5d1c2e0…",
/// "error: build failed …". None when the station supervisor is not running.
pub fn update_line(home: &Path, now: DateTime<Utc>) -> Option<(String, bool)> {
    let bytes = std::fs::read(home.join("status/station.status.json")).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let state = v["state"].as_str().unwrap_or("?");
    if state == "stopped" {
        return None;
    }
    let message = v["message"].as_str().unwrap_or("");
    let since = std::fs::read(home.join("state/station.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .map(|s| {
            let commit: String = s["last_commit"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(7)
                .collect();
            let at = s["last_start"]
                .as_str()
                .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
                .map(timefmt::hm)
                .unwrap_or_default();
            format!("master {commit} since {at} · ")
        })
        .unwrap_or_default();
    let age = v["updated_at"]
        .as_str()
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        .map(|t| (now - t.with_timezone(&Utc)).num_seconds())
        .unwrap_or(0);
    let stale = if age > 300 {
        " (station not answering)"
    } else {
        ""
    };
    Some((
        format!("{since}{state} · {message}{stale}"),
        state != "error" && stale.is_empty(),
    ))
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
