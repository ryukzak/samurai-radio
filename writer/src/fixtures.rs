//! `dump-fixtures`: record a sanitized real sample (public repos only) for offline replay,
//! and load it back for tests and `preview --fixtures`.

use crate::blog;
use crate::collect::{Collected, collect_all};
use crate::config::Config;
use crate::gh::{GhApi, Recorder, Replay};
use crate::util::write_atomic;
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

pub const GITHUB_FILE: &str = "github.json";
pub const BLOG_FILE: &str = "blog.xml";
pub const CONFIG_FILE: &str = "writer.toml";

#[derive(Serialize, Deserialize)]
struct GithubDump {
    recorded_at: DateTime<Utc>,
    days: u32,
    note: String,
    responses: BTreeMap<String, Value>,
}

pub struct Fixture {
    pub cfg: Config,
    pub recorded_at: DateTime<Utc>,
    pub days: u32,
    pub replay: Replay,
    pub blog_xml: Option<String>,
}

impl Fixture {
    pub fn load(dir: &Path) -> Result<Self> {
        let cfg = Config::load(&dir.join(CONFIG_FILE))?;
        let gh: GithubDump = serde_json::from_str(
            &std::fs::read_to_string(dir.join(GITHUB_FILE))
                .with_context(|| format!("read {}/{GITHUB_FILE}", dir.display()))?,
        )?;
        let blog_xml = std::fs::read_to_string(dir.join(BLOG_FILE)).ok();
        Ok(Fixture {
            cfg,
            recorded_at: gh.recorded_at,
            days: gh.days,
            replay: Replay {
                responses: gh.responses,
            },
            blog_xml,
        })
    }

    pub fn since(&self) -> DateTime<Utc> {
        self.recorded_at - Duration::days(self.days as i64)
    }

    /// Replay the collectors exactly as they ran at dump time.
    pub fn collect(&self, cfg: &Config, since: DateTime<Utc>) -> Collected {
        let xml = self.blog_xml.clone();
        let fetch = move |_: &str| xml.clone().context("fixture has no blog.xml");
        collect_all(&self.replay, &fetch, cfg, since, since)
    }
}

pub struct DumpReport {
    pub responses: usize,
    pub events: usize,
    pub skipped_private: Vec<String>,
    pub warnings: Vec<String>,
    pub bytes: usize,
}

/// Record a real sample. Private repos are refused; responses are sanitized before they
/// reach the collectors or disk (see [`crate::gh::sanitize`]).
pub fn dump(
    api: &dyn GhApi,
    fetch_feed: &dyn Fn(&str) -> Result<String>,
    mut cfg: Config,
    dir: &Path,
    days: u32,
    blog_items: usize,
    now: DateTime<Utc>,
) -> Result<DumpReport> {
    let mut skipped_private = Vec::new();
    let mut public = Vec::new();
    for r in &cfg.github.repos {
        let info = api.get(&format!("repos/{r}"))?;
        if info.get("private").and_then(Value::as_bool) != Some(false) {
            skipped_private.push(r.clone());
        } else {
            public.push(r.clone());
        }
    }
    if public.is_empty() {
        bail!("no public repos to dump (private repos are never written to fixtures)");
    }
    cfg.github.repos = public;
    cfg.github.announce_private_new_repos = false;

    let rec = Recorder::new(api);
    let feed_xml: RefCell<Option<String>> = RefCell::new(None);
    let fetch = |url: &str| -> Result<String> {
        let xml = blog::trim_feed(&fetch_feed(url)?, blog_items);
        // Feeds carry author emails ("noreply@... (Name)"); keep only the name part.
        let xml = regex::Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}")
            .unwrap()
            .replace_all(&xml, "author@redacted.invalid")
            .into_owned();
        *feed_xml.borrow_mut() = Some(xml.clone());
        Ok(xml)
    };
    let since = now - Duration::days(days as i64);
    let got = collect_all(&rec, &fetch, &cfg, since, since);

    let dumped = GithubDump {
        recorded_at: now,
        days,
        note: "Sanitized sample of public HealthSamurai GitHub data recorded by `radio-writer dump-fixtures`. \
               Emails, tokens, API URLs and private repos removed; bodies trimmed."
            .into(),
        responses: rec.log.into_inner().unwrap(),
    };
    let json = serde_json::to_string_pretty(&dumped)?;
    // Final guard: never commit anything token-shaped.
    if crate::gh::redact(&json) != json {
        bail!("refusing to write fixtures: token-shaped string survived sanitizing");
    }
    std::fs::create_dir_all(dir)?;
    write_atomic(&dir.join(GITHUB_FILE), json.as_bytes())?;
    let mut bytes = json.len();
    if let Some(xml) = feed_xml.into_inner() {
        bytes += xml.len();
        write_atomic(&dir.join(BLOG_FILE), xml.as_bytes())?;
    }
    let toml = cfg.to_toml()?;
    bytes += toml.len();
    write_atomic(&dir.join(CONFIG_FILE), toml.as_bytes())?;
    Ok(DumpReport {
        responses: dumped.responses.len(),
        events: got.events.len(),
        skipped_private,
        warnings: got.warnings,
        bytes,
    })
}
