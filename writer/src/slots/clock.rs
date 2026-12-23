//! The program clock: config.toml `[schedule]` (slots v1 `$defs/clock_config`), its defaults
//! (the same clock as contracts/fixtures/config/schedule.toml), its hash, and the expansion of
//! one local date into clock slots.

use super::day::{DayFile, Slot};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Datelike, NaiveDate, NaiveTime, Offset, TimeZone, Utc, Weekday};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

pub const WEEKDAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

/// One `[[schedule.clock]]` entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClockEntry {
    /// "MM" (hourly) or "HH:MM" (daily).
    pub at: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routine: Option<String>,
    #[serde(default = "soft")]
    pub hardness: String,
    #[serde(default = "fifteen")]
    pub window_minutes: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<Vec<String>>,
}

fn soft() -> String {
    "soft".into()
}
fn fifteen() -> u32 {
    15
}
fn yes() -> bool {
    true
}
fn hours_default() -> String {
    "09:00-18:00".into()
}
fn days_default() -> Vec<String> {
    WEEKDAYS[..5].iter().map(|d| d.to_string()).collect()
}
fn lead_default() -> u32 {
    45
}
fn gap_default() -> u32 {
    10
}
fn cap_default() -> u32 {
    3
}

/// The `[schedule]` table with every default applied.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Schedule {
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default = "hours_default")]
    pub hours: String,
    #[serde(default = "days_default")]
    pub days: Vec<String>,
    #[serde(default = "lead_default")]
    pub lead_minutes: u32,
    #[serde(default = "gap_default")]
    pub news_min_gap_minutes: u32,
    #[serde(default = "cap_default")]
    pub news_max_per_hour: u32,
    #[serde(default = "default_clock")]
    pub clock: Vec<ClockEntry>,
}

fn entry(
    at: &str,
    kind: &str,
    routine: Option<&str>,
    window: u32,
    label: Option<&str>,
) -> ClockEntry {
    ClockEntry {
        at: at.into(),
        kind: kind.into(),
        routine: routine.map(String::from),
        hardness: soft(),
        window_minutes: window,
        policy: match (kind, routine) {
            ("news", _) => Some("if_news".into()),
            (_, Some("weather")) => Some("if_due".into()),
            _ => None,
        },
        label: label.map(String::from),
        days: None,
    }
}

/// The built-in clock: :00 station id + time, :15 news, :30 repo & CI weather, :45 news, and
/// 17:30 the end-of-day retro (contracts/fixtures/config/schedule.toml).
pub fn default_clock() -> Vec<ClockEntry> {
    vec![
        entry(
            "00",
            "routine",
            Some("time_check"),
            10,
            Some("station id + time"),
        ),
        entry("15", "news", None, 15, None),
        entry(
            "30",
            "routine",
            Some("weather"),
            15,
            Some("repo & CI weather"),
        ),
        entry("45", "news", None, 15, None),
        entry("17:30", "retro", None, 30, Some("end of day")),
    ]
}

impl Default for Schedule {
    fn default() -> Self {
        Schedule {
            enabled: true,
            hours: hours_default(),
            days: days_default(),
            lead_minutes: lead_default(),
            news_min_gap_minutes: gap_default(),
            news_max_per_hour: cap_default(),
            clock: default_clock(),
        }
    }
}

/// When a clock entry fires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum At {
    Hourly(u32),
    Daily(u32, u32),
}

impl ClockEntry {
    pub fn when(&self) -> Result<At> {
        let num = |s: &str| s.parse::<u32>().ok().filter(|_| s.len() == 2);
        match self.at.split_once(':') {
            None => match num(&self.at) {
                Some(m) if m < 60 => Ok(At::Hourly(m)),
                _ => bail!("clock at {:?}: want \"MM\" or \"HH:MM\"", self.at),
            },
            Some((h, m)) => match (num(h), num(m)) {
                (Some(h), Some(m)) if h < 24 && m < 60 => Ok(At::Daily(h, m)),
                _ => bail!("clock at {:?}: want \"MM\" or \"HH:MM\"", self.at),
            },
        }
    }

    /// The entry's policy, defaults applied: if_news for news, always otherwise.
    pub fn policy(&self) -> String {
        self.policy
            .clone()
            .unwrap_or_else(|| default_policy(&self.kind))
    }
}

pub fn default_policy(kind: &str) -> String {
    match kind {
        "news" | "breaking" => "if_news".into(),
        _ => "always".into(),
    }
}

/// "09:00-18:00" -> minutes of the day (540, 1080).
fn hours_range(s: &str) -> Result<(u32, u32)> {
    let p = |t: &str| -> Option<u32> {
        let (h, m) = t.split_once(':')?;
        let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
        (h <= 24 && m < 60 && h * 60 + m <= 24 * 60).then_some(h * 60 + m)
    };
    match s.split_once('-').and_then(|(a, b)| Some((p(a)?, p(b)?))) {
        Some((a, b)) if a < b => Ok((a, b)),
        _ => bail!("schedule.hours {s:?}: want \"HH:MM-HH:MM\" (start before end)"),
    }
}

pub fn day_name(w: Weekday) -> &'static str {
    WEEKDAYS[w.num_days_from_monday() as usize]
}

impl Schedule {
    /// Check the values the schema bounds (ranges, enums, the `at` and `hours` forms).
    pub fn validate(&self) -> Result<()> {
        hours_range(&self.hours)?;
        for d in &self.days {
            if !WEEKDAYS.contains(&d.as_str()) {
                bail!("schedule.days: unknown day {d:?} (mon..sun)");
            }
        }
        if !(10..=180).contains(&self.lead_minutes) {
            bail!(
                "schedule.lead_minutes {}: want 10 to 180",
                self.lead_minutes
            );
        }
        if self.news_min_gap_minutes > 120 {
            bail!("schedule.news_min_gap_minutes: want 0 to 120");
        }
        if !(1..=30).contains(&self.news_max_per_hour) {
            bail!("schedule.news_max_per_hour: want 1 to 30");
        }
        for (n, e) in self.clock.iter().enumerate() {
            let n = n + 1;
            e.when().with_context(|| format!("schedule.clock #{n}"))?;
            if !["routine", "news", "breaking", "retro"].contains(&e.kind.as_str()) {
                bail!(
                    "schedule.clock #{n}: kind {:?} (routine, news, breaking, retro)",
                    e.kind
                );
            }
            match (&e.kind[..], &e.routine) {
                ("routine", None) => bail!("schedule.clock #{n}: kind routine needs a routine"),
                ("routine", Some(r))
                    if ![
                        "intro",
                        "closing",
                        "station_id",
                        "weather",
                        "time_check",
                        "reminder",
                    ]
                    .contains(&r.as_str()) =>
                {
                    bail!("schedule.clock #{n}: unknown routine {r:?}")
                }
                ("routine", _) => {}
                (_, Some(_)) => bail!("schedule.clock #{n}: routine only goes with kind routine"),
                _ => {}
            }
            if !["soft", "hard"].contains(&e.hardness.as_str()) {
                bail!(
                    "schedule.clock #{n}: hardness {:?} (soft, hard)",
                    e.hardness
                );
            }
            if e.window_minutes > 120 {
                bail!("schedule.clock #{n}: window_minutes want 0 to 120");
            }
            if let Some(p) = &e.policy
                && !["always", "if_news", "if_due"].contains(&p.as_str())
            {
                bail!("schedule.clock #{n}: policy {p:?} (always, if_news, if_due)");
            }
            for d in e.days.iter().flatten() {
                if !WEEKDAYS.contains(&d.as_str()) {
                    bail!("schedule.clock #{n}: unknown day {d:?}");
                }
            }
        }
        Ok(())
    }

    /// The `[schedule]` table of a parsed config.toml (absent = the default clock).
    pub fn from_doc(doc: &toml::Table) -> Result<Schedule> {
        let s = match doc.get("schedule") {
            None => Schedule::default(),
            Some(v) => v.clone().try_into::<Schedule>().map_err(|e| {
                anyhow::anyhow!("[schedule]: {}", crate::util::one_line(e.message()))
            })?,
        };
        s.validate()?;
        Ok(s)
    }

    /// `$RADIO_HOME/config.toml` [schedule]; a missing file = the default clock.
    pub fn load(home: &Path) -> Result<Schedule> {
        let p = crate::cfgfile::path(home);
        match std::fs::read_to_string(&p) {
            Ok(t) => {
                let doc: toml::Table = t
                    .parse()
                    .with_context(|| format!("{} does not parse", p.display()))?;
                Schedule::from_doc(&doc).with_context(|| p.display().to_string())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Schedule::default()),
            Err(e) => Err(e).with_context(|| format!("read {}", p.display())),
        }
    }

    /// [`Schedule::load`] for the planner: a config.toml that does not parse or validate never
    /// stops planning. One line on stderr (once per process), then the last good clock of
    /// this process, else the default clock.
    pub fn load_or_last_good(home: &Path) -> Schedule {
        static LAST: std::sync::Mutex<Option<Schedule>> = std::sync::Mutex::new(None);
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        match Schedule::load(home) {
            Ok(s) => {
                *last = Some(s.clone());
                s
            }
            Err(e) => {
                let (s, what) = match last.as_ref() {
                    Some(s) => (s.clone(), "the last good [schedule]"),
                    None => (Schedule::default(), "the default [schedule]"),
                };
                crate::util::warn_once(&format!(
                    "plan: {}; using {what} until it is fixed",
                    crate::util::one_line(&format!("{e:#}"))
                ));
                s
            }
        }
    }

    /// The day file's `clock_hash`: 12 hex of sha256 over the table with defaults applied.
    pub fn hash(&self) -> String {
        let j = serde_json::to_string(self).unwrap_or_default();
        let h = Sha256::digest(j.as_bytes());
        h.iter().take(6).map(|b| format!("{b:02x}")).collect()
    }

    /// The clock slots of one local date, sorted (empty on a day off or when disabled).
    pub fn expand<Tz: TimeZone>(&self, date: NaiveDate, tz: &Tz) -> Vec<Slot> {
        if !self.enabled {
            return vec![];
        }
        let Ok((h0, h1)) = hours_range(&self.hours) else {
            return vec![];
        };
        let wd = day_name(date.weekday());
        // (minute of the day) -> entry; daily entries replace hourly ones at the same time.
        let mut by_min: std::collections::BTreeMap<u32, &ClockEntry> = Default::default();
        for e in &self.clock {
            let days = e.days.as_ref().unwrap_or(&self.days);
            if !days.iter().any(|d| d == wd) {
                continue;
            }
            if let Ok(At::Hourly(m)) = e.when() {
                for h in 0..24 {
                    let t = h * 60 + m;
                    if t >= h0 && t < h1 {
                        by_min.entry(t).or_insert(e);
                    }
                }
            }
        }
        for e in &self.clock {
            let days = e.days.as_ref().unwrap_or(&self.days);
            if !days.iter().any(|d| d == wd) {
                continue;
            }
            if let Ok(At::Daily(h, m)) = e.when() {
                by_min.insert(h * 60 + m, e);
            }
        }
        let mut out = vec![];
        for (t, e) in by_min {
            let Some(time) = NaiveTime::from_hms_opt(t / 60, t % 60, 0) else {
                continue;
            };
            let Some(at) = tz.from_local_datetime(&date.and_time(time)).earliest() else {
                continue; // a time skipped by a DST change
            };
            let at = at.with_timezone(&Utc);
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
            let mut s = Slot::new(id, at, &e.kind, "clock");
            s.routine = e.routine.clone();
            s.hardness = e.hardness.clone();
            s.window_minutes = Some(e.window_minutes);
            s.policy = Some(e.policy());
            s.label = e.label.clone();
            out.push(s);
        }
        out
    }

    /// A new day file for `date`: the clock slots, rev 0 (the first write makes it 1).
    pub fn new_day<Tz: TimeZone>(&self, date: NaiveDate, tz: &Tz) -> DayFile {
        let noon = date.and_hms_opt(12, 0, 0).expect("noon");
        let off = tz
            .from_local_datetime(&noon)
            .earliest()
            .map(|d| d.offset().fix().to_string());
        DayFile {
            v: 1,
            date: date.format("%Y-%m-%d").to_string(),
            tz: off,
            rev: 0,
            clock_hash: Some(self.hash()),
            program: None,
            blocks: vec![],
            slots: self.expand(date, tz),
            extra: Default::default(),
        }
    }

    /// README "Expansion": when the day file was made from another clock, add the future clock
    /// slots that are new, remove future clock slots that left the template and are still
    /// empty, and skip (`superseded`) future ones that had work. Past slots never change.
    /// Returns whether anything changed.
    pub fn reexpand<Tz: TimeZone>(&self, day: &mut DayFile, tz: &Tz, now: DateTime<Utc>) -> bool {
        let hash = self.hash();
        if day.clock_hash.as_deref() == Some(hash.as_str()) {
            return false;
        }
        let Ok(date) = NaiveDate::parse_from_str(&day.date, "%Y-%m-%d") else {
            return false;
        };
        let fresh = self.expand(date, tz);
        let ids: std::collections::BTreeSet<&str> = fresh.iter().map(|s| s.id.as_str()).collect();
        day.slots.retain(|s| {
            !(s.origin == "clock"
                && !ids.contains(s.id.as_str())
                && s.at_utc().is_some_and(|a| a > now)
                && s.state == "empty"
                && !s.locked)
        });
        for s in day.slots.iter_mut() {
            if s.origin == "clock"
                && !ids.contains(s.id.as_str())
                && s.at_utc().is_some_and(|a| a > now)
                && !s.locked
                && !matches!(s.state.as_str(), "aired" | "skipped" | "missed")
            {
                s.state = "skipped".into();
                s.reason = Some("superseded".into());
                s.note = Some("the program clock changed".into());
            }
        }
        for f in fresh {
            if f.at_utc().is_some_and(|a| a > now) && !day.slots.iter().any(|s| s.id == f.id) {
                day.slots.push(f);
            }
        }
        day.clock_hash = Some(hash);
        day.sort();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn cet() -> FixedOffset {
        FixedOffset::east_opt(3600).unwrap()
    }

    #[test]
    fn default_equals_the_contract_fixture() {
        let t = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../contracts/fixtures/config/schedule.toml"),
        )
        .unwrap();
        let doc: toml::Table = t.parse().unwrap();
        assert_eq!(Schedule::from_doc(&doc).unwrap(), Schedule::default());
        assert_eq!(
            Schedule::from_doc(&toml::Table::new()).unwrap(),
            Schedule::default()
        );
    }

    #[test]
    fn a_weekday_has_36_slots_and_saturday_none() {
        let s = Schedule::default();
        let fri = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        let v = s.expand(fri, &cet());
        assert_eq!(v.len(), 36);
        assert_eq!(v[0].id, "20261218-0900-routine-time_check");
        assert_eq!(v[0].at, "2026-12-18T08:00:00Z");
        assert!(v.iter().any(|x| x.id == "20261218-1730-retro"));
        assert!(!v.iter().any(|x| x.id == "20261218-1730-routine-weather"));
        assert_eq!(v.last().unwrap().id, "20261218-1745-news");
        let sat = NaiveDate::from_ymd_opt(2026, 12, 19).unwrap();
        assert!(s.expand(sat, &cet()).is_empty());
        // Stable: the same input gives the same slots.
        assert_eq!(v, s.expand(fri, &cet()));
    }

    #[test]
    fn bad_tables_are_errors() {
        for bad in [
            "[schedule]\nhours = \"18:00-09:00\"",
            "[schedule]\nfoo = 1",
            "[[schedule.clock]]\nat = \"7\"\nkind = \"news\"",
            "[[schedule.clock]]\nat = \"15\"\nkind = \"news\"\nroutine = \"weather\"",
            "[[schedule.clock]]\nat = \"15\"\nkind = \"routine\"",
            "[schedule]\nlead_minutes = 5",
        ] {
            let doc: toml::Table = bad.parse().unwrap();
            assert!(Schedule::from_doc(&doc).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_changed_clock_touches_only_future_slots() {
        let s = Schedule::default();
        let fri = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        let mut day = s.new_day(fri, &cet());
        let now = DateTime::parse_from_rfc3339("2026-12-18T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        // 15:30 weather had work; 16:30 weather is empty; 10:30 is past.
        let i = day.slot_index("20261218-1530-routine-weather").unwrap();
        day.slots[i].state = "voicing".into();
        day.slots[i].script_id = Some("slot-x".into());
        let mut s2 = s.clone();
        s2.clock.retain(|e| e.at != "30");
        s2.clock.push(entry("50", "news", None, 5, None));
        assert!(s2.reexpand(&mut day, &cet(), now));
        assert!(day.slot("20261218-1030-routine-weather").is_some());
        assert!(day.slot("20261218-1630-routine-weather").is_none());
        let w = day.slot("20261218-1530-routine-weather").unwrap();
        assert_eq!(
            (w.state.as_str(), w.reason.as_deref()),
            ("skipped", Some("superseded"))
        );
        assert!(day.slot("20261218-1450-news").is_some());
        assert!(day.slot("20261218-1050-news").is_none());
        assert!(!s2.reexpand(&mut day, &cet(), now));
    }
}
