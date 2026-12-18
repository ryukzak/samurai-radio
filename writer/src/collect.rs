//! Orchestration: run collectors, apply filters, score, store.

use crate::blog;
use crate::config::Config;
use crate::event::Event;
use crate::filter::Filters;
use crate::gh::GhApi;
use crate::score::{Scored, rank, score};
use crate::store::{InsertStats, Store};
use anyhow::Result;
use chrono::{DateTime, Utc};
use std::collections::HashSet;

pub struct Collected {
    pub events: Vec<Event>,
    pub warnings: Vec<String>,
}

/// Run every enabled collector for the window `[since, now]`. Failures of single sources
/// become warnings; the rest still returns. Events are unique by id, newest first.
/// `blog_since` is separate because feeds often carry day-precision dates (midnight), so an
/// incremental collect must look further back for the blog; dedupe makes that free.
pub fn collect_all(
    api: &dyn GhApi,
    fetch_feed: &dyn Fn(&str) -> Result<String>,
    cfg: &Config,
    since: DateTime<Utc>,
    blog_since: DateTime<Utc>,
) -> Collected {
    let mut warnings = Vec::new();
    let mut events = crate::github::collect_github(api, cfg, since, &mut warnings);
    if cfg.blog.enabled && !cfg.blog.feed_url.is_empty() {
        match fetch_feed(&cfg.blog.feed_url).and_then(|xml| blog::parse_feed(&xml, blog_since)) {
            Ok(v) => events.extend(v),
            Err(e) => warnings.push(format!("blog {}: {e:#}", cfg.blog.feed_url)),
        }
    }
    let mut seen = HashSet::new();
    events.retain(|e| seen.insert(e.id.clone()));
    events.sort_by(|a, b| b.ts.cmp(&a.ts).then(a.id.cmp(&b.id)));
    Collected { events, warnings }
}

pub struct Evaluated {
    /// Announceable, ranked by score.
    pub kept: Vec<Scored>,
    /// Never-announce, with the rule that dropped it.
    pub dropped: Vec<(Event, String)>,
}

pub fn evaluate(events: Vec<Event>, cfg: &Config, now: DateTime<Utc>) -> Result<Evaluated> {
    let filters = Filters::new(cfg)?;
    let mut kept = Vec::new();
    let mut dropped = Vec::new();
    for ev in events {
        match filters.check(&ev) {
            Some(reason) => dropped.push((ev, reason)),
            None => {
                let (s, reason) = score(&ev, now);
                kept.push(Scored {
                    event: ev,
                    score: s,
                    reason,
                });
            }
        }
    }
    Ok(Evaluated {
        kept: rank(kept),
        dropped,
    })
}

/// Store everything (kept and dropped) with dedupe by id.
pub fn store_all(store: &Store, ev: &Evaluated, now: DateTime<Utc>) -> Result<InsertStats> {
    let mut st = InsertStats::default();
    for k in &ev.kept {
        if store.insert(&k.event, now, None, Some((k.score, &k.reason)))? {
            st.new += 1
        } else {
            st.duplicate += 1
        }
    }
    for (e, why) in &ev.dropped {
        if store.insert(e, now, Some(why), None)? {
            st.new += 1
        } else {
            st.duplicate += 1
        }
    }
    Ok(st)
}

/// Real feed fetcher.
pub fn http_feed(url: &str) -> Result<String> {
    blog::http_get(url)
}
