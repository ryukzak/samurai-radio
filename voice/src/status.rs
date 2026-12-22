//! `$RADIO_HOME/status/voice.status.json` (status v1), shared between the render loop and the
//! heartbeat/shutdown thread.

use crate::script::write_json_atomic;
use chrono::{Local, NaiveDate, SecondsFormat, Utc};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Starting,
    Idle,
    Working,
    Error,
    Stopped,
}

impl State {
    fn as_str(self) -> &'static str {
        match self {
            State::Starting => "starting",
            State::Idle => "idle",
            State::Working => "working",
            State::Error => "error",
            State::Stopped => "stopped",
        }
    }
}

#[derive(Debug)]
pub struct Status {
    pub state: State,
    /// Message for the states that are not computed (starting, error, stopped).
    pub note: String,
    pub current: Option<(String, Instant)>,
    pub queue: usize,
    pub rendered_today: u32,
    pub failed_today: u32,
    pub last_render_s: Option<f64>,
    /// `config.toml: reloaded 14:32:05` or what is wrong with it.
    pub config_note: Option<String>,
    /// Whether the TTS model is in memory now.
    pub model_loaded: bool,
    /// The process footprint in bytes, as last read.
    pub footprint: Option<u64>,
    day: NaiveDate,
}

impl Status {
    pub fn new(rendered_today: u32) -> Status {
        Status {
            state: State::Starting,
            note: "starting the voice worker".into(),
            current: None,
            queue: 0,
            rendered_today,
            failed_today: 0,
            last_render_s: None,
            config_note: None,
            model_loaded: false,
            footprint: None,
            day: Local::now().date_naive(),
        }
    }

    /// Reset the daily counters after local midnight.
    pub fn roll_day(&mut self) {
        let today = Local::now().date_naive();
        if today != self.day {
            self.day = today;
            self.rendered_today = 0;
            self.failed_today = 0;
        }
    }

    pub fn message(&self) -> String {
        let mut m = self.state_message();
        let gb = self.footprint.map(crate::memory::gb);
        match self.state {
            State::Working => {
                if let Some(g) = gb {
                    m = format!("{m} · {g}");
                }
            }
            State::Idle => {
                m = format!(
                    "{m} · model {}",
                    if self.model_loaded {
                        "loaded"
                    } else {
                        "unloaded"
                    }
                );
                if let Some(g) = gb {
                    m = format!("{m} · {g}");
                }
            }
            _ => {}
        }
        match &self.config_note {
            Some(n) => format!("{m}; {n}"),
            None => m,
        }
    }

    fn state_message(&self) -> String {
        match self.state {
            State::Working => match &self.current {
                Some((id, t)) => format!(
                    "rendering {id} ({} s), {} queued",
                    t.elapsed().as_secs(),
                    self.queue
                ),
                None => "working".into(),
            },
            State::Idle => format!("watching scripts/, {} rendered today", self.rendered_today),
            _ => self.note.clone(),
        }
    }

    pub fn to_json(&self) -> Value {
        let mut counters = Map::new();
        counters.insert("queue".into(), json!(self.queue));
        counters.insert("rendered_today".into(), json!(self.rendered_today));
        counters.insert("failed_today".into(), json!(self.failed_today));
        counters.insert("model_loaded".into(), json!(u8::from(self.model_loaded)));
        if let Some(f) = self.footprint {
            let gb = f as f64 / crate::memory::GB;
            counters.insert("footprint_gb".into(), json!((gb * 10.0).round() / 10.0));
        }
        if let Some(s) = self.last_render_s {
            counters.insert("last_render_s".into(), json!((s * 10.0).round() / 10.0));
        }
        let mut v = json!({
            "v": 1,
            "track": "voice",
            "state": self.state.as_str(),
            "message": self.message(),
            "updated_at": Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
            "pid": std::process::id(),
            "counters": counters,
        });
        if let (Some((id, _)), State::Working) = (&self.current, self.state) {
            v["current"] = json!(id);
        }
        v
    }
}

/// The status plus where it is written.
#[derive(Clone)]
pub struct Shared {
    pub path: PathBuf,
    pub inner: Arc<Mutex<Status>>,
}

impl Shared {
    pub fn new(home: &Path, rendered_today: u32) -> Shared {
        Shared {
            path: home.join("status").join("voice.status.json"),
            inner: Arc::new(Mutex::new(Status::new(rendered_today))),
        }
    }

    /// Change the status and write it. "stopped" is final: later updates are ignored, so the
    /// render loop cannot overwrite it while the process exits.
    pub fn update(&self, f: impl FnOnce(&mut Status)) {
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if s.state == State::Stopped {
            return;
        }
        f(&mut s);
        s.roll_day();
        self.write_locked(&s);
    }

    fn write_locked(&self, s: &Status) {
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = write_json_atomic(&self.path, &s.to_json()) {
            crate::log(&format!("status: {e:#}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_shape_per_state() {
        let mut s = Status::new(2);
        let j = s.to_json();
        assert_eq!(j["state"], "starting");
        assert_eq!(j["track"], "voice");
        assert_eq!(j["counters"]["rendered_today"], 2);
        assert!(j.get("current").is_none());
        s.state = State::Working;
        s.queue = 3;
        s.current = Some(("fx-001-breaking".into(), Instant::now()));
        let j = s.to_json();
        assert_eq!(j["current"], "fx-001-breaking");
        assert_eq!(j["message"], "rendering fx-001-breaking (0 s), 3 queued");
        s.footprint = Some(3_435_973_837);
        s.model_loaded = true;
        let j = s.to_json();
        assert_eq!(
            j["message"],
            "rendering fx-001-breaking (0 s), 3 queued · 3.2 GB"
        );
        assert_eq!(j["counters"]["footprint_gb"], 3.2);
        assert_eq!(j["counters"]["model_loaded"], 1);
        s.footprint = None;
        s.model_loaded = false;
        s.state = State::Idle;
        s.last_render_s = Some(12.345);
        let j = s.to_json();
        assert!(j.get("current").is_none());
        assert_eq!(j["counters"]["last_render_s"], 12.3);
        assert_eq!(
            j["message"],
            "watching scripts/, 2 rendered today · model unloaded"
        );
        s.footprint = Some(107_374_182);
        assert_eq!(
            s.to_json()["message"],
            "watching scripts/, 2 rendered today · model unloaded · 0.1 GB"
        );
        assert_eq!(s.to_json()["counters"]["model_loaded"], 0);
        s.footprint = None;
        assert!(j["updated_at"].as_str().unwrap().ends_with('Z'));
        s.config_note =
            Some("config.toml: line 3: expected `=`; keeping the last good values".into());
        assert_eq!(
            s.to_json()["message"],
            "watching scripts/, 2 rendered today · model unloaded; config.toml: line 3: expected `=`; keeping the last good values"
        );
    }
}
