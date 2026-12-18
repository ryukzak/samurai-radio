use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Github,
    Blog,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Github => "github",
            Source::Blog => "blog",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "github" => Some(Source::Github),
            "blog" => Some(Source::Blog),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Release,
    PrMerged,
    RepoCreated,
    FirstContribution,
    MilestoneClosed,
    Push,
    Comment,
    CiRun,
    BlogPost,
}

impl Kind {
    pub const ALL: [Kind; 9] = [
        Kind::Release,
        Kind::PrMerged,
        Kind::RepoCreated,
        Kind::FirstContribution,
        Kind::MilestoneClosed,
        Kind::Push,
        Kind::Comment,
        Kind::CiRun,
        Kind::BlogPost,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Release => "release",
            Kind::PrMerged => "pr_merged",
            Kind::RepoCreated => "repo_created",
            Kind::FirstContribution => "first_contribution",
            Kind::MilestoneClosed => "milestone_closed",
            Kind::Push => "push",
            Kind::Comment => "comment",
            Kind::CiRun => "ci_run",
            Kind::BlogPost => "blog_post",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Kind::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

/// One normalized thing that happened. `id` is a stable hash of the source's natural key,
/// so the same release/PR/post always gets the same id (dedupe across runs).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub id: String,
    pub source: Source,
    pub kind: Kind,
    /// `owner/name` for GitHub events; `None` for the blog.
    pub repo: Option<String>,
    /// GitHub login or blog author name.
    pub actor: Option<String>,
    pub title: String,
    pub url: String,
    pub ts: DateTime<Utc>,
    /// GitHub labels / blog categories. Releases also carry a synthetic `prerelease` label.
    #[serde(default)]
    pub labels: Vec<String>,
    /// Short plain-text excerpt (PR/release body, post description), for the T2 writer.
    #[serde(default)]
    pub summary: Option<String>,
}

/// `<source>-<kind>-<16 hex>` from sha256 of the natural key. Matches the script id pattern.
pub fn stable_id(source: Source, kind: Kind, natural_key: &str) -> String {
    let mut h = Sha256::new();
    h.update(source.as_str().as_bytes());
    h.update(b"\0");
    h.update(kind.as_str().as_bytes());
    h.update(b"\0");
    h.update(natural_key.as_bytes());
    let d = h.finalize();
    let hex: String = d.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}", source.as_str(), kind.as_str(), hex)
}
