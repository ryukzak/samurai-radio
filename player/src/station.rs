//! The station: the music [`App`] plus what airs over it. It watches
//! `segments/`, ducks the music, plays a segment on the second mpv (with
//! the live radio effect when the segment asks for it), brings the music
//! back and writes `aired/<id>.aired.json`. It also fades the music out
//! before a pause and in after it.
//!
//! Like [`App`], it has no terminal and no mpv: it takes events, keys and
//! the time, and answers with [`Out`]s that the TUI or headless mode carry
//! out. Volumes ramp in small steps sent on each tick.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use crate::app::{App, Command, Key, State};
use crate::effect::{Change, RadioSound};
use crate::mpv::{End, Event, FilterCommand};
use crate::player_settings::PlayerSettings;
use crate::segments::{self, Hold, Policy, Ready};

/// How often `segments/` is read while nothing airs.
pub const SCAN_EVERY: Duration = Duration::from_secs(1);
/// Ducking never takes less than this, so it never clicks.
pub const MIN_DUCK: Duration = Duration::from_millis(200);
/// A volume change smaller than this is not sent while a ramp runs.
const VOLUME_STEP: f64 = 0.25;

/// What the player should do.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// A command for the music mpv.
    Music(Command),
    /// The music mpv's volume (0–100, a float: ramps step it).
    MusicVolume(f64),
    /// Play this file on the segment mpv, with this lavfi graph (None: as is).
    SegmentPlay {
        path: PathBuf,
        graph: Option<String>,
        volume: f64,
    },
    /// Live changes to the playing segment's graph.
    SegmentFilter(Vec<FilterCommand>),
    /// Replace the playing segment's graph.
    SegmentGraph(String),
    SegmentPause(bool),
    SegmentVolume(f64),
    /// A JSON line for headless mode (the TUI shows its text).
    Log(Value),
}

/// A straight volume ramp from `from` to `to`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ramp {
    pub from: f64,
    pub to: f64,
    pub start: Instant,
    pub length: Duration,
}

impl Ramp {
    pub fn hold(value: f64, now: Instant) -> Self {
        Self::new(value, value, now, Duration::ZERO)
    }

    pub fn new(from: f64, to: f64, start: Instant, length: Duration) -> Self {
        Self {
            from,
            to,
            start,
            length,
        }
    }

    pub fn at(&self, now: Instant) -> f64 {
        if self.done(now) {
            return self.to;
        }
        let t = now.saturating_duration_since(self.start).as_secs_f64() / self.length.as_secs_f64();
        self.from + (self.to - self.from) * t.clamp(0., 1.)
    }

    pub fn done(&self, now: Instant) -> bool {
        self.length.is_zero() || now >= self.start + self.length
    }
}

/// What is on (or about to be) over the music.
#[derive(Clone, Debug, PartialEq)]
pub struct OnAir {
    pub id: String,
    /// "breaking", or "preview".
    pub kind: String,
    pub transcript: String,
    pub audio: PathBuf,
    /// Played through the live radio effect.
    pub effect: bool,
    /// The segment; None for a settings preview (it writes no aired file).
    pub ready: Option<Ready>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Air {
    Idle,
    /// The music is going down; the segment starts at `until`.
    Ducking {
        item: OnAir,
        until: Instant,
    },
    Airing {
        item: OnAir,
        aired_at: DateTime<Utc>,
        /// The furthest position the segment mpv reported.
        played: f64,
        /// The effect's values on the segment mpv now.
        sound: Option<RadioSound>,
    },
    /// The music is coming back up.
    Restoring {
        until: Instant,
    },
}

/// The spool folders.
#[derive(Clone, Debug)]
pub struct Spool {
    pub segments: PathBuf,
    pub aired: PathBuf,
}

impl Spool {
    /// `$RADIO_HOME/segments` and `$RADIO_HOME/aired`.
    pub fn default_dirs() -> Self {
        let home = crate::home::radio_home();
        Self {
            segments: home.join("segments"),
            aired: home.join("aired"),
        }
    }
}

pub struct Station {
    pub app: App,
    pub settings: PlayerSettings,
    pub spool: Spool,
    pub air: Air,
    /// The music's level for ducking, 0–1 (in mpv volume units).
    duck: Ramp,
    /// The music's level for play/pause fades, 0–1.
    fade: Ramp,
    /// A fade-out runs; pause the music when it ends.
    pause_at: Option<Instant>,
    sent_volume: Option<f64>,
    next_scan: Instant,
    /// Ids (and broken files) already reported, so each is said once.
    reported: HashSet<String>,
    /// Segments that aired this run, or could not be played.
    done: HashSet<String>,
    /// Why the next segment waits ("next jingle 12:05:03"), if one does.
    pub hold: Option<String>,
    note: Option<(String, Instant)>,
}

/// How long a station note stays on screen.
pub const NOTE_FOR: Duration = Duration::from_secs(4);

/// The music's volume factor for a duck level. mpv's volume is cubic
/// (amplitude = (volume/100)³), so 15 % of the loudness is a volume
/// factor of ∛0.15 ≈ 0.53.
pub fn duck_factor(level: f64) -> f64 {
    level.clamp(0., 1.).cbrt()
}

fn round2(x: f64) -> f64 {
    (x * 100.).round() / 100.
}

impl Station {
    pub fn new(app: App, settings: PlayerSettings, spool: Spool, now: Instant) -> Self {
        Self {
            app,
            settings,
            spool,
            air: Air::Idle,
            duck: Ramp::hold(1., now),
            fade: Ramp::hold(1., now),
            pause_at: None,
            sent_volume: None,
            next_scan: now,
            reported: HashSet::new(),
            done: HashSet::new(),
            hold: None,
            note: None,
        }
    }

    /// The music's mpv volume now: the listener's volume, ducked and faded.
    pub fn music_volume(&self, now: Instant) -> f64 {
        f64::from(self.app.volume) * self.duck.at(now) * self.fade.at(now)
    }

    /// True while a ramp or a pending pause needs ticks often (every few
    /// tens of ms) rather than a few times a second.
    pub fn busy(&self, now: Instant) -> bool {
        !self.duck.done(now)
            || !self.fade.done(now)
            || self.pause_at.is_some()
            || matches!(self.air, Air::Ducking { .. } | Air::Restoring { .. })
    }

    /// The listener paused (or a pause fade runs): nothing new airs.
    pub fn user_paused(&self) -> bool {
        self.app.paused || self.pause_at.is_some()
    }

    pub fn on_air(&self) -> Option<&OnAir> {
        match &self.air {
            Air::Ducking { item, .. } | Air::Airing { item, .. } => Some(item),
            _ => None,
        }
    }

    /// The station's latest note, while it is fresh.
    pub fn note(&self, now: Instant) -> Option<&str> {
        self.note
            .as_ref()
            .filter(|(_, at)| now.saturating_duration_since(*at) < NOTE_FOR)
            .map(|(t, _)| t.as_str())
    }

    fn log(&mut self, out: &mut Vec<Out>, text: impl Into<String>, value: Value) {
        self.note = Some((text.into(), Instant::now()));
        out.push(Out::Log(value));
    }

    fn fade_length(&self) -> Duration {
        Duration::from_secs_f64(self.settings.fade_seconds.max(0.))
    }

    fn duck_length(&self) -> Duration {
        self.fade_length().max(MIN_DUCK)
    }

    /// The music volume, if it moved enough to send (always when `force`
    /// or when the ramps are done and it differs at all).
    fn volume_out(&mut self, now: Instant, force: bool, out: &mut Vec<Out>) {
        let v = (self.music_volume(now) * 100.).round() / 100.;
        let settled = self.duck.done(now) && self.fade.done(now);
        let send = match self.sent_volume {
            None => true,
            Some(sent) => force || (sent - v).abs() >= VOLUME_STEP || (settled && sent != v),
        };
        if send {
            self.sent_volume = Some(v);
            out.push(Out::MusicVolume(v));
        }
    }

    /// Starts the music: the first commands.
    pub fn start(&mut self, start: f64, now: Instant) -> Vec<Out> {
        let mut out = vec![];
        self.volume_out(now, true, &mut out);
        out.push(Out::Music(self.app.start(start)));
        out
    }

    /// An event from the music mpv.
    pub fn music_event(&mut self, event: &Event) -> Vec<Out> {
        self.app.apply(event).map(Out::Music).into_iter().collect()
    }

    /// A key. `time_pos` is the music's exact position.
    pub fn key(&mut self, key: Key, time_pos: Option<f64>, page: usize, now: Instant) -> Vec<Out> {
        let finished = matches!(self.app.state, State::Ended | State::Error(_));
        if key == Key::PlayPause && !finished {
            return self.play_pause(now);
        }
        let mut out = vec![];
        match self.app.key(key, time_pos, page) {
            Some(Command::SetVolume(v)) => {
                self.volume_out(now, true, &mut out);
                out.push(Out::SegmentVolume(f64::from(v)));
            }
            Some(c) => out.push(Out::Music(c)),
            None => {}
        }
        out
    }

    /// Space: fade out then pause, or resume and fade in.
    fn play_pause(&mut self, now: Instant) -> Vec<Out> {
        let mut out = vec![];
        let length = self.fade_length();
        let seconds = round2(length.as_secs_f64());
        let airing = matches!(self.air, Air::Airing { .. });
        if self.pause_at.take().is_some() {
            // Changed their mind during the fade-out.
            self.fade = Ramp::new(self.fade.at(now), 1., now, length);
            self.log(&mut out, "fade in", json!({"event": "fade", "direction": "in", "seconds": seconds, "from": round2(self.fade.from)}));
            if airing {
                out.push(Out::SegmentPause(false));
            }
        } else if self.app.paused {
            self.fade = Ramp::new(0., 1., now, length);
            self.volume_out(now, true, &mut out);
            out.push(Out::Music(Command::SetPaused(false)));
            if airing {
                out.push(Out::SegmentPause(false));
            }
            self.log(
                &mut out,
                "fade in",
                json!({"event": "fade", "direction": "in", "seconds": seconds, "from": 0.0}),
            );
        } else {
            if let Air::Ducking { .. } = self.air {
                // Not yet on: it airs later.
                self.air = Air::Idle;
                self.duck = Ramp::new(self.duck.at(now), 1., now, MIN_DUCK);
            }
            if airing {
                out.push(Out::SegmentPause(true));
            }
            if length.is_zero() {
                out.push(Out::Music(Command::SetPaused(true)));
            } else {
                self.fade = Ramp::new(self.fade.at(now), 0., now, length);
                self.pause_at = Some(now + length);
            }
            self.log(&mut out, "fade out", json!({"event": "fade", "direction": "out", "seconds": seconds, "from": round2(self.fade.from)}));
        }
        out
    }

    /// Time passes: ramps step, a fade-out pauses, a duck ends and the
    /// segment starts, `segments/` is read.
    pub fn tick(&mut self, now: Instant, utc: DateTime<Utc>) -> Vec<Out> {
        let mut out = vec![];
        if self.pause_at.is_some_and(|at| now >= at) {
            self.pause_at = None;
            self.volume_out(now, true, &mut out);
            out.push(Out::Music(Command::SetPaused(true)));
            self.log(&mut out, "paused", json!({"event": "fade", "direction": "out", "done": true, "volume": self.sent_volume}));
        }
        match &self.air {
            Air::Ducking { until, .. } if now >= *until => {
                let Air::Ducking { item, .. } = std::mem::replace(&mut self.air, Air::Idle) else {
                    unreachable!()
                };
                let sound = item.effect.then(|| self.settings.radio.clone());
                out.push(Out::SegmentPlay {
                    path: item.audio.clone(),
                    graph: sound.as_ref().map(RadioSound::graph),
                    volume: f64::from(self.app.volume),
                });
                let text = format!("ON AIR: {} {}", item.kind, item.id);
                let value = json!({
                    "event": "on_air",
                    "id": item.id,
                    "kind": item.kind,
                    "effect": if item.effect { "am_1930s" } else { "none" },
                    "priority": item.ready.as_ref().map(|r| r.segment.priority),
                    "music_volume": self.sent_volume,
                });
                self.air = Air::Airing {
                    item,
                    aired_at: utc,
                    played: 0.,
                    sound,
                };
                self.log(&mut out, text, value);
            }
            Air::Restoring { until } if now >= *until => {
                self.air = Air::Idle;
                self.next_scan = now;
                self.volume_out(now, true, &mut out);
                self.log(
                    &mut out,
                    "music back",
                    json!({"event": "music_back", "volume": self.sent_volume}),
                );
            }
            Air::Idle if now >= self.next_scan => {
                self.next_scan = now + SCAN_EVERY;
                self.scan(now, utc, &mut out);
            }
            _ => {}
        }
        self.volume_out(now, false, &mut out);
        out
    }

    /// Reads `segments/` and starts airing the best ready one, if the
    /// policy allows.
    fn scan(&mut self, now: Instant, utc: DateTime<Utc>, out: &mut Vec<Out>) {
        let log = segments::read_aired(&self.spool.aired);
        let mut done = log.ids.clone();
        done.extend(self.done.iter().cloned());
        let found = segments::scan(&self.spool.segments, utc, &done);
        for id in found.expired {
            if self.reported.insert(id.clone()) {
                let text = format!("skipped {id}: expired");
                self.log(
                    out,
                    text,
                    json!({"event": "skipped", "id": id, "reason": "expired"}),
                );
            }
        }
        for (path, why) in found.broken {
            let key = path.display().to_string();
            if self.reported.insert(key.clone()) {
                self.log(
                    out,
                    format!("bad segment {key}"),
                    json!({"event": "skipped", "file": key, "reason": why}),
                );
            }
        }
        let Some(best) = found.ready.into_iter().next() else {
            self.hold = None;
            return;
        };
        if self.user_paused() {
            self.hold = Some("paused".into());
            return;
        }
        let policy = Policy {
            min_gap_minutes: self.settings.min_gap_minutes,
            max_per_hour: self.settings.max_per_hour,
        };
        match policy.check(&log, utc) {
            Err(Hold::Gap(free)) => {
                let local = free.with_timezone(&chrono::Local).format("%H:%M:%S");
                self.hold = Some(format!("next jingle at {local} (min gap)"));
            }
            Err(Hold::HourFull) => {
                self.hold = Some(format!("{} jingles this hour (max)", policy.max_per_hour));
            }
            Ok(()) => {
                self.hold = None;
                let item = OnAir {
                    id: best.segment.id.clone(),
                    kind: best.segment.kind.clone(),
                    transcript: best.segment.transcript.clone(),
                    audio: best.audio_path.clone(),
                    effect: best.segment.wants_radio_effect(),
                    ready: Some(best),
                };
                self.duck_for(item, now, out);
            }
        }
    }

    /// Ducks the music; `item` starts when it is down.
    fn duck_for(&mut self, item: OnAir, now: Instant, out: &mut Vec<Out>) {
        let length = self.duck_length();
        let to = duck_factor(self.settings.duck_level);
        self.duck = Ramp::new(self.duck.at(now), to, now, length);
        let text = format!("ducking for {}", item.id);
        let value = json!({
            "event": "duck",
            "id": item.id,
            "from_volume": round2(self.music_volume(now)),
            "to_volume": round2(f64::from(self.app.volume) * to * self.fade.to),
            "level_percent": (self.settings.duck_level * 100.).round(),
            "seconds": round2(length.as_secs_f64()),
        });
        self.air = Air::Ducking {
            item,
            until: now + length,
        };
        self.log(out, text, value);
    }

    /// A settings preview: the audio airs over ducked music (no aired
    /// file); `effect` plays it through the live radio effect.
    pub fn preview(&mut self, track: &str, audio: PathBuf, effect: bool, now: Instant) -> Vec<Out> {
        let mut out = vec![];
        if !matches!(self.air, Air::Idle) {
            self.log(
                &mut out,
                "busy: something is on air",
                json!({"event": "preview", "track": track, "refused": "on air"}),
            );
            return out;
        }
        let item = OnAir {
            id: format!("{track}-preview"),
            kind: "preview".into(),
            transcript: String::new(),
            audio,
            effect,
            ready: None,
        };
        self.duck_for(item, now, &mut out);
        out
    }

    /// An event from the segment mpv.
    pub fn segment_event(&mut self, event: &Event, now: Instant) -> Vec<Out> {
        let mut out = vec![];
        match event {
            Event::Position(p) => {
                if let Air::Airing { played, .. } = &mut self.air {
                    *played = played.max(*p);
                }
            }
            Event::Ended(End::Finished) => self.finish(true, None, now, &mut out),
            Event::Ended(End::Failed(why)) => self.finish(false, Some(why.clone()), now, &mut out),
            Event::Exited(words) => {
                let why = words.clone().unwrap_or_else(|| "mpv exited".into());
                self.finish(false, Some(why), now, &mut out)
            }
            _ => {}
        }
        out
    }

    /// The segment ended (or failed, or the player quits): write aired/,
    /// bring the music back.
    fn finish(&mut self, completed: bool, error: Option<String>, now: Instant, out: &mut Vec<Out>) {
        let Air::Airing {
            item,
            aired_at,
            played,
            ..
        } = std::mem::replace(&mut self.air, Air::Idle)
        else {
            return;
        };
        match &item.ready {
            Some(ready) => {
                self.done.insert(ready.segment.id.clone());
                let played = if completed {
                    played.max(ready.segment.duration_seconds)
                } else {
                    played
                };
                if completed || played > 0.5 {
                    match segments::write_aired(
                        &self.spool.aired,
                        &ready.segment,
                        aired_at,
                        played,
                        completed,
                    ) {
                        Ok(path) => {
                            let text = format!("aired {}", ready.segment.id);
                            self.log(
                                out,
                                text,
                                json!({
                                    "event": "aired",
                                    "id": ready.segment.id,
                                    "file": path.display().to_string(),
                                    "played_seconds": round2(played),
                                    "completed": completed,
                                }),
                            );
                        }
                        Err(e) => {
                            let text = format!("aired/ not written: {e:#}");
                            self.log(out, text, json!({"event": "error", "id": ready.segment.id, "message": format!("{e:#}")}));
                        }
                    }
                } else {
                    let why = error.unwrap_or_else(|| "it did not play".into());
                    let text = format!("could not air {}: {why}", ready.segment.id);
                    self.log(
                        out,
                        text,
                        json!({"event": "skipped", "id": ready.segment.id, "reason": why}),
                    );
                }
            }
            None => {
                let text = format!("{} done", item.id);
                self.log(
                    out,
                    text,
                    json!({"event": "preview_done", "id": item.id, "error": error}),
                );
            }
        }
        let length = self.duck_length();
        self.duck = Ramp::new(self.duck.at(now), 1., now, length);
        self.air = Air::Restoring {
            until: now + length,
        };
        self.log(
            out,
            "music coming back",
            json!({"event": "unduck", "seconds": round2(length.as_secs_f64())}),
        );
    }

    /// New player settings (the settings screen saved, or the file
    /// changed): the playing segment's effect and the duck follow at once.
    pub fn set_settings(&mut self, new: PlayerSettings, now: Instant) -> Vec<Out> {
        let mut out = vec![];
        let old = std::mem::replace(&mut self.settings, new);
        if let Air::Airing {
            sound: Some(sound), ..
        } = &mut self.air
        {
            match sound.change_to(&self.settings.radio) {
                Change::Nothing => {}
                Change::Commands(c) => out.push(Out::SegmentFilter(c)),
                Change::Rebuild(g) => out.push(Out::SegmentGraph(g)),
            }
            *sound = self.settings.radio.clone();
        }
        let ducked = matches!(self.air, Air::Ducking { .. } | Air::Airing { .. });
        if ducked && old.duck_level != self.settings.duck_level {
            let to = duck_factor(self.settings.duck_level);
            self.duck = Ramp::new(self.duck.at(now), to, now, MIN_DUCK);
        }
        out
    }

    /// The player is quitting: a segment on air is recorded as
    /// interrupted.
    pub fn shutdown(&mut self, now: Instant) -> Vec<Out> {
        let mut out = vec![];
        if matches!(self.air, Air::Airing { .. }) {
            self.finish(false, Some("the player quit".into()), now, &mut out);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::episodes;
    use crate::segments::tests::{at, fixtures};
    use crate::settings::tests::temp_dir;

    struct Rig {
        s: Station,
        t0: Instant,
        dir: PathBuf,
    }

    fn rig(name: &str, segments: &[&str]) -> Rig {
        let dir = temp_dir(&format!("station-{name}"));
        let seg_dir = dir.join("segments");
        std::fs::create_dir_all(&seg_dir).unwrap();
        for id in segments {
            for ext in ["segment.json", "m4a"] {
                std::fs::copy(
                    fixtures().join(format!("{id}.{ext}")),
                    seg_dir.join(format!("{id}.{ext}")),
                )
                .unwrap();
            }
        }
        let t0 = Instant::now();
        let settings = PlayerSettings {
            min_gap_minutes: 0.,
            ..PlayerSettings::default()
        };
        let spool = Spool {
            segments: seg_dir,
            aired: dir.join("aired"),
        };
        let mut s = Station::new(
            App::new(episodes(3), 0, String::new(), 80),
            settings,
            spool,
            t0,
        );
        s.start(0., t0);
        s.music_event(&Event::Paused(false));
        s.music_event(&Event::Playing);
        Rig { s, t0, dir }
    }

    fn ms(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    fn logs(out: &[Out]) -> Vec<String> {
        out.iter()
            .filter_map(|o| match o {
                Out::Log(v) => Some(v["event"].as_str().unwrap().to_string()),
                _ => None,
            })
            .collect()
    }

    fn volumes(out: &[Out]) -> Vec<f64> {
        out.iter()
            .filter_map(|o| match o {
                Out::MusicVolume(v) => Some(*v),
                _ => None,
            })
            .collect()
    }

    const NOW: &str = "2026-12-18T12:00:00Z";

    #[test]
    fn ramps() {
        let t0 = Instant::now();
        let r = Ramp::new(1., 0., t0, Duration::from_secs(1));
        assert_eq!(r.at(t0), 1.);
        assert_eq!(r.at(ms(t0, 250)), 0.75);
        assert_eq!(r.at(ms(t0, 2000)), 0.);
        assert!(!r.done(ms(t0, 999)) && r.done(ms(t0, 1000)));
        assert_eq!(Ramp::hold(0.3, t0).at(t0), 0.3);
        assert!((duck_factor(0.15) - 0.5313).abs() < 1e-3);
    }

    #[test]
    fn airs_by_priority_ducks_and_writes_aired() {
        let Rig { mut s, t0, dir } = rig(
            "airs",
            &["fx-003-station-id", "fx-001-breaking", "fx-004-expired"],
        );
        let out = s.tick(t0, at(NOW));
        assert_eq!(logs(&out), ["skipped", "duck"]);
        let Air::Ducking { item, .. } = &s.air else {
            panic!("{:?}", s.air)
        };
        assert_eq!(item.id, "fx-001-breaking", "priority 90 first");
        // Halfway down, then down.
        let out = s.tick(ms(t0, 350), at(NOW));
        let v = volumes(&out);
        assert!(v.len() == 1 && v[0] < 80. && v[0] > 42., "{v:?}");
        let out = s.tick(ms(t0, 700), at(NOW));
        let play = out.iter().find_map(|o| match o {
            Out::SegmentPlay {
                path,
                graph,
                volume,
            } => Some((path.clone(), graph.clone(), *volume)),
            _ => None,
        });
        let (path, graph, volume) = play.expect("plays");
        assert!(path.ends_with("fx-001-breaking.m4a"));
        assert_eq!((graph, volume), (None, 80.), "no effect asked");
        assert_eq!(logs(&out), ["on_air"]);
        assert!((s.music_volume(ms(t0, 700)) - 80. * duck_factor(0.15)).abs() < 1e-9);
        // Nothing new starts while on air.
        assert!(logs(&s.tick(ms(t0, 2000), at(NOW))).is_empty());
        s.segment_event(&Event::Position(5.), ms(t0, 5000));
        let out = s.segment_event(&Event::Ended(End::Finished), ms(t0, 11000));
        assert_eq!(logs(&out), ["aired", "unduck"]);
        let aired = std::fs::read_to_string(dir.join("aired/fx-001-breaking.aired.json")).unwrap();
        assert!(
            aired.contains(r#""completed": true"#) && aired.contains(r#""played_seconds": 10.7"#),
            "{aired}"
        );
        let out = s.tick(ms(t0, 11000 + 700), at(NOW));
        assert_eq!(logs(&out), ["music_back"]);
        assert_eq!(volumes(&out), [80.]);
        // The next one: station id. The expired one is never reported twice.
        // The gap (0 min) counts from the end of the last airing.
        let out = s.tick(ms(t0, 11000 + 701), at("2026-12-18T12:00:11Z"));
        assert_eq!(logs(&out), ["duck"]);
        assert_eq!(s.on_air().unwrap().id, "fx-003-station-id");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_policy_holds_and_pauses_hold() {
        let Rig { mut s, t0, dir } = rig("policy", &["fx-003-station-id"]);
        s.settings.min_gap_minutes = 5.;
        std::fs::create_dir_all(dir.join("aired")).unwrap();
        std::fs::copy(
            fixtures().join("../aired/fx-003-station-id.aired.json"),
            dir.join("aired/other.aired.json"),
        )
        .unwrap();
        // fx-003 has aired (per aired/): nothing to air at all.
        assert!(logs(&s.tick(t0, at("2026-12-18T10:06:00Z"))).is_empty());
        assert_eq!(s.hold, None);
        std::fs::remove_dir_all(dir.join("aired")).unwrap();
        std::fs::create_dir_all(dir.join("aired")).unwrap();
        let mut log =
            std::fs::read_to_string(fixtures().join("../aired/fx-003-station-id.aired.json"))
                .unwrap();
        log = log.replace("fx-003-station-id\"", "fx-099-old\"");
        std::fs::write(dir.join("aired/fx-099-old.aired.json"), log).unwrap();
        // Aired 10:05:00 for 3.1 s: free from 10:10:03.1.
        assert!(logs(&s.tick(ms(t0, 1000), at("2026-12-18T10:08:00Z"))).is_empty());
        assert!(
            s.hold.as_deref().unwrap().contains("min gap"),
            "{:?}",
            s.hold
        );
        // Paused: nothing airs either.
        s.music_event(&Event::Paused(true));
        assert!(logs(&s.tick(ms(t0, 2000), at("2026-12-18T10:20:00Z"))).is_empty());
        assert_eq!(s.hold.as_deref(), Some("paused"));
        s.music_event(&Event::Paused(false));
        assert_eq!(
            logs(&s.tick(ms(t0, 3000), at("2026-12-18T10:20:00Z"))),
            ["duck"]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn effect_segments_get_the_graph_and_live_changes() {
        let Rig { mut s, t0, dir } = rig("effect", &[]);
        let json = std::fs::read_to_string(fixtures().join("fx-003-station-id.segment.json"))
            .unwrap()
            .replace("\"transcript\"", "\"effect\": \"am_1930s\", \"transcript\"");
        std::fs::write(dir.join("segments/fx-003-station-id.segment.json"), json).unwrap();
        std::fs::copy(
            fixtures().join("fx-003-station-id.m4a"),
            dir.join("segments/fx-003-station-id.m4a"),
        )
        .unwrap();
        s.tick(t0, at(NOW));
        let out = s.tick(ms(t0, 700), at(NOW));
        let graph = out.iter().find_map(|o| match o {
            Out::SegmentPlay { graph, .. } => graph.clone(),
            _ => None,
        });
        assert!(graph.unwrap().contains("highpass@lc1=f=300"));
        let mut new = s.settings.clone();
        new.radio.hiss = 1.;
        let out = s.set_settings(new.clone(), ms(t0, 1000));
        match &out[..] {
            [Out::SegmentFilter(c)] => assert_eq!(c[0].target, "amix@mix"),
            other => panic!("{other:?}"),
        }
        new.radio.wow = 0.;
        assert!(matches!(
            &s.set_settings(new.clone(), ms(t0, 1100))[..],
            [Out::SegmentGraph(_)]
        ));
        assert!(
            s.set_settings(new.clone(), ms(t0, 1200)).is_empty(),
            "no change"
        );
        // The duck level follows at once.
        new.duck_level = 0.6;
        s.set_settings(new, ms(t0, 1300));
        assert!((s.music_volume(ms(t0, 1600)) - 80. * duck_factor(0.6)).abs() < 1e-9);
        // Quitting mid-air records an interrupted airing.
        s.segment_event(&Event::Position(1.2), ms(t0, 1700));
        let out = s.shutdown(ms(t0, 1800));
        assert_eq!(logs(&out), ["aired", "unduck"]);
        let aired =
            std::fs::read_to_string(dir.join("aired/fx-003-station-id.aired.json")).unwrap();
        assert!(
            aired.contains(r#""completed": false"#) && aired.contains(r#""played_seconds": 1.2"#),
            "{aired}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn space_fades_out_before_pausing_and_in_after() {
        let Rig { mut s, t0, dir } = rig("fade", &[]);
        s.tick(t0, at(NOW));
        let out = s.key(Key::PlayPause, None, 10, t0);
        assert_eq!(logs(&out), ["fade"]);
        assert!(
            !out.contains(&Out::Music(Command::SetPaused(true))),
            "not yet"
        );
        let v = volumes(&s.tick(ms(t0, 350), at(NOW)));
        assert_eq!(v, [40.]);
        let out = s.tick(ms(t0, 700), at(NOW));
        assert_eq!(volumes(&out), [0.]);
        assert!(out.contains(&Out::Music(Command::SetPaused(true))));
        s.music_event(&Event::Paused(true));
        // Resume: volume 0 first, then unpause, then up over 0.7 s.
        let out = s.key(Key::PlayPause, None, 10, ms(t0, 2000));
        assert_eq!(
            &out[..2],
            [Out::MusicVolume(0.), Out::Music(Command::SetPaused(false))]
        );
        s.music_event(&Event::Paused(false));
        assert_eq!(volumes(&s.tick(ms(t0, 2350), at(NOW))), [40.]);
        assert_eq!(volumes(&s.tick(ms(t0, 2700), at(NOW))), [80.]);
        // Space during the fade-out cancels it.
        s.key(Key::PlayPause, None, 10, ms(t0, 3000));
        s.tick(ms(t0, 3350), at(NOW));
        let out = s.key(Key::PlayPause, None, 10, ms(t0, 3350));
        assert_eq!(logs(&out), ["fade"]);
        let out = s.tick(ms(t0, 5000), at(NOW));
        assert!(!out.contains(&Out::Music(Command::SetPaused(true))));
        assert_eq!(s.music_volume(ms(t0, 5000)), 80.);
        // A zero fade pauses at once.
        s.settings.fade_seconds = 0.;
        let out = s.key(Key::PlayPause, None, 10, ms(t0, 6000));
        assert!(out.contains(&Out::Music(Command::SetPaused(true))));
        // Volume keys scale the ducked, faded volume.
        let out = s.key(Key::VolumeDown, None, 10, ms(t0, 7000));
        assert_eq!(out, [Out::MusicVolume(75.), Out::SegmentVolume(75.)]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn previews_duck_and_write_nothing() {
        let Rig { mut s, t0, dir } = rig("preview", &[]);
        let out = s.preview("voice", fixtures().join("fx-003-station-id.m4a"), false, t0);
        assert_eq!(logs(&out), ["duck"]);
        let out = s.preview("voice", fixtures().join("fx-003-station-id.m4a"), true, t0);
        assert_eq!(logs(&out), ["preview"], "busy");
        s.tick(ms(t0, 700), at(NOW));
        assert_eq!(s.on_air().unwrap().kind, "preview");
        let out = s.segment_event(&Event::Ended(End::Finished), ms(t0, 4000));
        assert_eq!(logs(&out), ["preview_done", "unduck"]);
        assert!(!dir.join("aired").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
