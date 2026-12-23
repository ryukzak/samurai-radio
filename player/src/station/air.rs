//! The airing state machine's data: what airs ([`OnAir`]), how it came to
//! air ([`How`]), the phase it is in ([`Air`]) and how it ended ([`End`]).
//!
//! One airing goes `Idle -> Ducking -> Airing -> Restoring -> Idle`; each
//! phase carries what that airing needs, so the station keeps no side
//! flags about it.

use std::path::PathBuf;
use std::time::Instant;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize};

use crate::app::Command;
use crate::effect::RadioSound;
use crate::schedule::Entry;
use crate::segments::Ready;

/// How a jingle went on air. The names are the ones the timeline shows
/// and `player-history.json` keeps ("air now", "after track", ...).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum How {
    /// Enter in the studio.
    #[serde(rename = "air now")]
    AirNow,
    /// A timed schedule row (merge news too).
    #[serde(rename = "scheduled")]
    Scheduled,
    /// An "after this track" row, between two episodes.
    #[serde(rename = "after track")]
    AfterTrack,
    /// Auto mode picked it from `segments/`.
    #[serde(rename = "auto")]
    Auto,
    /// A settings preview (no aired file, not in the history).
    #[serde(rename = "preview")]
    Preview,
}

impl How {
    /// The words the timeline shows.
    pub fn as_str(self) -> &'static str {
        match self {
            How::AirNow => "air now",
            How::Scheduled => "scheduled",
            How::AfterTrack => "after track",
            How::Auto => "auto",
            How::Preview => "preview",
        }
    }

    /// For `#[serde(deserialize_with)]`: a missing, null or unknown value
    /// is None, so a history file with a value this build does not know
    /// still loads.
    pub fn lenient<'de, D: Deserializer<'de>>(d: D) -> Result<Option<How>, D::Error> {
        let v = Option::<serde_json::Value>::deserialize(d)?;
        Ok(v.and_then(|v| serde_json::from_value(v).ok()))
    }
}

impl std::fmt::Display for How {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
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
    /// A short name for the screen ("weather", "written by hand").
    pub title: String,
    /// The schedule entry it came from, if any.
    pub entry: Option<u64>,
    /// How it went on air.
    pub how: How,
    /// It came from a merge news row (G3): aired/ says "asap".
    pub asap: bool,
}

impl OnAir {
    /// Between two episodes (the music is stopped, not ducked).
    pub fn between(&self) -> bool {
        self.how == How::AfterTrack
    }

    /// aired/'s log reason: "asap" (merge news), "scheduled" (a row),
    /// "direct".
    pub fn aired_reason(&self) -> &'static str {
        if self.asap {
            "asap"
        } else if self.entry.is_some() {
            "scheduled"
        } else {
            "direct"
        }
    }
}

/// The airing phase.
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
        /// The schedule row it came from, taken off the schedule when it
        /// went on air: put back if the player quits mid-jingle, so a
        /// restart airs it again (AIR-1).
        row: Option<Box<Entry>>,
    },
    /// The music is coming back up (with the break-in: the static tail,
    /// then the music). `between` episodes: the static tail, then the
    /// next episode.
    Restoring {
        until: Instant,
        between: bool,
    },
}

/// Where an airing of one audio file is (the DETAIL's timeline).
#[derive(Clone, Debug, PartialEq)]
pub struct Playing {
    pub how: How,
    /// The music is still going down (the static rising): the voice is
    /// not on yet.
    pub coming: bool,
    /// The radio break-in is on (static in, static tail) rather than a
    /// plain duck.
    pub break_in: bool,
    /// The voice's position, in seconds (0 while it is coming).
    pub position: f64,
    /// The length mpv reported, if it did.
    pub length: Option<f64>,
}

/// How the segment on air ended.
#[derive(Clone, Debug, PartialEq)]
pub enum End {
    /// It played to its end.
    Completed,
    /// The listener skipped it (after its fade-out): aired/ records it
    /// where it was cut.
    Skipped,
    /// mpv failed or exited, or the player quit.
    Failed(String),
}

impl End {
    pub fn completed(&self) -> bool {
        *self == End::Completed
    }

    pub fn skipped(&self) -> bool {
        *self == End::Skipped
    }

    /// Why it stopped early ("skipped", mpv's words), None when it played
    /// to its end.
    pub fn error(&self) -> Option<&str> {
        match self {
            End::Completed => None,
            End::Skipped => Some("skipped"),
            End::Failed(why) => Some(why),
        }
    }
}

/// The episode ended and "after this track" jingles air before the next
/// one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Break {
    /// The next episode's Play, held until the jingles aired.
    pub next: Option<Command>,
}
