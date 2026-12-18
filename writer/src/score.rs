//! Rule-based newsworthiness score in [0, 1] plus a human-readable reason.
//! T2 replaces/augments this with the LLM; it stays as the cheap pre-sort.

use crate::event::{Event, Kind};
use chrono::{DateTime, Utc};
use regex::Regex;
use std::sync::OnceLock;

fn semver() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\bv?(\d+)\.(\d+)(?:\.(\d+))?\b").unwrap())
}

fn has_label(ev: &Event, names: &[&str]) -> bool {
    ev.labels
        .iter()
        .any(|l| names.iter().any(|n| l.eq_ignore_ascii_case(n)))
}

pub fn base(kind: Kind) -> f64 {
    match kind {
        Kind::Release => 0.75,
        Kind::BlogPost => 0.70,
        Kind::FirstContribution => 0.70,
        Kind::RepoCreated => 0.60,
        Kind::MilestoneClosed => 0.55,
        Kind::PrMerged => 0.40,
        Kind::Push => 0.15,
        Kind::Comment => 0.10,
        Kind::CiRun => 0.10,
    }
}

/// Score an event (already past the filters).
pub fn score(ev: &Event, now: DateTime<Utc>) -> (f64, String) {
    let mut s = base(ev.kind);
    let mut why: Vec<String> = vec![ev.kind.as_str().replace('_', " ")];
    let title = ev.title.to_ascii_lowercase();
    match ev.kind {
        Kind::Release => {
            if has_label(ev, &["prerelease"])
                || title.contains("alpha")
                || title.contains("beta")
                || title.contains("-rc")
            {
                s -= 0.25;
                why.push("pre-release".into());
            } else if let Some(c) = semver().captures(&ev.title) {
                let major: u64 = c[1].parse().unwrap_or(0);
                let minor: u64 = c[2].parse().unwrap_or(0);
                let patch: u64 = c.get(3).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
                if major >= 1 && minor == 0 && patch == 0 {
                    s += 0.15;
                    why.push("major version".into());
                } else if patch == 0 {
                    s += 0.05;
                    why.push("minor version".into());
                } else {
                    s -= 0.1;
                    why.push("patch release".into());
                }
            }
        }
        Kind::PrMerged => {
            if has_label(ev, &["breaking", "breaking-change"]) || title.contains("breaking") {
                s += 0.15;
                why.push("breaking change".into());
            }
            if title.starts_with("feat") || has_label(ev, &["feature", "enhancement"]) {
                s += 0.15;
                why.push("feature".into());
            } else if title.starts_with("fix") || has_label(ev, &["bug"]) {
                s += 0.05;
                why.push("fix".into());
            } else if title.starts_with("docs")
                || title.starts_with("test")
                || title.starts_with("refactor")
                || title.starts_with("ci")
            {
                s -= 0.15;
                why.push("routine".into());
            }
        }
        Kind::BlogPost => {
            if title.contains("release") || has_label(ev, &["release", "releases", "news"]) {
                s += 0.1;
                why.push("release/news".into());
            }
        }
        Kind::RepoCreated if has_label(ev, &["fork"]) => {
            s -= 0.3;
            why.push("fork".into());
        }
        _ => {}
    }
    let age_days = (now - ev.ts).num_hours() as f64 / 24.0;
    if age_days >= 1.0 {
        let penalty = (0.04 * age_days.floor()).min(0.25);
        s -= penalty;
        why.push(format!("{}d old", age_days.floor() as i64));
    } else {
        why.push("fresh".into());
    }
    let s = (s.clamp(0.0, 1.0) * 100.0).round() / 100.0;
    (s, why.join("; "))
}

/// A filtered + scored event.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Scored {
    pub event: Event,
    pub score: f64,
    pub reason: String,
}

/// Sort newest-news-first: score desc, then newest, then id (stable).
pub fn rank(mut v: Vec<Scored>) -> Vec<Scored> {
    v.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap()
            .then(b.event.ts.cmp(&a.event.ts))
            .then(a.event.id.cmp(&b.event.id))
    });
    v
}
