//! The programme as one chronological list: what played (dimmed: the
//! music from the player's history, every jingle airing from `aired/`),
//! what is on now, and the plan, computed from durations. A timed jingle
//! interrupts the music at its time (the music goes on under it); an
//! "after this track" jingle airs between this episode and the next. A
//! pause or a seek changes `now` and the position, so every planned time
//! below moves with it. Rows show clock times only: a schedule stores an
//! absolute time, and "in N min" is computed live where it is shown.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Local, TimeDelta};

use crate::app::App;
use crate::jingles::{self, Jingle};
use crate::kind::{Kind, KindInfo};
use crate::playlist;
use crate::schedule::{Entry, Schedule, When};
use crate::segments::AiredRec;
use crate::station::{OnAir, Past};
use crate::timefmt::{clock, minutes_text, written};
use crate::voicing::{Label, Queue};

mod plan;

pub use plan::plan;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Done: dimmed.
    Past,
    /// On now: highlighted.
    Now,
    /// A planned jingle.
    Jingle,
    /// The music going on after a jingle.
    Music,
    /// A planned episode.
    Episode,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub time: Option<DateTime<Local>>,
    pub tone: Tone,
    /// The kind badge ("ROUTINE·intro") and its kind (for its colour).
    pub badge: Option<(String, Kind)>,
    pub text: String,
    /// A second line (a jingle's first line of text).
    pub detail: Option<String>,
    /// The schedule entry this row plans, if any.
    pub entry: Option<u64>,
    /// The jingle (its key) this row airs or aired, if known.
    pub jingle: Option<String>,
    /// The episode (its index in the list) this row plays or played.
    pub episode: Option<usize>,
    /// A jingle being written for this place (its job id, stable while
    /// other writes finish).
    pub pending: Option<u64>,
    /// Where a jingle added at this row lands (None: a past row).
    pub slot: Option<When>,
    /// An aired row: its full transcript and the airing's header.
    pub aired: Option<(String, String)>,
    /// What this row is, stable across redraws (a pick keeps it while
    /// estimated times move): `entry:7`, `pending:3` (a write's job id),
    /// `now`, `ep:#77 …`, `cont:entry:7`.
    pub id: String,
}

impl Row {
    fn new(time: Option<DateTime<Local>>, tone: Tone, text: impl Into<String>) -> Self {
        Self {
            time,
            tone,
            badge: None,
            text: text.into(),
            detail: None,
            entry: None,
            jingle: None,
            episode: None,
            pending: None,
            slot: None,
            aired: None,
            id: String::new(),
        }
    }

    /// The badge and the text, as one string (tests, headless).
    pub fn plain(&self) -> String {
        match &self.badge {
            Some((b, _)) => format!("{b} {}", self.text),
            None => self.text.clone(),
        }
    }
}

/// A jingle the writer is writing for a place in the timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingRow {
    /// The write's id (the studio's [`crate::studio::Pending::id`]).
    pub id: u64,
    pub when: When,
    pub info: KindInfo,
    /// "writing 4 s", "failed: ..."
    pub state: String,
}

/// What runs for each script: being written again, voiced (or queued
/// for the voice), or failed.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    /// The voice's work: what is voiced, voicing, queued or failed.
    pub voice: Queue,
    /// Script ids being written again (regenerate).
    pub writing: HashSet<String>,
    /// Script ids whose last job failed, and why.
    pub failed: HashMap<String, String>,
}

pub struct Input<'a> {
    pub now: DateTime<Local>,
    pub history: &'a [Past],
    /// Every airing from `aired/` (this run and earlier ones).
    pub aired: &'a [AiredRec],
    pub app: &'a App,
    pub on_air: Option<&'a OnAir>,
    /// "After this track" jingles are airing (the episode has ended).
    pub between: bool,
    pub schedule: &'a Schedule,
    pub jingles: &'a [Jingle],
    pub progress: &'a Progress,
    /// Jingles being written for a place.
    pub pending: &'a [PendingRow],
    /// How many episodes after this one to plan.
    pub episodes_ahead: usize,
    /// Jingle ages are relative under this many hours (player setting).
    pub age_hours: f64,
}

/// The rows, and the index of the row that is on now.
pub struct Plan {
    pub rows: Vec<Row>,
    pub current: usize,
    /// When the next planned jingle airs, its badge and title.
    pub next_jingle: Option<(DateTime<Local>, String, String)>,
    /// When the next episode starts, and its label.
    pub next_episode: Option<(DateTime<Local>, String)>,
}

fn secs(d: f64) -> TimeDelta {
    TimeDelta::milliseconds((d.max(0.) * 1000.) as i64)
}

/// "voiced 0:11", "⠋ voicing 12 s (≈35 s)", "queued #2", "voice failed:
/// ...", "writing…", "failed (see LOG)", "text only - press v".
pub fn voice_state(j: Option<&Jingle>, progress: &Progress) -> String {
    let Some(j) = j else {
        return "missing".into();
    };
    if progress.writing.contains(&j.id) {
        return "writing…".into();
    }
    match progress.voice.label(j) {
        Label::TextOnly if progress.failed.contains_key(&j.id) => "failed (see LOG)".into(),
        label => label.text(),
    }
}

/// How long a jingle takes: its audio, else an estimate from its text.
fn length_of(j: Option<&Jingle>) -> f64 {
    match j {
        Some(j) => j
            .duration()
            .unwrap_or_else(|| jingles::target_seconds(&j.text)),
        None => 0.,
    }
}

/// The first `n` words of a text, with "…" when there are more.
pub fn first_n_words(text: &str, n: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut s = words.iter().take(n).copied().collect::<Vec<_>>().join(" ");
    if words.len() > n {
        s.push('…');
    }
    s
}

/// Merge news the station asked for that is not voiced yet (G3): rows
/// right after the one on now ("♪ merge news: writing…").
pub fn add_placeholders(plan: &mut Plan, placeholders: &[String]) {
    for (i, text) in placeholders.iter().enumerate() {
        let row = Row::new(None, Tone::Jingle, format!("♪ {text}"));
        plan.rows.insert(plan.current + 1 + i, row);
    }
}

/// "~" when a time is only a guess (a segment file's mtime, for segments
/// written before `created_at` / `voiced_at`).
pub fn guess_mark(guessed: bool) -> &'static str {
    if guessed { "~" } else { "" }
}

/// A jingle's written age, "~" marking a guess ("~25 min ago").
pub fn written_label(j: &Jingle, now: DateTime<Local>, relative_hours: f64) -> Option<String> {
    j.created.map(|c| {
        format!(
            "{}{}",
            guess_mark(j.created_guessed),
            written(c, now, relative_hours)
        )
    })
}

/// A jingle's voiced age, "~" marking a guess.
pub fn voiced_label(j: &Jingle, now: DateTime<Local>, relative_hours: f64) -> Option<String> {
    j.voiced_at.map(|v| {
        format!(
            "{}{}",
            guess_mark(j.voiced_guessed),
            written(v, now, relative_hours)
        )
    })
}

#[cfg(test)]
mod tests;
