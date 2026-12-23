//! Time-shift: the listener goes back to a moment of today and hears the
//! day again from there, rebuilt from the history log (music runs with their
//! episode and offsets, jingles with their recordings). The station keeps
//! running live, muted for the listener; two mpvs of their own play the
//! replay. Gaps (the station off, the listener's pauses) are skipped. When
//! the replay catches up with now, the listener is live again.

use std::path::PathBuf;
use std::time::Instant;

use chrono::{DateTime, TimeDelta, Utc};

use crate::station::{Past, Station};

/// A stretch of music in the log: `url` from `offset` seconds at `from`.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub url: String,
    pub offset: f64,
}

/// A jingle in the log, with its recording.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub at: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub path: PathBuf,
    pub effect: bool,
    pub title: String,
}

/// What the replay mpvs do (the deck carries them out).
#[derive(Clone, Debug, PartialEq)]
pub enum ROut {
    Music {
        url: String,
        start: f64,
    },
    MusicVolume(f64),
    MusicStop,
    Jingle {
        path: PathBuf,
        start: f64,
        graph: Option<String>,
        volume: f64,
    },
    JingleStop,
    /// Live again: the replay mpvs quit (started again at the next replay).
    Close,
}

/// Shorter gaps are played as they were (silence); longer ones are skipped.
pub const SKIP_GAP_SECONDS: i64 = 3;
/// Closer to now than this: live.
pub const LIVE_SECONDS: i64 = 2;

#[derive(Clone, Debug)]
pub struct Replay {
    /// The day's moment at `since`.
    at: DateTime<Utc>,
    since: Instant,
    runs: Vec<Run>,
    spots: Vec<Spot>,
    /// The run / spot on the replay mpvs now.
    run: Option<usize>,
    spot: Option<usize>,
    /// The last spot started (spots are played once each).
    played: Option<usize>,
    /// A line for the log (a skipped gap).
    pub note: Option<String>,
    /// The moment the plan was read from the log: nothing after it is in
    /// `runs` / `spots` (the station went on live meanwhile).
    planned_to: DateTime<Utc>,
}

/// The episode url of a logged episode number.
fn url_of(station: &Station, number: u32) -> Option<String> {
    station
        .app
        .episodes
        .iter()
        .find(|e| e.number == number)
        .map(|e| e.url.clone())
}

/// The recording of a logged jingle: `<segments>/<id>.segment.json`'s
/// audio, else `<id>.wav` / `.m4a` next to it (also in the library).
fn recording(station: &Station, id: &str) -> Option<(PathBuf, bool)> {
    let dirs = [
        station.spool.segments.clone(),
        station.spool.segments.join("library"),
    ];
    for dir in &dirs {
        let json = dir.join(format!("{id}.segment.json"));
        if let Ok(Some(r)) = crate::segments::read_segment(&json) {
            return Some((r.audio_path, r.segment.wants_radio_effect()));
        }
        for ext in ["wav", "m4a", "mp3"] {
            let p = dir.join(format!("{id}.{ext}"));
            if p.is_file() {
                return Some((p, true));
            }
        }
    }
    None
}

/// Today's log as music runs and jingle spots, in time order.
pub fn plan(station: &Station, utc: DateTime<Utc>) -> (Vec<Run>, Vec<Spot>) {
    let mut runs = vec![];
    let mut spots = vec![];
    let ms = |s: f64| TimeDelta::milliseconds((s * 1000.) as i64);
    for p in &station.history {
        match p {
            Past::Music {
                number,
                from,
                to,
                started,
                ..
            } if to > from => {
                if let Some(url) = url_of(station, *number) {
                    let f = started.with_timezone(&Utc);
                    runs.push(Run {
                        from: f,
                        to: f + ms(to - from),
                        url,
                        offset: *from,
                    });
                }
            }
            Past::Jingle {
                at, id, seconds, ..
            } => {
                if let Some((path, effect)) = recording(station, id) {
                    let f = at.with_timezone(&Utc);
                    spots.push(Spot {
                        at: f,
                        to: f + ms(*seconds),
                        path,
                        effect,
                        title: id.clone(),
                    });
                }
            }
            _ => {}
        }
    }
    // The music playing now (logged only when it ends).
    if let Some((since, offset)) = station.music_now() {
        runs.push(Run {
            from: since,
            to: utc,
            url: station.app.episode().url.clone(),
            offset,
        });
    }
    runs.sort_by_key(|r| r.from);
    spots.sort_by_key(|s| s.at);
    (runs, spots)
}

impl Replay {
    /// Back to `at` (before `utc`).
    pub fn new(station: &Station, at: DateTime<Utc>, now: Instant, utc: DateTime<Utc>) -> Self {
        let (runs, spots) = plan(station, utc);
        Self {
            at,
            since: now,
            runs,
            spots,
            run: None,
            spot: None,
            played: None,
            note: None,
            planned_to: utc,
        }
    }

    /// The listener has passed the end of the plan (the moment it was
    /// read) and nothing in it sounds now or later: the plan must be read
    /// again (or the listener go live).
    pub fn past_plan(&self, now: Instant) -> bool {
        self.position(now) >= self.planned_to && self.nothing_ahead(now)
    }

    /// Nothing in the plan sounds now or later.
    pub fn nothing_ahead(&self, now: Instant) -> bool {
        let pos = self.position(now);
        !self.runs.iter().any(|r| r.to > pos) && !self.spots.iter().any(|s| s.to > pos)
    }

    /// Reads the plan again from the log (as of `utc`); what plays now
    /// keeps playing (no reload of the same run or spot).
    pub fn replan(&mut self, station: &Station, utc: DateTime<Utc>) {
        let (runs, spots) = plan(station, utc);
        let run = self.run.map(|i| self.runs[i].clone());
        let spot = self.spot.map(|i| self.spots[i].clone());
        let played = self.played.map(|i| self.spots[i].clone());
        let same_run = |a: &Run, b: &Run| a.from == b.from && a.url == b.url;
        let same_spot = |a: &Spot, b: &Spot| a.at == b.at && a.path == b.path;
        self.run = run.and_then(|o| runs.iter().position(|r| same_run(r, &o)));
        self.spot = spot.and_then(|o| spots.iter().position(|s| same_spot(s, &o)));
        self.played = played.and_then(|o| spots.iter().position(|s| same_spot(s, &o)));
        self.runs = runs;
        self.spots = spots;
        self.planned_to = utc;
    }

    /// Where in the day the listener is.
    pub fn position(&self, now: Instant) -> DateTime<Utc> {
        self.at + TimeDelta::from_std(now.saturating_duration_since(self.since)).unwrap_or_default()
    }

    /// How far behind live.
    pub fn behind(&self, now: Instant, utc: DateTime<Utc>) -> TimeDelta {
        utc - self.position(now)
    }

    /// The jingle replaying now, if any.
    pub fn spot_now(&self) -> Option<&Spot> {
        self.spot.map(|i| &self.spots[i])
    }

    /// Moves the playhead by `by` (the next tick reloads what plays).
    pub fn shift(&mut self, by: TimeDelta, now: Instant) {
        self.at = self.position(now) + by;
        self.since = now;
        self.run = None;
        self.spot = None;
        self.played = None;
    }

    /// True once caught up with now.
    pub fn caught_up(&self, now: Instant, utc: DateTime<Utc>) -> bool {
        self.behind(now, utc) < TimeDelta::seconds(LIVE_SECONDS)
    }

    /// What the replay mpvs should do now. `music_volume` / `jingle_volume`
    /// are the listener's (the duck applies under a jingle).
    pub fn tick(
        &mut self,
        now: Instant,
        music_volume: f64,
        duck: f64,
        jingle_volume: f64,
        graph: &Option<String>,
    ) -> Vec<ROut> {
        let mut out = vec![];
        let mut pos = self.position(now);
        // A gap with nothing logged: skip to the next sound.
        let sounding = |t: DateTime<Utc>| {
            self.runs.iter().any(|r| r.from <= t && t < r.to)
                || self.spots.iter().any(|s| s.at <= t && t < s.to)
        };
        if !sounding(pos) {
            let next = self
                .runs
                .iter()
                .map(|r| r.from)
                .chain(self.spots.iter().map(|s| s.at))
                .filter(|t| *t > pos)
                .min();
            if let Some(next) = next
                && next - pos >= TimeDelta::seconds(SKIP_GAP_SECONDS)
            {
                let gap = (next - pos).num_seconds();
                self.note = Some(format!(
                    "replay: skipped {} with nothing on air",
                    crate::timefmt::minutes_text(gap as f64)
                ));
                self.at = next;
                self.since = now;
                pos = next;
            }
        }
        // The jingle.
        let spot = self.spots.iter().position(|s| s.at <= pos && pos < s.to);
        if spot != self.spot {
            match spot {
                Some(i) if self.played != Some(i) => {
                    let s = &self.spots[i];
                    out.push(ROut::Jingle {
                        path: s.path.clone(),
                        start: (pos - s.at).num_milliseconds() as f64 / 1000.,
                        graph: if s.effect { graph.clone() } else { None },
                        volume: jingle_volume,
                    });
                    self.played = Some(i);
                }
                Some(_) => {}
                None => out.push(ROut::JingleStop),
            }
            self.spot = spot;
        }
        // The music.
        let run = self.runs.iter().rposition(|r| r.from <= pos && pos < r.to);
        if run != self.run {
            match run {
                Some(i) => {
                    let r = &self.runs[i];
                    out.push(ROut::Music {
                        url: r.url.clone(),
                        start: r.offset + (pos - r.from).num_milliseconds() as f64 / 1000.,
                    });
                }
                None => out.push(ROut::MusicStop),
            }
            self.run = run;
        }
        let level = if self.spot.is_some() { duck } else { 1. };
        out.push(ROut::MusicVolume(music_volume * level));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000 + s, 0).unwrap()
    }

    fn rig() -> Replay {
        Replay {
            at: t(0),
            since: Instant::now(),
            runs: vec![
                Run {
                    from: t(0),
                    to: t(100),
                    url: "a.mp3".into(),
                    offset: 50.,
                },
                Run {
                    from: t(400),
                    to: t(500),
                    url: "b.mp3".into(),
                    offset: 0.,
                },
            ],
            spots: vec![Spot {
                at: t(60),
                to: t(80),
                path: "j.wav".into(),
                effect: true,
                title: "j".into(),
            }],
            run: None,
            spot: None,
            played: None,
            note: None,
            planned_to: t(500),
        }
    }

    #[test]
    fn past_the_plan_with_nothing_ahead_is_noticed() {
        let mut r = rig();
        let now = r.since;
        r.at = t(450);
        assert!(!r.past_plan(now), "music still runs");
        r.at = t(520);
        assert!(r.past_plan(now), "after the plan's last sound");
        r.planned_to = t(600);
        assert!(!r.past_plan(now), "the plan reaches further");
    }

    #[test]
    fn plays_the_music_from_its_offset_then_ducks_under_the_jingle() {
        let mut r = rig();
        let now = r.since;
        r.at = t(10);
        let out = r.tick(now, 100., 0.2, 90., &None);
        assert_eq!(
            out[0],
            ROut::Music {
                url: "a.mp3".into(),
                start: 60.
            }
        );
        r.shift(TimeDelta::seconds(55), now);
        let out = r.tick(now, 100., 0.2, 90., &None);
        assert!(matches!(&out[0], ROut::Jingle { start, .. } if (*start - 5.).abs() < 0.01));
        assert_eq!(out.last(), Some(&ROut::MusicVolume(20.)));
    }

    #[test]
    fn skips_a_long_gap() {
        let mut r = rig();
        let now = r.since;
        r.at = t(150);
        let out = r.tick(now, 100., 0.2, 90., &None);
        assert_eq!(r.position(now), t(400));
        assert!(r.note.is_some());
        assert_eq!(
            out[0],
            ROut::Music {
                url: "b.mp3".into(),
                start: 0.
            }
        );
    }
}
