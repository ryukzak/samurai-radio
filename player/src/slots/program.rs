//! Programs (docs/rundown-design.md Part A): a named plan for a stretch of
//! the day. The four built-in presets (`program/presets.toml`, the same
//! as contracts/fixtures/config/programs.toml) and the user's `[[program]]`
//! tables of config.toml make the [`Catalog`]; one program is on air at a
//! time (the day file's `program`). Starting one expands it into clock
//! slots and quiet blocks ([`Program::expand`], P6.1 to P6.5) the way the
//! writer does, so both make the same ids. Meeting blocks come from the
//! writer's calendar reader; the player moves them upcoming → active →
//! done and applies the user's end now / extend / cancel.
//!
//! This module reads config.toml only in [`Catalog::load`]; everything
//! else works on values.

use std::path::Path;

use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveTime, TimeDelta, Timelike, Utc, Weekday};
use serde::{Deserialize, Serialize};

use super::{
    DayFile, Extra, Hardness, Origin, Policy, Reason, Slot, SlotState, clean_key, utc_secs,
};

/// The built-in presets (contracts/fixtures/config/programs.toml).
pub const PRESETS_TOML: &str = include_str!("program/presets.toml");

/// Preset ids, in the order of `presets.toml`.
pub const PRESET_IDS: [&str; 4] = ["focus-2h", "half-day-4h", "long-6h", "workday"];

// ---------------------------------------------------------------------
// The day file's parts.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartedBy {
    Auto,
    User,
}

/// The air mode a program sets (`[player] air_mode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModeName {
    Manual,
    Auto,
}

/// A resolved daypart (UTC), for the header.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DayPart {
    pub name: String,
    #[serde(with = "utc_secs")]
    pub from: DateTime<Utc>,
    #[serde(with = "utc_secs")]
    pub to: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// one | alternate (cast; only under a by_daypart program).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hosts: Option<String>,
    #[serde(flatten, default, skip_serializing_if = "Extra::is_empty")]
    pub extra: Extra,
}

/// The day file's `program`: the one on air.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DayProgram {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    #[serde(with = "utc_secs")]
    pub started_at: DateTime<Utc>,
    #[serde(with = "utc_secs")]
    pub ends_at: DateTime<Utc>,
    #[serde(
        default,
        with = "utc_secs::opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub stopped_at: Option<DateTime<Utc>>,
    pub started_by: StartedBy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<ModeName>,
    pub hash: String,
    #[serde(default)]
    pub dayparts: Vec<DayPart>,
    /// The resolved hosts mode (cast): one | alternate | by_daypart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hosts: Option<String>,
    /// The resolved program host (speaker id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// The user's news grid for the rest of this run (the PROGRAM form's News;
    /// minutes, 0: none), over every part's own. The writer plans by it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub news_every: Option<u32>,
    /// The user's host for the rest of this run (the PROGRAM form's Host): hosts
    /// one with this speaker. The writer plans by it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_override: Option<String>,
    #[serde(flatten, default, skip_serializing_if = "Extra::is_empty")]
    pub extra: Extra,
}

impl DayProgram {
    /// On air at `utc`: started, not stopped, not over.
    pub fn on_air(&self, utc: DateTime<Utc>) -> bool {
        self.stopped_at.is_none() && self.started_at <= utc && utc < self.ends_at
    }

    /// Started for later (the PROGRAM form's Starts): not on air yet.
    pub fn pending(&self, utc: DateTime<Utc>) -> bool {
        self.stopped_at.is_none() && utc < self.started_at
    }

    /// On air, or coming later today: a start replaces it, x stops it.
    pub fn live(&self, utc: DateTime<Utc>) -> bool {
        self.on_air(utc) || self.pending(utc)
    }

    /// The daypart at `utc`, if any.
    pub fn daypart_at(&self, utc: DateTime<Utc>) -> Option<&DayPart> {
        self.dayparts.iter().find(|d| d.from <= utc && utc < d.to)
    }

    /// Who announces at `utc` (cast): the mode (one | alternate) and the
    /// host, from the resolved `hosts` (None: the file has none, an older
    /// day file). With by_daypart: the daypart's, else the program's one.
    /// The user's `host_override` comes first: one host, theirs (or
    /// `random`: the writer's random draw).
    pub fn hosts_at(&self, utc: DateTime<Utc>) -> Option<(&str, Option<&str>)> {
        match self.host_override.as_deref() {
            Some(RANDOM) => return Some((RANDOM, self.host.as_deref())),
            Some(h) => return Some(("one", Some(h))),
            None => {}
        }
        let hosts = self.hosts.as_deref()?;
        if hosts == "by_daypart" {
            return Some(match self.daypart_at(utc).filter(|d| d.host.is_some()) {
                Some(d) => (d.hosts.as_deref().unwrap_or("one"), d.host.as_deref()),
                None => ("one", self.host.as_deref()),
            });
        }
        Some((hosts, self.host.as_deref()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    Meeting,
    Quiet,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockAction {
    Silence,
    MusicOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockState {
    Upcoming,
    Active,
    Done,
    Cancelled,
}

impl BlockState {
    pub fn word(self) -> &'static str {
        match self {
            BlockState::Upcoming => "upcoming",
            BlockState::Active => "active",
            BlockState::Done => "done",
            BlockState::Cancelled => "cancelled",
        }
    }
}

/// A span of the rundown that is not a jingle: a meeting (planned
/// silence) or a quiet block (music only).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: BlockKind,
    #[serde(with = "utc_secs")]
    pub starts_at: DateTime<Utc>,
    #[serde(with = "utc_secs")]
    pub ends_at: DateTime<Utc>,
    pub action: BlockAction,
    pub state: BlockState,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_hidden: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_uid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daypart: Option<String>,
    #[serde(
        default,
        with = "utc_secs::opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub updated_at: Option<DateTime<Utc>>,
    #[serde(flatten, default, skip_serializing_if = "Extra::is_empty")]
    pub extra: Extra,
}

impl Block {
    /// What the row says: the meeting's title ("a meeting" when hidden),
    /// the quiet block's label.
    pub fn name(&self) -> String {
        match self.kind {
            BlockKind::Meeting => self.title.clone().unwrap_or_else(|| "a meeting".into()),
            BlockKind::Quiet => self.label.clone().unwrap_or_else(|| "quiet".into()),
        }
    }

    pub fn live(&self) -> bool {
        self.state != BlockState::Cancelled
    }

    /// A meeting block of planned silence (not cancelled).
    pub fn silence(&self) -> bool {
        self.kind == BlockKind::Meeting && self.action == BlockAction::Silence && self.live()
    }

    /// `starts_at <= utc < ends_at`.
    pub fn covers(&self, utc: DateTime<Utc>) -> bool {
        self.starts_at <= utc && utc < self.ends_at
    }
}

/// The meeting_before / meeting_after routines.
pub fn meeting_routine(s: &Slot) -> bool {
    matches!(
        s.routine.as_deref(),
        Some("meeting_before" | "meeting_after")
    )
}

// ---------------------------------------------------------------------
// Config: [[program]] tables.

/// The settings a daypart may override (all optional; [`Part::filled`]
/// puts the defaults in).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Part {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub news_every: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub news_at: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub news_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_of_hour: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weather_every: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weather_at: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tease_at: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub talk_cap_min_per_hour: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_news: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

macro_rules! over {
    ($a:expr, $b:expr, $($f:ident),*) => {
        Part { $($f: $a.$f.clone().or_else(|| $b.$f.clone()),)* }
    };
}

impl Part {
    /// These settings over `base` (lists replace).
    pub fn over(&self, base: &Part) -> Part {
        over!(
            self,
            base,
            news_every,
            news_at,
            news_style,
            top_of_hour,
            weather_every,
            weather_at,
            tease_at,
            talk_cap_min_per_hour,
            merge_news,
            host
        )
    }

    /// The defaults (P3) where nothing is set.
    pub fn filled(&self) -> Part {
        self.over(&Part {
            news_every: Some(30),
            news_at: None,
            news_style: Some("brief".into()),
            top_of_hour: Some(true),
            weather_every: Some(0),
            weather_at: None,
            tease_at: None,
            talk_cap_min_per_hour: Some(DEFAULT_TALK_CAP),
            merge_news: Some(true),
            host: None,
        })
    }

    /// The news minutes of every hour: `news_at`, else `news_every` (30 =
    /// :15 :45; 60 = :30; 15 = :15 :30 :45; 0 = none).
    pub fn news_minutes(&self) -> Vec<u32> {
        if let Some(at) = &self.news_at {
            let mut m: Vec<u32> = at.iter().filter_map(|m| m.parse().ok()).collect();
            m.sort();
            return m;
        }
        match self.news_every.unwrap_or(30) {
            0 => vec![],
            15 => vec![15, 30, 45],
            60 => vec![30],
            _ => vec![15, 45],
        }
    }

    /// The talk cap in seconds per clock hour.
    pub fn talk_cap_seconds(&self) -> f64 {
        self.talk_cap_min_per_hour.unwrap_or(DEFAULT_TALK_CAP) * 60.
    }

    /// ":15 :45", ":30", "–" (the picker and the rule lines).
    pub fn news_text(&self) -> String {
        let m = self.news_minutes();
        if m.is_empty() {
            "–".into()
        } else {
            m.iter()
                .map(|m| format!(":{m:02}"))
                .collect::<Vec<_>>()
                .join(" ")
        }
    }
}

/// Talk cap default, minutes per hour.
pub const DEFAULT_TALK_CAP: f64 = 4.;

/// A quiet span: `{from, to, label}`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SpanCfg {
    pub from: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// `[[program.daypart]]`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DaypartCfg {
    pub name: String,
    pub from: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retro_at: Option<String>,
    /// one | alternate inside this daypart (cast; with hosts = by_daypart).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hosts: Option<String>,
    #[serde(flatten)]
    pub part: Part,
}

/// One `[[program]]` table (every key but `name` optional).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProgramCfg {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<ModeName>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_on: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_off: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_with: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_with_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_end: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meetings: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meeting_before_minutes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meeting_after: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meeting_fade_seconds: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meeting_join_gap_minutes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hosts: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet: Option<Vec<SpanCfg>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daypart: Option<Vec<DaypartCfg>>,
    #[serde(flatten)]
    pub part: Part,
}

macro_rules! under {
    ($a:expr, $b:expr, $($f:ident),*) => {
        $( if $a.$f.is_none() { $a.$f = $b.$f.clone(); } )*
    };
}

impl ProgramCfg {
    /// This table over `base` (a preset): keys here win, lists replace.
    pub fn over(&self, base: &ProgramCfg) -> ProgramCfg {
        let mut p = self.clone();
        under!(
            p,
            base,
            start,
            days,
            mode,
            sign_on,
            sign_off,
            end_with,
            end_with_at,
            after_end,
            meetings,
            meeting_before_minutes,
            meeting_after,
            meeting_fade_seconds,
            meeting_join_gap_minutes,
            hosts,
            quiet,
            daypart
        );
        // Exactly one of length and end: the user's choice wins whole.
        if p.length.is_none() && p.end.is_none() {
            p.length = base.length.clone();
            p.end = base.end.clone();
        }
        p.part = self.part.over(&base.part);
        p
    }
}

/// A program as the picker lists it and the station runs it: its table
/// with the preset underneath.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub cfg: ProgramCfg,
    /// The preset id it is (built in) or copies.
    pub preset: Option<String>,
    /// One of the four built-in presets.
    pub builtin: bool,
}

/// What starting a program makes.
#[derive(Clone, Debug, PartialEq)]
pub struct Expansion {
    pub program: DayProgram,
    pub slots: Vec<Slot>,
    pub blocks: Vec<Block>,
}

/// "+1:30" / "-0:15" / "09:00": parsed.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Spec {
    After(i64),
    Before(i64),
    Wall(u32, u32),
}

fn spec(text: &str) -> Option<Spec> {
    let t = text.trim();
    let hm = |s: &str| -> Option<(u32, u32)> {
        let (h, m) = s.split_once(':')?;
        Some((h.parse().ok()?, m.parse().ok()?))
    };
    if let Some(r) = t.strip_prefix('+') {
        let (h, m) = hm(r)?;
        Some(Spec::After(i64::from(h * 60 + m)))
    } else if let Some(r) = t.strip_prefix('-') {
        let (h, m) = hm(r)?;
        Some(Spec::Before(i64::from(h * 60 + m)))
    } else {
        let (h, m) = hm(t)?;
        (h < 24 && m < 60).then_some(Spec::Wall(h, m))
    }
}

/// "4h30m" -> 270 minutes.
pub fn parse_length(text: &str) -> Option<i64> {
    let (h, rest) = text.split_once('h')?;
    let h: i64 = h.parse().ok()?;
    let m: i64 = match rest.strip_suffix('m') {
        Some(m) => m.parse().ok()?,
        None if rest.is_empty() => 0,
        None => return None,
    };
    Some(h * 60 + m)
}

/// Local wall time `h:m` on `date`, in UTC (None in a DST gap).
pub fn local_time(date: NaiveDate, h: u32, m: u32) -> Option<DateTime<Utc>> {
    date.and_time(NaiveTime::from_hms_opt(h, m, 0)?)
        .and_local_timezone(Local)
        .earliest()
        .map(|t| t.with_timezone(&Utc))
}

/// Down to the whole minute.
pub fn floor_minute(t: DateTime<Utc>) -> DateTime<Utc> {
    t - TimeDelta::seconds(i64::from(t.second()))
        - TimeDelta::nanoseconds(i64::from(t.nanosecond()))
}

/// The start of `t`'s local clock hour.
pub fn hour_start(t: DateTime<Utc>) -> DateTime<Utc> {
    let l = t.with_timezone(&Local);
    local_time(l.date_naive(), l.hour(), 0).unwrap_or(t)
}

fn weekday(d: Weekday) -> &'static str {
    ["mon", "tue", "wed", "thu", "fri", "sat", "sun"][d.num_days_from_monday() as usize]
}

/// "HH:MM" local.
pub fn hm(t: DateTime<Utc>) -> String {
    t.with_timezone(&Local).format("%H:%M").to_string()
}

/// A stable hash (FNV-1a 32) as 8 hex digits.
pub fn fnv(text: &str) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for b in text.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    format!("{h:08x}")
}

impl Program {
    pub fn name(&self) -> &str {
        &self.cfg.name
    }

    pub fn auto(&self) -> bool {
        self.cfg.auto.unwrap_or(false)
    }

    /// "now" or "HH:MM".
    pub fn start(&self) -> &str {
        self.cfg.start.as_deref().unwrap_or("now")
    }

    /// Who announces (cast): one | alternate | by_daypart (default one).
    pub fn hosts(&self) -> &str {
        self.cfg.hosts.as_deref().unwrap_or("one")
    }

    pub fn meetings(&self) -> &str {
        self.cfg.meetings.as_deref().unwrap_or("silence")
    }

    pub fn meeting_before_minutes(&self) -> u32 {
        self.cfg.meeting_before_minutes.unwrap_or(5)
    }

    pub fn meeting_fade_seconds(&self) -> u32 {
        self.cfg.meeting_fade_seconds.unwrap_or(6)
    }

    /// Meetings closer than this share one silence (P6.6 step 5).
    pub fn meeting_join_gap_minutes(&self) -> u32 {
        self.cfg.meeting_join_gap_minutes.unwrap_or(10)
    }

    pub fn after_end(&self) -> &str {
        self.cfg.after_end.as_deref().unwrap_or("music")
    }

    pub fn end_with(&self) -> &str {
        self.cfg.end_with.as_deref().unwrap_or("none")
    }

    /// The program's own settings, defaults filled in.
    pub fn base(&self) -> Part {
        self.cfg.part.filled()
    }

    /// The settings of daypart `name` (the program's when None or
    /// unknown).
    pub fn part(&self, daypart: Option<&str>) -> Part {
        let base = self.base();
        daypart
            .and_then(|n| self.dayparts().iter().find(|d| d.name == n))
            .map(|d| d.part.over(&base))
            .unwrap_or(base)
    }

    pub fn dayparts(&self) -> &[DaypartCfg] {
        self.cfg.daypart.as_deref().unwrap_or(&[])
    }

    /// May run on this local date's weekday.
    pub fn runs_on(&self, date: NaiveDate) -> bool {
        self.cfg
            .days
            .as_ref()
            .is_none_or(|d| d.iter().any(|d| d == weekday(date.weekday())))
    }

    /// "2h", "4h30m" or "09:00–18:00".
    pub fn span_text(&self) -> String {
        match (&self.cfg.length, &self.cfg.end) {
            (Some(l), _) => l.clone(),
            (None, Some(e)) if self.start() != "now" => format!("{}–{e}", self.start()),
            (None, Some(e)) => format!("until {e}"),
            _ => "2h".into(),
        }
    }

    /// When it ends if it starts at `started`: `length` after it, or the
    /// next `end` wall time after it.
    pub fn ends(&self, started: DateTime<Utc>) -> DateTime<Utc> {
        if let Some(l) = self.cfg.length.as_deref().and_then(parse_length) {
            return started + TimeDelta::minutes(l);
        }
        if let Some(Spec::Wall(h, m)) = self.cfg.end.as_deref().and_then(spec) {
            let date = started.with_timezone(&Local).date_naive();
            if let Some(t) = local_time(date, h, m) {
                return if t > started {
                    t
                } else {
                    t + TimeDelta::days(1)
                };
            }
        }
        started + TimeDelta::hours(2)
    }

    /// Its scheduled span today (`start` HH:MM), for auto start.
    pub fn span_on(&self, date: NaiveDate) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
        let Some(Spec::Wall(h, m)) = spec(self.start()) else {
            return None;
        };
        let s = local_time(date, h, m)?;
        Some((s, self.ends(s)))
    }

    /// A time spec inside the span `[started, ends]`.
    fn at(&self, text: &str, started: DateTime<Utc>, ends: DateTime<Utc>) -> Option<DateTime<Utc>> {
        match spec(text)? {
            Spec::After(m) => Some(started + TimeDelta::minutes(m)),
            Spec::Before(m) => Some(ends - TimeDelta::minutes(m)),
            Spec::Wall(h, m) => {
                let date = started.with_timezone(&Local).date_naive();
                let t = local_time(date, h, m)?;
                Some(if t < started && t + TimeDelta::days(1) <= ends {
                    t + TimeDelta::days(1)
                } else {
                    t
                })
            }
        }
    }

    /// The hash of the resolved settings and the start (P6.1 step 4).
    pub fn hash(&self, started: DateTime<Utc>) -> String {
        let text = serde_json::to_string(&self.cfg).unwrap_or_default();
        fnv(&format!("{text}|{}", utc_secs::text(&started)))
    }

    /// The resolved dayparts, clipped to the span, in time order.
    pub fn resolved_dayparts(&self, started: DateTime<Utc>, ends: DateTime<Utc>) -> Vec<DayPart> {
        let mut out = vec![];
        for d in self.dayparts() {
            let (Some(from), Some(mut to)) = (
                self.at(&d.from, started, ends),
                self.at(&d.to, started, ends),
            ) else {
                continue;
            };
            if to <= from {
                to += TimeDelta::days(1);
            }
            let (from, to) = (from.max(started), to.min(ends));
            if from < to {
                out.push(DayPart {
                    name: d.name.clone(),
                    from,
                    to,
                    quiet: d.quiet.filter(|q| *q),
                    host: d.part.host.clone(),
                    hosts: d.hosts.clone().filter(|_| self.hosts() == "by_daypart"),
                    extra: Extra::new(),
                });
            }
        }
        out.sort_by_key(|d| d.from);
        out
    }

    /// Expands the program started at `started` (P6.3 to P6.5): its day
    /// program, its clock slots (every date of the span) and its quiet
    /// blocks, with the slots a quiet block holds already skipped.
    pub fn expand(&self, started: DateTime<Utc>, by: StartedBy) -> Expansion {
        let started = floor_minute(started);
        let ends = self.ends(started);
        let dayparts = self.resolved_dayparts(started, ends);
        // The stretches of the span: dayparts, and the program's own
        // settings in between.
        let mut parts: Vec<(DateTime<Utc>, DateTime<Utc>, Option<String>)> = vec![];
        let mut t = started;
        for d in &dayparts {
            if d.from > t {
                parts.push((t, d.from, None));
            }
            parts.push((d.from, d.to, Some(d.name.clone())));
            t = d.to;
        }
        if t < ends {
            parts.push((t, ends, None));
        }
        let name = self.name().to_string();
        let mut slots: Vec<Slot> = vec![];
        let mut push =
            |at: DateTime<Utc>, what: What, daypart: Option<&String>, label: Option<String>| {
                let mut s = what.slot(at);
                s.program = Some(name.clone());
                s.daypart = daypart.cloned();
                if label.is_some() {
                    s.label = label;
                }
                if !slots.iter().any(|x| x.id == s.id) {
                    slots.push(s);
                }
            };
        if self.cfg.sign_on.unwrap_or(true) {
            let dp = parts.first().and_then(|p| p.2.as_ref());
            push(started, What::SignOn, dp, None);
        }
        for (a, b, dp) in &parts {
            let p = self.part(dp.as_deref());
            if p.top_of_hour.unwrap_or(true) {
                let mut h = hour_start(*a);
                if h < *a {
                    h += TimeDelta::hours(1);
                }
                while h < *b {
                    if h != started && h != ends {
                        push(h, What::StationId, dp.as_ref(), None);
                    }
                    h += TimeDelta::hours(1);
                }
            }
            let minutes = p.news_minutes();
            if !minutes.is_empty() {
                let mut h = hour_start(*a);
                while h < *b {
                    for m in &minutes {
                        let t = h + TimeDelta::minutes(i64::from(*m));
                        if *a <= t && t < *b {
                            push(t, What::News, dp.as_ref(), None);
                        }
                    }
                    h += TimeDelta::hours(1);
                }
            }
            if let Some(list) = &p.weather_at {
                for w in list {
                    if let Some(t) = self.at(w, started, ends)
                        && *a <= t
                        && t < *b
                    {
                        push(t, What::Weather, dp.as_ref(), None);
                    }
                }
            } else if let Some(n) = p.weather_every.filter(|n| *n > 0) {
                let mut t = *a + TimeDelta::minutes(5);
                while t < *b {
                    push(t, What::Weather, dp.as_ref(), None);
                    t += TimeDelta::hours(i64::from(n));
                }
            }
            for w in p.tease_at.iter().flatten() {
                if let Some(t) = self.at(w, started, ends)
                    && *a <= t
                    && t < *b
                {
                    push(t, What::Tease, dp.as_ref(), None);
                }
            }
        }
        let part_at = |t: DateTime<Utc>| -> Option<&String> {
            parts
                .iter()
                .find(|(a, b, _)| *a <= t && t < *b)
                .or(parts.last())
                .and_then(|p| p.2.as_ref())
        };
        if self.end_with() != "none" {
            let at = self
                .dayparts()
                .iter()
                .find_map(|d| d.retro_at.as_deref())
                .or(self.cfg.end_with_at.as_deref())
                .unwrap_or("-0:30");
            if let Some(t) = self.at(at, started, ends)
                && started <= t
                && t < ends
            {
                let friday = t.with_timezone(&Local).weekday() == Weekday::Fri;
                let label = if self.end_with() == "week_retro_fri" && friday {
                    "end of week"
                } else {
                    "end of day"
                };
                push(t, What::Retro, part_at(t), Some(label.into()));
            }
        }
        if self.cfg.sign_off.unwrap_or(true) {
            let dp = parts.last().and_then(|p| p.2.as_ref());
            push(ends, What::SignOff, dp, None);
        }
        // Quiet blocks: the `quiet` spans and the quiet dayparts.
        let mut blocks = vec![];
        for q in self.cfg.quiet.iter().flatten() {
            let (Some(from), Some(mut to)) = (
                self.at(&q.from, started, ends),
                self.at(&q.to, started, ends),
            ) else {
                continue;
            };
            if to <= from {
                to += TimeDelta::days(1);
            }
            let label = q.label.clone().unwrap_or_else(|| "quiet".into());
            blocks.extend(quiet_block(from.max(started), to.min(ends), &label, None));
        }
        for d in dayparts.iter().filter(|d| d.quiet == Some(true)) {
            blocks.extend(quiet_block(d.from, d.to, &d.name, Some(&d.name)));
        }
        blocks.sort_by(|a, b| a.starts_at.cmp(&b.starts_at).then(a.id.cmp(&b.id)));
        blocks.dedup_by(|a, b| a.id == b.id);
        for s in slots.iter_mut() {
            if let Some(b) = blocks.iter().find(|b| holds(b, s)) {
                s.state = SlotState::Skipped;
                s.reason = Some(Reason::Quiet);
                s.block_id = Some(b.id.clone());
            }
        }
        slots.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.id.cmp(&b.id)));
        Expansion {
            program: DayProgram {
                name: self.name().to_string(),
                preset: self.preset.clone(),
                started_at: started,
                ends_at: ends,
                stopped_at: None,
                started_by: by,
                mode: self.cfg.mode,
                hash: self.hash(started),
                dayparts,
                hosts: Some(self.hosts().to_string()),
                host: self.cfg.part.host.clone(),
                news_every: None,
                host_override: None,
                extra: Extra::new(),
            },
            slots,
            blocks,
        }
    }
}

/// A soft clock slot a block holds: its window ends inside the block
/// (`starts_at < at + window <= ends_at`). Hard slots wait instead.
pub fn holds(b: &Block, s: &Slot) -> bool {
    let end = s.at + s.window();
    b.live() && s.hardness == Hardness::Soft && b.starts_at < end && end <= b.ends_at
}

fn quiet_block(
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    label: &str,
    daypart: Option<&str>,
) -> Option<Block> {
    (from < to).then(|| Block {
        id: format!(
            "{}-quiet-{}",
            from.with_timezone(&Local).format("%Y%m%d-%H%M"),
            clean_key(&label.to_lowercase())
        ),
        kind: BlockKind::Quiet,
        starts_at: from,
        ends_at: to,
        action: BlockAction::MusicOnly,
        state: BlockState::Upcoming,
        locked: false,
        title: None,
        title_hidden: None,
        label: Some(super::cut(label, 40)),
        event_uid: None,
        daypart: daypart.map(str::to_string),
        updated_at: None,
        extra: Extra::new(),
    })
}

/// The kinds of clock slot a program makes (P6.3).
#[derive(Clone, Copy)]
enum What {
    SignOn,
    StationId,
    News,
    Weather,
    Tease,
    Retro,
    SignOff,
}

impl What {
    fn slot(self, at: DateTime<Utc>) -> Slot {
        let (kind, routine, window, policy, label) = match self {
            What::SignOn => (
                "routine",
                Some("sign_on"),
                10,
                Policy::Always,
                Some("sign-on"),
            ),
            What::StationId => (
                "routine",
                Some("time_check"),
                10,
                Policy::Always,
                Some("station id + time"),
            ),
            What::News => ("news", None, 15, Policy::IfNews, None),
            What::Weather => (
                "routine",
                Some("weather"),
                15,
                Policy::IfDue,
                Some("repo & CI weather"),
            ),
            What::Tease => (
                "routine",
                Some("tease"),
                10,
                Policy::IfNews,
                Some("what's on later"),
            ),
            What::Retro => ("retro", None, 30, Policy::Always, None),
            What::SignOff => (
                "routine",
                Some("sign_off"),
                5,
                Policy::Always,
                Some("sign-off"),
            ),
        };
        let mut id = format!("{}-{kind}", at.with_timezone(&Local).format("%Y%m%d-%H%M"));
        if let Some(r) = routine {
            id.push('-');
            id.push_str(r);
        }
        let mut s = Slot::new(id, at, kind, Hardness::Soft, Origin::Clock);
        s.routine = routine.map(str::to_string);
        s.window_minutes = Some(window);
        s.policy = Some(policy);
        s.label = label.map(str::to_string);
        s
    }
}

// ---------------------------------------------------------------------
// The catalog.

/// The programs the picker offers: the presets, then the user's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalog {
    pub presets: Vec<Program>,
    pub user: Vec<Program>,
    /// Why the user's tables could not be read, if they could not.
    pub error: Option<String>,
}

#[derive(Deserialize)]
struct Tables {
    #[serde(default)]
    program: Vec<ProgramCfg>,
}

impl Catalog {
    /// The four presets only.
    pub fn builtin() -> Self {
        let t: Tables = toml::from_str(PRESETS_TOML).expect("presets.toml parses");
        let presets = t
            .program
            .into_iter()
            .zip(PRESET_IDS)
            .map(|(cfg, id)| Program {
                cfg,
                preset: Some(id.to_string()),
                builtin: true,
            })
            .collect();
        Self {
            presets,
            user: vec![],
            error: None,
        }
    }

    /// The presets and the `[[program]]` tables of `config.toml` text.
    pub fn from_text(text: &str) -> Self {
        let mut c = Self::builtin();
        match toml::from_str::<Tables>(text) {
            Ok(t) => {
                for cfg in t.program {
                    let base = cfg
                        .preset
                        .as_deref()
                        .and_then(|id| c.preset(id))
                        .map(|p| p.cfg.clone());
                    let cfg = match &base {
                        Some(b) => {
                            let mut m = cfg.over(b);
                            m.preset = cfg.preset.clone();
                            m
                        }
                        None => cfg,
                    };
                    c.user.push(Program {
                        preset: cfg.preset.clone(),
                        cfg,
                        builtin: false,
                    });
                }
            }
            Err(e) => c.error = Some(format!("[[program]]: {e}")),
        }
        c
    }

    /// From `config.toml` (presets only when it is missing).
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::from_text(&text),
            Err(_) => Self::builtin(),
        }
    }

    pub fn preset(&self, id: &str) -> Option<&Program> {
        self.presets
            .iter()
            .find(|p| p.preset.as_deref() == Some(id))
    }

    /// Every program, presets first.
    pub fn all(&self) -> Vec<&Program> {
        self.presets.iter().chain(self.user.iter()).collect()
    }

    /// By name: the user's first (they may shadow a preset's name).
    pub fn find(&self, name: &str) -> Option<&Program> {
        self.user
            .iter()
            .chain(self.presets.iter())
            .find(|p| p.name() == name)
    }

    /// The `auto = true` program due to start at `utc` (on its day,
    /// inside its span), if any.
    pub fn auto_due(&self, utc: DateTime<Utc>) -> Option<&Program> {
        let date = utc.with_timezone(&Local).date_naive();
        self.user.iter().find(|p| {
            p.auto() && p.runs_on(date) && p.span_on(date).is_some_and(|(s, e)| s <= utc && utc < e)
        })
    }
}

// ---------------------------------------------------------------------
// The day file: start, stop, the user's meeting edits.

/// The program on air at `utc`, if any.
pub fn on_air(day: &DayFile, utc: DateTime<Utc>) -> Option<&DayProgram> {
    day.program.as_ref().filter(|p| p.on_air(utc))
}

impl DayFile {
    pub fn block(&self, id: &str) -> Option<&Block> {
        self.blocks.iter().find(|b| b.id == id)
    }

    pub fn block_mut(&mut self, id: &str) -> Option<&mut Block> {
        self.blocks.iter_mut().find(|b| b.id == id)
    }

    pub fn sort_blocks(&mut self) {
        self.blocks
            .sort_by(|a, b| a.starts_at.cmp(&b.starts_at).then_with(|| a.id.cmp(&b.id)));
    }

    /// Starts the expansion's program (P6.2): a program on air (or one
    /// started for later) is stopped first (a switch); the [schedule]
    /// clock's future slots inside the
    /// span go (empty) or are superseded; the program's slots of this
    /// date join (an open slot with the same id becomes the program's);
    /// its quiet blocks are added.
    pub fn start_program(&mut self, exp: &Expansion, clock: &DayFile, utc: DateTime<Utc>) {
        if self.program.as_ref().is_some_and(|p| p.live(utc)) {
            self.stop_program(clock, utc);
        }
        let p = &exp.program;
        let date = self.date.clone();
        let of_today = |s: &Slot| s.at.with_timezone(&Local).format("%Y-%m-%d").to_string() == date;
        let new: Vec<&Slot> = exp.slots.iter().filter(|s| of_today(s)).collect();
        let ids: Vec<&str> = new.iter().map(|s| s.id.as_str()).collect();
        self.slots.retain_mut(|s| {
            let ours = s.origin == Origin::Clock
                && s.program.is_none()
                && s.at >= utc
                && s.at >= p.started_at
                && s.at < p.ends_at
                && !ids.contains(&s.id.as_str());
            if !ours || s.state.closed() {
                return true;
            }
            if matches!(s.state, SlotState::Empty | SlotState::Planned) {
                return false;
            }
            s.state = SlotState::Skipped;
            s.reason = Some(Reason::Superseded);
            s.note = Some(format!("{} started", p.name));
            s.updated_at = Some(utc);
            true
        });
        for n in new {
            match self.slots.iter_mut().find(|s| s.id == n.id) {
                Some(s) if s.state.closed() && s.reason != Some(Reason::Superseded) => {}
                Some(s) => {
                    s.program = n.program.clone();
                    s.daypart = n.daypart.clone();
                    s.window_minutes = n.window_minutes;
                    s.policy = n.policy;
                    s.label = n.label.clone();
                    if s.state.closed() || n.state == SlotState::Skipped {
                        s.state = n.state;
                        s.reason = n.reason;
                        s.note = None;
                    }
                    s.block_id = n.block_id.clone();
                    s.updated_at = Some(utc);
                }
                None => {
                    let mut s = n.clone();
                    s.updated_at = Some(utc);
                    self.slots.push(s);
                }
            }
        }
        for b in &exp.blocks {
            if self.block(&b.id).is_none() {
                self.blocks.push(b.clone());
            }
        }
        self.program = Some(p.clone());
        self.reconcile_program(utc);
        self.sort_blocks();
        self.sort();
    }

    /// After a switch (P6.2): the old program's slots that stay (aired,
    /// skipped, or ready for the user to air) are no longer the day's
    /// program's, so `program` is cleared and a daypart the new program
    /// lacks too. An open old slot at the minute and kind of a new one
    /// is superseded by it.
    fn reconcile_program(&mut self, utc: DateTime<Utc>) {
        let Some(p) = self.program.as_ref() else {
            return;
        };
        let name = p.name.clone();
        let parts: Vec<String> = p.dayparts.iter().map(|d| d.name.clone()).collect();
        let new: Vec<(DateTime<Utc>, String, Option<String>)> = self
            .slots
            .iter()
            .filter(|s| s.program.as_deref() == Some(name.as_str()))
            .map(|s| (floor_minute(s.at), s.kind.clone(), s.routine.clone()))
            .collect();
        for s in self.slots.iter_mut() {
            let Some(old) = s.program.clone().filter(|n| *n != name) else {
                continue;
            };
            let twin = new
                .iter()
                .any(|(at, k, r)| *at == floor_minute(s.at) && *k == s.kind && *r == s.routine);
            if twin && !s.state.closed() {
                s.state = SlotState::Skipped;
                s.reason = Some(Reason::Superseded);
                s.note = Some(format!("{name} started"));
            }
            if s.note.is_none() {
                s.note = Some(format!("from {old}"));
            }
            s.program = None;
            if s.daypart.as_ref().is_some_and(|d| !parts.contains(d)) {
                s.daypart = None;
            }
            s.updated_at = Some(utc);
        }
        for b in self.blocks.iter_mut() {
            if b.daypart.as_ref().is_some_and(|d| !parts.contains(d)) {
                b.daypart = None;
                b.updated_at = Some(utc);
            }
        }
    }

    /// Stops the program on air (P6.2): `stopped_at`; its future clock
    /// slots go (empty) or are superseded; future meeting blocks are
    /// cancelled with their welcome backs; a future meeting_before turns
    /// back into a plain calendar reminder; quiet blocks end; the
    /// [schedule] clock (`clock`) fills the rest of the day again. One
    /// started for later stops at its start (as the writer's `program
    /// stop`): it never airs.
    pub fn stop_program(&mut self, clock: &DayFile, utc: DateTime<Utc>) -> bool {
        let Some(p) = self.program.as_mut().filter(|p| p.live(utc)) else {
            return false;
        };
        p.stopped_at = Some(utc.max(p.started_at));
        let name = p.name.clone();
        self.slots.retain_mut(|s| {
            // Future slots, and open ones not written yet (an empty
            // sign-on of this very minute must not air after a stop).
            let ours = s.origin == Origin::Clock
                && s.program.as_deref() == Some(name.as_str())
                && !s.state.closed()
                && (s.at > utc || matches!(s.state, SlotState::Empty | SlotState::Planned));
            if !ours {
                return true;
            }
            if matches!(s.state, SlotState::Empty | SlotState::Planned) {
                return false;
            }
            s.state = SlotState::Skipped;
            s.reason = Some(Reason::Superseded);
            s.note = Some(format!("{name} stopped"));
            s.updated_at = Some(utc);
            true
        });
        let mut cancelled = vec![];
        for b in self.blocks.iter_mut() {
            let future = b.starts_at > utc && b.state == BlockState::Upcoming;
            let quiet_now = b.kind == BlockKind::Quiet && b.live() && b.ends_at > utc;
            if future || quiet_now {
                b.state = BlockState::Cancelled;
                b.updated_at = Some(utc);
                cancelled.push(b.id.clone());
            }
        }
        for s in self.slots.iter_mut() {
            let Some(b) = s.block_id.clone() else {
                continue;
            };
            if !cancelled.contains(&b) || s.state.closed() {
                if cancelled.contains(&b) && s.reason.is_some_and(|r| r == Reason::Quiet) {
                    s.block_id = None;
                }
                continue;
            }
            match s.routine.as_deref() {
                Some("meeting_before") => {
                    s.routine = Some("reminder".into());
                    s.block_id = None;
                }
                Some("meeting_after") => {
                    s.state = SlotState::Skipped;
                    s.reason = Some(Reason::Superseded);
                }
                _ => {}
            }
            s.updated_at = Some(utc);
        }
        for c in &clock.slots {
            if c.at > utc && self.get(&c.id).is_none() {
                self.slots.push(c.clone());
            }
        }
        self.sort();
        true
    }

    /// E: the meeting ends now (`locked`); its welcome back airs now.
    pub fn end_meeting(&mut self, id: &str, utc: DateTime<Utc>) -> bool {
        let Some(b) = self.block_mut(id).filter(|b| b.silence()) else {
            return false;
        };
        if b.ends_at <= utc {
            return false;
        }
        b.ends_at = utc.max(b.starts_at);
        b.locked = true;
        b.updated_at = Some(utc);
        let end = b.ends_at;
        self.move_welcome(id, end, utc);
        self.sort_blocks();
        true
    }

    /// `>`: the meeting runs `minutes` longer (`locked`); the welcome back
    /// moves with it.
    pub fn extend_meeting(&mut self, id: &str, minutes: i64, utc: DateTime<Utc>) -> bool {
        let Some(b) = self.block_mut(id).filter(|b| b.silence()) else {
            return false;
        };
        if b.state == BlockState::Done {
            return false;
        }
        b.ends_at = b.ends_at.max(utc) + TimeDelta::minutes(minutes);
        b.locked = true;
        b.updated_at = Some(utc);
        let end = b.ends_at;
        self.move_welcome(id, end, utc);
        true
    }

    /// C: the silence is cancelled (`locked`): the music plays on, the
    /// slots it held go back to their rules, the welcome back is skipped.
    pub fn cancel_silence(&mut self, id: &str, utc: DateTime<Utc>) -> bool {
        let Some(b) = self.block_mut(id).filter(|b| b.silence()) else {
            return false;
        };
        if b.state == BlockState::Done {
            return false;
        }
        b.state = BlockState::Cancelled;
        b.locked = true;
        b.updated_at = Some(utc);
        for s in self.slots.iter_mut() {
            if s.block_id.as_deref() != Some(id) || s.state == SlotState::Aired {
                continue;
            }
            if s.routine.as_deref() == Some("meeting_after") {
                if !s.state.closed() {
                    s.state = SlotState::Skipped;
                    s.reason = Some(Reason::User);
                    s.note = Some("the silence was cancelled".into());
                    s.updated_at = Some(utc);
                }
            } else if s.reason == Some(Reason::Meeting) && s.deadline() > utc {
                s.state = if s.segment_id.is_some() {
                    SlotState::Ready
                } else {
                    SlotState::Empty
                };
                s.reason = None;
                s.note = None;
                s.updated_at = Some(utc);
            } else if s.state == SlotState::Ready
                && s.note.as_deref().is_some_and(|n| n.starts_with("held:"))
            {
                s.note = None;
                s.updated_at = Some(utc);
            }
        }
        true
    }

    fn move_welcome(&mut self, block: &str, end: DateTime<Utc>, utc: DateTime<Utc>) {
        for s in self.slots.iter_mut() {
            if s.block_id.as_deref() == Some(block)
                && s.routine.as_deref() == Some("meeting_after")
                && !s.state.closed()
            {
                s.at = end;
                s.updated_at = Some(utc);
            }
        }
        self.sort();
    }

    /// The meeting a user key acts on: the one holding (or announced by)
    /// slot `near`, else the one on now, else the next one.
    pub fn meeting_for(&self, near: Option<&str>, utc: DateTime<Utc>) -> Option<&Block> {
        let live = |b: &&Block| b.silence() && b.state != BlockState::Done;
        if let Some(s) = near.and_then(|id| self.get(id)) {
            let by_id = s.block_id.as_deref().and_then(|id| self.block(id));
            let by_time = self.blocks.iter().filter(live).find(|b| b.covers(s.at));
            if let Some(b) = by_id.filter(|b| live(b)).or(by_time) {
                return Some(b);
            }
        }
        if let Some(b) = self.blocks.iter().filter(live).find(|b| b.covers(utc)) {
            return Some(b);
        }
        self.blocks.iter().filter(live).find(|b| b.ends_at > utc)
    }
}

/// config.toml text with `auto = true` on program `name` only (P8.3 S).
/// `preset`: it is a built-in preset; a `[[program]]` copying it is added
/// when no table has that name.
pub fn set_auto(text: &str, name: &str, preset: Option<&str>) -> anyhow::Result<String> {
    use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, value};
    let mut doc: DocumentMut = text.parse()?;
    if doc.get("program").is_none() {
        doc.insert("program", Item::ArrayOfTables(ArrayOfTables::new()));
    }
    let arr = doc["program"]
        .as_array_of_tables_mut()
        .ok_or_else(|| anyhow::anyhow!("program is not a [[program]] array"))?;
    let mut found = false;
    for t in arr.iter_mut() {
        if t.get("name").and_then(|v| v.as_str()) == Some(name) {
            t["auto"] = value(true);
            found = true;
        } else {
            t.remove("auto");
        }
    }
    if !found {
        let id = preset.ok_or_else(|| anyhow::anyhow!("no [[program]] called {name}"))?;
        let mut t = Table::new();
        t["name"] = value(name);
        t["preset"] = value(id);
        t["auto"] = value(true);
        arr.push(t);
    }
    Ok(doc.to_string())
}

/// config.toml text with `hosts = "<hosts>"` in the `[[program]]` named
/// `name` (a preset not there yet is copied in as `{name, preset,
/// hosts}`); the rest of the file as it was (cast, docs/cast-design.md 3.2).
pub fn set_hosts(
    text: &str,
    name: &str,
    preset: Option<&str>,
    hosts: &str,
) -> anyhow::Result<String> {
    use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, value};
    let mut doc: DocumentMut = text.parse()?;
    if doc.get("program").is_none() {
        doc.insert("program", Item::ArrayOfTables(ArrayOfTables::new()));
    }
    let arr = doc["program"]
        .as_array_of_tables_mut()
        .ok_or_else(|| anyhow::anyhow!("program is not a [[program]] array"))?;
    let mut found = false;
    for t in arr.iter_mut() {
        if t.get("name").and_then(|v| v.as_str()) == Some(name) {
            t["hosts"] = value(hosts);
            found = true;
        }
    }
    if !found {
        let id = preset.ok_or_else(|| anyhow::anyhow!("no [[program]] called {name}"))?;
        let mut t = Table::new();
        t["name"] = value(name);
        t["preset"] = value(id);
        t["hosts"] = value(hosts);
        arr.push(t);
    }
    Ok(doc.to_string())
}

/// The hosts mode of the writer's random draw (a program's `hosts`, a
/// daypart's, and the day file's `host_override`): each single-voice
/// jingle's reader drawn at random, fixed for the run.
pub const RANDOM: &str = "random";

/// The hosts mode after `now` for a program (by_daypart only when it has
/// dayparts): one -> alternate -> random -> by_daypart -> one.
pub fn next_hosts(now: &str, has_dayparts: bool) -> &'static str {
    match now {
        "one" => "alternate",
        "alternate" => RANDOM,
        RANDOM if has_dayparts => "by_daypart",
        _ => "one",
    }
}

// ---------------------------------------------------------------------
// Talk (P6.4).

/// A slot's talk estimate in seconds until it is voiced (P6.4).
pub fn estimate(s: &Slot) -> f64 {
    if let Some(x) = s.seconds {
        return x;
    }
    match (s.kind.as_str(), s.routine.as_deref()) {
        ("routine", Some("time_check" | "station_id")) => 8.,
        ("routine", Some("weather")) => 20.,
        ("routine", Some("tease")) => 15.,
        ("routine", Some("sign_on")) => 30.,
        ("routine", Some("sign_off")) => 20.,
        ("routine", Some("meeting_before")) => 12.,
        ("routine", Some("meeting_after")) => 10.,
        ("retro", _) if s.label.as_deref() == Some("end of week") => 90.,
        ("retro", _) => 60.,
        ("news", _) if s.origin == Origin::Merge => 20.,
        ("news", _) => 15.,
        _ => 15.,
    }
}

/// Talk priority (P6.4): 1 is never dropped, 7 is dropped first.
pub fn priority(s: &Slot) -> u8 {
    if meeting_routine(s)
        || s.locked
        || matches!(
            s.origin,
            Origin::Merge | Origin::Breaking | Origin::User | Origin::Migrated
        )
        || s.kind == "breaking"
    {
        return 1;
    }
    match (s.kind.as_str(), s.routine.as_deref()) {
        ("routine", Some("sign_on" | "sign_off")) => 2,
        ("retro", _) => 3,
        ("news", _) => 4,
        ("routine", Some("time_check" | "station_id")) => 5,
        ("routine", Some("weather")) => 6,
        ("routine", Some("tease")) => 7,
        _ => 4,
    }
}

/// Seconds of talk aired in `utc`'s local clock hour.
pub fn aired_talk(day: &DayFile, utc: DateTime<Utc>) -> f64 {
    let h = hour_start(utc);
    let end = h + TimeDelta::hours(1);
    day.slots
        .iter()
        .filter(|s| s.state == SlotState::Aired)
        .filter(|s| s.aired_at.is_some_and(|a| h <= a && a < end))
        .map(estimate)
        .sum()
}

/// "4:00" from seconds.
pub fn mmss(seconds: f64) -> String {
    let s = seconds.max(0.).round() as i64;
    format!("{}:{:02}", s / 60, s % 60)
}

#[cfg(test)]
mod tests;
