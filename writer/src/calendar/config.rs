//! `[writer.calendar]` in `$RADIO_HOME/config.toml`: self-documenting like the rest of
//! `[writer]` (the descriptor entries below, keys `calendar.<name>`, give each key its comment and
//! the TUI its form). Absent keys = defaults; a wrong type or range = a bad file (the last good
//! settings stay); unknown keys = warnings.

use serde_json::{Value, json};

/// Default `match`: the user's Health Samurai work calendar (its title is the work e-mail).
pub const DEFAULT_MATCH: &str = "health-samurai.io";
pub const DEFAULT_DENY: [&str; 3] = ["private", "personal", "doctor"];

#[derive(Debug, Clone, PartialEq)]
pub struct CalendarCfg {
    pub enabled: bool,
    /// Calendar title substrings (case-insensitive); only these calendars are read.
    pub matches: Vec<String>,
    /// The reminder airs this many minutes before the start.
    pub lead_minutes: u32,
    /// Events this far ahead are listed (and watched for moves and cancellations).
    pub lookahead_hours: u32,
    pub skip_all_day: bool,
    pub skip_free: bool,
    pub skip_declined: bool,
    /// Say the event title on air (and send it to the local claude CLI). Off: "a meeting".
    pub read_titles: bool,
    /// A title containing one of these words is never read (nor sent to claude): "a meeting".
    pub deny_title_words: Vec<String>,
    /// How often the watch worker reads the calendar.
    pub poll_seconds: u64,
    /// Meetings you did not accept (answered "maybe", not answered, tentative):
    /// "mention" = said as "maybe", no silence and no reminder; "meeting" = like accepted
    /// ones; "skip" = left out.
    pub maybe: String,
    /// Calendars whose meeting titles are said (parts of calendar titles; `*` = all); the
    /// others' meetings are "a meeting".
    pub title_calendars: Vec<String>,
}

pub const MAYBE: [&str; 3] = ["mention", "meeting", "skip"];

impl Default for CalendarCfg {
    fn default() -> Self {
        CalendarCfg {
            enabled: true,
            matches: vec![DEFAULT_MATCH.into()],
            lead_minutes: 5,
            lookahead_hours: 12,
            skip_all_day: true,
            skip_free: true,
            skip_declined: true,
            read_titles: true,
            deny_title_words: DEFAULT_DENY.iter().map(|s| s.to_string()).collect(),
            poll_seconds: 60,
            maybe: "mention".into(),
            title_calendars: vec!["*".into()],
        }
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Bool,
    Num(f64, f64),
    List,
    Choice(&'static [&'static str]),
}

/// Every key with its hard range (wider than the form's: tests poll every second).
const KEYS: &[(&str, Kind)] = &[
    ("enabled", Kind::Bool),
    ("match", Kind::List),
    ("lead_minutes", Kind::Num(0.0, 120.0)),
    ("lookahead_hours", Kind::Num(1.0, 168.0)),
    ("skip_all_day", Kind::Bool),
    ("skip_free", Kind::Bool),
    ("skip_declined", Kind::Bool),
    ("read_titles", Kind::Bool),
    ("deny_title_words", Kind::List),
    ("poll_seconds", Kind::Num(1.0, 3600.0)),
    ("maybe", Kind::Choice(&MAYBE)),
    ("title_calendars", Kind::List),
];

/// A list key: a TOML list of strings, or one comma separated string (what the TUI form writes).
fn list(v: &toml::Value) -> Vec<String> {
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

fn num(v: &toml::Value) -> Option<f64> {
    match v {
        toml::Value::Integer(i) => Some(*i as f64),
        toml::Value::Float(f) if f.is_finite() => Some(*f),
        _ => None,
    }
}

/// `[writer.calendar]` from its TOML value. `Err` = a bad file; warnings for unknown keys.
pub fn from_value(v: &toml::Value, warnings: &mut Vec<String>) -> Result<CalendarCfg, String> {
    let Some(t) = v.as_table() else {
        return Err("writer.calendar: want a table".into());
    };
    let mut c = CalendarCfg::default();
    for (k, v) in t {
        let Some((_, kind)) = KEYS.iter().find(|(n, _)| n == k) else {
            warnings.push(format!("writer.calendar.{k}: unknown key, ignored"));
            continue;
        };
        let bad = |want: &str| {
            Err(format!(
                "writer.calendar.{k}: want {want}, got {}",
                v.type_str()
            ))
        };
        match kind {
            Kind::Bool => {
                let Some(b) = v.as_bool() else {
                    return bad("true or false");
                };
                match k.as_str() {
                    "enabled" => c.enabled = b,
                    "skip_all_day" => c.skip_all_day = b,
                    "skip_free" => c.skip_free = b,
                    "skip_declined" => c.skip_declined = b,
                    _ => c.read_titles = b,
                }
            }
            Kind::Num(lo, hi) => {
                let Some(n) = num(v) else {
                    return bad("a number");
                };
                if n < *lo || n > *hi {
                    return Err(format!(
                        "writer.calendar.{k} = {n}: out of range ({lo} to {hi})"
                    ));
                }
                let n = n.round();
                match k.as_str() {
                    "lead_minutes" => c.lead_minutes = n as u32,
                    "lookahead_hours" => c.lookahead_hours = n as u32,
                    _ => c.poll_seconds = n as u64,
                }
            }
            Kind::Choice(ok) => {
                match v.as_str().filter(|x| ok.contains(x)) {
                    Some(x) => c.maybe = x.to_string(),
                    None => return bad(&format!("one of {}", ok.join(", "))),
                }
            }
            Kind::List => {
                let ok = v.is_str()
                    || v.as_array()
                        .is_some_and(|a| a.iter().all(toml::Value::is_str));
                if !ok {
                    return bad("a list of strings (or one comma separated string)");
                }
                if k == "match" {
                    c.matches = list(v);
                } else if k == "title_calendars" {
                    c.title_calendars = list(v);
                } else {
                    c.deny_title_words = list(v).iter().map(|w| w.to_lowercase()).collect();
                }
            }
        }
    }
    if c.enabled && c.matches.is_empty() {
        warnings.push("writer.calendar.match is empty: no calendar is read".into());
    }
    Ok(c)
}

/// The descriptor entries (settings v1), keys `calendar.<name>`: the TUI writes them into
/// `[writer.calendar]`. Lists are `text` (comma separated) for the form.
pub fn descriptor_entries() -> Vec<Value> {
    let d = CalendarCfg::default();
    let g = "Calendar";
    vec![
        json!({ "key": "calendar.enabled", "label": "Calendar reminders", "group": g, "type": "bool", "default": d.enabled,
            "live": false, "help": "Read the work calendar (macOS Calendar, read-only) and write a reminder jingle a few minutes before each meeting. The first run asks macOS for permission once." }),
        json!({ "key": "calendar.match", "label": "Calendars to read", "group": g, "type": "text", "default": d.matches.join(", "),
            "live": false, "help": "Comma separated parts of calendar titles (case-insensitive); ONLY these calendars are read; * reads every calendar. List them with `radio-writer calendar --calendars`." }),
        json!({ "key": "calendar.lead_minutes", "label": "Remind before", "group": g, "type": "number", "default": d.lead_minutes,
            "min": 1, "max": 60, "step": 1, "unit": "min", "live": false, "help": "The reminder airs at the first break this many minutes before the meeting starts; it expires when the meeting starts." }),
        json!({ "key": "calendar.lookahead_hours", "label": "Look ahead", "group": g, "type": "number", "default": d.lookahead_hours,
            "min": 1, "max": 48, "step": 1, "unit": "h", "live": false, "help": "Meetings this far ahead are listed and watched for moves and cancellations." }),
        json!({ "key": "calendar.skip_all_day", "label": "Skip all-day events", "group": g, "type": "bool", "default": d.skip_all_day,
            "live": false, "help": "No reminder for all-day entries (days off, holidays)." }),
        json!({ "key": "calendar.skip_free", "label": "Skip free time", "group": g, "type": "bool", "default": d.skip_free,
            "live": false, "help": "No reminder for events marked as free (availability: free)." }),
        json!({ "key": "calendar.skip_declined", "label": "Skip declined", "group": g, "type": "bool", "default": d.skip_declined,
            "live": false, "help": "No reminder for meetings you declined." }),
        json!({ "key": "calendar.read_titles", "label": "Read meeting titles", "group": g, "type": "bool", "default": d.read_titles,
            "live": false, "help": "Say the meeting title on air (it is also sent to the local Claude CLI to write the words). Off = \"a meeting\", and the title never leaves the Mac." }),
        json!({ "key": "calendar.deny_title_words", "label": "Never read titles with", "group": g, "type": "text", "default": d.deny_title_words.join(", "),
            "live": false, "help": "Comma separated words; a title containing one is never read or sent anywhere: the announcer says \"a meeting\"." }),
        json!({ "key": "calendar.poll_seconds", "label": "Check the calendar every", "group": g, "type": "number", "default": d.poll_seconds,
            "min": 10, "max": 600, "step": 10, "unit": "s", "live": false, "help": "How often the watch worker reads the calendar." }),
        json!({ "key": "calendar.title_calendars", "label": "Read titles from", "group": g, "type": "text", "default": d.title_calendars.join(", "),
            "live": false, "help": "Comma separated parts of calendar titles (case-insensitive) whose meeting titles are said on air; * = every calendar. Meetings from other calendars are \"a meeting\"." }),
        json!({ "key": "calendar.maybe", "label": "Meetings not accepted", "group": g, "type": "choice", "default": d.maybe,
            "choices": MAYBE, "live": false, "help": "Meetings you answered \"maybe\" or did not answer yet: mention = said as \"maybe\" (no silence, no reminder); meeting = like accepted ones; skip = left out." }),
    ]
}

/// A TOML value for a descriptor default; the list keys as lists.
fn toml_default(key: &str, d: &Value) -> String {
    if key == "match" || key == "deny_title_words" || key == "title_calendars" {
        let items: Vec<toml::Value> = d
            .as_str()
            .unwrap_or("")
            .split(',')
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(|s| toml::Value::String(s.into()))
            .collect();
        return toml::Value::Array(items).to_string();
    }
    match d {
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => toml::Value::String(s.clone()).to_string(),
        other => other.to_string(),
    }
}

pub const SECTION_COMMENT: &str = "# Calendar reminders: a jingle a few minutes before each meeting of the work calendar\n\
# (macOS Calendar, read-only; `radio-writer calendar` lists what is coming).\n";

/// The self-documented `[writer.calendar]` table: every key commented out at its default.
pub fn section_text() -> String {
    let mut s = String::from(SECTION_COMMENT);
    s.push_str("[writer.calendar]\n");
    for d in descriptor_entries() {
        let key = d["key"].as_str().unwrap_or("");
        let k = key.trim_start_matches("calendar.");
        s.push_str(&crate::cfgfile::key_comment(&d));
        s.push('\n');
        s.push_str(&format!("# {k} = {}\n", toml_default(k, &d["default"])));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> (Result<CalendarCfg, String>, Vec<String>) {
        let t: toml::Table = s.parse().unwrap();
        let mut w = vec![];
        let r = from_value(&toml::Value::Table(t), &mut w);
        (r, w)
    }

    #[test]
    fn defaults_and_overrides() {
        let (c, w) = parse("");
        assert_eq!(c.unwrap(), CalendarCfg::default());
        assert!(w.is_empty());
        let (c, w) = parse(
            "match = \"Work, team\"\nlead_minutes = 10\nread_titles = false\ndeny_title_words = [\"Secret\"]\nfoo = 1",
        );
        let c = c.unwrap();
        assert_eq!(c.matches, ["Work", "team"]);
        assert_eq!(c.lead_minutes, 10);
        assert!(!c.read_titles);
        assert_eq!(c.deny_title_words, ["secret"]);
        assert_eq!(w, ["writer.calendar.foo: unknown key, ignored"]);
        assert!(parse("lead_minutes = 500").0.is_err());
        assert!(parse("enabled = 1").0.is_err());
        assert!(parse("match = [1]").0.is_err());
    }

    #[test]
    fn section_is_documented_and_parses_to_defaults() {
        let s = section_text();
        assert!(s.contains("# match = [\"health-samurai.io\"]"), "{s}");
        assert!(s.contains("# deny_title_words = [\"private\", \"personal\", \"doctor\"]"));
        assert!(s.contains("# Remind before: "));
        let t: toml::Table = s.parse().unwrap();
        let c = from_value(&t["writer"]["calendar"], &mut vec![]).unwrap();
        assert_eq!(c, CalendarCfg::default());
        // Every descriptor default passes the parser.
        for d in descriptor_entries() {
            let k = d["key"].as_str().unwrap().trim_start_matches("calendar.");
            let text = format!("{k} = {}", toml_default(k, &d["default"]));
            assert!(parse(&text).0.is_ok(), "{text}");
        }
    }
}
