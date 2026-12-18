//! The three mpvs: one for the music, one for what airs over it, and one
//! for the radio static of the break-in (PFX). The deck
//! carries out the [`Out`]s of the [`Station`](crate::station::Station)
//! and reports mpv's verdict on every filter change.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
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
    pub noise: Player,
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
        // Its events are not needed (the static has no end and the station
        // drives it by volume alone), but they must be read: the reader
        // thread stops, and with it mpv's replies, once nobody listens.
        let (noise, noise_events) = Player::start(options).context("the static mpv")?;
        std::thread::Builder::new()
            .name("radio-mpv-static".into())
            .spawn(move || for _ in noise_events {})?;
        Ok((
            Self {
                music,
                segment,
                noise,
            },
            Events {
                music: music_events,
                segment: segment_events,
            },
        ))
    }

    /// Carries out `out`. Returns false for Quit. Filter verdicts and
    /// errors are added to `logs` as JSON lines.
    pub fn run(&self, out: &Out, logs: &mut Vec<Value>) -> Result<bool> {
        match out {
            Out::Music(Command::Quit) => return Ok(false),
            Out::Music(c) => run_music(&self.music, c)?,
            Out::MusicVolume(v) => self.music.set_volume_f(*v)?,
            Out::SegmentPlay {
                path,
                graph,
                volume,
            } => {
                let verdict = self.segment.set_filter(graph.as_deref())?;
                logs.push(json!({
                    "event": "filter",
                    "op": if graph.is_some() { "set" } else { "clear" },
                    "mpv": verdict,
                }));
                self.segment.set_volume_f(*volume)?;
                self.segment.play(&path.display().to_string())?;
            }
            Out::SegmentFilter(commands) => {
                for c in commands {
                    let verdict = self.segment.filter_command(c)?;
                    logs.push(json!({
                        "event": "filter",
                        "op": "command",
                        "target": c.target,
                        "command": c.command,
                        "argument": c.argument,
                        "mpv": verdict,
                    }));
                }
            }
            Out::SegmentGraph(graph) => {
                let verdict = self.segment.set_filter(Some(graph))?;
                logs.push(json!({"event": "filter", "op": "rebuild", "mpv": verdict}));
            }
            Out::SegmentPause(p) => self.segment.set_paused(*p)?,
            Out::SegmentVolume(v) => self.segment.set_volume_f(*v)?,
            Out::StaticStart => {
                self.noise.set_volume_f(0.)?;
                let verdict = self.noise.set_filter(Some(&transition::sweep_filter()))?;
                logs.push(json!({"event": "filter", "op": "static", "mpv": verdict}));
                self.noise.play(&static_url())?;
            }
            Out::StaticVolume(v) => self.noise.set_volume_f(*v)?,
            Out::StaticSweep(v) => {
                let c = FilterCommand {
                    target: "volume@sweep".into(),
                    command: "volume".into(),
                    argument: format!("{v:.3}"),
                };
                let verdict = self.noise.filter_command(&c)?;
                if verdict != "success" {
                    logs.push(json!({"event": "filter", "op": "sweep", "mpv": verdict}));
                }
            }
            Out::StaticStop => self.noise.stop()?,
            Out::Log(_) => {}
        }
        Ok(true)
    }
}

/// The static bed as an mpv URL.
pub fn static_url() -> String {
    format!("av://lavfi:{}", transition::static_source())
}

pub fn run_music(player: &Player, command: &Command) -> Result<()> {
    match command {
        Command::Play { url, start } => player.play_from(url, *start),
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
