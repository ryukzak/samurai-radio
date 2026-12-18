//! T3: routine jingles, the station furniture (kind `routine`, contracts/README.md "Jingle kinds"):
//! intro, closing, station id, time check and weather. Words by claude with a template fallback,
//! like the news; fixed facts (greetings, the time, the city) must survive verbatim.

use crate::lang::DayPart;
use crate::news::{
    self, Gen, KIND_ROUTINE, Origin, PRIORITY_ROUTINE, Script, Source, ts, words_for,
};
use crate::speak;
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Duration, Local, Timelike, Utc};
use serde_json::Value;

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

fn local_part(now: DateTime<Utc>) -> DayPart {
    DayPart::of_hour(now.with_timezone(&Local).hour())
}

fn routine_script(
    id: String,
    r: Routine,
    now: DateTime<Utc>,
    expires: Duration,
    target: f64,
    text: String,
    title: &str,
) -> Script {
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

pub fn closing(g: &Gen, now: DateTime<Utc>) -> (Script, Origin) {
    closing_at(g, now, local_part(now))
}

/// End-of-day sign-off; the farewells follow the part of the day ("Спокойной ночи, друзья!",
/// "¡Buenas noches, amigos!" in the evening).
pub fn closing_at(g: &Gen, now: DateTime<Utc>, part: DayPart) -> (Script, Origin) {
    let target = 10.0 + 2.0 * g.languages.len() as f64;
    let farewells: Vec<&str> = g.languages.iter().map(|l| l.farewell(part)).collect();
    let mut prompt = format!(
        "Write the closing sign-off that ends Samurai Radio's broadcast day, about {} words ({} \
         seconds read aloud). Thank the listeners and say the Samurai workshop is closing its \
         doors for the day; open or close with \"{}\" or similar; say \"this is Samurai Radio, \
         signing off\".",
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
    let (text, origin) = g.text(&prompt, target, fallback, None, &farewells);
    let s = routine_script(
        routine_id(Routine::Closing, now),
        Routine::Closing,
        now,
        Duration::hours(12),
        target,
        text,
        "Closing",
    );
    (s, origin)
}

// ---------------------------------------------------------------- station id

pub fn station_id(g: &Gen, now: DateTime<Utc>) -> (Script, Origin) {
    let target = 6.0;
    let prompt = format!(
        "Write a short station identification for Samurai Radio, at most {} words (about {} \
         seconds read aloud): say \"Samurai Radio\" and that it broadcasts from the Health Samurai \
         workshop. One or two sentences, no news.",
        words_for(target),
        target
    );
    let (text, origin) = g.text(
        &prompt,
        target,
        "You are listening to Samurai Radio ... broadcasting from the Health Samurai workshop."
            .into(),
        None,
        &["Samurai Radio"],
    );
    let s = routine_script(
        routine_id(Routine::StationId, now),
        Routine::StationId,
        now,
        Duration::days(7),
        target,
        text,
        "Station ident",
    );
    (s, origin)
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

pub fn time_check(g: &Gen, now: DateTime<Utc>) -> (Script, Origin) {
    let l = now.with_timezone(&Local);
    time_check_at(g, now, l.hour(), l.minute())
}

/// "It's three o'clock at Health Samurai ..." for the given local time.
pub fn time_check_at(g: &Gen, now: DateTime<Utc>, h: u32, m: u32) -> (Script, Origin) {
    let target = 6.0;
    let t = spoken_time(h, m);
    let prompt = format!(
        "Write a time check for Samurai Radio, at most {} words (about {} seconds read aloud), in \
         the style of \"It's {t} at Health Samurai\". Say the time exactly as \"{t}\", mention \
         Health Samurai, and hand back to the music.",
        words_for(target),
        target
    );
    let (text, origin) = g.text(
        &prompt,
        target,
        format!("It's {t} at Health Samurai ... and you are listening to Samurai Radio."),
        None,
        &[t.as_str()],
    );
    let s = routine_script(
        routine_id(Routine::TimeCheck, now),
        Routine::TimeCheck,
        now,
        // A time check is only true for a few minutes.
        Duration::minutes(20),
        target,
        text,
        "Time check",
    );
    (s, origin)
}

// ---------------------------------------------------------------- weather (Open-Meteo)

/// Today's weather from an Open-Meteo forecast response.
#[derive(Debug, Clone, PartialEq)]
pub struct Weather {
    pub temp: f64,
    pub code: u32,
    pub wind_kmh: f64,
    pub max: Option<f64>,
    pub min: Option<f64>,
}

/// Open-Meteo forecast URL (free, no key): current conditions and today's high and low.
pub fn open_meteo_url(lat: f64, lon: f64) -> String {
    format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.4}&longitude={lon:.4}\
         &current=temperature_2m,weather_code,wind_speed_10m\
         &daily=temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=1"
    )
}

/// Fetch the forecast JSON (one GET, 15 s timeout).
pub fn fetch_open_meteo(lat: f64, lon: f64) -> Result<String> {
    let url = open_meteo_url(lat, lon);
    ureq::get(&url)
        .timeout(std::time::Duration::from_secs(15))
        .call()
        .with_context(|| format!("GET {url}"))?
        .into_string()
        .context("read the Open-Meteo reply")
}

pub fn parse_open_meteo(json: &str) -> Result<Weather> {
    let v: Value = serde_json::from_str(json).context("Open-Meteo reply is not JSON")?;
    let cur = &v["current"];
    let Some(temp) = cur["temperature_2m"].as_f64() else {
        bail!("Open-Meteo reply has no current.temperature_2m");
    };
    let first = |k: &str| v["daily"][k].get(0).and_then(Value::as_f64);
    Ok(Weather {
        temp,
        code: cur["weather_code"].as_u64().unwrap_or(0) as u32,
        wind_kmh: cur["wind_speed_10m"].as_f64().unwrap_or(0.0),
        max: first("temperature_2m_max"),
        min: first("temperature_2m_min"),
    })
}

/// WMO weather code -> plain words.
pub fn describe(code: u32) -> &'static str {
    match code {
        0 => "clear skies",
        1 => "mainly clear skies",
        2 => "a few clouds",
        3 => "overcast skies",
        45 | 48 => "fog",
        51..=57 => "a light drizzle",
        61 | 80 => "light rain",
        63 | 81 => "rain",
        65 | 82 => "heavy rain",
        66 | 67 => "freezing rain",
        71 | 85 => "light snow",
        73 => "snow",
        75 | 86 => "heavy snow",
        77 => "snow grains",
        95 => "thunderstorms",
        96 | 99 => "thunderstorms with hail",
        _ => "changeable weather",
    }
}

/// "12 degrees", "minus 3 degrees", "1 degree" (Celsius, rounded).
pub fn degrees(t: f64) -> String {
    let n = t.round() as i64;
    let unit = if n.abs() == 1 { "degree" } else { "degrees" };
    if n < 0 {
        format!("minus {} {unit}", -n)
    } else {
        format!("{n} {unit}")
    }
}

/// The facts the announcer reads, in one plain sentence.
pub fn weather_facts(w: &Weather, city: &str) -> String {
    let place = if city.is_empty() {
        "here at the workshop".to_string()
    } else {
        format!("in {city}")
    };
    let mut s = format!("{place}: {}, {} Celsius", describe(w.code), degrees(w.temp));
    if let (Some(hi), Some(lo)) = (w.max, w.min) {
        s.push_str(&format!(
            ", with a high of {} and a low of {} today",
            degrees(hi),
            degrees(lo)
        ));
    }
    if w.wind_kmh >= 30.0 {
        s.push_str(", and a stiff wind");
    }
    s
}

pub fn weather(g: &Gen, now: DateTime<Utc>, w: &Weather, city: &str) -> (Script, Origin) {
    let target = 12.0;
    let facts = weather_facts(w, city);
    let prompt = format!(
        "Write a short weather report for Samurai Radio, at most {} words (about {} seconds read \
         aloud), like a 1930s announcer. The weather {facts}. Keep every number and the city \
         exactly as given, add nothing that is not in these facts, and hand back to the music.",
        words_for(target),
        target
    );
    let required: Vec<&str> = if city.is_empty() { vec![] } else { vec![city] };
    let (text, origin) = g.text(
        &prompt,
        target,
        format!(
            "And now, the weather {facts}. ... That's the weather on Samurai Radio. Back to the \
             music!"
        ),
        None,
        &required,
    );
    let s = routine_script(
        routine_id(Routine::Weather, now),
        Routine::Weather,
        now,
        Duration::hours(6),
        target,
        text,
        "Open-Meteo weather",
    );
    (s, origin)
}

/// One routine jingle (weather needs its forecast first: see [`weather`]).
pub fn routine(g: &Gen, r: Routine, now: DateTime<Utc>) -> (Script, Origin) {
    match r {
        Routine::Intro => news::intro(g, now),
        Routine::Closing => closing(g, now),
        Routine::StationId => station_id(g, now),
        Routine::TimeCheck => time_check(g, now),
        Routine::Weather => unreachable!("weather needs a forecast: call routine::weather"),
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

    #[test]
    fn degrees_and_codes() {
        assert_eq!(degrees(11.6), "12 degrees");
        assert_eq!(degrees(-2.7), "minus 3 degrees");
        assert_eq!(degrees(0.6), "1 degree");
        assert_eq!(describe(0), "clear skies");
        assert_eq!(describe(63), "rain");
        assert_eq!(describe(1234), "changeable weather");
        assert!(open_meteo_url(41.39, 2.17).contains("latitude=41.3900&longitude=2.1700"));
    }
}
