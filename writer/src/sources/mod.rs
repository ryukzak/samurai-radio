//! W3: the Writer desk's inbox (`radio-writer sources`): one list of everything worth a jingle,
//! from every `[[writer.repos]]` entry of config.toml.
//!
//! - [`git`]: local merges into the default branch and tags, read from every clone of an entry
//!   (a commit seen in several clones is one item).
//! - [`github`]: merged pull requests and releases (`gh`, when signed in).
//! - [`ci`]: CI runs on the default branch (`gh run list`), folded per commit: red, green again
//!   after red, flaky (passed on a retry).
//!
//! Each item has a stable id (`git:<repo>:sha:<7>`, `git:<repo>:tag:<name>`,
//! `gh:<repo>:pr:<n>`, `gh:<repo>:release:<tag>`, `ci:<repo>:run:<first run id of the
//! commit>`), a score with its parts, its age, a suggested kind and length, the user's state
//! (`inbox/state.json`) and the scripts / airs that used it. A local merge and its GitHub pull
//! request (same merge commit), or a tag and its release, are one item: the GitHub one, with the
//! git id in `folded`.
//!
//! Files (contracts/inbox.v1.schema.json): `$RADIO_HOME/inbox/items.json` is the cache (written
//! `.tmp` + rename after each refresh), `$RADIO_HOME/inbox/state.json` the seen/archived marks
//! ([`crate::inbox`]).

pub mod ci;
pub mod git;
pub mod github;

use crate::cfgfile::RepoEntry;
use anyhow::{Context, Result};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// The inbox's spool folder.
pub fn dir(home: &Path) -> PathBuf {
    home.join("inbox")
}

pub fn items_path(home: &Path) -> PathBuf {
    dir(home).join("items.json")
}

pub fn state_path(home: &Path) -> PathBuf {
    dir(home).join("state.json")
}

/// `--cached` is used without a refresh while the cache is younger than this.
pub const FRESH_MINUTES: i64 = 10;

/// One `used_in` entry: a script (or draft) that covers the item, and when it aired.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UsedIn {
    pub draft: String,
    #[serde(default)]
    pub script: Option<String>,
    #[serde(default)]
    pub aired_at: Option<String>,
}

/// One inbox item (inbox.v1 `$defs/item`).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Item {
    pub id: String,
    /// git | github | ci (inbox.v1 also allows calendar, blog, discord, station).
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub facts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    pub at: DateTime<Utc>,
    pub score: i64,
    /// base, size, bot, fixed (kept from the fetch), fresh, age, used (recomputed at every read).
    #[serde(default)]
    pub score_parts: BTreeMap<String, i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind_hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds_hint: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dedupe_key: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folded: Vec<String>,
    /// new | seen | archived ([`crate::inbox`]).
    #[serde(default = "new_state")]
    pub state: String,
    #[serde(default)]
    pub used_in: Vec<UsedIn>,
}

fn new_state() -> String {
    "new".into()
}

/// Feed health (inbox.v1 `$defs/feed`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Feed {
    pub source: String,
    pub name: String,
    pub ok: bool,
    pub fetched_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub new: u32,
    pub error: Option<String>,
}

/// `inbox/items.json` (inbox.v1 `$defs/items_file`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemsFile {
    pub v: u32,
    pub fetched_at: DateTime<Utc>,
    pub feeds: Vec<Feed>,
    pub items: Vec<Item>,
}

/// RFC 3339, whole seconds, `Z`.
pub fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// `abc1234` from a full sha.
pub fn short(sha: &str) -> &str {
    &sha[..sha.len().min(7)]
}

// ---------------------------------------------------------------- scoring

/// Base points per kind of item (before freshness, size, age and use).
pub mod base {
    pub const CI_RED: i64 = 60;
    pub const RELEASE: i64 = 55;
    pub const TAG: i64 = 50;
    pub const PR: i64 = 45;
    pub const MERGE: i64 = 45;
    pub const CI_GREEN_AGAIN: i64 = 40;
    pub const CI_FLAKY: i64 = 30;
}

/// Freshness bonus: under 1 h +20, 3 h +15, 6 h +10, a day +5.
pub fn fresh_points(hours: f64) -> i64 {
    match hours {
        h if h < 1.0 => 20,
        h if h < 3.0 => 15,
        h if h < 6.0 => 10,
        h if h < 24.0 => 5,
        _ => 0,
    }
}

/// Age penalty, as git news (W1): 1 point per 6 hours, at most 30.
pub fn age_points(hours: f64) -> i64 {
    -((hours.max(0.0) / 6.0).floor() as i64).min(30)
}

/// Already used in a script: -10; aired: -20.
pub fn used_points(used: &[UsedIn]) -> i64 {
    if used.iter().any(|u| u.aired_at.is_some()) {
        -20
    } else if used.is_empty() {
        0
    } else {
        -10
    }
}

/// Recompute fresh / age / used and the score (0..=100) as of `now`.
pub fn rescore(it: &mut Item, now: DateTime<Utc>) {
    let hours = (now - it.at).num_minutes() as f64 / 60.0;
    it.score_parts.insert("fresh".into(), fresh_points(hours));
    it.score_parts.insert("age".into(), age_points(hours));
    it.score_parts
        .insert("used".into(), used_points(&it.used_in));
    it.score = it.score_parts.values().sum::<i64>().clamp(0, 100);
}

/// "score 80 = base 60 + fresh 20": the breakdown in words, for the human listing.
pub fn why(it: &Item) -> String {
    let parts: Vec<String> = ["base", "size", "bot", "fixed", "fresh", "age", "used"]
        .iter()
        .filter_map(|k| it.score_parts.get(*k).filter(|v| **v != 0).map(|v| (k, v)))
        .map(|(k, v)| {
            if *v < 0 {
                format!("{k} {v}")
            } else {
                format!("{k} +{v}")
            }
        })
        .collect();
    format!("{} = {}", it.score, parts.join(" "))
}

// ---------------------------------------------------------------- gathering

/// The repos to read: every `[[writer.repos]]` entry, plus the old `[writer] repos` paths as
/// path-only entries.
pub struct Target {
    pub entry: RepoEntry,
    /// `OWNER/NAME`, or the first path as written: the `<repo>` of item ids.
    pub label: String,
}

impl Target {
    pub fn new(entry: RepoEntry) -> Self {
        let label = entry
            .github
            .clone()
            .or_else(|| entry.paths.first().cloned())
            .unwrap_or_else(|| "local".into());
        Target { entry, label }
    }
}

/// The repos of config.toml (`--repo`-independent); none = the git repo of `cwd`, if any
/// (callers pass one only when asked to: `--cwd-repo`).
pub fn targets(cfg: &crate::cfgfile::WriterConfig, cwd: Option<&Path>) -> Vec<Target> {
    let mut v: Vec<Target> = cfg.repos.iter().cloned().map(Target::new).collect();
    let covered: BTreeSet<PathBuf> = cfg
        .repos
        .iter()
        .flat_map(|r| r.local_paths())
        .map(|p| std::fs::canonicalize(&p).unwrap_or(p))
        .collect();
    for p in &cfg.settings.repos {
        let key = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
        if !covered.contains(&key) {
            v.push(Target::new(RepoEntry {
                github: None,
                paths: vec![p.display().to_string()],
            }));
        }
    }
    if v.is_empty()
        && let Some(d) = cwd
        && let Ok(r) = crate::gitlog::Repo::open(d)
    {
        let mut e = crate::weather::entry_for_dir(&r.path);
        e.paths = vec![r.path.display().to_string()];
        v.push(Target::new(e));
    }
    v
}

/// Whether gh may be asked, and why not.
pub fn gh_status(offline: bool) -> std::result::Result<(), String> {
    if offline {
        return Err("offline".into());
    }
    match crate::subproc::output(
        std::process::Command::new(github::gh_bin()).args([
            "auth",
            "status",
            "--hostname",
            "github.com",
        ]),
        crate::subproc::GH,
    ) {
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => Err("gh timed out".into()),
        Err(_) => Err("gh not installed".into()),
        Ok(o) if !o.status.success() => Err(gh_auth_failure(&o)),
        Ok(_) => Ok(()),
    }
}

/// Why `gh auth status` failed: a network error is not "not signed in".
fn gh_auth_failure(o: &std::process::Output) -> String {
    let err = crate::subproc::stderr_line(o).to_lowercase();
    let net = [
        "error connecting",
        "could not resolve",
        "dial tcp",
        "timeout",
        "timed out",
        "network is unreachable",
        "connection refused",
        "no such host",
    ];
    if net.iter().any(|n| err.contains(n)) {
        "gh cannot reach github.com (network)".into()
    } else {
        "gh not signed in".into()
    }
}

/// What one refresh produced for one feed.
pub struct FeedResult {
    pub feed: Feed,
    pub items: Vec<Item>,
}

fn feed(source: &str, name: &str, now: DateTime<Utc>, r: Result<Vec<Item>>) -> FeedResult {
    match r {
        Ok(items) => FeedResult {
            feed: Feed {
                source: source.into(),
                name: name.into(),
                ok: true,
                fetched_at: Some(now),
                new: 0,
                error: None,
            },
            items,
        },
        Err(e) => FeedResult {
            feed: Feed {
                source: source.into(),
                name: name.into(),
                ok: false,
                fetched_at: None,
                new: 0,
                error: Some(crate::util::one_line(&format!("{e:#}"))),
            },
            items: vec![],
        },
    }
}

/// Fetch every feed of every target (one thread per repo). `gh`: `Err(reason)` gives the
/// github and ci feeds that error instead of calling gh.
pub fn fetch(
    targets: &[Target],
    gh: &std::result::Result<(), String>,
    since: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Vec<FeedResult> {
    let mut out: Vec<Vec<FeedResult>> = Vec::new();
    std::thread::scope(|s| {
        let handles: Vec<_> = targets
            .iter()
            .map(|t| {
                s.spawn(move || {
                    let mut v = Vec::new();
                    if !t.entry.paths.is_empty() {
                        let paths = t.entry.local_paths();
                        crate::progress::stage(
                            "collect",
                            &format!("git {}: {} clone(s)", t.label, paths.len()),
                        );
                        v.push(feed(
                            "git",
                            &t.label,
                            now,
                            git::items(&t.label, t.entry.github.as_deref(), &paths, since, now),
                        ));
                    }
                    if let Some(repo) = &t.entry.github {
                        let err = |what: &str| -> Result<Vec<Item>> {
                            Err(anyhow::anyhow!(
                                "{}",
                                gh.clone().err().unwrap_or_else(|| what.into())
                            ))
                        };
                        if gh.is_ok() {
                            crate::progress::stage(
                                "collect",
                                &format!("gh {repo}: pull requests, releases, CI runs"),
                            );
                            v.push(feed("github", repo, now, github::items(repo, since, now)));
                            v.push(feed("ci", repo, now, ci::items(repo, since, now)));
                        } else {
                            v.push(feed("github", repo, now, err("gh")));
                            v.push(feed("ci", repo, now, err("gh")));
                        }
                    }
                    v
                })
            })
            .collect();
        for h in handles {
            out.push(h.join().unwrap_or_default());
        }
    });
    out.into_iter().flatten().collect()
}

/// One story told by git and GitHub (same merge commit, or a tag and its release, in one repo)
/// is one item: the GitHub one, with the git ids in `folded`.
pub fn fold(items: Vec<Item>) -> Vec<Item> {
    let mut primary: HashMap<(String, String), usize> = HashMap::new();
    let mut out: Vec<Item> = Vec::new();
    // GitHub items first, so they become the primaries.
    let mut sorted = items;
    sorted.sort_by_key(|i| (i.source != "github", i.id.clone()));
    for it in sorted {
        let key = match (&it.dedupe_key, it.source.as_str()) {
            (Some(k), "git" | "github") => Some((it.repo.clone().unwrap_or_default(), k.clone())),
            _ => None,
        };
        if let Some(k) = &key
            && let Some(&i) = primary.get(k)
        {
            let p = &mut out[i];
            p.folded.push(it.id.clone());
            p.folded.extend(it.folded.iter().cloned());
            if p.author.is_none() {
                p.author = it.author.clone();
            }
            for f in it.facts {
                if !p.facts.contains(&f) {
                    p.facts.push(f);
                }
            }
            continue;
        }
        if let Some(k) = key {
            primary.insert(k, out.len());
        }
        out.push(it);
    }
    // A CI item names the pull request / merge its commit came from.
    let stories: HashMap<(String, String), String> = out
        .iter()
        .filter(|i| i.source != "ci")
        .filter_map(|i| {
            Some((
                (i.repo.clone().unwrap_or_default(), i.dedupe_key.clone()?),
                i.title.clone(),
            ))
        })
        .collect();
    for it in out.iter_mut().filter(|i| i.source == "ci") {
        if let Some(k) = &it.dedupe_key
            && let Some(t) = stories.get(&(it.repo.clone().unwrap_or_default(), k.clone()))
        {
            it.facts.push(format!("the commit is {t}"));
        }
    }
    out
}

// ---------------------------------------------------------------- state and use

/// Item id -> its state from `inbox/state.json` (absent = new).
pub fn read_states(home: &Path) -> HashMap<String, String> {
    let Ok(t) = std::fs::read_to_string(state_path(home)) else {
        return HashMap::new();
    };
    let Ok(v) = serde_json::from_str::<Value>(&t) else {
        return HashMap::new();
    };
    v["items"]
        .as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(k, x)| Some((k.clone(), x["state"].as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

fn json_files(dir: &Path, suffix: &str) -> Vec<Value> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut v: Vec<(String, Value)> = rd
        .flatten()
        .filter(|f| f.file_name().to_string_lossy().ends_with(suffix))
        .filter_map(|f| {
            let j = serde_json::from_str(&std::fs::read_to_string(f.path()).ok()?).ok()?;
            Some((f.file_name().to_string_lossy().into_owned(), j))
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v.into_iter().map(|(_, j)| j).collect()
}

/// Inbox item id -> the scripts that cite it (`sources[].id`), with when each aired (the
/// newest `aired/` record of that script); drafts (`drafts/<id>/draft.json`) that cite it and
/// were never published add an entry with `script: null`.
pub fn usage(home: &Path) -> HashMap<String, Vec<UsedIn>> {
    let mut aired: HashMap<String, String> = HashMap::new();
    for a in json_files(&home.join("aired"), ".aired.json") {
        if let (Some(s), Some(at)) = (a["script_id"].as_str(), a["aired_at"].as_str()) {
            let newer = aired.get(s).is_none_or(|old| {
                crate::util::parse_ts(Some(&Value::from(at)))
                    > crate::util::parse_ts(Some(&Value::from(old.as_str())))
            });
            if newer {
                aired.insert(s.to_string(), at.to_string());
            }
        }
    }
    let mut out: HashMap<String, Vec<UsedIn>> = HashMap::new();
    let mut drafts_published: BTreeSet<String> = BTreeSet::new();
    for s in json_files(&home.join("scripts"), ".script.json") {
        let Some(id) = s["id"].as_str() else { continue };
        let draft = s["draft"]["id"].as_str().unwrap_or(id).to_string();
        drafts_published.insert(draft.clone());
        for src in s["sources"].as_array().into_iter().flatten() {
            if let Some(item) = src["id"].as_str() {
                let u = UsedIn {
                    draft: draft.clone(),
                    script: Some(id.to_string()),
                    aired_at: aired.get(id).cloned(),
                };
                let v = out.entry(item.to_string()).or_default();
                if !v.contains(&u) {
                    v.push(u);
                }
            }
        }
    }
    if let Ok(rd) = std::fs::read_dir(home.join("drafts")) {
        let mut ds: Vec<PathBuf> = rd.flatten().map(|d| d.path().join("draft.json")).collect();
        ds.sort();
        for p in ds {
            let Some(d) = std::fs::read_to_string(&p)
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            else {
                continue;
            };
            let Some(id) = d["id"].as_str() else { continue };
            if drafts_published.contains(id) {
                continue;
            }
            for src in d["sources"].as_array().into_iter().flatten() {
                if let Some(item) = src["id"].as_str() {
                    out.entry(item.to_string()).or_default().push(UsedIn {
                        draft: id.to_string(),
                        script: None,
                        aired_at: None,
                    });
                }
            }
        }
    }
    out
}

/// Fill state and used_in from the files, and rescore as of `now`.
pub fn annotate(items: &mut [Item], home: &Path, now: DateTime<Utc>) {
    let states = read_states(home);
    let used = usage(home);
    for it in items.iter_mut() {
        it.state = states.get(&it.id).cloned().unwrap_or_else(new_state);
        let mut u: Vec<UsedIn> = Vec::new();
        for id in std::iter::once(&it.id).chain(it.folded.iter()) {
            for x in used.get(id).into_iter().flatten() {
                if !u.contains(x) {
                    u.push(x.clone());
                }
            }
        }
        it.used_in = u;
        rescore(it, now);
    }
}

/// Best first: score, then newest, then id.
pub fn sort(items: &mut [Item]) {
    items.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then(b.at.cmp(&a.at))
            .then(a.id.cmp(&b.id))
    });
}

// ---------------------------------------------------------------- cache

pub fn read_cache(home: &Path) -> Option<ItemsFile> {
    let t = std::fs::read_to_string(items_path(home)).ok()?;
    serde_json::from_str(&t).ok()
}

pub fn write_cache(home: &Path, f: &ItemsFile) -> Result<()> {
    let mut j = serde_json::to_string_pretty(&inbox_json(f))?;
    j.push('\n');
    crate::util::write_atomic(&items_path(home), j.as_bytes())
        .with_context(|| format!("write {}", items_path(home).display()))
}

/// The items file as inbox.v1 JSON (whole-second times).
pub fn inbox_json(f: &ItemsFile) -> Value {
    let mut v = serde_json::to_value(f).unwrap_or_default();
    v["fetched_at"] = Value::from(ts(f.fetched_at));
    for (i, it) in f.items.iter().enumerate() {
        v["items"][i]["at"] = Value::from(ts(it.at));
    }
    for (i, fd) in f.feeds.iter().enumerate() {
        v["feeds"][i]["fetched_at"] = fd.fetched_at.map(ts).map(Value::from).unwrap_or_default();
    }
    v
}

/// A refresh: fetch every feed, keep the old items of a feed that failed this time (with the
/// feed marked failed), fold, annotate, count what is new per feed, write the cache.
pub fn refresh(
    home: &Path,
    targets: &[Target],
    gh: &std::result::Result<(), String>,
    since: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Result<ItemsFile> {
    let old = read_cache(home);
    let old_ids: Option<BTreeSet<String>> = old.as_ref().map(|o| {
        o.items
            .iter()
            .flat_map(|i| std::iter::once(i.id.clone()).chain(i.folded.iter().cloned()))
            .collect()
    });
    let results = fetch(targets, gh, since, now);
    let mut feeds = Vec::new();
    let mut items = Vec::new();
    for mut r in results {
        if !r.feed.ok
            && let Some(o) = &old
        {
            // Keep what this feed gave last time; its health says it failed.
            r.feed.fetched_at = o
                .feeds
                .iter()
                .find(|f| f.source == r.feed.source && f.name == r.feed.name)
                .and_then(|f| f.fetched_at);
            items.extend(
                o.items
                    .iter()
                    .filter(|i| {
                        i.source == r.feed.source && i.repo.as_deref() == Some(&r.feed.name)
                    })
                    .cloned(),
            );
        }
        r.feed.new = r
            .items
            .iter()
            .filter(|i| old_ids.as_ref().is_none_or(|o| !o.contains(&i.id)))
            .count() as u32;
        feeds.push(r.feed);
        items.extend(r.items);
    }
    crate::progress::check_cancel();
    let mut items = fold(items);
    annotate(&mut items, home, now);
    sort(&mut items);
    let f = ItemsFile {
        v: 1,
        fetched_at: now,
        feeds,
        items,
    };
    crate::progress::stage("write", &items_path(home).display().to_string());
    write_cache(home, &f)?;
    Ok(f)
}

// ---------------------------------------------------------------- the listing

/// What `sources` shows (the cache keeps everything).
#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub since: Option<DateTime<Utc>>,
    /// `OWNER/NAME`, a name, or a path (matched case-insensitively against the item's repo).
    pub repos: Vec<String>,
    /// git | gh | github | ci.
    pub kinds: Vec<String>,
    pub min_score: Option<i64>,
    pub include_archived: bool,
    pub limit: Option<usize>,
}

impl Filter {
    pub fn keep(&self, it: &Item) -> bool {
        if self.since.is_some_and(|s| it.at < s) {
            return false;
        }
        if !self.include_archived && it.state == "archived" {
            return false;
        }
        if self.min_score.is_some_and(|m| it.score < m) {
            return false;
        }
        if !self.kinds.is_empty()
            && !self.kinds.iter().any(|k| {
                let k = if k == "gh" { "github" } else { k.as_str() };
                k == it.source
            })
        {
            return false;
        }
        if !self.repos.is_empty() {
            let r = it.repo.clone().unwrap_or_default().to_lowercase();
            let name = r.rsplit('/').next().unwrap_or(&r).to_string();
            if !self.repos.iter().any(|x| {
                let x = x.to_lowercase();
                r == x || name == x || r.contains(&x)
            }) {
                return false;
            }
        }
        true
    }

    pub fn apply(&self, items: &[Item]) -> Vec<Item> {
        let v: Vec<Item> = items.iter().filter(|i| self.keep(i)).cloned().collect();
        match self.limit {
            Some(n) => v.into_iter().take(n).collect(),
            None => v,
        }
    }
}

/// `12m`, `3h`, `2d`, `in 1h`.
pub fn age(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let m = (now - at).num_minutes();
    let (m, pre) = if m < 0 { (-m, "in ") } else { (m, "") };
    let s = if m < 60 {
        format!("{m}m")
    } else if m < 48 * 60 {
        format!("{}h", m / 60)
    } else {
        format!("{}d", m / (24 * 60))
    };
    format!("{pre}{s}")
}

/// Short state column: `● new`, `· seen`, `archived`, `▶ aired`, `✎ <script>`.
pub fn state_mark(it: &Item) -> String {
    if it.used_in.iter().any(|u| u.aired_at.is_some()) {
        return "▶ aired".into();
    }
    if let Some(u) = it.used_in.first() {
        return format!(
            "✎ {}",
            crate::util::truncate(u.script.as_ref().unwrap_or(&u.draft), 28)
        );
    }
    match it.state.as_str() {
        "new" => "● new".into(),
        "seen" => "· seen".into(),
        s => s.into(),
    }
}

/// The source column: git, gh, ci.
pub fn src_short(s: &str) -> &str {
    if s == "github" { "gh" } else { s }
}

/// The human listing.
pub fn table(items: &[Item], feeds: &[Feed], now: DateTime<Utc>) -> String {
    let mut s = String::new();
    s.push_str("FEEDS\n");
    for f in feeds {
        s.push_str(&format!(
            "  {:<4} {:<34} {}\n",
            src_short(&f.source),
            crate::util::truncate(&f.name, 34),
            if f.ok {
                format!("ok, {} new", f.new)
            } else {
                format!("ERROR {}", f.error.clone().unwrap_or_default())
            }
        ));
    }
    s.push_str(&format!(
        "INBOX ({} items)\n  score src  {:<24} {:<58} {:>6}  state\n",
        items.len(),
        "repo",
        "title",
        "age"
    ));
    for it in items {
        let repo = it.repo.clone().unwrap_or_default();
        let repo = repo.rsplit('/').next().unwrap_or(&repo).to_string();
        s.push_str(&format!(
            "  {:>5} {:<4} {:<24} {:<58} {:>6}  {}\n",
            it.score,
            src_short(&it.source),
            crate::util::truncate(&repo, 24),
            crate::util::truncate(&it.title, 58),
            age(it.at, now),
            state_mark(it)
        ));
    }
    s
}

/// Default look-back of `sources`.
pub fn default_since(now: DateTime<Utc>) -> DateTime<Utc> {
    now - Duration::days(7)
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;
    use std::process::{ExitStatus, Output};

    #[test]
    fn gh_auth_network_errors_are_not_signed_out() {
        let o = |err: &str| Output {
            status: ExitStatus::from_raw(256),
            stdout: vec![],
            stderr: err.as_bytes().to_vec(),
        };
        assert_eq!(
            super::gh_auth_failure(&o(
                "error connecting to api.github.com\ncheck your internet connection"
            )),
            "gh cannot reach github.com (network)"
        );
        assert_eq!(
            super::gh_auth_failure(&o("You are not logged into any GitHub hosts.")),
            "gh not signed in"
        );
    }
}
