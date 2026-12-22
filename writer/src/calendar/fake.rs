//! A fake calendar for tests and `make demo-cal`: events in memory, or a JSON file re-read on
//! every call (so a test or the demo can move or cancel a meeting while the worker runs).
//!
//! ```json
//! { "access": "granted",
//!   "anchor": "2026-12-18T15:00:00Z",
//!   "calendars": [{"id": "work", "title": "me@health-samurai.io", "account": "Google"}],
//!   "events": [{"uid": "standup-1", "calendar": "work", "title": "Daily stand-up",
//!               "starts_in_minutes": 12, "minutes": 15, "location": "Kyoto room"}] }
//! ```
//! An event gives `starts_at` (RFC 3339) or `starts_in_minutes` (from `anchor`, default: the
//! file's modification time), and `ends_at` or `minutes` (default 30). Optional: `all_day`,
//! `availability` (busy, free, tentative, unavailable), `declined`, `cancelled`, `location`, `url`.

use super::{Access, Availability, CalEvent, CalInfo, CalendarSource};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Clone, Deserialize)]
struct FileCal {
    id: String,
    title: String,
    #[serde(default)]
    account: String,
}

#[derive(Debug, Clone, Deserialize)]
struct FileEvent {
    uid: String,
    calendar: String,
    #[serde(default)]
    title: String,
    starts_at: Option<DateTime<Utc>>,
    starts_in_minutes: Option<f64>,
    ends_at: Option<DateTime<Utc>>,
    minutes: Option<f64>,
    #[serde(default)]
    all_day: bool,
    #[serde(default)]
    availability: Availability,
    #[serde(default)]
    declined: bool,
    #[serde(default)]
    cancelled: bool,
    #[serde(default)]
    reply: crate::calendar::Reply,
    location: Option<String>,
    url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct FileDoc {
    #[serde(default = "granted")]
    access: String,
    anchor: Option<DateTime<Utc>>,
    #[serde(default)]
    calendars: Vec<FileCal>,
    #[serde(default)]
    events: Vec<FileEvent>,
}

fn granted() -> String {
    "granted".into()
}

/// What one read of the fake calendar gives: access, calendars, (calendar id, event).
type Loaded = (Access, Vec<CalInfo>, Vec<(String, CalEvent)>);

pub struct FakeSource {
    file: Option<PathBuf>,
    pub access: Access,
    pub cals: Vec<CalInfo>,
    /// (calendar id, event)
    pub events: Vec<(String, CalEvent)>,
}

impl FakeSource {
    /// In memory: access granted, no calendars yet.
    pub fn new() -> Self {
        FakeSource {
            file: None,
            access: Access::Granted,
            cals: vec![],
            events: vec![],
        }
    }

    /// Re-read from this JSON file on every call.
    pub fn file(p: PathBuf) -> Self {
        FakeSource {
            file: Some(p),
            ..Self::new()
        }
    }

    pub fn calendar(mut self, id: &str, title: &str) -> Self {
        self.cals.push(CalInfo {
            id: id.into(),
            title: title.into(),
            account: "Fake".into(),
        });
        self
    }

    pub fn event(mut self, calendar_id: &str, e: CalEvent) -> Self {
        self.events.push((calendar_id.into(), e));
        self
    }

    fn load(&self) -> Result<Loaded> {
        let Some(p) = &self.file else {
            return Ok((self.access.clone(), self.cals.clone(), self.events.clone()));
        };
        let text =
            std::fs::read_to_string(p).with_context(|| format!("fake calendar {}", p.display()))?;
        let doc: FileDoc = serde_json::from_str(&text)
            .with_context(|| format!("fake calendar {} is not valid", p.display()))?;
        let anchor = match doc.anchor {
            Some(a) => a,
            None => std::fs::metadata(p)
                .and_then(|m| m.modified())
                .map(DateTime::<Utc>::from)
                .unwrap_or_else(|_| Utc::now()),
        };
        let access = match doc.access.as_str() {
            "granted" => Access::Granted,
            "denied" => Access::Denied,
            "not_determined" => Access::NotDetermined,
            other => {
                bail!("fake calendar: access {other:?}: want granted, denied or not_determined")
            }
        };
        let cals = doc
            .calendars
            .into_iter()
            .map(|c| CalInfo {
                id: c.id,
                title: c.title,
                account: c.account,
            })
            .collect();
        let mut events = vec![];
        for e in doc.events {
            let start = match (e.starts_at, e.starts_in_minutes) {
                (Some(t), _) => t,
                (None, Some(m)) => anchor + Duration::seconds((m * 60.0).round() as i64),
                (None, None) => bail!("fake event {}: needs starts_at or starts_in_minutes", e.uid),
            };
            let end = match (e.ends_at, e.minutes) {
                (Some(t), _) => t,
                (None, Some(m)) => start + Duration::seconds((m * 60.0).round() as i64),
                (None, None) => start + Duration::minutes(30),
            };
            events.push((
                e.calendar.clone(),
                CalEvent {
                    uid: e.uid,
                    title: e.title,
                    starts_at: start,
                    ends_at: end,
                    all_day: e.all_day,
                    location: e.location,
                    url: e.url,
                    calendar: String::new(),
                    availability: e.availability,
                    declined: e.declined,
                    reply: e.reply,
                    cancelled: e.cancelled,
                },
            ));
        }
        Ok((access, cals, events))
    }
}

impl Default for FakeSource {
    fn default() -> Self {
        Self::new()
    }
}

impl CalendarSource for FakeSource {
    fn access(&self) -> Access {
        match self.load() {
            Ok((a, _, _)) => a,
            Err(e) => Access::Unavailable(format!("{e:#}")),
        }
    }

    fn request_access(&self) -> Result<bool> {
        Ok(self.load()?.0 == Access::Granted)
    }

    fn calendars(&self) -> Result<Vec<CalInfo>> {
        let (a, cals, _) = self.load()?;
        if a != Access::Granted {
            bail!("no calendar access");
        }
        Ok(cals)
    }

    fn events(
        &self,
        calendar_ids: &[String],
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<Vec<CalEvent>> {
        let (a, cals, events) = self.load()?;
        if a != Access::Granted {
            bail!("no calendar access");
        }
        Ok(events
            .into_iter()
            .filter(|(c, e)| calendar_ids.contains(c) && e.ends_at > from && e.starts_at < to)
            .map(|(c, mut e)| {
                e.calendar = cals
                    .iter()
                    .find(|x| x.id == c)
                    .map(|x| x.title.clone())
                    .unwrap_or(c);
                e
            })
            .collect())
    }
}
