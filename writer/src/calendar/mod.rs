//! CAL: calendar reminders. The writer reads upcoming events from the macOS Calendar (EventKit,
//! read-only, only the calendars whose title matches `[writer.calendar] match`) and writes a
//! `routine` / `reminder` script a few minutes before each one starts ([`crate::reminder`]).
//!
//! - [`CalendarSource`] is the seam: [`eventkit`] is the real one (macOS, cargo feature
//!   `calendar`), [`fake::FakeSource`] a JSON file for tests and `make demo-cal`
//!   (`RADIO_WRITER_FAKE_CALENDAR=<file>`).
//! - [`config`]: the `[writer.calendar]` settings. [`plan`]: which events get a reminder, when
//!   it is written, when it airs (pure). [`poller`]: the watch worker's part (once per event,
//!   moved or cancelled events retract their old script).
//!
//! Privacy: titles go to the local claude CLI only when `read_titles` is on and no deny word
//! matches; attendees and notes are never read (only whether the user declined); the only
//! network is claude.

pub mod cli;
pub mod config;
pub mod fake;
pub mod plan;
pub mod poller;

#[cfg(all(feature = "calendar", target_os = "macos"))]
pub mod eventkit;

pub use config::CalendarCfg;

use anyhow::{Result, bail};
use chrono::{DateTime, Utc};
use serde::Serialize;

/// Env var naming a fake calendar JSON file ([`fake::FakeSource`]): used instead of EventKit.
/// `off` = no calendar at all (the tests of the other features: never the real calendar).
pub const FAKE_ENV: &str = "RADIO_WRITER_FAKE_CALENDAR";

/// One calendar event, as much as the writer needs (no attendees, no notes).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CalEvent {
    /// The iCal UID (EventKit `calendarItemExternalIdentifier`); the same for every occurrence
    /// of a recurring meeting, so reminders key on uid + start time.
    pub uid: String,
    pub title: String,
    pub starts_at: DateTime<Utc>,
    pub ends_at: DateTime<Utc>,
    pub all_day: bool,
    pub location: Option<String>,
    /// The event's URL field (only its host is looked at: a video call or not).
    pub url: Option<String>,
    /// The calendar's title (for the work calendar: the user's work e-mail).
    pub calendar: String,
    pub availability: Availability,
    /// The current user is an attendee and declined.
    pub declined: bool,
    /// The organiser cancelled it (EventKit status `canceled`).
    pub cancelled: bool,
    /// Your answer to the invitation (your own events: accepted).
    pub reply: Reply,
}

/// Your answer to a meeting invitation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    /// Accepted, or your own event (no invitation).
    #[default]
    Accepted,
    /// "Maybe" (tentative).
    Maybe,
    /// Not answered yet.
    NoReply,
}

impl CalEvent {
    /// Not agreed: answered "maybe", not answered, or shown as tentative.
    pub fn maybe(&self) -> bool {
        self.reply != Reply::Accepted || self.availability == Availability::Tentative
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Availability {
    #[default]
    Busy,
    Free,
    Tentative,
    Unavailable,
    Unknown,
}

/// A calendar the source can read (listed so the user can pick the `match` text).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CalInfo {
    /// Opaque id for [`CalendarSource::events`].
    pub id: String,
    pub title: String,
    /// The account (EventKit source title: "Google", "iCloud", ...).
    pub account: String,
}

/// Calendar permission, read without prompting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Access {
    Granted,
    /// Never asked: [`CalendarSource::request_access`] shows the macOS prompt.
    NotDetermined,
    Denied,
    /// Built without the calendar (other OS, `--no-default-features`): the reason.
    Unavailable(String),
}

impl Access {
    pub fn as_str(&self) -> &'static str {
        match self {
            Access::Granted => "granted",
            Access::NotDetermined => "not_determined",
            Access::Denied => "denied",
            Access::Unavailable(_) => "unavailable",
        }
    }
}

/// Where the events come from. Implementations are cheap to create and hold no open handle.
pub trait CalendarSource: Send {
    /// The permission state; never prompts.
    fn access(&self) -> Access;
    /// Ask for read access (the one macOS prompt; blocks until answered or timed out).
    fn request_access(&self) -> Result<bool>;
    /// Every event calendar (titles only; no events are read).
    fn calendars(&self) -> Result<Vec<CalInfo>>;
    /// Events overlapping `from..to` in these calendars (ids from [`CalendarSource::calendars`]).
    fn events(
        &self,
        calendar_ids: &[String],
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<Vec<CalEvent>>;
}

/// No calendar in this build.
pub struct Unavailable(pub String);

impl CalendarSource for Unavailable {
    fn access(&self) -> Access {
        Access::Unavailable(self.0.clone())
    }
    fn request_access(&self) -> Result<bool> {
        Ok(false)
    }
    fn calendars(&self) -> Result<Vec<CalInfo>> {
        bail!("{}", self.0)
    }
    fn events(&self, _: &[String], _: DateTime<Utc>, _: DateTime<Utc>) -> Result<Vec<CalEvent>> {
        bail!("{}", self.0)
    }
}

/// The calendar source of this process: the fake file named by `RADIO_WRITER_FAKE_CALENDAR`,
/// else EventKit (macOS with the `calendar` feature), else [`Unavailable`].
pub fn open_source() -> Box<dyn CalendarSource> {
    if let Ok(p) = std::env::var(FAKE_ENV)
        && !p.is_empty()
    {
        if p == "off" {
            return Box::new(Unavailable(format!("{FAKE_ENV}=off")));
        }
        return Box::new(fake::FakeSource::file(p.into()));
    }
    real_source()
}

#[cfg(all(feature = "calendar", target_os = "macos"))]
pub fn real_source() -> Box<dyn CalendarSource> {
    Box::new(eventkit::EventKit)
}

#[cfg(not(all(feature = "calendar", target_os = "macos")))]
pub fn real_source() -> Box<dyn CalendarSource> {
    Box::new(Unavailable(if cfg!(target_os = "macos") {
        "built without the calendar feature".into()
    } else {
        "the calendar needs macOS".into()
    }))
}

/// No calendar title contains any `match` text.
#[derive(Debug)]
pub struct NoCalendar(pub Vec<String>);

impl std::fmt::Display for NoCalendar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "no calendar title contains {} (see `radio-writer calendar --calendars`)",
            self.0
                .iter()
                .map(|m| format!("{m:?}"))
                .collect::<Vec<_>>()
                .join(" or ")
        )
    }
}

impl std::error::Error for NoCalendar {}

/// The calendars whose title contains one of `matches` (case-insensitive); `*` = every
/// calendar. Only these are read.
pub fn matched(all: &[CalInfo], matches: &[String]) -> Vec<CalInfo> {
    all.iter()
        .filter(|c| {
            let t = c.title.to_lowercase();
            matches
                .iter()
                .map(|m| m.trim().to_lowercase())
                .any(|m| m == "*" || (!m.is_empty() && t.contains(&m)))
        })
        .cloned()
        .collect()
}

/// Events of the matched calendars overlapping `from..to`. No match is an error
/// ([`NoCalendar`]), never an empty list: an account that went away must not look like a day
/// whose meetings were all cancelled.
pub fn read_events(
    src: &dyn CalendarSource,
    matches: &[String],
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Result<(Vec<CalInfo>, Vec<CalEvent>)> {
    let cals = matched(&src.calendars()?, matches);
    if cals.is_empty() {
        return Err(NoCalendar(matches.to_vec()).into());
    }
    let ids: Vec<String> = cals.iter().map(|c| c.id.clone()).collect();
    let ev = src.events(&ids, from, to)?;
    Ok((cals, dedupe(ev)))
}

/// One event per meeting: the same title at the same time in two calendars (your own and a
/// shared team calendar) is one meeting; the copy you accepted wins. Sorted by start.
pub fn dedupe(mut ev: Vec<CalEvent>) -> Vec<CalEvent> {
    let key = |e: &CalEvent| (e.starts_at, e.ends_at, e.title.trim().to_lowercase());
    // Agreed first, so the copy kept is the accepted one.
    ev.sort_by(|a, b| key(a).cmp(&key(b)).then(a.maybe().cmp(&b.maybe())));
    ev.dedup_by(|b, a| key(a) == key(b));
    ev.sort_by(|a, b| a.starts_at.cmp(&b.starts_at).then(a.uid.cmp(&b.uid)));
    ev
}

/// The terminal (or app) macOS attributes the calendar permission to, for the hint line.
pub fn host_app() -> String {
    match std::env::var("TERM_PROGRAM").ok().as_deref() {
        Some("Apple_Terminal") => "Terminal".into(),
        Some("iTerm.app") => "iTerm".into(),
        Some("vscode") => "Visual Studio Code".into(),
        Some(t) if !t.is_empty() => t.trim_end_matches(".app").to_string(),
        _ => "your terminal app".into(),
    }
}

/// The one-line hint when the permission is missing.
pub fn no_permission_line() -> String {
    format!(
        "calendar: no permission (System Settings > Privacy & Security > Calendars > {})",
        host_app()
    )
}

/// The message printed before the one macOS prompt.
pub fn asking_line() -> String {
    format!(
        "calendar: asking macOS for read access to your calendars (one prompt; the permission \
         belongs to {}). Only the calendars matching [writer.calendar] match are read.",
        host_app()
    )
}

/// Access, asking once (with a clear message on stderr) when it was never asked.
pub fn ensure_access(src: &dyn CalendarSource) -> Access {
    match src.access() {
        Access::NotDetermined => {
            eprintln!("{}", asking_line());
            match src.request_access() {
                Ok(true) => Access::Granted,
                Ok(false) => Access::Denied,
                Err(e) => {
                    eprintln!("calendar: permission request failed: {e:#}");
                    src.access()
                }
            }
        }
        a => a,
    }
}

#[cfg(test)]
mod dedupe_tests {
    use super::*;

    #[test]
    fn the_same_meeting_in_two_calendars_is_one_and_the_accepted_copy_wins() {
        let t = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let e = |uid: &str, title: &str, reply: Reply| CalEvent {
            uid: uid.into(),
            title: title.into(),
            starts_at: t,
            ends_at: t + chrono::Duration::hours(1),
            all_day: false,
            location: None,
            url: None,
            calendar: "c".into(),
            availability: Availability::Busy,
            declined: false,
            cancelled: false,
            reply,
        };
        let v = dedupe(vec![
            e("team", "WG, SDK", Reply::NoReply),
            e("mine", "WG, SDK ", Reply::Accepted),
            e("other", "Standup", Reply::Maybe),
        ]);
        assert_eq!(v.len(), 2);
        let sdk = v.iter().find(|x| x.title.starts_with("WG")).unwrap();
        assert_eq!((sdk.uid.as_str(), sdk.reply), ("mine", Reply::Accepted));
    }
}
