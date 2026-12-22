//! The real calendar: macOS EventKit through objc2 (read-only). Verified in the calspike
//! (2026-12-18): `requestFullAccessToEventsWithCompletion:` (macOS 14+, legacy fallback), the
//! completion runs on a background queue (a channel is enough), the grant belongs to the
//! terminal app the writer runs in.
//!
//! A store is created per call (about 60 ms): no handle is kept between polls, and a store made
//! after the grant sees the calendars without a reset. Only the matched calendars' events are
//! queried; of the attendees only "is it me, and did I decline" is looked at.

use super::{Access, Availability, CalEvent, CalInfo, CalendarSource};
use anyhow::{Result, bail};
use block2::RcBlock;
use chrono::{DateTime, Utc};
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObjectProtocol, Sel};
use objc2::sel;
use objc2_event_kit::{
    EKAuthorizationStatus, EKCalendar, EKEntityType, EKEvent, EKEventAvailability, EKEventStatus,
    EKEventStore, EKParticipantStatus,
};
use objc2_foundation::{NSArray, NSDate, NSError};
use std::sync::mpsc;
use std::time::Duration;

/// How long the permission request waits for the user's click.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(180);

pub struct EventKit;

fn status() -> EKAuthorizationStatus {
    // SAFETY: a class method with no arguments.
    unsafe { EKEventStore::authorizationStatusForEntityType(EKEntityType::Event) }
}

fn date(d: &NSDate) -> DateTime<Utc> {
    let secs = d.timeIntervalSince1970();
    DateTime::from_timestamp_millis((secs * 1000.0).round() as i64).unwrap_or_default()
}

fn ns_date(t: DateTime<Utc>) -> Retained<NSDate> {
    NSDate::dateWithTimeIntervalSince1970(t.timestamp_millis() as f64 / 1000.0)
}

fn granted(s: EKAuthorizationStatus) -> bool {
    #[allow(deprecated)]
    let legacy = EKAuthorizationStatus::Authorized;
    s == EKAuthorizationStatus::FullAccess || s == legacy
}

fn store() -> Result<Retained<EKEventStore>> {
    if !granted(status()) {
        bail!("no calendar access");
    }
    // SAFETY: plain allocation of an event store.
    Ok(unsafe { EKEventStore::new() })
}

fn calendars_of(store: &EKEventStore) -> Vec<Retained<EKCalendar>> {
    // SAFETY: read-only query of the store.
    unsafe { store.calendarsForEntityType(EKEntityType::Event) }.to_vec()
}

fn info(c: &EKCalendar) -> CalInfo {
    // SAFETY: read-only property getters.
    unsafe {
        CalInfo {
            id: c.calendarIdentifier().to_string(),
            title: c.title().to_string(),
            account: c
                .source()
                .map(|s| s.title().to_string())
                .unwrap_or_default(),
        }
    }
}

fn availability(a: EKEventAvailability) -> Availability {
    match a {
        EKEventAvailability::Busy => Availability::Busy,
        EKEventAvailability::Free => Availability::Free,
        EKEventAvailability::Tentative => Availability::Tentative,
        EKEventAvailability::Unavailable => Availability::Unavailable,
        _ => Availability::Unknown,
    }
}

/// The current user is an attendee and declined. Nothing else about attendees is read.
fn declined(e: &EKEvent) -> bool {
    // SAFETY: read-only property getters.
    unsafe {
        e.attendees().is_some_and(|a| {
            a.iter().any(|p| {
                p.isCurrentUser() && p.participantStatus() == EKParticipantStatus::Declined
            })
        })
    }
}

/// Your answer to the invitation: accepted when you are not among the attendees (your own
/// event).
fn reply(e: &EKEvent) -> crate::calendar::Reply {
    use crate::calendar::Reply;
    // SAFETY: read-only property getters.
    unsafe {
        let me = e.attendees().and_then(|a| {
            a.iter()
                .find(|p| p.isCurrentUser())
                .map(|p| p.participantStatus())
        });
        match me {
            None => Reply::Accepted,
            Some(s) if s == EKParticipantStatus::Accepted || s == EKParticipantStatus::Declined => {
                Reply::Accepted
            }
            Some(s) if s == EKParticipantStatus::Tentative => Reply::Maybe,
            Some(_) => Reply::NoReply,
        }
    }
}

fn event(e: &EKEvent) -> CalEvent {
    // SAFETY: read-only property getters.
    unsafe {
        let uid = e
            .calendarItemExternalIdentifier()
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| e.calendarItemIdentifier().to_string());
        CalEvent {
            uid,
            title: e.title().to_string(),
            starts_at: date(&e.startDate()),
            ends_at: date(&e.endDate()),
            all_day: e.isAllDay(),
            location: e
                .location()
                .map(|s| s.to_string())
                .filter(|s| !s.trim().is_empty()),
            url: e
                .URL()
                .and_then(|u| u.absoluteString())
                .map(|s| s.to_string()),
            calendar: e
                .calendar()
                .map(|c| c.title().to_string())
                .unwrap_or_default(),
            availability: availability(e.availability()),
            declined: declined(e),
            cancelled: e.status() == EKEventStatus::Canceled,
            reply: reply(e),
        }
    }
}

impl CalendarSource for EventKit {
    fn access(&self) -> Access {
        let s = status();
        if granted(s) {
            Access::Granted
        } else if s == EKAuthorizationStatus::NotDetermined {
            Access::NotDetermined
        } else if s == EKAuthorizationStatus::WriteOnly {
            // Write-only cannot read events: ask for full access.
            Access::NotDetermined
        } else {
            Access::Denied
        }
    }

    fn request_access(&self) -> Result<bool> {
        // SAFETY: allocation, then the documented request call with a completion block.
        let store = unsafe { EKEventStore::new() };
        let (tx, rx) = mpsc::channel::<bool>();
        let block = RcBlock::new(move |ok: Bool, _err: *mut NSError| {
            let _ = tx.send(ok.as_bool());
        });
        let modern: Sel = sel!(requestFullAccessToEventsWithCompletion:);
        unsafe {
            if store.respondsToSelector(modern) {
                store.requestFullAccessToEventsWithCompletion(RcBlock::as_ptr(&block));
            } else {
                #[allow(deprecated)]
                store.requestAccessToEntityType_completion(
                    EKEntityType::Event,
                    RcBlock::as_ptr(&block),
                );
            }
        }
        match rx.recv_timeout(REQUEST_TIMEOUT) {
            Ok(g) => Ok(g),
            Err(_) => bail!(
                "no answer to the calendar prompt within {} s",
                REQUEST_TIMEOUT.as_secs()
            ),
        }
    }

    fn calendars(&self) -> Result<Vec<CalInfo>> {
        let s = store()?;
        Ok(calendars_of(&s).iter().map(|c| info(c)).collect())
    }

    fn events(
        &self,
        calendar_ids: &[String],
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<Vec<CalEvent>> {
        let s = store()?;
        let cals: Vec<Retained<EKCalendar>> = calendars_of(&s)
            .into_iter()
            // SAFETY: read-only property getter.
            .filter(|c| calendar_ids.contains(&unsafe { c.calendarIdentifier() }.to_string()))
            .collect();
        if cals.is_empty() {
            return Ok(vec![]);
        }
        let refs: Vec<&EKCalendar> = cals.iter().map(|c| &**c).collect();
        let arr = NSArray::from_slice(&refs);
        let (a, b) = (ns_date(from), ns_date(to));
        // SAFETY: a read-only predicate query over the given calendars only.
        let found = unsafe {
            let pred = s.predicateForEventsWithStartDate_endDate_calendars(&a, &b, Some(&arr));
            s.eventsMatchingPredicate(&pred)
        };
        Ok(found.iter().map(|e| event(&e)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads the real calendar (needs the permission in this terminal): `cargo test -- --ignored
    /// real_calendar`. Prints only counts and times, never titles.
    #[test]
    #[ignore]
    fn real_calendar() {
        let k = EventKit;
        let a = k.access();
        eprintln!("access: {}", a.as_str());
        assert_eq!(a, Access::Granted, "grant the calendar permission first");
        let cals = k.calendars().unwrap();
        let cfg = crate::calendar::CalendarCfg::default();
        let m = crate::calendar::matched(&cals, &cfg.matches);
        eprintln!("{} calendars, {} matched", cals.len(), m.len());
        let now = Utc::now();
        let (_, ev) =
            crate::calendar::read_events(&k, &cfg.matches, now, now + chrono::Duration::hours(36))
                .unwrap();
        for e in &ev {
            assert!(e.ends_at >= e.starts_at);
            assert!(!e.uid.is_empty());
            eprintln!(
                "  {} .. {} all_day={} {:?} declined={}",
                e.starts_at, e.ends_at, e.all_day, e.availability, e.declined
            );
        }
    }
}
