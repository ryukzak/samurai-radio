//! The program clock: config.toml [schedule] (`$defs/clock_config`), its
//! defaults (contracts/fixtures/config/schedule.toml) and the expansion of
//! one local day into clock slots. The writer expands the same way, so
//! both make the same ids.

use std::path::Path;

use chrono::{Datelike, Local, NaiveDate, NaiveTime, Utc, Weekday};
use serde::{Deserialize, Serialize};

use super::{DayFile, Hardness, Origin, Policy, Slot};

/// One `[[schedule.clock]]` entry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClockEntry {
    /// "MM" (hourly) or "HH:MM" (daily).
    pub at: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardness: Option<Hardness>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_minutes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<Policy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<Vec<String>>,
}

/// The [schedule] table, defaults filled in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ClockConfig {
    pub enabled: bool,
    pub hours: String,
    pub days: Vec<String>,
    pub lead_minutes: u32,
    pub news_min_gap_minutes: u32,
    pub news_max_per_hour: u32,
    pub clock: Vec<ClockEntry>,
}

fn entry(
    at: &str,
    kind: &str,
    routine: Option<&str>,
    policy: Option<Policy>,
    window: u32,
    label: Option<&str>,
) -> ClockEntry {
    ClockEntry {
        at: at.into(),
        kind: kind.into(),
        routine: routine.map(str::to_string),
        hardness: None,
        window_minutes: Some(window),
        policy,
        label: label.map(str::to_string),
        days: None,
    }
}

impl Default for ClockConfig {
    /// The built-in clock (contracts/fixtures/config/schedule.toml).
    fn default() -> Self {
        Self {
            enabled: true,
            hours: "09:00-18:00".into(),
            days: ["mon", "tue", "wed", "thu", "fri"]
                .map(String::from)
                .to_vec(),
            lead_minutes: 45,
            news_min_gap_minutes: 10,
            news_max_per_hour: 3,
            clock: vec![
                entry(
                    "00",
                    "routine",
                    Some("time_check"),
                    None,
                    10,
                    Some("station id + time"),
                ),
                entry("15", "news", None, Some(Policy::IfNews), 15, None),
                entry(
                    "30",
                    "routine",
                    Some("weather"),
                    Some(Policy::IfDue),
                    15,
                    Some("repo & CI weather"),
                ),
                entry("45", "news", None, Some(Policy::IfNews), 15, None),
                entry("17:30", "retro", None, None, 30, Some("end of day")),
            ],
        }
    }
}

fn weekday_name(d: Weekday) -> &'static str {
    match d {
        Weekday::Mon => "mon",
        Weekday::Tue => "tue",
        Weekday::Wed => "wed",
        Weekday::Thu => "thu",
        Weekday::Fri => "fri",
        Weekday::Sat => "sat",
        Weekday::Sun => "sun",
    }
}

/// "09:00-18:00" -> (540, 1080) minutes of the day.
pub fn parse_hours(text: &str) -> Option<(u32, u32)> {
    let (a, b) = text.split_once('-')?;
    let m = |t: &str| -> Option<u32> {
        let (h, m) = t.trim().split_once(':')?;
        let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
        (h <= 24 && m < 60).then_some(h * 60 + m)
    };
    Some((m(a)?, m(b)?))
}

impl ClockConfig {
    /// The [schedule] table of config.toml; the default clock when the
    /// file or the table is missing, or the table does not parse (the
    /// validator reports that).
    pub fn load(path: &Path) -> Self {
        crate::config::read_track(path, "schedule")
            .ok()
            .filter(|t| !t.is_empty())
            .and_then(|t| Self::from_table(&t).ok())
            .unwrap_or_default()
    }

    pub fn from_table(t: &toml::Table) -> anyhow::Result<Self> {
        let mut c: ClockConfig = toml::Value::Table(t.clone()).try_into()?;
        if !t.contains_key("clock") {
            c.clock = Self::default().clock;
        }
        Ok(c)
    }

    /// A stable hash of the effective clock (FNV-1a 32 of its JSON), for
    /// the day file's `clock_hash`.
    pub fn hash(&self) -> String {
        let text = serde_json::to_string(self).unwrap_or_default();
        let mut h: u32 = 0x811c_9dc5;
        for b in text.bytes() {
            h ^= u32::from(b);
            h = h.wrapping_mul(0x0100_0193);
        }
        format!("{h:08x}")
    }

    /// The clock slots of one local date (sorted), in a new day file.
    pub fn expand(&self, date: NaiveDate) -> DayFile {
        let tz = date
            .and_hms_opt(12, 0, 0)
            .and_then(|t| t.and_local_timezone(Local).earliest())
            .map(|t| t.format("%:z").to_string());
        let mut slots = vec![];
        let today = weekday_name(date.weekday());
        let on = |days: &Option<Vec<String>>| {
            days.as_ref()
                .unwrap_or(&self.days)
                .iter()
                .any(|d| d == today)
        };
        let station_day = self.days.iter().any(|d| d == today);
        if self.enabled && station_day {
            let (from, to) = parse_hours(&self.hours).unwrap_or((9 * 60, 18 * 60));
            // Daily entries first: they replace an hourly one at that time.
            let mut daily: Vec<(u32, &ClockEntry)> = vec![];
            for e in &self.clock {
                if let Some((h, m)) = e.at.split_once(':')
                    && let (Ok(h), Ok(m)) = (h.parse::<u32>(), m.parse::<u32>())
                    && on(&e.days)
                {
                    daily.push((h * 60 + m, e));
                }
            }
            for e in &self.clock {
                if e.at.contains(':') || !on(&e.days) {
                    continue;
                }
                let Ok(minute) = e.at.parse::<u32>() else {
                    continue;
                };
                let mut h = from / 60;
                while h * 60 + minute < to {
                    let t = h * 60 + minute;
                    if t >= from && !daily.iter().any(|(d, _)| *d == t) {
                        slots.extend(slot_of(e, date, t));
                    }
                    h += 1;
                }
            }
            for (t, e) in daily {
                slots.extend(slot_of(e, date, t));
            }
        }
        let mut day = DayFile {
            v: 1,
            date: date.format("%Y-%m-%d").to_string(),
            tz,
            rev: 0,
            clock_hash: Some(self.hash()),
            program: None,
            blocks: vec![],
            slots,
            extra: Default::default(),
        };
        day.sort();
        day
    }
}

/// The clock slot of entry `e` at minute-of-day `t` (None: no such local
/// time, a DST gap).
fn slot_of(e: &ClockEntry, date: NaiveDate, t: u32) -> Option<Slot> {
    let time = NaiveTime::from_hms_opt(t / 60, t % 60, 0)?;
    let at = date
        .and_time(time)
        .and_local_timezone(Local)
        .earliest()?
        .with_timezone(&Utc);
    let mut id = format!(
        "{}-{:02}{:02}-{}",
        date.format("%Y%m%d"),
        t / 60,
        t % 60,
        e.kind
    );
    if let Some(r) = &e.routine {
        id.push('-');
        id.push_str(r);
    }
    let mut s = Slot::new(
        id,
        at,
        &e.kind,
        e.hardness.unwrap_or(Hardness::Soft),
        Origin::Clock,
    );
    s.routine = e.routine.clone();
    s.window_minutes = Some(e.window_minutes.unwrap_or(super::DEFAULT_WINDOW));
    s.policy = Some(e.policy.unwrap_or(if e.kind == "news" {
        Policy::IfNews
    } else {
        Policy::Always
    }));
    s.label = e.label.clone();
    Some(s)
}
