//! T3c: WHEN a story happened, in radio words (the user's ask: "add to the jingle the time, if
//! less than 4 hours -- relative").
//!
//! An event less than `relative_hours` (setting, default 4) before the moment of writing is told
//! relative to that moment: "just a few minutes ago", "twenty minutes ago", "about an hour and a
//! half ago". Older ones get the time of day or the day: "at half past nine this morning",
//! "yesterday evening", "on Tuesday afternoon", "last week, on Monday".
//!
//! The words are fixed at writing time. A voiced jingle may air later; refreshing the relative
//! words on air is a follow-up (see CHECKPOINT.md).

use crate::routine::spoken_time;
use chrono::{DateTime, Datelike, FixedOffset, Local, Offset, TimeZone, Timelike, Utc, Weekday};

/// Default of the `relative_hours` setting.
pub const DEFAULT_RELATIVE_HOURS: f64 = 4.0;

/// The moment of writing, the time zone of the listeners and the relative-words window.
#[derive(Debug, Clone, Copy)]
pub struct Clock {
    pub now: DateTime<Utc>,
    pub relative_hours: f64,
    pub tz: FixedOffset,
}

impl Clock {
    /// In the machine's local time zone.
    pub fn local(now: DateTime<Utc>, relative_hours: f64) -> Clock {
        let tz = Local.offset_from_utc_datetime(&now.naive_utc()).fix();
        Clock {
            now,
            relative_hours,
            tz,
        }
    }

    /// When `t` happened, as an adverbial phrase ("twenty minutes ago", "yesterday evening").
    pub fn say(&self, t: DateTime<Utc>) -> String {
        let secs = (self.now - t).num_seconds();
        if (secs as f64) < self.relative_hours * 3600.0 {
            relative(secs)
        } else {
            self.absolute(t)
        }
    }

    fn absolute(&self, t: DateTime<Utc>) -> String {
        let ev = t.with_timezone(&self.tz);
        let now = self.now.with_timezone(&self.tz);
        let days = (now.date_naive() - ev.date_naive()).num_days();
        let part = part_of_day(ev.hour());
        match days {
            i64::MIN..=0 => match spoken_time(ev.hour(), ev.minute()).as_str() {
                "twelve noon" => "at noon today".into(),
                "midnight" => "at midnight".into(),
                clock if part == "small hours" => format!("at {clock} in the small hours"),
                clock => format!("at {clock} this {part}"),
            },
            1 if part == "small hours" => "early yesterday morning".into(),
            1 => format!("yesterday {part}"),
            2..=6 if part == "small hours" => format!("early on {} morning", weekday(ev.weekday())),
            2..=6 => format!("on {} {part}", weekday(ev.weekday())),
            7..=13 => format!("last week, on {}", weekday(ev.weekday())),
            _ => format!(
                "on the {} of {}",
                ordinal(ev.day()),
                MONTHS[ev.month0() as usize]
            ),
        }
    }

    /// A clock reading for the prompt: "Friday 18 December 2026, 09:30".
    pub fn stamp(&self, t: DateTime<Utc>) -> String {
        t.with_timezone(&self.tz)
            .format("%A %-d %B %Y, %H:%M")
            .to_string()
    }

    /// The prompt line for one event: its time, the writing time, and the words to use.
    pub fn line(&self, t: DateTime<Utc>) -> String {
        format!(
            "It happened {} (event time {}; this is written at {}).",
            self.say(t),
            self.stamp(t),
            self.stamp(self.now)
        )
    }

    /// The rule for the prompt: say WHEN, relative under `relative_hours`, absolute beyond.
    pub fn rule(&self) -> String {
        format!(
            "Say WHEN it happened, in radio words: if it happened less than {} before the time of \
             writing, say it relative to now (\"just a few minutes ago\", \"twenty minutes ago\", \
             \"about an hour and a half ago\"); if it is older, give the time of day or the day \
             (\"at half past nine this morning\", \"yesterday evening\", \"on Tuesday\"). Use the \
             when-words given with each item (or a period equivalent with the same meaning); never \
             read out digits, dates or time zones.",
            hours_words(self.relative_hours)
        )
    }
}

/// "4 hours" -> "four hours", 1.5 -> "1.5 hours".
fn hours_words(h: f64) -> String {
    if h == 1.0 {
        "one hour".into()
    } else if h.fract() == 0.0 && h >= 0.0 {
        format!("{} hours", crate::speak::number(h as usize))
    } else {
        format!("{h} hours")
    }
}

/// Seconds ago -> "just a few minutes ago", "twenty minutes ago", "about two hours ago".
pub fn relative(secs: i64) -> String {
    let mins = secs.max(0) / 60;
    if mins < 2 {
        return "just a moment ago".into();
    }
    if mins < 13 {
        return "just a few minutes ago".into();
    }
    if mins < 53 {
        let m = ((mins + 2) / 5 * 5).clamp(15, 50);
        return match m {
            15 => "a quarter of an hour ago".into(),
            30 => "half an hour ago".into(),
            45 => "three quarters of an hour ago".into(),
            m => format!("{} minutes ago", MINUTES[(m / 5) as usize]),
        };
    }
    // Half hours, rounded: 2 = one hour, 3 = an hour and a half, ...
    let halves = ((mins + 15) / 30).max(2) as usize;
    let whole = halves / 2;
    match (whole, halves % 2 == 1) {
        (1, false) => "about an hour ago".into(),
        (1, true) => "about an hour and a half ago".into(),
        (w, false) => format!("about {} hours ago", crate::speak::number(w)),
        (w, true) => format!("about {} and a half hours ago", crate::speak::number(w)),
    }
}

const MINUTES: [&str; 11] = [
    "",
    "five",
    "ten",
    "fifteen",
    "twenty",
    "twenty-five",
    "thirty",
    "thirty-five",
    "forty",
    "forty-five",
    "fifty",
];

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

fn part_of_day(h: u32) -> &'static str {
    match h {
        0..=4 => "small hours",
        5..=11 => "morning",
        12..=17 => "afternoon",
        _ => "evening",
    }
}

fn weekday(d: Weekday) -> &'static str {
    match d {
        Weekday::Mon => "Monday",
        Weekday::Tue => "Tuesday",
        Weekday::Wed => "Wednesday",
        Weekday::Thu => "Thursday",
        Weekday::Fri => "Friday",
        Weekday::Sat => "Saturday",
        Weekday::Sun => "Sunday",
    }
}

fn ordinal(n: u32) -> String {
    const ONES: [&str; 20] = [
        "",
        "first",
        "second",
        "third",
        "fourth",
        "fifth",
        "sixth",
        "seventh",
        "eighth",
        "ninth",
        "tenth",
        "eleventh",
        "twelfth",
        "thirteenth",
        "fourteenth",
        "fifteenth",
        "sixteenth",
        "seventeenth",
        "eighteenth",
        "nineteenth",
    ];
    match n {
        1..=19 => ONES[n as usize].into(),
        20 => "twentieth".into(),
        21..=29 => format!("twenty-{}", ONES[(n - 20) as usize]),
        30 => "thirtieth".into(),
        _ => "thirty-first".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    /// Friday 18 December 2026, 14:00 in UTC+3.
    fn clock() -> Clock {
        let tz = FixedOffset::east_opt(3 * 3600).unwrap();
        let now = tz
            .with_ymd_and_hms(2026, 12, 18, 14, 0, 0)
            .unwrap()
            .with_timezone(&Utc);
        Clock {
            now,
            relative_hours: DEFAULT_RELATIVE_HOURS,
            tz,
        }
    }

    fn ago(c: &Clock, mins: i64) -> String {
        c.say(c.now - Duration::minutes(mins))
    }

    #[test]
    fn under_four_hours_is_relative() {
        let c = clock();
        assert_eq!(ago(&c, 0), "just a moment ago");
        assert_eq!(ago(&c, 4), "just a few minutes ago");
        assert_eq!(ago(&c, 10), "just a few minutes ago");
        assert_eq!(ago(&c, 20), "twenty minutes ago");
        assert_eq!(ago(&c, 31), "half an hour ago");
        assert_eq!(ago(&c, 60), "about an hour ago");
        assert_eq!(ago(&c, 90), "about an hour and a half ago");
        assert_eq!(ago(&c, 150), "about two and a half hours ago");
        assert_eq!(ago(&c, 3 * 60 + 59), "about four hours ago");
    }

    #[test]
    fn four_hours_and_more_is_absolute() {
        let c = clock();
        // 14:00 - 4h01 = 09:59 -> "ten o'clock" (rounded to five minutes).
        assert_eq!(ago(&c, 4 * 60 + 1), "at ten o'clock this morning");
        assert_eq!(ago(&c, 4 * 60 + 30), "at half past nine this morning");
        assert_eq!(ago(&c, 12 * 60), "at two o'clock in the small hours");
        // Yesterday 19:00, and 03:10.
        assert_eq!(ago(&c, 19 * 60), "yesterday evening");
        assert_eq!(ago(&c, 34 * 60 + 50), "early yesterday morning");
        // Tuesday 15 December, afternoon.
        assert_eq!(ago(&c, 3 * 24 * 60), "on Tuesday afternoon");
        // Last week: Friday 11 December.
        assert_eq!(ago(&c, 7 * 24 * 60), "last week, on Friday");
        assert_eq!(ago(&c, 30 * 24 * 60), "on the eighteenth of November");
    }

    #[test]
    fn the_window_is_a_setting() {
        let mut c = clock();
        c.relative_hours = 1.0;
        assert_eq!(ago(&c, 90), "at half past twelve this afternoon");
        c.relative_hours = 0.0;
        assert_eq!(ago(&c, 5), "at five to two this afternoon");
        c.relative_hours = 24.0;
        assert_eq!(ago(&c, 10 * 60), "about ten hours ago");
    }

    #[test]
    fn prompt_rule_and_line() {
        let c = clock();
        let r = c.rule();
        assert!(r.contains("less than four hours"), "{r}");
        assert!(r.contains("relative to now") && r.contains("yesterday evening"));
        let l = c.line(c.now - Duration::minutes(20));
        assert!(l.contains("twenty minutes ago"), "{l}");
        assert!(l.contains("Friday 18 December 2026, 13:40"), "{l}");
        assert!(
            l.contains("written at Friday 18 December 2026, 14:00"),
            "{l}"
        );
    }
}
