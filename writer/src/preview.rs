//! Human-readable preview of what would be announced.

use crate::collect::Evaluated;
use crate::util::{ago, truncate};
use chrono::{DateTime, Utc};
use std::collections::BTreeMap;
use std::fmt::Write;

pub fn render(ev: &Evaluated, now: DateTime<Utc>, show_dropped: bool) -> String {
    let mut o = String::new();
    let _ = writeln!(o, "WOULD ANNOUNCE ({})", ev.kept.len());
    if ev.kept.is_empty() {
        let _ = writeln!(o, "  (nothing in this window passed the filters)");
    }
    for s in &ev.kept {
        let e = &s.event;
        let whereabouts = e.repo.clone().unwrap_or_else(|| "blog".into());
        let by = e
            .actor
            .as_deref()
            .map(|a| format!(" by {a}"))
            .unwrap_or_default();
        let _ = writeln!(
            o,
            "  {:.2}  {:<18} {:<34} {}{}",
            s.score,
            e.kind.as_str(),
            truncate(&whereabouts, 34),
            truncate(&e.title, 80),
            by
        );
        let _ = writeln!(
            o,
            "        why: {}  |  {}  |  {}",
            s.reason,
            ago(e.ts, now),
            e.url
        );
    }
    let mut by_rule: BTreeMap<String, usize> = BTreeMap::new();
    for (_, why) in &ev.dropped {
        let bucket = why.split(' ').take(2).collect::<Vec<_>>().join(" ");
        *by_rule.entry(bucket).or_default() += 1;
    }
    let _ = writeln!(o);
    let _ = write!(o, "NEVER ANNOUNCE ({})", ev.dropped.len());
    if !by_rule.is_empty() {
        let parts: Vec<String> = by_rule.iter().map(|(k, v)| format!("{k}: {v}")).collect();
        let _ = write!(o, "  [{}]", parts.join(", "));
    }
    let _ = writeln!(o);
    if show_dropped {
        for (e, why) in &ev.dropped {
            let whereabouts = e.repo.clone().unwrap_or_else(|| "blog".into());
            let _ = writeln!(
                o,
                "  -  {:<18} {:<34} {}  <- {}",
                e.kind.as_str(),
                truncate(&whereabouts, 34),
                truncate(&e.title, 70),
                why
            );
        }
    } else if !ev.dropped.is_empty() {
        let _ = writeln!(o, "  (add --show-dropped to list them)");
    }
    o
}

/// Fetch the last `days` live (GitHub via gh, blog via HTTP), filter, score, render.
/// Nothing is stored. Returns the evaluation too, for `--json`.
pub fn live(
    cfg: &crate::config::Config,
    days: u32,
    now: DateTime<Utc>,
) -> anyhow::Result<(Evaluated, Vec<String>)> {
    let since = now - chrono::Duration::days(days as i64);
    let got = crate::collect::collect_all(
        &crate::gh::GhCli,
        &crate::collect::http_feed,
        cfg,
        since,
        since,
    );
    let ev = crate::collect::evaluate(got.events, cfg, now)?;
    Ok((ev, got.warnings))
}

pub fn header(cfg: &crate::config::Config, days: u32, now: DateTime<Utc>) -> String {
    let since = now - chrono::Duration::days(days as i64);
    let blog = if cfg.blog.enabled && !cfg.blog.feed_url.is_empty() {
        cfg.blog.feed_url.as_str()
    } else {
        "off"
    };
    format!(
        "Preview: last {days} days ({} .. {} UTC)\n  repos: {}\n  orgs (new repos): {}\n  blog: {blog}\n",
        since.format("%Y-%m-%d %H:%M"),
        now.format("%Y-%m-%d %H:%M"),
        if cfg.github.repos.is_empty() {
            "(none)".to_string()
        } else {
            cfg.github.repos.join(", ")
        },
        if cfg.github.orgs.is_empty() {
            "(none)".to_string()
        } else {
            cfg.github.orgs.join(", ")
        },
    )
}
