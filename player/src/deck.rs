//! The three mpvs: one for the music, one for what airs over it, and one
//! for the radio static of the break-in (PFX). The deck
//! carries out the [`Out`]s of the [`Station`](crate::station::Station)
//! and reports mpv's verdict on every filter change.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use anyhow::{Context as _, Result};
use serde_json::{Value, json};

use crate::app::Command;
use crate::mpv::{Event, FilterCommand, Options, Player};
use crate::station::Out;
use crate::transition;

pub struct Deck {
    pub music: Player,
    pub segment: Player,
    /// The radio-static bed (a lavfi source), idle between breaks.
    /// Started [`NOISE_WARMUP`] after the others (or at the first break,
    /// if that comes sooner), so three mpvs never boot at once.
    noise: Arc<Mutex<Option<Player>>>,
    noise_options: Options,
    /// The time-shift's music and jingle mpvs, started at the first replay
    /// (and quit when the listener is live again).
    replay: Mutex<Option<(Player, Player)>>,
    /// The segment mpv's filter verdicts are waited for (headless runs and
    /// tests: their logs keep order). False in the TUI: the commands go
    /// out at once and their verdicts are logged when they come, so the
    /// screen never waits for mpv.
    pub wait_verdicts: bool,
}

/// When the static mpv starts on its own.
pub const NOISE_WARMUP: Duration = Duration::from_secs(1);

/// Starts an mpv for the static. Its events are not needed (the static
/// has no end and the station drives it by volume alone), but they must
/// be read: the reader thread stops, and with it mpv's replies, once
/// nobody listens.
fn start_noise(options: &Options) -> Result<Player> {
    let (noise, events) = Player::start(options).context("the static mpv")?;
    std::thread::Builder::new()
        .name("radio-mpv-static".into())
        .spawn(move || for _ in events {})?;
    Ok(noise)
}

/// Both mpvs' events.
pub struct Events {
    pub music: Receiver<Event>,
    pub segment: Receiver<Event>,
}

impl Deck {
    pub fn start(options: &Options) -> Result<(Self, Events)> {
        let (music, music_events) = Player::start(options)?;
        let (segment, segment_events) = Player::start(options).context("the segment mpv")?;
        let noise: Arc<Mutex<Option<Player>>> = Arc::default();
        let noise_options = Options {
            mpv: options.mpv.clone(),
            ao: options.ao.clone(),
        };
        {
            let noise = Arc::downgrade(&noise);
            let options = Options {
                mpv: options.mpv.clone(),
                ao: options.ao.clone(),
            };
            std::thread::Builder::new()
                .name("radio-static-warmup".into())
                .spawn(move || {
                    std::thread::sleep(NOISE_WARMUP);
                    // Gone: the deck was dropped.
                    let Some(noise) = noise.upgrade() else { return };
                    let mut slot = noise.lock().unwrap_or_else(|e| e.into_inner());
                    if slot.is_none() {
                        *slot = start_noise(&options).ok();
                    }
                })?;
        }
        Ok((
            Self {
                music,
                segment,
                noise,
                noise_options,
                replay: Mutex::new(None),
                wait_verdicts: true,
            },
            Events {
                music: music_events,
                segment: segment_events,
            },
        ))
    }

    /// The static mpv, started now if the warm-up has not yet.
    fn noise(&self) -> Result<MutexGuard<'_, Option<Player>>> {
        let mut slot = self.noise.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_none() {
            *slot = Some(start_noise(&self.noise_options)?);
        }
        Ok(slot)
    }

    /// Runs `f` on the static mpv.
    fn with_noise<T>(&self, f: impl FnOnce(&Player) -> Result<T>) -> Result<T> {
        let slot = self.noise()?;
        f(slot.as_ref().expect("started"))
    }

    /// The static mpv's process id, once it runs.
    pub fn noise_pid(&self) -> Option<u32> {
        self.noise
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(Player::pid)
    }

    /// A property of the static mpv (for tests and the headless checks).
    pub fn noise_property(&self, name: &str) -> Result<Value> {
        self.with_noise(|n| n.get_property(name))
    }

    /// Carries out `out`. Returns false for Quit. Filter verdicts and
    /// errors are added to `logs` as JSON lines.
    pub fn run(&self, out: &Out, logs: &mut Vec<Value>) -> Result<bool> {
        let r = self.run_one(out, logs);
        logs.extend(self.segment.late_verdicts());
        for (name, p) in [("music", &self.music), ("segment", &self.segment)] {
            if p.take_restarted() {
                logs.push(json!({"event": "mpv_restarted", "mpv": "restarted", "which": name}));
            }
        }
        r
    }

    fn run_one(&self, out: &Out, logs: &mut Vec<Value>) -> Result<bool> {
        match out {
            Out::Music(Command::Quit) => return Ok(false),
            Out::Music(c) => run_music(&self.music, c)?,
            Out::MusicVolume(v) => self.music.set_volume_f(*v)?,
            Out::SegmentPlay {
                path,
                graph,
                volume,
            } => {
                let what = json!({
                    "event": "filter",
                    "op": if graph.is_some() { "set" } else { "clear" },
                });
                if self.wait_verdicts {
                    let mut v = what;
                    v["mpv"] = json!(self.segment.set_filter(graph.as_deref())?);
                    logs.push(v);
                } else {
                    self.segment.set_filter_later(graph.as_deref(), what)?;
                }
                self.segment.set_volume_f(*volume)?;
                self.segment.play(&path.display().to_string())?;
            }
            Out::SegmentFilter(commands) => {
                for c in commands {
                    let what = json!({
                        "event": "filter",
                        "op": "command",
                        "target": c.target,
                        "command": c.command,
                        "argument": c.argument,
                    });
                    if self.wait_verdicts {
                        let mut v = what;
                        v["mpv"] = json!(self.segment.filter_command(c)?);
                        logs.push(v);
                    } else {
                        self.segment.filter_command_later(c, what)?;
                    }
                }
            }
            Out::SegmentGraph(graph) => {
                let what = json!({"event": "filter", "op": "rebuild"});
                if self.wait_verdicts {
                    let mut v = what;
                    v["mpv"] = json!(self.segment.set_filter(Some(graph))?);
                    logs.push(v);
                } else {
                    self.segment.set_filter_later(Some(graph), what)?;
                }
            }
            Out::SegmentPause(p) => self.segment.set_paused(*p)?,
            Out::SegmentVolume(v) => self.segment.set_volume_f(*v)?,
            Out::SegmentSeek(t) => self.segment.seek_to(*t)?,
            Out::SegmentStop => self.segment.stop()?,
            // The static's commands never wait for mpv's reply, so the
            // loop never stalls (not even on an mpv still starting); mpv
            // runs them in order. `af` reads back the graph it took.
            Out::StaticStart => self.with_noise(|n| {
                n.set_volume_f(0.)?;
                n.set_filter_nowait(&transition::sweep_filter())?;
                n.play(&static_url())
            })?,
            Out::StaticVolume(v) => self.with_noise(|n| n.set_volume_f(*v))?,
            Out::StaticSweep(v) => {
                let c = FilterCommand {
                    target: "volume@sweep".into(),
                    command: "volume".into(),
                    argument: format!("{v:.3}"),
                };
                self.with_noise(|n| n.filter_command_nowait(&c))?;
            }
            Out::StaticStop => self.with_noise(Player::stop)?,
            Out::Log(_) => {}
            Out::Replay(r) => self.run_replay(r)?,
        }
        Ok(true)
    }
}

impl Deck {
    /// The replay mpvs: started on first use (their events are not needed,
    /// but are read so mpv's replies keep flowing).
    fn run_replay(&self, r: &crate::replay::ROut) -> Result<()> {
        use crate::replay::ROut;
        let mut slot = self.replay.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(r, ROut::Close) {
            // Quitting waits for each mpv to go: not on the UI thread.
            if let Some(pair) = slot.take() {
                std::thread::spawn(move || drop(pair));
            }
            return Ok(());
        }
        if slot.is_none() {
            if matches!(r, ROut::MusicStop | ROut::JingleStop | ROut::MusicVolume(_)) {
                return Ok(());
            }
            let start = || -> Result<Player> {
                let (p, events) = Player::start(&self.noise_options).context("a replay mpv")?;
                std::thread::Builder::new()
                    .name("radio-mpv-replay".into())
                    .spawn(move || for _ in events {})?;
                Ok(p)
            };
            *slot = Some((start()?, start()?));
        }
        let (music, jingle) = slot.as_ref().expect("started");
        match r {
            ROut::Music { url, start } => {
                music.play_from(&crate::music_cache::local_or_fetch(url), *start)?
            }
            ROut::MusicVolume(v) => music.set_volume_f(*v)?,
            ROut::MusicStop => music.stop()?,
            ROut::Jingle {
                path,
                start,
                graph,
                volume,
            } => {
                jingle.set_filter(graph.as_deref())?;
                jingle.set_volume_f(*volume)?;
                jingle.play_from(&path.display().to_string(), *start)?;
            }
            ROut::JingleStop => jingle.stop()?,
            ROut::Close => {}
        }
        Ok(())
    }
}

/// The static bed as an mpv URL.
pub fn static_url() -> String {
    format!("av://lavfi:{}", transition::static_source())
}

pub fn run_music(player: &Player, command: &Command) -> Result<()> {
    match command {
        Command::Play { url, start } => {
            player.play_from(&crate::music_cache::local_or_fetch(url), *start)
        }
        Command::SeekTo(t) => player.seek_to(*t),
        Command::SetPaused(p) => player.set_paused(*p),
        Command::SetVolume(v) => player.set_volume(*v),
        Command::Quit => Ok(()),
    }
}

/// How long a track's preview command may take to render.
pub const PREVIEW_TIMEOUT: Duration = Duration::from_secs(120);

/// A preview that finished: the track, and the audio file it printed.
pub type PreviewResult = (String, Result<PathBuf, String>);

/// Runs a preview command on a thread; the result arrives on `tx`. The
/// command prints the audio's path (its last non-empty line).
pub fn spawn_preview(track: String, argv: Vec<String>, tx: Sender<PreviewResult>) {
    std::thread::spawn(move || {
        let result = run_preview(&argv);
        let _ = tx.send((track, result));
    });
}

fn run_preview(argv: &[String]) -> Result<PathBuf, String> {
    let (program, args) = argv.split_first().ok_or("an empty preview command")?;
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = crate::settings::run_captured(program.as_ref(), &args, PREVIEW_TIMEOUT)
        .map_err(|e| format!("{e:#}"))?;
    let line = out
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .ok_or("the preview printed no audio path")?;
    let path = PathBuf::from(line);
    if path.is_file() {
        Ok(path)
    } else {
        Err(format!("the preview printed `{line}`, which is not a file"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_prints_its_audio_path() {
        let dir = crate::settings::tests::temp_dir("preview");
        let audio = dir.join("p.m4a");
        std::fs::write(&audio, b"x").unwrap();
        let ok = vec![
            "/bin/sh".into(),
            "-c".into(),
            format!("echo rendering; echo '{}'; echo", audio.display()),
        ];
        assert_eq!(run_preview(&ok), Ok(audio.clone()));
        let missing = vec!["/bin/echo".into(), "/nope/x.wav".into()];
        assert!(run_preview(&missing).unwrap_err().contains("not a file"));
        let failing = vec!["/bin/sh".into(), "-c".into(), "exit 4".into()];
        assert!(run_preview(&failing).unwrap_err().contains("failed"));
        let (tx, rx) = std::sync::mpsc::channel();
        spawn_preview("voice".into(), ok, tx);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            ("voice".into(), Ok(audio))
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
