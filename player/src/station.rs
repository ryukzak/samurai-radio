//! The station: the music [`App`] plus what airs over it. It watches
//! `segments/`, ducks the music, plays a segment on the second mpv (with
//! the live radio effect when the segment asks for it), brings the music
//! back and writes `aired/<id>.aired.json`. It also fades the music out
//! before a pause and in after it.
//!
//! Like [`App`], it has no terminal and no mpv: it takes events, keys and
//! the time, and answers with [`Out`]s that the TUI or headless mode carry
//! out. Volumes ramp in small steps sent on each tick.

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, Utc};
use serde_json::{Value, json};

use crate::app::{App, Command, Key, State};
use crate::effect::{Change, RadioSound};
use crate::jingles::{self, Dirs, Jingle};
use crate::mpv::{End, Event, FilterCommand};
use crate::player_settings::{AirMode, PlayerSettings};
use crate::schedule::{Entry, Schedule};
use crate::segments::{self, Hold, Policy};
pub use crate::transition::Ramp;
use crate::transition::{Curve, factor};

mod air;
mod airing;
pub mod blocks;
pub mod music;
mod slotting;
pub use air::{Air, Break, How, OnAir, Playing};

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
    /// Seek the playing segment to this position (seconds).
    SegmentSeek(f64),
    /// Stop the segment (a skip, after its fade-out).
    SegmentStop,
    /// Start the radio-static bed on the noise mpv, silent.
    StaticStart,
    /// The static's mpv volume (0–100).
    StaticVolume(f64),
    /// The tuning whistle's level in the static (0–1).
    StaticSweep(f64),
    /// Stop the static (it is silent).
    StaticStop,
    /// A JSON line for headless mode (the TUI shows its text).
    Log(Value),
    /// The time-shift's own mpvs.
    Replay(crate::replay::ROut),
}

/// The jingle on air, as the NOW line shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct JingleNow {
    /// "news", "breaking", "station_id".
    pub kind: String,
    /// The rolling line: the segment's title, else the jingle's title,
    /// else the first words of its text.
    pub headline: String,
    pub position: f64,
    /// Its length (at least `position`; 0 while unknown).
    pub duration: f64,
    /// When it went on air.
    pub started: Instant,
    /// Who reads it (cast): "Gogo Yubari"; a duet "Hattori Hanzō, with
    /// Gogo", the one speaking now first. None: the segment names no
    /// speaker.
    pub speaker: Option<String>,
    /// The same by call names, for a narrow line: "Gogo"; a duet "Hanzō,
    /// with Gogo".
    pub speaker_short: Option<String>,
}

/// The headline of a jingle on air: the segment's `title`, else the
/// jingle's own title (not a bare id), else the first words of its text.
pub fn headline(item: &OnAir) -> String {
    let segment_title = item.ready.as_ref().and_then(|r| r.segment.title.as_deref());
    let own = Some(item.title.as_str()).filter(|t| *t != item.id);
    for t in [segment_title, own].into_iter().flatten() {
        let t = tidy_title(&t.split_whitespace().collect::<Vec<_>>().join(" "));
        if !t.is_empty() {
            return t;
        }
    }
    first_words_within(&item.transcript, 60)
}

/// Drops git's repeated merge wording from a title: "Merge track/writer into
/// master (7 commits): Merge track/writer: T3c merge news" -> "writer: T3c
/// merge news".
pub fn tidy_title(t: &str) -> String {
    let mut t = t.trim();
    // "Merge track/x into master (N commits): " / "Merge branch 'x' into y: "
    if let Some((head, tail)) = t.strip_prefix("Merge ").and_then(|r| r.split_once(": "))
        && head.contains(" into ")
    {
        t = tail.trim();
    }
    // "Merge track/writer: T3c ..." -> "writer: T3c ..."
    if let Some(rest) = t.strip_prefix("Merge ") {
        let rest = rest.strip_prefix("track/").unwrap_or(rest);
        return rest.trim().to_string();
    }
    t.to_string()
}

/// The first whole words of `text` that fit in `max_chars` characters ("…"
/// when cut).
pub fn first_words_within(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        let len = out.chars().count() + usize::from(!out.is_empty()) + word.chars().count();
        if len > max_chars {
            if out.is_empty() {
                out = word.chars().take(max_chars).collect();
            }
            out.push('…');
            return out;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// Something that happened, for the timeline. Kept across runs in
/// `$RADIO_HOME/state/player-history.json` (player-private).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Past {
    Music {
        number: u32,
        label: String,
        from: f64,
        to: f64,
        started: DateTime<Local>,
    },
    Jingle {
        at: DateTime<Local>,
        id: String,
        kind: String,
        title: String,
        seconds: f64,
        completed: bool,
        /// How it went on air (older history has none).
        #[serde(default, deserialize_with = "How::lenient")]
        how: Option<How>,
    },
    Pause {
        at: DateTime<Local>,
        seconds: f64,
    },
}

/// How many log lines the station keeps.
pub const LOG_LINES: usize = 5000;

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
    duck: Curve,
    /// The radio static's level (mpv volume factor, 0–1).
    noise: Curve,
    /// The tuning whistle's level, 0–1.
    sweep: Curve,
    /// The static mpv is playing the bed.
    noise_on: bool,
    sent_noise: Option<f64>,
    sent_sweep: Option<f64>,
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
    /// "waiting for X to be voiced (v)": a due timed jingle has no audio
    /// yet (the music plays on). Kept apart so the scan does not clear it.
    waiting: Option<String>,
    note: Option<(String, Instant)>,
    /// The studio's folders (scripts, library, state).
    pub dirs: Dirs,
    /// What the user scheduled.
    pub schedule: Schedule,
    /// The episode ended and "after this track" jingles air before the
    /// next one.
    between: Option<Break>,
    next_due_check: Instant,
    /// The episode on now: since when, from where.
    pub(crate) music_since: Option<(DateTime<Local>, f64)>,
    paused_since: Option<DateTime<Local>>,
    /// What happened (oldest first), for the timeline; earlier runs too
    /// when `history_path` is set.
    pub history: Vec<Past>,
    /// ON AIR · MUTED: the station runs live (jingles air, the day goes on),
    /// the listener hears nothing (`M`).
    pub muted: bool,
    /// When this player started (the day scrubber: before it, the station
    /// was off unless the log says otherwise).
    pub booted: DateTime<Utc>,
    /// The first and the last slots tick of this run (UTC): a slot whose
    /// window closed before the first, or inside a long gap, was missed
    /// because the station was off air.
    pub(crate) slots_first_tick: Option<DateTime<Utc>>,
    pub(crate) slots_last_tick: Option<DateTime<Utc>>,
    /// Time-shift: the listener hears the day again from a past moment
    /// (the station runs on, silent for them).
    pub replay: Option<crate::replay::Replay>,
    /// Started again for a new build (the commit): breaking news about it is due.
    pub after_update: Option<String>,
    history_path: Option<PathBuf>,
    /// Where every log line is appended ([`crate::station_log`]); None in
    /// tests and headless runs.
    log_path: Option<PathBuf>,
    /// When the LOG file was last pruned to 48 hours.
    log_pruned: Instant,
    /// Recent notes with their time, newest last.
    pub log_lines: VecDeque<(DateTime<Local>, String)>,
    /// The writer's and the voice's story lines ([`crate::log_story`]),
    /// oldest first.
    pub track_lines: VecDeque<(DateTime<Local>, crate::station_log::Source, String)>,
    /// `logs/voice-watch.log`, read for the voice's lines (with the log file).
    voice_tail: Option<crate::voice_tail::VoiceTail>,
    /// Merge news that airs by itself (G3).
    pub asap: crate::asap::Asap,
    next_asap: Instant,
    /// "back on air after update abc1234", since when.
    banner: Option<(String, Instant)>,
    /// Restarted while paused: start the music paused (AIR-4).
    start_paused: bool,
    /// The program clock's day file (None: the old free schedule).
    pub slots: Option<crate::slots::Desk>,
    /// A meeting's planned silence, while it lasts (P7.1).
    silence: Option<blocks::Silence>,
    /// Where the playlist is kept (None: not kept, tests).
    playlist_path: Option<PathBuf>,
}

/// A played stretch shorter than this, closed by a seek, is not kept.
pub const MIN_STRETCH_SECONDS: f64 = 3.0;
/// A skipped jingle fades out this fast.
pub const SKIP_FADE: Duration = Duration::from_millis(400);
/// A jingle seek moves this far.
pub const JINGLE_SEEK: f64 = 5.;

/// How many timeline items are kept (across runs).
pub const HISTORY_KEEP: usize = 300;

/// `$RADIO_HOME/state/player-history.json`.
pub fn history_path() -> PathBuf {
    crate::home::radio_home()
        .join("state")
        .join("player-history.json")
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
        let dirs = Dirs::under(spool.segments.parent().unwrap_or(std::path::Path::new(".")));
        Self {
            app,
            settings,
            spool,
            air: Air::Idle,
            duck: Curve::hold(1., now),
            noise: Curve::hold(0., now),
            sweep: Curve::hold(0., now),
            noise_on: false,
            sent_noise: None,
            sent_sweep: None,
            fade: Ramp::hold(1., now),
            pause_at: None,
            sent_volume: None,
            next_scan: now,
            reported: HashSet::new(),
            done: HashSet::new(),
            hold: None,
            waiting: None,
            note: None,
            dirs,
            schedule: Schedule::default(),
            between: None,
            next_due_check: now,
            music_since: None,
            paused_since: None,
            history: vec![],
            muted: false,
            booted: Utc::now(),
            slots_first_tick: None,
            slots_last_tick: None,
            replay: None,
            after_update: None,
            history_path: None,
            log_path: None,
            log_pruned: Instant::now(),
            log_lines: VecDeque::new(),
            track_lines: VecDeque::new(),
            voice_tail: None,
            asap: crate::asap::Asap::default(),
            next_asap: now,
            banner: None,
            start_paused: false,
            slots: None,
            silence: None,
            playlist_path: None,
        }
    }

    /// The same station, remembering which merge news it scheduled in
    /// `path` (G3).
    pub fn with_asap(mut self, path: PathBuf) -> Self {
        self.asap = crate::asap::Asap::load(path, Utc::now());
        self
    }

    /// The station asked for a restart (a new build): the music fades out
    /// over `length`; the caller exits when it is done.
    pub fn fade_out_for_restart(
        &mut self,
        commit: &str,
        now: Instant,
        length: Duration,
    ) -> Vec<Out> {
        let mut out = vec![];
        self.pause_at = None;
        self.fade = Ramp::new(self.fade.at(now), 0., now, length);
        let text = format!(
            "update {} is ready: fading out, back in a moment",
            crate::restart::short(commit)
        );
        self.log(
            &mut out,
            text,
            json!({"event": "restart", "commit": commit, "fade_seconds": round2(length.as_secs_f64())}),
        );
        out
    }

    /// Started again after a restart: the music fades in over `length`
    /// and `banner` shows for [`crate::restart::BANNER_FOR`]. Call before
    /// [`Station::start`].
    pub fn back_after_update(
        &mut self,
        banner: String,
        now: Instant,
        length: Duration,
    ) -> Vec<Out> {
        let mut out = vec![];
        self.fade = Ramp::new(0., 1., now, length);
        self.banner = Some((banner.clone(), now));
        self.log(
            &mut out,
            banner.clone(),
            json!({"event": "resumed_after_update", "banner": banner, "fade_in_seconds": round2(length.as_secs_f64())}),
        );
        out
    }

    /// Started again after a restart that came while the listener had
    /// paused: the music stays paused and silent (AIR-4). Call before
    /// [`Station::start`].
    pub fn back_after_update_paused(&mut self, banner: String, now: Instant) -> Vec<Out> {
        let mut out = vec![];
        self.fade = Ramp::hold(0., now);
        self.start_paused = true;
        self.paused_since = Some(Local::now());
        self.banner = Some((banner.clone(), now));
        self.log(
            &mut out,
            format!("{banner} (paused, as you left it)"),
            json!({"event": "resumed_after_update", "banner": banner, "paused": true}),
        );
        out
    }

    /// The listener paused (or a fade to pause runs).
    pub fn is_paused(&self) -> bool {
        self.app.paused || self.pause_at.is_some()
    }

    /// A jingle is on the way, on air, or its tail is still playing: a
    /// restart waits for it (AIR-1).
    pub fn holds_restart(&self) -> bool {
        !matches!(self.air, Air::Idle)
    }

    /// The "back on air after update" line, while it is fresh.
    pub fn banner(&self, now: Instant) -> Option<&str> {
        self.banner
            .as_ref()
            .filter(|(_, at)| now.saturating_duration_since(*at) < crate::restart::BANNER_FOR)
            .map(|(t, _)| t.as_str())
    }

    /// Merge news: schedules what was voiced, refreshes the placeholders.
    fn asap_tick(&mut self, utc: DateTime<Utc>, out: &mut Vec<Out>) {
        let mut aired = segments::read_aired(&self.spool.aired).ids;
        aired.extend(self.done.iter().cloned());
        let delay = self.settings.asap_delay_seconds;
        for s in self
            .asap
            .plan(&self.dirs, &aired, &mut self.schedule, delay, utc)
        {
            let local = crate::timefmt::hms(s.at);
            let text = format!("{}: {} at {local}", crate::asap::LABEL, s.title);
            self.log(
                out,
                text,
                json!({"event": "scheduled", "reason": "asap", "id": s.id, "entry": s.n,
                       "at": crate::segments::timestamp(s.at), "delay_seconds": delay}),
            );
        }
        if self.asap.refresh_placeholders(&self.dirs, utc) {
            let rows = self.asap.placeholders.clone();
            if let Some(first) = rows.first() {
                self.say(first.clone());
            }
            out.push(Out::Log(
                json!({"event": "merge_news", "placeholders": rows}),
            ));
        }
    }

    /// The same station, keeping its timeline history in `path` (read
    /// now; a missing or broken file starts empty).
    pub fn with_history(mut self, path: PathBuf) -> Self {
        self.history = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<Past>>(&b).ok())
            .unwrap_or_default();
        self.history_path = Some(path);
        self
    }

    /// The same station, its LOG kept in `path`: the last 48 hours are
    /// read back (older lines dropped from the file), and every new line is
    /// appended there.
    pub fn with_log(mut self, path: PathBuf) -> Self {
        use crate::station_log::Source;
        let mut lines = VecDeque::new();
        let mut tracks = VecDeque::new();
        for (at, source, text) in crate::station_log::load_all(&path, Utc::now()) {
            match source {
                Source::Player => lines.push_back((at, text)),
                _ => tracks.push_back((at, source, text)),
            }
        }
        while lines.len() > LOG_LINES {
            lines.pop_front();
        }
        while tracks.len() > LOG_LINES {
            tracks.pop_front();
        }
        // Lines said before this (the schedule's errors) stay last.
        lines.extend(self.log_lines.drain(..));
        self.log_lines = lines;
        let voice = path.with_file_name("voice-watch.log");
        self.voice_tail = Some(crate::voice_tail::VoiceTail::new(
            voice,
            tracks
                .iter()
                .filter(|l| l.1 == Source::Voice)
                .map(|(at, _, t)| (*at, t.clone())),
        ));
        self.track_lines = tracks;
        self.log_path = Some(path);
        self
    }

    /// A story line from the writer or the voice (for the LOG and its file).
    pub fn note_from(
        &mut self,
        source: crate::station_log::Source,
        at: DateTime<Local>,
        text: impl Into<String>,
    ) {
        let text = text.into();
        if let Some(path) = &self.log_path {
            crate::station_log::append_from(path, at, source, &text);
        }
        // Kept in time order (a backfilled line may be older).
        let i = self.track_lines.partition_point(|l| l.0 <= at);
        self.track_lines.insert(i, (at, source, text));
        while self.track_lines.len() > LOG_LINES {
            self.track_lines.pop_front();
        }
    }

    /// The voice's new lines in `logs/voice-watch.log` (with a log file
    /// only; once per tick).
    pub fn read_voice_log(&mut self) {
        let Some(mut tail) = self.voice_tail.take() else {
            return;
        };
        let now = Local::now();
        let since = now - crate::station_log::KEEP;
        for (at, text) in tail.poll(now, since, self.cast()) {
            self.note_from(crate::station_log::Source::Voice, at, text);
        }
        self.voice_tail = Some(tail);
    }

    /// Notes something for the timeline (and its file).
    fn remember(&mut self, p: Past) {
        self.history.push(p);
        if self.history.len() > HISTORY_KEEP {
            let extra = self.history.len() - HISTORY_KEEP;
            self.history.drain(..extra);
        }
        if let Some(path) = &self.history_path
            && let Ok(bytes) = serde_json::to_vec(&self.history)
        {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = crate::home::write_atomically(path, &bytes);
        }
    }

    /// The same station, with this schedule (read from its file).
    pub fn with_schedule(mut self, schedule: Schedule) -> Self {
        if let Some(e) = &schedule.error {
            self.say(e.clone());
        }
        self.schedule = schedule;
        self
    }

    /// A note for the screen and the log (the studio's messages).
    pub fn say(&mut self, text: impl Into<String>) {
        let text = text.into();
        self.note = Some((text.clone(), Instant::now()));
        let at = Local::now();
        if let Some(path) = &self.log_path {
            crate::station_log::append(path, at, &text);
        }
        self.log_lines.push_back((at, text));
        while self.log_lines.len() > LOG_LINES {
            self.log_lines.pop_front();
        }
    }

    /// True while "after this track" jingles air between two episodes.
    pub fn between_tracks(&self) -> bool {
        self.between.is_some()
    }

    /// Notes when the episode changes (for the timeline).
    fn track_music(&mut self, before: (u32, String, f64), outs: &[Out]) {
        let changed = outs
            .iter()
            .any(|o| matches!(o, Out::Music(Command::Play { .. })));
        if changed && let Some((started, from)) = self.music_since.take() {
            self.remember(Past::Music {
                number: before.0,
                label: before.1,
                from,
                to: before.2,
                started,
            });
        }
    }

    fn before(&self) -> (u32, String, f64) {
        (
            self.app.episode().number,
            self.app.now_playing(),
            self.app.position,
        )
    }

    /// The music's mpv volume now: the listener's volume, ducked and faded.
    pub fn music_volume(&self, now: Instant) -> f64 {
        f64::from(self.app.volume)
            * if self.silent() { 0. } else { 1. }
            * self.settings.music_level
            * self.duck.at(now)
            * self.fade.at(now)
    }

    /// The jingles' mpv volume: the listener's volume times the mixer's
    /// jingle level.
    pub fn jingle_volume(&self) -> f64 {
        if self.silent() {
            return 0.;
        }
        f64::from(self.app.volume) * self.settings.jingle_level
    }

    /// The listener hears nothing of the live station: muted, or replaying.
    pub fn silent(&self) -> bool {
        self.muted || self.replay.is_some()
    }

    /// The listener's own levels, unmuted: (music, jingles, duck).
    pub fn replay_levels(&self) -> (f64, f64, f64) {
        let v = f64::from(self.app.volume);
        let m = if self.muted { 0. } else { 1. };
        (
            v * m * self.settings.music_level,
            v * m * self.settings.jingle_level,
            self.settings.duck_level,
        )
    }

    /// The episode on now: since when (UTC), from which offset.
    pub fn music_now(&self) -> Option<(DateTime<Utc>, f64)> {
        self.music_since
            .map(|(t, from)| (t.with_timezone(&Utc), from))
    }

    /// Re-sends the live volumes (after the replay starts or ends).
    pub fn volumes_out(&mut self, now: Instant) -> Vec<Out> {
        let mut out = vec![];
        self.volume_out(now, true, &mut out);
        out.push(Out::SegmentVolume(self.jingle_volume()));
        self.static_out(now, true, &mut out);
        out
    }

    pub fn started_at(&self) -> Option<DateTime<Utc>> {
        Some(self.booted)
    }

    /// M: mute or unmute the listener; the station runs live either way.
    pub fn toggle_mute(&mut self, now: Instant) -> Vec<Out> {
        self.muted = !self.muted;
        let mut out = vec![];
        self.volume_out(now, true, &mut out);
        out.push(Out::SegmentVolume(self.jingle_volume()));
        self.static_out(now, true, &mut out);
        self.say(if self.muted {
            "muted: the station stays on air, you hear nothing (m unmutes)"
        } else {
            "unmuted: live"
        });
        out
    }

    /// True while a ramp or a pending pause needs ticks often (every few
    /// tens of ms) rather than a few times a second.
    pub fn busy(&self, now: Instant) -> bool {
        !self.duck.done(now)
            || !self.noise.done(now)
            || !self.sweep.done(now)
            || !self.fade.done(now)
            || self.pause_at.is_some()
            || matches!(self.air, Air::Ducking { .. } | Air::Restoring { .. })
    }

    /// The music's own ramps (duck, fade) are done (the static may still
    /// move).
    pub fn music_settled(&self, now: Instant) -> bool {
        self.duck.done(now) && self.fade.done(now)
    }

    /// The listener paused (or a pause fade runs): nothing new airs. A
    /// meeting's pause is not the listener's (its welcome back airs).
    pub fn user_paused(&self) -> bool {
        (self.app.paused || self.pause_at.is_some())
            && !self.silence.as_ref().is_some_and(|s| s.music_held)
    }

    pub fn on_air(&self) -> Option<&OnAir> {
        match &self.air {
            Air::Ducking { item, .. } | Air::Airing { item, .. } => Some(item),
            _ => None,
        }
    }

    /// The jingle on air now, for the NOW line (None while music plays or
    /// the music is still ducking).
    pub fn jingle_now(&self) -> Option<JingleNow> {
        let Air::Airing {
            item,
            position,
            length,
            started,
            ..
        } = &self.air
        else {
            return None;
        };
        let duration = item
            .ready
            .as_ref()
            .map(|r| r.segment.duration_seconds)
            .filter(|d| *d > 0.)
            .or(*length)
            .unwrap_or(0.)
            .max(*position);
        let mut headline = headline(item);
        let mut speaker = None;
        let mut speaker_short = None;
        if let Some(seg) = item.ready.as_ref().map(|r| &r.segment) {
            let cast = self.cast();
            let all = seg.speakers();
            if !all.is_empty() {
                // The rolling line opens with who reads it: "GOGO · ...".
                let calls: Vec<String> =
                    all.iter().map(|id| cast.call(id).to_uppercase()).collect();
                headline = format!("{} · {headline}", calls.join(" & "));
                // A duet: the one speaking now, with the others.
                let who = |show: &dyn Fn(&str) -> String| match seg.speaker_at(*position) {
                    Some(now) if all.len() > 1 => {
                        let others: Vec<&str> = all
                            .iter()
                            .filter(|id| **id != now)
                            .map(|id| cast.call(id))
                            .collect();
                        format!("{}, with {}", show(now), others.join(" & "))
                    }
                    _ => all
                        .iter()
                        .map(|id| show(id))
                        .collect::<Vec<_>>()
                        .join(" & "),
                };
                speaker = Some(who(&|id| cast.name(id).to_string()));
                speaker_short = Some(who(&|id| cast.call(id).to_string()));
            }
        }
        Some(JingleNow {
            kind: item.kind.clone(),
            headline,
            position: *position,
            duration,
            started: *started,
            speaker,
            speaker_short,
        })
    }

    /// A seek inside the jingle on air (a click or drag on its bar); to
    /// its end skips the rest.
    pub fn segment_seek(&mut self, target: f64) -> Vec<Out> {
        let Some(j) = self.jingle_now() else {
            return vec![];
        };
        let target = target.clamp(0., j.duration.max(0.));
        if let Air::Airing { position, .. } = &mut self.air {
            *position = target;
        }
        vec![Out::SegmentSeek(target)]
    }

    /// The station's latest note, while it is fresh.
    pub fn note(&self, now: Instant) -> Option<&str> {
        self.note
            .as_ref()
            .filter(|(_, at)| now.saturating_duration_since(*at) < NOTE_FOR)
            .map(|(t, _)| t.as_str())
    }

    fn log(&mut self, out: &mut Vec<Out>, text: impl Into<String>, value: Value) {
        self.say(text);
        out.push(Out::Log(value));
    }

    fn fade_length(&self) -> Duration {
        Duration::from_secs_f64(self.settings.fade_seconds.max(0.))
    }

    fn duck_length(&self) -> Duration {
        self.fade_length().max(MIN_DUCK)
    }

    /// The static's mpv volume now: scaled like the music by the
    /// listener's volume and the pause fades.
    pub fn static_volume(&self, now: Instant) -> f64 {
        if self.silent() {
            return 0.;
        }
        f64::from(self.app.volume) * self.noise.at(now) * self.fade.at(now)
    }

    /// The static's volume and whistle, if they moved enough to send.
    fn static_out(&mut self, now: Instant, force: bool, out: &mut Vec<Out>) {
        if !self.noise_on {
            return;
        }
        let v = (self.static_volume(now) * 100.).round() / 100.;
        let settled = self.noise.done(now) && self.fade.done(now);
        let send = match self.sent_noise {
            None => true,
            Some(sent) => force || (sent - v).abs() >= VOLUME_STEP || (settled && sent != v),
        };
        if send {
            self.sent_noise = Some(v);
            out.push(Out::StaticVolume(v));
        }
        let w = (self.sweep.at(now) * 1000.).round() / 1000.;
        let send = match self.sent_sweep {
            None => true,
            Some(sent) => (sent - w).abs() >= 0.02 || (self.sweep.done(now) && sent != w),
        };
        if send {
            self.sent_sweep = Some(w);
            out.push(Out::StaticSweep(w));
        }
    }

    /// The static is silent and nothing needs it: stop its mpv.
    fn static_stop(&mut self, now: Instant, out: &mut Vec<Out>) {
        let quiet = self.noise.done(now)
            && self.noise.end() == 0.
            && self.sweep.done(now)
            && self.sweep.end() == 0.;
        if self.noise_on && quiet && matches!(self.air, Air::Idle) && self.between.is_none() {
            self.noise_on = false;
            out.push(Out::StaticStop);
            out.push(Out::Log(json!({"event": "static", "on": false})));
        }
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
        if std::mem::take(&mut self.start_paused) {
            out.push(Out::Music(Command::SetPaused(true)));
        }
        out
    }

    /// An event from the music mpv.
    pub fn music_event(&mut self, event: &Event) -> Vec<Out> {
        let before = self.before();
        // The finished episode's length (apply moves on to the next one).
        let before_duration = self.app.duration;
        let finished_url = self.app.episode().url.clone();
        let was_loaded = self.app.loaded();
        let queued = self.app.up_next.len();
        let command = self.app.apply(event);
        if self.app.up_next.len() != queued {
            self.save_playlist();
        }
        if matches!(event, Event::Playing) && !was_loaded && self.music_since.is_none() {
            self.music_since = Some((Local::now(), self.app.position));
        }
        let mut out: Vec<Out> = command.map(Out::Music).into_iter().collect();
        if matches!(event, Event::Ended(End::Finished)) {
            // Close the finished episode at its end.
            let mut b = before;
            b.2 = before_duration.unwrap_or(b.2).max(b.2);
            if let Some((started, from)) = self.music_since.take() {
                self.remember(Past::Music {
                    number: b.0,
                    label: b.1,
                    from,
                    to: b.2,
                    started,
                });
            }
            // Jingles placed before the episode that starts now air here.
            let starting = self.app.episode().url.clone();
            self.schedule.reach_boundary(&finished_url, &starting);
            if !self.schedule.after_track().is_empty() {
                // The next episode waits for the jingles.
                let next = out.iter().find_map(|o| match o {
                    Out::Music(c) => Some(c.clone()),
                    _ => None,
                });
                out.retain(|o| !matches!(o, Out::Music(_)));
                self.between = Some(Break { next });
                self.next_due_check = Instant::now();
                let n = self.schedule.after_track().len();
                self.log(
                    &mut out,
                    format!("track ended: {n} jingle(s) before the next one"),
                    json!({"event": "between_tracks", "jingles": n}),
                );
            }
        } else {
            self.track_music(before, &out);
        }
        out
    }

    /// A key. `time_pos` is the music's exact position.
    pub fn key(&mut self, key: Key, time_pos: Option<f64>, page: usize, now: Instant) -> Vec<Out> {
        // While a jingle airs, ←/→ seek inside the jingle.
        if matches!(key, Key::Forward | Key::Back) && self.jingle_progress().is_some() {
            let by = if key == Key::Forward {
                JINGLE_SEEK
            } else {
                -JINGLE_SEEK
            };
            return self.seek_jingle_by(by);
        }
        let finished = matches!(self.app.state, State::Ended | State::Error(_));
        if key == Key::PlayPause && !finished {
            return self.play_pause(now);
        }
        let before = self.before();
        let queued = self.app.up_next.len();
        let command = self.app.key(key, time_pos, page);
        if self.app.up_next.len() != queued {
            self.save_playlist();
        }
        self.command_out(command, before, time_pos, now)
    }

    /// The jingle on air: (position, length, kind badge). None when no
    /// segment airs (or it is a settings preview).
    pub fn jingle_progress(&self) -> Option<(f64, f64, String)> {
        let Air::Airing {
            item,
            position: pos,
            ..
        } = &self.air
        else {
            return None;
        };
        let ready = item.ready.as_ref()?;
        Some((
            *pos,
            ready.segment.duration_seconds,
            ready.segment.info().badge(),
        ))
    }

    /// A seek inside the jingle on air, by `delta` seconds.
    pub fn seek_jingle_by(&mut self, delta: f64) -> Vec<Out> {
        match self.jingle_progress() {
            Some((pos, _, _)) => self.seek_jingle_to(pos + delta),
            None => vec![],
        }
    }

    /// A seek inside the jingle on air, to `target` seconds (clamped to
    /// the jingle; a skip in progress is not moved).
    pub fn seek_jingle_to(&mut self, target: f64) -> Vec<Out> {
        let Some((_, length, _)) = self.jingle_progress() else {
            return vec![];
        };
        let to = (target.max(0.).min((length - 0.2).max(0.)) * 100.).round() / 100.;
        let mut out = vec![];
        if let Air::Airing {
            position: pos,
            skip: None,
            ..
        } = &mut self.air
        {
            *pos = to;
            out.push(Out::SegmentSeek(to));
            let text = format!("jingle seek {}", crate::timefmt::clock(to));
            self.log(
                &mut out,
                text,
                json!({"event": "jingle_seek", "to": to, "length": length}),
            );
        }
        out
    }

    /// Skips the rest of the jingle on air: it fades out, the music comes
    /// back up, and aired/ records it as skipped where it was cut.
    pub fn skip_jingle(&mut self, now: Instant) -> Vec<Out> {
        let mut out = vec![];
        if let Air::Airing {
            skip,
            position: pos,
            item,
            ..
        } = &mut self.air
            && skip.is_none()
        {
            *skip = Some(now);
            let text = format!("skipping {} at {}", item.id, crate::timefmt::clock(*pos));
            let value = json!({"event": "skip", "id": item.id, "at": *pos});
            self.log(&mut out, text, value);
        } else {
            self.say("nothing on air to skip");
        }
        out
    }

    /// A seek to `target` seconds (a click or drag on the progress bar).
    pub fn seek_to(&mut self, target: f64, time_pos: Option<f64>, now: Instant) -> Vec<Out> {
        let before = self.before();
        let command = self.app.seek_abs(target);
        self.command_out(command, before, time_pos, now)
    }

    /// Sets the volume (the volume slider), with the same outs as +/-.
    pub fn set_volume(&mut self, volume: u32, time_pos: Option<f64>, now: Instant) -> Vec<Out> {
        let before = self.before();
        let command = self.app.set_volume(volume);
        self.command_out(command, before, time_pos, now)
    }

    /// The outs for the app's answer to a key or a seek.
    fn command_out(
        &mut self,
        command: Option<Command>,
        before: (u32, String, f64),
        time_pos: Option<f64>,
        now: Instant,
    ) -> Vec<Out> {
        let mut out = vec![];
        match command {
            Some(Command::SetVolume(v)) => {
                self.volume_out(now, true, &mut out);
                self.static_out(now, true, &mut out);
                let _ = v;
                out.push(Out::SegmentVolume(self.jingle_volume()));
            }
            Some(c) => {
                if matches!(c, Command::Play { .. }) {
                    // The listener picked the next episode: the break ends.
                    self.between = None;
                }
                out.push(Out::Music(c))
            }
            None => {}
        }
        // A seek closes the stretch played so far and starts a new one.
        let seek_to = out.iter().find_map(|o| match o {
            Out::Music(Command::SeekTo(t)) => Some(*t),
            _ => None,
        });
        if let Some(to) = seek_to
            && let Some((started, from)) = self.music_since.take()
        {
            let at = time_pos.unwrap_or(before.2);
            // A stretch of a moment (a held arrow key) is not kept: it
            // would push aired jingles out of the capped history (AIR-8).
            if (at - from).abs() >= MIN_STRETCH_SECONDS {
                self.remember(Past::Music {
                    number: before.0,
                    label: before.1.clone(),
                    from,
                    to: at,
                    started,
                });
            }
            self.music_since = Some((Local::now(), to));
        }
        self.track_music(before, &out);
        out
    }

    /// Space: fade out then pause, or resume and fade in.
    fn play_pause(&mut self, now: Instant) -> Vec<Out> {
        let mut out = vec![];
        self.silence_hands_back();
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
            if let Some(at) = self.paused_since.take() {
                let seconds = (Local::now() - at).num_milliseconds() as f64 / 1000.;
                self.remember(Past::Pause { at, seconds });
            }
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
            self.cancel_ducking(now, &mut out);
            if airing {
                out.push(Out::SegmentPause(true));
            }
            if length.is_zero() {
                self.paused_since = Some(Local::now());
                out.push(Out::Music(Command::SetPaused(true)));
            } else {
                self.fade = Ramp::new(self.fade.at(now), 0., now, length);
                self.pause_at = Some(now + length);
            }
            self.log(&mut out, "fade out", json!({"event": "fade", "direction": "out", "seconds": seconds, "from": round2(self.fade.from)}));
        }
        out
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
                // Rebuilt with the jingle's boost and limiter (AIR-5).
                Change::Rebuild(g) => out.push(Out::SegmentGraph(
                    jingle_graph(Some(g), self.settings.jingle_gain_db).unwrap_or_default(),
                )),
            }
            *sound = self.settings.radio.clone();
        }
        // The duck level follows at once on air (and while a plain duck
        // runs; a break-in keeps its plan and the next one uses it).
        let ducked = match &self.air {
            Air::Airing { item, .. } => !item.between(),
            Air::Ducking { item, .. } => !item.between() && !old.transition.on,
            _ => false,
        };
        // The mixer.
        if old.music_level != self.settings.music_level {
            self.volume_out(now, true, &mut out);
        }
        if old.jingle_level != self.settings.jingle_level {
            out.push(Out::SegmentVolume(self.jingle_volume()));
        }
        if ducked && old.duck_level != self.settings.duck_level {
            let to = duck_factor(self.settings.duck_level);
            self.duck = Ramp::new(self.duck.at(now), to, now, MIN_DUCK).into();
        }
        out
    }

    /// The player is quitting: a segment on air is recorded as
    /// interrupted.
    pub fn shutdown(&mut self, now: Instant) -> Vec<Out> {
        let mut out = vec![];
        if let Air::Airing { row, .. } = &mut self.air {
            // A scheduled or merge-news jingle cut short goes back on the
            // schedule, due at once: it airs again after a restart (AIR-1).
            if let Some(e) = row.take() {
                let when = crate::schedule::When::At { at: Utc::now() };
                let back = self
                    .schedule
                    .add(&e.jingle, &e.title, &e.kind, when, &e.said, e.added_at);
                if let Some(desk) = self.slots.as_mut()
                    && let Some(id) = desk.links.remove(&e.n)
                {
                    desk.links.insert(back.n, id);
                }
                self.log(
                    &mut out,
                    format!("{} was cut short: it airs again on the next start", e.title),
                    json!({"event": "requeued", "jingle": e.jingle, "entry": back.n}),
                );
            }
            self.finish(air::End::Failed("the player quit".into()), now, &mut out);
        }
        // Close the music played so far, so a restart shows it.
        let b = self.before();
        if let Some((started, from)) = self.music_since.take() {
            self.remember(Past::Music {
                number: b.0,
                label: b.1,
                from,
                to: b.2,
                started,
            });
        }
        out
    }
}

/// The jingle's filter graph: its live radio sound (if any), then the extra
/// loudness with a limiter so the boosted peaks stay clean.
pub fn jingle_graph(sound: Option<String>, gain_db: f64) -> Option<String> {
    let boost = (gain_db > 0.).then(|| {
        format!("volume={gain_db:.1}dB,alimiter=limit=0.95:attack=5:release=50:level=disabled")
    });
    match (sound, boost) {
        (Some(s), Some(b)) => Some(format!("{s},{b}")),
        (s, b) => s.or(b),
    }
}

#[cfg(test)]
mod trace;

#[cfg(test)]
mod block_tests;
#[cfg(test)]
mod slot_tests;
#[cfg(test)]
mod tests;
