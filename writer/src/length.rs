//! R4: how long a jingle is: words per second, words for a length, the read-aloud estimate, and
//! every generator's default length (one place, so the desk, polish and the generators agree).

/// The announcer's pace.
pub const WORDS_PER_SECOND: f64 = 2.5;

/// A news bulletin (also `polish`'s default for news, roundups and asides).
pub const NEWS_SECONDS: f64 = 20.0;
/// A breaking bulletin, and one merge or tag after a restart.
pub const BREAKING_SECONDS: f64 = 18.0;
/// A look back at a day or a week.
pub const RETRO_SECONDS: f64 = 30.0;
/// A station ident or a time check.
pub const STATION_ID_SECONDS: f64 = 6.0;
/// Other station furniture (the closing's base).
pub const ROUTINE_SECONDS: f64 = 10.0;
/// The repo weather (polish's default; the generator sizes it to the repos).
pub const WEATHER_SECONDS: f64 = 20.0;
/// The longest roundup.
pub const ROUNDUP_MAX_SECONDS: f64 = 45.0;

/// At most this many words for `seconds` read aloud.
pub fn words_for(seconds: f64) -> usize {
    (seconds * WORDS_PER_SECOND).round() as usize
}

/// Seconds to read `words` words aloud, to one decimal.
pub fn seconds_for(words: usize) -> f64 {
    ((words as f64 / WORDS_PER_SECOND) * 10.0).round() / 10.0
}

/// Estimated seconds to read `text` aloud, to one decimal.
pub fn estimate_seconds(text: &str) -> f64 {
    seconds_for(text.split_whitespace().count())
}

/// The usual length of a jingle of this kind (the writer's own defaults).
pub fn default_target(kind: &str, routine: Option<&str>) -> f64 {
    match (kind, routine) {
        ("routine", Some("station_id" | "time_check")) | ("station_id", _) => STATION_ID_SECONDS,
        ("routine", Some("weather")) => WEATHER_SECONDS,
        ("routine", _) => ROUTINE_SECONDS,
        ("breaking", _) => BREAKING_SECONDS,
        ("retro", _) => RETRO_SECONDS,
        _ => NEWS_SECONDS,
    }
}

/// A roundup's length: `base` plus `per_item` seconds for each item after the first, at most
/// [`ROUNDUP_MAX_SECONDS`].
pub fn roundup(base: f64, per_item: f64, items: usize) -> f64 {
    (base + per_item * items.saturating_sub(1) as f64).min(ROUNDUP_MAX_SECONDS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_and_seconds() {
        assert_eq!(words_for(18.0), 45);
        assert_eq!(words_for(6.0), 15);
        assert_eq!(seconds_for(45), 18.0);
        assert_eq!(seconds_for(7), 2.8);
        assert_eq!(estimate_seconds("one two three four five"), 2.0);
    }

    #[test]
    fn roundups_grow_per_item_up_to_the_cap() {
        assert_eq!(roundup(18.0, 5.0, 1), 18.0);
        assert_eq!(roundup(18.0, 5.0, 3), 28.0);
        assert_eq!(roundup(20.0, 6.0, 9), ROUNDUP_MAX_SECONDS);
    }
}
