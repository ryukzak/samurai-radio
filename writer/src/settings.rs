//! T2b: the watch worker's settings. `radio-writer settings --schema` prints the settings v1
//! descriptor (contracts/settings.v1.schema.json); the TUI writes `$RADIO_HOME/config/writer.toml`
//! and the worker reloads it when its mtime changes. Unknown keys are ignored, missing or
//! ill-typed keys take the default.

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
}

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
              "min": 0, "max": 100, "step": 5, "live": false, "help": "Events scoring below this are never announced. Merges score about 90, tags 75, new branches 50, worktrees 40, commit batches 20 to 30." },
            { "key": "intro_on_start", "label": "Station intro on start", "group": "Programme", "type": "bool", "default": d.intro_on_start,
              "live": false, "help": "Write the opening ident once when the worker starts, unless it is already queued or aired." },
            { "key": "target_seconds", "label": "News length", "group": "Programme", "type": "number", "default": d.target_seconds,
              "min": 8, "max": 40, "step": 1, "unit": "s", "live": false, "help": "Length of one news item read aloud; a roundup adds 5 s per extra item." },
            { "key": "use_claude", "label": "Words by Claude", "group": "Words", "type": "bool", "default": d.use_claude,
              "live": false, "help": "Write the words with the signed-in Claude Code CLI. Off = built-in templates (no network)." }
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
    let t: toml::Table = text.parse().map_err(|e: toml::de::Error| e.message().to_string())?;
    let mut s = base.clone();
    match t.get("repos") {
        Some(toml::Value::String(v)) => {
            s.repos = v.split(',').map(str::trim).filter(|x| !x.is_empty()).map(expand_home).collect();
        }
        Some(toml::Value::Array(a)) => {
            s.repos = a.iter().filter_map(|x| x.as_str()).map(str::trim).filter(|x| !x.is_empty()).map(expand_home).collect();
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
    Ok(s)
}

fn expand_home(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(rest),
        None => PathBuf::from(p),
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
        ConfigWatch { path, base, seen: None, first: true }
    }

    /// `Some(settings, note)` on the first call and whenever the file changed (or vanished).
    pub fn poll(&mut self) -> Option<(WatchSettings, String)> {
        let m = std::fs::metadata(&self.path).and_then(|m| m.modified()).ok();
        if !self.first && m == self.seen {
            return None;
        }
        self.first = false;
        self.seen = m;
        if m.is_none() {
            return Some((self.base.clone(), format!("no {}: defaults", self.path.display())));
        }
        match std::fs::read_to_string(&self.path).map_err(|e| e.to_string()).and_then(|t| parse(&t, &self.base)) {
            Ok(s) => Some((s, format!("settings loaded from {}", self.path.display()))),
            Err(e) => Some((self.base.clone(), format!("bad {} ({e}): defaults", self.path.display()))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_unknown_keys() {
        let d = WatchSettings::default();
        let s = parse("interval_seconds = 5\nwhatever = \"x\"\nuse_claude = \"yes\"\n", &d).unwrap();
        assert_eq!(s.interval_seconds, 5);
        assert!(s.use_claude, "ill-typed value keeps the default");
        assert_eq!(s.max_per_hour, d.max_per_hour);
        let s = parse("repos = \"/a, ~/b ,\"\ntarget_seconds = 12\nmin_score = 40.0", &d).unwrap();
        assert_eq!(s.repos.len(), 2);
        assert!(s.repos[1].ends_with("b") && s.repos[1].is_absolute());
        assert_eq!(s.target_seconds, 12.0);
        assert_eq!(s.min_score, 40);
        assert!(parse("not toml = = =", &d).is_err());
    }

    #[test]
    fn descriptor_keys_match_the_parser() {
        let d = descriptor();
        let keys: Vec<&str> = d["settings"].as_array().unwrap().iter().map(|s| s["key"].as_str().unwrap()).collect();
        for k in ["repos", "interval_seconds", "since_days", "max_per_hour", "min_score", "intro_on_start", "use_claude", "target_seconds"] {
            assert!(keys.contains(&k), "{k} missing");
        }
    }
}
