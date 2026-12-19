//! T3: routine jingles, the station furniture (kind `routine`, contracts/README.md "Jingle kinds"):
//! intro, closing, station id and time check (the weather in the repos is [`crate::weather`]).
//! Words by claude with a template fallback, like the news; fixed facts (greetings, the time) must
//! survive verbatim, and none of them opens with "Flash" (that is for the news).

use crate::lang::DayPart;
use crate::news::{
    self, Byline, Gen, KIND_ROUTINE, PRIORITY_ROUTINE, Script, Source, Words, ts, words_for,
};
use crate::speak;
use chrono::{DateTime, Duration, Local, Timelike, Utc};

/// Which piece of station furniture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Routine {
    Intro,
    Closing,
    StationId,
    TimeCheck,
    Weather,
}

impl Routine {
    /// The contract's `routine` value.
    pub fn as_str(self) -> &'static str {
        match self {
            Routine::Intro => "intro",
            Routine::Closing => "closing",
            Routine::StationId => "station_id",
            Routine::TimeCheck => "time_check",
            Routine::Weather => "weather",
        }
    }
}

/// Routine and retro copy is station furniture, not a bulletin.
pub const NO_FLASH: &str = "Do not open with \"Flash\" or \"This just in\": this is not news.";

fn local_part(now: DateTime<Utc>) -> DayPart {
    DayPart::of_hour(now.with_timezone(&Local).hour())
}

#[allow(clippy::too_many_arguments)]
fn routine_script(
    w: &Words,
    id: String,
    r: Routine,
    now: DateTime<Utc>,
    expires: Duration,
    target: f64,
    title: &str,
    headline: &str,
) -> Script {
    let text = news::no_flash(w.text.clone());
    Script {
        v: 1,
        id,
        kind: KIND_ROUTINE.into(),
        priority: PRIORITY_ROUTINE,
        created_at: ts(now),
        expires_at: ts(now + expires),
        target_seconds: target,
        text,
        sources: vec![Source {
            kind: "station".into(),
            title: title.into(),
        }],
        routine: Some(r.as_str().into()),
        covers: None,
        air_asap: false,
        origin: None,
        title: w.headline(headline),
    }
}

/// `routine-<what>-<local stamp>`: one per day (closing), hour (weather) or minute.
fn routine_id(r: Routine, now: DateTime<Utc>) -> String {
    let l = now.with_timezone(&Local);
    let stamp = match r {
        Routine::Closing => l.format("%Y%m%d").to_string(),
        Routine::Weather => l.format("%Y%m%d-%H").to_string(),
        _ => l.format("%Y%m%d-%H%M").to_string(),
    };
    format!("routine-{}-{stamp}", r.as_str().replace('_', "-"))
}

// ---------------------------------------------------------------- closing

pub fn closing(g: &Gen, now: DateTime<Utc>) -> (Script, Byline) {
    closing_at(g, now, local_part(now))
}

/// End-of-day sign-off; the farewells follow the part of the day ("Спокойной ночи, друзья!",
/// "¡Buenas noches, amigos!" in the evening).
pub fn closing_at(g: &Gen, now: DateTime<Utc>, part: DayPart) -> (Script, Byline) {
    let target = crate::length::ROUTINE_SECONDS + 2.0 * g.languages.len() as f64;
    let farewells: Vec<&str> = g.languages.iter().map(|l| l.farewell(part)).collect();
    let mut prompt = format!(
        "Write the closing sign-off that ends Samurai Radio's broadcast day, about {} words ({} \
         seconds read aloud). Thank the listeners and say the Samurai workshop is closing its \
         doors for the day; open or close with \"{}\" or similar; say \"this is Samurai Radio, \
         signing off\". {NO_FLASH}",
        words_for(target),
        target,
        part.english_farewell(),
    );
    if !farewells.is_empty() {
        let names: Vec<String> = g.languages.iter().map(|l| l.name().to_string()).collect();
        prompt.push_str(&format!(
            " Bid farewell to the team's {} speakers with exactly these words, copied verbatim and \
             in this order, nothing else in those languages: {}.",
            speak::join_and(&names),
            farewells
                .iter()
                .map(|f| format!("\"{f}\""))
                .collect::<Vec<_>>()
                .join(" ")
        ));
    }
    let mut fallback = format!(
        "{} That brings our broadcast day to a close here at the Samurai workshop. Thank you for \
         listening.",
        part.english_farewell()
    );
    for f in &farewells {
        fallback.push(' ');
        fallback.push_str(f);
    }
    fallback.push_str(" ... This is Samurai Radio, signing off.");
    let w = g.text(&prompt, target, fallback, None, &farewells);
    let s = routine_script(
        &w,
        routine_id(Routine::Closing, now),
        Routine::Closing,
        now,
        Duration::hours(12),
        target,
        "Closing",
        "Samurai Radio signs off for the day",
    );
    (s, w.byline())
}

// ---------------------------------------------------------------- station id

pub fn station_id(g: &Gen, now: DateTime<Utc>) -> (Script, Byline) {
    let target = crate::length::STATION_ID_SECONDS;
    let prompt = format!(
        "Write a short station identification for Samurai Radio, at most {} words (about {} \
         seconds read aloud): say \"Samurai Radio\" and that it broadcasts from the Health Samurai \
         workshop. One or two sentences, no news. {NO_FLASH}",
        words_for(target),
        target
    );
    let w = g.text(
        &prompt,
        target,
        "You are listening to Samurai Radio ... broadcasting from the Health Samurai workshop."
            .into(),
        None,
        &["Samurai Radio"],
    );
    let s = routine_script(
        &w,
        routine_id(Routine::StationId, now),
        Routine::StationId,
        now,
        Duration::days(7),
        target,
        "Station ident",
        "You are tuned to Samurai Radio",
    );
    (s, w.byline())
}

// ---------------------------------------------------------------- time check

const HOURS: [&str; 12] = [
    "twelve", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
    "eleven",
];

/// A local clock time as a 1930s announcer says it, to the nearest five minutes:
/// 15:00 "three o'clock", 15:30 "half past three", 15:45 "a quarter to four",
/// 15:20 "twenty past three", 12:00 "twelve noon", 0:00 "midnight".
pub fn spoken_time(h: u32, m: u32) -> String {
    let total = (h * 60 + m + 2) / 5 * 5 % (24 * 60);
    let (h, m) = (total / 60, total % 60);
    let hour = |h: u32| HOURS[(h % 12) as usize];
    let mins = |n: u32| match n {
        5 => "five",
        10 => "ten",
        15 => "a quarter",
        20 => "twenty",
        25 => "twenty-five",
        _ => "half",
    };
    match m {
        0 if h == 12 => "twelve noon".into(),
        0 if h == 0 => "midnight".into(),
        0 => format!("{} o'clock", hour(h)),
        1..=30 => format!("{} past {}", mins(m), hour(h)),
        _ => format!("{} to {}", mins(60 - m), hour(h + 1)),
    }
}

pub fn time_check(g: &Gen, now: DateTime<Utc>) -> (Script, Byline) {
    let l = now.with_timezone(&Local);
    time_check_at(g, now, l.hour(), l.minute())
}

/// "It's three o'clock at Health Samurai ..." for the given local time.
pub fn time_check_at(g: &Gen, now: DateTime<Utc>, h: u32, m: u32) -> (Script, Byline) {
    let target = crate::length::STATION_ID_SECONDS;
    let t = spoken_time(h, m);
    let prompt = format!(
        "Write a time check for Samurai Radio, at most {} words (about {} seconds read aloud), in \
         the style of \"It's {t} at Health Samurai\". Say the time exactly as \"{t}\", mention \
         Health Samurai, and hand back to the music. {NO_FLASH}",
        words_for(target),
        target
    );
    let w = g.text(
        &prompt,
        target,
        format!("It's {t} at Health Samurai ... and you are listening to Samurai Radio."),
        None,
        &[t.as_str()],
    );
    let s = routine_script(
        &w,
        routine_id(Routine::TimeCheck, now),
        Routine::TimeCheck,
        now,
        // A time check is only true for a few minutes.
        Duration::minutes(20),
        target,
        "Time check",
        &format!("Time check: {t} at Health Samurai"),
    );
    (s, w.byline())
}

/// One routine jingle (the weather needs the repos first: see [`crate::weather`]).
pub fn routine(g: &Gen, r: Routine, now: DateTime<Utc>) -> (Script, Byline) {
    match r {
        Routine::Intro => news::intro(g, now),
        Routine::Closing => closing(g, now),
        Routine::StationId => station_id(g, now),
        Routine::TimeCheck => time_check(g, now),
        Routine::Weather => unreachable!("the repo weather needs its repos: call weather::script"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_said_like_a_clock() {
        assert_eq!(spoken_time(15, 0), "three o'clock");
        assert_eq!(spoken_time(15, 1), "three o'clock");
        assert_eq!(spoken_time(14, 58), "three o'clock");
        assert_eq!(spoken_time(15, 30), "half past three");
        assert_eq!(spoken_time(15, 15), "a quarter past three");
        assert_eq!(spoken_time(15, 45), "a quarter to four");
        assert_eq!(spoken_time(9, 20), "twenty past nine");
        assert_eq!(spoken_time(9, 35), "twenty-five to ten");
        assert_eq!(spoken_time(11, 58), "twelve noon");
        assert_eq!(spoken_time(23, 59), "midnight");
        assert_eq!(spoken_time(0, 10), "ten past twelve");
        assert_eq!(spoken_time(23, 50), "ten to twelve");
    }
}
