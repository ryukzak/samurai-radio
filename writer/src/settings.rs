//! T2b: the watch worker's settings. `radio-writer settings --schema` prints the settings v1
//! descriptor (contracts/settings.v1.schema.json); the TUI writes `$RADIO_HOME/config/writer.toml`
//! and the worker reloads it when its mtime changes. Unknown keys are ignored, missing or
//! ill-typed keys take the default.

use crate::lang::{self, Lang};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq)]
pub struct WatchSettings {
    /// Empty = the repo the worker was started in.
    pub repos: Vec<PathBuf>,
    pub interval_seconds: u64,
    pub since_days: u32,
    pub max_per_hour: u32,
    pub min_score: u32,
    pub intro_on_start: bool,
    pub use_claude: bool,
    pub target_seconds: f64,
    /// Languages the announcer greets and now and then adds a few words in.
    pub languages: Vec<Lang>,
    /// Chance (0-1) that a news script ends with a short phrase in one of `languages`.
    pub phrase_chance: f64,
    /// First start with no state: existing events are marked seen, only later ones are announced.
    pub quiet_start: bool,
    /// A roundup goes out once this many small events are waiting...
    pub roundup_min_events: usize,
    /// ... or once the oldest has waited this long.
    pub roundup_max_wait_minutes: u32,
    /// Most branches in one roundup; the rest wait for the next one.
    pub roundup_max_branches: usize,
    /// T3: git events scoring at least this are `breaking` (priority 90), the rest `news` (50).
    pub breaking_score: u32,
    /// T3: the weather routine: city name as spoken, and its coordinates (None = not configured).
    pub weather_city: String,
    pub weather_lat: Option<f64>,
    pub weather_lon: Option<f64>,
    /// T3: when the daily retro is due (local "HH:MM"); used by later automation only.
    pub retro_daily_at: String,
    /// T3: weekday of the weekly retro (mon..sun); used by later automation only.
    pub retro_weekly_day: String,
}

pub const WEEKDAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

impl Default for WatchSettings {
    fn default() -> Self {
        WatchSettings {
            repos: vec![],
            interval_seconds: 60,
            since_days: 2,
            max_per_hour: 6,
            min_score: 20,
            intro_on_start: true,
            use_claude: true,
            target_seconds: 18.0,
            languages: vec![Lang::Ru, Lang::Es],
            phrase_chance: 0.25,
            quiet_start: true,
            roundup_min_events: 3,
            roundup_max_wait_minutes: 10,
            roundup_max_branches: 6,
            breaking_score: crate::news::DEFAULT_BREAKING_SCORE,
            weather_city: String::new(),
            weather_lat: None,
            weather_lon: None,
            retro_daily_at: "17:30".into(),
            retro_weekly_day: "fri".into(),
        }
    }
}

/// `$RADIO_HOME/config/writer.toml` (written by the TUI only).
pub fn config_path(home: &Path) -> PathBuf {
    home.join("config").join("writer.toml")
}

/// The settings v1 descriptor for the writer track.
pub fn descriptor() -> Value {
    let d = WatchSettings::default();
    json!({
        "v": 1,
        "track": "writer",
        "title": "Writer (git news)",
        "settings": [
            { "key": "repos", "label": "Git repositories", "group": "Sources", "type": "text", "default": "",
              "live": false, "help": "Local repo folders to report on, comma separated. Empty = the repo the worker was started in." },
            { "key": "since_days", "label": "Look back", "group": "Sources", "type": "number", "default": d.since_days,
              "min": 1, "max": 30, "step": 1, "unit": "days", "live": false, "help": "Events older than this are never news." },
            { "key": "interval_seconds", "label": "Scan every", "group": "Schedule", "type": "number", "default": d.interval_seconds,
              "min": 10, "max": 3600, "step": 10, "unit": "s", "live": false, "help": "How often the repos are scanned for new events." },
            { "key": "max_per_hour", "label": "Most jingles per hour", "group": "Schedule", "type": "number", "default": d.max_per_hour,
              "min": 1, "max": 30, "step": 1, "live": false, "help": "Rate limit on news scripts (the station intro does not count). Extra news waits for the next hour." },
            { "key": "min_score", "label": "Newsworthiness threshold", "group": "Schedule", "type": "number", "default": d.min_score,
              "min": 0, "max": 100, "step": 5, "live": false, "help": "Events scoring below this are never announced. Merges score about 90, tags 88, new branches 50, worktrees 40, commit batches 20 to 30." },
            { "key": "intro_on_start", "label": "Station intro on start", "group": "Programme", "type": "bool", "default": d.intro_on_start,
              "live": false, "help": "Write the opening ident once when the worker starts, unless it is already queued or aired." },
            { "key": "target_seconds", "label": "News length", "group": "Programme", "type": "number", "default": d.target_seconds,
              "min": 8, "max": 40, "step": 1, "unit": "s", "live": false, "help": "Length of one news item read aloud; a roundup adds 5 s per extra item." },
            { "key": "use_claude", "label": "Words by Claude", "group": "Words", "type": "bool", "default": d.use_claude,
              "live": false, "help": "Write the words with the signed-in Claude Code CLI. Off = built-in templates (no network)." },
            { "key": "languages", "label": "Team languages", "group": "Words", "type": "text", "default": lang::codes(&d.languages),
              "live": false, "help": "Comma separated: ru, es. The intro greets each language once; news now and then ends with a few friendly words in one of them. Empty = English only." },
            { "key": "phrase_chance", "label": "Phrase chance", "group": "Words", "type": "number", "default": d.phrase_chance,
              "min": 0, "max": 1, "step": 0.05, "live": false, "help": "Share of news scripts that end with a short phrase in a team language (0 = never, 1 = every one)." },
            { "key": "quiet_start", "label": "Quiet start", "group": "Schedule", "type": "bool", "default": d.quiet_start,
              "live": false, "help": "On the very first start (no saved state), skip what already happened and announce only events after the worker started. Off = announce the last days' backlog." },
            { "key": "roundup_min_events", "label": "Roundup after", "group": "Schedule", "type": "number", "default": d.roundup_min_events,
              "min": 1, "max": 20, "step": 1, "unit": "events", "live": false, "help": "Small events (new branches, worktrees, commits) wait until this many are pending, then go out together in one roundup." },
            { "key": "roundup_max_wait_minutes", "label": "Roundup waits at most", "group": "Schedule", "type": "number", "default": d.roundup_max_wait_minutes,
              "min": 0, "max": 240, "step": 1, "unit": "min", "live": false, "help": "A roundup goes out anyway once its oldest small event has waited this long." },
            { "key": "roundup_max_branches", "label": "Branches per roundup", "group": "Schedule", "type": "number", "default": d.roundup_max_branches,
              "min": 1, "max": 12, "step": 1, "live": false, "help": "Most branches one roundup talks about; the rest wait for the next roundup." },
            { "key": "breaking_score", "label": "Breaking news from score", "group": "Jingle kinds", "type": "number", "default": d.breaking_score,
              "min": 0, "max": 101, "step": 1, "live": false, "help": "Git events scoring at least this are breaking news (priority 90, airs first); the rest are plain news (priority 50). 85 = fresh merges into the main branch and release tags. 101 = never breaking." },
            { "key": "weather_city", "label": "Weather city", "group": "Routine", "type": "text", "default": "",
              "live": false, "help": "City name the announcer says in the weather report, e.g. Barcelona." },
            { "key": "weather_lat", "label": "Weather latitude", "group": "Routine", "type": "text", "default": "",
              "live": false, "help": "Latitude for the weather report (Open-Meteo, free, no key), e.g. 41.39. Empty = no weather report." },
            { "key": "weather_lon", "label": "Weather longitude", "group": "Routine", "type": "text", "default": "",
              "live": false, "help": "Longitude for the weather report, e.g. 2.17. Empty = no weather report." },
            { "key": "retro_daily_at", "label": "Daily retro at", "group": "Retro", "type": "text", "default": d.retro_daily_at,
              "live": false, "help": "Local time (HH:MM) of the look back at the day. Not automatic yet: run `radio-writer retro --period day` from the studio." },
            { "key": "retro_weekly_day", "label": "Weekly retro on", "group": "Retro", "type": "choice", "default": d.retro_weekly_day,
              "choices": WEEKDAYS, "live": false, "help": "Day of the look back at the week (at the daily retro time). Not automatic yet: run `radio-writer retro --period week`." }
        ]
    })
}

fn num(t: &toml::Table, key: &str) -> Option<f64> {
    match t.get(key)? {
        toml::Value::Integer(i) => Some(*i as f64),
        toml::Value::Float(f) if f.is_finite() => Some(*f),
        _ => None,
    }
}

/// Settings from the TOML text: missing or ill-typed keys take `base`'s value; unknown keys are ignored.
/// Values are clamped to workable ranges.
pub fn parse(text: &str, base: &WatchSettings) -> Result<WatchSettings, String> {
    let t: toml::Table = text
        .parse()
        .map_err(|e: toml::de::Error| e.message().to_string())?;
    let mut s = base.clone();
    match t.get("repos") {
        Some(toml::Value::String(v)) => {
            s.repos = v
                .split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(expand_home)
                .collect();
        }
        Some(toml::Value::Array(a)) => {
            s.repos = a
                .iter()
                .filter_map(|x| x.as_str())
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(expand_home)
                .collect();
        }
        _ => {}
    }
    if let Some(n) = num(&t, "interval_seconds") {
        s.interval_seconds = n.round().clamp(1.0, 86_400.0) as u64;
    }
    if let Some(n) = num(&t, "since_days") {
        s.since_days = n.round().clamp(1.0, 365.0) as u32;
    }
    if let Some(n) = num(&t, "max_per_hour") {
        s.max_per_hour = n.round().clamp(0.0, 1000.0) as u32;
    }
    if let Some(n) = num(&t, "min_score") {
        s.min_score = n.round().clamp(0.0, 100.0) as u32;
    }
    if let Some(n) = num(&t, "target_seconds") {
        s.target_seconds = n.clamp(5.0, 60.0);
    }
    if let Some(b) = t.get("intro_on_start").and_then(|v| v.as_bool()) {
        s.intro_on_start = b;
    }
    if let Some(b) = t.get("use_claude").and_then(|v| v.as_bool()) {
        s.use_claude = b;
    }
    match t.get("languages") {
        Some(toml::Value::String(v)) => s.languages = lang::parse_languages(v).0,
        Some(toml::Value::Array(a)) => {
            let joined: Vec<&str> = a.iter().filter_map(|x| x.as_str()).collect();
            s.languages = lang::parse_languages(&joined.join(",")).0;
        }
        _ => {}
    }
    if let Some(n) = num(&t, "phrase_chance") {
        s.phrase_chance = n.clamp(0.0, 1.0);
    }
    if let Some(b) = t.get("quiet_start").and_then(|v| v.as_bool()) {
        s.quiet_start = b;
    }
    if let Some(n) = num(&t, "roundup_min_events") {
        s.roundup_min_events = n.round().clamp(1.0, 1000.0) as usize;
    }
    if let Some(n) = num(&t, "roundup_max_wait_minutes") {
        s.roundup_max_wait_minutes = n.round().clamp(0.0, 10_080.0) as u32;
    }
    if let Some(n) = num(&t, "roundup_max_branches") {
        s.roundup_max_branches = n.round().clamp(1.0, 100.0) as usize;
    }
    if let Some(n) = num(&t, "breaking_score") {
        s.breaking_score = n.round().clamp(0.0, 101.0) as u32;
    }
    if let Some(v) = t.get("weather_city").and_then(|v| v.as_str()) {
        s.weather_city = v.trim().to_string();
    }
    if t.contains_key("weather_lat") {
        s.weather_lat = coord(&t, "weather_lat", 90.0);
    }
    if t.contains_key("weather_lon") {
        s.weather_lon = coord(&t, "weather_lon", 180.0);
    }
    if let Some(v) = t.get("retro_daily_at").and_then(|v| v.as_str())
        && parse_hhmm(v).is_some()
    {
        s.retro_daily_at = v.trim().to_string();
    }
    if let Some(v) = t.get("retro_weekly_day").and_then(|v| v.as_str()) {
        let v = v.trim().to_ascii_lowercase();
        if let Some(d) = WEEKDAYS.iter().find(|d| v.starts_with(**d)) {
            s.retro_weekly_day = d.to_string();
        }
    }
    Ok(s)
}

/// A coordinate given as a number or a text ("41.39"); empty, unparsable or out of range = None.
fn coord(t: &toml::Table, key: &str, limit: f64) -> Option<f64> {
    let v = match t.get(key)? {
        toml::Value::String(s) => s.trim().replace(',', ".").parse::<f64>().ok()?,
        _ => num(t, key)?,
    };
    (v.is_finite() && v.abs() <= limit).then_some(v)
}

/// "17:30" -> (17, 30).
pub fn parse_hhmm(s: &str) -> Option<(u32, u32)> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

fn expand_home(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(rest),
        None => PathBuf::from(p),
    }
}

/// The settings file once (for the one-shot commands): defaults when missing or unreadable.
pub fn load(home: &Path) -> WatchSettings {
    let d = WatchSettings::default();
    match std::fs::read_to_string(config_path(home)) {
        Ok(t) => parse(&t, &d).unwrap_or(d),
        Err(_) => d,
    }
}

/// Watches `config/writer.toml` by mtime and re-reads it on change.
pub struct ConfigWatch {
    path: PathBuf,
    base: WatchSettings,
    seen: Option<SystemTime>,
    first: bool,
}

impl ConfigWatch {
    /// `base` holds the defaults (with any CLI flags applied); the file overrides them.
    pub fn new(path: PathBuf, base: WatchSettings) -> Self {
        ConfigWatch {
            path,
            base,
            seen: None,
            first: true,
        }
    }

    /// `Some(settings, note)` on the first call and whenever the file changed (or vanished).
    pub fn poll(&mut self) -> Option<(WatchSettings, String)> {
        let m = std::fs::metadata(&self.path)
            .and_then(|m| m.modified())
            .ok();
        if !self.first && m == self.seen {
            return None;
        }
        self.first = false;
        self.seen = m;
        if m.is_none() {
            return Some((
                self.base.clone(),
                format!("no {}: defaults", self.path.display()),
            ));
        }
        match std::fs::read_to_string(&self.path)
            .map_err(|e| e.to_string())
            .and_then(|t| parse(&t, &self.base))
        {
            Ok(s) => Some((s, format!("settings loaded from {}", self.path.display()))),
            Err(e) => Some((
                self.base.clone(),
                format!("bad {} ({e}): defaults", self.path.display()),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_unknown_keys() {
        let d = WatchSettings::default();
        let s = parse(
            "interval_seconds = 5\nwhatever = \"x\"\nuse_claude = \"yes\"\n",
            &d,
        )
        .unwrap();
        assert_eq!(s.interval_seconds, 5);
        assert!(s.use_claude, "ill-typed value keeps the default");
        assert_eq!(s.max_per_hour, d.max_per_hour);
        let s = parse(
            "repos = \"/a, ~/b ,\"\ntarget_seconds = 12\nmin_score = 40.0",
            &d,
        )
        .unwrap();
        assert_eq!(s.repos.len(), 2);
        assert!(s.repos[1].ends_with("b") && s.repos[1].is_absolute());
        assert_eq!(s.target_seconds, 12.0);
        assert_eq!(s.min_score, 40);
        assert!(parse("not toml = = =", &d).is_err());
    }

    #[test]
    fn t2c_keys() {
        let d = WatchSettings::default();
        assert_eq!(d.languages, [Lang::Ru, Lang::Es]);
        assert_eq!((d.phrase_chance, d.quiet_start), (0.25, true));
        assert_eq!(
            (
                d.roundup_min_events,
                d.roundup_max_wait_minutes,
                d.roundup_max_branches
            ),
            (3, 10, 6)
        );
        let s = parse(
            "languages = \"es\"\nphrase_chance = 3\nquiet_start = false\nroundup_min_events = 2\nroundup_max_wait_minutes = 0\nroundup_max_branches = 2\n",
            &d,
        )
        .unwrap();
        assert_eq!(s.languages, [Lang::Es]);
        assert_eq!(s.phrase_chance, 1.0, "clamped");
        assert!(!s.quiet_start);
        assert_eq!(
            (
                s.roundup_min_events,
                s.roundup_max_wait_minutes,
                s.roundup_max_branches
            ),
            (2, 0, 2)
        );
        assert!(parse("languages = \"\"", &d).unwrap().languages.is_empty());
    }

    #[test]
    fn t3_keys() {
        let d = WatchSettings::default();
        assert_eq!(d.breaking_score, 85);
        assert_eq!((d.weather_lat, d.weather_lon), (None, None));
        assert_eq!(
            (d.retro_daily_at.as_str(), d.retro_weekly_day.as_str()),
            ("17:30", "fri")
        );
        let s = parse(
            "breaking_score = 200\nweather_city = \" Barcelona \"\nweather_lat = \"41.39\"\nweather_lon = 2.17\nretro_daily_at = \"18:05\"\nretro_weekly_day = \"Thursday\"\n",
            &d,
        )
        .unwrap();
        assert_eq!(s.breaking_score, 101, "clamped");
        assert_eq!(s.weather_city, "Barcelona");
        assert_eq!((s.weather_lat, s.weather_lon), (Some(41.39), Some(2.17)));
        assert_eq!(
            (s.retro_daily_at.as_str(), s.retro_weekly_day.as_str()),
            ("18:05", "thu")
        );
        let s = parse(
            "weather_lat = \"\"\nweather_lon = \"far\"\nretro_daily_at = \"25:00\"\nretro_weekly_day = \"someday\"\n",
            &d,
        )
        .unwrap();
        assert_eq!((s.weather_lat, s.weather_lon), (None, None));
        assert_eq!(
            (s.retro_daily_at.as_str(), s.retro_weekly_day.as_str()),
            ("17:30", "fri")
        );
    }

    #[test]
    fn descriptor_keys_match_the_parser() {
        let d = descriptor();
        let keys: Vec<&str> = d["settings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["key"].as_str().unwrap())
            .collect();
        for k in [
            "repos",
            "interval_seconds",
            "since_days",
            "max_per_hour",
            "min_score",
            "intro_on_start",
            "use_claude",
            "target_seconds",
            "languages",
            "phrase_chance",
            "quiet_start",
            "roundup_min_events",
            "roundup_max_wait_minutes",
            "roundup_max_branches",
            "breaking_score",
            "weather_city",
            "weather_lat",
            "weather_lon",
            "retro_daily_at",
            "retro_weekly_day",
        ] {
            assert!(keys.contains(&k), "{k} missing");
        }
    }
}
