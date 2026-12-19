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
use crate::segments::{self, Hold, Policy, Ready};
pub use crate::transition::Ramp;
use crate::transition::{Curve, factor};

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
    /// A short name for the screen ("weather", "written by hand").
    pub title: String,
    /// The schedule entry it came from, if any.
    pub entry: Option<u64>,
    /// Between two episodes (the music is stopped, not ducked).
    pub between: bool,
    /// How it went on air: "air now", "scheduled", "after track", "auto",
    /// "preview".
    pub how: String,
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
        /// How it went on air: "air now", "scheduled", "after track",
        /// "auto" (older history has none).
        #[serde(default)]
        how: Option<String>,
    },
    Pause {
        at: DateTime<Local>,
        seconds: f64,
    },
}

/// How many log lines the station keeps.
pub const LOG_LINES: usize = 200;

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
        /// The segment's position now (moves back on a seek).
        position: f64,
        /// The length mpv reported, if it did.
        length: Option<f64>,
        /// When it went on air (the headline scrolls from here).
        started: Instant,
        /// A skip's fade-out started here.
        skip: Option<Instant>,
        /// The effect's values on the segment mpv now.
        sound: Option<RadioSound>,
    },
    /// The music is coming back up (with the break-in: the static tail,
    /// then the music). `between` episodes: the static tail, then the
    /// next episode.
    Restoring {
        until: Instant,
        between: bool,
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
    /// next one: the next episode's Play waits here.
    held_music: Option<Command>,
    between_pending: bool,
    next_due_check: Instant,
    /// The episode on now: since when, from where.
    music_since: Option<(DateTime<Local>, f64)>,
    paused_since: Option<DateTime<Local>>,
    /// What happened (oldest first), for the timeline; earlier runs too
    /// when `history_path` is set.
    pub history: Vec<Past>,
    history_path: Option<PathBuf>,
    /// Recent notes with their time, newest last.
    pub log_lines: VecDeque<(DateTime<Local>, String)>,
    /// Merge news that airs by itself (G3).
    pub asap: crate::asap::Asap,
    next_asap: Instant,
    /// The segment on air came from a merge news row.
    asap_on_air: Option<String>,
    /// "back on air after update abc1234", since when.
    banner: Option<(String, Instant)>,
    /// The schedule row of the segment on air (removed from the schedule
    /// when it went on air): put back if the player quits mid-jingle, so a
    /// restart airs it again (AIR-1).
    airing_entry: Option<Entry>,
    /// Restarted while paused: start the music paused (AIR-4).
    start_paused: bool,
}

/// A played stretch shorter than this, closed by a seek, is not kept.
pub const MIN_STRETCH_SECONDS: f64 = 3.0;
/// A skipped jingle fades out this fast.
pub const SKIP_FADE: Duration = Duration::from_millis(400);
/// A jingle seek moves this far.
pub const JINGLE_SEEK: f64 = 5.;
/// The reason `finish` gets for a skip.
const SKIPPED: &str = "skipped";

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
            held_music: None,
            between_pending: false,
            next_due_check: now,
            music_since: None,
            paused_since: None,
            history: vec![],
            history_path: None,
            log_lines: VecDeque::new(),
            asap: crate::asap::Asap::default(),
            next_asap: now,
            asap_on_air: None,
            banner: None,
            airing_entry: None,
            start_paused: false,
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
        self.log_lines.push_back((Local::now(), text));
        while self.log_lines.len() > LOG_LINES {
            self.log_lines.pop_front();
        }
    }

    /// True while "after this track" jingles air between two episodes.
    pub fn between_tracks(&self) -> bool {
        self.between_pending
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
        f64::from(self.app.volume) * self.duck.at(now) * self.fade.at(now)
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
        Some(JingleNow {
            kind: item.kind.clone(),
            headline: headline(item),
            position: *position,
            duration,
            started: *started,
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
        if self.noise_on && quiet && matches!(self.air, Air::Idle) && !self.between_pending {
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
        let command = self.app.apply(event);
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
                self.held_music = out.iter().find_map(|o| match o {
                    Out::Music(c) => Some(c.clone()),
                    _ => None,
                });
                out.retain(|o| !matches!(o, Out::Music(_)));
                self.between_pending = true;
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
        let command = self.app.key(key, time_pos, page);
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
                out.push(Out::SegmentVolume(f64::from(v)));
            }
            Some(c) => {
                if matches!(c, Command::Play { .. }) && self.between_pending {
                    // The listener picked the next episode: the break ends.
                    self.held_music = None;
                    self.between_pending = false;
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
            if matches!(self.air, Air::Ducking { .. }) {
                let Air::Ducking { item, .. } = std::mem::replace(&mut self.air, Air::Idle) else {
                    unreachable!()
                };
                // Not yet on: a scheduled row airs later; an "air now" one
                // is dropped, and the LOG says so (AIR-7). The static goes too.
                if item.entry.is_none() {
                    let text = format!("cancelled: {} (paused before it went on air)", item.title);
                    self.log(
                        &mut out,
                        text,
                        json!({"event": "cancelled", "id": item.id, "reason": "paused"}),
                    );
                }
                self.duck = Ramp::new(self.duck.at(now), 1., now, MIN_DUCK).into();
                self.noise = Ramp::new(self.noise.at(now), 0., now, MIN_DUCK).into();
                self.sweep = Curve::hold(0., now);
            }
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

    /// Time passes: ramps step, a fade-out pauses, a duck ends and the
    /// segment starts, `segments/` is read.
    pub fn tick(&mut self, now: Instant, utc: DateTime<Utc>) -> Vec<Out> {
        let mut out = vec![];
        if now >= self.next_asap {
            self.next_asap = now + SCAN_EVERY;
            self.asap_tick(utc, &mut out);
        }
        if self.pause_at.is_some_and(|at| now >= at) {
            self.pause_at = None;
            self.paused_since = Some(Local::now());
            self.volume_out(now, true, &mut out);
            out.push(Out::Music(Command::SetPaused(true)));
            self.log(&mut out, "paused", json!({"event": "fade", "direction": "out", "done": true, "volume": self.sent_volume}));
        }
        if let Air::Airing {
            skip: Some(start), ..
        } = &self.air
        {
            let t = now.saturating_duration_since(*start).as_secs_f64() / SKIP_FADE.as_secs_f64();
            if t >= 1. {
                out.push(Out::SegmentStop);
                self.finish(false, Some(SKIPPED.into()), now, &mut out);
            } else {
                let v = (f64::from(self.app.volume) * (1. - t) * 100.).round() / 100.;
                out.push(Out::SegmentVolume(v));
            }
        }
        match &self.air {
            Air::Ducking { until, .. } if now >= *until => {
                let Air::Ducking { item, .. } = std::mem::replace(&mut self.air, Air::Idle) else {
                    unreachable!()
                };
                let sound = item.effect.then(|| self.settings.radio.clone());
                if self.noise_on {
                    // The voice cuts in: the static settles under it.
                    self.noise = self
                        .settings
                        .transition
                        .under_voice(now, self.noise.at(now));
                }
                out.push(Out::SegmentPlay {
                    path: item.audio.clone(),
                    graph: jingle_graph(
                        sound.as_ref().map(RadioSound::graph),
                        self.settings.jingle_gain_db,
                    ),
                    volume: f64::from(self.app.volume),
                });
                self.airing_entry = item.entry.and_then(|n| self.schedule.remove(n));
                let text = format!("ON AIR: {} {}", item.kind, item.id);
                let value = json!({
                    "event": "on_air",
                    "id": item.id,
                    "kind": item.kind,
                    "effect": if item.effect { "am_1930s" } else { "none" },
                    "priority": item.ready.as_ref().map(|r| r.segment.priority),
                    "music_volume": self.sent_volume,
                    "static_volume": self.noise_on.then_some(self.sent_noise).flatten(),
                    "scheduled": item.entry.is_some(),
                    "between_tracks": item.between,
                });
                self.air = Air::Airing {
                    item,
                    aired_at: utc,
                    played: 0.,
                    position: 0.,
                    length: None,
                    started: now,
                    skip: None,
                    sound,
                };
                self.log(&mut out, text, value);
            }
            Air::Restoring {
                until,
                between: true,
            } if now >= *until => {
                // The static tail is over: the next jingle or episode.
                self.air = Air::Idle;
                self.log(
                    &mut out,
                    "static tail done",
                    json!({"event": "static_tail_done", "static_volume": self.sent_noise}),
                );
            }
            Air::Restoring { until, .. } if now >= *until => {
                self.air = Air::Idle;
                self.next_scan = now;
                self.volume_out(now, true, &mut out);
                self.log(
                    &mut out,
                    "music back",
                    json!({"event": "music_back", "volume": self.sent_volume}),
                );
            }
            Air::Idle if self.between_pending => self.air_between(now, &mut out),
            Air::Idle
                if now >= self.next_due_check
                    && !self.user_paused()
                    && self.schedule.due(utc).is_some() =>
            {
                self.next_due_check = now + SCAN_EVERY;
                self.air_due(now, utc, &mut out);
            }
            Air::Idle if now >= self.next_scan => {
                self.next_scan = now + SCAN_EVERY;
                if self.settings.air_mode == AirMode::Auto {
                    self.scan(now, utc, &mut out);
                } else {
                    self.hold = None;
                }
                if self.schedule.due(utc).is_none() {
                    self.waiting = None;
                }
                if self.hold.is_none() {
                    self.hold = self.waiting.clone();
                }
            }
            _ => {}
        }
        self.volume_out(now, false, &mut out);
        self.static_out(now, false, &mut out);
        self.static_stop(now, &mut out);
        out
    }

    /// An OnAir for a voiced jingle.
    fn item_of(j: &Jingle, entry: Option<u64>, between: bool) -> Option<OnAir> {
        let ready = j.ready.clone()?;
        Some(OnAir {
            id: ready.segment.id.clone(),
            kind: ready.segment.kind.clone(),
            transcript: ready.segment.transcript.clone(),
            audio: ready.audio_path.clone(),
            effect: ready.segment.wants_radio_effect(),
            ready: Some(ready),
            title: j.title.clone(),
            entry,
            between,
            how: if between {
                "after track"
            } else if entry.is_some() {
                "scheduled"
            } else {
                "air now"
            }
            .into(),
        })
    }

    /// Timed entries that are due: the first voiced one airs over the
    /// ducked music. One that is not voiced yet waits (it airs once it is).
    fn air_due(&mut self, now: Instant, utc: DateTime<Utc>, out: &mut Vec<Out>) {
        let due: Vec<Entry> = self
            .schedule
            .timed()
            .into_iter()
            .filter(|e| matches!(e.when, crate::schedule::When::At { at } if at <= utc))
            .cloned()
            .collect();
        let list = jingles::list(&self.dirs);
        let mut waiting = vec![];
        self.waiting = None;
        for e in due {
            match list.iter().find(|j| j.key == e.jingle) {
                None => {
                    self.schedule.remove(e.n);
                    let text = format!("{} is gone: unscheduled", e.title);
                    self.log(
                        out,
                        text,
                        json!({"event": "unscheduled", "jingle": e.jingle, "reason": "gone"}),
                    );
                }
                Some(j) if !j.voiced() => waiting.push(e.title.clone()),
                Some(j) => {
                    let item = Self::item_of(j, Some(e.n), false).expect("voiced");
                    self.asap_on_air = crate::asap::is_asap_entry(&e).then(|| item.id.clone());
                    self.hold = None;
                    self.duck_for(item, now, out);
                    return;
                }
            }
        }
        if !waiting.is_empty() {
            self.waiting = Some(format!(
                "waiting for {} to be voiced (v)",
                waiting.join(", ")
            ));
            self.hold = self.waiting.clone();
        }
    }

    /// Between episodes: the next "after this track" jingle, or the next
    /// episode when none is left.
    fn air_between(&mut self, now: Instant, out: &mut Vec<Out>) {
        let list = jingles::list(&self.dirs);
        let entries: Vec<Entry> = self.schedule.after_track().into_iter().cloned().collect();
        for e in entries {
            match list.iter().find(|j| j.key == e.jingle) {
                None => {
                    self.schedule.remove(e.n);
                    let text = format!("{} is gone: unscheduled", e.title);
                    self.log(
                        out,
                        text,
                        json!({"event": "unscheduled", "jingle": e.jingle, "reason": "gone"}),
                    );
                }
                Some(j) if !j.voiced() => {
                    // Not voiced yet: it stays for the end of the next track.
                    if self.reported.insert(format!("between-{}", e.n)) {
                        let text =
                            format!("{} is text only: it waits for the next track end", e.title);
                        self.log(
                            out,
                            text,
                            json!({"event": "held", "jingle": e.jingle, "reason": "text only"}),
                        );
                    }
                }
                Some(j) if !self.reported.contains(&format!("aired-between-{}", e.n)) => {
                    self.reported.insert(format!("aired-between-{}", e.n));
                    let item = Self::item_of(j, Some(e.n), true).expect("voiced");
                    self.duck_for(item, now, out);
                    return;
                }
                Some(_) => {}
            }
        }
        // Nothing left to air: the next episode.
        self.between_pending = false;
        if let Some(c) = self.held_music.take() {
            let before = self.before();
            let outs = vec![Out::Music(c)];
            self.track_music(before, &outs);
            out.extend(outs);
        }
        self.log(out, "next track", json!({"event": "music_resumes"}));
    }

    /// Enter in the studio: this jingle airs now over the ducked music.
    /// One that is still being written or voiced goes on the timeline
    /// now instead: the music plays on and it airs once it is voiced.
    pub fn air_now(&mut self, j: &Jingle, now: Instant, utc: DateTime<Utc>) -> Vec<Out> {
        let mut out = vec![];
        if !j.voiced() {
            self.air_when_voiced(j, utc, &mut out);
            return out;
        }
        if let Some(item) = self.on_air() {
            let text = format!("busy: {} is on air", item.id);
            self.log(
                &mut out,
                text,
                json!({"event": "air_now", "id": j.id, "refused": "on air"}),
            );
            return out;
        }
        if !matches!(self.air, Air::Idle) || self.between_pending {
            self.log(
                &mut out,
                "busy: wait a moment",
                json!({"event": "air_now", "id": j.id, "refused": "busy"}),
            );
            return out;
        }
        if let Some(item) = Self::item_of(j, None, false) {
            let mut log = json!({"event": "air_now", "id": item.id, "jingle": j.key});
            log["library"] = json!(j.origin == jingles::Origin::Library);
            out.push(Out::Log(log));
            self.duck_for(item, now, &mut out);
        }
        out
    }

    /// Air now on a jingle without audio yet: a timed row at `utc` (once),
    /// so the normal break-in airs it as soon as it is voiced. Nothing
    /// touches the music meanwhile.
    fn air_when_voiced(&mut self, j: &Jingle, utc: DateTime<Utc>, out: &mut Vec<Out>) {
        let queued = self.schedule.timed().into_iter().any(|e| {
            e.jingle == j.key && matches!(e.when, crate::schedule::When::At { at } if at <= utc)
        });
        if !queued {
            self.schedule.add(
                &j.key,
                &j.title,
                &j.kind,
                crate::schedule::When::At { at: utc },
                "now (when voiced)",
                utc,
            );
        }
        let waiting = format!("waiting for {} to be voiced (v)", j.title);
        self.waiting = Some(waiting.clone());
        self.hold = Some(waiting.clone());
        self.log(
            out,
            waiting,
            json!({"event": "air_now", "id": j.id, "jingle": j.key, "waiting": "not voiced"}),
        );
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
            breaking_skips_gap: self.settings.breaking_skips_gap,
        };
        let breaking = best.segment.kind == "breaking";
        match policy.check(&log, utc, breaking) {
            Err(Hold::Gap(free)) => {
                let local = crate::timefmt::hms(free);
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
                    title: best.segment.id.clone(),
                    ready: Some(best),
                    entry: None,
                    between: false,
                    how: "auto".into(),
                };
                self.duck_for(item, now, out);
            }
        }
    }

    /// Ducks the music; `item` starts when it is down. With the
    /// transition on: the radio break-in (static in, cross, voice).
    /// Between episodes nothing ducks.
    fn duck_for(&mut self, item: OnAir, now: Instant, out: &mut Vec<Out>) {
        if self.settings.transition.on {
            return self.break_in(item, now, out);
        }
        if item.between {
            self.air = Air::Ducking { item, until: now };
            return;
        }
        let length = self.duck_length();
        let to = duck_factor(self.settings.duck_level);
        self.duck = Ramp::new(self.duck.at(now), to, now, length).into();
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

    /// The radio break-in: the static starts (silent) and rises under the
    /// music, the music ducks as it peaks, and `item` starts after.
    fn break_in(&mut self, item: OnAir, now: Instant, out: &mut Vec<Out>) {
        if !self.noise_on {
            self.noise_on = true;
            self.sent_noise = None;
            self.sent_sweep = Some(0.);
            out.push(Out::StaticStart);
        }
        let t = self.settings.transition.clone();
        let to = duck_factor(self.settings.duck_level);
        let (env, voice_at) =
            t.break_in(now, self.duck.at(now), self.noise.at(now), to, item.between);
        if !item.between {
            self.duck = env.music;
        }
        self.noise = env.noise;
        self.sweep = Ramp::smooth(self.sweep.at(now), 0., now, 0.2).into();
        let text = format!("break-in for {}", item.id);
        let value = json!({
            "event": "duck",
            "style": "break_in",
            "id": item.id,
            "between_tracks": item.between,
            "from_volume": round2(self.music_volume(now)),
            "to_volume": if item.between { Value::Null } else { json!(round2(f64::from(self.app.volume) * to * self.fade.to)) },
            "level_percent": (self.settings.duck_level * 100.).round(),
            "static_in": t.static_in,
            "overlap": if item.between { 0. } else { t.overlap },
            "static_peak_volume": round2(f64::from(self.app.volume) * factor(t.static_peak)),
            "voice_in": round2(voice_at.saturating_duration_since(now).as_secs_f64()),
        });
        self.air = Air::Ducking {
            item,
            until: voice_at,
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
            title: format!("{track} preview"),
            entry: None,
            between: false,
            how: "preview".into(),
        };
        self.duck_for(item, now, &mut out);
        out
    }

    /// An event from the segment mpv.
    pub fn segment_event(&mut self, event: &Event, now: Instant) -> Vec<Out> {
        let mut out = vec![];
        match event {
            Event::Position(p) => {
                if let Air::Airing {
                    played, position, ..
                } = &mut self.air
                {
                    *played = played.max(*p);
                    *position = *p;
                }
            }
            Event::Duration(d) => {
                if let Air::Airing { length, .. } = &mut self.air {
                    *length = Some(*d);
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
            position: pos,
            ..
        } = std::mem::replace(&mut self.air, Air::Idle)
        else {
            return;
        };
        self.airing_entry = None;
        let skipped = error.as_deref() == Some(SKIPPED);
        // A skip is recorded where it was cut.
        let played = if skipped { pos } else { played };
        if item.ready.is_some() {
            self.remember(Past::Jingle {
                at: aired_at.with_timezone(&Local),
                id: item.id.clone(),
                kind: item.kind.clone(),
                title: item.title.clone(),
                seconds: if completed {
                    played.max(
                        item.ready
                            .as_ref()
                            .map_or(0., |r| r.segment.duration_seconds),
                    )
                } else {
                    played
                },
                completed,
                how: Some(item.how.clone()),
            });
        }
        let reason = if self.asap_on_air.take().is_some_and(|id| id == item.id) {
            "asap"
        } else if item.entry.is_some() {
            "scheduled"
        } else {
            "direct"
        };
        match &item.ready {
            Some(ready) => {
                self.done.insert(ready.segment.id.clone());
                let played = if completed {
                    played.max(ready.segment.duration_seconds)
                } else {
                    played
                };
                if completed || skipped || played > 0.5 {
                    match segments::write_aired(
                        &self.spool.aired,
                        &ready.segment,
                        aired_at,
                        played,
                        completed,
                    ) {
                        Ok(path) => {
                            let text = if skipped {
                                format!(
                                    "skipped {} at {}",
                                    ready.segment.id,
                                    crate::timefmt::clock(played)
                                )
                            } else if reason == "asap" {
                                format!("aired {} ({})", ready.segment.id, crate::asap::LABEL)
                            } else {
                                format!("aired {}", ready.segment.id)
                            };
                            self.log(
                                out,
                                text,
                                json!({
                                    "event": "aired",
                                    "reason": reason,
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
        if self.noise_on && self.settings.transition.on {
            // The break-out: static tail, then the music (or the next
            // episode) while the static fades.
            let t = self.settings.transition.clone();
            let (env, back_at) =
                t.break_out(now, self.duck.at(now), self.noise.at(now), item.between);
            if !item.between {
                self.duck = env.music;
            }
            self.noise = env.noise;
            self.sweep = env.sweep;
            let until = if item.between {
                back_at
            } else {
                self.duck.ends_at()
            };
            self.air = Air::Restoring {
                until,
                between: item.between,
            };
            self.log(
                out,
                "static tail, music coming back",
                json!({
                    "event": "unduck",
                    "style": "break_out",
                    "between_tracks": item.between,
                    "static_out": t.static_out,
                    "music_return": if item.between { 0. } else { t.music_return },
                    "tuning_sweep": t.tuning_sweep,
                    "seconds": round2(until.saturating_duration_since(now).as_secs_f64()),
                }),
            );
            return;
        }
        // No break-in (off, or switched off mid-air): any static fades.
        self.noise = Ramp::new(self.noise.at(now), 0., now, MIN_DUCK).into();
        self.sweep = Curve::hold(0., now);
        if item.between {
            // The music was stopped, not ducked: the break goes on.
            self.air = Air::Idle;
            return;
        }
        let length = self.duck_length();
        self.duck = Ramp::new(self.duck.at(now), 1., now, length).into();
        self.air = Air::Restoring {
            until: now + length,
            between: false,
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
            Air::Airing { item, .. } => !item.between,
            Air::Ducking { item, .. } => !item.between && !old.transition.on,
            _ => false,
        };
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
        if matches!(self.air, Air::Airing { .. }) {
            // A scheduled or merge-news jingle cut short goes back on the
            // schedule, due at once: it airs again after a restart (AIR-1).
            if let Some(e) = self.airing_entry.take() {
                let when = crate::schedule::When::At { at: Utc::now() };
                let back = self
                    .schedule
                    .add(&e.jingle, &e.title, &e.kind, when, &e.said, e.added_at);
                self.log(
                    &mut out,
                    format!("{} was cut short: it airs again on the next start", e.title),
                    json!({"event": "requeued", "jingle": e.jingle, "entry": back.n}),
                );
            }
            self.finish(false, Some("the player quit".into()), now, &mut out);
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

    /// A station in auto mode with these fixture segments, the radio
    /// break-in off (the plain duck these tests were written for; the
    /// break-in has its own tests below).
    fn rig(name: &str, segments: &[&str]) -> Rig {
        let mut r = rig_with(name, segments);
        r.s.settings.transition.on = false;
        r
    }

    fn rig_with(name: &str, segments: &[&str]) -> Rig {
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
            air_mode: AirMode::Auto,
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
    fn seek_inside_a_jingle_and_skip_it() {
        println!("seek inside a jingle, then skip it:");
        let Rig { mut s, t0, dir } = rig("jingle-seek", &["fx-001-breaking"]);
        s.tick(t0, at(NOW));
        let out = s.tick(ms(t0, 700), at(NOW));
        assert_eq!(logs(&out), ["on_air"]);
        s.segment_event(&Event::Position(2.), ms(t0, 2700));
        let (pos, length, badge) = s.jingle_progress().expect("a jingle airs");
        println!("  on air: {badge} at {pos} of {length} s (the NOW bar is the jingle's)");
        assert_eq!((pos, badge.as_str()), (2., "BREAKING"));
        // → seeks the jingle (not the music): +5 s.
        let out = s.key(Key::Forward, Some(600.), 10, ms(t0, 2800));
        println!("  → : {out:?}");
        assert!(out.contains(&Out::SegmentSeek(7.)), "{out:?}");
        assert!(
            !out.iter().any(|o| matches!(o, Out::Music(_))),
            "the music stays"
        );
        // ← twice: back to the start (clamped).
        s.key(Key::Back, None, 10, ms(t0, 2900));
        let out = s.key(Key::Back, None, 10, ms(t0, 3000));
        assert!(out.contains(&Out::SegmentSeek(0.)), "{out:?}");
        // A click on the bar: 80 % of the jingle.
        let out = s.seek_jingle_to(0.8 * length);
        let to = out.iter().find_map(|o| match o {
            Out::SegmentSeek(t) => Some(*t),
            _ => None,
        });
        println!("  bar click at 80 %: seek to {to:?}");
        assert!((to.unwrap() - 0.8 * length).abs() < 0.01);
        // Past the end is clamped inside the jingle.
        let out = s.seek_jingle_to(999.);
        assert!(out.contains(&Out::SegmentSeek(((length - 0.2) * 100.).round() / 100.)));
        s.seek_jingle_to(6.5);
        s.segment_event(&Event::Position(6.5), ms(t0, 3100));
        // k: fade out, stop, aired as skipped at 0:06, the music comes back.
        let out = s.skip_jingle(ms(t0, 3200));
        assert_eq!(logs(&out), ["skip"]);
        let out = s.tick(ms(t0, 3400), at(NOW));
        let fading: Vec<f64> = out
            .iter()
            .filter_map(|o| match o {
                Out::SegmentVolume(v) => Some(*v),
                _ => None,
            })
            .collect();
        assert!(
            fading.len() == 1 && fading[0] < 80. && fading[0] > 0.,
            "{fading:?}"
        );
        let out = s.tick(ms(t0, 3700), at(NOW));
        println!("  skip: {:?}", logs(&out));
        assert!(out.contains(&Out::SegmentStop), "{out:?}");
        assert_eq!(logs(&out), ["aired", "unduck"]);
        assert!(s.jingle_progress().is_none());
        let aired = std::fs::read_to_string(dir.join("aired/fx-001-breaking.aired.json")).unwrap();
        println!(
            "  aired/fx-001-breaking.aired.json: {}",
            aired.replace('\n', " ")
        );
        assert!(
            aired.contains(r#""completed": false"#) && aired.contains(r#""played_seconds": 6.5"#),
            "{aired}"
        );
        assert!(says(&s, "skipped fx-001-breaking at 0:06"));
        let Some(Past::Jingle { how, completed, .. }) = s.history.last() else {
            panic!()
        };
        assert_eq!((how.as_deref(), *completed), (Some("auto"), false));
        // With nothing on air, → seeks the music again.
        let out = s.key(Key::Forward, Some(600.), 10, ms(t0, 9000));
        assert!(
            out.iter()
                .any(|o| matches!(o, Out::Music(Command::SeekTo(_))))
        );
        assert!(s.skip_jingle(ms(t0, 9100)).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn says(s: &Station, text: &str) -> bool {
        s.log_lines.iter().any(|(_, t)| t.contains(text))
    }

    #[test]
    fn airs_by_priority_ducks_and_writes_aired() {
        let Rig { mut s, t0, dir } = rig(
            "airs",
            &["fx-003-station-id", "fx-001-breaking", "fx-004-expired"],
        );
        let out = s.tick(t0, at(NOW));
        assert_eq!(logs(&out), ["skipped", "duck"]);
        assert!(statics(&out).is_empty(), "no static with the break-in off");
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
        assert_eq!(
            (graph, volume),
            (jingle_graph(None, 6.), 80.),
            "no effect asked: only the jingle boost"
        );
        assert_eq!(jingle_graph(None, 0.), None, "0 dB: as rendered");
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
    fn breaking_news_skips_the_min_gap_when_the_setting_says_so() {
        for skips in [true, false] {
            let Rig { mut s, t0, dir } =
                rig(&format!("breaking-gap-{skips}"), &["fx-001-breaking"]);
            s.settings.min_gap_minutes = 5.;
            s.settings.breaking_skips_gap = skips;
            std::fs::create_dir_all(dir.join("aired")).unwrap();
            std::fs::copy(
                fixtures().join("../aired/fx-003-station-id.aired.json"),
                dir.join("aired/fx-003-station-id.aired.json"),
            )
            .unwrap();
            // Aired 10:05:00 for 3.1 s: the gap runs to 10:10:03.1.
            let out = s.tick(t0, at("2026-12-18T10:06:00Z"));
            if skips {
                assert_eq!(logs(&out), ["duck"], "breaking airs inside the gap");
                assert_eq!(s.on_air().unwrap().id, "fx-001-breaking");
            } else {
                assert!(logs(&out).is_empty());
                assert!(
                    s.hold.as_deref().unwrap().contains("min gap"),
                    "{:?}",
                    s.hold
                );
            }
            std::fs::remove_dir_all(dir).unwrap();
        }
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
        new.jingle_gain_db = 6.;
        match &s.set_settings(new.clone(), ms(t0, 1100))[..] {
            // The rebuilt graph keeps the jingle's boost and limiter (AIR-5).
            [Out::SegmentGraph(g)] => assert_eq!(
                Some(g.clone()),
                jingle_graph(Some(new.radio.graph()), 6.),
                "{g}"
            ),
            other => panic!("{other:?}"),
        }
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

    /// A rig in manual mode with the station id in the library.
    fn manual_rig(name: &str) -> Rig {
        let mut r = rig(name, &["fx-001-breaking"]);
        r.s.settings.air_mode = AirMode::Manual;
        let lib = r.dir.join("segments/library");
        std::fs::create_dir_all(&lib).unwrap();
        for ext in ["segment.json", "m4a"] {
            std::fs::copy(
                fixtures().join(format!("fx-003-station-id.{ext}")),
                lib.join(format!("fx-003-station-id.{ext}")),
            )
            .unwrap();
        }
        r
    }

    fn library() -> &'static str {
        "lib:fx-003-station-id"
    }

    #[test]
    fn manual_mode_never_airs_a_ready_segment_on_its_own() {
        let Rig { mut s, t0, dir } = manual_rig("manual");
        for i in 0..5 {
            let out = s.tick(ms(t0, i * 1100), at(NOW));
            assert!(logs(&out).is_empty(), "{out:?}");
        }
        assert_eq!(s.air, Air::Idle);
        assert!(!dir.join("aired").exists());
        // Enter on it in the studio airs it.
        let j = jingles::find(&s.dirs, "seg:fx-001-breaking").unwrap();
        let out = s.air_now(&j, ms(t0, 6000), at(NOW));
        assert_eq!(logs(&out), ["air_now", "duck"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_timed_entry_airs_once_over_the_music_and_leaves_the_schedule() {
        let Rig { mut s, t0, dir } = manual_rig("timed");
        let now = at(NOW);
        s.schedule.add(
            library(),
            "station id",
            "station_id",
            crate::schedule::in_minutes(2, now),
            "in 2 min",
            now,
        );
        assert!(logs(&s.tick(ms(t0, 0), now)).is_empty(), "not yet");
        let later = now + chrono::TimeDelta::minutes(2);
        assert_eq!(logs(&s.tick(ms(t0, 1100), later)), ["duck"]);
        let out = s.tick(ms(t0, 1900), later);
        assert_eq!(logs(&out), ["on_air"]);
        assert!(s.schedule.entries.is_empty(), "removed when it went on air");
        let out = s.segment_event(&Event::Ended(End::Finished), ms(t0, 5000));
        assert_eq!(logs(&out), ["aired", "unduck"]);
        assert!(dir.join("aired/fx-003-station-id.aired.json").exists());
        s.tick(ms(t0, 6000), later);
        for i in 0..4 {
            let out = s.tick(ms(t0, 7000 + i * 1100), later);
            assert!(!logs(&out).contains(&"duck".to_string()), "aired once");
        }
        assert!(matches!(
            s.history.last(),
            Some(Past::Jingle {
                completed: true,
                ..
            })
        ));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn after_this_track_holds_the_next_episode_until_the_jingle_aired() {
        let Rig { mut s, t0, dir } = manual_rig("between");
        let now = at(NOW);
        s.schedule.add(
            library(),
            "station id",
            "station_id",
            crate::schedule::When::AfterTrack,
            "after this track",
            now,
        );
        s.music_event(&Event::Duration(3847.));
        s.music_event(&Event::Position(3600.));
        let out = s.music_event(&Event::Ended(End::Finished));
        assert!(
            !out.iter().any(|o| matches!(o, Out::Music(_))),
            "the next episode waits"
        );
        // The finished episode's row ends at its own length, not the next
        // one's.
        assert!(
            matches!(s.history.last(), Some(Past::Music { number: 3, to, .. }) if *to == 3847.),
            "{:?}",
            s.history.last()
        );
        assert_eq!(logs(&out), ["between_tracks"]);
        assert!(s.between_tracks());
        let out = s.tick(ms(t0, 100), now);
        assert!(out.is_empty() || logs(&out).is_empty());
        let out = s.tick(ms(t0, 130), now);
        assert_eq!(logs(&out), ["on_air"]);
        assert!(out.iter().any(|o| matches!(o, Out::SegmentPlay { .. })));
        let out = s.segment_event(&Event::Ended(End::Finished), ms(t0, 3000));
        assert_eq!(logs(&out), ["aired"], "no unduck: the music was stopped");
        let out = s.tick(ms(t0, 3030), now);
        assert!(
            matches!(&out[..], [Out::Music(Command::Play { url, .. }), ..] if url.ends_with("/2.mp3")),
            "{out:?}"
        );
        assert_eq!(logs(&out), ["music_resumes"]);
        assert!(!s.between_tracks());
        assert!(s.schedule.entries.is_empty());
        assert!(matches!(
            s.history.first(),
            Some(Past::Music { number: 3, .. })
        ));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_jingle_before_a_later_episode_waits_for_that_boundary() {
        let Rig { mut s, t0, dir } = manual_rig("before-episode");
        let now = at(NOW);
        let len = s.app.episodes.len();
        let next = crate::playlist::next_index(s.app.current, len);
        let later = crate::playlist::next_index(next, len);
        let when = crate::schedule::before_episode(&s.app.episodes[later]);
        s.schedule
            .add(library(), "station id", "station_id", when, "before", now);
        // This track ends: the next one starts at once (not its boundary).
        s.music_event(&Event::Duration(3847.));
        s.music_event(&Event::Position(3600.));
        let out = s.music_event(&Event::Ended(End::Finished));
        assert!(out.iter().any(|o| matches!(o, Out::Music(_))), "{out:?}");
        assert!(!s.between_tracks());
        assert_eq!(s.schedule.after_track().len(), 0);
        let _ = s.music_event(&Event::Playing);
        // A long pause and a seek back change nothing: it waits for the end
        // of this track.
        let _ = s.tick(ms(t0, 15_000), now + chrono::TimeDelta::seconds(15));
        s.music_event(&Event::Duration(3000.));
        s.music_event(&Event::Position(10.));
        assert!(s.schedule.due(now + chrono::TimeDelta::hours(5)).is_none());
        let out = s.music_event(&Event::Ended(End::Finished));
        assert!(
            !out.iter().any(|o| matches!(o, Out::Music(_))),
            "the episode it was placed before waits for it"
        );
        assert_eq!(logs(&out), ["between_tracks"]);
        assert_eq!(s.schedule.after_track().len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The static outs: "start", "stop", volumes as numbers, sweeps as "~x".
    fn statics(out: &[Out]) -> Vec<String> {
        out.iter()
            .filter_map(|o| match o {
                Out::StaticStart => Some("start".into()),
                Out::StaticStop => Some("stop".into()),
                Out::StaticVolume(v) => Some(format!("{v}")),
                Out::StaticSweep(v) => Some(format!("~{v}")),
                _ => None,
            })
            .collect()
    }

    fn static_volumes(out: &[Out]) -> Vec<f64> {
        out.iter()
            .filter_map(|o| match o {
                Out::StaticVolume(v) => Some(*v),
                _ => None,
            })
            .collect()
    }

    /// Ticks every 30 ms from `from` to `to` (ms after t0), collecting outs.
    fn run(s: &mut Station, t0: Instant, from: u64, to: u64) -> Vec<Out> {
        let mut all = vec![];
        let mut t = from;
        while t <= to {
            all.extend(s.tick(ms(t0, t), at(NOW)));
            t += 30;
        }
        all
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 0.3
    }

    #[test]
    fn the_break_in_static_then_duck_then_voice_then_tail_then_music() {
        let Rig { mut s, t0, dir } = rig_with("break-in", &["fx-003-station-id"]);
        assert!(s.settings.transition.on, "on by default");
        let peak = 80. * factor(0.5);
        let ducked = 80. * duck_factor(0.15);
        // Static in: it starts silent and rises; the music stays.
        let out = s.tick(t0, at(NOW));
        assert_eq!(logs(&out), ["duck"]);
        let duck = out.iter().find_map(|o| match o {
            Out::Log(v) if v["event"] == "duck" => Some(v.clone()),
            _ => None,
        });
        let duck = duck.unwrap();
        assert_eq!(duck["style"], "break_in");
        assert_eq!(duck["voice_in"], 2.0);
        assert_eq!(statics(&out)[..2], ["start", "0"]);
        let out = run(&mut s, t0, 30, 1200);
        assert!(
            volumes(&out).is_empty(),
            "the music stays up: {:?}",
            volumes(&out)
        );
        assert!(close(s.static_volume(ms(t0, 600)), peak / 2.));
        assert!(close(s.static_volume(ms(t0, 1200)), peak));
        // Cross: the music ducks under the peaked static.
        let out = run(&mut s, t0, 1230, 1980);
        assert!(close(s.music_volume(ms(t0, 1600)), (80. + ducked) / 2.));
        assert!(static_volumes(&out).iter().all(|v| close(*v, peak)));
        assert!(
            !out.iter().any(|o| matches!(o, Out::SegmentPlay { .. })),
            "not yet"
        );
        // Voice: it starts at 2.0 s, the music is down, the static settles.
        let out = s.tick(ms(t0, 2010), at(NOW));
        assert!(out.iter().any(|o| matches!(o, Out::SegmentPlay { .. })));
        assert_eq!(logs(&out), ["on_air"]);
        assert!(close(s.music_volume(ms(t0, 2010)), ducked));
        let out = run(&mut s, t0, 2040, 4000);
        assert_eq!(static_volumes(&out).last(), Some(&0.), "under the voice: 0");
        // Out: the static tail, the music still down, then it returns.
        let out = s.segment_event(&Event::Ended(End::Finished), ms(t0, 5000));
        assert_eq!(logs(&out), ["aired", "unduck"]);
        let out = run(&mut s, t0, 5030, 5600);
        assert!(close(*static_volumes(&out).last().unwrap(), peak));
        assert!(close(s.music_volume(ms(t0, 5590)), ducked));
        let out = run(&mut s, t0, 5630, 7200);
        assert!(
            logs(&out).contains(&"music_back".to_string()),
            "{:?}",
            logs(&out)
        );
        assert_eq!(s.music_volume(ms(t0, 7200)), 80.);
        assert_eq!(*volumes(&out).last().unwrap(), 80.);
        assert_eq!(static_volumes(&out).last(), Some(&0.));
        let st = statics(&out);
        assert_eq!(st.last().map(String::as_str), Some("stop"), "{st:?}");
        // Quiet afterwards: no static outs at all.
        assert!(statics(&run(&mut s, t0, 7230, 9000)).is_empty());
        assert!(dir.join("aired/fx-003-station-id.aired.json").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_pause_during_the_break_in_leaves_no_static_and_no_duck() {
        let Rig { mut s, t0, dir } = rig_with("break-pause", &[]);
        let out = s.preview("voice", fixtures().join("fx-003-station-id.m4a"), false, t0);
        assert_eq!(statics(&out)[0], "start");
        run(&mut s, t0, 30, 1500);
        assert!(s.static_volume(ms(t0, 1500)) > 50.);
        assert!(s.music_volume(ms(t0, 1500)) < 80.);
        // Space mid-cross: the break is off, music and static go back.
        s.key(Key::PlayPause, None, 10, ms(t0, 1500));
        assert_eq!(s.air, Air::Idle);
        let out = run(&mut s, t0, 1530, 3000);
        assert!(!out.iter().any(|o| matches!(o, Out::SegmentPlay { .. })));
        assert!(out.contains(&Out::Music(Command::SetPaused(true))));
        assert_eq!(statics(&out).last().map(String::as_str), Some("stop"));
        s.music_event(&Event::Paused(true));
        s.key(Key::PlayPause, None, 10, ms(t0, 4000));
        s.music_event(&Event::Paused(false));
        run(&mut s, t0, 4030, 5000);
        assert_eq!(s.music_volume(ms(t0, 5000)), 80., "not stuck ducked");
        assert_eq!(s.static_volume(ms(t0, 5000)), 0.);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_jingle_on_air_has_a_headline_a_position_and_seeks() {
        let Rig { mut s, t0, dir } = rig_with("jingle-now", &[]);
        assert_eq!(s.jingle_now(), None);
        assert_eq!(s.segment_seek(3.), vec![], "nothing on air");
        s.preview("voice", fixtures().join("fx-003-station-id.m4a"), true, t0);
        run(&mut s, t0, 30, 2600);
        let j = s.jingle_now().expect("on air");
        // A preview has no segment: its own title is the headline.
        assert_eq!(j.headline, "voice preview");
        s.segment_event(&Event::Duration(9.5), ms(t0, 2700));
        s.segment_event(&Event::Position(4.), ms(t0, 2800));
        let j = s.jingle_now().unwrap();
        assert_eq!((j.position, j.duration), (4., 9.5));
        // A seek back moves the position, not the furthest point played.
        assert_eq!(s.segment_seek(1.), vec![Out::SegmentSeek(1.)]);
        assert_eq!(s.jingle_now().unwrap().position, 1.);
        // Past the end: to the end (mpv ends it: a skip).
        assert_eq!(s.segment_seek(99.), vec![Out::SegmentSeek(9.5)]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn merge_titles_lose_the_repeated_merge_wording() {
        assert_eq!(
            tidy_title(
                "Merge track/writer into master (7 commits): Merge track/writer: T3c merge news (verified)"
            ),
            "writer: T3c merge news (verified)"
        );
        assert_eq!(
            tidy_title("Merge track/voice: V2d stings"),
            "voice: V2d stings"
        );
        assert_eq!(
            tidy_title("Writer desk learns to rank"),
            "Writer desk learns to rank"
        );
        assert_eq!(
            tidy_title("Merge pull request #12: fix"),
            "pull request #12: fix"
        );
    }

    #[test]
    fn headlines_fall_back_from_the_segment_title_to_the_first_words() {
        let item = |title: &str, id: &str, text: &str| OnAir {
            id: id.into(),
            kind: "news".into(),
            transcript: text.into(),
            audio: "x.wav".into(),
            effect: true,
            ready: None,
            title: title.into(),
            entry: None,
            between: false,
            how: "air now".into(),
        };
        assert_eq!(
            headline(&item("  Weather   now ", "id", "t")),
            "Weather now"
        );
        // A bare id is no headline: the first words of the text.
        let long =
            "Good evening, ladies and gentlemen, this is Samurai Radio with the news of the hour";
        let h = headline(&item("id-1", "id-1", long));
        assert_eq!(
            h,
            "Good evening, ladies and gentlemen, this is Samurai Radio…"
        );
        assert_eq!(first_words_within("Добрый вечер", 60), "Добрый вечер");
        assert_eq!(first_words_within("Supercalifragilistic", 5), "Super…");
    }

    #[test]
    fn pause_and_seek_on_air_then_the_music_comes_all_the_way_back() {
        let Rig { mut s, t0, dir } = rig_with("break-seek", &[]);
        s.settings.transition.static_under_voice = 0.1;
        s.preview("voice", fixtures().join("fx-003-station-id.m4a"), true, t0);
        run(&mut s, t0, 30, 2600);
        assert!(matches!(s.air, Air::Airing { .. }));
        let under = 80. * factor(0.1);
        assert!(close(s.static_volume(ms(t0, 2600)), under));
        // Pause on air: the static fades with the music.
        let out = s.key(Key::PlayPause, None, 10, ms(t0, 2600));
        assert!(out.contains(&Out::SegmentPause(true)));
        run(&mut s, t0, 2630, 3400);
        assert_eq!(s.static_volume(ms(t0, 3400)), 0.);
        s.music_event(&Event::Paused(true));
        s.key(Key::PlayPause, None, 10, ms(t0, 4000));
        s.music_event(&Event::Paused(false));
        run(&mut s, t0, 4030, 4800);
        assert!(
            close(s.static_volume(ms(t0, 4800)), under),
            "the bed is back"
        );
        // Seek and skip on air: the music moves, the break goes on.
        let out = s.key(Key::Forward, Some(100.), 10, ms(t0, 4800));
        assert!(matches!(out[..], [Out::Music(Command::SeekTo(_))]));
        let out = s.key(Key::Next, None, 10, ms(t0, 4900));
        assert!(
            out.iter()
                .any(|o| matches!(o, Out::Music(Command::Play { .. })))
        );
        assert!(matches!(s.air, Air::Airing { .. }));
        s.segment_event(&Event::Ended(End::Finished), ms(t0, 6000));
        let out = run(&mut s, t0, 6030, 8500);
        assert!(logs(&out).contains(&"music_back".to_string()));
        assert_eq!(s.music_volume(ms(t0, 8500)), 80.);
        assert_eq!(statics(&out).last().map(String::as_str), Some("stop"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn between_episodes_static_in_voice_static_out_next_episode() {
        let Rig { mut s, t0, dir } = manual_rig("break-between");
        s.settings.transition.on = true;
        s.settings.transition.tuning_sweep = true;
        let now = at(NOW);
        s.schedule.add(
            library(),
            "station id",
            "station_id",
            crate::schedule::When::AfterTrack,
            "after this track",
            now,
        );
        s.music_event(&Event::Duration(3847.));
        s.music_event(&Event::Position(3600.));
        s.music_event(&Event::Ended(End::Finished));
        let out = s.tick(ms(t0, 100), now);
        assert_eq!(logs(&out), ["duck"]);
        assert_eq!(statics(&out)[0], "start");
        let out = run(&mut s, t0, 130, 1330);
        assert!(volumes(&out).is_empty(), "no music to duck");
        assert!(
            logs(&out).contains(&"on_air".to_string()),
            "voice 1.2 s after the break began"
        );
        let out = s.segment_event(&Event::Ended(End::Finished), ms(t0, 4000));
        assert_eq!(logs(&out), ["aired", "unduck"]);
        // The tail (with the whistle), then the next episode.
        let out = run(&mut s, t0, 4030, 4570);
        assert!(!out.iter().any(|o| matches!(o, Out::Music(_))), "not yet");
        assert!(
            statics(&out)
                .iter()
                .any(|x| x.starts_with("~0.9") || x == "~1"),
            "{:?}",
            statics(&out)
        );
        let out = run(&mut s, t0, 4600, 4700);
        assert_eq!(logs(&out), ["static_tail_done", "music_resumes"]);
        assert!(
            out.iter()
                .any(|o| matches!(o, Out::Music(Command::Play { .. })))
        );
        assert!(
            s.static_volume(ms(t0, 4700)) > 30.,
            "fading under the new episode"
        );
        let out = run(&mut s, t0, 4730, 6500);
        assert_eq!(statics(&out).last().map(String::as_str), Some("stop"));
        assert!(
            statics(&out).contains(&"~0".to_string()),
            "the whistle ends"
        );
        assert_eq!(s.music_volume(ms(t0, 6500)), 80.);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_break_in_off_is_the_old_duck() {
        let Rig { mut s, t0, dir } = rig_with("break-off", &[]);
        s.settings.transition.on = false;
        let out = s.preview("voice", fixtures().join("fx-003-station-id.m4a"), false, t0);
        assert_eq!(logs(&out), ["duck"]);
        let out = run(&mut s, t0, 30, 750);
        assert!(
            out.iter().any(|o| matches!(o, Out::SegmentPlay { .. })),
            "0.7 s"
        );
        s.segment_event(&Event::Ended(End::Finished), ms(t0, 3000));
        let out = run(&mut s, t0, 3030, 4000);
        assert!(statics(&out).is_empty());
        assert_eq!(s.music_volume(ms(t0, 4000)), 80.);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// fx-002 made a merge news segment (air_asap in the segment).
    fn merge_news(dir: &std::path::Path, id: &str) {
        let mut seg: Value = serde_json::from_slice(
            &std::fs::read(fixtures().join("fx-002-roundup.segment.json")).unwrap(),
        )
        .unwrap();
        seg["id"] = json!(id);
        seg["script_id"] = json!(id);
        seg["priority"] = json!(95);
        seg["audio"] = json!(format!("{id}.m4a"));
        seg["air_asap"] = json!(true);
        std::fs::copy(
            fixtures().join("fx-002-roundup.m4a"),
            dir.join(format!("segments/{id}.m4a")),
        )
        .unwrap();
        std::fs::write(
            dir.join(format!("segments/{id}.segment.json")),
            seg.to_string(),
        )
        .unwrap();
    }

    /// AIR-1: a merge news cut short by the player quitting (a restart, a
    /// SIGTERM) goes back on the schedule, due at once, and a restart
    /// request waits while it is on air.
    #[test]
    fn merge_news_cut_short_by_a_quit_is_requeued() {
        let Rig { mut s, t0, dir } = manual_rig("asap-requeue");
        let now = at(NOW);
        merge_news(&dir, "git-merge-abc");
        assert_eq!(logs(&s.tick(ms(t0, 0), now)), ["scheduled"]);
        let due = now + chrono::TimeDelta::seconds(5);
        assert_eq!(logs(&s.tick(ms(t0, 1100), due)), ["duck"]);
        assert!(s.holds_restart(), "ducking holds a restart");
        assert_eq!(logs(&s.tick(ms(t0, 2200), due)), ["on_air"]);
        assert!(s.schedule.entries.is_empty(), "the row goes when it airs");
        assert!(s.holds_restart(), "on air holds a restart");
        let out = s.shutdown(ms(t0, 5000));
        assert!(logs(&out).contains(&"requeued".to_string()), "{out:?}");
        let e = &s.schedule.entries[0];
        assert_eq!(e.jingle, "seg:git-merge-abc");
        assert!(crate::asap::is_asap_entry(e), "still merge news");
        assert!(matches!(e.when, crate::schedule::When::At { at } if at <= Utc::now()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn manual_mode_airs_merge_news_5_s_after_it_appears_and_nothing_else() {
        let Rig { mut s, t0, dir } = manual_rig("asap");
        let now = at(NOW);
        assert!(
            logs(&s.tick(ms(t0, 0), now)).is_empty(),
            "fx-001 waits (manual)"
        );
        merge_news(&dir, "git-merge-abc");
        let out = s.tick(ms(t0, 1100), now);
        assert_eq!(logs(&out), ["scheduled"]);
        let e = s.schedule.entries[0].clone();
        assert_eq!(e.said, crate::asap::LABEL);
        assert_eq!(
            e.when,
            crate::schedule::When::At {
                at: now + chrono::TimeDelta::seconds(5)
            }
        );
        assert!(
            s.log_lines
                .iter()
                .any(|(_, t)| t.starts_with("news from the update: ")),
            "said in LOG"
        );
        let later = now + chrono::TimeDelta::seconds(2);
        assert!(logs(&s.tick(ms(t0, 2200), later)).is_empty(), "not yet");
        let due = now + chrono::TimeDelta::seconds(5);
        assert_eq!(logs(&s.tick(ms(t0, 3300), due)), ["duck"]);
        let out = s.tick(ms(t0, 4100), due);
        assert_eq!(logs(&out), ["on_air"]);
        assert_eq!(s.on_air().unwrap().id, "git-merge-abc");
        let out = s.segment_event(&Event::Ended(End::Finished), ms(t0, 20000));
        let aired = out
            .iter()
            .find_map(|o| match o {
                Out::Log(v) if v["event"] == "aired" => Some(v.clone()),
                _ => None,
            })
            .expect("aired");
        assert_eq!(aired["reason"], "asap");
        assert!(dir.join("aired/git-merge-abc.aired.json").exists());
        assert!(!dir.join("aired/fx-001-breaking.aired.json").exists());
        // Aired once; fx-001 (not air_asap) still waits for the user.
        for i in 0..6 {
            let out = s.tick(ms(t0, 21000 + i * 1100), due);
            assert!(
                !logs(&out).iter().any(|l| l == "duck" || l == "scheduled"),
                "{out:?}"
            );
        }
        assert!(s.schedule.entries.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn merge_news_uses_the_break_in_and_a_moved_or_removed_row_is_respected() {
        let Rig { mut s, t0, dir } = manual_rig("asap-pfx");
        s.settings.transition.on = true;
        s.settings.asap_delay_seconds = 5.;
        let now = at(NOW);
        merge_news(&dir, "git-merge-one");
        merge_news(&dir, "git-merge-two");
        let out = s.tick(ms(t0, 0), now);
        assert_eq!(logs(&out), ["scheduled", "scheduled"]);
        let (a, b) = (s.schedule.entries[0].clone(), s.schedule.entries[1].clone());
        // The user removes the second row: it does not come back.
        s.schedule.remove(b.n);
        let out = s.tick(ms(t0, 1100), now);
        assert!(logs(&out).is_empty(), "{out:?}");
        let crate::schedule::When::At { at: when } = a.when else {
            panic!()
        };
        assert_eq!(
            when,
            now + chrono::TimeDelta::seconds(5),
            "the delay setting"
        );
        let out = s.tick(ms(t0, 2200), when);
        let duck = out
            .iter()
            .find_map(|o| match o {
                Out::Log(v) if v["event"] == "duck" => Some(v.clone()),
                _ => None,
            })
            .expect("break-in");
        assert_eq!(duck["style"], "break_in", "the normal PFX transition");
        assert!(out.contains(&Out::StaticStart));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_restart_fades_out_and_the_next_start_fades_in_with_a_banner() {
        let Rig { mut s, t0, dir } = manual_rig("restart");
        let out = s.fade_out_for_restart("abcdef0123", ms(t0, 0), Duration::from_secs(1));
        assert_eq!(logs(&out), ["restart"]);
        assert!(
            s.log_lines
                .back()
                .unwrap()
                .1
                .contains("update abcdef0 is ready")
        );
        assert_eq!(s.music_volume(ms(t0, 500)), 40.);
        assert_eq!(s.music_volume(ms(t0, 1000)), 0.);
        let mut next = Station::new(
            App::new(episodes(3), 0, String::new(), 80),
            PlayerSettings::default(),
            s.spool.clone(),
            t0,
        );
        let out = next.back_after_update(
            "back on air after update abcdef0".into(),
            t0,
            Duration::from_secs(1),
        );
        assert_eq!(logs(&out), ["resumed_after_update"]);
        let start = next.start(100., t0);
        assert_eq!(start[0], Out::MusicVolume(0.), "starts silent");
        assert_eq!(next.music_volume(ms(t0, 1000)), 80., "faded in");
        assert_eq!(
            next.banner(ms(t0, 9000)),
            Some("back on air after update abcdef0")
        );
        assert_eq!(next.banner(ms(t0, 10_000)), None, "for 10 s");
        std::fs::remove_dir_all(dir).unwrap();
    }

    // HOTFIX: a jingle placed at the current position that is still being
    // written or voiced never stops, ducks or mutes the music; it airs
    // with the normal break-in once its audio exists.

    /// A text-only jingle (a script, no segment yet), as g/i/w leave it.
    fn text_only(s: &Station) -> Jingle {
        let (id, _) =
            jingles::write_script(&s.dirs, "aside", "Still being voiced.", at(NOW)).unwrap();
        jingles::find(&s.dirs, &format!("script:{id}")).unwrap()
    }

    /// The voice finished `j`: its segment and audio appear (tmp + rename).
    fn voice_done(s: &Station, j: &Jingle) {
        let seg_dir = &s.spool.segments;
        let mut seg: Value = serde_json::from_slice(
            &std::fs::read(fixtures().join("fx-003-station-id.segment.json")).unwrap(),
        )
        .unwrap();
        seg["id"] = json!(j.id);
        seg["script_id"] = json!(j.id);
        seg["audio"] = json!(format!("{}.m4a", j.id));
        std::fs::copy(
            fixtures().join("fx-003-station-id.m4a"),
            seg_dir.join(format!("{}.m4a", j.id)),
        )
        .unwrap();
        std::fs::write(
            seg_dir.join(format!("{}.segment.json", j.id)),
            seg.to_string(),
        )
        .unwrap();
    }

    /// Nothing touched the music: no static, no duck, no pause, no stop,
    /// and its volume stayed at the listener's 80.
    fn music_untouched(out: &[Out]) {
        assert!(statics(out).is_empty(), "no static: {:?}", statics(out));
        assert!(
            !logs(out).iter().any(|l| l == "duck" || l == "on_air"),
            "{:?}",
            logs(out)
        );
        assert!(volumes(out).iter().all(|v| *v == 80.), "{:?}", volumes(out));
        assert!(
            !out.iter()
                .any(|o| matches!(o, Out::Music(Command::SetPaused(true) | Command::Quit))),
            "{out:?}"
        );
    }

    #[test]
    fn hotfix_a_timed_jingle_still_voicing_keeps_the_music_then_airs_when_voiced() {
        let Rig { mut s, t0, dir } = manual_rig("hotfix-timed");
        s.settings.transition.on = true;
        let j = text_only(&s);
        // Scheduled at the current position (due now), not voiced yet.
        s.schedule.add(
            &j.key,
            &j.title,
            &j.kind,
            crate::schedule::When::At { at: at(NOW) },
            "now",
            at(NOW),
        );
        // The fake voice takes 10 s: the music plays on at full level.
        let out = run(&mut s, t0, 0, 10_000);
        music_untouched(&out);
        assert_eq!(s.air, Air::Idle);
        assert_eq!(s.music_volume(ms(t0, 10_000)), 80.);
        assert!(!s.user_paused());
        assert!(
            s.hold
                .as_deref()
                .is_some_and(|h| h.contains("waiting for") && h.contains("to be voiced")),
            "{:?}",
            s.hold
        );
        assert_eq!(s.schedule.entries.len(), 1, "it still waits");
        // Voiced: the normal break-in airs it at once.
        voice_done(&s, &j);
        let out = run(&mut s, t0, 10_030, 13_000);
        let l = logs(&out);
        assert!(l.contains(&"duck".to_string()), "{l:?}");
        assert!(l.contains(&"on_air".to_string()), "{l:?}");
        assert!(out.contains(&Out::StaticStart));
        assert_eq!(s.on_air().unwrap().id, j.id);
        assert!(s.hold.is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn hotfix_after_this_track_still_voicing_starts_the_next_track_then_airs_at_the_next_end() {
        let Rig { mut s, t0, dir } = manual_rig("hotfix-between");
        s.settings.transition.on = true;
        let j = text_only(&s);
        s.schedule.add(
            &j.key,
            &j.title,
            &j.kind,
            crate::schedule::When::AfterTrack,
            "after this track",
            at(NOW),
        );
        s.music_event(&Event::Duration(3847.));
        s.music_event(&Event::Position(3846.));
        let mut out = s.music_event(&Event::Ended(End::Finished));
        out.extend(s.tick(ms(t0, 30), at(NOW)));
        // The next track starts at once: no silent wait, no static.
        assert!(
            out.iter().any(
                |o| matches!(o, Out::Music(Command::Play { url, .. }) if url.ends_with("/2.mp3"))
            ),
            "{out:?}"
        );
        assert!(statics(&out).is_empty(), "{:?}", statics(&out));
        assert!(!s.between_tracks());
        s.music_event(&Event::Playing);
        let out = run(&mut s, t0, 60, 10_000);
        music_untouched(&out);
        assert_eq!(s.schedule.entries.len(), 1, "it waits for the next end");
        // Voiced during the next track: it does not cut in, it airs at
        // that track's end.
        voice_done(&s, &j);
        let out = run(&mut s, t0, 10_030, 13_000);
        music_untouched(&out);
        s.music_event(&Event::Duration(3000.));
        s.music_event(&Event::Position(2999.));
        let out = s.music_event(&Event::Ended(End::Finished));
        assert!(
            !out.iter().any(|o| matches!(o, Out::Music(_))),
            "the next one waits"
        );
        let out = run(&mut s, t0, 13_030, 15_000);
        assert!(
            logs(&out).contains(&"on_air".to_string()),
            "{:?}",
            logs(&out)
        );
        assert_eq!(s.on_air().unwrap().id, j.id);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn hotfix_air_now_on_a_jingle_still_voicing_keeps_the_music() {
        let Rig { mut s, t0, dir } = manual_rig("hotfix-air-now");
        s.settings.transition.on = true;
        let j = text_only(&s);
        let mut out = s.air_now(&j, ms(t0, 0), at(NOW));
        assert_eq!(logs(&out), ["air_now"]);
        assert!(
            !out.iter()
                .any(|o| matches!(o, Out::Log(v) if v.get("refused").is_some())),
            "not refused: it waits for its voice"
        );
        // Enter again: still one row.
        out.extend(s.air_now(&j, ms(t0, 10), at(NOW)));
        assert_eq!(s.schedule.entries.len(), 1);
        assert_eq!(s.schedule.entries[0].jingle, j.key);
        out.extend(run(&mut s, t0, 30, 10_000));
        music_untouched(&out);
        assert_eq!(s.air, Air::Idle);
        assert_eq!(s.music_volume(ms(t0, 10_000)), 80.);
        assert_eq!(
            s.hold.as_deref(),
            Some(format!("waiting for {} to be voiced (v)", j.title).as_str())
        );
        // Voiced: the break-in airs it, and the row is gone.
        voice_done(&s, &j);
        let out = run(&mut s, t0, 10_030, 13_000);
        assert!(
            logs(&out).contains(&"on_air".to_string()),
            "{:?}",
            logs(&out)
        );
        assert!(out.contains(&Out::StaticStart));
        assert_eq!(s.on_air().unwrap().id, j.id);
        assert!(s.schedule.entries.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn hotfix_auto_mode_airs_a_waiting_timed_jingle_once_when_voiced() {
        let Rig { mut s, t0, dir } = rig_with("hotfix-auto", &[]);
        assert_eq!(s.settings.air_mode, AirMode::Auto);
        let j = text_only(&s);
        s.schedule.add(
            &j.key,
            &j.title,
            &j.kind,
            crate::schedule::When::At { at: at(NOW) },
            "now",
            at(NOW),
        );
        let out = run(&mut s, t0, 0, 10_000);
        music_untouched(&out);
        voice_done(&s, &j);
        let out = run(&mut s, t0, 10_030, 13_000);
        assert!(
            logs(&out).contains(&"on_air".to_string()),
            "{:?}",
            logs(&out)
        );
        assert!(s.schedule.entries.is_empty(), "aired as the scheduled row");
        s.segment_event(&Event::Ended(End::Finished), ms(t0, 20_000));
        let out = run(&mut s, t0, 20_030, 40_000);
        assert!(
            !logs(&out).contains(&"on_air".to_string()),
            "aired once: {:?}",
            logs(&out)
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The whole path through the studio, in real time: the fake voice
    /// (demo/fake-bin) takes 10 s; Enter (air now) on the jingle while it
    /// voices. The music is not touched until the audio exists, then the
    /// normal break-in airs it.
    #[test]
    fn hotfix_air_now_while_the_fake_voice_renders_for_10_s() {
        use crate::jobs::{JobKind, Jobs, render_args};
        use crate::studio::{Action, Studio};
        let Rig { mut s, dir, .. } = manual_rig("hotfix-e2e");
        s.settings.transition.on = true;
        let fake =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("demo/fake-bin/radio-voice");
        let voice = dir.join("radio-voice");
        std::fs::write(
            &voice,
            format!(
                "#!/bin/sh\nFAKE_VOICE_SLEEP=10 exec '{}' \"$@\"\n",
                fake.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&voice, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let mut studio = Studio::new(
            s.dirs.clone(),
            Jobs::new(dir.join("logs"), s.dirs.scripts.clone()),
            None,
        );
        let j = text_only(&s);
        studio.refresh();
        let script = j.script.clone().unwrap();
        studio
            .jobs
            .start_bin(
                JobKind::Render(j.id.clone()),
                voice,
                render_args(&script, &s.spool.segments),
            )
            .unwrap();
        let t0 = Instant::now();
        let (outs, log) = studio.act(
            Action::AirNow { key: j.key.clone() },
            &mut s,
            Instant::now(),
            Utc::now(),
        );
        assert_eq!(log["ok"], true, "{log}");
        assert!(
            log["message"].as_str().unwrap().starts_with("waiting for"),
            "{log}"
        );
        let mut before = outs;
        let mut aired_after = None;
        while t0.elapsed() < Duration::from_secs(25) {
            studio.tick(&mut s, Instant::now());
            let out = s.tick(Instant::now(), Utc::now());
            if out.contains(&Out::StaticStart) || logs(&out).contains(&"duck".to_string()) {
                aired_after = Some(t0.elapsed());
                break;
            }
            before.extend(out);
            std::thread::sleep(Duration::from_millis(30));
        }
        let aired_after = aired_after.expect("it aired once voiced");
        println!(
            "break-in {:.1} s after Enter (the fake voice takes 10 s)",
            aired_after.as_secs_f64()
        );
        assert!(aired_after >= Duration::from_secs(9), "{aired_after:?}");
        music_untouched(&before);
        assert!(jingles::find(&s.dirs, &j.key).is_some_and(|x| x.voiced()));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod history_file_tests {
    use super::*;

    /// A player-history.json as older builds wrote it: every item type, a
    /// jingle with no `how` (before it existed) and one per `how`.
    const OLD: &str = r#"[{"type":"music","number":3,"label":"Episode 03: Artist 3","from":0.0,"to":3847.0,"started":"2026-12-18T13:00:00+01:00"},{"type":"jingle","at":"2026-12-18T13:01:00+01:00","id":"fx-001-breaking","kind":"breaking","title":"fx-001-breaking","seconds":10.7,"completed":true},{"type":"jingle","at":"2026-12-18T13:02:00+01:00","id":"a","kind":"news","title":"A","seconds":3.5,"completed":true,"how":"air now"},{"type":"jingle","at":"2026-12-18T13:03:00+01:00","id":"b","kind":"news","title":"B","seconds":2.0,"completed":false,"how":"scheduled"},{"type":"jingle","at":"2026-12-18T13:04:00+01:00","id":"c","kind":"station_id","title":"C","seconds":2.95,"completed":true,"how":"after track"},{"type":"jingle","at":"2026-12-18T13:05:00+01:00","id":"d","kind":"breaking","title":"D","seconds":9.0,"completed":true,"how":"auto"},{"type":"pause","at":"2026-12-18T13:06:00+01:00","seconds":12.5}]"#;

    #[test]
    fn an_old_history_file_loads_and_is_written_back_the_same() {
        let dir = crate::settings::tests::temp_dir("old-history");
        let path = dir.join("player-history.json");
        std::fs::write(&path, OLD).unwrap();
        let t0 = Instant::now();
        let s = Station::new(
            App::new(crate::app::tests::episodes(1), 0, String::new(), 80),
            PlayerSettings::default(),
            Spool {
                segments: dir.join("segments"),
                aired: dir.join("aired"),
            },
            t0,
        )
        .with_history(path.clone());
        assert_eq!(s.history.len(), 7, "{:?}", s.history);
        let hows: Vec<Option<String>> = s
            .history
            .iter()
            .filter_map(|p| match p {
                Past::Jingle { how, .. } => Some(
                    serde_json::to_value(how)
                        .unwrap()
                        .as_str()
                        .map(str::to_string),
                ),
                _ => None,
            })
            .collect();
        assert_eq!(
            hows,
            [
                None,
                Some("air now".into()),
                Some("scheduled".into()),
                Some("after track".into()),
                Some("auto".into())
            ]
        );
        // Written back: the same JSON (a missing how stays null-free on
        // read, and the rest round-trips).
        let back: Value = serde_json::to_value(&s.history).unwrap();
        let mut old: Value = serde_json::from_str(OLD).unwrap();
        old[1]["how"] = Value::Null;
        assert_eq!(back, old);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
