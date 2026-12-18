//! `radio-player --headless`: plays without a UI, prints every player
//! event as a JSON line, and reports whether the position advanced. It
//! drives the same [`Station`] as the TUI (music, airing, fades), so
//! episodes advance and segments air on their own.
//!
//! Two scripted checks:
//! - `--seek-test` presses → then ← and reports where each seek landed.
//! - `--air-test` goes through the settings form (sets the min gap to 0 and
//!   saves `config/player.toml`), airs what is ready in `segments/`, moves
//!   radio-effect sliders while a segment with `"effect": "am_1930s"`
//!   plays (mpv's verdict on each filter change is printed), then presses
//!   space twice to check the pause fade-out and the fade-in.

use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::Utc;
use serde_json::{Value, json};

use crate::app::{App, Command, Key};
use crate::deck::Deck;
use crate::form::{Form, FormKey, FormOut, Tab};
use crate::mpv::{End, Event, Options};
use crate::player_settings::{self, PlayerSettings};
use crate::playlist::SEEK_STEP;
use crate::station::{Air, Out, Spool, Station};

/// What a headless run does.
pub struct Plan {
    /// Play this long at most (the scripted tests stop sooner when done).
    pub seconds: f64,
    /// Start the first episode here, in seconds.
    pub start: f64,
    /// After a second of play, seek +30 s, then −30 s, and report.
    pub seek_test: bool,
    /// Settings, airing, live effect and fades (see the module docs).
    pub air_test: bool,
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
/// The loop's tick: fine enough for volume ramps.
const TICK: Duration = Duration::from_millis(30);

fn round3(x: f64) -> f64 {
    (x * 1000.).round() / 1000.
}

/// What the air test has seen and where it is.
#[derive(Default)]
struct AirTest {
    on: bool,
    settings_written: bool,
    /// Set once the live slider moves were made on an effect segment
    /// (first runtime commands, then a wow change that rebuilds).
    live_done: bool,
    commands_done: bool,
    filter_verdicts: Vec<String>,
    aired: Vec<String>,
    expired: Vec<String>,
    /// When the effect segment went on air.
    effect_since: Option<Instant>,
    /// 0: waiting for airing to finish; 1: space pressed (fading out);
    /// 2: paused, space pressed again (fading in); 3: done.
    pause_step: u8,
    paused_at: Option<Instant>,
    fade_out_ok: bool,
    fade_in_ok: bool,
    min_volume: Option<f64>,
    idle_since: Option<Instant>,
}

impl AirTest {
    fn done(&self) -> bool {
        self.pause_step >= 3
    }
    fn ok(&self) -> bool {
        self.settings_written
            && self.live_done
            && !self.filter_verdicts.is_empty()
            && self.filter_verdicts.iter().all(|v| v == "success")
            && !self.aired.is_empty()
            && self.fade_out_ok
            && self.fade_in_ok
    }
}

/// Moves the selection to `key` and presses `k` `times`, like a listener
/// on the settings screen; returns one "settings_saved" line (the value
/// after the last save, and how many saves) if anything was saved.
fn press(form: &mut Form, key: &str, k: FormKey, times: usize) -> Vec<Value> {
    form.row = 0;
    while form.selected().is_some_and(|(s, _)| s.key != key) {
        let row = form.row;
        form.key(FormKey::Down);
        if form.row == row {
            break;
        }
    }
    let before = form.selected().map(|(_, v)| v.to_json());
    let mut saves = 0;
    let mut last = None;
    for _ in 0..times {
        if let FormOut::Changed { track, .. } = form.key(k) {
            saves += 1;
            last = Some(track);
        }
    }
    let Some(track) = last else { return vec![] };
    let (_, value) = form.selected().expect("a selected setting");
    let config = form.config(&track).expect("a config");
    vec![json!({
        "event": "settings_saved",
        "track": track,
        "key": key,
        "from": before,
        "value": value.to_json(),
        "saves": saves,
        "file": config.path.display().to_string(),
    })]
}

type Line<'a> = dyn Fn(&mut dyn Write, Value) -> Result<()> + 'a;

/// Carries out the station's outs and prints what they say.
struct Carrier<'a> {
    deck: &'a Deck,
    line: &'a Line<'a>,
    logs: Vec<Value>,
    printed_volume: Option<f64>,
}

impl Carrier<'_> {
    /// Prints the station's logs, mpv's verdicts and the music volume when
    /// it moved by 10 or settled.
    fn carry(
        &mut self,
        outs: Vec<Out>,
        station: &Station,
        air: &mut AirTest,
        out: &mut dyn Write,
    ) -> Result<()> {
        for o in &outs {
            self.deck.run(o, &mut self.logs)?;
            match o {
                Out::Log(v) => {
                    match v["event"].as_str() {
                        Some("aired") => {
                            air.aired.push(v["id"].as_str().unwrap_or_default().into())
                        }
                        Some("skipped") if v["reason"] == "expired" => air
                            .expired
                            .push(v["id"].as_str().unwrap_or_default().into()),
                        Some("on_air") if v["effect"] == "am_1930s" => {
                            air.effect_since = Some(Instant::now())
                        }
                        _ => {}
                    }
                    (self.line)(out, v.clone())?;
                }
                Out::MusicVolume(v) => {
                    air.min_volume = Some(air.min_volume.map_or(*v, |m: f64| m.min(*v)));
                    let moved = self.printed_volume.is_none_or(|p| (p - v).abs() >= 10.);
                    if moved || !station.busy(Instant::now()) {
                        self.printed_volume = Some(*v);
                        (self.line)(out, json!({"event": "volume", "music": v}))?;
                    }
                }
                _ => {}
            }
            for l in self.logs.drain(..) {
                if let Some(v) = l["mpv"].as_str() {
                    air.filter_verdicts.push(v.to_string());
                }
                (self.line)(out, l)?;
            }
        }
        Ok(())
    }
}

/// Plays `app`'s current episode from `plan.start`, writing JSON lines to
/// `out`. Returns the exit verdict: the position advanced (and, with a
/// scripted test, that test passed).
pub fn run(options: &Options, app: App, plan: &Plan, out: &mut impl Write) -> Result<bool> {
    let out: &mut dyn Write = out;
    let started = Instant::now();
    let line = |out: &mut dyn Write, mut value: Value| -> Result<()> {
        value["t"] = json!((started.elapsed().as_millis() as f64) / 1000.);
        writeln!(out, "{value}")?;
        out.flush()?;
        Ok(())
    };

    // The air test sets its settings through the form, like a listener.
    let mut air = AirTest {
        on: plan.air_test,
        ..AirTest::default()
    };
    let mut form = Form::new(vec![Tab::ready(
        player_settings::descriptor(),
        &crate::settings::config_path("player"),
        None,
    )]);
    if air.on {
        let mut saved = press(&mut form, "min_gap_minutes", FormKey::Left, 60);
        saved.extend(press(&mut form, "hiss", FormKey::Left, 2));
        let path = crate::settings::config_path("player");
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        air.settings_written = !saved.is_empty() && text.contains("min_gap_minutes = 0");
        for l in saved {
            line(out, l)?;
        }
        line(
            out,
            json!({"event": "settings_file", "file": path.display().to_string(), "toml": text}),
        )?;
    }
    let settings = PlayerSettings::load();
    let (deck, events) = Deck::start(options)?;
    let mut station = Station::new(app, settings, Spool::default_dirs(), Instant::now());
    let mut first = json!({
        "event": "started",
        "mpv_pid": deck.music.pid(),
        "segment_mpv_pid": deck.segment.pid(),
        "url": station.app.episode().url,
        "start_at": round3(plan.start),
        "volume": station.app.volume,
    });
    if let Value::Object(about) = &plan.about {
        for (k, v) in about {
            first[k] = v.clone();
        }
    }
    line(out, first)?;

    let mut carrier = Carrier {
        deck: &deck,
        line: &line,
        logs: vec![],
        printed_volume: None,
    };
    let outs = station.start(plan.start, Instant::now());
    carrier.carry(outs, &station, &mut air, out)?;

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
    let mut last_duration = None;
    'run: loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        // Seek test steps.
        match &mut test {
            SeekTest::Warming { since: Some(since) }
                if since.elapsed() >= Duration::from_secs(1) =>
            {
                test = start_seek(&mut station.app, &deck, 0)?;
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
                    let position = if settled { deck.music.time_pos() } else { None };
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
                        start_seek(&mut station.app, &deck, next)?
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
        if air.on {
            air_step(&mut air, &mut form, &mut station, &mut carrier, out)?;
            if air.done() {
                stop_reason = "air-test";
                break;
            }
        }
        if let Some(path) = &plan.state_path
            && last_save.elapsed() >= crate::tui::SAVE_EVERY
        {
            save(&station.app, &deck, path);
            last_save = Instant::now();
        }
        let outs = station.tick(Instant::now(), Utc::now());
        carrier.carry(outs, &station, &mut air, out)?;

        // Events from both mpvs, for one tick.
        let until = (Instant::now() + TICK).min(deadline);
        loop {
            while let Ok(event) = events.segment.try_recv() {
                if !matches!(event, Event::Position(_)) {
                    let mut v = event.to_json();
                    v["mpv"] = json!("segment");
                    line(out, v)?;
                }
                let outs = station.segment_event(&event, Instant::now());
                carrier.carry(outs, &station, &mut air, out)?;
            }
            let wait = until.saturating_duration_since(Instant::now());
            let event = match events
                .music
                .recv_timeout(wait.min(Duration::from_millis(10)))
            {
                Ok(event) => event,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if Instant::now() >= until {
                        break;
                    }
                    continue;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    exited = true;
                    stop_reason = "mpv-gone";
                    break 'run;
                }
            };
            // A generated or live source reports a growing duration many
            // times a second: print it again only when it moved by 5 s.
            let quiet = match event {
                Event::Duration(d) => {
                    let same = last_duration.is_some_and(|l: f64| (d - l).abs() < 5.);
                    if !same {
                        last_duration = Some(d);
                    }
                    same
                }
                _ => false,
            };
            if !quiet {
                line(out, event.to_json())?;
            }
            let from_episode = station.app.episode().number;
            let outs = station.music_event(&event);
            let advanced_to = outs.iter().find_map(|o| match o {
                Out::Music(Command::Play { url, .. }) => Some(url.clone()),
                _ => None,
            });
            if let Some(url) = &advanced_to {
                line(
                    out,
                    json!({
                        "event": "advance",
                        "from": from_episode,
                        "to": station.app.episode().number,
                        "url": url,
                    }),
                )?;
            }
            carrier.carry(outs, &station, &mut air, out)?;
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
                Event::Paused(true) if air.pause_step == 1 => {
                    air.paused_at = Some(Instant::now());
                }
                Event::Ended(End::Stopped) => {}
                // An episode that finished or failed moves on (the app
                // says so); a single URL, or the last failure, ends the run.
                Event::Ended(_) if advanced_to.is_some() => {}
                Event::Ended(_) => {
                    stop_reason = "ended";
                    break 'run;
                }
                Event::Exited(_) => {
                    exited = true;
                    stop_reason = "mpv-gone";
                    break 'run;
                }
                _ => {}
            }
        }
    }
    let outs = station.shutdown(Instant::now());
    carrier.carry(outs, &station, &mut air, out)?;
    if let Some(path) = &plan.state_path {
        save(&station.app, &deck, path);
    }
    let episode = (!station.app.single_url).then(|| station.app.episode().number);
    drop(carrier);
    drop(deck);
    // Report mpv's exit, so a reader can see it did not outlive us.
    if !exited {
        let wait_until = Instant::now() + Duration::from_secs(3);
        while let Ok(event) = events
            .music
            .recv_timeout(wait_until.saturating_duration_since(Instant::now()))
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
    if plan.air_test {
        let ok = air.ok() && air.done();
        summary["air_test"] = json!({
            "ok": ok,
            "settings_written": air.settings_written,
            "filter_changes": air.filter_verdicts.len(),
            "filter_verdicts_all_success": !air.filter_verdicts.is_empty()
                && air.filter_verdicts.iter().all(|v| v == "success"),
            "live_change_on_effect_segment": air.live_done,
            "aired": air.aired,
            "expired_skipped": air.expired,
            "fade_out_then_paused": air.fade_out_ok,
            "fade_in_to_full": air.fade_in_ok,
        });
        verdict &= ok;
    }
    line(out, summary)?;
    Ok(verdict)
}

/// One step of the air test.
fn air_step(
    air: &mut AirTest,
    form: &mut Form,
    station: &mut Station,
    carrier: &mut Carrier<'_>,
    out: &mut dyn Write,
) -> Result<()> {
    let now = Instant::now();
    // Live slider moves on the effect segment: hiss, band and saturation
    // 1 s in (runtime commands), wow 2 s in (a graph rebuild).
    let on_effect = matches!(station.air, Air::Airing { .. });
    let since = air.effect_since.map(|t| t.elapsed()).unwrap_or_default();
    let step = if !on_effect || air.live_done {
        None
    } else if !air.commands_done && since >= Duration::from_secs(1) {
        air.commands_done = true;
        let mut saved = press(form, "hiss", FormKey::Right, 6);
        saved.extend(press(form, "low_cut", FormKey::Right, 10));
        saved.extend(press(form, "saturation", FormKey::Right, 4));
        Some(saved)
    } else if air.commands_done && since >= Duration::from_secs(2) {
        air.live_done = true;
        Some(press(form, "wow", FormKey::Left, 6))
    } else {
        None
    };
    if let Some(saved) = step {
        for l in saved {
            (carrier.line)(out, l)?;
        }
        let config = form.config("player").expect("the player's config");
        let new = PlayerSettings::from_config(&player_settings::descriptor(), config);
        let outs = station.set_settings(new, now);
        carrier.carry(outs, station, air, out)?;
        // What mpv has now (after the wow rebuild).
        let af = carrier
            .deck
            .segment
            .get_property("af")
            .unwrap_or(Value::Null);
        let graph = af[0]["params"]["graph"].as_str().unwrap_or_default();
        let find = |needle: &str| {
            graph
                .split([',', ';'])
                .find(|p| p.starts_with(needle))
                .map(str::to_string)
        };
        (carrier.line)(
            out,
            json!({
                "event": "filter_readback",
                "label": af[0]["label"],
                "highpass": find("highpass@lc1"),
                "vibrato": find("vibrato"),
                "weights": graph.split("weights=").nth(1).map(|w| w.split(',').next().unwrap_or_default()),
            }),
        )?;
    }
    // After everything aired: space, fade out, pause; space, fade in.
    let idle = matches!(station.air, Air::Idle) && !station.busy(now);
    if !idle {
        air.idle_since = None;
    } else if air.idle_since.is_none() {
        air.idle_since = Some(now);
    }
    let settled = air
        .idle_since
        .is_some_and(|t| t.elapsed() >= Duration::from_millis(1500));
    match air.pause_step {
        0 if settled && !air.aired.is_empty() => {
            air.pause_step = 1;
            air.min_volume = None;
            (carrier.line)(out, json!({"event": "key", "key": "space"}))?;
            let outs = station.key(Key::PlayPause, None, 1, now);
            carrier.carry(outs, station, air, out)?;
        }
        1 if air
            .paused_at
            .is_some_and(|t| t.elapsed() >= Duration::from_millis(500)) =>
        {
            air.fade_out_ok = air.min_volume == Some(0.) && station.app.paused;
            air.pause_step = 2;
            (carrier.line)(out, json!({"event": "key", "key": "space"}))?;
            let outs = station.key(Key::PlayPause, None, 1, now);
            carrier.carry(outs, station, air, out)?;
        }
        2 if !station.busy(now) && !station.app.paused => {
            let v = station.music_volume(now);
            air.fade_in_ok = (v - f64::from(station.app.volume)).abs() < 1e-6;
            (carrier.line)(
                out,
                json!({"event": "volume", "music": v, "fade_in_done": true}),
            )?;
            air.pause_step = 3;
        }
        _ => {}
    }
    Ok(())
}

/// Presses → or ← for seek number `index` of the test.
fn start_seek(app: &mut App, deck: &Deck, index: usize) -> Result<SeekTest> {
    let delta = SEEKS[index];
    let from = deck.music.time_pos().unwrap_or(app.position);
    let key = if delta > 0. { Key::Forward } else { Key::Back };
    let Some(Command::SeekTo(target)) = app.key(key, Some(from), 1) else {
        return Ok(SeekTest::Done);
    };
    deck.music.seek_to(target)?;
    Ok(SeekTest::Seeking {
        index,
        delta,
        from,
        target,
        sent: Instant::now(),
        landed: None,
    })
}

fn save(app: &App, deck: &Deck, path: &std::path::Path) {
    if let Some(saved) = app.snapshot(deck.music.time_pos())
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
