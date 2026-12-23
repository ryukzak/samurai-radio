//! Programs (docs/rundown-design.md Part A, P3 to P6.5): the `[[program]]` tables of config.toml,
//! the four built-in presets, resolving a program (preset, then the user's keys, then the
//! defaults), its span and dayparts, and the expansion of a running program into clock slots and
//! quiet blocks for one local date.
//!
//! - [`ProgramCfg`]: one `[[program]]` table as written (every key optional but `name`).
//! - [`Program`]: resolved: every setting has a value; dayparts carry their own settings.
//! - [`Programs`]: the presets plus the user's programs (a user program with a preset's name
//!   replaces it in the list).
//! - [`Running`]: a program with its span (`started_at` .. `ends_at`, maybe `stopped_at`): the
//!   parts (dayparts clipped to the span, gaps filled with the program's own settings), the
//!   slots of a date, the quiet blocks, the day file's `program` object.
//!
//! Times: "HH:MM" local wall time, "+H:MM" after `started_at`, "-H:MM" before `ends_at`.

use super::clock::{WEEKDAYS, day_name};
use super::day::{self, Block, DayPart, DayProgram, Slot};
use anyhow::{Context, Result, bail};
use chrono::{
    DateTime, Datelike, Duration, NaiveDate, NaiveTime, TimeZone, Timelike, Utc, Weekday,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

/// The presets, as contracts/fixtures/config/programs.toml writes them out (a unit test keeps
/// the two equal). In this order: focus-2h, half-day-4h, long-6h, workday.
pub const PRESETS_TOML: &str = include_str!("presets.toml");
pub const PRESET_IDS: [&str; 4] = ["focus-2h", "half-day-4h", "long-6h", "workday"];

// ---------------------------------------------------------------- config as written

/// A `quiet` entry: `{from, to, label}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpanCfg {
    pub from: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// A `[[program.daypart]]` table as written.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DaypartCfg {
    pub name: String,
    pub from: String,
    pub to: String,
    pub quiet: Option<bool>,
    pub retro_at: Option<String>,
    pub news_every: Option<u32>,
    pub news_at: Option<Vec<String>>,
    pub news_style: Option<String>,
    pub top_of_hour: Option<bool>,
    pub weather_every: Option<u32>,
    pub weather_at: Option<Vec<String>>,
    pub tease_at: Option<Vec<String>>,
    pub talk_cap_min_per_hour: Option<f64>,
    pub merge_news: Option<bool>,
    pub host: Option<String>,
    /// Cast: one | alternate, only with the program's hosts = by_daypart.
    pub hosts: Option<String>,
}

/// One `[[program]]` table as written.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProgramCfg {
    pub name: String,
    pub preset: Option<String>,
    pub auto: Option<bool>,
    pub start: Option<String>,
    pub length: Option<String>,
    pub end: Option<String>,
    pub days: Option<Vec<String>>,
    pub mode: Option<String>,
    pub sign_on: Option<bool>,
    pub sign_off: Option<bool>,
    pub news_every: Option<u32>,
    pub news_at: Option<Vec<String>>,
    pub news_style: Option<String>,
    pub top_of_hour: Option<bool>,
    pub weather_every: Option<u32>,
    pub weather_at: Option<Vec<String>>,
    pub tease_at: Option<Vec<String>>,
    pub end_with: Option<String>,
    pub end_with_at: Option<String>,
    pub after_end: Option<String>,
    pub talk_cap_min_per_hour: Option<f64>,
    pub merge_news: Option<bool>,
    pub meetings: Option<String>,
    pub meeting_before_minutes: Option<u32>,
    pub meeting_after: Option<bool>,
    pub meeting_fade_seconds: Option<u32>,
    pub meeting_join_gap_minutes: Option<u32>,
    pub hosts: Option<String>,
    pub host: Option<String>,
    pub quiet: Option<Vec<SpanCfg>>,
    pub daypart: Option<Vec<DaypartCfg>>,
}

// ---------------------------------------------------------------- time specs

/// A parsed time spec.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Spec {
    /// "HH:MM": minute of the local day.
    Wall(u32),
    /// "+H:MM": minutes after the start.
    After(i64),
    /// "-H:MM": minutes before the end.
    Before(i64),
}

fn hhmm(s: &str) -> Option<u32> {
    let (h, m) = s.split_once(':')?;
    if h.len() != 2 || m.len() != 2 {
        return None;
    }
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

pub fn parse_spec(s: &str) -> Result<Spec> {
    let bad = || anyhow::anyhow!("time {s:?}: want \"HH:MM\", \"+H:MM\" or \"-H:MM\"");
    if let Some(rest) = s.strip_prefix('+').or_else(|| s.strip_prefix('-')) {
        let (h, m) = rest.split_once(':').ok_or_else(bad)?;
        if h.is_empty() || h.len() > 2 || m.len() != 2 {
            return Err(bad());
        }
        let (h, m): (i64, i64) = (h.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?);
        if m >= 60 {
            return Err(bad());
        }
        return Ok(if s.starts_with('+') {
            Spec::After(h * 60 + m)
        } else {
            Spec::Before(h * 60 + m)
        });
    }
    hhmm(s).map(Spec::Wall).ok_or_else(bad)
}

/// "2h", "4h30m" -> minutes.
pub fn parse_length(s: &str) -> Result<i64> {
    let bad = || anyhow::anyhow!("length {s:?}: want \"2h\" or \"4h30m\" (1h to 24h)");
    let (h, rest) = s.split_once('h').ok_or_else(bad)?;
    let h: i64 = h.parse().map_err(|_| bad())?;
    let m: i64 = if rest.is_empty() {
        0
    } else {
        let m = rest.strip_suffix('m').ok_or_else(bad)?;
        if m.len() != 2 {
            return Err(bad());
        }
        m.parse().map_err(|_| bad())?
    };
    if !(1..=24).contains(&h) || m >= 60 || (h == 24 && m > 0) {
        return Err(bad());
    }
    Ok(h * 60 + m)
}

fn local_at<Tz: TimeZone>(tz: &Tz, date: NaiveDate, min: u32) -> Option<DateTime<Utc>> {
    let t = NaiveTime::from_hms_opt(min / 60, min % 60, 0)?;
    tz.from_local_datetime(&date.and_time(t))
        .earliest()
        .map(|d| d.with_timezone(&Utc))
}

fn local_date<Tz: TimeZone>(tz: &Tz, t: DateTime<Utc>) -> NaiveDate {
    t.with_timezone(tz).date_naive()
}

/// A time spec on a span: "HH:MM" on the start's local date, or the next day when that is
/// before the start and the next day's is still inside (a program across midnight).
pub fn resolve<Tz: TimeZone>(
    spec: Spec,
    s: DateTime<Utc>,
    e: DateTime<Utc>,
    tz: &Tz,
) -> Option<DateTime<Utc>> {
    match spec {
        Spec::After(m) => Some(s + Duration::minutes(m)),
        Spec::Before(m) => Some(e - Duration::minutes(m)),
        Spec::Wall(m) => {
            let d = local_date(tz, s);
            let t = local_at(tz, d, m)?;
            if t < s
                && let Some(n) = d.succ_opt().and_then(|n| local_at(tz, n, m))
                && n <= e
            {
                return Some(n);
            }
            Some(t)
        }
    }
}

// ---------------------------------------------------------------- resolved

/// The settings that may differ per daypart, resolved.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PartSettings {
    /// Minutes of every hour with a news slot (from `news_at` or `news_every`).
    pub news_minutes: Vec<u32>,
    pub news_style: String,
    pub top_of_hour: bool,
    pub weather_every: u32,
    pub weather_at: Vec<String>,
    pub tease_at: Vec<String>,
    pub talk_cap_min_per_hour: f64,
    pub merge_news: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// Cast: the daypart's hosts mode (by_daypart programs); absent = one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hosts: Option<String>,
}

/// `news_every` -> the minutes (the :00 is the station id).
pub fn news_minutes(every: u32) -> Vec<u32> {
    match every {
        15 => vec![15, 30, 45],
        30 => vec![15, 45],
        60 => vec![30],
        _ => vec![],
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Daypart {
    pub name: String,
    pub from: String,
    pub to: String,
    pub quiet: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retro_at: Option<String>,
    pub s: PartSettings,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QuietSpan {
    pub from: String,
    pub to: String,
    pub label: Option<String>,
}

/// A program with every setting resolved (preset, the user's keys, the defaults).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Program {
    pub name: String,
    pub preset: Option<String>,
    pub auto: bool,
    /// `None` = "now".
    pub start: Option<String>,
    pub length_minutes: Option<i64>,
    pub end: Option<String>,
    pub days: Vec<String>,
    pub mode: Option<String>,
    pub sign_on: bool,
    pub sign_off: bool,
    pub end_with: String,
    pub end_with_at: String,
    pub after_end: String,
    pub meetings: String,
    pub meeting_before_minutes: u32,
    pub meeting_after: bool,
    pub meeting_fade_seconds: u32,
    pub meeting_join_gap_minutes: u32,
    pub hosts: String,
    pub quiet: Vec<QuietSpan>,
    pub base: PartSettings,
    pub dayparts: Vec<Daypart>,
}

fn check_enum(key: &str, v: &Option<String>, ok: &[&str]) -> Result<()> {
    if let Some(x) = v
        && !ok.contains(&x.as_str())
    {
        bail!("{key} = {x:?}: want one of {}", ok.join(", "));
    }
    Ok(())
}

fn check_range<T: PartialOrd + std::fmt::Display + Copy>(
    key: &str,
    v: Option<T>,
    lo: T,
    hi: T,
) -> Result<()> {
    if let Some(x) = v
        && (x < lo || x > hi)
    {
        bail!("{key} = {x}: out of range ({lo} to {hi})");
    }
    Ok(())
}

fn check_specs(key: &str, v: &Option<Vec<String>>) -> Result<()> {
    for s in v.iter().flatten() {
        parse_spec(s).with_context(|| key.to_string())?;
    }
    Ok(())
}

fn check_news_at(v: &Option<Vec<String>>) -> Result<()> {
    for m in v.iter().flatten() {
        if m.len() != 2 || m.parse::<u32>().map_or(true, |x| x >= 60) {
            bail!("news_at {m:?}: want minutes \"MM\" (00 to 59)");
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn check_part(
    news_every: Option<u32>,
    news_at: &Option<Vec<String>>,
    news_style: &Option<String>,
    weather_every: Option<u32>,
    weather_at: &Option<Vec<String>>,
    tease_at: &Option<Vec<String>>,
    cap: Option<f64>,
    host: &Option<String>,
) -> Result<()> {
    if let Some(n) = news_every
        && ![0, 15, 30, 60].contains(&n)
    {
        bail!("news_every = {n}: want 0, 15, 30 or 60");
    }
    check_news_at(news_at)?;
    check_enum("news_style", news_style, &["brief", "roundup"])?;
    check_range("weather_every", weather_every, 0, 12)?;
    check_specs("weather_at", weather_at)?;
    check_specs("tease_at", tease_at)?;
    check_range("talk_cap_min_per_hour", cap, 1.0, 10.0)?;
    if host.as_ref().is_some_and(|h| h.chars().count() > 40) {
        bail!("host: at most 40 characters");
    }
    Ok(())
}

impl ProgramCfg {
    /// The schema's bounds for one table as written.
    pub fn validate(&self) -> Result<()> {
        let n = self.name.chars().count();
        if n == 0 || n > 40 {
            bail!("name {:?}: want 1 to 40 characters", self.name);
        }
        check_enum("preset", &self.preset, &PRESET_IDS)?;
        if let Some(s) = &self.start
            && s != "now"
            && hhmm(s).is_none()
        {
            bail!("start = {s:?}: want \"now\" or \"HH:MM\"");
        }
        if self.length.is_some() && self.end.is_some() {
            bail!("length and end: give one of them, not both");
        }
        if let Some(l) = &self.length {
            parse_length(l)?;
        }
        if let Some(e) = &self.end
            && hhmm(e).is_none()
        {
            bail!("end = {e:?}: want \"HH:MM\"");
        }
        for d in self.days.iter().flatten() {
            if !WEEKDAYS.contains(&d.as_str()) {
                bail!("days: unknown day {d:?} (mon..sun)");
            }
        }
        check_enum("mode", &self.mode, &["manual", "auto"])?;
        check_enum(
            "end_with",
            &self.end_with,
            &["none", "day_retro", "week_retro_fri"],
        )?;
        if let Some(s) = &self.end_with_at {
            parse_spec(s).context("end_with_at")?;
        }
        check_enum("after_end", &self.after_end, &["music", "stop"])?;
        check_enum("meetings", &self.meetings, &["silence", "remind", "ignore"])?;
        check_range("meeting_before_minutes", self.meeting_before_minutes, 0, 30)?;
        check_range("meeting_fade_seconds", self.meeting_fade_seconds, 0, 30)?;
        check_range(
            "meeting_join_gap_minutes",
            self.meeting_join_gap_minutes,
            0,
            60,
        )?;
        check_enum(
            "hosts",
            &self.hosts,
            &["one", "alternate", "by_daypart", "random"],
        )?;
        check_part(
            self.news_every,
            &self.news_at,
            &self.news_style,
            self.weather_every,
            &self.weather_at,
            &self.tease_at,
            self.talk_cap_min_per_hour,
            &self.host,
        )?;
        for q in self.quiet.iter().flatten() {
            parse_spec(&q.from).context("quiet.from")?;
            parse_spec(&q.to).context("quiet.to")?;
            if q.label.as_ref().is_some_and(|l| l.chars().count() > 40) {
                bail!("quiet.label: at most 40 characters");
            }
        }
        let mut last: Option<(u32, String)> = None;
        for d in self.daypart.iter().flatten() {
            let ctx = || format!("daypart {:?}", d.name);
            let n = d.name.chars().count();
            if n == 0 || n > 40 {
                bail!("daypart name {:?}: want 1 to 40 characters", d.name);
            }
            let (f, t) = (
                parse_spec(&d.from).with_context(ctx)?,
                parse_spec(&d.to).with_context(ctx)?,
            );
            if let Some(r) = &d.retro_at {
                parse_spec(r).with_context(ctx)?;
            }
            check_part(
                d.news_every,
                &d.news_at,
                &d.news_style,
                d.weather_every,
                &d.weather_at,
                &d.tease_at,
                d.talk_cap_min_per_hour,
                &d.host,
            )
            .with_context(ctx)?;
            check_enum("daypart hosts", &d.hosts, &["one", "alternate", "random"])
                .with_context(ctx)?;
            // Order and overlap, when both ends are wall times (the schema's check).
            if let (Spec::Wall(f), Spec::Wall(t)) = (f, t) {
                if let Some((prev_to, prev)) = &last
                    && f < *prev_to
                {
                    bail!(
                        "daypart {:?} starts before {prev:?} ends: dayparts go in time order, no overlap",
                        d.name
                    );
                }
                last = Some((if t > f { t } else { t + 24 * 60 }, d.name.clone()));
            }
        }
        Ok(())
    }

    /// The preset's table with this one's keys over it (lists replace). `length` and `end`
    /// go together: the user's one wins, so is `news_at` over a preset's `news_every` and
    /// `weather_at` over `weather_every`.
    fn over(&self, base: &ProgramCfg) -> ProgramCfg {
        macro_rules! pick {
            ($($f:ident),*) => { ProgramCfg { $($f: self.$f.clone().or(base.$f.clone()),)* ..ProgramCfg::default() } };
        }
        let mut r = pick!(
            preset,
            auto,
            start,
            length,
            end,
            days,
            mode,
            sign_on,
            sign_off,
            news_every,
            news_at,
            news_style,
            top_of_hour,
            weather_every,
            weather_at,
            tease_at,
            end_with,
            end_with_at,
            after_end,
            talk_cap_min_per_hour,
            merge_news,
            meetings,
            meeting_before_minutes,
            meeting_after,
            meeting_fade_seconds,
            meeting_join_gap_minutes,
            hosts,
            host,
            quiet,
            daypart
        );
        r.name = self.name.clone();
        r.preset = self.preset.clone();
        if self.length.is_some() || self.end.is_some() {
            r.length = self.length.clone();
            r.end = self.end.clone();
        }
        if self.news_every.is_some() && self.news_at.is_none() {
            r.news_at = None;
        }
        if self.weather_every.is_some() && self.weather_at.is_none() {
            r.weather_at = None;
        }
        r
    }

    /// Every setting resolved (the defaults of docs/rundown-design.md P3).
    fn resolve(&self) -> Result<Program> {
        self.validate()?;
        if self.length.is_none() && self.end.is_none() {
            bail!("program {:?}: give length or end", self.name);
        }
        if self.auto == Some(true) && self.start.as_deref().is_none_or(|s| s == "now") {
            bail!(
                "program {:?}: auto = true needs start = \"HH:MM\"",
                self.name
            );
        }
        let base = PartSettings {
            news_minutes: match &self.news_at {
                Some(a) => a.iter().filter_map(|m| m.parse().ok()).collect(),
                None => news_minutes(self.news_every.unwrap_or(30)),
            },
            news_style: self.news_style.clone().unwrap_or_else(|| "brief".into()),
            top_of_hour: self.top_of_hour.unwrap_or(true),
            weather_every: if self.weather_at.is_some() {
                0
            } else {
                self.weather_every.unwrap_or(0)
            },
            weather_at: self.weather_at.clone().unwrap_or_default(),
            tease_at: self.tease_at.clone().unwrap_or_default(),
            talk_cap_min_per_hour: self.talk_cap_min_per_hour.unwrap_or(4.0),
            merge_news: self.merge_news.unwrap_or(true),
            host: self.host.clone(),
            hosts: None,
        };
        let dayparts = self
            .daypart
            .iter()
            .flatten()
            .map(|d| {
                let mut s = base.clone();
                if let Some(a) = &d.news_at {
                    s.news_minutes = a.iter().filter_map(|m| m.parse().ok()).collect();
                } else if let Some(n) = d.news_every {
                    s.news_minutes = news_minutes(n);
                }
                if let Some(x) = &d.news_style {
                    s.news_style = x.clone();
                }
                if let Some(x) = d.top_of_hour {
                    s.top_of_hour = x;
                }
                if let Some(a) = &d.weather_at {
                    s.weather_at = a.clone();
                    s.weather_every = 0;
                } else if let Some(n) = d.weather_every {
                    s.weather_every = n;
                    s.weather_at = vec![];
                }
                if let Some(a) = &d.tease_at {
                    s.tease_at = a.clone();
                }
                if let Some(x) = d.talk_cap_min_per_hour {
                    s.talk_cap_min_per_hour = x;
                }
                if let Some(x) = d.merge_news {
                    s.merge_news = x;
                }
                if d.host.is_some() {
                    s.host = d.host.clone();
                }
                s.hosts = d.hosts.clone();
                Daypart {
                    name: d.name.clone(),
                    from: d.from.clone(),
                    to: d.to.clone(),
                    quiet: d.quiet.unwrap_or(false),
                    retro_at: d.retro_at.clone(),
                    s,
                }
            })
            .collect();
        Ok(Program {
            name: self.name.clone(),
            preset: self.preset.clone(),
            auto: self.auto.unwrap_or(false),
            start: self.start.clone().filter(|s| s != "now"),
            length_minutes: self.length.as_deref().map(parse_length).transpose()?,
            end: self.end.clone(),
            days: self
                .days
                .clone()
                .unwrap_or_else(|| WEEKDAYS.iter().map(|d| d.to_string()).collect()),
            mode: self.mode.clone(),
            sign_on: self.sign_on.unwrap_or(true),
            sign_off: self.sign_off.unwrap_or(true),
            end_with: self.end_with.clone().unwrap_or_else(|| "none".into()),
            end_with_at: self.end_with_at.clone().unwrap_or_else(|| "-0:30".into()),
            after_end: self.after_end.clone().unwrap_or_else(|| "music".into()),
            meetings: self.meetings.clone().unwrap_or_else(|| "silence".into()),
            meeting_before_minutes: self.meeting_before_minutes.unwrap_or(5),
            meeting_after: self.meeting_after.unwrap_or(true),
            meeting_fade_seconds: self.meeting_fade_seconds.unwrap_or(6),
            meeting_join_gap_minutes: self.meeting_join_gap_minutes.unwrap_or(10),
            hosts: self.hosts.clone().unwrap_or_else(|| "one".into()),
            quiet: self
                .quiet
                .iter()
                .flatten()
                .map(|q| QuietSpan {
                    from: q.from.clone(),
                    to: q.to.clone(),
                    label: q.label.clone(),
                })
                .collect(),
            base,
            dayparts,
        })
    }
}

/// The preset tables as written (built in).
pub fn preset_cfgs() -> Vec<(String, ProgramCfg)> {
    #[derive(Deserialize)]
    struct Doc {
        program: Vec<ProgramCfg>,
    }
    let d: Doc = toml::from_str(PRESETS_TOML).expect("built-in presets parse");
    PRESET_IDS
        .iter()
        .map(|s| s.to_string())
        .zip(d.program)
        .collect()
}

// ---------------------------------------------------------------- the list

/// Where a program comes from.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Preset,
    Config,
}

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub program: Program,
    pub origin: Origin,
    /// As written (the user's table, or the preset's).
    pub cfg: ProgramCfg,
}

/// The presets and the user's `[[program]]` tables.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Programs {
    pub list: Vec<Entry>,
}

impl Programs {
    /// From a parsed config.toml (no `[[program]]` = the presets only).
    pub fn from_doc(doc: &toml::Table) -> Result<Programs> {
        let presets = preset_cfgs();
        let mut list: Vec<Entry> = presets
            .iter()
            .map(|(id, c)| {
                let mut c = c.clone();
                c.preset = Some(id.clone());
                Ok(Entry {
                    program: c.resolve()?,
                    origin: Origin::Preset,
                    cfg: c,
                })
            })
            .collect::<Result<_>>()?;
        let user: Vec<ProgramCfg> = match doc.get("program") {
            None => vec![],
            Some(toml::Value::Array(a)) => a
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    v.clone().try_into::<ProgramCfg>().map_err(|e| {
                        anyhow::anyhow!(
                            "[[program]] #{}: {}",
                            i + 1,
                            crate::util::one_line(e.message())
                        )
                    })
                })
                .collect::<Result<_>>()?,
            Some(_) => bail!("program: want [[program]] tables"),
        };
        let mut names = std::collections::BTreeSet::new();
        let mut autos = vec![];
        for (i, u) in user.iter().enumerate() {
            let ctx = || format!("[[program]] #{} ({:?})", i + 1, u.name);
            u.validate().with_context(ctx)?;
            if !names.insert(u.name.to_lowercase()) {
                bail!("[[program]]: two programs named {:?}", u.name);
            }
            let merged = match &u.preset {
                Some(p) => {
                    let base = &presets
                        .iter()
                        .find(|(id, _)| id == p)
                        .context("unknown preset")?
                        .1;
                    u.over(base)
                }
                None => u.clone(),
            };
            let program = merged.resolve().with_context(ctx)?;
            if program.auto {
                autos.push(program.name.clone());
            }
            let e = Entry {
                program,
                origin: Origin::Config,
                cfg: u.clone(),
            };
            match list
                .iter()
                .position(|x| x.program.name.eq_ignore_ascii_case(&u.name))
            {
                Some(k) => list[k] = e,
                None => list.push(e),
            }
        }
        if autos.len() > 1 {
            bail!(
                "[[program]]: at most one auto = true program (found {})",
                autos.join(", ")
            );
        }
        Ok(Programs { list })
    }

    /// `$RADIO_HOME/config.toml`; a missing file = the presets.
    pub fn load(home: &Path) -> Result<Programs> {
        let p = crate::cfgfile::path(home);
        match std::fs::read_to_string(&p) {
            Ok(t) => {
                let doc: toml::Table = t
                    .parse()
                    .with_context(|| format!("{} does not parse", p.display()))?;
                Programs::from_doc(&doc).with_context(|| p.display().to_string())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Programs::from_doc(&toml::Table::new())
            }
            Err(e) => Err(e).with_context(|| format!("read {}", p.display())),
        }
    }

    /// By name (case-insensitive) or preset id.
    pub fn find(&self, name: &str) -> Option<&Program> {
        let n = name.trim();
        self.list
            .iter()
            .find(|e| e.program.name.eq_ignore_ascii_case(n))
            .or_else(|| {
                self.list
                    .iter()
                    .find(|e| e.origin == Origin::Preset && e.program.preset.as_deref() == Some(n))
            })
            .map(|e| &e.program)
    }

    pub fn auto(&self) -> Option<&Program> {
        self.list.iter().map(|e| &e.program).find(|p| p.auto)
    }
}

// ---------------------------------------------------------------- span

impl Program {
    pub fn runs_on(&self, d: Weekday) -> bool {
        self.days.iter().any(|x| x == day_name(d))
    }

    /// "now + 2h", "09:00-18:00 mon-fri".
    pub fn span_text(&self) -> String {
        let start = self.start.clone().unwrap_or_else(|| "now".into());
        let len = match (self.length_minutes, &self.end) {
            (Some(m), _) if m % 60 == 0 => format!(" + {}h", m / 60),
            (Some(m), _) => format!(" + {}h{:02}m", m / 60, m % 60),
            (None, Some(e)) if self.start.is_some() => format!("-{e}"),
            (None, Some(e)) => format!(" until {e}"),
            _ => String::new(),
        };
        let days = if self.days.len() == 7 {
            String::new()
        } else if self.days == WEEKDAYS[..5] {
            " mon-fri".into()
        } else {
            format!(" {}", self.days.join(","))
        };
        format!("{start}{len}{days}")
    }

    /// The end for a start: `length` after it, or `end` (the next day when it is not after
    /// the configured start, or after the start itself for "now" programs).
    fn end_for<Tz: TimeZone>(&self, s: DateTime<Utc>, tz: &Tz) -> Result<DateTime<Utc>> {
        if let Some(m) = self.length_minutes {
            return Ok(s + Duration::minutes(m));
        }
        let end = self.end.as_deref().and_then(hhmm).context("no end")?;
        let d = local_date(tz, s);
        let nominal = match self.start.as_deref().and_then(hhmm) {
            Some(st) => local_at(tz, d, st).unwrap_or(s),
            None => s,
        };
        let mut e = local_at(tz, d, end).context("end time")?;
        if e <= nominal {
            e = local_at(tz, d.succ_opt().unwrap_or(d), end).context("end time")?;
        }
        Ok(e)
    }

    /// Started by the user at `now` (or at `at`, local, today): (started_at, ends_at).
    /// A program with `start = "HH:MM"` keeps its `end` (picked late: it starts now and the
    /// past part is gone); with `length` it runs that long from the start.
    pub fn span_for_start<Tz: TimeZone>(
        &self,
        now: DateTime<Utc>,
        at: Option<NaiveTime>,
        tz: &Tz,
    ) -> Result<(DateTime<Utc>, DateTime<Utc>)> {
        let now = trunc_minute(now);
        let s = match at {
            Some(t) => {
                let d = local_date(tz, now);
                let s = local_at(tz, d, t.hour() * 60 + t.minute()).context("start time")?;
                if s < now { now } else { s }
            }
            None => now,
        };
        let e = self.end_for(s, tz)?;
        if e <= s {
            bail!("{} is over for today (it ends at {})", self.name, hm(tz, e));
        }
        Ok((s, e))
    }

    /// The auto start for `now`: (started_at, ends_at) when `now` is inside today's (or a
    /// span across midnight's) span on one of `days`.
    pub fn auto_span<Tz: TimeZone>(
        &self,
        now: DateTime<Utc>,
        tz: &Tz,
    ) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
        if !self.auto {
            return None;
        }
        let st = self.start.as_deref().and_then(hhmm)?;
        let today = local_date(tz, now);
        for d in [today.pred_opt()?, today] {
            if !self.runs_on(d.weekday()) {
                continue;
            }
            let s = local_at(tz, d, st)?;
            let e = self.end_for(s, tz).ok()?;
            if s <= now && now < e {
                return Some((s, e));
            }
        }
        None
    }

    /// 12 hex of sha256 over the resolved settings and the start.
    pub fn hash(&self, started_at: DateTime<Utc>) -> String {
        let j = serde_json::to_string(self).unwrap_or_default();
        let h = Sha256::digest(format!("{j}\n{}", day::ts(started_at)).as_bytes());
        h.iter().take(6).map(|b| format!("{b:02x}")).collect()
    }
}

pub fn trunc_minute(t: DateTime<Utc>) -> DateTime<Utc> {
    t - Duration::seconds(t.second() as i64) - Duration::nanoseconds(t.nanosecond() as i64)
}

fn hm<Tz: TimeZone>(tz: &Tz, t: DateTime<Utc>) -> String {
    t.with_timezone(tz)
        .naive_local()
        .format("%H:%M")
        .to_string()
}

// ---------------------------------------------------------------- running

/// One part of a running program: a daypart clipped to the span, or a gap (no name: the
/// program's own settings).
#[derive(Debug, Clone, PartialEq)]
pub struct RunPart {
    pub name: Option<String>,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub quiet: bool,
    pub retro_at: Option<DateTime<Utc>>,
    pub s: PartSettings,
}

/// A program on its span.
#[derive(Debug, Clone)]
pub struct Running {
    pub prog: Program,
    pub started_at: DateTime<Utc>,
    pub ends_at: DateTime<Utc>,
    pub stopped_at: Option<DateTime<Utc>>,
    pub parts: Vec<RunPart>,
}

/// Slot table of P6.3 (a station id is not made within 10 minutes of the sign-on or the
/// sign-off).: (window, policy, label).
fn slot_of(id: String, at: DateTime<Utc>, kind: &str, routine: Option<&str>) -> Slot {
    let mut s = Slot::new(id, at, kind, "clock");
    s.routine = routine.map(String::from);
    let (w, p, l) = match (kind, routine) {
        ("routine", Some("sign_on")) => (10, "always", Some("sign-on")),
        ("routine", Some("time_check")) => (10, "always", Some("station id + time")),
        ("routine", Some("weather")) => (15, "if_due", Some("repo & CI weather")),
        ("routine", Some("tease")) => (10, "if_news", Some("what's on later")),
        ("routine", Some("sign_off")) => (5, "always", Some("sign-off")),
        ("retro", _) => (30, "always", Some("end of day")),
        _ => (15, "if_news", None),
    };
    s.window_minutes = Some(w);
    s.policy = Some(p.into());
    s.label = l.map(String::from);
    s
}

pub fn slug(s: &str) -> String {
    let v: String = s
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let v = v
        .split('_')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("_");
    if v.is_empty() { "quiet".into() } else { v }
}

impl Running {
    pub fn new<Tz: TimeZone>(
        prog: &Program,
        started_at: DateTime<Utc>,
        ends_at: DateTime<Utc>,
        stopped_at: Option<DateTime<Utc>>,
        tz: &Tz,
    ) -> Running {
        let (s, e) = (started_at, ends_at);
        let mut named: Vec<RunPart> = vec![];
        for d in &prog.dayparts {
            let (Ok(f), Ok(t)) = (parse_spec(&d.from), parse_spec(&d.to)) else {
                continue;
            };
            let (Some(mut f), Some(mut t)) = (resolve(f, s, e, tz), resolve(t, s, e, tz)) else {
                continue;
            };
            if t <= f {
                t += Duration::days(1);
            }
            f = f.max(s);
            t = t.min(e);
            if t <= f {
                continue;
            }
            if named.iter().any(|p| p.from < t && f < p.to) {
                continue; // overlap: the earlier daypart wins
            }
            named.push(RunPart {
                name: Some(d.name.clone()),
                from: f,
                to: t,
                quiet: d.quiet,
                retro_at: d
                    .retro_at
                    .as_deref()
                    .and_then(|r| parse_spec(r).ok())
                    .and_then(|r| resolve(r, s, e, tz)),
                s: d.s.clone(),
            });
        }
        named.sort_by_key(|p| p.from);
        let mut parts = vec![];
        let mut cur = s;
        let gap = |from, to| RunPart {
            name: None,
            from,
            to,
            quiet: false,
            retro_at: None,
            s: prog.base.clone(),
        };
        for p in named {
            if p.from > cur {
                parts.push(gap(cur, p.from));
            }
            cur = p.to;
            parts.push(p);
        }
        if cur < e {
            parts.push(gap(cur, e));
        }
        Running {
            prog: prog.clone(),
            started_at,
            ends_at,
            stopped_at,
            parts,
        }
    }

    /// From the day file's `program` (None when it does not parse), with the user's news grid
    /// for this run (`news_every`) in every part.
    /// An empty span (`ends_at <= started_at`, a hand-edited or broken file) is `None` too.
    pub fn from_day<Tz: TimeZone>(prog: &Program, dp: &DayProgram, tz: &Tz) -> Option<Running> {
        let (s, e) = (dp.started()?, dp.ends()?);
        if e <= s {
            return None;
        }
        let mut r = Running::new(prog, s, e, dp.stopped(), tz);
        if let Some(n) = dp.news_every {
            for p in r.parts.iter_mut() {
                p.s.news_minutes = news_minutes(n);
            }
        }
        Some(r)
    }

    /// Where jingles stop: `stopped_at`, else `ends_at`.
    pub fn end(&self) -> DateTime<Utc> {
        self.stopped_at
            .map_or(self.ends_at, |s| s.min(self.ends_at))
    }

    /// The part at `t` (the last one for the end instant); `None` only for an empty span.
    pub fn part_at(&self, t: DateTime<Utc>) -> Option<&RunPart> {
        self.parts
            .iter()
            .find(|p| p.from <= t && t < p.to)
            .or(self.parts.last())
    }

    /// The settings at `t`: its part's, else the program's own.
    pub fn settings_at(&self, t: DateTime<Utc>) -> &PartSettings {
        self.part_at(t).map_or(&self.prog.base, |p| &p.s)
    }

    /// The daypart name at `t`, if any.
    pub fn daypart_at(&self, t: DateTime<Utc>) -> Option<String> {
        self.part_at(t).and_then(|p| p.name.clone())
    }

    pub fn inside(&self, t: DateTime<Utc>) -> bool {
        self.started_at <= t && t <= self.ends_at
    }

    pub fn talk_cap_seconds(&self, t: DateTime<Utc>) -> f64 {
        self.settings_at(t).talk_cap_min_per_hour * 60.0
    }

    fn spec_at<Tz: TimeZone>(&self, s: &str, tz: &Tz) -> Option<DateTime<Utc>> {
        resolve(parse_spec(s).ok()?, self.started_at, self.ends_at, tz)
    }

    /// When the retro airs (`end_with`), if any.
    pub fn retro_at<Tz: TimeZone>(&self, tz: &Tz) -> Option<DateTime<Utc>> {
        if self.prog.end_with == "none" {
            return None;
        }
        let t = self
            .parts
            .iter()
            .find_map(|p| p.retro_at)
            .or_else(|| self.spec_at(&self.prog.end_with_at, tz))?;
        (self.started_at <= t && t <= self.ends_at).then_some(t)
    }

    /// Every clock slot of the program (all dates), sorted. `sign_on_at`: the sign-on moved
    /// (a meeting at the program start: it airs when the meeting ends).
    pub fn all_slots<Tz: TimeZone>(&self, tz: &Tz, sign_on_at: Option<DateTime<Utc>>) -> Vec<Slot> {
        let (s, e) = (self.started_at, self.ends_at);
        let name = &self.prog.name;
        let id = |t: DateTime<Utc>, tail: &str| {
            format!(
                "{}-{tail}",
                t.with_timezone(tz).naive_local().format("%Y%m%d-%H%M")
            )
        };
        let mut out: Vec<Slot> = vec![];
        let sign_on = self.prog.sign_on.then(|| sign_on_at.unwrap_or(s));
        if let Some(t) = sign_on {
            out.push(slot_of(
                id(t, "routine-sign_on"),
                t,
                "routine",
                Some("sign_on"),
            ));
        }
        // Minute by minute: station ids and news.
        let mut t = s;
        while t < e {
            let l = t.with_timezone(tz);
            let ps = self.settings_at(t);
            // Not next to the sign-on or the sign-off: they say the station and the time.
            let near =
                |x: Option<DateTime<Utc>>| x.is_some_and(|x| (t - x).abs() < Duration::minutes(10));
            if l.minute() == 0
                && t != s
                && !near(sign_on)
                && !(self.prog.sign_off && near(Some(e)))
                && ps.top_of_hour
            {
                out.push(slot_of(
                    id(t, "routine-time_check"),
                    t,
                    "routine",
                    Some("time_check"),
                ));
            }
            if ps.news_minutes.contains(&l.minute()) {
                out.push(slot_of(id(t, "news"), t, "news", None));
            }
            t += Duration::minutes(1);
        }
        // Weather and teases, per part.
        for p in &self.parts {
            let inside = |t: &DateTime<Utc>| p.from <= *t && *t < p.to;
            let mut weather: Vec<DateTime<Utc>> = vec![];
            if !p.s.weather_at.is_empty() {
                weather.extend(p.s.weather_at.iter().filter_map(|x| self.spec_at(x, tz)));
            } else if p.s.weather_every > 0 {
                let mut w = s + Duration::minutes(5);
                while w < e {
                    weather.push(w);
                    w += Duration::hours(p.s.weather_every as i64);
                }
            }
            for w in weather.into_iter().filter(inside) {
                out.push(slot_of(
                    id(w, "routine-weather"),
                    w,
                    "routine",
                    Some("weather"),
                ));
            }
            for x in p.s.tease_at.iter().filter_map(|x| self.spec_at(x, tz)) {
                if inside(&x) {
                    out.push(slot_of(id(x, "routine-tease"), x, "routine", Some("tease")));
                }
            }
        }
        if let Some(r) = self.retro_at(tz) {
            let mut sl = slot_of(id(r, "retro"), r, "retro", None);
            if self.prog.end_with == "week_retro_fri"
                && r.with_timezone(tz).weekday() == Weekday::Fri
            {
                sl.label = Some("end of week".into());
            }
            out.push(sl);
        }
        if self.prog.sign_off {
            out.push(slot_of(
                id(e, "routine-sign_off"),
                e,
                "routine",
                Some("sign_off"),
            ));
        }
        let mut seen = std::collections::BTreeSet::new();
        out.retain(|x| seen.insert(x.id.clone()));
        for sl in out.iter_mut() {
            let at = sl.at_utc().unwrap_or(s);
            sl.program = Some(name.clone());
            sl.daypart = self.daypart_at(at);
        }
        if let Some(st) = self.stopped_at {
            out.retain(|x| x.at_utc().is_some_and(|a| a < st));
        }
        out.sort_by(|a, b| a.at_utc().cmp(&b.at_utc()).then(a.id.cmp(&b.id)));
        out
    }

    /// The clock slots of one local date.
    pub fn slots<Tz: TimeZone>(
        &self,
        date: NaiveDate,
        tz: &Tz,
        sign_on_at: Option<DateTime<Utc>>,
    ) -> Vec<Slot> {
        self.all_slots(tz, sign_on_at)
            .into_iter()
            .filter(|x| x.at_utc().is_some_and(|a| local_date(tz, a) == date))
            .collect()
    }

    /// The quiet blocks (`quiet` spans and quiet dayparts) that start on `date`.
    pub fn quiet_blocks<Tz: TimeZone>(&self, date: NaiveDate, tz: &Tz) -> Vec<Block> {
        let (s, e) = (self.started_at, self.ends_at);
        let mut spans: Vec<(DateTime<Utc>, DateTime<Utc>, String)> = vec![];
        for q in &self.prog.quiet {
            let (Ok(f), Ok(t)) = (parse_spec(&q.from), parse_spec(&q.to)) else {
                continue;
            };
            let (Some(f), Some(mut t)) = (resolve(f, s, e, tz), resolve(t, s, e, tz)) else {
                continue;
            };
            if t <= f {
                t += Duration::days(1);
            }
            spans.push((f, t, q.label.clone().unwrap_or_else(|| "Quiet".into())));
        }
        for p in self.parts.iter().filter(|p| p.quiet) {
            spans.push((
                p.from,
                p.to,
                p.name.clone().unwrap_or_else(|| "Quiet".into()),
            ));
        }
        let mut out: Vec<Block> = vec![];
        for (f, t, label) in spans {
            let (f, t) = (f.max(s), t.min(e));
            if t <= f || local_date(tz, f) != date {
                continue;
            }
            if let Some(st) = self.stopped_at
                && f >= st
            {
                continue;
            }
            let id = format!(
                "{}-quiet-{}",
                f.with_timezone(tz).naive_local().format("%Y%m%d-%H%M"),
                slug(&label)
            );
            if out.iter().any(|b| b.id == id) {
                continue;
            }
            out.push(Block {
                id,
                kind: "quiet".into(),
                starts_at: day::ts(f),
                ends_at: day::ts(t),
                action: "music_only".into(),
                state: "upcoming".into(),
                locked: false,
                title: None,
                title_hidden: None,
                label: Some(crate::util::truncate(&label, 40)),
                event_uid: None,
                daypart: self.daypart_at(f),
                updated_at: None,
                extra: Default::default(),
            });
        }
        out
    }

    /// The day file's `program` object.
    pub fn day_program(&self, started_by: &str) -> DayProgram {
        DayProgram {
            name: self.prog.name.clone(),
            preset: self.prog.preset.clone(),
            started_at: day::ts(self.started_at),
            ends_at: day::ts(self.ends_at),
            stopped_at: self.stopped_at.map(day::ts),
            started_by: started_by.into(),
            mode: self.prog.mode.clone(),
            hash: self.prog.hash(self.started_at),
            dayparts: self
                .parts
                .iter()
                .filter_map(|p| {
                    Some(DayPart {
                        name: p.name.clone()?,
                        from: day::ts(p.from),
                        to: day::ts(p.to),
                        quiet: p.quiet.then_some(true),
                        host: p.s.host.clone(),
                        hosts: None,
                        extra: Default::default(),
                    })
                })
                .collect(),
            hosts: None,
            host: None,
            news_every: None,
            host_override: None,
            extra: Default::default(),
        }
    }

    /// The local dates the span touches.
    pub fn dates<Tz: TimeZone>(&self, tz: &Tz) -> Vec<NaiveDate> {
        let mut d = local_date(tz, self.started_at);
        let last = local_date(tz, self.ends_at);
        let mut v = vec![d];
        while d < last {
            d = d.succ_opt().unwrap_or(last);
            v.push(d);
        }
        v
    }
}

// ---------------------------------------------------------------- self-documenting TOML

/// Every `[[program]]` key with its one-line meaning (docs/rundown-design.md P3).
pub const KEY_DOCS: &[(&str, &str)] = &[
    (
        "name",
        "unique; shown in the Programs picker and the RUNDOWN header",
    ),
    (
        "preset",
        "start from a preset (focus-2h, half-day-4h, long-6h, workday); the keys here override it, lists replace",
    ),
    (
        "auto",
        "starts by itself at `start` on `days` (start must be HH:MM); at most one program",
    ),
    ("start", "\"now\" (when picked) or \"HH:MM\""),
    (
        "length",
        "how long: \"2h\", \"4h30m\" (give length or end, not both)",
    ),
    (
        "end",
        "until when: \"HH:MM\" (earlier than start = the next day)",
    ),
    (
        "days",
        "days it may run: mon..sun; auto start only on these",
    ),
    (
        "mode",
        "air mode it sets when it starts: manual or auto (absent: keep the current one)",
    ),
    (
        "sign_on",
        "opening jingle at the start; names today's meetings from the calendar",
    ),
    ("sign_off", "closing jingle at the end"),
    (
        "news_every",
        "0, 15, 30, 60 minutes: 30 = :15 :45, 60 = :30, 15 = :15 :30 :45; skipped when nothing is new",
    ),
    (
        "news_at",
        "explicit news minutes [\"MM\", ...]; overrides news_every",
    ),
    (
        "news_style",
        "brief (1-2 stories, ~15 s) or roundup (up to 5, ~45 s)",
    ),
    ("top_of_hour", "station id + time check at every whole hour"),
    (
        "weather_every",
        "repo & CI weather every N hours from start + 0:05 (0 = none)",
    ),
    (
        "weather_at",
        "explicit weather times [time spec]; overrides weather_every",
    ),
    (
        "tease_at",
        "\"what's on later\" teases [time spec]: the next meetings and the rest of the rundown",
    ),
    (
        "end_with",
        "none, day_retro, or week_retro_fri (week retro on Fridays, day retro otherwise)",
    ),
    (
        "end_with_at",
        "when the retro airs (time spec, default \"-0:30\"); a daypart's retro_at wins",
    ),
    (
        "after_end",
        "after the sign-off: music (plays on, no clock jingles) or stop (the player pauses)",
    ),
    (
        "talk_cap_min_per_hour",
        "most minutes of talk in a clock hour (default 4; the TUI offers 3 to 5)",
    ),
    ("merge_news", "merge news airs by itself (hard)"),
    (
        "meetings",
        "silence (a MEETING block: the music rests), remind (only the reminder) or ignore",
    ),
    (
        "meeting_before_minutes",
        "the reminder airs this long before a meeting (0 = none)",
    ),
    (
        "meeting_after",
        "a \"welcome back, nice to see you again\" jingle when a meeting ends",
    ),
    (
        "meeting_fade_seconds",
        "music fade out at the meeting start, fade in after the welcome back",
    ),
    (
        "meeting_join_gap_minutes",
        "meetings closer than this share one silence",
    ),
    (
        "hosts",
        "one, alternate, by_daypart or random: who reads the jingles ([station] speakers; a daypart may set hosts = one, alternate or random)",
    ),
    (
        "host",
        "speaker id of the host (program or daypart; default the first [station] speaker)",
    ),
    (
        "quiet",
        "quiet blocks, music only: [{ from = \"HH:MM\", to = \"HH:MM\", label = \"Tea\" }]",
    ),
];

fn toml_value<T: Serialize>(v: &T) -> String {
    toml::Value::try_from(v)
        .map(|v| v.to_string())
        .unwrap_or_default()
}

/// The program as a commented `[[program]]` table: every key, resolved, with what it means;
/// copy it into config.toml and edit. Time specs: "HH:MM" local, "+H:MM" after the start,
/// "-H:MM" before the end.
pub fn documented_toml(p: &Program) -> String {
    let mut o = String::new();
    o.push_str(&format!(
        "# Program {:?}{}. Times: \"HH:MM\" local, \"+H:MM\" after the start, \"-H:MM\" before the end.\n",
        p.name,
        p.preset
            .as_ref()
            .map(|x| format!(" (preset {x})"))
            .unwrap_or_default()
    ));
    o.push_str("[[program]]\n");
    let b = &p.base;
    let news_at: Vec<String> = b.news_minutes.iter().map(|m| format!("{m:02}")).collect();
    let mut kv: Vec<(&str, String)> = vec![
        ("name", toml_value(&p.name)),
        (
            "start",
            toml_value(&p.start.clone().unwrap_or_else(|| "now".into())),
        ),
    ];
    if let Some(x) = &p.preset {
        kv.insert(1, ("preset", toml_value(x)));
    }
    if p.auto {
        kv.push(("auto", "true".into()));
    }
    match (p.length_minutes, &p.end) {
        (Some(m), _) => kv.push((
            "length",
            toml_value(&if m % 60 == 0 {
                format!("{}h", m / 60)
            } else {
                format!("{}h{:02}m", m / 60, m % 60)
            }),
        )),
        (None, Some(e)) => kv.push(("end", toml_value(e))),
        _ => {}
    }
    kv.push(("days", toml_value(&p.days)));
    if let Some(m) = &p.mode {
        kv.push(("mode", toml_value(m)));
    }
    kv.extend([
        ("sign_on", p.sign_on.to_string()),
        ("sign_off", p.sign_off.to_string()),
        match [0, 15, 30, 60]
            .iter()
            .find(|n| news_minutes(**n) == b.news_minutes)
        {
            Some(n) => ("news_every", n.to_string()),
            None => ("news_at", toml_value(&news_at)),
        },
        ("news_style", toml_value(&b.news_style)),
        ("top_of_hour", b.top_of_hour.to_string()),
    ]);
    if b.weather_at.is_empty() {
        kv.push(("weather_every", b.weather_every.to_string()));
    } else {
        kv.push(("weather_at", toml_value(&b.weather_at)));
    }
    kv.extend([
        ("tease_at", toml_value(&b.tease_at)),
        ("end_with", toml_value(&p.end_with)),
        ("end_with_at", toml_value(&p.end_with_at)),
        ("after_end", toml_value(&p.after_end)),
        (
            "talk_cap_min_per_hour",
            toml_value(&b.talk_cap_min_per_hour),
        ),
        ("merge_news", b.merge_news.to_string()),
        ("meetings", toml_value(&p.meetings)),
        (
            "meeting_before_minutes",
            p.meeting_before_minutes.to_string(),
        ),
        ("meeting_after", p.meeting_after.to_string()),
        ("meeting_fade_seconds", p.meeting_fade_seconds.to_string()),
        (
            "meeting_join_gap_minutes",
            p.meeting_join_gap_minutes.to_string(),
        ),
        ("hosts", toml_value(&p.hosts)),
    ]);
    if let Some(h) = &b.host {
        kv.push(("host", toml_value(h)));
    }
    if !p.quiet.is_empty() {
        let q: Vec<String> = p
            .quiet
            .iter()
            .map(|q| {
                format!(
                    "{{ from = {}, to = {}{} }}",
                    toml_value(&q.from),
                    toml_value(&q.to),
                    q.label
                        .as_ref()
                        .map(|l| format!(", label = {}", toml_value(l)))
                        .unwrap_or_default()
                )
            })
            .collect();
        kv.push(("quiet", format!("[{}]", q.join(", "))));
    }
    for (k, v) in kv {
        let doc = KEY_DOCS
            .iter()
            .find(|(n, _)| *n == k)
            .map(|(_, d)| *d)
            .unwrap_or("");
        let line = format!("{k} = {v}");
        o.push_str(&format!("{line:<40} # {doc}\n"));
    }
    for d in &p.dayparts {
        o.push_str("\n[[program.daypart]]                       # name, from, to, quiet, retro_at + any setting from news_every to host\n");
        o.push_str(&format!("name = {}\n", toml_value(&d.name)));
        o.push_str(&format!("from = {}\n", toml_value(&d.from)));
        o.push_str(&format!("to = {}\n", toml_value(&d.to)));
        if d.quiet {
            o.push_str("quiet = true                             # music only\n");
        }
        if let Some(r) = &d.retro_at {
            o.push_str(&format!("retro_at = {}\n", toml_value(r)));
        }
        let s = &d.s;
        if s.news_minutes != b.news_minutes {
            match [0, 15, 30, 60]
                .iter()
                .find(|n| news_minutes(**n) == s.news_minutes)
            {
                Some(n) => o.push_str(&format!("news_every = {n}\n")),
                None => {
                    let a: Vec<String> = s.news_minutes.iter().map(|m| format!("{m:02}")).collect();
                    o.push_str(&format!("news_at = {}\n", toml_value(&a)));
                }
            }
        }
        if s.news_style != b.news_style {
            o.push_str(&format!("news_style = {}\n", toml_value(&s.news_style)));
        }
        if s.top_of_hour != b.top_of_hour {
            o.push_str(&format!("top_of_hour = {}\n", s.top_of_hour));
        }
        if s.weather_at != b.weather_at && !s.weather_at.is_empty() {
            o.push_str(&format!("weather_at = {}\n", toml_value(&s.weather_at)));
        } else if s.weather_every != b.weather_every {
            o.push_str(&format!("weather_every = {}\n", s.weather_every));
        }
        if s.tease_at != b.tease_at {
            o.push_str(&format!("tease_at = {}\n", toml_value(&s.tease_at)));
        }
        if s.talk_cap_min_per_hour != b.talk_cap_min_per_hour {
            o.push_str(&format!(
                "talk_cap_min_per_hour = {}\n",
                toml_value(&s.talk_cap_min_per_hour)
            ));
        }
        if s.merge_news != b.merge_news {
            o.push_str(&format!("merge_news = {}\n", s.merge_news));
        }
        if s.host != b.host
            && let Some(h) = &s.host
        {
            o.push_str(&format!("host = {}\n", toml_value(h)));
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn cet() -> FixedOffset {
        FixedOffset::east_opt(3600).unwrap()
    }

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn doc(t: &str) -> toml::Table {
        t.parse().unwrap()
    }

    #[test]
    fn presets_equal_the_contract_fixture() {
        let t = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../contracts/fixtures/config/programs.toml"),
        )
        .unwrap();
        let a: toml::Value = t.parse().unwrap();
        let b: toml::Value = PRESETS_TOML.parse().unwrap();
        assert_eq!(
            a, b,
            "writer/src/slots/presets.toml drifted from the contract"
        );
        let ps = Programs::from_doc(&toml::Table::new()).unwrap();
        let names: Vec<&str> = ps.list.iter().map(|e| e.program.name.as_str()).collect();
        assert_eq!(names, ["2h focus", "4h half day", "6h", "Workday"]);
        assert_eq!(ps.find("workday").unwrap().name, "Workday");
        assert_eq!(ps.find("focus-2h").unwrap().name, "2h focus");
    }

    #[test]
    fn user_programs_override_presets() {
        let t = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../contracts/fixtures/config/programs.user.toml"),
        )
        .unwrap();
        let ps = Programs::from_doc(&doc(&t)).unwrap();
        let w = ps.find("Workday").unwrap();
        let mine = ps.find("My workday").unwrap();
        assert!(mine.auto);
        assert_eq!(mine.base.talk_cap_min_per_hour, 3.0);
        assert_eq!(mine.mode.as_deref(), Some("auto"));
        assert_eq!(mine.quiet.len(), 1);
        // Everything else is the preset's.
        let mut same = mine.clone();
        same.name = w.name.clone();
        same.auto = false;
        same.base.talk_cap_min_per_hour = 4.0;
        for d in same.dayparts.iter_mut() {
            d.s.talk_cap_min_per_hour = 4.0;
        }
        same.mode = w.mode.clone();
        same.quiet = vec![];
        assert_eq!(&same, w);
        let deep = ps.find("Deep work").unwrap();
        assert_eq!(deep.length_minutes, Some(90));
        assert_eq!(deep.hosts, "random");
        assert!(deep.base.news_minutes.is_empty());
        assert_eq!(deep.meetings, "remind");
        assert_eq!(ps.auto().unwrap().name, "My workday");
    }

    #[test]
    fn bad_programs_are_errors() {
        for bad in [
            "[[program]]\nname = \"x\"\nlength = \"2h\"\nend = \"18:00\"",
            "[[program]]\nname = \"x\"\nlength = \"2h\"\nnews_every = 20",
            "[[program]]\nname = \"x\"\nlength = \"2h\"\ntalk_cap_min_per_hour = 12",
            "[[program]]\nname = \"x\"\nlength = \"2h\"\nweather_at = [\"9:00\"]",
            "[[program]]\nname = \"x\"\npreset = \"nope\"",
            "[[program]]\nname = \"x\"\nstart = \"09:00\"\nlength = \"2h\"\nauto = true\n[[program]]\nname = \"y\"\nstart = \"10:00\"\nlength = \"2h\"\nauto = true",
            "[[program]]\nname = \"x\"\nlength = \"2h\"\nauto = true",
            "[[program]]\nname = \"x\"\nlength = \"2h\"\n[[program]]\nname = \"X\"\nlength = \"2h\"",
            "[[program]]\nname = \"x\"\nlength = \"2h\"\n[[program.daypart]]\nname = \"a\"\nfrom = \"09:00\"\nto = \"11:00\"\n[[program.daypart]]\nname = \"b\"\nfrom = \"10:00\"\nto = \"12:00\"",
            "[[program]]\nname = \"x\"",
            "[[program]]\nname = \"x\"\nlength = \"2h\"\nfoo = 1",
        ] {
            assert!(Programs::from_doc(&doc(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn time_specs() {
        let (s, e) = (at("2026-12-18T22:00:00Z"), at("2026-12-19T03:00:00Z"));
        let r = |x: &str| resolve(parse_spec(x).unwrap(), s, e, &cet()).unwrap();
        assert_eq!(r("+0:05"), at("2026-12-18T22:05:00Z"));
        assert_eq!(r("-1:30"), at("2026-12-19T01:30:00Z"));
        // 23:30 local = 22:30Z the same day; 01:00 local is after midnight.
        assert_eq!(r("23:30"), at("2026-12-18T22:30:00Z"));
        assert_eq!(r("01:00"), at("2026-12-19T00:00:00Z"));
        assert!(parse_spec("+1:60").is_err() && parse_spec("25:00").is_err());
        assert_eq!(parse_length("4h30m").unwrap(), 270);
        assert!(parse_length("25h").is_err() && parse_length("2h5m").is_err());
    }

    #[test]
    fn workday_spans() {
        let ps = Programs::from_doc(&toml::Table::new()).unwrap();
        let w = ps.find("Workday").unwrap();
        // Picked at 10:40: runs to 18:00.
        let (s, e) = w
            .span_for_start(at("2026-12-14T09:40:30Z"), None, &cet())
            .unwrap();
        assert_eq!(
            (s, e),
            (at("2026-12-14T09:40:00Z"), at("2026-12-14T17:00:00Z"))
        );
        // Picked at 19:00: over.
        assert!(
            w.span_for_start(at("2026-12-14T18:00:00Z"), None, &cet())
                .is_err()
        );
        let f = ps.find("2h focus").unwrap();
        let (s, e) = f
            .span_for_start(at("2026-12-14T13:07:00Z"), None, &cet())
            .unwrap();
        assert_eq!(e - s, Duration::hours(2));
    }
}
