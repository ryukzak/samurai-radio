//! `mpv` as the station's player: one process, audio only, idle between
//! tracks, driven over its JSON IPC.
//!
//! The connection is a socket pair whose other end is mpv's stdin
//! (`--input-ipc-client=fd://0`): no socket file, and mpv quits when the
//! connection closes — when the [`Player`] is dropped, or when this process
//! exits or crashes (the kernel closes our end).
//!
//! Adapted from SuperGIT's `sg_radio` player (MIT licence, SuperGIT
//! authors): the socket-pair launch, the observed properties and the event
//! decoder follow it; this version uses std channels and plays plain URLs
//! and files (no yt-dlp).

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::Shutdown;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context as _, Result};
use serde_json::{Value, json};

/// What the player reports.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// mpv started opening a track.
    Loading,
    /// Audio is coming: the track opened, or a seek landed.
    Playing,
    Paused(bool),
    /// Waiting for the network in the middle of a track.
    Buffering(bool),
    /// The position in the track, in seconds: at most one a second.
    Position(f64),
    /// The track's length, in seconds, once mpv knows it.
    Duration(f64),
    Ended(End),
    /// An error mpv logged.
    Error(String),
    /// mpv is gone; its last words, if it said any.
    Exited(Option<String>),
}

/// Why a track stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// It played to the end.
    Finished,
    /// Another track replaced it, or playback stopped.
    Stopped,
    /// It could not be opened or played; mpv's reason.
    Failed(String),
}

impl Event {
    /// One JSON object, `{"event": "<name>", ...}`.
    pub fn to_json(&self) -> Value {
        match self {
            Event::Loading => json!({"event": "loading"}),
            Event::Playing => json!({"event": "playing"}),
            Event::Paused(p) => json!({"event": "paused", "paused": p}),
            Event::Buffering(b) => json!({"event": "buffering", "buffering": b}),
            Event::Position(s) => json!({"event": "position", "seconds": round3(*s)}),
            Event::Duration(s) => json!({"event": "duration", "seconds": round3(*s)}),
            Event::Ended(End::Finished) => json!({"event": "ended", "reason": "eof"}),
            Event::Ended(End::Stopped) => json!({"event": "ended", "reason": "stop"}),
            Event::Ended(End::Failed(why)) => {
                json!({"event": "ended", "reason": "error", "error": why})
            }
            Event::Error(message) => json!({"event": "error", "message": message}),
            Event::Exited(words) => json!({"event": "exited", "last_words": words}),
        }
    }
}

fn round3(x: f64) -> f64 {
    (x * 1000.).round() / 1000.
}

#[derive(Clone, Debug)]
pub struct Options {
    pub mpv: PathBuf,
    /// mpv's `--ao`: `null` for silence. None: mpv's default output.
    pub ao: Option<String>,
}

/// A running mpv. Dropping it quits mpv.
pub struct Player {
    socket: Mutex<UnixStream>,
    /// mpv's latest `time-pos`, unthrottled (positions in events come once
    /// a second); None while nothing plays.
    time_pos: Arc<Mutex<Option<f64>>>,
    child: Mutex<Option<Child>>,
    pid: std::sync::atomic::AtomicU32,
    next_request: AtomicU64,
    /// Requests waiting for mpv's reply, by request id.
    replies: Replies,
    /// How it was started, and where its events go: a dead mpv is started
    /// again (once) with these.
    options: Options,
    events: Sender<Event>,
    /// It was started again already (only once per player).
    restarted: std::sync::atomic::AtomicBool,
    /// A restart not told about yet ([`Player::take_restarted`]).
    restart_news: std::sync::atomic::AtomicBool,
    /// Verdicts asked for without waiting ([`Player::request_later`]):
    /// (what it was, request id, its reply, when sent).
    late: Mutex<Vec<Late>>,
}

/// A verdict asked for without waiting: what it was, the request id, where
/// its reply comes, when it was sent.
type Late = (Value, u64, Receiver<Value>, std::time::Instant);

/// Where the reader thread hands mpv's replies to [`Player::request`].
type Replies = Arc<Mutex<HashMap<u64, Sender<Value>>>>;

/// How long [`Player::request`] waits for mpv's reply.
pub const REPLY_TIMEOUT: Duration = Duration::from_secs(3);

/// A command to one filter inside the `@radio` lavfi graph
/// (`af-command radio <command> <argument> <target>`).
#[derive(Clone, Debug, PartialEq)]
pub struct FilterCommand {
    /// The filter instance in the graph, e.g. `volume@hiss`.
    pub target: String,
    pub command: String,
    pub argument: String,
}

/// The label of the player's own filter in mpv's `af` list.
pub const FILTER_LABEL: &str = "radio";

/// The properties the player follows.
const OBSERVED: [&str; 4] = ["pause", "time-pos", "duration", "paused-for-cache"];

impl Player {
    /// Starts mpv, idle; events arrive on the receiver until it exits
    /// (the last one is [`Event::Exited`]).
    pub fn start(options: &Options) -> Result<(Self, Receiver<Event>)> {
        let (events, rx) = channel();
        let time_pos = Arc::new(Mutex::new(None));
        let replies: Replies = Arc::default();
        let (ours, child) = spawn(options, &events, &time_pos, &replies)?;
        let player = Self {
            socket: Mutex::new(ours),
            time_pos,
            pid: std::sync::atomic::AtomicU32::new(child.id()),
            child: Mutex::new(Some(child)),
            next_request: AtomicU64::new(1),
            replies,
            options: options.clone(),
            events,
            restarted: Default::default(),
            restart_news: Default::default(),
            late: Mutex::new(vec![]),
        };
        player.hello()?;
        Ok((player, rx))
    }

    /// The first commands to a fresh mpv: what it reports.
    fn hello(&self) -> Result<()> {
        for name in OBSERVED {
            self.command(json!(["observe_property", 1, name]))?;
        }
        self.command(json!(["request_log_messages", "error"]))
    }

    /// The mpv is gone (a write failed): start a fresh one in its place,
    /// its events on the same channel. Once per player.
    fn restart(&self) -> Result<()> {
        let (ours, child) = spawn(&self.options, &self.events, &self.time_pos, &self.replies)?;
        let old = {
            let mut socket = self.socket.lock().unwrap_or_else(|e| e.into_inner());
            let _ = socket.shutdown(Shutdown::Both);
            *socket = ours;
            self.pid.store(child.id(), Ordering::Relaxed);
            self.child
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .replace(child)
        };
        if let Some(mut old) = old {
            let _ = old.kill();
            let _ = old.wait();
        }
        self.restart_news.store(true, Ordering::Relaxed);
        self.hello()
    }

    /// The mpv was started again since the last call.
    pub fn take_restarted(&self) -> bool {
        self.restart_news.swap(false, Ordering::Relaxed)
    }

    /// Sends `command` without waiting; its reply is collected later by
    /// [`Player::late_verdicts`], tagged with `what`.
    pub fn request_later(&self, command: Value, what: Value) -> Result<()> {
        let id = self.next_request.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = channel();
        self.replies
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, tx);
        if let Err(e) = self.send(&command, id) {
            self.replies
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            return Err(e);
        }
        self.late.lock().unwrap_or_else(|e| e.into_inner()).push((
            what,
            id,
            rx,
            std::time::Instant::now(),
        ));
        Ok(())
    }

    /// The replies to [`Player::request_later`] that came (each its `what`
    /// with `"mpv": <verdict>`), and those that never will ("no reply").
    pub fn late_verdicts(&self) -> Vec<Value> {
        let mut out = vec![];
        let mut late = self.late.lock().unwrap_or_else(|e| e.into_inner());
        late.retain(|(what, id, rx, at)| {
            let verdict = match rx.try_recv() {
                Ok(reply) => verdict(&reply),
                Err(std::sync::mpsc::TryRecvError::Empty) if at.elapsed() < REPLY_TIMEOUT => {
                    return true;
                }
                Err(_) => {
                    self.replies
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(id);
                    "no reply".into()
                }
            };
            let mut v = what.clone();
            v["mpv"] = json!(verdict);
            out.push(v);
            false
        });
        out
    }

    /// [`Player::set_filter`], its verdict later.
    pub fn set_filter_later(&self, graph: Option<&str>, what: Value) -> Result<()> {
        let value = graph.map(af_value).unwrap_or_default();
        self.request_later(json!(["af", "set", value]), what)
    }

    /// [`Player::filter_command`], its verdict later.
    pub fn filter_command_later(&self, c: &FilterCommand, what: Value) -> Result<()> {
        self.request_later(
            json!(["af-command", FILTER_LABEL, c.command, c.argument, c.target]),
            what,
        )
    }
}

/// Starts an mpv on a socket pair, with a reader thread sending its events
/// to `events` (the last one [`Event::Exited`]).
fn spawn(
    options: &Options,
    events: &Sender<Event>,
    time_pos: &Arc<Mutex<Option<f64>>>,
    replies: &Replies,
) -> Result<(UnixStream, Child)> {
    let (ours, theirs) = UnixStream::pair().context("cannot open a socket pair")?;
    let mut args = vec![
        "--idle=yes".to_string(),
        "--no-video".to_string(),
        "--force-window=no".to_string(),
        // Not the user's mpv.conf, input.conf or scripts.
        "--no-config".to_string(),
        "--input-terminal=no".to_string(),
        "--really-quiet".to_string(),
        "--ytdl=no".to_string(),
        "--input-ipc-client=fd://0".to_string(),
        // Episodes are 100–450 MB mp3s: cache a few minutes ahead, not
        // the whole file.
        "--demuxer-max-bytes=32MiB".to_string(),
        "--demuxer-max-back-bytes=8MiB".to_string(),
    ];
    if let Some(ao) = &options.ao {
        args.push(format!("--ao={ao}"));
    }
    let mut child = {
        let mut command = Command::new(&options.mpv);
        command
            .args(&args)
            .stdin(Stdio::from(OwnedFd::from(theirs)))
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        // `command` (and with it our copy of mpv's end) is dropped here,
        // so the reader sees the connection close when mpv exits.
        command
            .spawn()
            .with_context(|| format!("cannot start `{}`", options.mpv.display()))?
    };
    let last_words = Arc::new(Mutex::new(None));
    if let Some(stderr) = child.stderr.take() {
        let last_words = last_words.clone();
        std::thread::Builder::new()
            .name("radio-mpv-err".into())
            .spawn(move || keep_last_line(stderr, &last_words))?;
    }
    let reader = ours.try_clone().context("cannot share the socket")?;
    {
        let time_pos = time_pos.clone();
        let replies = replies.clone();
        let events = events.clone();
        std::thread::Builder::new()
            .name("radio-mpv".into())
            .spawn(move || read_events(reader, &events, &last_words, &time_pos, &replies))?;
    }
    Ok((ours, child))
}

impl Player {
    /// mpv's process id.
    pub fn pid(&self) -> u32 {
        self.pid.load(Ordering::Relaxed)
    }

    /// Plays `url` (or a file path) from its start, unpaused, replacing the
    /// current track.
    pub fn play(&self, url: &str) -> Result<()> {
        self.play_from(url, 0.)
    }

    /// Plays `url` from `start` seconds, unpaused, replacing the current
    /// track.
    pub fn play_from(&self, url: &str, start: f64) -> Result<()> {
        self.command(json!(["set_property", "pause", false]))?;
        if start > 0. {
            // mpv ≥ 0.38: loadfile <url> <flags> <index> <options>.
            let options = format!("start={start:.3}");
            self.command(json!(["loadfile", url, "replace", -1, options]))
        } else {
            self.command(json!(["loadfile", url, "replace"]))
        }
    }

    /// Jumps to `seconds` in the current track. The caller clamps it: a
    /// seek past the end ends the track.
    pub fn seek_to(&self, seconds: f64) -> Result<()> {
        self.command(json!(["seek", seconds.max(0.), "absolute"]))
    }

    /// mpv's volume, 0–100.
    pub fn set_volume(&self, volume: u32) -> Result<()> {
        self.command(json!(["set_property", "volume", volume.min(100)]))
    }

    /// mpv's volume as a float, 0–100: fades and ducking step it smoothly.
    pub fn set_volume_f(&self, volume: f64) -> Result<()> {
        self.command(json!(["set_property", "volume", volume.clamp(0., 100.)]))
    }

    /// Sets the `@radio` lavfi filter to `graph`, or removes it (None).
    /// mpv rebuilds its filter chain and keeps the position. Returns mpv's
    /// verdict ("success" or its error).
    pub fn set_filter(&self, graph: Option<&str>) -> Result<String> {
        let reply = match graph {
            Some(graph) => self.request(json!(["af", "set", af_value(graph)]))?,
            None => self.request(json!(["af", "set", ""]))?,
        };
        Ok(verdict(&reply))
    }

    /// Sends a runtime command to one filter of the `@radio` graph, without
    /// rebuilding it. Returns mpv's verdict ("success" or its error).
    pub fn filter_command(&self, c: &FilterCommand) -> Result<String> {
        let reply = self.request(json!([
            "af-command",
            FILTER_LABEL,
            c.command,
            c.argument,
            c.target
        ]))?;
        Ok(verdict(&reply))
    }

    /// [`Player::set_filter`] without waiting for mpv's verdict: never
    /// blocks, even while mpv is still starting (an error shows in mpv's
    /// log).
    pub fn set_filter_nowait(&self, graph: &str) -> Result<()> {
        self.command(json!(["af", "set", af_value(graph)]))
    }

    /// [`Player::filter_command`] without waiting for mpv's verdict.
    pub fn filter_command_nowait(&self, c: &FilterCommand) -> Result<()> {
        self.command(json!([
            "af-command",
            FILTER_LABEL,
            c.command,
            c.argument,
            c.target
        ]))
    }

    /// A property's value, read from mpv (waits for the reply).
    pub fn get_property(&self, name: &str) -> Result<Value> {
        let reply = self.request(json!(["get_property", name]))?;
        Ok(reply.get("data").cloned().unwrap_or(Value::Null))
    }

    /// Sends a command and waits (at most [`REPLY_TIMEOUT`]) for mpv's
    /// reply: `{"request_id": n, "error": "success", "data": ...}`.
    pub fn request(&self, command: Value) -> Result<Value> {
        let id = self.next_request.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = channel();
        self.replies
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, tx);
        let sent = self.send(&command, id);
        let reply = sent.and_then(|()| {
            rx.recv_timeout(REPLY_TIMEOUT)
                .context("mpv did not reply in time")
        });
        self.replies
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id);
        reply
    }

    /// The position right now, to the millisecond (not throttled like
    /// [`Event::Position`]). None while nothing plays.
    pub fn time_pos(&self) -> Option<f64> {
        *self.time_pos.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_paused(&self, paused: bool) -> Result<()> {
        self.command(json!(["set_property", "pause", paused]))
    }

    /// Stops the track; mpv stays, idle.
    pub fn stop(&self) -> Result<()> {
        self.command(json!(["stop"]))
    }

    fn command(&self, command: Value) -> Result<()> {
        let id = self.next_request.fetch_add(1, Ordering::Relaxed);
        self.send(&command, id)
    }

    fn send(&self, command: &Value, id: u64) -> Result<()> {
        let mut line = json!({ "command": command, "request_id": id }).to_string();
        line.push('\n');
        let write = || {
            self.socket
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .write_all(line.as_bytes())
        };
        if write().is_ok() {
            return Ok(());
        }
        // Dead (EPIPE): started again once, then the command once more.
        if self.restarted.swap(true, Ordering::Relaxed) {
            anyhow::bail!("mpv is not running");
        }
        self.restart()
            .context("mpv died and could not be started again")?;
        write().context("mpv is not running")
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.command(json!(["quit"]));
        let _ = self
            .socket
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .shutdown(Shutdown::Both);
        let child = self.child.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(mut child) = child {
            // mpv quits on its own once the connection closes; reap it, or
            // end it if it hangs. Waits here (at most 2 s) so mpv never
            // outlives a clean exit.
            for _ in 0..40 {
                if !matches!(child.try_wait(), Ok(None)) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn read_events(
    socket: UnixStream,
    events: &Sender<Event>,
    last_words: &Mutex<Option<String>>,
    time_pos: &Mutex<Option<f64>>,
    replies: &Replies,
) {
    let mut decoder = Decoder::default();
    for line in BufReader::new(socket).lines() {
        let Ok(line) = line else { break };
        if let Some(id) = reply_id(&line) {
            let waiting = replies
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            if let (Some(tx), Ok(value)) = (waiting, serde_json::from_str(&line)) {
                let _ = tx.send(value);
            }
            continue;
        }
        let event = decoder.decode(&line);
        *time_pos.lock().unwrap_or_else(|e| e.into_inner()) = decoder.time_pos;
        if let Some(event) = event
            && events.send(event).is_err()
        {
            return;
        }
    }
    // Let stderr's last line arrive.
    std::thread::sleep(Duration::from_millis(100));
    let words = last_words.lock().unwrap_or_else(|e| e.into_inner()).take();
    let _ = events.send(Event::Exited(words));
}

/// The request id of a reply line (`{"request_id":3,"error":...}`); None
/// for events.
fn reply_id(line: &str) -> Option<u64> {
    if !line.contains("\"request_id\"") || line.contains("\"event\"") {
        return None;
    }
    let value: Value = serde_json::from_str(line).ok()?;
    value.get("event").is_none().then_some(())?;
    value.get("request_id")?.as_u64()
}

/// "success", or mpv's error text.
fn verdict(reply: &Value) -> String {
    reply
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("no verdict")
        .to_string()
}

/// `@radio:lavfi=graph=%N%<graph>`: mpv's length-prefixed quoting, so the
/// graph's own `[labels]`, commas and colons pass through untouched.
pub fn af_value(graph: &str) -> String {
    format!("@{FILTER_LABEL}:lavfi=graph=%{}%{graph}", graph.len())
}

fn keep_last_line(stderr: impl std::io::Read, last: &Mutex<Option<String>>) {
    let mut reader = BufReader::new(stderr);
    let mut line = String::new();
    loop {
        line.clear();
        match reader.by_ref().take(64 * 1024).read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let text = line.trim();
                if !text.is_empty() {
                    *last.lock().unwrap_or_else(|e| e.into_inner()) = Some(text.to_string());
                }
            }
        }
    }
}

/// mpv's JSON lines → events.
#[derive(Default)]
pub struct Decoder {
    /// The whole second last reported: positions come once a second.
    second: Option<i64>,
    /// The latest `time-pos`, every update; None when mpv says null or a
    /// new track starts.
    pub time_pos: Option<f64>,
}

impl Decoder {
    pub fn decode(&mut self, line: &str) -> Option<Event> {
        let value: Value = serde_json::from_str(line).ok()?;
        match value.get("event").and_then(Value::as_str)? {
            "property-change" => {
                let data = value.get("data");
                match value.get("name").and_then(Value::as_str)? {
                    "pause" => Some(Event::Paused(data?.as_bool()?)),
                    "paused-for-cache" => Some(Event::Buffering(data?.as_bool()?)),
                    "time-pos" => {
                        self.time_pos = data.and_then(Value::as_f64);
                        let seconds = self.time_pos?;
                        let second = seconds.floor() as i64;
                        if self.second == Some(second) {
                            return None;
                        }
                        self.second = Some(second);
                        Some(Event::Position(seconds))
                    }
                    "duration" => Some(Event::Duration(data?.as_f64()?)),
                    _ => None,
                }
            }
            "start-file" => {
                self.second = None;
                self.time_pos = None;
                Some(Event::Loading)
            }
            "playback-restart" => Some(Event::Playing),
            "seek" => {
                // Report the first position after a seek even if it falls
                // in the second last reported.
                self.second = None;
                None
            }
            "end-file" => Some(Event::Ended(
                match value.get("reason").and_then(Value::as_str) {
                    Some("eof") => End::Finished,
                    Some("error") => End::Failed(
                        value
                            .get("file_error")
                            .and_then(Value::as_str)
                            .unwrap_or("it could not be played")
                            .to_string(),
                    ),
                    _ => End::Stopped,
                },
            )),
            "log-message" => {
                if value.get("level").and_then(Value::as_str) != Some("error") {
                    return None;
                }
                let text = value.get("text").and_then(Value::as_str)?.trim();
                (!text.is_empty()).then(|| Event::Error(text.to_string()))
            }
            _ => None,
        }
    }
}

/// The mpv to run: `$RADIO_MPV`, else `mpv` on PATH, else Homebrew's.
pub fn find_mpv() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("RADIO_MPV").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(path));
    }
    let on_path = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|dir| dir.join("mpv"));
    let known = ["/opt/homebrew/bin/mpv", "/usr/local/bin/mpv"]
        .into_iter()
        .map(PathBuf::from);
    on_path.chain(known).find(|p| is_executable(p))
}

pub fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_all(lines: &[&str]) -> Vec<Event> {
        let mut decoder = Decoder::default();
        lines.iter().filter_map(|l| decoder.decode(l)).collect()
    }

    #[test]
    fn decodes_a_track_from_start_to_end() {
        let events = decode_all(&[
            r#"{"request_id":1,"error":"success"}"#,
            r#"{"event":"start-file","playlist_entry_id":1}"#,
            r#"{"event":"property-change","id":1,"name":"pause","data":false}"#,
            r#"{"event":"property-change","id":1,"name":"duration","data":245.3}"#,
            r#"{"event":"file-loaded"}"#,
            r#"{"event":"playback-restart"}"#,
            r#"{"event":"property-change","id":1,"name":"time-pos","data":0.02}"#,
            r#"{"event":"property-change","id":1,"name":"time-pos","data":0.5}"#,
            r#"{"event":"property-change","id":1,"name":"time-pos","data":1.01}"#,
            r#"{"event":"property-change","id":1,"name":"time-pos","data":null}"#,
            r#"{"event":"property-change","id":1,"name":"paused-for-cache","data":true}"#,
            r#"{"event":"end-file","reason":"eof","playlist_entry_id":1}"#,
            r#"{"event":"idle"}"#,
        ]);
        assert_eq!(
            events,
            [
                Event::Loading,
                Event::Paused(false),
                Event::Duration(245.3),
                Event::Playing,
                Event::Position(0.02),
                Event::Position(1.01),
                Event::Buffering(true),
                Event::Ended(End::Finished),
            ]
        );
    }

    #[test]
    fn a_new_track_reports_its_first_second_again() {
        let events = decode_all(&[
            r#"{"event":"property-change","name":"time-pos","data":0.4}"#,
            r#"{"event":"end-file","reason":"stop"}"#,
            r#"{"event":"start-file"}"#,
            r#"{"event":"property-change","name":"time-pos","data":0.1}"#,
        ]);
        assert_eq!(
            events,
            [
                Event::Position(0.4),
                Event::Ended(End::Stopped),
                Event::Loading,
                Event::Position(0.1),
            ]
        );
    }

    #[test]
    fn a_seek_reports_its_landing_and_keeps_the_exact_position() {
        let mut decoder = Decoder::default();
        let mut events = vec![];
        for line in [
            r#"{"event":"property-change","name":"time-pos","data":40.2}"#,
            r#"{"event":"property-change","name":"time-pos","data":40.7}"#,
            r#"{"event":"seek"}"#,
            r#"{"event":"property-change","name":"time-pos","data":40.9}"#,
            r#"{"event":"playback-restart"}"#,
        ] {
            events.extend(decoder.decode(line));
        }
        assert_eq!(
            events,
            [Event::Position(40.2), Event::Position(40.9), Event::Playing]
        );
        assert_eq!(decoder.time_pos, Some(40.9));
        decoder.decode(r#"{"event":"property-change","name":"time-pos","data":41.3}"#);
        assert_eq!(decoder.time_pos, Some(41.3), "unthrottled");
        decoder.decode(r#"{"event":"start-file"}"#);
        assert_eq!(decoder.time_pos, None);
    }

    #[test]
    fn failures_and_errors() {
        let events = decode_all(&[
            r#"{"event":"log-message","prefix":"stream","level":"error","text":"Failed to open https://x/a.mp3.\n"}"#,
            r#"{"event":"log-message","prefix":"cplayer","level":"warn","text":"ignored"}"#,
            r#"{"event":"end-file","reason":"error","file_error":"loading failed"}"#,
            r#"not json"#,
        ]);
        assert_eq!(
            events,
            [
                Event::Error("Failed to open https://x/a.mp3.".into()),
                Event::Ended(End::Failed("loading failed".into())),
            ]
        );
    }

    #[test]
    fn replies_are_told_from_events() {
        assert_eq!(reply_id(r#"{"request_id":7,"error":"success"}"#), Some(7));
        assert_eq!(
            reply_id(r#"{"data":0.5,"request_id":12,"error":"success"}"#),
            Some(12)
        );
        assert_eq!(reply_id(r#"{"event":"idle"}"#), None);
        assert_eq!(reply_id("junk \"request_id\""), None);
        assert_eq!(
            af_value("volume@v=volume=1,asplit[a][b]"),
            "@radio:lavfi=graph=%30%volume@v=volume=1,asplit[a][b]"
        );
    }

    #[test]
    fn events_as_json() {
        assert_eq!(
            Event::Position(1.23456).to_json().to_string(),
            r#"{"event":"position","seconds":1.235}"#
        );
        assert_eq!(
            Event::Ended(End::Finished).to_json().to_string(),
            r#"{"event":"ended","reason":"eof"}"#
        );
        assert_eq!(
            Event::Exited(None).to_json().to_string(),
            r#"{"event":"exited","last_words":null}"#
        );
    }
}
