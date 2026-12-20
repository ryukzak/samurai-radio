//! W1: the writer's answers for the player's Writer desk: `kinds --json` (what can be written,
//! with priorities, expiries and lengths) and `measure --json` (how long a text reads on air).
//! No contract change: plain JSON on stdout, one `{"event":"done", ...}` line.

use crate::lang::Lang;
use crate::news::{
    KIND_BREAKING, KIND_NEWS, KIND_RETRO, KIND_ROUTINE, PRIORITY_BREAKING, PRIORITY_INTRO,
    PRIORITY_NEWS, PRIORITY_RETRO, PRIORITY_ROUTINE,
};
use crate::settings::WatchSettings;
use crate::speak::WORDS_PER_SECOND;
use serde_json::{Value, json};

/// Shortest and longest jingle the contract allows (script v1 `target_seconds`).
pub const MIN_SECONDS: f64 = 3.0;
pub const MAX_SECONDS: f64 = 180.0;
/// The voice's own pacing bound (voice/src/text.rs `max_frames_for`): about 15 characters a
/// second read aloud. Shown with the constants; the estimate uses [`WORDS_PER_SECOND`], the same
/// rate the writer's prompts and the player's gauge use.
pub const VOICE_CHARS_PER_SECOND: f64 = 15.0;

/// `measure --constants`.
pub fn constants() -> Value {
    json!({
        "words_per_second": WORDS_PER_SECOND,
        "voice_chars_per_second": VOICE_CHARS_PER_SECOND,
        "min_seconds": MIN_SECONDS,
        "max_seconds": MAX_SECONDS,
    })
}

/// `kinds --json`: every kind and routine the writer can make, as the CLI makes them.
pub fn kinds(s: &WatchSettings) -> Value {
    let routine = |name: &str, seconds: f64, expires: &str, priority: u32, command: &str| {
        json!({"routine": name, "default_seconds": seconds, "expires": expires,
               "priority": priority, "command": command})
    };
    let langs = s.languages.len() as f64;
    json!({
        "words_per_second": WORDS_PER_SECOND,
        "min_seconds": MIN_SECONDS,
        "max_seconds": MAX_SECONDS,
        "kinds": [
            {"kind": KIND_NEWS, "priority": PRIORITY_NEWS, "expires": "3d",
             "target_seconds": [8, 40], "default_seconds": s.target_seconds,
             "command": "git-news", "help": "One story from the git history (score under breaking_score)."},
            {"kind": KIND_BREAKING, "priority": PRIORITY_BREAKING, "expires": "3d",
             "target_seconds": [8, 40], "default_seconds": s.target_seconds,
             "command": "git-news", "breaking_score": s.breaking_score,
             "help": "A git story scoring at least breaking_score (fresh merges, release tags): airs first."},
            {"kind": KIND_RETRO, "priority": PRIORITY_RETRO, "expires": "1d (day) / 3d (week)",
             "target_seconds": [15, 60], "default_seconds": 30, "covers": ["day", "week"],
             "command": "retro --period day|week"},
            {"kind": KIND_ROUTINE, "priority": PRIORITY_ROUTINE, "command": "routine <name>",
             "routines": ["intro", "closing", "station_id", "time_check", "weather", "reminder"],
             "routine_details": [
                 routine("intro", 8.0 + 2.0 * langs, "365d", PRIORITY_INTRO, "intro"),
                 routine("closing", 10.0 + 2.0 * langs, "12h", PRIORITY_ROUTINE, "routine closing"),
                 routine("station_id", 6.0, "7d", PRIORITY_ROUTINE, "routine station-id"),
                 routine("time_check", 6.0, "20m", PRIORITY_ROUTINE, "routine time-check"),
                 routine("weather", 20.0, "3h", PRIORITY_ROUTINE, "routine weather"),
                 routine("reminder", crate::reminder::TARGET_SECONDS, "at the meeting start",
                         crate::reminder::PRIORITY_REMINDER, "reminder --next | --uid <uid>"),
             ]}
        ],
        "languages": s.languages.iter().map(|l| json!({"code": l.code(), "name": l.name()})).collect::<Vec<_>>(),
        "settings": {
            "use_claude": s.backend() == crate::llm::Backend::Claude,
            "words_by": s.backend().as_str(),
            "target_seconds": s.target_seconds,
            "since_days": s.since_days,
            "min_score": s.min_score,
            "phrase_chance": s.phrase_chance,
            "breaking_score": s.breaking_score,
            "relative_hours": s.relative_hours,
        },
    })
}

fn is_url(w: &str) -> bool {
    let w = w.to_ascii_lowercase();
    w.starts_with("http://") || w.starts_with("https://") || w.starts_with("www.")
}

/// Which language a word looks like: Cyrillic = ru, Spanish letters = es, else en.
fn lang_of(w: &str) -> &'static str {
    if w.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c)) {
        Lang::Ru.code()
    } else if w.chars().any(|c| "áéíóúñüÁÉÍÓÚÑÜ¿¡".contains(c)) {
        Lang::Es.code()
    } else {
        "en"
    }
}

/// A character the announcer cannot read aloud (emoji, arrows, symbols, CJK...).
fn unreadable(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_control() && !c.is_ascii_whitespace();
    }
    let latin = ('\u{00C0}'..='\u{024F}').contains(&c);
    let cyrillic = ('\u{0400}'..='\u{04FF}').contains(&c);
    let punct = "«»—–’‘“”…¿¡°€£".contains(c) || c == '\u{00A0}';
    !(latin || cyrillic || punct)
}

/// `measure --json`: words, read-aloud seconds (words / [`WORDS_PER_SECOND`], one decimal),
/// the target and how far over it, words per language, unreadable characters, links.
pub fn measure(text: &str, target_seconds: Option<f64>) -> Value {
    let words: Vec<&str> = text.split_whitespace().collect();
    let n = words.len();
    let seconds = crate::length::seconds_for(n);
    let mut langs = serde_json::Map::new();
    for code in ["en", "ru", "es"] {
        langs.insert(code.into(), json!(0));
    }
    for w in &words {
        if is_url(w) {
            continue;
        }
        let l = lang_of(w);
        let c = langs[l].as_u64().unwrap_or(0) + 1;
        langs.insert(l.into(), json!(c));
    }
    let bad: Vec<Value> = text
        .char_indices()
        .filter(|(_, c)| unreadable(*c))
        .take(50)
        .map(|(at, c)| json!({"at": text[..at].chars().count(), "text": c.to_string()}))
        .collect();
    let urls = words.iter().filter(|w| is_url(w)).count();
    let mut v = json!({
        "words": n,
        "chars": text.chars().count(),
        "seconds": seconds,
        "words_per_second": WORDS_PER_SECOND,
        "langs_found": langs,
        "unreadable": bad,
        "urls": urls,
    });
    if let Some(t) = target_seconds {
        v["target_seconds"] = json!(t);
        v["over_by"] = json!(((seconds - t) * 10.0).round() / 10.0);
        v["fits"] = json!(seconds <= t);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_words_seconds_languages_and_unreadables() {
        let v = measure(
            "Flash! The build is green → see https://x.io today. Добрый вечер, ¡hasta mañana!",
            Some(4.0),
        );
        assert_eq!(v["words"], 13);
        assert_eq!(v["seconds"], 5.2);
        assert_eq!(v["over_by"], 1.2);
        assert_eq!(v["fits"], false);
        assert_eq!(v["urls"], 1);
        assert_eq!(v["langs_found"]["ru"], 2);
        assert_eq!(v["langs_found"]["es"], 2);
        assert_eq!(v["unreadable"][0]["text"], "→");
        assert_eq!(v["unreadable"].as_array().unwrap().len(), 1);
        assert_eq!(constants()["words_per_second"], 2.5);
    }

    #[test]
    fn kinds_lists_every_kind_and_routine() {
        let v = kinds(&WatchSettings::default());
        let ks: Vec<&str> = v["kinds"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| k["kind"].as_str().unwrap())
            .collect();
        assert_eq!(ks, ["news", "breaking", "retro", "routine"]);
        assert_eq!(v["kinds"][3]["routines"].as_array().unwrap().len(), 6);
        assert_eq!(v["kinds"][3]["routines"][5], "reminder");
        let rem = &v["kinds"][3]["routine_details"][5];
        assert_eq!(rem["routine"], "reminder");
        assert_eq!(rem["priority"], crate::reminder::PRIORITY_REMINDER);
        assert!(v["kinds"][3].get("not_yet").is_none());
        assert_eq!(v["kinds"][1]["priority"], 90);
        assert_eq!(v["languages"][0]["code"], "ru");
    }
}
