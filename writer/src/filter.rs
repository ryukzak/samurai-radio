//! Never-announce rules. `check` returns `Some(reason)` when an event must be dropped.

use crate::config::Config;
use crate::event::{Event, Kind};
use anyhow::{Context, Result};
use regex::{Regex, RegexBuilder};

pub struct Filters {
    bots: Vec<String>,
    titles: Vec<(String, Regex)>,
    labels: Vec<String>,
    excluded: Vec<String>,
    allow_bot_releases: bool,
    events: crate::config::EventsCfg,
    blog_enabled: bool,
}

fn norm_login(s: &str) -> String {
    s.trim()
        .trim_start_matches('@')
        .to_ascii_lowercase()
        .trim_end_matches("[bot]")
        .to_string()
}

impl Filters {
    pub fn new(cfg: &Config) -> Result<Self> {
        let titles = cfg
            .filters
            .title_patterns
            .iter()
            .map(|p| {
                RegexBuilder::new(p)
                    .case_insensitive(true)
                    .build()
                    .map(|r| (p.clone(), r))
                    .with_context(|| format!("bad title pattern {p:?}"))
            })
            .collect::<Result<_>>()?;
        Ok(Filters {
            bots: cfg
                .filters
                .bot_logins
                .iter()
                .map(|b| norm_login(b))
                .collect(),
            titles,
            labels: cfg
                .filters
                .labels
                .iter()
                .map(|l| l.trim().to_ascii_lowercase())
                .collect(),
            excluded: cfg
                .filters
                .excluded_repos
                .iter()
                .map(|r| r.trim().to_ascii_lowercase())
                .collect(),
            allow_bot_releases: cfg.filters.allow_bot_releases,
            events: cfg.events.clone(),
            blog_enabled: cfg.blog.enabled,
        })
    }

    pub fn is_bot(&self, login: &str) -> bool {
        let l = login.trim().to_ascii_lowercase();
        l.ends_with("[bot]") || self.bots.contains(&norm_login(&l))
    }

    /// `None` = may be announced; `Some(reason)` = never announce.
    pub fn check(&self, ev: &Event) -> Option<String> {
        let enabled = if ev.kind == Kind::BlogPost {
            self.blog_enabled
        } else {
            self.events.allows(ev.kind)
        };
        if !enabled {
            return Some(format!("event type {} is off", ev.kind.as_str()));
        }
        if let Some(repo) = &ev.repo
            && self.excluded.contains(&repo.to_ascii_lowercase())
        {
            return Some(format!("repo {repo} excluded"));
        }
        if let Some(a) = &ev.actor
            && self.is_bot(a)
            && !(ev.kind == Kind::Release && self.allow_bot_releases)
        {
            return Some(format!("bot author {a}"));
        }
        // For first-contribution events, match the PR title, not our "First contribution..." prefix.
        let title = match ev.kind {
            Kind::FirstContribution => ev.title.split_once(": ").map(|x| x.1).unwrap_or(&ev.title),
            _ => &ev.title,
        };
        if let Some((p, _)) = self.titles.iter().find(|(_, r)| r.is_match(title)) {
            return Some(format!("title matches {p:?}"));
        }
        if let Some(l) = ev
            .labels
            .iter()
            .find(|l| self.labels.contains(&l.to_ascii_lowercase()))
        {
            return Some(format!("label {l:?}"));
        }
        None
    }
}
