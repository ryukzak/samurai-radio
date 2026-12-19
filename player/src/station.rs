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
mod tests;
