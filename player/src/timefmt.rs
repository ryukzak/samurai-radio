//! Time labels, one place for every screen and log line: a play position
//! ("1:04:07"), a duration in words ("3 min"), how far away or how long ago
//! a moment is ("in 12 min", "5 min ago"), and a wall-clock time ("09:12",
//! "yesterday 18:30").

use chrono::{DateTime, Local, TimeZone, Utc};

/// "1:04:07" / "4:05".
pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.).floor() as u64;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// "3 min", "40 s".
pub fn minutes_text(seconds: f64) -> String {
    if seconds >= 60. {
        format!("{} min", (seconds / 60.).round() as u64)
    } else {
        format!("{} s", seconds.round() as u64)
    }
}

/// "in 40 s", "in 12 min", "now": how far `at` is from `now` (live).
pub fn relative(at: DateTime<Local>, now: DateTime<Local>) -> String {
    let secs = (at - now).num_seconds();
    if secs <= 0 {
        "now".into()
    } else if secs < 60 {
        format!("in {secs} s")
    } else {
        format!("in {} min", (secs + 30) / 60)
    }
}

/// How long ago a jingle was written or voiced: relative while it is
/// fresh (under `relative_hours`: "just now", "12 min ago",
/// "2 h 05 min ago"; a time in the future is "just now"), then the clock
/// time ([`clock_time`]: "09:12", "yesterday 18:30", "Tue 09:10",
/// "Dec 8 09:10"). Computed at draw time, so it stays live.
pub fn written(at: DateTime<Utc>, now: DateTime<Local>, relative_hours: f64) -> String {
    let secs = (now.with_timezone(&Utc) - at).num_seconds().max(0);
    if secs < 60 {
        "just now".into()
    } else if (secs as f64) < relative_hours * 3600. && secs < 3600 {
        format!("{} min ago", secs / 60)
    } else if (secs as f64) < relative_hours * 3600. {
        format!("{} h {:02} min ago", secs / 3600, secs % 3600 / 60)
    } else {
        clock_time(at, now)
    }
}

/// The clock time of `at`: "09:12" today, "yesterday 18:30", "Tue 09:10"
/// within the week, "Dec 8 09:10" before that (or on a later day).
pub fn clock_time(at: DateTime<Utc>, now: DateTime<Local>) -> String {
    let at = at.with_timezone(&Local);
    match (now.date_naive() - at.date_naive()).num_days() {
        0 => at.format("%H:%M").to_string(),
        1 => at.format("yesterday %H:%M").to_string(),
        2..=6 => at.format("%a %H:%M").to_string(),
        _ => at.format("%b %-d %H:%M").to_string(),
    }
}

/// "14:05": the local wall-clock hour and minute of `at`.
pub fn hm<Tz: TimeZone>(at: DateTime<Tz>) -> String {
    at.with_timezone(&Local).format("%H:%M").to_string()
}

/// "14:05:09": the local wall-clock time of `at`, to the second.
pub fn hms<Tz: TimeZone>(at: DateTime<Tz>) -> String {
    at.with_timezone(&Local).format("%H:%M:%S").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clocks() {
        assert_eq!(clock(0.), "0:00");
        assert_eq!(clock(65.9), "1:05");
        assert_eq!(clock(3847.), "1:04:07");
        assert_eq!(clock(-3.), "0:00");
    }
}
