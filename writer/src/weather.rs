//! T3b: the weather in the repos (kind `routine`, `routine: weather`). A playful 1930s forecast
//! of the configured repos over the last `weather_window_hours`, from local git (every clone in
//! `paths`, commits collapsed by hash) and, for entries with `github`, the `gh` CLI (CI runs and
//! pull requests):
//!
//! - CI: all green = sunny; a workflow whose latest run is red = a storm; flaky (a commit both
//!   red and green, or green only on a re-run) or red runs that cleared = scattered showers.
//! - Pull requests: merged = pressure rising; five or more open = a front moving in.
//! - Commits = wind; reverts and merge conflicts = lightning; nothing at all = calm seas.
//!
//! A local merge of a GitHub pull request ("Merge pull request #41 ...") and that PR are one
//! story: counted once. Words by claude with a template fallback.

use crate::cfgfile::RepoEntry;
use crate::news::{
    self, Byline, Gen, KIND_ROUTINE, PRIORITY_ROUTINE, Script, Source, ts, words_for,
};
use crate::routine::spoken_time;
use crate::speak::{self, capital, join_and};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Duration, Local, Timelike, Utc};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

// ---------------------------------------------------------------- CI and PR data

/// Where CI runs and pull requests come from: `gh`, or recorded JSON (tests).
pub trait CiSource {
    /// `gh run list --json workflowName,headBranch,headSha,conclusion,status,attempt,createdAt`.
    fn runs(&self, repo: &str) -> Result<Value>;
    /// `gh pr list --state all --json number,state,createdAt,mergedAt`.
    fn prs(&self, repo: &str) -> Result<Value>;
}

/// The real thing: the `gh` CLI (its own login; nothing is stored).
pub struct GhCi;

fn gh_json(args: &[&str]) -> Result<Value> {
    let out = Command::new(crate::sources::github::gh_bin())
        .args(args)
        .output()
        .context("run `gh` (is the GitHub CLI installed?)")?;
    if !out.status.success() {
        bail!(
            "gh {}: {}",
            args.first().unwrap_or(&""),
            crate::util::one_line(&String::from_utf8_lossy(&out.stderr))
        );
    }
    serde_json::from_slice(&out.stdout).context("gh: bad JSON")
}

impl CiSource for GhCi {
    fn runs(&self, repo: &str) -> Result<Value> {
        gh_json(&[
            "run",
            "list",
            "-R",
            repo,
            "--limit",
            "100",
            "--json",
            "workflowName,headBranch,headSha,conclusion,status,attempt,createdAt",
        ])
    }
    fn prs(&self, repo: &str) -> Result<Value> {
        gh_json(&[
            "pr",
            "list",
            "-R",
            repo,
            "--state",
            "all",
            "--limit",
            "100",
            "--json",
            "number,state,createdAt,mergedAt",
        ])
    }
}

/// Recorded replies: `<dir>/<owner>__<name>.runs.json` and `.prs.json`; a missing file means
/// "no data" (like a repo gh cannot see).
pub struct FixtureCi(pub PathBuf);

impl FixtureCi {
    fn read(&self, repo: &str, what: &str) -> Result<Value> {
        let p = self
            .0
            .join(format!("{}.{what}.json", repo.replace('/', "__")));
        let t = std::fs::read_to_string(&p)
            .with_context(|| format!("no recorded {what} for {repo}"))?;
        serde_json::from_str(&t).with_context(|| format!("{}: bad JSON", p.display()))
    }
}

impl CiSource for FixtureCi {
    fn runs(&self, repo: &str) -> Result<Value> {
        self.read(repo, "runs")
    }
    fn prs(&self, repo: &str) -> Result<Value> {
        self.read(repo, "prs")
    }
}

fn time_of(v: &Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(v.as_str()?)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CiStats {
    pub green: usize,
    pub red: usize,
    /// Commits (per workflow) that went red and green, or green only on a re-run.
    pub flaky: usize,
    /// Workflows (per branch) whose latest finished run is red.
    pub failing: usize,
    /// Workflows still failing, by name.
    pub failing_names: Vec<String>,
}

fn is_red(c: &str) -> bool {
    matches!(c, "failure" | "timed_out" | "startup_failure")
}

/// Finished runs created in `from..=to`.
pub fn ci_stats(runs: &Value, from: DateTime<Utc>, to: DateTime<Utc>) -> CiStats {
    struct Run {
        wf: String,
        branch: String,
        sha: String,
        concl: String,
        attempt: u64,
        at: DateTime<Utc>,
    }
    let mut rs: Vec<Run> = runs
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let at = time_of(&r["createdAt"])?;
            let concl = r["conclusion"].as_str().unwrap_or("").to_string();
            (at >= from && at <= to && (concl == "success" || is_red(&concl))).then(|| Run {
                wf: r["workflowName"].as_str().unwrap_or("CI").to_string(),
                branch: r["headBranch"].as_str().unwrap_or("").to_string(),
                sha: r["headSha"].as_str().unwrap_or("").to_string(),
                concl,
                attempt: r["attempt"].as_u64().unwrap_or(1),
                at,
            })
        })
        .collect();
    rs.sort_by_key(|r| r.at);
    let mut s = CiStats::default();
    let mut by_sha: BTreeMap<(String, String), (bool, bool, bool)> = BTreeMap::new();
    let mut latest: BTreeMap<(String, String), bool> = BTreeMap::new();
    for r in &rs {
        let red = is_red(&r.concl);
        if red {
            s.red += 1;
        } else {
            s.green += 1;
        }
        let e = by_sha.entry((r.wf.clone(), r.sha.clone())).or_default();
        e.0 |= red;
        e.1 |= !red;
        e.2 |= !red && r.attempt > 1;
        latest.insert((r.wf.clone(), r.branch.clone()), red);
    }
    s.flaky = by_sha
        .values()
        .filter(|(r, g, rerun)| (*r && *g) || *rerun)
        .count();
    for ((wf, _), red) in &latest {
        if *red {
            s.failing += 1;
            if !s.failing_names.contains(wf) {
                s.failing_names.push(wf.clone());
            }
        }
    }
    s
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PrStats {
    /// Open right now.
    pub open: usize,
    /// Opened in the window.
    pub opened: usize,
    /// Merged in the window, by number.
    pub merged: BTreeSet<u64>,
}

pub fn pr_stats(prs: &Value, from: DateTime<Utc>, to: DateTime<Utc>) -> PrStats {
    let mut s = PrStats::default();
    for p in prs.as_array().into_iter().flatten() {
        let within = |t: Option<DateTime<Utc>>| t.is_some_and(|t| t >= from && t <= to);
        if p["state"].as_str() == Some("OPEN") {
            s.open += 1;
        }
        if within(time_of(&p["createdAt"])) {
            s.opened += 1;
        }
        if within(time_of(&p["mergedAt"])) {
            s.merged.insert(p["number"].as_u64().unwrap_or(0));
        }
    }
    s
}

// ---------------------------------------------------------------- local git

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LocalStats {
    /// Non-merge commits (each hash once, however many clones have it).
    pub commits: usize,
    /// Merge commits; the PR number when the subject names one.
    pub merges: Vec<Option<u64>>,
    pub reverts: usize,
    /// Merges that record conflicts, and commits that fix one.
    pub conflicts: usize,
    pub authors: BTreeSet<String>,
}

/// "Merge pull request #41 from owner/branch" -> 41.
pub fn pr_of_merge(subject: &str) -> Option<u64> {
    let rest = subject.strip_prefix("Merge pull request #")?;
    rest.split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

/// Commits in `from..to` over every clone, collapsed by hash. Unreadable clones are reported.
pub fn local_stats(
    paths: &[PathBuf],
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> (LocalStats, Vec<String>) {
    let mut s = LocalStats::default();
    let mut errors = vec![];
    let mut seen = BTreeSet::new();
    for p in paths {
        let out = Command::new("git")
            .arg("-C")
            .arg(p)
            .args([
                "log",
                "--all",
                &format!("--since={}", from.to_rfc3339()),
                &format!("--until={}", to.to_rfc3339()),
                "--format=%H%x1f%P%x1f%an%x1f%s%x1f%b%x1e",
            ])
            .output();
        let out = match out {
            Ok(o) if o.status.success() => o,
            Ok(o) => {
                errors.push(format!(
                    "{}: {}",
                    p.display(),
                    crate::util::one_line(&String::from_utf8_lossy(&o.stderr))
                ));
                continue;
            }
            Err(e) => {
                errors.push(format!("{}: {e}", p.display()));
                continue;
            }
        };
        for rec in String::from_utf8_lossy(&out.stdout).split('\x1e') {
            let f: Vec<&str> = rec.trim_start_matches('\n').split('\x1f').collect();
            if f.len() < 5 || f[0].is_empty() || !seen.insert(f[0].to_string()) {
                continue;
            }
            let (parents, author, subject, body) = (f[1], f[2], f[3], f[4]);
            let merge = parents.split_whitespace().count() > 1;
            let lower = format!("{subject}\n{body}").to_lowercase();
            if merge {
                s.merges.push(pr_of_merge(subject));
                if lower.contains("conflicts:") {
                    s.conflicts += 1;
                }
            } else {
                s.commits += 1;
                if subject.starts_with("Revert \"") || subject.starts_with("Revert '") {
                    s.reverts += 1;
                } else if lower.contains("merge conflict") || lower.contains("resolve conflict") {
                    s.conflicts += 1;
                }
            }
            if !author.ends_with("[bot]") {
                s.authors.insert(author.to_string());
            }
        }
    }
    (s, errors)
}

// ---------------------------------------------------------------- the forecast

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sky {
    Storm,
    Showers,
    Sunny,
    /// Activity but no CI reports.
    Fair,
    Calm,
}

impl Sky {
    pub fn as_str(self) -> &'static str {
        match self {
            Sky::Storm => "storm",
            Sky::Showers => "scattered showers",
            Sky::Sunny => "sunny",
            Sky::Fair => "fair",
            Sky::Calm => "calm",
        }
    }
}

/// One repo's weather.
#[derive(Debug, Clone, PartialEq)]
pub struct RepoWeather {
    pub name: String,
    pub github: Option<String>,
    pub ci: Option<CiStats>,
    pub prs: Option<PrStats>,
    pub local: LocalStats,
    /// Merges: GitHub PRs merged plus local merges that are not one of those PRs.
    pub merges: usize,
    /// Why some data is missing ("no gh", a clone that is not a repo), for the human summary.
    pub notes: Vec<String>,
}

impl RepoWeather {
    pub fn sky(&self) -> Sky {
        let ci = self.ci.clone().unwrap_or_default();
        if ci.failing > 0 {
            Sky::Storm
        } else if ci.flaky > 0 || ci.red > 0 {
            Sky::Showers
        } else if ci.green > 0 {
            Sky::Sunny
        } else if self.local.commits + self.merges > 0
            || self.prs.as_ref().is_some_and(|p| p.opened > 0)
        {
            Sky::Fair
        } else {
            Sky::Calm
        }
    }

    pub fn lightning(&self) -> usize {
        self.local.reverts + self.local.conflicts
    }

    /// The plain facts, one line (for claude and for `sources`).
    pub fn facts(&self) -> String {
        let mut f = vec![format!("sky: {}", self.sky().as_str())];
        match &self.ci {
            Some(c) => {
                f.push(format!("{} green builds, {} red builds", c.green, c.red));
                if c.flaky > 0 {
                    f.push(format!("{} flaky", c.flaky));
                }
                if c.failing > 0 {
                    f.push(format!("still failing: {}", c.failing_names.join(", ")));
                }
            }
            None => f.push("no CI reports".into()),
        }
        f.push(format!("{} commits", self.local.commits));
        if self.merges > 0 {
            f.push(format!("{} merged", self.merges));
        }
        if let Some(p) = &self.prs {
            f.push(format!(
                "{} pull requests open, {} opened",
                p.open, p.opened
            ));
        }
        if self.local.reverts > 0 {
            f.push(format!("{} reverts", self.local.reverts));
        }
        if self.local.conflicts > 0 {
            f.push(format!("{} merge conflicts", self.local.conflicts));
        }
        f.join(", ")
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("one {one}")
    } else {
        format!("{} {many}", speak::number(n))
    }
}

/// Commits as wind.
pub fn wind(commits: usize) -> Option<&'static str> {
    match commits {
        0 => None,
        1..=3 => Some("a light breeze of commits"),
        4..=12 => Some("a gentle breeze of commits"),
        13..=40 => Some("a stiff wind of commits"),
        _ => Some("a gale of commits"),
    }
}

/// One spoken sentence (or two) for a repo that is not calm.
pub fn sentence(w: &RepoWeather, since: &str) -> String {
    let n = &w.name;
    let ci = w.ci.clone().unwrap_or_default();
    let mut s = match w.sky() {
        Sky::Storm => format!(
            "A storm front over {n}: {} {since}",
            plural(ci.red, "red build", "red builds")
        ),
        Sky::Showers if ci.flaky > 0 => format!(
            "Scattered showers over {n}: {}, but the sun keeps breaking through",
            plural(ci.flaky, "flaky build", "flaky builds")
        ),
        Sky::Showers => format!(
            "Scattered showers over {n}: {} that cleared up again",
            plural(ci.red, "red build", "red builds")
        ),
        Sky::Sunny => format!(
            "Sunny skies over {n}, {}",
            plural(ci.green, "green build", "green builds")
        ),
        _ => format!("Fair weather over {n}"),
    };
    if let Some(wd) = wind(w.local.commits) {
        s.push_str(&format!(" and {wd}"));
    }
    s.push('.');
    let mut extra = vec![];
    if w.merges > 0 {
        extra.push(format!(
            "pressure is rising with {}",
            plural(w.merges, "merge", "merges")
        ));
    }
    if let Some(p) = &w.prs
        && p.open >= 5
    {
        extra.push(format!(
            "a front is moving in: {} pull requests open",
            speak::number(p.open)
        ));
    }
    if !extra.is_empty() {
        s.push_str(&format!(" {}.", capital(&join_and(&extra))));
    }
    let l = w.lightning();
    if l > 0 {
        let what: Vec<String> = [
            (w.local.reverts > 0).then(|| plural(w.local.reverts, "revert", "reverts")),
            (w.local.conflicts > 0)
                .then(|| plural(w.local.conflicts, "merge conflict", "merge conflicts")),
        ]
        .into_iter()
        .flatten()
        .collect();
        s.push_str(&format!(" Lightning on the horizon: {}!", join_and(&what)));
    }
    s
}

/// "since noon", "since half past eleven": the window start, local time.
pub fn since_phrase(from: DateTime<Utc>) -> String {
    let l = from.with_timezone(&Local);
    match spoken_time(l.hour(), l.minute()).as_str() {
        "twelve noon" => "since noon".into(),
        t => format!("since {t}"),
    }
}

pub fn template(ws: &[RepoWeather], since: &str) -> String {
    let mut t = String::from("And now the weather in the repos!");
    let (calm, busy): (Vec<&RepoWeather>, Vec<&RepoWeather>) =
        ws.iter().partition(|w| w.sky() == Sky::Calm);
    for w in &busy {
        t.push(' ');
        t.push_str(&sentence(w, since));
    }
    if !calm.is_empty() {
        let names: Vec<String> = calm.iter().map(|w| w.name.clone()).collect();
        t.push_str(&format!(
            " Calm seas at the {} {}.",
            join_and(&names),
            if names.len() == 1 {
                "harbour"
            } else {
                "harbours"
            }
        ));
    }
    if ws.is_empty() {
        t.push_str(" No repos on the weather map yet: clear skies and an empty harbour.");
    }
    t.push_str(" That's the weather in the repos on Samurai Radio. Back to the music!");
    t
}

pub fn prompt(ws: &[RepoWeather], hours: u32, since: &str, target: f64) -> String {
    let facts: Vec<String> = ws
        .iter()
        .map(|w| format!("- {}: {}.", w.name, w.facts()))
        .collect();
    format!(
        "Write the weather report for the code repositories of the Samurai workshop, for Samurai \
         Radio, at most {words} words ({target} seconds read aloud). It is a playful 1930s radio \
         weather forecast, but the weather is the state of the repos over the last {hours} hours \
         ({since}): green CI builds are sunny skies, still-failing builds a storm front, flaky or \
         recovered builds scattered showers, commits the wind, merges rising \
         pressure, many open pull requests a front moving in, reverts and merge conflicts \
         lightning, a repo with nothing going on is calm seas in its harbour.\n\
         Facts:\n{}\n\
         Open with \"And now the weather in the repos\" (never with \"Flash\"), say each repo name \
         exactly as written above, keep the numbers true, add nothing beyond these facts, and \
         hand back to the music.",
        facts.join("\n"),
        words = words_for(target),
    )
}

/// Gather the weather of every entry over `from..to`. `ci` = None: no GitHub data at all.
pub fn gather(
    entries: &[RepoEntry],
    ci: Option<&dyn CiSource>,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Vec<RepoWeather> {
    let mut out = vec![];
    for e in entries {
        let mut notes = vec![];
        let paths = e.local_paths();
        let (local, errs) = local_stats(&paths, from, to);
        notes.extend(errs);
        let (mut ci_s, mut pr_s) = (None, None);
        if let Some(g) = &e.github {
            match ci {
                Some(src) => {
                    match src.runs(g) {
                        Ok(v) => ci_s = Some(ci_stats(&v, from, to)),
                        Err(err) => notes.push(format!("CI runs: {err:#}")),
                    }
                    match src.prs(g) {
                        Ok(v) => pr_s = Some(pr_stats(&v, from, to)),
                        Err(err) => notes.push(format!("pull requests: {err:#}")),
                    }
                }
                None => notes.push("no gh: CI and pull requests unknown".into()),
            }
        }
        // A local merge of a PR that GitHub reports merged is the same story.
        let gh_merged = pr_s.as_ref().map(|p| p.merged.clone()).unwrap_or_default();
        let local_only = local
            .merges
            .iter()
            .filter(|m| !m.is_some_and(|n| gh_merged.contains(&n)))
            .count();
        out.push(RepoWeather {
            name: e.name(),
            github: e.github.clone(),
            ci: ci_s,
            prs: pr_s,
            merges: gh_merged.len() + local_only,
            local,
            notes,
        });
    }
    // Storms first, calm seas last.
    out.sort_by_key(|w| w.sky());
    out
}

/// Is the `gh` CLI there at all?
pub fn gh_available() -> bool {
    Command::new(crate::sources::github::gh_bin())
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

/// T3e: the template headline, from the stormiest repo (`ws` is sorted storms first):
/// "Storm over codegen: 2 builds still failing", "Sunny skies over radio: 12 green builds".
pub fn headline(ws: &[RepoWeather]) -> String {
    let Some(w) = ws.first() else {
        return "Repo weather: no repos on the map".into();
    };
    let ci = w.ci.clone().unwrap_or_default();
    let n = |k: usize, one: &str, many: &str| format!("{k} {}", if k == 1 { one } else { many });
    let mut h = match w.sky() {
        Sky::Storm => format!(
            "Storm over {}: {} still failing",
            w.name,
            n(ci.failing, "build", "builds")
        ),
        Sky::Showers => format!(
            "Scattered showers over {}: {} red",
            w.name,
            n(ci.red + ci.flaky, "build", "builds")
        ),
        Sky::Sunny => format!(
            "Sunny skies over {}: {} green",
            w.name,
            n(ci.green, "build", "builds")
        ),
        Sky::Fair => format!(
            "Fair weather over {}: {} in",
            w.name,
            n(w.local.commits + w.merges, "change", "changes")
        ),
        Sky::Calm => return "Calm seas across the workshop".into(),
    };
    let others = ws.len() - 1;
    if others > 0 {
        h.push_str(&format!(", {others} more on the map"));
    }
    h
}

/// The weather script.
pub fn script(
    g: &Gen,
    ws: &[RepoWeather],
    hours: u32,
    from: DateTime<Utc>,
    now: DateTime<Utc>,
) -> (Script, Byline) {
    let busy = ws.iter().filter(|w| w.sky() != Sky::Calm).count();
    let calm = ws.len() - busy;
    let target = (8.0 + 4.0 * busy as f64 + if calm > 0 { 3.0 } else { 0.0 }).min(30.0);
    let since = since_phrase(from);
    let names: Vec<&str> = ws.iter().map(|w| w.name.as_str()).collect();
    let w = g.text(
        &prompt(ws, hours, &since, target),
        target,
        template(ws, &since),
        None,
        &names,
    );
    let text = news::no_flash(w.text.clone());
    let l = now.with_timezone(&Local);
    let sources = if ws.is_empty() {
        vec![Source {
            kind: "station".into(),
            title: "repo weather: no repos configured".into(),
        }]
    } else {
        ws.iter()
            .map(|w| Source {
                kind: if w.ci.is_some() || w.prs.is_some() {
                    "github"
                } else {
                    "git"
                }
                .into(),
                title: format!("{} weather: {}", w.name, w.facts()),
            })
            .collect()
    };
    let s = Script {
        v: 1,
        id: format!("routine-weather-{}", l.format("%Y%m%d-%H")),
        kind: KIND_ROUTINE.into(),
        priority: PRIORITY_ROUTINE,
        created_at: ts(Utc::now().max(now)),
        expires_at: ts(Utc::now().max(now) + Duration::hours(3)),
        target_seconds: target,
        text,
        sources,
        routine: Some("weather".into()),
        covers: None,
        air_asap: false,
        origin: None,
        title: w.headline(&headline(ws)),
    };
    (s, w.byline())
}

/// A one-entry list for the folder the command runs in (no repos configured).
pub fn entry_for_dir(dir: &Path) -> RepoEntry {
    RepoEntry {
        github: crate::cfgfile::origin_of(dir),
        paths: vec![dir.to_string_lossy().to_string()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn t(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn ci_classification() {
        let (from, to) = (t("2026-12-18T11:00:00Z"), t("2026-12-18T17:00:00Z"));
        let run = |wf: &str, sha: &str, c: &str, a: u64, at: &str| json!({"workflowName": wf, "headBranch": "main", "headSha": sha, "conclusion": c, "status": "completed", "attempt": a, "createdAt": at});
        let green = json!([
            run("CI", "a", "success", 1, "2026-12-18T12:00:00Z"),
            run("CI", "b", "success", 1, "2026-12-18T13:00:00Z"),
            run("CI", "z", "failure", 1, "2026-12-18T09:00:00Z")
        ]);
        let s = ci_stats(&green, from, to);
        assert_eq!(
            (s.green, s.red, s.flaky, s.failing),
            (2, 0, 0, 0),
            "a run before the window is not counted"
        );
        let storm = json!([
            run("CI", "a", "success", 1, "2026-12-18T12:00:00Z"),
            run("CI", "b", "failure", 1, "2026-12-18T13:00:00Z")
        ]);
        let s = ci_stats(&storm, from, to);
        assert_eq!(
            (s.red, s.failing, s.failing_names.clone()),
            (1, 1, vec!["CI".to_string()])
        );
        let flaky = json!([
            run("CI", "a", "failure", 1, "2026-12-18T12:00:00Z"),
            run("CI", "a", "success", 2, "2026-12-18T12:10:00Z"),
            run("CI", "b", "cancelled", 1, "2026-12-18T12:20:00Z")
        ]);
        let s = ci_stats(&flaky, from, to);
        assert_eq!((s.green, s.red, s.flaky, s.failing), (1, 1, 1, 0));
    }

    #[test]
    fn merge_subjects_name_their_pr() {
        assert_eq!(pr_of_merge("Merge pull request #41 from a/b"), Some(41));
        assert_eq!(pr_of_merge("Merge branch 'x'"), None);
    }

    #[test]
    fn sentences() {
        let mut w = RepoWeather {
            name: "sansara".into(),
            github: Some("HealthSamurai/sansara".into()),
            ci: Some(CiStats {
                green: 11,
                ..Default::default()
            }),
            prs: Some(PrStats::default()),
            local: LocalStats {
                commits: 7,
                ..Default::default()
            },
            merges: 0,
            notes: vec![],
        };
        assert_eq!(
            sentence(&w, "since noon"),
            "Sunny skies over sansara, eleven green builds and a gentle breeze of commits."
        );
        w.ci = Some(CiStats {
            green: 1,
            red: 2,
            failing: 1,
            failing_names: vec!["CI".into()],
            ..Default::default()
        });
        w.local = LocalStats {
            commits: 0,
            reverts: 1,
            ..Default::default()
        };
        w.merges = 3;
        assert_eq!(
            sentence(&w, "since noon"),
            "A storm front over sansara: two red builds since noon. Pressure is rising with three merges. Lightning on the horizon: one revert!"
        );
        let calm = RepoWeather {
            name: "wtf".into(),
            github: None,
            ci: None,
            prs: None,
            local: LocalStats::default(),
            merges: 0,
            notes: vec![],
        };
        assert_eq!(calm.sky(), Sky::Calm);
        assert!(template(&[calm], "since noon").contains("Calm seas at the wtf harbour."));
    }
}
