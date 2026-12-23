//! T2a: newsworthy events from a LOCAL git repository, read with plain `git` subprocess calls.
//!
//! Only committed history and refs are read (log, for-each-ref, reflog, worktree list); the
//! working tree and the index are never looked at.

use crate::people::{self, Person};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Duration, Utc};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GitKind {
    /// A merge commit on the default branch's first-parent line.
    Merge,
    Tag,
    NewBranch,
    Worktree,
    /// Non-merge commits on one branch, batched into one story.
    Commits,
}

impl GitKind {
    pub fn as_str(self) -> &'static str {
        match self {
            GitKind::Merge => "merge",
            GitKind::Tag => "tag",
            GitKind::NewBranch => "branch",
            GitKind::Worktree => "worktree",
            GitKind::Commits => "commits",
        }
    }
    /// Newsworthiness: merges into the default branch lead the bulletin.
    fn base_score(self) -> u32 {
        match self {
            GitKind::Merge => 90,
            // A release is as big as a merge: breaking news by default (breaking_score 85).
            GitKind::Tag => 88,
            GitKind::NewBranch => 50,
            GitKind::Worktree => 40,
            GitKind::Commits => 20,
        }
    }
}

#[derive(Debug, Clone)]
pub struct GitEvent {
    /// `git-<kind>-<16 hex>`, stable for the same merge/tag/branch/worktree/batch tip.
    pub id: String,
    pub kind: GitKind,
    /// Branch, tag or worktree branch the story is about (raw, not yet speakable).
    pub subject: String,
    /// One-line summary for logs and the script's `sources[].title` (may hold raw names).
    pub title: String,
    /// Commit subjects that tell what changed (newest first, at most 8).
    pub details: Vec<String>,
    /// Commits involved (merged commits, batched commits).
    pub count: usize,
    pub ts: DateTime<Utc>,
    pub score: u32,
    /// (sha, subject) of every commit in a [`GitKind::Commits`] batch, newest first (empty for
    /// other kinds). The watch worker uses it to never re-announce a commit.
    pub commits: Vec<(String, String)>,
    /// T3d: who did it (authors, co-authors, the merger or tagger), most commits first; bots
    /// and AI co-authors left out, `.mailmap` and the best name per email applied. Spoken names
    /// come from [`crate::people::Namer`].
    pub people: Vec<Person>,
    /// T3d: a merged GitHub pull request: (owner/name from the `origin` remote, number); its
    /// author is asked of `gh` when online.
    pub pr: Option<(String, u32)>,
    /// The common git dir of the repo it was read from (set by [`Repo::events`] and
    /// [`Repo::merges_since_commit`]): breaking news only from the focus repo ([`crate::focus`]).
    pub repo: Option<PathBuf>,
    /// A merge: the merge commit's sha (the inbox item id `git:<repo>:sha:<7>`).
    pub sha: Option<String>,
}

pub struct Repo {
    pub path: PathBuf,
    /// Email (lower case) -> the best name any commit gives it (mailmap applied), built once.
    names: OnceLock<HashMap<String, String>>,
    /// The `origin` remote as owner/name, read once.
    github: OnceLock<Option<String>>,
}

/// `7d`, `24h`, `2w`, `30m` or an RFC 3339 / `YYYY-MM-DD` date.
pub fn parse_since(s: &str, now: DateTime<Utc>) -> Result<DateTime<Utc>> {
    let s = s.trim();
    if let Some((num, unit)) = s.char_indices().last().map(|(i, c)| (&s[..i], c))
        && let Ok(n) = num.parse::<i64>()
    {
        let d = match unit {
            'm' => Duration::minutes(n),
            'h' => Duration::hours(n),
            'd' => Duration::days(n),
            'w' => Duration::weeks(n),
            _ => bail!("bad --since unit in {s:?} (use m, h, d or w)"),
        };
        return Ok(now - d);
    }
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Ok(t.with_timezone(&Utc));
    }
    if let Ok(d) = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Ok(d.and_hms_opt(0, 0, 0).unwrap().and_utc());
    }
    bail!("bad --since {s:?}: use 7d, 24h, 2w or a date like 2026-12-01")
}

fn hash_id(kind: GitKind, key: &str) -> String {
    let mut h = Sha256::new();
    h.update(b"git\0");
    h.update(kind.as_str().as_bytes());
    h.update(b"\0");
    h.update(key.as_bytes());
    let hex: String = h
        .finalize()
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("git-{}-{hex}", kind.as_str())
}

const FS: char = '\u{1f}';

const RS: char = '\u{1e}';

/// One commit as read by [`Repo::log`].
#[derive(Debug, Clone)]
struct Commit {
    sha: String,
    parents: Vec<String>,
    /// Author date.
    ts: DateTime<Utc>,
    subject: String,
    /// (name, email), mailmap applied.
    author: (String, String),
    /// `Co-authored-by` trailers as (name, email), mailmap applied.
    co: Vec<(String, String)>,
}

/// Raw (name, email, commits) of the commits' authors and co-authors, plus `extra` with 0.
fn contributions(
    commits: &[Commit],
    extra: Option<&(String, String)>,
) -> Vec<(String, String, usize)> {
    let mut v: Vec<(String, String, usize)> = Vec::new();
    for c in commits {
        for (n, e) in std::iter::once(&c.author).chain(c.co.iter()) {
            v.push((n.clone(), e.clone(), 1));
        }
    }
    if let Some((n, e)) = extra {
        v.push((n.clone(), e.clone(), 0));
    }
    v
}

/// The PR number of a GitHub merge subject ("Merge pull request #12 from ...").
pub fn pr_number(subject: &str) -> Option<u32> {
    let rest = subject.trim().strip_prefix("Merge pull request #")?;
    rest.split_whitespace().next()?.parse().ok()
}

impl Repo {
    pub fn open(path: &Path) -> Result<Self> {
        let r = Repo::at(path.to_path_buf());
        let top = r
            .git(&["rev-parse", "--show-toplevel"])
            .with_context(|| format!("{} is not a git repository", path.display()))?;
        Ok(Repo::at(PathBuf::from(top.trim())))
    }

    fn at(path: PathBuf) -> Self {
        Repo {
            path,
            names: OnceLock::new(),
            github: OnceLock::new(),
        }
    }

    /// Email -> best name over the whole history (all refs, `.mailmap` applied): a real name
    /// beats a handle or an address, then the most used.
    fn names(&self) -> &HashMap<String, String> {
        self.names.get_or_init(|| {
            let out = self
                .git(&["log", "--all", "--format=%aN%x1f%aE"])
                .unwrap_or_default();
            let mut counts: HashMap<(String, String), usize> = HashMap::new();
            for l in out.lines() {
                if let Some((n, e)) = l.split_once(FS) {
                    *counts
                        .entry((e.trim().to_lowercase(), n.trim().to_string()))
                        .or_default() += 1;
                }
            }
            let mut best: HashMap<String, (String, usize)> = HashMap::new();
            let mut all: Vec<_> = counts.into_iter().collect();
            all.sort();
            for ((e, n), c) in all {
                if e.is_empty() {
                    continue;
                }
                match best.get_mut(&e) {
                    Some(b) => {
                        let real = (people::looks_real(&n), c);
                        if real > (people::looks_real(&b.0), b.1) {
                            *b = (n, c);
                        }
                    }
                    None => {
                        best.insert(e, (n, c));
                    }
                }
            }
            best.into_iter().map(|(e, (n, _))| (e, n)).collect()
        })
    }

    /// People from raw contributions, with this repo's best names.
    fn people(&self, raw: &[(String, String, usize)]) -> Vec<Person> {
        people::gather(raw, self.names())
    }

    fn github(&self) -> Option<String> {
        self.github
            .get_or_init(|| crate::cfgfile::origin_of(&self.path))
            .clone()
    }

    /// `.mailmap` for "Name <email>" contacts (co-authors; `%aN`/`%aE` already do authors).
    fn mailmap(
        &self,
        contacts: &[(String, String)],
    ) -> HashMap<(String, String), (String, String)> {
        let mut m = HashMap::new();
        let args: Vec<String> = contacts
            .iter()
            .filter(|(_, e)| !e.is_empty())
            .map(|(n, e)| format!("{n} <{e}>"))
            .collect();
        if args.is_empty() {
            return m;
        }
        let mut a = vec!["check-mailmap"];
        a.extend(args.iter().map(String::as_str));
        let Ok(out) = self.git(&a) else { return m };
        let src: Vec<&(String, String)> = contacts.iter().filter(|(_, e)| !e.is_empty()).collect();
        for (c, l) in src.into_iter().zip(out.lines()) {
            if let Some(mapped) = people::parse_contact(l) {
                m.insert(c.clone(), mapped);
            }
        }
        m
    }

    fn git(&self, args: &[&str]) -> Result<String> {
        let out = crate::subproc::output(
            Command::new("git")
                .arg("-C")
                .arg(&self.path)
                .args(args)
                .env("GIT_PAGER", "cat"),
            crate::subproc::GIT,
        )
        .context("run git (is it installed?)")?;
        if !out.status.success() {
            bail!(
                "git {}: {}",
                args.join(" "),
                crate::subproc::stderr_line(&out)
            );
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// What the events of this clone are made of, in short: every ref with its commit, and the
    /// worktrees. Unchanged = the same events (`watch` skips the rescan).
    pub fn fingerprint(&self) -> Result<String> {
        let refs = self.git(&["for-each-ref", "--format=%(refname) %(objectname)"])?;
        let wt = self.git(&["worktree", "list", "--porcelain"])?;
        Ok(format!("{refs}\n{wt}"))
    }

    /// `master`, else `main`, else whatever HEAD points at.
    pub fn default_branch(&self) -> Result<String> {
        for b in ["master", "main"] {
            if self
                .git(&[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("refs/heads/{b}"),
                ])
                .is_ok()
            {
                return Ok(b.into());
            }
        }
        Ok(self
            .git(&["rev-parse", "--abbrev-ref", "HEAD"])?
            .trim()
            .to_string())
    }

    fn branches(&self) -> Result<Vec<(String, String)>> {
        let out = self.git(&[
            "for-each-ref",
            "--format=%(refname:short)%1f%(objectname)",
            "refs/heads",
        ])?;
        Ok(out
            .lines()
            .filter_map(|l| l.split_once(FS))
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect())
    }

    /// The commits of `git log <args>` with authors and co-authors (mailmap applied).
    fn log(&self, args: &[&str]) -> Result<Vec<Commit>> {
        let mut a = vec![
            "log",
            "--format=%H%x1f%P%x1f%aI%x1f%aN%x1f%aE%x1f%(trailers:key=Co-authored-by,valueonly,separator=%x1e)%x1f%s",
        ];
        a.extend_from_slice(args);
        // Revisions only, never paths: `--` keeps a branch named like a file a revision.
        a.push("--");
        let out = self.git(&a)?;
        let mut v = Vec::new();
        for l in out.lines() {
            let f: Vec<&str> = l.splitn(7, FS).collect();
            if f.len() < 7 {
                continue;
            }
            let Ok(ts) = DateTime::parse_from_rfc3339(f[2]) else {
                continue;
            };
            v.push(Commit {
                sha: f[0].to_string(),
                parents: f[1].split_whitespace().map(String::from).collect(),
                ts: ts.with_timezone(&Utc),
                subject: f[6].to_string(),
                author: (f[3].trim().to_string(), f[4].trim().to_string()),
                co: f[5].split(RS).filter_map(people::parse_contact).collect(),
            });
        }
        let co: Vec<(String, String)> = v.iter().flat_map(|c| c.co.iter().cloned()).collect();
        if !co.is_empty() {
            let m = self.mailmap(&co);
            for c in &mut v {
                for x in &mut c.co {
                    if let Some(y) = m.get(x) {
                        *x = y.clone();
                    }
                }
            }
        }
        Ok(v)
    }

    /// When the branch was created: oldest reflog entry, else its oldest own commit.
    fn branch_created(&self, branch: &str, default: &str) -> Option<DateTime<Utc>> {
        let r = format!("refs/heads/{branch}");
        if let Ok(out) = self.git(&["reflog", "show", "--date=iso-strict", "--format=%gd", &r])
            && let Some(last) = out.lines().last()
            && let Some(ts) = last
                .rsplit_once("@{")
                .and_then(|(_, t)| t.strip_suffix('}'))
            && let Ok(t) = DateTime::parse_from_rfc3339(ts)
        {
            return Some(t.with_timezone(&Utc));
        }
        let range = format!("{default}..{branch}");
        self.log(&["--reverse", "--no-merges", &range])
            .ok()?
            .first()
            .map(|c| c.ts)
    }

    /// All newsworthy events since `since`, best first.
    pub fn events(&self, since: DateTime<Utc>, now: DateTime<Utc>) -> Result<Vec<GitEvent>> {
        // A repo without a commit yet (`git init` only): no history, no news (W-8).
        if self
            .git(&["rev-parse", "--verify", "--quiet", "HEAD"])
            .is_err()
        {
            return Ok(vec![]);
        }
        let default = self.default_branch()?;
        let since_arg = format!("--since={}", since.to_rfc3339());
        // Nothing after `now`: a retro for a past day must not count later work.
        let until_arg = format!("--until={}", now.to_rfc3339());
        let branches = self.branches()?;
        let default_tip = branches
            .iter()
            .find(|(b, _)| *b == default)
            .map(|(_, s)| s.clone())
            .unwrap_or_default();
        let mut ev = Vec::new();

        // 1. Merges into the default branch (first-parent line only: the trunk's own story).
        for c in self.log(&[
            &default,
            "--first-parent",
            "--merges",
            &since_arg,
            &until_arg,
        ])? {
            if let Some(e) = self.merge_event(&default, c) {
                ev.push(e);
            }
        }

        // 2. Commits made straight on the default branch (no merge), batched.
        let direct = self.log(&[
            &default,
            "--first-parent",
            "--no-merges",
            &since_arg,
            &until_arg,
        ])?;
        if !direct.is_empty() {
            ev.push(self.batch(&default, &direct));
        }

        // 3. Other branches: newly created ones, plus their own commits batched.
        for (b, tip) in &branches {
            if *b == default || (["main", "master"].contains(&b.as_str()) && *tip == default_tip) {
                continue;
            }
            let range = format!("{default}..{b}");
            let own = self.log(&["--no-merges", &range, &since_arg, &until_arg])?;
            if let Some(created) = self.branch_created(b, &default)
                && created >= since
                && created <= now
            {
                ev.push(GitEvent {
                    id: hash_id(GitKind::NewBranch, &format!("{b}\0{}", created.timestamp())),
                    kind: GitKind::NewBranch,
                    title: format!("New branch {b}"),
                    subject: b.clone(),
                    details: own.iter().take(3).map(|c| c.subject.clone()).collect(),
                    count: own.len(),
                    ts: created,
                    score: 0,
                    commits: vec![],
                    people: self.people(&contributions(&own, None)),
                    pr: None,
                    repo: None,
                    sha: None,
                });
            }
            if !own.is_empty() {
                ev.push(self.batch(b, &own));
            }
        }

        // 4. Tags (creation date: tagger date for annotated, commit date for light tags).
        for e in self.tag_events(&[])? {
            if e.ts >= since && e.ts <= now {
                ev.push(e);
            }
        }

        // 5. Linked worktrees (the main one is the repo itself, never news).
        ev.extend(self.worktrees(since)?.into_iter().filter(|e| e.ts <= now));

        let common = crate::focus::common_dir(&self.path);
        for e in &mut ev {
            e.score = score(e, now);
            e.repo = common.clone();
        }
        ev.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then(b.ts.cmp(&a.ts))
                .then(a.id.cmp(&b.id))
        });
        Ok(ev)
    }

    /// Whether `rev` names a commit in this repo (a full or abbreviated sha, or a ref).
    pub fn has_commit(&self, rev: &str) -> bool {
        !rev.is_empty()
            && !rev.starts_with('-')
            && self
                .git(&[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("{rev}^{{commit}}"),
                ])
                .is_ok()
    }

    /// The full sha of `rev` (a commit).
    pub fn resolve(&self, rev: &str) -> Result<String> {
        if rev.starts_with('-') {
            bail!("bad commit {rev:?}");
        }
        Ok(self
            .git(&[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{rev}^{{commit}}"),
            ])
            .with_context(|| format!("unknown commit {rev}"))?
            .trim()
            .to_string())
    }

    /// The common git dir: clones differ, worktrees of one clone share it.
    pub fn common_dir(&self) -> Result<PathBuf> {
        let d = self.git(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
        let p = PathBuf::from(d.trim());
        Ok(std::fs::canonicalize(&p).unwrap_or(p))
    }

    /// T3c: what landed on the default branch since commit `from`: its first-parent merges
    /// (oldest first) and the tags on the new commits (`--merged` the default branch, not merged
    /// in `from`). Same ids as [`Repo::events`], so the watch worker's and these never differ.
    pub fn merges_since_commit(&self, from: &str, now: DateTime<Utc>) -> Result<Vec<GitEvent>> {
        let from = self.resolve(from)?;
        let default = self.default_branch()?;
        let range = format!("{from}..{default}");
        let mut ev: Vec<GitEvent> = self
            .log(&[&range, "--first-parent", "--merges", "--reverse"])?
            .into_iter()
            .filter_map(|c| self.merge_event(&default, c))
            .collect();
        let mut tags = self.tag_events(&[
            &format!("--merged={default}"),
            &format!("--no-merged={from}"),
        ])?;
        tags.sort_by(|a, b| a.ts.cmp(&b.ts).then(a.id.cmp(&b.id)));
        ev.extend(tags);
        let common = crate::focus::common_dir(&self.path);
        for e in &mut ev {
            e.score = score(e, now);
            e.repo = common.clone();
        }
        Ok(ev)
    }

    /// A first-parent merge commit as a [`GitKind::Merge`] event (`None` for a non-merge).
    fn merge_event(&self, default: &str, c: Commit) -> Option<GitEvent> {
        if c.parents.len() < 2 {
            return None;
        }
        let (sha, parents, ts, subj) = (&c.sha, &c.parents, c.ts, &c.subject);
        let range = format!("{}..{}", parents[0], parents[1]);
        let merged = self.log(&["--no-merges", &range]).unwrap_or_default();
        let branch = merged_branch_name(subj).unwrap_or_else(|| "a side branch".into());
        let pr = pr_number(subj).and_then(|n| Some((self.github()?, n)));
        Some(GitEvent {
            id: hash_id(GitKind::Merge, sha),
            kind: GitKind::Merge,
            title: format!(
                "Merge {branch} into {default} ({} commits): {subj}",
                merged.len()
            ),
            subject: branch,
            // The merge message's own summary ("Merge x: what it brings") leads the details.
            details: subj
                .split_once(": ")
                .map(|(_, tail)| tail.to_string())
                .into_iter()
                .chain(merged.iter().take(8).map(|c| c.subject.clone()))
                .collect(),
            count: merged.len(),
            ts,
            score: 0,
            commits: vec![],
            // The merger is credited only when nobody else is (all bots, or an empty merge).
            people: match self.people(&contributions(&merged, None)) {
                p if p.is_empty() => self.people(&contributions(&[], Some(&c.author))),
                p => p,
            },
            pr,
            repo: None,
            sha: Some(sha.clone()),
        })
    }

    /// Tags (filtered by extra `for-each-ref` args) as [`GitKind::Tag`] events, any date.
    fn tag_events(&self, filter: &[&str]) -> Result<Vec<GitEvent>> {
        let mut args = vec![
            "for-each-ref",
            "--format=%(refname:short)%1f%(creatordate:iso-strict)%1f%(objectname)%1f%(taggername)%1f%(taggeremail)%1f%(authorname)%1f%(authoremail)%1f%(contents:subject)",
        ];
        args.extend_from_slice(filter);
        args.push("refs/tags");
        let mut v = Vec::new();
        for l in self.git(&args)?.lines() {
            let f: Vec<&str> = l.splitn(8, FS).collect();
            if f.len() < 8 {
                continue;
            }
            let Ok(ts) = DateTime::parse_from_rfc3339(f[1]) else {
                continue;
            };
            // Annotated: the tagger; light: the commit's author.
            let (n, e) = if f[3].is_empty() {
                (f[5], f[6])
            } else {
                (f[3], f[4])
            };
            let who = (
                n.trim().to_string(),
                e.trim().trim_matches(['<', '>']).to_string(),
            );
            let who = self
                .mailmap(std::slice::from_ref(&who))
                .remove(&who)
                .unwrap_or(who);
            v.push(GitEvent {
                id: hash_id(GitKind::Tag, &format!("{}\0{}", f[0], f[2])),
                kind: GitKind::Tag,
                title: format!("Tag {}", f[0]),
                subject: f[0].to_string(),
                details: if f[7].is_empty() {
                    vec![]
                } else {
                    vec![f[7].to_string()]
                },
                count: 0,
                ts: ts.with_timezone(&Utc),
                score: 0,
                commits: vec![],
                people: self.people(&[(who.0, who.1, 0)]),
                pr: None,
                repo: None,
                sha: None,
            });
        }
        Ok(v)
    }

    /// Who committed in the window (all branches, no merges; co-authors count, bots and AI
    /// co-authors left out), most commits first.
    /// Also the number of commits (bots' left out).
    pub fn authors(
        &self,
        since: DateTime<Utc>,
        until: DateTime<Utc>,
    ) -> Result<(Vec<Person>, usize)> {
        let commits = self.log(&[
            "--all",
            "--no-merges",
            &format!("--since={}", since.to_rfc3339()),
            &format!("--until={}", until.to_rfc3339()),
        ])?;
        let human = commits
            .iter()
            .filter(|c| !people::is_bot(&c.author.0, &c.author.1))
            .count();
        Ok((self.people(&contributions(&commits, None)), human))
    }

    fn worktrees(&self, since: DateTime<Utc>) -> Result<Vec<GitEvent>> {
        let common = self.git(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
        let admin = PathBuf::from(common.trim()).join("worktrees");
        let out = self.git(&["worktree", "list", "--porcelain"])?;
        let mut v = Vec::new();
        for block in out.split("\n\n").skip(1) {
            let mut path = None;
            let mut branch = None;
            for l in block.lines() {
                if let Some(p) = l.strip_prefix("worktree ") {
                    path = Some(PathBuf::from(p));
                } else if let Some(b) = l.strip_prefix("branch refs/heads/") {
                    branch = Some(b.to_string());
                }
            }
            let Some(path) = path else { continue };
            // Creation time: git writes <common>/worktrees/<name>/commondir once, at `worktree add`.
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let ts = find_admin_dir(&admin, &path, &name)
                .and_then(|d| std::fs::metadata(d.join("commondir")).ok())
                .and_then(|m| m.modified().ok())
                .map(DateTime::<Utc>::from);
            let Some(ts) = ts else { continue };
            if ts < since {
                continue;
            }
            let subject = branch.clone().unwrap_or_else(|| name.clone());
            v.push(GitEvent {
                id: hash_id(
                    GitKind::Worktree,
                    &format!("{}\0{}", path.display(), ts.timestamp()),
                ),
                kind: GitKind::Worktree,
                title: format!(
                    "New worktree {name} on {}",
                    branch.as_deref().unwrap_or("a detached head")
                ),
                subject,
                details: vec![],
                count: 0,
                ts,
                score: 0,
                commits: vec![],
                people: vec![],
                pr: None,
                repo: None,
                sha: None,
            });
        }
        Ok(v)
    }
}

/// The admin dir whose `gitdir` file points at `<worktree>/.git`.
fn find_admin_dir(admin: &Path, wt: &Path, name: &str) -> Option<PathBuf> {
    let want = wt.join(".git");
    let guess = admin.join(name);
    let points_here = |d: &Path| {
        std::fs::read_to_string(d.join("gitdir"))
            .map(|s| {
                Path::new(s.trim()) == want
                    || std::fs::canonicalize(s.trim()).ok() == std::fs::canonicalize(&want).ok()
            })
            .unwrap_or(false)
    };
    if points_here(&guess) {
        return Some(guess);
    }
    std::fs::read_dir(admin)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|d| points_here(d))
}

/// Points an event loses per hour of age: 4 a day ([`score`]).
pub const AGE_PENALTY_HOURS: u32 = 6;
/// Most points age takes off (reached after 5 days).
pub const AGE_PENALTY_MAX: u32 = 30;

/// Newsworthiness 0..=100: the kind first, then freshness, then size. W1 retune: size adds at
/// most 5 (a commit per 4, capped at 20 commits) and age takes 1 point per 6 hours (4 a day, at
/// most 30), so a merge from today outranks a bigger one from a few days ago; a day-old
/// merge still beats a fresh new branch. W-4: a merge's size adds nothing, so among merges of
/// the same 6 hours the newest leads (ties go to the newer event).
pub fn score(e: &GitEvent, now: DateTime<Utc>) -> u32 {
    let hours = (now - e.ts).num_hours().clamp(0, 24 * 30) as u32;
    let size = match e.kind {
        GitKind::Commits => (e.count as u32).min(20),
        _ => 0,
    };
    (e.kind.base_score() + size / 4)
        .saturating_sub((hours / AGE_PENALTY_HOURS).min(AGE_PENALTY_MAX))
}

/// A commit batch reduced to the given commits (newest first), or `None` if none are left.
/// Same id scheme as [`Repo::events`], keyed by the new tip.
pub fn batch_of(e: &GitEvent, keep: Vec<(String, String)>, now: DateTime<Utc>) -> Option<GitEvent> {
    let (tip, _) = keep.first()?.clone();
    let mut b = e.clone();
    b.id = hash_id(GitKind::Commits, &format!("{}\0{tip}", e.subject));
    b.title = format!("{} new commit(s) on {}", keep.len(), e.subject);
    b.details = keep.iter().take(8).map(|c| c.1.clone()).collect();
    b.count = keep.len();
    b.commits = keep;
    b.score = score(&b, now);
    Some(b)
}

impl Repo {
    fn batch(&self, branch: &str, commits: &[Commit]) -> GitEvent {
        let tip = &commits[0].sha;
        GitEvent {
            id: hash_id(GitKind::Commits, &format!("{branch}\0{tip}")),
            kind: GitKind::Commits,
            title: format!("{} new commit(s) on {branch}", commits.len()),
            subject: branch.to_string(),
            details: commits.iter().take(8).map(|c| c.subject.clone()).collect(),
            count: commits.len(),
            ts: commits[0].ts,
            score: 0,
            commits: commits
                .iter()
                .map(|c| (c.sha.clone(), c.subject.clone()))
                .collect(),
            people: self.people(&contributions(commits, None)),
            pr: None,
            repo: None,
            sha: None,
        }
    }
}

/// Branch name from a merge subject: "Merge branch 'x'", "Merge x: ...", "Merge x into y",
/// "Merge pull request #1 from owner/x".
pub fn merged_branch_name(subject: &str) -> Option<String> {
    let s = subject.trim();
    if let Some(rest) = s.strip_prefix("Merge branch '") {
        return rest.split('\'').next().map(String::from);
    }
    if let Some(rest) = s.strip_prefix("Merge pull request ")
        && let Some((_, from)) = rest.split_once(" from ")
    {
        let b = from.split_whitespace().next()?;
        return Some(b.split_once('/').map(|(_, x)| x).unwrap_or(b).to_string());
    }
    let rest = s.strip_prefix("Merge ")?;
    let word = rest
        .split_whitespace()
        .next()?
        .trim_end_matches(':')
        .trim_matches('\'');
    (!word.is_empty()).then(|| word.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_subjects() {
        assert_eq!(
            merged_branch_name("Merge branch 'track/voice'").as_deref(),
            Some("track/voice")
        );
        assert_eq!(
            merged_branch_name("Merge branch 'x' into master").as_deref(),
            Some("x")
        );
        assert_eq!(
            merged_branch_name("Merge track/player: P1 plays MFP").as_deref(),
            Some("track/player")
        );
        assert_eq!(
            merged_branch_name("Merge pull request #12 from me/feature/seek").as_deref(),
            Some("feature/seek")
        );
        assert_eq!(merged_branch_name("Add thing"), None);
    }

    #[test]
    fn pr_numbers() {
        assert_eq!(
            pr_number("Merge pull request #12 from me/feature/seek"),
            Some(12)
        );
        assert_eq!(pr_number("Merge track/voice: x"), None);
    }

    #[test]
    fn since_forms() {
        let now = DateTime::parse_from_rfc3339("2026-12-18T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(parse_since("7d", now).unwrap(), now - Duration::days(7));
        assert_eq!(parse_since("24h", now).unwrap(), now - Duration::hours(24));
        assert_eq!(parse_since("2w", now).unwrap(), now - Duration::weeks(2));
        assert_eq!(
            parse_since("2026-12-01", now).unwrap().to_rfc3339(),
            "2026-12-01T00:00:00+00:00"
        );
        assert!(parse_since("7x", now).is_err());
    }
}
