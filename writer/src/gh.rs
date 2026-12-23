//! GitHub access through the `gh` CLI (subprocess). We never read, print or store tokens:
//! `gh` keeps its own login; we only pass API paths and read JSON back.

use anyhow::{Context, Result, anyhow, bail};
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeMap;
use std::process::Command;
use std::sync::{Mutex, OnceLock};

/// Minimal read-only GitHub API: GET a REST path (with query string) and return JSON.
pub trait GhApi: Sync {
    fn get(&self, path: &str) -> Result<Value>;
}

/// Real client: `gh api <path>`.
pub struct GhCli;

impl GhApi for GhCli {
    fn get(&self, path: &str) -> Result<Value> {
        let out = crate::subproc::output(
            Command::new(crate::sources::github::gh_bin()).args([
                "api",
                "-H",
                "Accept: application/vnd.github+json",
                "--method",
                "GET",
                path,
            ]),
            crate::subproc::GH,
        )
        .context("run `gh` (is the GitHub CLI installed?)")?;
        if !out.status.success() {
            bail!("gh api {path}: {}", crate::subproc::stderr_line(&out));
        }
        serde_json::from_slice(&out.stdout).with_context(|| format!("gh api {path}: bad JSON"))
    }
}

/// `gh auth status`: Ok(login) if signed in to github.com. Only the account name is
/// extracted; the rest of gh's output (which mentions the token) is never printed.
pub fn auth_status() -> Result<String> {
    let out = crate::subproc::output(
        Command::new(crate::sources::github::gh_bin()).args([
            "auth",
            "status",
            "--hostname",
            "github.com",
        ]),
        crate::subproc::GH,
    )
    .context("run `gh` (is the GitHub CLI installed? https://cli.github.com)")?;
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if !out.status.success() {
        bail!("gh is not logged in to github.com; run `gh auth login` and retry");
    }
    let re = Regex::new(r"Logged in to github\.com (?:account|as) ([A-Za-z0-9-]+)").unwrap();
    let login = re
        .captures(&text)
        .map(|c| c[1].to_string())
        .ok_or_else(|| anyhow!("gh auth status succeeded but no account name found"))?;
    Ok(login)
}

fn token_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(gh[pousr]_[A-Za-z0-9_]{8,}|github_pat_[A-Za-z0-9_]{8,})").unwrap()
    })
}

fn email_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}").unwrap())
}

/// Belt and braces: mask anything shaped like a GitHub token.
pub fn redact(s: &str) -> String {
    token_re().replace_all(s, "<redacted>").into_owned()
}

/// Keys dropped from fixture dumps: noise, emails, nested repo copies, commit authors.
const DROP_KEYS: &[&str] = &[
    "node_id",
    "avatar_url",
    "gravatar_id",
    "email",
    "_links",
    "reactions",
    "permissions",
    "license",
    "performed_via_github_app",
    "requested_reviewers",
    "requested_teams",
    "assignees",
    "assignee",
    "auto_merge",
    "head_commit",
    "repository",
    "head_repository",
    "pull_requests",
    "assets",
    "commits",
    "author_email",
    "committer",
    "referenced_workflows",
    "security_and_analysis",
    "custom_properties",
];
/// Dropped only when the value is an object (PR `head`/`base` objects; PushEvent `head` is a sha).
const DROP_OBJECT_KEYS: &[&str] = &["head", "base", "milestone", "owner", "organization"];
const MAX_BODY: usize = 500;

/// Sanitize a GitHub API response for committing as a fixture: drop private repo entries,
/// emails, token-shaped strings, API-only URLs and bulky nested objects; trim long bodies.
pub fn sanitize(v: &Value) -> Value {
    match v {
        Value::Array(a) => Value::Array(
            a.iter()
                .filter(|x| x.get("private").and_then(Value::as_bool) != Some(true))
                .filter(|x| x.get("public").and_then(Value::as_bool) != Some(false))
                .map(sanitize)
                .collect(),
        ),
        Value::Object(m) => {
            let mut out = serde_json::Map::new();
            for (k, val) in m {
                if DROP_KEYS.contains(&k.as_str()) {
                    continue;
                }
                if DROP_OBJECT_KEYS.contains(&k.as_str()) && val.is_object() {
                    continue;
                }
                if k.ends_with("_url") && k != "html_url" {
                    continue;
                }
                if k == "url"
                    && val
                        .as_str()
                        .is_some_and(|s| s.starts_with("https://api.github.com"))
                {
                    continue;
                }
                let val = match (k.as_str(), val) {
                    ("body" | "description", Value::String(s)) => {
                        Value::String(clean_str(&crate::util::truncate(s, MAX_BODY)))
                    }
                    _ => sanitize(val),
                };
                out.insert(k.clone(), val);
            }
            Value::Object(out)
        }
        Value::String(s) => Value::String(clean_str(s)),
        other => other.clone(),
    }
}

fn clean_str(s: &str) -> String {
    let s = redact(s);
    email_re().replace_all(&s, "<email>").into_owned()
}

/// Wraps a client and records every (sanitized) response by path, for `dump-fixtures`.
/// Collectors read the sanitized value too, so the dump replays exactly.
pub struct Recorder<'a> {
    inner: &'a dyn GhApi,
    pub log: Mutex<BTreeMap<String, Value>>,
}

impl<'a> Recorder<'a> {
    pub fn new(inner: &'a dyn GhApi) -> Self {
        Recorder {
            inner,
            log: Mutex::new(BTreeMap::new()),
        }
    }
}

impl GhApi for Recorder<'_> {
    fn get(&self, path: &str) -> Result<Value> {
        let v = sanitize(&self.inner.get(path)?);
        self.log.lock().unwrap().insert(path.to_string(), v.clone());
        Ok(v)
    }
}

/// Offline client that answers from a recorded path -> JSON map.
pub struct Replay {
    pub responses: BTreeMap<String, Value>,
}

impl GhApi for Replay {
    fn get(&self, path: &str) -> Result<Value> {
        self.responses
            .get(path)
            .cloned()
            .ok_or_else(|| anyhow!("fixture has no response for {path}"))
    }
}
