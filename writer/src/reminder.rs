//! CAL: the calendar reminder jingle (script v1, kind `routine`, `routine: "reminder"`, with
//! `event {}` and `air_hint {mode: "at"}`; contracts/README.md "Jingle kinds", fixture fx-009).
//!
//! "Attention, Samurai Radio listeners! Daily stand-up begins in five minutes, at half past
//! three, in the Kyoto room. Grab your coffee, folks!" Words by claude with a template fallback
//! (like the news); the clock time and the title (when it may be read) must survive verbatim.
//! A hidden title ([`crate::calendar::plan::on_air_title`]) is never put in the prompt.

use crate::calendar::plan::{ToLocal, Upcoming};
use crate::news::{Gen, Origin, ts, words_for};
use crate::routine::{NO_FLASH, spoken_time};
use crate::util::write_atomic;
use anyhow::Result;
use chrono::{DateTime, Timelike, Utc};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// A reminder airs ahead of the news queue: it is only true for a few minutes.
pub const PRIORITY_REMINDER: u32 = 70;
pub const TARGET_SECONDS: f64 = 12.0;

#[derive(Debug, Clone, Serialize)]
pub struct Source {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub title: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct EventRef {
    pub starts_at: String,
    pub ends_at: String,
    /// As read on air; absent when hidden (read_titles off or a deny word).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    pub calendar: String,
    pub uid: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AirHint {
    pub mode: &'static str,
    pub at: String,
}

/// script.v1 for a reminder (its own struct: the news [`crate::news::Script`] has no `event`
/// or `air_hint`).
#[derive(Debug, Clone, Serialize)]
pub struct ReminderScript {
    pub v: u32,
    pub id: String,
    pub kind: &'static str,
    pub routine: &'static str,
    pub priority: u32,
    pub created_at: String,
    pub expires_at: String,
    pub target_seconds: f64,
    pub text: String,
    pub sources: Vec<Source>,
    pub event: EventRef,
    pub air_hint: AirHint,
    /// Short human title for the studio; never read on air.
    pub title: String,
    pub origin: &'static str,
}

const NUMBERS: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

fn number(n: u32) -> String {
    match n {
        0..=19 => NUMBERS[n as usize].into(),
        20..=99 if n.is_multiple_of(10) => TENS[(n / 10) as usize].into(),
        20..=99 => format!("{}-{}", TENS[(n / 10) as usize], NUMBERS[(n % 10) as usize]),
        _ => n.to_string(),
    }
}

/// "in five minutes", "in a quarter of an hour", "any moment now".
pub fn in_minutes(m: i64) -> String {
    match m {
        i64::MIN..=0 => "any moment now".into(),
        1 => "in one minute".into(),
        15 => "in a quarter of an hour".into(),
        30 => "in half an hour".into(),
        45 => "in three quarters of an hour".into(),
        60 => "in an hour".into(),
        m => format!("in {} minutes", number(m as u32)),
    }
}

/// Whole minutes from `from` to the start, rounded to the nearest minute.
fn minutes_until(start: DateTime<Utc>, from: DateTime<Utc>) -> i64 {
    ((start - from).num_seconds() as f64 / 60.0).round() as i64
}

const SENDOFFS: [&str; 5] = [
    "Grab your coffee, folks!",
    "Finish that thought and make your way over!",
    "Straighten your tie, friends, and step right up!",
    "Wrap it up, ladies and gentlemen, the bell is about to ring!",
    "Don't keep them waiting now!",
];

fn pick<'a>(id: &str, from: &'a [&'a str]) -> &'a str {
    let h = Sha256::digest(id.as_bytes());
    from[h[0] as usize % from.len()]
}

/// The facts of one reminder, as said on air.
#[derive(Debug, Clone, PartialEq)]
pub struct Said {
    /// "Daily stand-up" or "a meeting".
    pub subject: String,
    /// "in five minutes" (from the airing time, or from now when that has passed).
    pub when: String,
    /// "half past three" (local wall clock, nearest five minutes).
    pub clock: String,
    /// "on the video line", "in the Kyoto room" or "".
    pub place: String,
}

pub fn said(u: &Upcoming, now: DateTime<Utc>, local: ToLocal) -> Said {
    let from = u.remind_at.max(now);
    let l = local(u.event.starts_at);
    Said {
        subject: u.title_on_air.clone().unwrap_or_else(|| "a meeting".into()),
        when: in_minutes(minutes_until(u.event.starts_at, from)),
        clock: spoken_time(l.hour(), l.minute()),
        place: u.place.spoken(),
    }
}

/// The template words.
pub fn template(u: &Upcoming, s: &Said) -> String {
    let subject = match &u.title_on_air {
        Some(t) => t.clone(),
        None => "Your next meeting".into(),
    };
    let place = if s.place.is_empty() {
        String::new()
    } else {
        format!(", {}", s.place)
    };
    let when = if s.when == "any moment now" {
        format!("begins any moment now, at {}", s.clock)
    } else {
        format!("begins {}, at {}", s.when, s.clock)
    };
    format!(
        "Attention, Samurai Radio listeners! {subject} {when}{place}. {}",
        pick(&u.id, &SENDOFFS)
    )
}

/// The claude prompt. A hidden title is never in it.
pub fn prompt(u: &Upcoming, s: &Said) -> String {
    let what = match &u.title_on_air {
        Some(t) => format!(
            "the meeting \"{t}\" begins {}, at {}. Say the meeting's name exactly as \"{t}\"",
            s.when, s.clock
        ),
        None => format!(
            "their next meeting begins {}, at {}. Call it simply \"a meeting\" or \"your next \
             meeting\"; do not invent a name or a topic for it",
            s.when, s.clock
        ),
    };
    let place = if s.place.is_empty() {
        "Do not mention where it is.".to_string()
    } else {
        format!("Mention that it is {}.", s.place)
    };
    format!(
        "Write a calendar reminder for Samurai Radio, at most {} words (about {} seconds read \
         aloud). Tell the listener that {what}, and say the time exactly as \"{}\". {place} A \
         friendly nudge to wrap up and get ready, in period style. {NO_FLASH}",
        words_for(TARGET_SECONDS),
        TARGET_SECONDS,
        s.clock
    )
}

/// The reminder script for one upcoming event (claude words, or the template).
pub fn script(
    g: &Gen,
    u: &Upcoming,
    now: DateTime<Utc>,
    local: ToLocal,
) -> (ReminderScript, Origin) {
    let s = said(u, now, local);
    let mut required: Vec<&str> = vec![s.clock.as_str()];
    if let Some(t) = &u.title_on_air {
        required.push(t.as_str());
    }
    let (text, origin) = g.text(
        &prompt(u, &s),
        TARGET_SECONDS,
        template(u, &s),
        None,
        &required,
    );
    let text = crate::news::no_flash(text);
    let e = &u.event;
    let title = match &u.title_on_air {
        Some(t) => format!("Reminder: {t}"),
        None => "Reminder: a meeting".into(),
    };
    let rs = ReminderScript {
        v: 1,
        id: u.id.clone(),
        kind: "routine",
        routine: "reminder",
        priority: PRIORITY_REMINDER,
        created_at: ts(now),
        expires_at: ts(e.starts_at),
        target_seconds: TARGET_SECONDS,
        text,
        sources: vec![Source {
            kind: "calendar",
            title: u
                .title_on_air
                .clone()
                .unwrap_or_else(|| "Calendar event".into()),
        }],
        event: EventRef {
            starts_at: ts(e.starts_at),
            ends_at: ts(e.ends_at),
            title: u.title_on_air.clone(),
            location: u.place.label(),
            calendar: e.calendar.clone(),
            uid: e.uid.clone(),
        },
        air_hint: AirHint {
            mode: "at",
            at: ts(u.remind_at),
        },
        title,
        origin: match origin {
            Origin::Claude => "claude",
            Origin::Template => "template",
        },
    };
    (rs, origin)
}

pub fn path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.script.json"))
}

pub fn write(dir: &Path, s: &ReminderScript) -> Result<PathBuf> {
    let p = path(dir, &s.id);
    let mut j = serde_json::to_string_pretty(s)?;
    j.push('\n');
    write_atomic(&p, j.as_bytes())?;
    Ok(p)
}

/// The reminder is already in the spool: written, voiced or aired.
pub fn present(home: &Path, id: &str) -> bool {
    path(&home.join("scripts"), id).exists()
        || home
            .join("segments")
            .join(format!("{id}.segment.json"))
            .exists()
        || home.join("aired").join(format!("{id}.aired.json")).exists()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::plan::{self, Place};
    use crate::calendar::{Availability, CalEvent, CalendarCfg};
    use chrono::{Duration, FixedOffset, NaiveDateTime, TimeZone};

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn utc(t: DateTime<Utc>) -> NaiveDateTime {
        t.naive_utc()
    }

    /// Europe/Madrid without a tz database: CET, CEST from 2027-03-28 01:00 UTC.
    fn madrid(t: DateTime<Utc>) -> NaiveDateTime {
        let dst = Utc.with_ymd_and_hms(2027, 3, 28, 1, 0, 0).unwrap();
        let h = if t >= dst { 2 } else { 1 };
        t.with_timezone(&FixedOffset::east_opt(h * 3600).unwrap())
            .naive_local()
    }

    fn up(title: &str, start: DateTime<Utc>, loc: Option<&str>, cfg: &CalendarCfg) -> Upcoming {
        let e = CalEvent {
            uid: "uid-1".into(),
            title: title.into(),
            starts_at: start,
            ends_at: start + Duration::minutes(30),
            all_day: false,
            location: loc.map(String::from),
            url: None,
            calendar: "me@health-samurai.io".into(),
            availability: Availability::Busy,
            declined: false,
            cancelled: false,
        };
        plan::plan(&[e], cfg, start - Duration::hours(1)).remove(0)
    }

    #[test]
    fn says_title_time_and_place() {
        let cfg = CalendarCfg::default();
        let u = up(
            "Daily stand-up",
            at("2026-12-18T15:30:00Z"),
            Some("Kyoto"),
            &cfg,
        );
        let s = said(&u, at("2026-12-18T15:00:00Z"), utc);
        assert_eq!(s.subject, "Daily stand-up");
        assert_eq!(s.when, "in five minutes");
        assert_eq!(s.clock, "half past three");
        assert_eq!(s.place, "in the Kyoto room");
        let t = template(&u, &s);
        assert!(
            t.starts_with("Attention, Samurai Radio listeners! Daily stand-up begins in five minutes, at half past three, in the Kyoto room."),
            "{t}"
        );
        // Written late (2 minutes before): the minutes count from now.
        let s = said(&u, at("2026-12-18T15:28:00Z"), utc);
        assert_eq!(s.when, "in two minutes");
    }

    #[test]
    fn hidden_titles_never_reach_the_text_or_the_prompt() {
        let cfg = CalendarCfg::default();
        let u = up(
            "Doctor: Dr. Smith",
            at("2026-12-18T15:30:00Z"),
            Some("https://meet.google.com/x"),
            &cfg,
        );
        assert_eq!(u.place, Place::Video);
        let s = said(&u, at("2026-12-18T15:00:00Z"), utc);
        for t in [template(&u, &s), prompt(&u, &s)] {
            assert!(!t.contains("Smith") && !t.contains("Doctor"), "{t}");
            assert!(t.contains("on the video line"), "{t}");
        }
        let g = Gen {
            offline: true,
            ..Default::default()
        };
        let (rs, _) = script(&g, &u, at("2026-12-18T15:00:00Z"), utc);
        let j = serde_json::to_string(&rs).unwrap();
        assert!(!j.contains("Smith") && !j.contains("Doctor"), "{j}");
        assert!(rs.text.contains("Your next meeting begins in five minutes"));
    }

    #[test]
    fn script_fields() {
        let cfg = CalendarCfg::default();
        let start = at("2026-12-18T15:30:00Z");
        let u = up("Daily stand-up", start, None, &cfg);
        let g = Gen {
            offline: true,
            ..Default::default()
        };
        let (rs, origin) = script(&g, &u, at("2026-12-18T15:12:00Z"), utc);
        assert_eq!(origin, Origin::Template);
        assert_eq!(rs.kind, "routine");
        assert_eq!(rs.routine, "reminder");
        assert_eq!(rs.priority, PRIORITY_REMINDER);
        assert_eq!(rs.expires_at, "2026-12-18T15:30:00Z");
        assert_eq!(rs.air_hint.mode, "at");
        assert_eq!(rs.air_hint.at, "2026-12-18T15:25:00Z");
        assert_eq!(rs.event.uid, "uid-1");
        assert_eq!(rs.event.title.as_deref(), Some("Daily stand-up"));
        assert_eq!(rs.id, u.id);
    }

    #[test]
    fn clock_follows_the_local_zone_across_midnight_and_dst() {
        let cfg = CalendarCfg {
            lead_minutes: 10,
            ..CalendarCfg::default()
        };
        // 23:55 UTC on the 18th = 00:55 CET on the 19th.
        let u = up("Night ops", at("2026-12-18T23:55:00Z"), None, &cfg);
        let s = said(&u, at("2026-12-18T23:00:00Z"), madrid);
        assert_eq!(s.clock, "five to one");
        assert_eq!(s.when, "in ten minutes");
        // 01:05 UTC on DST day = 03:05 CEST; 10 real minutes before, though the wall clock
        // read 01:55 CET then.
        let u = up("Early sync", at("2027-03-28T01:05:00Z"), None, &cfg);
        let s = said(&u, at("2027-03-28T00:00:00Z"), madrid);
        assert_eq!(s.clock, "five past three");
        assert_eq!(s.when, "in ten minutes");
        assert_eq!(madrid(u.remind_at).format("%H:%M").to_string(), "01:55");
    }

    #[test]
    fn minutes_words() {
        assert_eq!(in_minutes(5), "in five minutes");
        assert_eq!(in_minutes(1), "in one minute");
        assert_eq!(in_minutes(0), "any moment now");
        assert_eq!(in_minutes(15), "in a quarter of an hour");
        assert_eq!(in_minutes(23), "in twenty-three minutes");
        assert_eq!(in_minutes(40), "in forty minutes");
    }
}
