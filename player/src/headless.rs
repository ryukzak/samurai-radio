//! `radio-player --headless`: plays for a few seconds, prints every player
//! event as a JSON line, and reports whether the position advanced.

use std::io::Write;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use anyhow::Result;
use serde_json::{Value, json};

use crate::mpv::{End, Event, Options, Player};

/// What headless mode plays.
pub struct Track {
    pub url: String,
    /// Extra facts for the first line (episode number, title...).
    pub about: Value,
}

/// Tracks whether the position moved.
#[derive(Default, Debug)]
pub struct Progress {
    pub first: Option<f64>,
    pub last: Option<f64>,
    pub max: Option<f64>,
}

impl Progress {
    pub fn see(&mut self, seconds: f64) {
        self.first.get_or_insert(seconds);
        self.last = Some(seconds);
        self.max = Some(self.max.map_or(seconds, |m| m.max(seconds)));
    }
    pub fn advanced(&self) -> bool {
        matches!((self.first, self.max), (Some(first), Some(max)) if max > first)
    }
}

/// Plays `track` for at most `seconds` (less if it ends), writing JSON
/// lines to `out`. True if the position advanced.
pub fn run(options: &Options, track: &Track, seconds: f64, out: &mut impl Write) -> Result<bool> {
    let started = Instant::now();
    let line = |out: &mut dyn Write, mut value: Value| -> Result<()> {
        value["t"] = json!((started.elapsed().as_millis() as f64) / 1000.);
        writeln!(out, "{value}")?;
        out.flush()?;
        Ok(())
    };
    let (player, events) = Player::start(options)?;
    let mut first = json!({"event": "started", "mpv_pid": player.pid(), "url": track.url});
    if let Value::Object(about) = &track.about {
        for (k, v) in about {
            first[k] = v.clone();
        }
    }
    line(out, first)?;
    player.play(&track.url)?;

    let deadline = started + Duration::from_secs_f64(seconds.max(0.));
    let mut progress = Progress::default();
    let mut stop_reason = "time";
    let mut exited = false;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        let event = match events.recv_timeout(left) {
            Ok(event) => event,
            Err(RecvTimeoutError::Timeout) => break,
            Err(RecvTimeoutError::Disconnected) => {
                exited = true;
                stop_reason = "mpv-gone";
                break;
            }
        };
        line(out, event.to_json())?;
        match event {
            Event::Position(s) => progress.see(s),
            Event::Ended(End::Stopped) => {}
            Event::Ended(_) => {
                stop_reason = "ended";
                break;
            }
            Event::Exited(_) => {
                exited = true;
                stop_reason = "mpv-gone";
                break;
            }
            _ => {}
        }
    }
    drop(player);
    // Report mpv's exit, so a reader can see it did not outlive us.
    if !exited {
        let wait_until = Instant::now() + Duration::from_secs(3);
        while let Ok(event) =
            events.recv_timeout(wait_until.saturating_duration_since(Instant::now()))
        {
            if let Event::Exited(_) = event {
                line(out, event.to_json())?;
                break;
            }
        }
    }
    let advanced = progress.advanced();
    line(
        out,
        json!({
            "event": "summary",
            "stopped_by": stop_reason,
            "first_position": progress.first,
            "last_position": progress.last.map(|s| (s * 1000.).round() / 1000.),
            "advanced": advanced,
        }),
    )?;
    Ok(advanced)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_needs_movement() {
        let mut p = Progress::default();
        assert!(!p.advanced());
        p.see(0.0);
        assert!(!p.advanced());
        p.see(0.0);
        assert!(!p.advanced());
        p.see(1.02);
        assert!(p.advanced());
    }
}
