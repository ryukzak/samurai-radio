//! W3: the GitHub feed of one repo, through the signed-in `gh` CLI (read-only calls): merged
//! pull requests (`gh pr list --state merged`) and releases (`gh release list`).

use super::{Item, base, short};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::process::Command;

/// The `gh` binary, for every gh call of the writer: `$RADIO_WRITER_GH`, else `gh` on PATH.
/// Tests set it to a stub (or to a missing path), so they never reach a real gh.
pub fn gh_bin() -> String {
    std::env::var("RADIO_WRITER_GH").unwrap_or_else(|_| "gh".into())
}

/// Run `gh <args>` and parse its JSON stdout.
pub fn gh_json(args: &[&str]) -> Result<Value> {
    let out = Command::new(gh_bin())
        .args(args)
        .output()
        .context("run gh")?;
    if !out.status.success() {
        bail!(
            "gh {} {}: {}",
            args.first().unwrap_or(&""),
            args.get(1).unwrap_or(&""),
            crate::util::one_line(&String::from_utf8_lossy(&out.stderr))
        );
    }
    serde_json::from_slice(&out.stdout).context("gh: bad JSON")
}

pub(crate) fn time(v: &Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(v.as_str()?)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

/// A person from gh's `author` object: the name when set, else the login; bots left out.
pub(crate) fn person(a: &Value) -> Option<String> {
    let login = a["login"].as_str().unwrap_or("");
    if a["is_bot"].as_bool() == Some(true)
        || login.ends_with("[bot]")
        || crate::people::is_bot(login, "")
    {
        return None;
    }
    let name = a["name"].as_str().unwrap_or("").trim();
    let n = if name.is_empty() { login } else { name };
    (!n.is_empty()).then(|| n.to_string())
}

pub fn pr_item(repo: &str, p: &Value) -> Option<Item> {
    let n = p["number"].as_u64()?;
    let at = time(&p["mergedAt"])?;
    let title = p["title"].as_str().unwrap_or("").trim().to_string();
    let add = p["additions"].as_i64().unwrap_or(0);
    let del = p["deletions"].as_i64().unwrap_or(0);
    let files = p["changedFiles"].as_i64().unwrap_or(0);
    let sha = p["mergeCommit"]["oid"].as_str().unwrap_or("");
    let mut facts = vec![format!("+{add} -{del}, {files} file(s)")];
    if let Some(b) = p["headRefName"].as_str() {
        facts.push(format!("branch {b}"));
    }
    if !sha.is_empty() {
        facts.push(format!("merge commit {}", short(sha)));
    }
    let body = p["body"].as_str().unwrap_or("").trim();
    let author = person(&p["author"]);
    let mut parts: std::collections::BTreeMap<String, i64> = [
        ("base".to_string(), base::PR),
        ("size".to_string(), ((add + del) / 100).min(8)),
    ]
    .into();
    if author.is_none() && p["author"]["login"].as_str().is_some() {
        // A bot's pull request (dependency bumps and the like).
        parts.insert("bot".into(), -25);
    }
    Some(Item {
        id: format!("gh:{repo}:pr:{n}"),
        source: "github".into(),
        repo: Some(repo.to_string()),
        title: format!("PR #{n} merged: {title}"),
        summary: Some(title.clone()),
        facts,
        body: (!body.is_empty()).then(|| crate::util::truncate(body, 3000)),
        url: p["url"].as_str().map(String::from),
        author,
        at,
        score_parts: parts,
        kind_hint: Some("news".into()),
        seconds_hint: Some(20),
        dedupe_key: (!sha.is_empty()).then(|| format!("sha:{}", short(sha))),
        ..Default::default()
    })
}

pub fn release_item(repo: &str, r: &Value, now: DateTime<Utc>) -> Option<Item> {
    if r["isDraft"].as_bool() == Some(true) {
        return None;
    }
    let tag = r["tagName"].as_str()?;
    let at = time(&r["publishedAt"]).or_else(|| time(&r["createdAt"]))?;
    let name = r["name"].as_str().unwrap_or("").trim();
    let fresh = (now - at).num_hours() < 12;
    let mut facts = vec![];
    if r["isPrerelease"].as_bool() == Some(true) {
        facts.push("pre-release".to_string());
    }
    Some(Item {
        id: format!("gh:{repo}:release:{tag}"),
        source: "github".into(),
        repo: Some(repo.to_string()),
        title: if name.is_empty() || name == tag {
            format!("release {tag}")
        } else {
            format!("release {tag} \"{name}\"")
        },
        facts,
        url: Some(format!("https://github.com/{repo}/releases/tag/{tag}")),
        at,
        score_parts: [("base".to_string(), base::RELEASE)].into(),
        kind_hint: Some(if fresh { "breaking" } else { "news" }.into()),
        seconds_hint: Some(if fresh { 15 } else { 20 }),
        dedupe_key: Some(format!("tag:{tag}")),
        ..Default::default()
    })
}

/// Merged PRs and releases of `repo` (`OWNER/NAME`) since `since`.
pub fn items(repo: &str, since: DateTime<Utc>, now: DateTime<Utc>) -> Result<Vec<Item>> {
    let prs = gh_json(&[
        "pr",
        "list",
        "-R",
        repo,
        "--state",
        "merged",
        "--limit",
        "50",
        "--json",
        "number,title,author,mergedAt,mergeCommit,url,additions,deletions,changedFiles,headRefName,body",
    ])?;
    let rels = gh_json(&[
        "release",
        "list",
        "-R",
        repo,
        "--limit",
        "20",
        "--json",
        "name,tagName,publishedAt,createdAt,isDraft,isPrerelease",
    ])?;
    let mut v: Vec<Item> = prs
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| pr_item(repo, p))
        .chain(
            rels.as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| release_item(repo, r, now)),
        )
        .filter(|i| i.at >= since && i.at <= now)
        .collect();
    v.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(v)
}
