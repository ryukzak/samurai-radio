//! The news rules at airing time: news airings at least
//! `news_min_gap_minutes` apart and at most `news_max_per_hour` in any 60
//! minutes. Breaking news and "air now" are exempt (they still count for
//! later news).

use chrono::{DateTime, TimeDelta, Utc};

use super::{ClockConfig, DayFile, Reason, Slot, SlotState};

#[derive(Clone, Debug, PartialEq)]
pub enum News {
    /// It may air now.
    Go,
    /// Not yet: free from this moment (inside its window).
    Wait(DateTime<Utc>),
    /// Not inside its window: skip it for this reason.
    Skip(Reason),
}

/// When the news aired (or went on air) today: aired slots of kind news
/// (breaking ones too: they count, they are only exempt themselves), plus
/// `more` (on air or armed now).
pub fn news_airings(day: &DayFile, more: &[DateTime<Utc>]) -> Vec<DateTime<Utc>> {
    let mut v: Vec<DateTime<Utc>> = day
        .slots
        .iter()
        .filter(|s| matches!(s.kind.as_str(), "news" | "breaking") && s.state == SlotState::Aired)
        .filter_map(|s| s.aired_at.or(Some(s.at)))
        .collect();
    v.extend(more.iter().copied());
    v.sort();
    v
}

/// May news slot `slot` air at `now`, given the airings so far?
pub fn check(slot: &Slot, now: DateTime<Utc>, airings: &[DateTime<Utc>], c: &ClockConfig) -> News {
    if !slot.counts_as_news() {
        return News::Go;
    }
    let gap = TimeDelta::minutes(i64::from(c.news_min_gap_minutes));
    let hour = TimeDelta::hours(1);
    let past: Vec<DateTime<Utc>> = airings.iter().copied().filter(|a| *a <= now).collect();
    let mut free = now;
    let mut why = None;
    if let Some(last) = past.last()
        && *last + gap > free
    {
        free = *last + gap;
        why = Some(Reason::NewsGap);
    }
    let in_hour: Vec<DateTime<Utc>> = past.iter().copied().filter(|a| *a > now - hour).collect();
    let max = c.news_max_per_hour.max(1) as usize;
    if in_hour.len() >= max {
        // Free once enough of them are an hour old.
        let oldest_that_must_go = in_hour[in_hour.len() - max];
        let at = oldest_that_must_go + hour;
        if at > free {
            free = at;
            why = Some(Reason::NewsCap);
        }
    }
    match why {
        None => News::Go,
        Some(_) if free <= slot.deadline() => News::Wait(free),
        Some(r) => News::Skip(r),
    }
}
