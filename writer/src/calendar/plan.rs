//! Which events get a reminder, and when (pure: no clock, no files).
//!
//! - `remind_at = starts_at - lead_minutes`: the script's `air_hint {mode: "at", at}`.
//! - `expires_at = starts_at`: a reminder never airs after the meeting began.
//! - `write_at = remind_at - VOICE_MARGIN_MINUTES`: the watch writes it then (or at once when
//!   it is later than that), so the voice has time to render it.
//! - The id is `reminder-<UTC start>-<hash of uid>`: one per occurrence of a recurring meeting,
//!   and a moved meeting gets a new id (its old reminder is retracted: [`super::poller`]).
//!
//! All the arithmetic is on UTC instants, so midnight and DST changes do not shift anything;
//! only the spoken clock time uses the local wall clock.

use super::{Availability, CalEvent, CalendarCfg};
use chrono::{DateTime, Duration, Local, NaiveDateTime, Utc};
use serde::Serialize;
use sha2::{Digest, Sha256};

/// Minutes between writing a reminder and its airing time (claude + voice rendering).
pub const VOICE_MARGIN_MINUTES: i64 = 10;

/// The local wall clock for an instant (the system zone in the product; fixed zones in tests).
pub type ToLocal = fn(DateTime<Utc>) -> NaiveDateTime;

pub fn system_local(t: DateTime<Utc>) -> NaiveDateTime {
    t.with_timezone(&Local).naive_local()
}

/// Why an event gets no reminder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Skip {
    AllDay,
    Free,
    Declined,
    Cancelled,
    /// Not accepted ("maybe" or no answer) with `maybe` not "meeting".
    Maybe,
    /// It already started.
    Started,
}

impl Skip {
    pub fn as_str(self) -> &'static str {
        match self {
            Skip::AllDay => "all-day",
            Skip::Free => "free",
            Skip::Declined => "declined",
            Skip::Cancelled => "cancelled",
            Skip::Maybe => "not accepted (maybe)",
            Skip::Started => "started",
        }
    }
}

/// Where the meeting is, as the announcer can say it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "name", rename_all = "snake_case")]
pub enum Place {
    None,
    /// A video call (a link in the location, or a known video host in the URL).
    Video,
    /// A room: "in the Kyoto room".
    Room(String),
    /// Anything else (an address): "at <first part>".
    Elsewhere(String),
}

const VIDEO_HOSTS: [&str; 8] = [
    "zoom.us",
    "meet.google",
    "teams.microsoft",
    "teams.live",
    "webex",
    "whereby",
    "jitsi",
    "around.co",
];

impl Place {
    pub fn of(location: Option<&str>, url: Option<&str>) -> Place {
        let loc = location.map(str::trim).unwrap_or("");
        let l = loc.to_lowercase();
        let u = url.unwrap_or("").to_lowercase();
        if l.contains("http://")
            || l.contains("https://")
            || VIDEO_HOSTS.iter().any(|h| l.contains(h) || u.contains(h))
        {
            return Place::Video;
        }
        if loc.is_empty() {
            return Place::None;
        }
        let clean = |s: &str| {
            // "(8)" seat counts and other bracketed notes are not said.
            let mut depth = 0i32;
            let s: String = s
                .chars()
                .filter(|c| {
                    match c {
                        '(' | '[' => depth += 1,
                        ')' | ']' => {
                            depth -= 1;
                            return false;
                        }
                        _ => {}
                    }
                    depth <= 0 && *c != '(' && *c != '['
                })
                .collect();
            s.chars()
                .filter(|c| c.is_alphanumeric() || " -'.&".contains(*c))
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        };
        if l.contains("room") || (!loc.contains(',') && loc.split_whitespace().count() <= 3) {
            let name = clean(loc);
            if name.is_empty() {
                return Place::None;
            }
            return Place::Room(name);
        }
        let first = clean(loc.split(',').next().unwrap_or(""));
        if first.is_empty() {
            Place::None
        } else {
            Place::Elsewhere(first)
        }
    }

    /// ", on the video line" style phrase (empty for none).
    pub fn spoken(&self) -> String {
        match self {
            Place::None => String::new(),
            Place::Video => "on the video line".into(),
            Place::Room(n) => {
                let n = n.trim_start_matches("the ").trim_start_matches("The ");
                if n.to_lowercase().contains("room") {
                    format!("in the {n}")
                } else {
                    format!("in the {n} room")
                }
            }
            Place::Elsewhere(n) => format!("at {n}"),
        }
    }

    /// The `event.location` of the script: the place as said, never a link.
    pub fn label(&self) -> Option<String> {
        match self {
            Place::None => None,
            Place::Video => Some("video call".into()),
            Place::Room(n) | Place::Elsewhere(n) => Some(n.clone()),
        }
    }
}

/// The title as it may be read on air (and sent to claude), or `None` = "a meeting".
pub fn on_air_title(title: &str, cfg: &CalendarCfg) -> Option<String> {
    if !cfg.read_titles {
        return None;
    }
    let t = title.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("busy") {
        return None;
    }
    if has_deny_word(t, cfg) {
        return None;
    }
    // Say-able: separators become commas, brackets and symbols go.
    let s: String = t
        .replace(['|', '/', '\u{2014}', '\u{2013}', ':'], ",")
        .chars()
        .filter(|c| c.is_alphanumeric() || " ,.'&-!?".contains(*c))
        .collect();
    let s = s
        .split(',')
        .map(|p| p.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    (!s.is_empty()).then_some(s)
}

/// The text holds one of `deny_title_words` (case-insensitive).
pub fn has_deny_word(text: &str, cfg: &CalendarCfg) -> bool {
    let lower = text.to_lowercase();
    cfg.deny_title_words
        .iter()
        .map(|w| w.trim().to_lowercase())
        .any(|w| !w.is_empty() && lower.contains(&w))
}

/// Why a title is not read on air (`None` = it is read).
/// Is `calendar` one whose titles may be read (`title_calendars`: parts of calendar
/// titles, case-insensitive; `*` = every calendar)?
pub fn titles_from(calendar: &str, cfg: &CalendarCfg) -> bool {
    let c = calendar.to_lowercase();
    cfg.title_calendars.iter().any(|m| {
        let m = m.trim().to_lowercase();
        m == "*" || (!m.is_empty() && c.contains(&m))
    })
}

/// An event's title as it may be said: None for a calendar not in `title_calendars`.
pub fn event_title(e: &CalEvent, cfg: &CalendarCfg) -> Option<String> {
    titles_from(&e.calendar, cfg)
        .then(|| on_air_title(&e.title, cfg))
        .flatten()
}

/// Why an event's title is not said (None: it is).
pub fn event_title_hidden(e: &CalEvent, cfg: &CalendarCfg) -> Option<&'static str> {
    if cfg.read_titles && !titles_from(&e.calendar, cfg) {
        return Some("calendar_not_listed");
    }
    title_hidden(&e.title, cfg)
}

pub fn title_hidden(title: &str, cfg: &CalendarCfg) -> Option<&'static str> {
    if on_air_title(title, cfg).is_some() {
        None
    } else if !cfg.read_titles {
        Some("read_titles_off")
    } else if has_deny_word(title, cfg) {
        Some("deny_word")
    } else {
        Some("no_title")
    }
}

/// `reminder-<UTC start yyyymmddThhmmZ>-<8 hex of sha256(uid)>`.
pub fn reminder_id(uid: &str, starts_at: DateTime<Utc>) -> String {
    let h = Sha256::digest(uid.as_bytes());
    let hex: String = h.iter().take(4).map(|b| format!("{b:02x}")).collect();
    format!("reminder-{}-{hex}", starts_at.format("%Y%m%dT%H%MZ"))
}

/// One upcoming event and what the writer does about it.
#[derive(Debug, Clone, Serialize)]
pub struct Upcoming {
    pub event: CalEvent,
    /// The reminder script id.
    pub id: String,
    /// When it should air (`air_hint.at`).
    pub remind_at: DateTime<Utc>,
    /// When the watch writes it.
    pub write_at: DateTime<Utc>,
    pub skip: Option<Skip>,
    /// The title as read on air; `None` = "a meeting".
    pub title_on_air: Option<String>,
    /// Why the title is hidden (`read_titles_off`, `deny_word`, `no_title`); `None` = read.
    pub title_hidden: Option<&'static str>,
    pub place: Place,
}

impl Upcoming {
    /// The watch writes it now.
    pub fn due(&self, now: DateTime<Utc>) -> bool {
        self.skip.is_none() && now >= self.write_at && now < self.event.starts_at
    }
}

/// Every event (sorted by start) with its reminder plan. Events that ended are left out.
pub fn plan(events: &[CalEvent], cfg: &CalendarCfg, now: DateTime<Utc>) -> Vec<Upcoming> {
    let lead = Duration::minutes(cfg.lead_minutes as i64);
    let mut v: Vec<Upcoming> = events
        .iter()
        .filter(|e| e.ends_at > now || e.starts_at > now)
        .map(|e| {
            let skip = if e.cancelled {
                Some(Skip::Cancelled)
            } else if cfg.skip_all_day && e.all_day {
                Some(Skip::AllDay)
            } else if cfg.skip_free && e.availability == Availability::Free {
                Some(Skip::Free)
            } else if cfg.skip_declined && e.declined {
                Some(Skip::Declined)
            } else if cfg.maybe != "meeting" && e.maybe() {
                Some(Skip::Maybe)
            } else if e.starts_at <= now {
                Some(Skip::Started)
            } else {
                None
            };
            let title_on_air = event_title(e, cfg);
            let mut ev = e.clone();
            let mut place = Place::of(e.location.as_deref(), e.url.as_deref());
            let loc_denied = [e.location.as_deref(), e.url.as_deref()]
                .into_iter()
                .flatten()
                .any(|l| has_deny_word(l, cfg));
            if title_on_air.is_none() || loc_denied {
                // A hidden meeting (or a place with a deny word) never has its room, address or
                // link read, sent to claude or printed: only "the video line" survives, as words.
                if place != Place::Video || loc_denied {
                    place = Place::None;
                }
                ev.location = None;
                ev.url = None;
            }
            let remind_at = e.starts_at - lead;
            Upcoming {
                id: reminder_id(&e.uid, e.starts_at),
                remind_at,
                write_at: remind_at - Duration::minutes(VOICE_MARGIN_MINUTES),
                skip,
                title_hidden: event_title_hidden(e, cfg),
                title_on_air,
                place,
                event: ev,
            }
        })
        .collect();
    v.sort_by(|a, b| (a.event.starts_at, &a.event.uid).cmp(&(b.event.starts_at, &b.event.uid)));
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    pub(crate) fn ev(uid: &str, start: DateTime<Utc>) -> CalEvent {
        CalEvent {
            uid: uid.into(),
            title: format!("Meeting {uid}"),
            starts_at: start,
            ends_at: start + Duration::minutes(30),
            all_day: false,
            location: None,
            url: None,
            calendar: "me@health-samurai.io".into(),
            availability: Availability::Busy,
            declined: false,
            reply: crate::calendar::Reply::Accepted,
            cancelled: false,
        }
    }

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn skips_all_day_free_declined_cancelled_and_started() {
        let now = at("2026-12-18T09:00:00Z");
        let t = at("2026-12-18T10:00:00Z");
        let mut a = ev("a", t);
        a.all_day = true;
        let mut b = ev("b", t);
        b.availability = Availability::Free;
        let mut c = ev("c", t);
        c.declined = true;
        let mut d = ev("d", t);
        d.cancelled = true;
        let e = ev("e", now - Duration::minutes(5));
        let f = ev("f", t);
        let ended = ev("g", now - Duration::hours(2));
        let cfg = CalendarCfg::default();
        let p = plan(&[a, b, c, d, e, f, ended], &cfg, now);
        let got: Vec<(&str, Option<Skip>)> =
            p.iter().map(|u| (u.event.uid.as_str(), u.skip)).collect();
        assert_eq!(
            got,
            [
                ("e", Some(Skip::Started)),
                ("a", Some(Skip::AllDay)),
                ("b", Some(Skip::Free)),
                ("c", Some(Skip::Declined)),
                ("d", Some(Skip::Cancelled)),
                ("f", None),
            ]
        );
        // The skips can be turned off (cancelled and started cannot).
        let cfg = CalendarCfg {
            skip_all_day: false,
            skip_free: false,
            skip_declined: false,
            ..CalendarCfg::default()
        };
        let p = plan(&[ev("x", t)], &cfg, now);
        assert_eq!(p[0].skip, None);
    }

    #[test]
    fn deny_words_and_read_titles_hide_the_title() {
        let cfg = CalendarCfg::default();
        assert_eq!(
            on_air_title("Xmas Hackathon | Demo", &cfg).as_deref(),
            Some("Xmas Hackathon, Demo")
        );
        assert_eq!(on_air_title("Doctor appointment", &cfg), None);
        assert_eq!(on_air_title("1:1 (PERSONAL)", &cfg), None);
        assert_eq!(on_air_title("Busy", &cfg), None);
        assert_eq!(on_air_title("  ", &cfg), None);
        let off = CalendarCfg {
            read_titles: false,
            ..CalendarCfg::default()
        };
        assert_eq!(on_air_title("Daily stand-up", &off), None);
        // Titles from listed calendars only (default: every calendar).
        let mut e = ev("t", at("2026-12-18T10:00:00Z"));
        e.title = "Sprint review".into();
        e.calendar = "Personal".into();
        assert_eq!(event_title(&e, &cfg).as_deref(), Some("Sprint review"));
        let work = CalendarCfg {
            title_calendars: vec!["health-samurai.io".into()],
            ..CalendarCfg::default()
        };
        assert_eq!(event_title(&e, &work), None);
        assert_eq!(event_title_hidden(&e, &work), Some("calendar_not_listed"));
        e.calendar = "me@HEALTH-SAMURAI.io".into();
        assert_eq!(event_title(&e, &work).as_deref(), Some("Sprint review"));
        // A hidden title hides the room too, but not the video line.
        let now = at("2026-12-18T09:00:00Z");
        let mut e = ev("p", at("2026-12-18T10:00:00Z"));
        e.title = "Private: lawyer".into();
        e.location = Some("Main street 5, Valencia".into());
        assert_eq!(plan(&[e.clone()], &cfg, now)[0].place, Place::None);
        e.location = Some("https://meet.google.com/abc-defg-hij".into());
        assert_eq!(plan(&[e.clone()], &cfg, now)[0].place, Place::Video);
        // ... and the hidden meeting's location is never kept (printed, sent or written).
        let u = &plan(&[e.clone()], &cfg, now)[0];
        assert_eq!(u.event.location, None);
        assert_eq!(u.title_hidden, Some("deny_word"));
        // A deny word in the location hides the location, not a clean title.
        e.title = "Design review".into();
        e.location = Some("Doctor Garcia's office, floor 2".into());
        let u = &plan(&[e.clone()], &cfg, now)[0];
        assert_eq!(u.title_on_air.as_deref(), Some("Design review"));
        assert_eq!(u.title_hidden, None);
        assert_eq!(u.place, Place::None);
        assert_eq!(u.event.location, None);
        e.location = Some("Kyoto".into());
        let u = &plan(&[e], &off, now)[0];
        assert_eq!(u.title_hidden, Some("read_titles_off"));
        assert_eq!(u.event.location, None);
    }

    #[test]
    fn places() {
        assert_eq!(Place::of(Some("Kyoto"), None).spoken(), "in the Kyoto room");
        assert_eq!(
            Place::of(Some("Kyoto room"), None).spoken(),
            "in the Kyoto room"
        );
        assert_eq!(
            Place::of(Some("Room 4 (8)"), None).spoken(),
            "in the Room 4"
        );
        assert_eq!(Place::of(Some("https://zoom.us/j/123"), None), Place::Video);
        assert_eq!(
            Place::of(None, Some("https://meet.google.com/x")),
            Place::Video
        );
        assert_eq!(
            Place::of(None, Some("https://example.com/event")),
            Place::None
        );
        assert_eq!(
            Place::of(Some("Calle Colon 10, 46004 Valencia, Spain"), None).spoken(),
            "at Calle Colon 10"
        );
        assert_eq!(Place::of(Some(""), None), Place::None);
    }

    #[test]
    fn lead_expiry_and_write_time() {
        let now = at("2026-12-18T09:00:00Z");
        let start = at("2026-12-18T10:30:00Z");
        let cfg = CalendarCfg::default();
        let u = &plan(&[ev("s", start)], &cfg, now)[0];
        assert_eq!(u.remind_at, at("2026-12-18T10:25:00Z"));
        assert_eq!(u.write_at, at("2026-12-18T10:15:00Z"));
        assert!(!u.due(at("2026-12-18T10:14:59Z")));
        assert!(u.due(at("2026-12-18T10:15:00Z")));
        assert!(u.due(at("2026-12-18T10:29:00Z")));
        assert!(!u.due(at("2026-12-18T10:30:00Z")));
    }

    #[test]
    fn across_midnight_the_reminder_is_the_day_before() {
        let start = at("2026-12-19T00:03:00Z");
        let cfg = CalendarCfg {
            lead_minutes: 10,
            ..CalendarCfg::default()
        };
        let u = &plan(&[ev("m", start)], &cfg, at("2026-12-18T23:00:00Z"))[0];
        assert_eq!(u.remind_at, at("2026-12-18T23:53:00Z"));
        assert_eq!(u.write_at, at("2026-12-18T23:43:00Z"));
    }

    #[test]
    fn across_dst_the_lead_is_real_minutes() {
        // Europe/Madrid springs forward on 2027-03-28 at 01:00 UTC (02:00 CET -> 03:00 CEST).
        // A meeting at 03:05 CEST (01:05 UTC) with a 10 minute lead is reminded at 00:55 UTC
        // (01:55 CET on the wall clock): 10 real minutes, though the wall clock jumps 70.
        let start = Utc.with_ymd_and_hms(2027, 3, 28, 1, 5, 0).unwrap();
        let cfg = CalendarCfg {
            lead_minutes: 10,
            ..CalendarCfg::default()
        };
        let u = &plan(&[ev("d", start)], &cfg, start - Duration::hours(1))[0];
        assert_eq!(
            u.remind_at,
            Utc.with_ymd_and_hms(2027, 3, 28, 0, 55, 0).unwrap()
        );
        assert_eq!(u.remind_at + Duration::minutes(10), u.event.starts_at);
    }

    #[test]
    fn ids_are_stable_and_change_when_the_meeting_moves() {
        let t = at("2026-12-18T10:30:00Z");
        assert_eq!(
            reminder_id("abc@google.com", t),
            reminder_id("abc@google.com", t)
        );
        assert_eq!(
            reminder_id("abc@google.com", t),
            reminder_id("abc@google.com", at("2026-12-18T11:30:00+01:00"))
        );
        assert_ne!(
            reminder_id("abc@google.com", t),
            reminder_id("abc@google.com", t + Duration::minutes(30))
        );
        assert_ne!(reminder_id("a", t), reminder_id("b", t));
        let id = reminder_id("weird uid / with:stuff", t);
        assert!(id.starts_with("reminder-20261218T1030Z-"), "{id}");
        assert!(
            id.chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        );
    }
}
