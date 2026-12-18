use crate::event::Kind;
use crate::util::write_atomic;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const DEFAULT_BLOG_SITE: &str = "https://www.health-samurai.io";

/// The GitHub / blog collectors: `[writer.sources]` of `$RADIO_HOME/config.toml` (the shape of
/// the old top-level `writer.toml`, which only the migration and fixture dumps still read).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    pub github: GithubCfg,
    pub events: EventsCfg,
    pub filters: FiltersCfg,
    pub blog: BlogCfg,
    pub collect: CollectCfg,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GithubCfg {
    pub orgs: Vec<String>,
    /// `owner/name`.
    pub repos: Vec<String>,
    /// Page size for list endpoints (max 100).
    pub per_page: u32,
    /// Hard cap on pages fetched per endpoint per run.
    pub max_pages: u32,
    /// Max `search/issues` lookups per repo per run for first-time-contributor checks
    /// (search is rate-limited to 30/min).
    pub max_contributor_lookups: u32,
    /// Announce newly created private repos (default: only public ones).
    pub announce_private_new_repos: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EventsCfg {
    pub releases: bool,
    pub merged_prs: bool,
    pub new_repos: bool,
    pub first_time_contributors: bool,
    pub closed_milestones: bool,
    pub pushes: bool,
    pub comments: bool,
    pub ci_runs: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FiltersCfg {
    /// Logins never announced (case-insensitive; a trailing `[bot]` is ignored when comparing).
    /// Any login ending in `[bot]` is always treated as a bot.
    pub bot_logins: Vec<String>,
    /// Case-insensitive regexes matched against the title.
    pub title_patterns: Vec<String>,
    /// Labels (case-insensitive) that block an event.
    pub labels: Vec<String>,
    /// `owner/name` repos never announced.
    pub excluded_repos: Vec<String>,
    /// Releases are usually published by CI as `github-actions[bot]`; keep them even though
    /// the author is a bot. Set false to apply the bot rule to releases too.
    pub allow_bot_releases: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BlogCfg {
    pub enabled: bool,
    pub site: String,
    pub feed_url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CollectCfg {
    /// First `collect` (no watermark yet) looks this many days back.
    pub lookback_days: u32,
    /// Loop interval for `collect` without `--once`.
    pub interval_minutes: u32,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            version: 1,
            github: GithubCfg::default(),
            events: EventsCfg::default(),
            filters: FiltersCfg::default(),
            blog: BlogCfg::default(),
            collect: CollectCfg::default(),
        }
    }
}

impl Default for GithubCfg {
    fn default() -> Self {
        GithubCfg {
            orgs: vec![],
            repos: vec![],
            per_page: 50,
            max_pages: 3,
            max_contributor_lookups: 5,
            announce_private_new_repos: false,
        }
    }
}

impl Default for EventsCfg {
    fn default() -> Self {
        EventsCfg {
            releases: true,
            merged_prs: true,
            new_repos: true,
            first_time_contributors: true,
            closed_milestones: true,
            pushes: false,
            comments: false,
            ci_runs: false,
        }
    }
}

impl Default for FiltersCfg {
    fn default() -> Self {
        FiltersCfg {
            bot_logins: vec![
                "dependabot".into(),
                "renovate".into(),
                "github-actions".into(),
            ],
            title_patterns: vec![
                r"^\s*chore(\(.*?\))?!?:".into(),
                r"\bbump\b".into(),
                r"\bwip\b".into(),
            ],
            labels: vec![
                "security".into(),
                "confidential".into(),
                "do-not-announce".into(),
            ],
            excluded_repos: vec![],
            allow_bot_releases: true,
        }
    }
}

impl Default for BlogCfg {
    fn default() -> Self {
        BlogCfg {
            enabled: true,
            site: DEFAULT_BLOG_SITE.into(),
            feed_url: String::new(),
        }
    }
}

impl Default for CollectCfg {
    fn default() -> Self {
        CollectCfg {
            lookback_days: 3,
            interval_minutes: 15,
        }
    }
}

/// Config names of the event toggles, in wizard order.
pub const EVENT_TOGGLES: [(&str, &str); 8] = [
    ("releases", "Releases"),
    ("merged_prs", "Merged pull requests"),
    ("new_repos", "New repositories"),
    ("first_time_contributors", "First-time contributors"),
    ("closed_milestones", "Closed milestones"),
    ("pushes", "Pushes"),
    ("comments", "Comments"),
    ("ci_runs", "CI runs"),
];

impl EventsCfg {
    pub fn get(&self, name: &str) -> Option<bool> {
        Some(match name {
            "releases" => self.releases,
            "merged_prs" => self.merged_prs,
            "new_repos" => self.new_repos,
            "first_time_contributors" => self.first_time_contributors,
            "closed_milestones" => self.closed_milestones,
            "pushes" => self.pushes,
            "comments" => self.comments,
            "ci_runs" => self.ci_runs,
            _ => return None,
        })
    }

    pub fn set(&mut self, name: &str, on: bool) -> Result<()> {
        let slot = match name {
            "releases" => &mut self.releases,
            "merged_prs" => &mut self.merged_prs,
            "new_repos" => &mut self.new_repos,
            "first_time_contributors" => &mut self.first_time_contributors,
            "closed_milestones" => &mut self.closed_milestones,
            "pushes" => &mut self.pushes,
            "comments" => &mut self.comments,
            "ci_runs" => &mut self.ci_runs,
            _ => anyhow::bail!(
                "unknown event type '{name}' (known: {})",
                EVENT_TOGGLES.map(|t| t.0).join(", ")
            ),
        };
        *slot = on;
        Ok(())
    }

    /// Turn on exactly the listed toggles.
    pub fn only(names: &[String]) -> Result<Self> {
        let mut e = EventsCfg {
            releases: false,
            merged_prs: false,
            new_repos: false,
            first_time_contributors: false,
            closed_milestones: false,
            pushes: false,
            comments: false,
            ci_runs: false,
        };
        for n in names {
            e.set(n.trim(), true)?;
        }
        Ok(e)
    }

    /// Is this GitHub event kind enabled? (Blog posts are governed by `[blog].enabled`.)
    pub fn allows(&self, kind: Kind) -> bool {
        match kind {
            Kind::Release => self.releases,
            Kind::PrMerged => self.merged_prs,
            Kind::RepoCreated => self.new_repos,
            Kind::FirstContribution => self.first_time_contributors,
            Kind::MilestoneClosed => self.closed_milestones,
            Kind::Push => self.pushes,
            Kind::Comment => self.comments,
            Kind::CiRun => self.ci_runs,
            Kind::BlogPost => true,
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("read {} (run `radio-writer setup` first)", path.display()))?;
        Self::from_toml(&text).with_context(|| format!("parse {}", path.display()))
    }

    pub fn load_or_default(path: &Path) -> Result<Self> {
        if path.exists() {
            Self::load(path)
        } else {
            Ok(Self::default())
        }
    }

    pub fn from_toml(text: &str) -> Result<Self> {
        let cfg: Config = toml::from_str(text)?;
        Ok(cfg)
    }

    pub fn to_toml(&self) -> Result<String> {
        let body = toml::to_string_pretty(self)?;
        Ok(format!(
            "# Samurai Radio writer config. Written by `radio-writer setup`; safe to edit by hand.\n\
             # No secrets live here: GitHub access goes through the `gh` CLI's own login.\n\n{body}"
        ))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        write_atomic(path, self.to_toml()?.as_bytes())
    }
}
