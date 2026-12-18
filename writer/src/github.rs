//! GitHub collectors: releases, merged PRs, first-time contributors, closed milestones,
//! new org repos, and (opt-in) pushes, comments and CI runs. All via [`GhApi`].

use crate::config::Config;
use crate::event::{Event, Kind, Source, stable_id};
use crate::gh::GhApi;
use crate::util::{one_line, parse_ts, truncate};
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::collections::HashSet;

const SUMMARY_MAX: usize = 400;

/// Fetch up to `max_pages` pages of a list endpoint. Stops early on a short page, or once the
/// last item's `stop_field` timestamp is older than `since` (the endpoint must sort newest first).
/// `list_key` selects the array inside an object response (e.g. `workflow_runs`).
pub fn paged(
    api: &dyn GhApi,
    base: &str,
    cfg: &Config,
    list_key: Option<&str>,
    stop: Option<(&str, DateTime<Utc>)>,
) -> anyhow::Result<Vec<Value>> {
    let per_page = cfg.github.per_page.clamp(1, 100);
    let max_pages = cfg.github.max_pages.max(1);
    let sep = if base.contains('?') { '&' } else { '?' };
    let mut all = Vec::new();
    for page in 1..=max_pages {
        let path = format!("{base}{sep}per_page={per_page}&page={page}");
        let v = api.get(&path)?;
        let items = match list_key {
            Some(k) => v
                .get(k)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            None => v.as_array().cloned().unwrap_or_default(),
        };
        let n = items.len();
        let too_old = match (stop, items.last()) {
            (Some((field, since)), Some(last)) => {
                parse_ts(last.get(field)).is_some_and(|t| t < since)
            }
            _ => false,
        };
        all.extend(items);
        if n < per_page as usize || too_old {
            break;
        }
    }
    Ok(all)
}

fn s<'a>(v: &'a Value, ptr: &str) -> Option<&'a str> {
    v.pointer(ptr).and_then(Value::as_str)
}

fn labels_of(v: &Value) -> Vec<String> {
    v.get("labels")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|l| l.get("name").and_then(Value::as_str))
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

fn summary_of(v: Option<&str>) -> Option<String> {
    let t = one_line(v?);
    if t.is_empty() {
        None
    } else {
        Some(truncate(&t, SUMMARY_MAX))
    }
}

fn is_bot_login(login: &str) -> bool {
    login.to_ascii_lowercase().ends_with("[bot]")
}

/// Repos fetched concurrently (each fetch is one `gh` subprocess).
const PARALLEL_REPOS: usize = 6;

/// Everything from GitHub for the configured repos/orgs since `since`.
/// Repos are fetched in parallel batches; output order is deterministic (config order).
pub fn collect_github(
    api: &dyn GhApi,
    cfg: &Config,
    since: DateTime<Utc>,
    warnings: &mut Vec<String>,
) -> Vec<Event> {
    let mut out = Vec::new();
    for batch in cfg.github.repos.chunks(PARALLEL_REPOS) {
        let results: Vec<(Vec<Event>, Vec<String>)> = std::thread::scope(|sc| {
            let handles: Vec<_> = batch
                .iter()
                .map(|repo| sc.spawn(|| collect_repo(api, cfg, repo, since)))
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("collector thread panicked"))
                .collect()
        });
        for (ev, w) in results {
            out.extend(ev);
            warnings.extend(w);
        }
    }
    if cfg.events.new_repos {
        for org in &cfg.github.orgs {
            match new_repos(api, cfg, org, since) {
                Ok(v) => out.extend(v),
                Err(e) => warnings.push(format!("{org} new repos: {e:#}")),
            }
        }
    }
    out
}

fn collect_repo(
    api: &dyn GhApi,
    cfg: &Config,
    repo: &str,
    since: DateTime<Utc>,
) -> (Vec<Event>, Vec<String>) {
    let ev = &cfg.events;
    // Per-repo budget keeps runs deterministic (fixtures replay the same search calls).
    let mut lookups = cfg.github.max_contributor_lookups;
    let mut out = Vec::new();
    let mut warnings = Vec::new();
    let mut run = |what: &str, r: anyhow::Result<Vec<Event>>| match r {
        Ok(v) => out.extend(v),
        Err(e) => warnings.push(format!("{repo} {what}: {e:#}")),
    };
    if ev.releases {
        run("releases", releases(api, cfg, repo, since));
    }
    if ev.merged_prs || ev.first_time_contributors {
        run("pulls", merged_prs(api, cfg, repo, since, &mut lookups));
    }
    if ev.closed_milestones {
        run("milestones", milestones(api, cfg, repo, since));
    }
    if ev.pushes || ev.comments {
        run("events", repo_events(api, cfg, repo, since));
    }
    if ev.ci_runs {
        run("ci runs", ci_runs(api, cfg, repo, since));
    }
    (out, warnings)
}

pub fn releases(
    api: &dyn GhApi,
    cfg: &Config,
    repo: &str,
    since: DateTime<Utc>,
) -> anyhow::Result<Vec<Event>> {
    let items = paged(
        api,
        &format!("repos/{repo}/releases"),
        cfg,
        None,
        Some(("created_at", since)),
    )?;
    let mut out = Vec::new();
    for r in items {
        if r.get("draft").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let Some(ts) = parse_ts(r.get("published_at")) else {
            continue;
        };
        if ts < since {
            continue;
        }
        let tag = s(&r, "/tag_name").unwrap_or("");
        let name = s(&r, "/name")
            .filter(|n| !n.trim().is_empty())
            .unwrap_or(tag);
        let id = r
            .get("id")
            .map(|v| v.to_string())
            .unwrap_or_else(|| tag.to_string());
        let mut labels = Vec::new();
        if r.get("prerelease").and_then(Value::as_bool) == Some(true) {
            labels.push("prerelease".to_string());
        }
        let title = if name.contains(tag) || tag.is_empty() {
            name.to_string()
        } else {
            format!("{name} ({tag})")
        };
        out.push(Event {
            id: stable_id(Source::Github, Kind::Release, &format!("{repo}:{id}")),
            source: Source::Github,
            kind: Kind::Release,
            repo: Some(repo.to_string()),
            actor: s(&r, "/author/login").map(String::from),
            title: one_line(&title),
            url: s(&r, "/html_url").unwrap_or_default().to_string(),
            ts,
            labels,
            summary: summary_of(s(&r, "/body")),
        });
    }
    Ok(out)
}

/// Merged PRs, plus a `first_contribution` event when the author's first merged PR in the
/// repo lands in the window. `author_association` FIRST_TIME_CONTRIBUTOR/FIRST_TIMER is
/// trusted directly; other non-members are checked with one capped search lookup.
pub fn merged_prs(
    api: &dyn GhApi,
    cfg: &Config,
    repo: &str,
    since: DateTime<Utc>,
    lookups_left: &mut u32,
) -> anyhow::Result<Vec<Event>> {
    let base = format!("repos/{repo}/pulls?state=closed&sort=updated&direction=desc");
    let items = paged(api, &base, cfg, None, Some(("updated_at", since)))?;
    let mut out = Vec::new();
    let mut checked: HashSet<String> = HashSet::new();
    for pr in items {
        let Some(ts) = parse_ts(pr.get("merged_at")) else {
            continue;
        };
        if ts < since {
            continue;
        }
        let number = pr.get("number").and_then(Value::as_u64).unwrap_or(0);
        let login = s(&pr, "/user/login").unwrap_or("").to_string();
        let title = one_line(s(&pr, "/title").unwrap_or(""));
        let url = s(&pr, "/html_url").unwrap_or_default().to_string();
        let labels = labels_of(&pr);
        if cfg.events.merged_prs {
            out.push(Event {
                id: stable_id(Source::Github, Kind::PrMerged, &format!("{repo}#{number}")),
                source: Source::Github,
                kind: Kind::PrMerged,
                repo: Some(repo.to_string()),
                actor: Some(login.clone()).filter(|l| !l.is_empty()),
                title: title.clone(),
                url: url.clone(),
                ts,
                labels: labels.clone(),
                summary: summary_of(s(&pr, "/body")),
            });
        }
        if !cfg.events.first_time_contributors || login.is_empty() || is_bot_login(&login) {
            continue;
        }
        if !checked.insert(login.clone()) {
            continue; // one check per author per run (newest PR first)
        }
        let assoc = s(&pr, "/author_association").unwrap_or("");
        let first = match assoc {
            "FIRST_TIME_CONTRIBUTOR" | "FIRST_TIMER" => true,
            "CONTRIBUTOR" | "NONE" if *lookups_left > 0 => {
                *lookups_left -= 1;
                let q = format!(
                    "search/issues?q=repo:{repo}+is:pr+is:merged+author:{login}&per_page=1"
                );
                api.get(&q)?.get("total_count").and_then(Value::as_u64) == Some(1)
            }
            _ => false, // MEMBER/OWNER/COLLABORATOR, or lookup budget spent
        };
        if first {
            out.push(Event {
                id: stable_id(
                    Source::Github,
                    Kind::FirstContribution,
                    &format!("{repo}:{login}"),
                ),
                source: Source::Github,
                kind: Kind::FirstContribution,
                repo: Some(repo.to_string()),
                actor: Some(login.clone()),
                title: format!("First contribution from @{login}: {title}"),
                url,
                ts,
                labels,
                summary: None,
            });
        }
    }
    Ok(out)
}

pub fn milestones(
    api: &dyn GhApi,
    cfg: &Config,
    repo: &str,
    since: DateTime<Utc>,
) -> anyhow::Result<Vec<Event>> {
    // Milestones cannot be sorted by close date; closed ones are few, so read a single page.
    let one = Config {
        github: crate::config::GithubCfg {
            max_pages: 1,
            per_page: 100,
            ..cfg.github.clone()
        },
        ..cfg.clone()
    };
    let items = paged(
        api,
        &format!("repos/{repo}/milestones?state=closed&sort=due_on&direction=desc"),
        &one,
        None,
        None,
    )?;
    let mut out = Vec::new();
    for m in items {
        let Some(ts) = parse_ts(m.get("closed_at")) else {
            continue;
        };
        if ts < since {
            continue;
        }
        let number = m.get("number").and_then(Value::as_u64).unwrap_or(0);
        out.push(Event {
            id: stable_id(
                Source::Github,
                Kind::MilestoneClosed,
                &format!("{repo}:{number}"),
            ),
            source: Source::Github,
            kind: Kind::MilestoneClosed,
            repo: Some(repo.to_string()),
            actor: s(&m, "/creator/login").map(String::from),
            title: format!(
                "Milestone closed: {}",
                one_line(s(&m, "/title").unwrap_or(""))
            ),
            url: s(&m, "/html_url").unwrap_or_default().to_string(),
            ts,
            labels: vec![],
            summary: summary_of(s(&m, "/description")),
        });
    }
    Ok(out)
}

pub fn new_repos(
    api: &dyn GhApi,
    cfg: &Config,
    org: &str,
    since: DateTime<Utc>,
) -> anyhow::Result<Vec<Event>> {
    let base = format!("orgs/{org}/repos?type=all&sort=created&direction=desc");
    let items = paged(api, &base, cfg, None, Some(("created_at", since)))?;
    let mut out = Vec::new();
    for r in items {
        let Some(ts) = parse_ts(r.get("created_at")) else {
            continue;
        };
        if ts < since {
            continue;
        }
        let private = r.get("private").and_then(Value::as_bool).unwrap_or(false);
        if private && !cfg.github.announce_private_new_repos {
            continue;
        }
        let full = s(&r, "/full_name").unwrap_or_default().to_string();
        let desc = s(&r, "/description")
            .map(one_line)
            .filter(|d| !d.is_empty());
        let title = match &desc {
            Some(d) => format!("New repo {full}: {}", truncate(d, 120)),
            None => format!("New repo {full}"),
        };
        let mut labels: Vec<String> = r
            .get("topics")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        if r.get("fork").and_then(Value::as_bool) == Some(true) {
            labels.push("fork".into());
        }
        out.push(Event {
            id: stable_id(Source::Github, Kind::RepoCreated, &full),
            source: Source::Github,
            kind: Kind::RepoCreated,
            repo: Some(full.clone()),
            actor: Some(org.to_string()),
            title,
            url: s(&r, "/html_url").unwrap_or_default().to_string(),
            ts,
            labels,
            summary: desc,
        });
    }
    Ok(out)
}

/// Pushes and comments from the repo event feed (GitHub keeps ~90 days / 300 events).
pub fn repo_events(
    api: &dyn GhApi,
    cfg: &Config,
    repo: &str,
    since: DateTime<Utc>,
) -> anyhow::Result<Vec<Event>> {
    let items = paged(
        api,
        &format!("repos/{repo}/events"),
        cfg,
        None,
        Some(("created_at", since)),
    )?;
    let mut out = Vec::new();
    for e in items {
        let Some(ts) = parse_ts(e.get("created_at")) else {
            continue;
        };
        if ts < since {
            continue;
        }
        let ty = s(&e, "/type").unwrap_or("");
        let actor = s(&e, "/actor/login").unwrap_or("").to_string();
        let eid = s(&e, "/id").unwrap_or("").to_string();
        let (kind, title, url, labels) = match ty {
            "PushEvent" if cfg.events.pushes => {
                let branch = s(&e, "/payload/ref")
                    .unwrap_or("")
                    .trim_start_matches("refs/heads/")
                    .to_string();
                let n = e.pointer("/payload/size").and_then(Value::as_u64);
                let what = match n {
                    Some(1) => "1 commit".to_string(),
                    Some(n) => format!("{n} commits"),
                    None => "commits".to_string(),
                };
                let url = format!("https://github.com/{repo}/commits/{branch}");
                (
                    Kind::Push,
                    format!("@{actor} pushed {what} to {branch}"),
                    url,
                    vec![],
                )
            }
            "IssueCommentEvent" | "PullRequestReviewCommentEvent" | "CommitCommentEvent"
                if cfg.events.comments =>
            {
                let on = s(&e, "/payload/issue/title")
                    .or_else(|| s(&e, "/payload/pull_request/title"))
                    .map(one_line)
                    .unwrap_or_else(|| "a commit".into());
                let url = s(&e, "/payload/comment/html_url")
                    .unwrap_or_default()
                    .to_string();
                let labels = e
                    .pointer("/payload/issue")
                    .map(labels_of)
                    .unwrap_or_default();
                (
                    Kind::Comment,
                    format!("@{actor} commented on: {on}"),
                    url,
                    labels,
                )
            }
            _ => continue,
        };
        out.push(Event {
            id: stable_id(Source::Github, kind, &format!("{repo}:{eid}")),
            source: Source::Github,
            kind,
            repo: Some(repo.to_string()),
            actor: Some(actor).filter(|a| !a.is_empty()),
            title,
            url,
            ts,
            labels,
            summary: summary_of(s(&e, "/payload/comment/body")),
        });
    }
    Ok(out)
}

pub fn ci_runs(
    api: &dyn GhApi,
    cfg: &Config,
    repo: &str,
    since: DateTime<Utc>,
) -> anyhow::Result<Vec<Event>> {
    let base = format!("repos/{repo}/actions/runs?status=completed");
    let items = paged(
        api,
        &base,
        cfg,
        Some("workflow_runs"),
        Some(("updated_at", since)),
    )?;
    let mut out = Vec::new();
    for r in items {
        let Some(ts) = parse_ts(r.get("updated_at")) else {
            continue;
        };
        if ts < since {
            continue;
        }
        let id = r.get("id").map(|v| v.to_string()).unwrap_or_default();
        let name = s(&r, "/name").unwrap_or("CI");
        let concl = s(&r, "/conclusion").unwrap_or("done");
        let branch = s(&r, "/head_branch").unwrap_or("?");
        out.push(Event {
            id: stable_id(Source::Github, Kind::CiRun, &format!("{repo}:{id}")),
            source: Source::Github,
            kind: Kind::CiRun,
            repo: Some(repo.to_string()),
            actor: s(&r, "/actor/login").map(String::from),
            title: format!(
                "CI {name} {concl} on {branch}: {}",
                one_line(s(&r, "/display_title").unwrap_or(""))
            ),
            url: s(&r, "/html_url").unwrap_or_default().to_string(),
            ts,
            labels: vec![],
            summary: None,
        });
    }
    Ok(out)
}

/// One org repo, for the setup wizard's checklist.
#[derive(Debug, Clone)]
pub struct RepoInfo {
    pub full_name: String,
    pub private: bool,
    pub archived: bool,
    pub fork: bool,
    pub pushed_at: Option<DateTime<Utc>>,
    pub description: Option<String>,
}

/// Org repos sorted by `pushed_at` (newest first), up to `max_pages` x 100.
pub fn list_org_repos(api: &dyn GhApi, org: &str, max_pages: u32) -> anyhow::Result<Vec<RepoInfo>> {
    let mut all = Vec::new();
    for page in 1..=max_pages.max(1) {
        let v = api.get(&format!(
            "orgs/{org}/repos?type=all&sort=pushed&direction=desc&per_page=100&page={page}"
        ))?;
        let items = v.as_array().cloned().unwrap_or_default();
        let n = items.len();
        for r in items {
            all.push(RepoInfo {
                full_name: s(&r, "/full_name").unwrap_or_default().to_string(),
                private: r.get("private").and_then(Value::as_bool).unwrap_or(false),
                archived: r.get("archived").and_then(Value::as_bool).unwrap_or(false),
                fork: r.get("fork").and_then(Value::as_bool).unwrap_or(false),
                pushed_at: parse_ts(r.get("pushed_at")),
                description: s(&r, "/description").map(one_line),
            });
        }
        if n < 100 {
            break;
        }
    }
    all.sort_by_key(|r| std::cmp::Reverse(r.pushed_at));
    Ok(all)
}

/// Orgs the signed-in user belongs to.
pub fn list_user_orgs(api: &dyn GhApi) -> anyhow::Result<Vec<String>> {
    let v = api.get("user/orgs?per_page=100")?;
    Ok(v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|o| o.get("login").and_then(Value::as_str))
                .map(String::from)
                .collect()
        })
        .unwrap_or_default())
}
