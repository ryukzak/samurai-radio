//! The program clock and the day's slots (contracts/slots.v1.schema.json,
//! docs/slots-design.md). The [schedule] table of config.toml is the
//! template ([`clock`]); each local day it is expanded into
//! `$RADIO_HOME/state/slots-YYYY-MM-DD.json` ([`store`]), which the writer
//! fills and the player airs. Both programs write that file, so every
//! write is a locked read-modify-write ([`store::update`]).
//!
//! This module has no station and no screen: the station's driver
//! (`station/slotting.rs`) decides what airs, the RUNDOWN panel draws
//! [`DayFile`]s, and the UI's slot keys call the [`Desk`] edits here.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Local, NaiveDate, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

pub mod clock;
pub mod migrate;
pub mod program;
pub mod rest;
pub mod rules;
pub mod store;

pub use clock::ClockConfig;

/// The slot's state (who moves it: docs/slots-design.md section 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotState {
    Empty,
    Planned,
    Writing,
    Voicing,
    Ready,
    Aired,
    Skipped,
    Missed,
}

impl SlotState {
    /// The row's glyph: ✓ aired, ● ready, ◐ writing/voicing, ○ planned,
    /// · empty, – skipped, ✗ missed.
    pub fn glyph(self) -> &'static str {
        match self {
            SlotState::Aired => "✓",
            SlotState::Ready => "●",
            SlotState::Writing | SlotState::Voicing => "◐",
            SlotState::Planned => "○",
            SlotState::Empty => "·",
            SlotState::Skipped => "–",
            SlotState::Missed => "✗",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            SlotState::Empty => "empty",
            SlotState::Planned => "planned",
            SlotState::Writing => "writing",
            SlotState::Voicing => "voicing",
            SlotState::Ready => "ready",
            SlotState::Aired => "aired",
            SlotState::Skipped => "skipped",
            SlotState::Missed => "missed",
        }
    }

    /// Done with: it will not air any more.
    pub fn closed(self) -> bool {
        matches!(
            self,
            SlotState::Aired | SlotState::Skipped | SlotState::Missed
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hardness {
    Soft,
    Hard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Policy {
    Always,
    IfNews,
    IfDue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Clock,
    Reminder,
    Merge,
    Breaking,
    User,
    Migrated,
}

impl Origin {
    pub fn word(self) -> &'static str {
        match self {
            Origin::Clock => "clock",
            Origin::Reminder => "reminder",
            Origin::Merge => "merge",
            Origin::Breaking => "breaking",
            Origin::User => "user",
            Origin::Migrated => "migrated",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    NothingNew,
    NothingChanged,
    NewsGap,
    NewsCap,
    User,
    Folded,
    Late,
    Failed,
    Expired,
    Superseded,
    OffHours,
    /// Held by a meeting block (planned silence).
    Meeting,
    /// Held by a quiet block (music only).
    Quiet,
    /// The hour's talk would go over the program's talk cap.
    TalkCap,
}

/// The note on a slot missed while the station was off air.
pub const OFFLINE_NOTE: &str = "station offline";

impl Reason {
    pub fn text(self) -> &'static str {
        match self {
            Reason::NothingNew => "nothing new",
            Reason::NothingChanged => "nothing changed",
            Reason::NewsGap => "news gap",
            Reason::NewsCap => "news cap",
            Reason::User => "by you",
            Reason::Folded => "folded",
            Reason::Late => "late",
            Reason::Failed => "failed",
            Reason::Expired => "expired",
            Reason::Superseded => "superseded",
            Reason::OffHours => "off hours",
            Reason::Meeting => "meeting",
            Reason::Quiet => "quiet",
            Reason::TalkCap => "talk cap",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnchorKind {
    AfterTrack,
    BeforeEpisode,
}

/// A user slot tied to a track boundary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    #[serde(rename = "type")]
    pub kind: AnchorKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// RFC 3339 in UTC, to the second ("2026-12-18T12:00:00Z").
pub mod utc_secs {
    use chrono::{DateTime, SecondsFormat, Utc};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn text(t: &DateTime<Utc>) -> String {
        t.to_rfc3339_opts(SecondsFormat::Secs, true)
    }

    pub fn serialize<S: Serializer>(t: &DateTime<Utc>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&text(t))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<DateTime<Utc>, D::Error> {
        let s = String::deserialize(d)?;
        DateTime::parse_from_rfc3339(&s)
            .map(|t| t.with_timezone(&Utc))
            .map_err(serde::de::Error::custom)
    }

    pub mod opt {
        use super::*;

        pub fn serialize<S: Serializer>(
            t: &Option<DateTime<Utc>>,
            s: S,
        ) -> Result<S::Ok, S::Error> {
            match t {
                Some(t) => s.serialize_str(&text(t)),
                None => s.serialize_none(),
            }
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(
            d: D,
        ) -> Result<Option<DateTime<Utc>>, D::Error> {
            let s = Option::<String>::deserialize(d)?;
            s.map(|s| {
                DateTime::parse_from_rfc3339(&s)
                    .map(|t| t.with_timezone(&Utc))
                    .map_err(serde::de::Error::custom)
            })
            .transpose()
        }
    }
}

/// Fields this build does not know, kept as they are on every rewrite
/// (docs/rundown-design.md P9: the next additive change needs no dance).
pub type Extra = serde_json::Map<String, serde_json::Value>;

/// One planned airing (slot v1). Field order follows the schema.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Slot {
    pub id: String,
    #[serde(with = "utc_secs")]
    pub at: DateTime<Utc>,
    /// routine | news | breaking | retro.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routine: Option<String>,
    pub hardness: Hardness,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_minutes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<Policy>,
    pub origin: Origin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub state: SlotState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segment_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headline: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<String>,
    pub locked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub source_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_uid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<Anchor>,
    /// The program that made it (programs, docs/rundown-design.md P5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// The daypart it falls in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daypart: Option<String>,
    /// meeting_before / meeting_after: their meeting; a held slot: the
    /// block that holds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
    /// Talk length for the talk cap (an estimate until voiced).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    /// Who reads it (cast): a speaker id, the lead of a duet. Set by the
    /// writer's assignment pass; the player sets it on a swap (`H`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
    /// A duet's second speaker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cohost: Option<String>,
    /// The user chose the speaker (`H`): the writer never changes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker_pinned: Option<bool>,
    /// Its script ends by passing the microphone to this later slot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_to: Option<String>,
    #[serde(
        default,
        with = "utc_secs::opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub updated_at: Option<DateTime<Utc>>,
    #[serde(
        default,
        with = "utc_secs::opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub aired_at: Option<DateTime<Utc>>,
    #[serde(flatten, default, skip_serializing_if = "Extra::is_empty")]
    pub extra: Extra,
}

/// A soft slot's window when the file has none.
pub const DEFAULT_WINDOW: u32 = 15;
/// A hard slot whose time passed this long ago without airing is missed
/// (merge news excepted: it always airs).
pub const HARD_GRACE: TimeDelta = TimeDelta::minutes(30);

impl Slot {
    /// A new slot, empty, unlocked.
    pub fn new(
        id: String,
        at: DateTime<Utc>,
        kind: &str,
        hardness: Hardness,
        origin: Origin,
    ) -> Self {
        Self {
            id,
            at,
            kind: kind.into(),
            routine: None,
            hardness,
            window_minutes: None,
            policy: None,
            origin,
            label: None,
            state: SlotState::Empty,
            script_id: None,
            segment_id: None,
            headline: None,
            brief: None,
            locked: false,
            reason: None,
            note: None,
            source_ids: vec![],
            event_uid: None,
            anchor: None,
            program: None,
            daypart: None,
            block_id: None,
            seconds: None,
            speaker: None,
            cohost: None,
            speaker_pinned: None,
            handoff_to: None,
            updated_at: None,
            aired_at: None,
            extra: Extra::new(),
        }
    }

    pub fn window(&self) -> TimeDelta {
        TimeDelta::minutes(i64::from(self.window_minutes.unwrap_or(DEFAULT_WINDOW)))
    }

    pub fn hard(&self) -> bool {
        self.hardness == Hardness::Hard
    }

    /// The last moment it may still go on air.
    pub fn deadline(&self) -> DateTime<Utc> {
        match (self.hardness, self.origin) {
            _ if self.anchor.is_some() => DateTime::<Utc>::MAX_UTC,
            (Hardness::Hard, Origin::Merge) => DateTime::<Utc>::MAX_UTC,
            (Hardness::Hard, _) => self.at + HARD_GRACE,
            (Hardness::Soft, _) => self.at + self.window(),
        }
    }

    /// News for the news rules: kind news, not breaking.
    pub fn counts_as_news(&self) -> bool {
        self.kind == "news" && self.origin != Origin::Breaking
    }

    /// "NEWS", "ROUTINE·time_check", "RETRO", "BREAKING".
    pub fn badge(&self) -> String {
        let k = self.kind.to_uppercase();
        match &self.routine {
            Some(r) => format!("{k}·{r}"),
            None => k,
        }
    }

    /// Missed because the station was off air (not running, or asleep).
    pub fn offline(&self) -> bool {
        self.state == SlotState::Missed
            && self.reason == Some(Reason::Late)
            && self.note.as_deref() == Some(OFFLINE_NOTE)
    }

    /// Why it closed, in a few words ("late", "station offline", ...).
    pub fn reason_text(&self) -> Option<&'static str> {
        if self.offline() {
            return Some(OFFLINE_NOTE);
        }
        self.reason.map(Reason::text)
    }

    /// What the row says after the badge: the headline, a label, the
    /// reason.
    pub fn summary(&self) -> String {
        if let Some(r) = self.reason
            && self.state.closed()
        {
            // Held by a block (docs/rundown-design.md P7.4).
            let word = match r {
                Reason::Meeting | Reason::Quiet => "held",
                _ => self.state.word(),
            };
            if self.offline() {
                return format!("{word}: {OFFLINE_NOTE}");
            }
            let mut s = format!("{word}: {}", r.text());
            if let Some(n) = &self.note {
                s.push_str(&format!(" ({n})"));
            }
            return s;
        }
        let what = self
            .headline
            .clone()
            .or_else(|| self.label.clone())
            .or_else(|| self.brief.clone())
            .unwrap_or_default();
        if what.is_empty() {
            self.state.word().to_string()
        } else {
            format!("{} · {what}", self.state.word())
        }
    }
}

/// `state/slots-YYYY-MM-DD.json` (day_file v1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DayFile {
    pub v: u32,
    pub date: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tz: Option<String>,
    pub rev: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_hash: Option<String>,
    /// The program on air (absent: none, the [schedule] clock).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<program::DayProgram>,
    /// Meeting and quiet blocks, sorted by `starts_at`, then id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocks: Vec<program::Block>,
    pub slots: Vec<Slot>,
    #[serde(flatten, default, skip_serializing_if = "Extra::is_empty")]
    pub extra: Extra,
}

impl DayFile {
    pub fn get(&self, id: &str) -> Option<&Slot> {
        self.slots.iter().find(|s| s.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Slot> {
        self.slots.iter_mut().find(|s| s.id == id)
    }

    /// Sorted by `at`, then id (the contract's order).
    pub fn sort(&mut self) {
        self.slots
            .sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.id.cmp(&b.id)));
    }

    /// A one-off slot id that is free: `<YYYYMMDD-HHMM>-<origin>-<key>`,
    /// with `-2`, `-3` if taken.
    pub fn free_id(&self, at: DateTime<Utc>, origin: &str, key: &str) -> String {
        let stamp = at.with_timezone(&Local).format("%Y%m%d-%H%M");
        let base = format!("{stamp}-{origin}-{}", clean_key(key));
        let mut id = base.clone();
        let mut n = 2;
        while self.get(&id).is_some() {
            id = format!("{base}-{n}");
            n += 1;
        }
        id
    }

    /// The next free user number (`...-user-<n>`).
    pub fn next_user_n(&self) -> u32 {
        self.slots
            .iter()
            .filter_map(|s| s.id.rsplit_once("-user-").and_then(|(_, n)| n.parse().ok()))
            .max()
            .unwrap_or(0)
            + 1
    }
}

/// Only `[A-Za-z0-9_]` (slot id parts).
pub fn clean_key(key: &str) -> String {
    let k: String = key
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if k.is_empty() { "x".into() } else { k }
}

/// The local date of a moment.
pub fn local_date(t: DateTime<Utc>) -> NaiveDate {
    t.with_timezone(&Local).date_naive()
}

/// The player's view of the day file: the config, the file as last read,
/// and what the station armed for it. Every change goes through
/// [`Desk::edit`] (the locked read-modify-write).
#[derive(Debug)]
pub struct Desk {
    /// `$RADIO_HOME/state`.
    pub dir: PathBuf,
    pub config: ClockConfig,
    /// Today's file as last read (None until the first refresh).
    pub day: Option<DayFile>,
    pub path: PathBuf,
    seen: Option<(SystemTime, u64)>,
    /// Schedule entry n -> the slot it airs (armed by the station).
    pub links: HashMap<u64, String>,
    /// Slots the user asked to air now (exempt from the news rules and the
    /// mode): they air as soon as they are ready.
    pub air_soon: HashSet<String>,
    /// The last read or write error, for the LOG.
    pub error: Option<String>,
    /// The programs: the presets and the user's `[[program]]` tables.
    pub programs: program::Catalog,
    /// config.toml, where the picker's S writes `auto` (None: nowhere).
    pub config_path: Option<PathBuf>,
    /// The station's cast (`[station]`, else the default): names on screen.
    pub cast: crate::cast::Cast,
}

impl Desk {
    pub fn new(dir: PathBuf, config: ClockConfig) -> Self {
        Self {
            dir,
            config,
            day: None,
            path: PathBuf::new(),
            seen: None,
            links: HashMap::new(),
            air_soon: HashSet::new(),
            error: None,
            programs: program::Catalog::builtin(),
            config_path: None,
            cast: crate::cast::Cast::builtin(),
        }
    }

    /// `$RADIO_HOME/state` with the [schedule] table of config.toml.
    pub fn default_desk() -> Self {
        let path = crate::config::path();
        let config = ClockConfig::load(&path);
        let mut desk = Self::new(crate::home::radio_home().join("state"), config);
        desk.programs = program::Catalog::load(&path);
        desk.cast = crate::cast::Cast::load(&path);
        desk.config_path = Some(path);
        desk
    }

    /// The day file for this local date.
    pub fn path_for(&self, date: NaiveDate) -> PathBuf {
        store::path(&self.dir, date)
    }

    /// Reads the file for `utc`'s local date when it changed (making it
    /// from the clock when it is missing). True when the day changed.
    pub fn refresh(&mut self, utc: DateTime<Utc>) -> bool {
        let date = local_date(utc);
        let path = self.path_for(date);
        if path != self.path {
            self.path = path.clone();
            self.seen = None;
            self.day = None;
        }
        if !path.exists() {
            return self.recover(&path, date);
        }
        let now_seen = stamp(&path);
        if now_seen.is_some() && now_seen == self.seen && self.day.is_some() {
            return false;
        }
        match store::read(&path) {
            Ok(Some(day)) => {
                let changed = self.day.as_ref() != Some(&day);
                self.day = Some(day);
                self.seen = now_seen;
                self.error = None;
                changed
            }
            Ok(None) => false,
            // It does not parse: kept aside, a fresh day from the clock.
            Err(_) => self.recover(&path, date),
        }
    }

    /// Makes the day file from the clock when it is missing (or moves a
    /// broken one aside first: the LOG says so). True when it was made.
    fn recover(&mut self, path: &Path, date: NaiveDate) -> bool {
        let config = self.config.clone();
        match store::update_noting(path, || config.expand(date), |_| false) {
            Ok((day, note)) => {
                self.day = Some(day);
                self.seen = stamp(path);
                self.error = note;
                true
            }
            Err(e) => {
                self.error = Some(format!("{e:#}"));
                false
            }
        }
    }

    /// A locked read-modify-write of today's file: `f` changes the day and
    /// says whether it did. The cached day is the result.
    pub fn edit(&mut self, f: impl FnOnce(&mut DayFile) -> bool) -> bool {
        if self.path.as_os_str().is_empty() {
            return false;
        }
        let date = self
            .day
            .as_ref()
            .and_then(|d| NaiveDate::parse_from_str(&d.date, "%Y-%m-%d").ok())
            .unwrap_or_else(|| Local::now().date_naive());
        let config = self.config.clone();
        let mut changed = false;
        match store::update_noting(
            &self.path,
            || config.expand(date),
            |d| {
                changed = f(d);
                changed
            },
        ) {
            Ok((day, note)) => {
                self.day = Some(day);
                self.seen = stamp(&self.path);
                self.error = note;
            }
            Err(e) => self.error = Some(format!("{e:#}")),
        }
        changed
    }

    pub fn slot(&self, id: &str) -> Option<&Slot> {
        self.day.as_ref()?.get(id)
    }

    pub fn slots(&self) -> &[Slot] {
        self.day.as_ref().map(|d| d.slots.as_slice()).unwrap_or(&[])
    }

    /// The schedule entry armed for this slot, if any.
    pub fn entry_of(&self, id: &str) -> Option<u64> {
        self.links
            .iter()
            .find(|(_, s)| s.as_str() == id)
            .map(|(n, _)| *n)
    }

    /// L: lock / unlock. Returns the new value.
    pub fn toggle_lock(&mut self, id: &str, utc: DateTime<Utc>) -> Option<bool> {
        let mut to = None;
        self.edit(|d| {
            let Some(s) = d.get_mut(id) else { return false };
            s.locked = !s.locked;
            s.updated_at = Some(utc);
            to = Some(s.locked);
            true
        });
        to
    }

    /// X: skip (reason user) / un-skip (back to what it was: ready when
    /// its segment is known, else empty). A user or migrated slot is
    /// deleted instead. Returns what happened.
    pub fn skip(&mut self, id: &str, utc: DateTime<Utc>) -> Option<&'static str> {
        let mut did = None;
        self.edit(|d| {
            let Some(i) = d.slots.iter().position(|s| s.id == id) else {
                return false;
            };
            let s = &mut d.slots[i];
            if matches!(s.origin, Origin::User | Origin::Migrated) && s.state != SlotState::Aired {
                d.slots.remove(i);
                did = Some("deleted");
                return true;
            }
            match s.state {
                SlotState::Aired => return false,
                SlotState::Skipped
                    if matches!(
                        s.reason,
                        Some(Reason::User | Reason::Meeting | Reason::Quiet | Reason::TalkCap)
                    ) =>
                {
                    // A held row un-skipped airs despite its quiet block
                    // or the talk cap: the user asked (locked).
                    if s.reason != Some(Reason::User) {
                        s.locked = true;
                    }
                    s.state = if s.segment_id.is_some() {
                        SlotState::Ready
                    } else if s.script_id.is_some() {
                        SlotState::Voicing
                    } else {
                        SlotState::Empty
                    };
                    s.reason = None;
                    s.note = None;
                    did = Some("un-skipped");
                }
                _ => {
                    s.state = SlotState::Skipped;
                    s.reason = Some(Reason::User);
                    s.note = None;
                    did = Some("skipped");
                }
            }
            s.updated_at = Some(utc);
            true
        });
        did
    }

    /// m: moves the slot by `minutes` (its id stays).
    pub fn move_by(&mut self, id: &str, minutes: i64, utc: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.set_at(id, None, minutes, utc)
    }

    /// Sets the slot's time (`to`, else its time + `minutes`); a slot
    /// that was missed for lateness and now lies ahead can air again.
    pub fn set_at(
        &mut self,
        id: &str,
        to: Option<DateTime<Utc>>,
        minutes: i64,
        utc: DateTime<Utc>,
    ) -> Option<DateTime<Utc>> {
        let mut at = None;
        self.edit(|d| {
            let Some(s) = d.get_mut(id) else { return false };
            if s.state == SlotState::Aired {
                return false;
            }
            s.at = to.unwrap_or(s.at + TimeDelta::minutes(minutes));
            if s.state == SlotState::Missed && s.reason == Some(Reason::Late) && s.deadline() > utc
            {
                s.state = if s.segment_id.is_some() {
                    SlotState::Ready
                } else if s.script_id.is_some() {
                    SlotState::Voicing
                } else {
                    SlotState::Empty
                };
                s.reason = None;
            }
            s.updated_at = Some(utc);
            at = Some(s.at);
            d.sort();
            true
        });
        at
    }

    /// a: a one-off user slot. `segment` puts a voiced jingle in it (ready,
    /// locked); else the writer fills it (from `brief`, if any).
    #[allow(clippy::too_many_arguments)]
    pub fn add_user(
        &mut self,
        at: DateTime<Utc>,
        kind: &str,
        routine: Option<&str>,
        hardness: Hardness,
        brief: Option<&str>,
        jingle: Option<(&str, Option<&str>, &str)>,
        utc: DateTime<Utc>,
    ) -> Option<String> {
        let mut made = None;
        self.edit(|d| {
            let n = d.next_user_n();
            let id = d.free_id(at, "user", &n.to_string());
            let mut s = Slot::new(id.clone(), at, kind, hardness, Origin::User);
            s.routine = routine.map(str::to_string);
            if hardness == Hardness::Soft {
                s.window_minutes = Some(DEFAULT_WINDOW);
            }
            s.policy = Some(Policy::Always);
            s.brief = brief.map(str::to_string);
            if let Some((segment, script, title)) = jingle {
                s.segment_id = Some(segment.to_string());
                s.script_id = script.map(str::to_string);
                s.headline = Some(cut(title, 160));
                s.state = SlotState::Ready;
                s.locked = true;
            }
            s.updated_at = Some(utc);
            d.slots.push(s);
            d.sort();
            made = Some(id);
            true
        });
        made
    }

    /// Back to empty so the writer fills it again (fill now on a skipped
    /// or missed slot).
    pub fn reopen(&mut self, id: &str, utc: DateTime<Utc>) -> bool {
        self.edit(|d| {
            let Some(s) = d.get_mut(id) else { return false };
            if !matches!(s.state, SlotState::Skipped | SlotState::Missed) {
                return false;
            }
            s.state = SlotState::Empty;
            s.reason = None;
            s.note = None;
            s.script_id = None;
            s.segment_id = None;
            s.updated_at = Some(utc);
            true
        })
    }

    /// H: the next cast member reads this slot (a duet: lead and cohost
    /// swap), pinned (docs/cast-design.md 9.3). Refused for an aired,
    /// skipped or missed slot.
    pub fn swap_speaker(&mut self, id: &str, utc: DateTime<Utc>) -> Result<Swap, String> {
        let cast = self.cast.clone();
        let mut out: Result<Swap, String> = Err(format!("{id}: gone"));
        self.edit(|d| {
            let Some(s) = d.get(id) else { return false };
            match s.state {
                SlotState::Aired => {
                    out = Err(format!("{id} already aired: its speaker stays"));
                    return false;
                }
                SlotState::Skipped | SlotState::Missed => {
                    out = Err(format!("{id} is {}: nobody reads it", s.state.word()));
                    return false;
                }
                _ => {}
            }
            // Old default ids (buster, viola) are read, and written, as the new ones.
            let canon = |x: &Option<String>| x.as_deref().map(|i| cast.canon(i));
            let (speaker, co) = (canon(&s.speaker), canon(&s.cohost));
            let from = speaker.clone();
            let (to, cohost) = match (&speaker, &co) {
                (Some(lead), Some(co)) => (co.clone(), Some(lead.clone())),
                (Some(lead), None) => match cast.next_after(lead) {
                    Some(n) => (n.to_string(), None),
                    None => {
                        out = Err("the cast is empty".into());
                        return false;
                    }
                },
                // No speaker yet: the writer's default is the lead, so
                // the swap gives it to the one after the lead.
                (None, _) => match cast.lead().and_then(|l| cast.next_after(l)) {
                    Some(n) => (n.to_string(), co.clone()),
                    None => {
                        out = Err("the cast is empty".into());
                        return false;
                    }
                },
            };
            if cohost.as_deref() == Some(to.as_str()) || (from.as_deref() == Some(to.as_str())) {
                out = Err("only one speaker in the cast: nobody to swap with".into());
                return false;
            }
            let written = s.script_id.is_some()
                && matches!(
                    s.state,
                    SlotState::Writing | SlotState::Voicing | SlotState::Ready
                );
            // The neighbours whose texts name the old speaker: the slot
            // that hands off to this one, and the one this hands off to.
            let mut neighbours = vec![];
            for x in &d.slots {
                let linked = x.handoff_to.as_deref() == Some(id)
                    || s.handoff_to.as_deref() == Some(x.id.as_str());
                if linked && x.id != id && x.script_id.is_some() && !x.state.closed() {
                    neighbours.push(x.id.clone());
                }
            }
            let s = d.get_mut(id).expect("found above");
            s.speaker = Some(to.clone());
            s.cohost = cohost.clone();
            s.speaker_pinned = Some(true);
            s.updated_at = Some(utc);
            // A hand-off goes to the other host (the contract): a link
            // whose two ends now share a speaker is dropped, on either
            // side, whatever its state: an aired source's file must pass
            // too (the open neighbours are written again anyway).
            let speaker_of = |d: &DayFile, x: &str| d.get(x).and_then(|x| canon(&x.speaker));
            let mut unlinked = vec![];
            for i in 0..d.slots.len() {
                let x = &d.slots[i];
                let Some(target) = x.handoff_to.clone() else {
                    continue;
                };
                if x.id != id && target != id {
                    continue;
                }
                if canon(&x.speaker) == speaker_of(d, &target) {
                    let x = &mut d.slots[i];
                    x.handoff_to = None;
                    x.updated_at = Some(utc);
                    unlinked.push(x.id.clone());
                }
            }
            out = Ok(Swap {
                from,
                to,
                cohost,
                regenerate: written,
                neighbours,
                unlinked,
            });
            true
        });
        out
    }

    /// e: the user edits the slot's text: it is theirs now.
    pub fn lock(&mut self, id: &str, utc: DateTime<Utc>) -> bool {
        self.edit(|d| {
            let Some(s) = d.get_mut(id) else { return false };
            if s.locked {
                return false;
            }
            s.locked = true;
            s.updated_at = Some(utc);
            true
        })
    }
}

impl Desk {
    /// The program on air at `utc` (from today's file).
    pub fn program_on_air(&self, utc: DateTime<Utc>) -> Option<&program::DayProgram> {
        program::on_air(self.day.as_ref()?, utc)
    }

    /// The catalog's program behind the one on air (None: none on air,
    /// or its table is gone).
    pub fn running(&self, utc: DateTime<Utc>) -> Option<&program::Program> {
        let p = self.program_on_air(utc)?;
        self.programs
            .find(&p.name)
            .or_else(|| self.programs.preset(p.preset.as_deref()?))
    }

    /// The settings of the program on air at `t` (its daypart's).
    pub fn part_at(&self, t: DateTime<Utc>, utc: DateTime<Utc>) -> Option<program::Part> {
        let p = self.program_on_air(utc)?;
        let dp = p.daypart_at(t).map(|d| d.name.clone());
        Some(self.running(utc)?.part(dp.as_deref()))
    }

    /// The program started for later today (not on air yet), if any.
    pub fn program_pending(&self, utc: DateTime<Utc>) -> Option<&program::DayProgram> {
        self.day
            .as_ref()?
            .program
            .as_ref()
            .filter(|p| p.pending(utc))
    }

    /// Starts program `name` now (a switch when one is on air). Returns
    /// the day program, or why not.
    pub fn start_program(
        &mut self,
        name: &str,
        by: program::StartedBy,
        utc: DateTime<Utc>,
    ) -> Result<program::DayProgram, String> {
        self.start_program_at(name, by, utc, None, utc)
    }

    /// Starts program `name` at `starts` (now, or later: the day file has
    /// it with that `started_at`, as the writer's `program start --at`)
    /// until `ends` (None: its own end from there; else it runs as
    /// [`rest::shaped`] to `ends`, which may be after midnight). A program
    /// on air, or one started for later, is replaced. Returns the day
    /// program, or why not.
    pub fn start_program_at(
        &mut self,
        name: &str,
        by: program::StartedBy,
        starts: DateTime<Utc>,
        ends: Option<DateTime<Utc>>,
        utc: DateTime<Utc>,
    ) -> Result<program::DayProgram, String> {
        let p = self
            .programs
            .find(name)
            .cloned()
            .ok_or_else(|| format!("no program called {name}"))?;
        let starts = program::floor_minute(starts.max(utc));
        if local_date(starts) != local_date(utc) {
            return Err("a program starts today: pick an earlier start".into());
        }
        let shape = match ends {
            Some(e) if e <= starts => {
                return Err(format!(
                    "{name} would end at {} before it starts",
                    program::hm(e)
                ));
            }
            Some(e) if e != p.ends(starts) => rest::shaped(&p, starts, e, None),
            _ => p.clone(),
        };
        let mut exp = shape.expand(starts, by);
        exp.program.hash = p.hash(exp.program.started_at);
        let date = local_date(utc);
        let clock = self.config.expand(date);
        if self.path.as_os_str().is_empty() {
            self.refresh(utc);
        }
        let ok = self.edit(|d| {
            d.start_program(&exp, &clock, utc);
            true
        });
        if !ok {
            return Err(self.error.clone().unwrap_or_else(|| "cannot write".into()));
        }
        Ok(exp.program)
    }

    /// Stops the program on air (or the one started for later: it never
    /// airs). Its name, if one was.
    pub fn stop_program(&mut self, utc: DateTime<Utc>) -> Option<String> {
        let name = self
            .program_on_air(utc)
            .or_else(|| self.program_pending(utc))?
            .name
            .clone();
        let clock = self.config.expand(local_date(utc));
        self.edit(|d| d.stop_program(&clock, utc)).then_some(name)
    }

    /// The `auto` program starts by itself when it is due and today's
    /// file has no program yet (a program the user stopped stays off).
    pub fn auto_start(&mut self, utc: DateTime<Utc>) -> Option<program::DayProgram> {
        if self.day.as_ref().is_none_or(|d| d.program.is_some()) {
            return None;
        }
        let name = self.programs.auto_due(utc)?.name().to_string();
        self.start_program(&name, program::StartedBy::Auto, utc)
            .ok()
    }

    /// S in the picker: program `name` starts by itself at its start on
    /// its days (`auto = true` in config.toml; a preset is copied into a
    /// new `[[program]]`); `auto` is cleared elsewhere. Says what it did.
    pub fn schedule_program(&mut self, name: &str) -> Result<String, String> {
        let p = self
            .programs
            .find(name)
            .cloned()
            .ok_or_else(|| format!("no program called {name}"))?;
        let start = p.start().to_string();
        if start == "now" {
            return Err(format!(
                "{name} starts \"now\": give it a start = \"HH:MM\" in config.toml first"
            ));
        }
        let path = self
            .config_path
            .clone()
            .ok_or_else(|| "no config.toml".to_string())?;
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let preset = p.builtin.then(|| p.preset.clone()).flatten();
        let new =
            program::set_auto(&text, name, preset.as_deref()).map_err(|e| format!("{e:#}"))?;
        crate::config::write_file(&path, new.as_bytes()).map_err(|e| format!("{e:#}"))?;
        self.programs = program::Catalog::load(&path);
        let days = p
            .cfg
            .days
            .as_ref()
            .map(|d| d.join(" "))
            .unwrap_or_else(|| "every day".into());
        Ok(format!("{name} starts by itself at {start} ({days})"))
    }

    /// H in the picker: program `name`'s hosts mode moves on (one ->
    /// alternate -> random -> by_daypart), saved in config.toml (a preset is copied
    /// into a new `[[program]]`). It applies from the next start.
    pub fn cycle_hosts(&mut self, name: &str) -> Result<String, String> {
        let p = self
            .programs
            .find(name)
            .cloned()
            .ok_or_else(|| format!("no program called {name}"))?;
        let to = program::next_hosts(p.hosts(), !p.dayparts().is_empty());
        let path = self
            .config_path
            .clone()
            .ok_or_else(|| "no config.toml".to_string())?;
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let preset = p.builtin.then(|| p.preset.clone()).flatten();
        let new =
            program::set_hosts(&text, name, preset.as_deref(), to).map_err(|e| format!("{e:#}"))?;
        crate::config::write_file(&path, new.as_bytes()).map_err(|e| format!("{e:#}"))?;
        self.programs = program::Catalog::load(&path);
        let host = p.cfg.part.host.as_deref();
        Ok(format!(
            "{name}: hosts = {to} ({}); from its next start",
            self.cast.hosts_text(to, host)
        ))
    }

    /// The meeting a user key acts on (see [`DayFile::meeting_for`]).
    pub fn meeting_for(&self, near: Option<&str>, utc: DateTime<Utc>) -> Option<&program::Block> {
        self.day.as_ref()?.meeting_for(near, utc)
    }
}

/// What an `H` swap did (see [`Desk::swap_speaker`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Swap {
    pub from: Option<String>,
    pub to: String,
    pub cohost: Option<String>,
    /// The slot has a script: the writer writes it again as `to`.
    pub regenerate: bool,
    /// Hand-off neighbours with a script that names the old speaker.
    pub neighbours: Vec<String>,
    /// Hand-off sources whose link was dropped: the swap gave both
    /// ends the same speaker (a hand-off goes to the other host).
    pub unlinked: Vec<String>,
}

/// The next slot that may still air: the first open one whose deadline
/// has not passed.
pub fn next_up(desk: &Desk, utc: DateTime<Utc>) -> Option<&Slot> {
    desk.slots()
        .iter()
        .filter(|s| !s.state.closed() && s.deadline() >= utc && s.anchor.is_none())
        .min_by_key(|s| s.at)
}

/// The program clock is on unless `RADIO_SLOTS=0` (the old free
/// schedule, an escape hatch).
pub fn enabled_by_env() -> bool {
    std::env::var("RADIO_SLOTS")
        .map(|v| v != "0")
        .unwrap_or(true)
}

/// At most `n` characters.
pub fn cut(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

#[cfg(test)]
pub(crate) mod tests;
