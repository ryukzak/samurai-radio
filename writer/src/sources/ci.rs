//! W3: the CI feed of one repo: `gh run list --branch <default>`, folded per commit.
//!
//! - Every completed run on the default branch is grouped by its commit (`headSha`). Per
//!   workflow the newest run counts. A commit is red when any workflow failed (failure,
//!   timed_out, startup_failure), green when at least one passed and none failed; cancelled and
//!   skipped runs say nothing.
//! - Walking the commits oldest first: a red streak is ONE item ("main red", then "main still
//!   red: N commits in a row"), keyed by the streak's first commit so its id never changes while
//!   the streak grows (the later red commits' ids go to `folded`); the first green commit after
//!   it is "main green again"; a green commit whose run passed only on a retry (attempt > 1) is
//!   "flaky". Plain green commits are not news. A streak that is over gets `fixed: -25` in its
//!   score parts (and suggests news, not breaking).
//! - Item id: `ci:<repo>:run:<lowest run id of the commit>` (runs only get added later with
//!   higher ids, so the id is stable across scans).

use super::github::{gh_json, time};
use super::{Item, base, short};
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::collections::BTreeMap;

const RED: [&str; 3] = ["failure", "timed_out", "startup_failure"];

#[derive(Debug, Clone, PartialEq)]
enum Status {
    Red,
    Green,
    Unknown,
}

#[derive(Debug, Clone)]
struct Commit {
    sha: String,
    at: DateTime<Utc>,
    first_run: u64,
    title: String,
    status: Status,
    /// Workflows that failed, with the run URL of the first.
    failed: Vec<String>,
    failed_url: Option<String>,
    /// Workflows that passed on a retry.
    retried: Vec<String>,
    url: Option<String>,
    workflows: usize,
}

/// The default branch of `repo` (gh), else `main`.
fn default_branch(repo: &str) -> String {
    gh_json(&["repo", "view", repo, "--json", "defaultBranchRef"])
        .ok()
        .and_then(|v| v["defaultBranchRef"]["name"].as_str().map(String::from))
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| "main".into())
}

fn commits(runs: &Value, branch: &str) -> Vec<Commit> {
    // sha -> workflow -> newest run
    let mut by: BTreeMap<String, BTreeMap<String, &Value>> = BTreeMap::new();
    let mut first: BTreeMap<String, (u64, DateTime<Utc>)> = BTreeMap::new();
    for r in runs.as_array().into_iter().flatten() {
        if r["headBranch"].as_str() != Some(branch) || r["status"].as_str() != Some("completed") {
            continue;
        }
        let (Some(sha), Some(id), Some(at)) = (
            r["headSha"].as_str(),
            r["databaseId"].as_u64(),
            time(&r["createdAt"]),
        ) else {
            continue;
        };
        let f = first.entry(sha.to_string()).or_insert((id, at));
        f.0 = f.0.min(id);
        f.1 = f.1.min(at);
        let wf = r["workflowName"].as_str().unwrap_or("CI").to_string();
        let slot = by.entry(sha.to_string()).or_default();
        let newer = slot.get(&wf).is_none_or(|old| {
            (time(&old["createdAt"]), old["databaseId"].as_u64()) < (Some(at), Some(id))
        });
        if newer {
            slot.insert(wf, r);
        }
    }
    let mut v: Vec<Commit> = by
        .into_iter()
        .map(|(sha, wfs)| {
            let (first_run, at) = first[&sha];
            let mut failed = vec![];
            let mut failed_url = None;
            let mut retried = vec![];
            let mut green = false;
            let mut title = String::new();
            let mut url = None;
            for (wf, r) in &wfs {
                let c = r["conclusion"].as_str().unwrap_or("");
                if title.is_empty() {
                    title = r["displayTitle"].as_str().unwrap_or("").to_string();
                }
                if url.is_none() {
                    url = r["url"].as_str().map(String::from);
                }
                if RED.contains(&c) {
                    failed.push(wf.clone());
                    if failed_url.is_none() {
                        failed_url = r["url"].as_str().map(String::from);
                    }
                } else if c == "success" {
                    green = true;
                    if r["attempt"].as_u64().unwrap_or(1) > 1 {
                        retried.push(wf.clone());
                    }
                }
            }
            Commit {
                status: if !failed.is_empty() {
                    Status::Red
                } else if green {
                    Status::Green
                } else {
                    Status::Unknown
                },
                sha,
                at,
                first_run,
                title,
                failed,
                failed_url,
                retried,
                url,
                workflows: wfs.len(),
            }
        })
        .collect();
    v.sort_by(|a, b| a.at.cmp(&b.at).then(a.first_run.cmp(&b.first_run)));
    v
}

fn id(repo: &str, c: &Commit) -> String {
    format!("ci:{repo}:run:{}", c.first_run)
}

fn item(repo: &str, c: &Commit, branch: &str) -> Item {
    Item {
        id: id(repo, c),
        source: "ci".into(),
        repo: Some(repo.to_string()),
        title: String::new(),
        url: c.failed_url.clone().or(c.url.clone()),
        at: c.at,
        dedupe_key: Some(format!("sha:{}", short(&c.sha))),
        facts: vec![format!(
            "commit {} \"{}\" on {branch}",
            short(&c.sha),
            c.title
        )],
        ..Default::default()
    }
}

/// Fold the commits (oldest first) into items.
fn fold(repo: &str, branch: &str, cs: &[Commit]) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    // The open red streak: index into `out`, and how many commits it holds.
    let mut streak: Option<(usize, usize)> = None;
    for c in cs {
        match c.status {
            Status::Unknown => {}
            Status::Red => match &mut streak {
                Some((i, n)) => {
                    *n += 1;
                    let it = &mut out[*i];
                    it.folded.push(id(repo, c));
                    it.at = c.at;
                    it.title = format!(
                        "{branch} still red: {} failed, {n} commits in a row",
                        c.failed.join(", ")
                    );
                    if *n <= 6 {
                        it.facts.push(format!(
                            "also red: commit {} \"{}\" ({} failed)",
                            short(&c.sha),
                            c.title,
                            c.failed.join(", ")
                        ));
                    }
                    if let Some(u) = &c.failed_url {
                        it.url = Some(u.clone());
                    }
                }
                None => {
                    let mut it = item(repo, c, branch);
                    it.title = format!(
                        "{branch} red: {} failed ({} of {} workflows)",
                        c.failed.join(", "),
                        c.failed.len(),
                        c.workflows
                    );
                    it.facts.push(format!("failed: {}", c.failed.join(", ")));
                    it.score_parts = [("base".to_string(), base::CI_RED)].into();
                    it.kind_hint = Some("breaking".into());
                    it.seconds_hint = Some(15);
                    streak = Some((out.len(), 1));
                    out.push(it);
                }
            },
            Status::Green => {
                if let Some((i, n)) = streak.take() {
                    // The red story is over: it drops behind the news that it is fixed.
                    let red = &mut out[i];
                    red.score_parts.insert("fixed".into(), -25);
                    red.facts
                        .push(format!("green again since commit {}", short(&c.sha)));
                    red.kind_hint = Some("news".into());
                    let mut it = item(repo, c, branch);
                    it.title = format!(
                        "{branch} green again after {n} red commit{}",
                        if n == 1 { "" } else { "s" }
                    );
                    it.score_parts = [("base".to_string(), base::CI_GREEN_AGAIN)].into();
                    it.kind_hint = Some("news".into());
                    it.seconds_hint = Some(12);
                    out.push(it);
                } else if !c.retried.is_empty() {
                    let mut it = item(repo, c, branch);
                    it.title = format!(
                        "{branch} flaky: {} passed only on a retry",
                        c.retried.join(", ")
                    );
                    it.facts.push(format!("retried: {}", c.retried.join(", ")));
                    it.score_parts = [("base".to_string(), base::CI_FLAKY)].into();
                    it.kind_hint = Some("news".into());
                    it.seconds_hint = Some(12);
                    out.push(it);
                }
            }
        }
    }
    out
}

/// Items from recorded `gh run list` JSON (tests and the fold logic).
pub fn items_from(
    repo: &str,
    branch: &str,
    runs: &Value,
    since: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Vec<Item> {
    let cs: Vec<Commit> = commits(runs, branch)
        .into_iter()
        .filter(|c| c.at <= now)
        .collect();
    // Fold over everything fetched (a streak that began before `since` keeps its id), then
    // keep the items whose latest commit is in the window.
    fold(repo, branch, &cs)
        .into_iter()
        .filter(|i| i.at >= since)
        .collect()
}

/// CI items of `repo` (`OWNER/NAME`).
pub fn items(repo: &str, since: DateTime<Utc>, now: DateTime<Utc>) -> Result<Vec<Item>> {
    let branch = default_branch(repo);
    let runs = gh_json(&[
        "run",
        "list",
        "-R",
        repo,
        "--branch",
        &branch,
        "--limit",
        "100",
        "--json",
        "attempt,conclusion,createdAt,databaseId,displayTitle,event,headBranch,headSha,status,url,workflowName",
    ])?;
    Ok(items_from(repo, &branch, &runs, since, now))
}
