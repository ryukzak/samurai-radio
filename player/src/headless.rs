//! `radio-player --headless`: plays without a UI, prints every player
//! event as a JSON line, and reports whether the position advanced. It
//! drives the same [`App`] as the TUI, so episodes advance on their own,
//! and `--seek-test` presses → then ← and reports where each seek landed.

use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use anyhow::Result;
use serde_json::{Value, json};

use crate::app::{App, Command, Key};
use crate::mpv::{End, Event, Options, Player};
use crate::playlist::SEEK_STEP;

/// What a headless run does.
pub struct Plan {
    /// Play this long at most (the seek test stops sooner when it is done).
    pub seconds: f64,
    /// Start the first episode here, in seconds.
    pub start: f64,
    /// After a second of play, seek +30 s, then −30 s, and report.
    pub seek_test: bool,
    /// Save the resume point here (every 10 s and at the end).
    pub state_path: Option<PathBuf>,
    /// Extra facts for the first line (episode number, title...).
    pub about: Value,
}

/// A seek lands within this many seconds of its target, or the test fails.
pub const SEEK_TOLERANCE: f64 = 2.;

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

/// Where the seek test is.
enum SeekTest {
    Off,
    /// Waiting for a second of play before the first seek.
    Warming {
        since: Option<Instant>,
    },
    /// Seek number `index` was sent; waiting for mpv to land it.
    Seeking {
        index: usize,
        delta: f64,
        from: f64,
        target: f64,
        sent: Instant,
        landed: Option<Instant>,
    },
    Done,
}

/// The seeks the test makes, in order.
const SEEKS: [f64; 2] = [SEEK_STEP, -SEEK_STEP];
/// How long a seek may take (a stream may have to reconnect).
const SEEK_TIMEOUT: Duration = Duration::from_secs(20);
/// After mpv restarts playback, wait this long before reading the position.
const SETTLE: Duration = Duration::from_millis(300);

fn round3(x: f64) -> f64 {
    (x * 1000.).round() / 1000.
}

/// Plays `app`'s current episode from `plan.start`, writing JSON lines to
/// `out`. Returns the exit verdict: the position advanced (and, with the
/// seek test, every seek landed within [`SEEK_TOLERANCE`]).
pub fn run(options: &Options, mut app: App, plan: &Plan, out: &mut impl Write) -> Result<bool> {
    let started = Instant::now();
    let line = |out: &mut dyn Write, mut value: Value| -> Result<()> {
        value["t"] = json!((started.elapsed().as_millis() as f64) / 1000.);
        writeln!(out, "{value}")?;
        out.flush()?;
        Ok(())
    };
    let (player, events) = Player::start(options)?;
    let first_command = app.start(plan.start);
    let mut first = json!({
        "event": "started",
        "mpv_pid": player.pid(),
        "url": app.episode().url,
        "start_at": round3(plan.start),
        "volume": app.volume,
    });
    if let Value::Object(about) = &plan.about {
        for (k, v) in about {
            first[k] = v.clone();
        }
    }
    line(out, first)?;
    player.set_volume(app.volume)?;
    execute(&player, &first_command)?;

    let deadline = started + Duration::from_secs_f64(plan.seconds.max(0.));
    let mut progress = Progress::default();
    let mut stop_reason = "time";
    let mut exited = false;
    let mut test = if plan.seek_test {
        SeekTest::Warming { since: None }
    } else {
        SeekTest::Off
    };
    let mut seeks_ok = true;
    let mut last_save = Instant::now();
    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        // Seek test steps.
        match &mut test {
            SeekTest::Warming { since: Some(since) }
                if since.elapsed() >= Duration::from_secs(1) =>
            {
                test = start_seek(&mut app, &player, 0)?;
            }
            SeekTest::Seeking {
                index,
                delta,
                from,
                target,
                sent,
                landed,
            } => {
                let settled = landed.is_some_and(|at| at.elapsed() >= SETTLE);
                let timed_out = sent.elapsed() >= SEEK_TIMEOUT;
                if settled || timed_out {
                    let position = if settled { player.time_pos() } else { None };
                    let ok = position.is_some_and(|p| (p - *target).abs() <= SEEK_TOLERANCE);
                    seeks_ok &= ok;
                    line(
                        out,
                        json!({
                            "event": "seek",
                            "delta": delta,
                            "from": round3(*from),
                            "target": round3(*target),
                            "landed": position.map(round3),
                            "ok": ok,
                        }),
                    )?;
                    let next = *index + 1;
                    test = if next < SEEKS.len() && ok {
                        start_seek(&mut app, &player, next)?
                    } else {
                        SeekTest::Done
                    };
                }
            }
            SeekTest::Done => {
                stop_reason = "seek-test";
                break;
            }
            _ => {}
        }
        if let Some(path) = &plan.state_path
            && last_save.elapsed() >= crate::tui::SAVE_EVERY
        {
            save(&app, &player, path);
            last_save = Instant::now();
        }

        let wait = deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(100));
        let event = match events.recv_timeout(wait) {
            Ok(event) => event,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                exited = true;
                stop_reason = "mpv-gone";
                break;
            }
        };
        line(out, event.to_json())?;
        let from_episode = app.episode().number;
        if let Some(command) = app.apply(&event) {
            if let Command::Play { url, .. } = &command {
                line(
                    out,
                    json!({
                        "event": "advance",
                        "from": from_episode,
                        "to": app.episode().number,
                        "url": url,
                    }),
                )?;
            }
            execute(&player, &command)?;
        }
        match event {
            Event::Position(s) => progress.see(s),
            Event::Playing => match &mut test {
                SeekTest::Warming { since } => {
                    since.get_or_insert_with(Instant::now);
                }
                SeekTest::Seeking { landed, .. } => {
                    landed.get_or_insert_with(Instant::now);
                }
                _ => {}
            },
            Event::Ended(End::Stopped) => {}
            // A feed episode that finished moves on (handled by the app);
            // a single URL, or a failure, ends the run.
            Event::Ended(End::Finished) if !app.single_url => {}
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
    if let Some(path) = &plan.state_path {
        save(&app, &player, path);
    }
    let episode = (!app.single_url).then(|| app.episode().number);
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
    let mut summary = json!({
        "event": "summary",
        "stopped_by": stop_reason,
        "first_position": progress.first,
        "last_position": progress.last.map(round3),
        "advanced": advanced,
        "episode": episode,
    });
    let mut verdict = advanced;
    if plan.seek_test {
        let complete = matches!(test, SeekTest::Done) && seeks_ok;
        summary["seeks_ok"] = json!(complete);
        verdict &= complete;
    }
    line(out, summary)?;
    Ok(verdict)
}

/// Presses → or ← for seek number `index` of the test.
fn start_seek(app: &mut App, player: &Player, index: usize) -> Result<SeekTest> {
    let delta = SEEKS[index];
    let from = player.time_pos().unwrap_or(app.position);
    let key = if delta > 0. { Key::Forward } else { Key::Back };
    let Some(Command::SeekTo(target)) = app.key(key, Some(from), 1) else {
        return Ok(SeekTest::Done);
    };
    player.seek_to(target)?;
    Ok(SeekTest::Seeking {
        index,
        delta,
        from,
        target,
        sent: Instant::now(),
        landed: None,
    })
}

fn execute(player: &Player, command: &Command) -> Result<()> {
    match command {
        Command::Play { url, start } => player.play_from(url, *start),
        Command::SeekTo(t) => player.seek_to(*t),
        Command::SetPaused(p) => player.set_paused(*p),
        Command::SetVolume(v) => player.set_volume(*v),
        Command::Quit => Ok(()),
    }
}

fn save(app: &App, player: &Player, path: &std::path::Path) {
    if let Some(saved) = app.snapshot(player.time_pos())
        && let Err(e) = crate::state::save(path, &saved)
    {
        eprintln!("radio-player: {e:#}");
    }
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
