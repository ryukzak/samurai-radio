//! The `[writer]` settings. `radio-writer settings --schema` prints the settings v1 descriptor
//! (contracts/settings.v1.schema.json). Since T3b they live in `$RADIO_HOME/config.toml`
//! ([`crate::cfgfile`]); the old `config/writer.toml` is only read by the migration.
//! Absent keys take the default, unknown keys are warnings, a wrong type or range is an error.

use crate::lang::{self, Lang};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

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
    /// T3b: the repo weather report looks back this many hours.
    pub weather_window_hours: u32,
    /// T3c: a story younger than this many hours is told relative to the writing time ("twenty
    /// minutes ago"); older ones by the time of day or the day ("yesterday evening").
    pub relative_hours: f64,
    /// T3: when the daily retro is due (local "HH:MM"); used by later automation only.
    pub retro_daily_at: String,
    /// T3: weekday of the weekly retro (mon..sun); used by later automation only.
    pub retro_weekly_day: String,
    /// T3d: `[writer.people]`: spoken-name aliases and people never named on air.
    pub people: crate::people::PeopleCfg,
    /// R3: `[writer.llm]`: who writes the words (see [`WatchSettings::backend`]).
    pub llm: crate::llm::LlmCfg,
    /// Cast (docs/cast-design.md): speakers per slot, persona prompts, hand-offs, duets, and the
    /// script fields `speaker` / `voice` / `lines`. Off until the voice and the player read them.
    pub cast_emit: bool,
}

impl WatchSettings {
    /// Who writes the words: `[writer.llm] backend`, else templates under the old
    /// `use_claude = false`, else claude.
    pub fn backend(&self) -> crate::llm::Backend {
        self.llm.effective(self.use_claude)
    }

    /// Why the words are templates by configuration (`None`: a model writes them).
    pub fn template_reason(&self) -> Option<String> {
        self.llm.template_reason(self.use_claude)
    }

    /// The models to ask, in order (empty: templates).
    pub fn llms(&self) -> crate::llm::Chain {
        crate::llm::chain(self.backend(), &self.llm)
    }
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
            weather_window_hours: 6,
            relative_hours: crate::when::DEFAULT_RELATIVE_HOURS,
            retro_daily_at: "17:30".into(),
            retro_weekly_day: "fri".into(),
            people: Default::default(),
            llm: Default::default(),
            cast_emit: false,
        }
    }
}

/// The old `$RADIO_HOME/config/writer.toml` (before config.toml; read by the migration only).
pub fn old_config_path(home: &Path) -> PathBuf {
    home.join("config").join("writer.toml")
}

/// The settings v1 descriptor for the writer track.
pub fn descriptor() -> Value {
    let mut v = flat_descriptor();
    // CAL: `[writer.calendar]` keys (`calendar.<name>`); R3: `[writer.llm]` (`llm.<name>`).
    if let Some(a) = v["settings"].as_array_mut() {
        a.extend(crate::llm::config::descriptor_entries());
        a.extend(crate::calendar::config::descriptor_entries());
    }
    v
}

/// The flat `[writer]` keys of the descriptor.
fn flat_descriptor() -> Value {
    let d = WatchSettings::default();
    json!({
        "v": 1,
        "track": "writer",
        "title": "Writer (git news)",
        "settings": [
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
              "live": false, "help": "Write the words with the signed-in Claude Code CLI. Off = built-in templates (no network). The old switch: [writer.llm] backend, when set, wins over it." },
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
            { "key": "weather_window_hours", "label": "Repo weather looks back", "group": "Routine", "type": "number", "default": d.weather_window_hours,
              "min": 1, "max": 48, "step": 1, "unit": "h", "live": false, "help": "The weather in the repos (CI, pull requests, commits) covers this many hours: green builds are sunny, red ones storms." },
            { "key": "relative_hours", "label": "Relative times under", "group": "Words", "type": "number", "default": d.relative_hours,
              "min": 0, "max": 24, "step": 0.5, "unit": "h", "live": false, "help": "Every jingle says when its story happened. Younger than this: relative to the moment of writing (\"twenty minutes ago\"); older: the time of day or the day (\"at half past nine this morning\", \"yesterday evening\"). 0 = always the time of day." },
            { "key": "retro_daily_at", "label": "Daily retro at", "group": "Retro", "type": "text", "default": d.retro_daily_at,
              "live": false, "help": "Local time (HH:MM) of the look back at the day. Not automatic yet: run `radio-writer retro --period day` from the studio." },
            { "key": "retro_weekly_day", "label": "Weekly retro on", "group": "Retro", "type": "choice", "default": d.retro_weekly_day,
              "choices": WEEKDAYS, "live": false, "help": "Day of the look back at the week (at the daily retro time). Not automatic yet: run `radio-writer retro --period week`." },
            { "key": "cast_emit", "label": "Cast: named speakers", "group": "Words", "type": "bool", "default": d.cast_emit,
              "live": false, "help": "The two hosts of [station] (default Buster Hale and Viola Brandt) take turns, pass the microphone and share duets; scripts carry speaker, voice and lines. Needs a voice and a player that read them." }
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

/// What a `[writer]` key holds, and the hard range the worker accepts (wider than the TUI form's
/// range: tests use a 1 s scan interval). Out of range or of the wrong type = a bad file.
#[derive(Debug, Clone, Copy)]
enum KeyKind {
    Num(f64, f64),
    Bool,
    Text,
    TextOrList,
    Choice(&'static [&'static str]),
}

const KEYS: &[(&str, KeyKind)] = &[
    ("repos", KeyKind::TextOrList),
    ("interval_seconds", KeyKind::Num(1.0, 86_400.0)),
    ("since_days", KeyKind::Num(1.0, 365.0)),
    ("max_per_hour", KeyKind::Num(0.0, 1000.0)),
    ("min_score", KeyKind::Num(0.0, 100.0)),
    ("intro_on_start", KeyKind::Bool),
    ("use_claude", KeyKind::Bool),
    ("target_seconds", KeyKind::Num(5.0, 60.0)),
    ("languages", KeyKind::TextOrList),
    ("phrase_chance", KeyKind::Num(0.0, 1.0)),
    ("quiet_start", KeyKind::Bool),
    ("roundup_min_events", KeyKind::Num(1.0, 1000.0)),
    ("roundup_max_wait_minutes", KeyKind::Num(0.0, 10_080.0)),
    ("roundup_max_branches", KeyKind::Num(1.0, 100.0)),
    ("breaking_score", KeyKind::Num(0.0, 101.0)),
    ("weather_window_hours", KeyKind::Num(1.0, 168.0)),
    ("relative_hours", KeyKind::Num(0.0, 168.0)),
    ("retro_daily_at", KeyKind::Text),
    ("retro_weekly_day", KeyKind::Choice(&WEEKDAYS)),
    ("cast_emit", KeyKind::Bool),
];

/// Keys of the `[writer]` table that are sub-tables, not settings.
pub const SUBTABLES: [&str; 5] = ["repos", "sources", "people", "calendar", "llm"];

fn type_name(v: &toml::Value) -> &'static str {
    v.type_str()
}

/// `[writer.people]`: `aliases = { someone = "Sam" }` (or a sub-table) and
/// `never_name = ["someone@example.com"]`. Names come only from here and the data.
fn people_of(
    v: &toml::Value,
    warnings: &mut Vec<String>,
) -> Result<crate::people::PeopleCfg, String> {
    let t = v
        .as_table()
        .ok_or("writer.people: want a table ([writer.people])")?;
    let mut p = crate::people::PeopleCfg::default();
    for (k, v) in t {
        match k.as_str() {
            "aliases" => {
                let a = v
                    .as_table()
                    .ok_or("writer.people.aliases: want a table like { someone = \"Sam\" }")?;
                for (who, name) in a {
                    let name = name
                        .as_str()
                        .ok_or_else(|| format!("writer.people.aliases.{who}: want a string"))?;
                    p.aliases.push((who.clone(), name.to_string()));
                }
            }
            "never_name" => {
                let a = v
                    .as_array()
                    .filter(|a| a.iter().all(toml::Value::is_str))
                    .ok_or("writer.people.never_name: want a list of strings")?;
                p.never_name = a
                    .iter()
                    .filter_map(|x| x.as_str())
                    .map(|x| x.trim().to_string())
                    .filter(|x| !x.is_empty())
                    .collect();
            }
            _ => warnings.push(format!("writer.people.{k}: unknown key, ignored")),
        }
    }
    Ok(p)
}

/// Check one key: `Err` for a wrong type or an out-of-range value.
fn check(key: &str, kind: KeyKind, v: &toml::Value) -> Result<(), String> {
    let bad = |want: &str| Err(format!("writer.{key}: want {want}, got {}", type_name(v)));
    match kind {
        KeyKind::Num(lo, hi) => {
            let n = match v {
                toml::Value::Integer(i) => *i as f64,
                toml::Value::Float(f) if f.is_finite() => *f,
                _ => return bad("a number"),
            };
            if n < lo || n > hi {
                return Err(format!("writer.{key} = {n}: out of range ({lo} to {hi})"));
            }
        }
        KeyKind::Bool if !v.is_bool() => return bad("true or false"),
        KeyKind::Text if !v.is_str() => return bad("a string"),
        KeyKind::TextOrList => {
            let ok = v.is_str()
                || v.as_array()
                    .is_some_and(|a| a.iter().all(toml::Value::is_str));
            if !ok {
                return bad("a string or a list of strings");
            }
        }
        KeyKind::Choice(cs) => {
            let Some(s) = v.as_str() else {
                return bad("a string");
            };
            let s = s.trim().to_ascii_lowercase();
            if !cs.iter().any(|c| s.starts_with(c)) {
                return Err(format!(
                    "writer.{key} = {s:?}: want one of {}",
                    cs.join(", ")
                ));
            }
        }
        _ => {}
    }
    if key == "retro_daily_at" && v.as_str().and_then(parse_hhmm).is_none() {
        return Err(format!(
            "writer.{key}: want a local time HH:MM, e.g. \"17:30\""
        ));
    }
    Ok(())
}

fn strings(v: &toml::Value) -> Vec<String> {
    match v {
        toml::Value::String(s) => s.split(',').map(|x| x.trim().to_string()).collect(),
        toml::Value::Array(a) => a
            .iter()
            .filter_map(|x| x.as_str())
            .map(|x| x.trim().to_string())
            .collect(),
        _ => vec![],
    }
    .into_iter()
    .filter(|x| !x.is_empty())
    .collect()
}

/// Settings from the `[writer]` table: absent keys keep `base`'s value. A wrong type or an
/// out-of-range value is an error (the caller keeps its last good settings); unknown keys and
/// unknown language codes are warnings. Sub-tables (`repos`, `sources`) are skipped.
pub fn from_table(
    t: &toml::Table,
    base: &WatchSettings,
) -> Result<(WatchSettings, Vec<String>), String> {
    let mut warnings = Vec::new();
    for (k, v) in t {
        if SUBTABLES.contains(&k.as_str())
            && (v.is_table()
                || v.is_array()
                    && k == "repos"
                    && v.as_array()
                        .is_some_and(|a| a.iter().all(toml::Value::is_table)))
        {
            continue;
        }
        match KEYS.iter().find(|(n, _)| n == k) {
            Some((_, kind)) => check(k, *kind, v)?,
            None if k.starts_with("weather_") => warnings.push(format!(
                "writer.{k}: no longer used (the weather report is about the repos now); ignored"
            )),
            None => warnings.push(format!("writer.{k}: unknown key, ignored")),
        }
    }
    let mut s = base.clone();
    if let Some(p) = t.get("people") {
        s.people = people_of(p, &mut warnings)?;
    }
    if let Some(l) = t.get("llm").filter(|v| v.is_table()) {
        s.llm = crate::llm::config::from_value(l, &mut warnings)?;
    }
    if let Some(v) = t.get("repos").filter(|v| {
        v.is_str()
            || v.as_array()
                .is_some_and(|a| a.iter().all(toml::Value::is_str))
    }) {
        warnings.push(
            "writer.repos as a list of folders is the old form: use [[writer.repos]] entries with paths".into(),
        );
        s.repos = strings(v).iter().map(|p| expand_home(p)).collect();
    }
    if let Some(n) = num(t, "interval_seconds") {
        s.interval_seconds = n.round() as u64;
    }
    if let Some(n) = num(t, "since_days") {
        s.since_days = n.round() as u32;
    }
    if let Some(n) = num(t, "max_per_hour") {
        s.max_per_hour = n.round() as u32;
    }
    if let Some(n) = num(t, "min_score") {
        s.min_score = n.round() as u32;
    }
    if let Some(n) = num(t, "target_seconds") {
        s.target_seconds = n;
    }
    if let Some(b) = t.get("intro_on_start").and_then(|v| v.as_bool()) {
        s.intro_on_start = b;
    }
    if let Some(b) = t.get("use_claude").and_then(|v| v.as_bool()) {
        s.use_claude = b;
    }
    if let Some(v) = t.get("languages") {
        let (l, unknown) = lang::parse_languages(&strings(v).join(","));
        if !unknown.is_empty() {
            warnings.push(format!(
                "writer.languages: unknown code(s) {} ignored",
                unknown.join(", ")
            ));
        }
        s.languages = l;
    }
    if let Some(n) = num(t, "phrase_chance") {
        s.phrase_chance = n;
    }
    if let Some(b) = t.get("quiet_start").and_then(|v| v.as_bool()) {
        s.quiet_start = b;
    }
    if let Some(b) = t.get("cast_emit").and_then(|v| v.as_bool()) {
        s.cast_emit = b;
    }
    if let Some(n) = num(t, "roundup_min_events") {
        s.roundup_min_events = n.round() as usize;
    }
    if let Some(n) = num(t, "roundup_max_wait_minutes") {
        s.roundup_max_wait_minutes = n.round() as u32;
    }
    if let Some(n) = num(t, "roundup_max_branches") {
        s.roundup_max_branches = n.round() as usize;
    }
    if let Some(n) = num(t, "breaking_score") {
        s.breaking_score = n.round() as u32;
    }
    if let Some(n) = num(t, "weather_window_hours") {
        s.weather_window_hours = n.round() as u32;
    }
    if let Some(n) = num(t, "relative_hours") {
        s.relative_hours = n;
    }
    if let Some(v) = t.get("retro_daily_at").and_then(|v| v.as_str()) {
        s.retro_daily_at = v.trim().to_string();
    }
    if let Some(v) = t.get("retro_weekly_day").and_then(|v| v.as_str()) {
        let v = v.trim().to_ascii_lowercase();
        if let Some(d) = WEEKDAYS.iter().find(|d| v.starts_with(**d)) {
            s.retro_weekly_day = d.to_string();
        }
    }
    Ok((s, warnings))
}

/// [`from_table`] on the TOML text of a bare `[writer]` table (the old `config/writer.toml`).
pub fn parse(text: &str, base: &WatchSettings) -> Result<WatchSettings, String> {
    let t: toml::Table = text
        .parse()
        .map_err(|e: toml::de::Error| e.message().to_string())?;
    from_table(&t, base).map(|(s, _)| s)
}

/// "17:30" -> (17, 30).
pub fn parse_hhmm(s: &str) -> Option<(u32, u32)> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

/// `~/x` -> `$HOME/x`.
pub fn expand_home(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(rest),
        None if p == "~" => PathBuf::from(std::env::var("HOME").unwrap_or_default()),
        None => PathBuf::from(p),
    }
}

/// The settings once (for the one-shot commands), from `$RADIO_HOME/config.toml` `[writer]`:
/// defaults when the file is missing or bad (the problem goes to stderr).
pub fn load(home: &Path) -> WatchSettings {
    match crate::cfgfile::load(home) {
        Ok(l) => l.cfg.settings,
        Err(e) => {
            eprintln!("{e}; using default settings");
            WatchSettings::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_unknown_and_bad_keys() {
        let d = WatchSettings::default();
        let t: toml::Table =
            "interval_seconds = 5\nwhatever = \"x\"\nweather_city = \"Barcelona\"\n"
                .parse()
                .unwrap();
        let (s, w) = from_table(&t, &d).unwrap();
        assert_eq!(s.interval_seconds, 5);
        assert_eq!(s.max_per_hour, d.max_per_hour);
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(w[1].contains("unknown key") || w[0].contains("unknown key"));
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
        // Wrong type or out of range: an error, so the caller keeps its last good values.
        let e = parse("use_claude = \"yes\"", &d).unwrap_err();
        assert!(
            e.contains("writer.use_claude") && e.contains("true or false"),
            "{e}"
        );
        let e = parse("phrase_chance = 3", &d).unwrap_err();
        assert!(e.contains("out of range"), "{e}");
        assert!(parse("retro_daily_at = \"25:00\"", &d).is_err());
        assert!(parse("retro_weekly_day = \"someday\"", &d).is_err());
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
            "languages = \"es\"\nphrase_chance = 1\nquiet_start = false\nroundup_min_events = 2\nroundup_max_wait_minutes = 0\nroundup_max_branches = 2\n",
            &d,
        )
        .unwrap();
        assert_eq!(s.languages, [Lang::Es]);
        assert_eq!(s.phrase_chance, 1.0);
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
        assert_eq!(d.weather_window_hours, 6);
        assert_eq!(
            (d.retro_daily_at.as_str(), d.retro_weekly_day.as_str()),
            ("17:30", "fri")
        );
        let s = parse(
            "breaking_score = 101\nweather_window_hours = 12\nretro_daily_at = \"18:05\"\nretro_weekly_day = \"Thursday\"\n",
            &d,
        )
        .unwrap();
        assert_eq!(s.breaking_score, 101);
        assert_eq!(s.weather_window_hours, 12);
        assert_eq!(
            (s.retro_daily_at.as_str(), s.retro_weekly_day.as_str()),
            ("18:05", "thu")
        );
        assert!(parse("breaking_score = 200", &d).is_err());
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
            "weather_window_hours",
            "relative_hours",
            "retro_daily_at",
            "retro_weekly_day",
        ] {
            assert!(keys.contains(&k), "{k} missing");
        }
        // Every descriptor key is one the parser knows, and its default passes the check.
        for s in flat_descriptor()["settings"].as_array().unwrap() {
            let k = s["key"].as_str().unwrap();
            let (_, kind) = KEYS.iter().find(|(n, _)| *n == k).expect(k);
            let v: toml::Value = toml::Value::try_from(s["default"].clone()).unwrap();
            check(k, *kind, &v).unwrap();
        }
    }

    #[test]
    fn people_table() {
        let b = WatchSettings::default();
        let t: toml::Table =
            "[people]\naliases = { kenji_s = \"Ken\" }\nnever_name = [\"x@y.z\"]\nfoo = 1\n"
                .parse()
                .unwrap();
        let (s, w) = from_table(&t, &b).unwrap();
        assert_eq!(
            s.people.aliases,
            vec![("kenji_s".to_string(), "Ken".to_string())]
        );
        assert_eq!(s.people.never_name, vec!["x@y.z".to_string()]);
        assert_eq!(
            w,
            vec!["writer.people.foo: unknown key, ignored".to_string()]
        );
        let bad: toml::Table = "[people]\nnever_name = \"x\"\n".parse().unwrap();
        assert!(from_table(&bad, &b).is_err());
        let bad: toml::Table = "[people]\naliases = { a = 1 }\n".parse().unwrap();
        assert!(from_table(&bad, &b).is_err());
    }
}
