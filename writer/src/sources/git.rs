//! W3: the git feed of one `[[writer.repos]]` entry: merges into the default branch (its
//! first-parent line, local and `origin/<default>`) and tags, from every clone. A commit or tag
//! seen in several clones is one item (keyed by sha / tag name; the id uses the entry's label,
//! never the clone's path, so it is the same from any clone and across scans).

use super::{Item, base, short};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;

const FS: char = '\x1f';

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = crate::subproc::output(
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_PAGER", "cat"),
        crate::subproc::GIT,
    )
    .context("run git")?;
    if !out.status.success() {
        bail!(
            "git {}: {}",
            args.first().unwrap_or(&""),
            crate::subproc::stderr_line(&out)
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn time(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s.trim())
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

/// A merge seen in a clone.
struct Merge {
    sha: String,
    at: DateTime<Utc>,
    subject: String,
    /// (author, subject) of the merged commits, newest first.
    merged: Vec<(String, String)>,
}

fn merges(dir: &Path, since: DateTime<Utc>, now: DateTime<Utc>) -> Result<Vec<Merge>> {
    let repo = crate::gitlog::Repo::open(dir)?;
    let default = repo.default_branch()?;
    let mut refs = vec![default.clone()];
    let remote = format!("origin/{default}");
    if git(dir, &["rev-parse", "--verify", "--quiet", &remote]).is_ok() {
        refs.push(remote);
    }
    let mut out = Vec::new();
    for r in refs {
        let log = git(
            dir,
            &[
                "log",
                &r,
                "--first-parent",
                "--merges",
                &format!("--since={}", since.to_rfc3339()),
                &format!("--until={}", now.to_rfc3339()),
                "--format=%H%x1f%P%x1f%cI%x1f%s",
                "--",
            ],
        )?;
        for l in log.lines() {
            let f: Vec<&str> = l.splitn(4, FS).collect();
            if f.len() < 4 {
                continue;
            }
            let parents: Vec<&str> = f[1].split_whitespace().collect();
            let Some(at) = time(f[2]) else { continue };
            if parents.len() < 2 {
                continue;
            }
            let range = format!("{}..{}", parents[0], parents[1]);
            // At most 31: a roundup names a few (a merge of a long-lived branch is not 5000).
            let merged = git(
                dir,
                &[
                    "log",
                    "--no-merges",
                    "-n",
                    "31",
                    "--format=%aN%x1f%s",
                    &range,
                    "--",
                ],
            )
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_once(FS))
            .map(|(a, s)| (a.to_string(), s.to_string()))
            .collect();
            out.push(Merge {
                sha: f[0].to_string(),
                at,
                subject: f[3].to_string(),
                merged,
            });
        }
    }
    Ok(out)
}

struct Tag {
    name: String,
    at: DateTime<Utc>,
    subject: String,
    who: String,
}

fn tags(dir: &Path, since: DateTime<Utc>, now: DateTime<Utc>) -> Result<Vec<Tag>> {
    let out = git(
        dir,
        &[
            "for-each-ref",
            "--format=%(refname:short)%1f%(creatordate:iso-strict)%1f%(contents:subject)%1f%(taggername)%1f%(authorname)",
            "refs/tags",
        ],
    )?;
    Ok(out
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.splitn(5, FS).collect();
            if f.len() < 5 {
                return None;
            }
            let at = time(f[1])?;
            (at >= since && at <= now).then(|| Tag {
                name: f[0].to_string(),
                at,
                subject: f[2].to_string(),
                who: if f[3].is_empty() { f[4] } else { f[3] }.to_string(),
            })
        })
        .collect())
}

/// The person with most commits among the merged ones (bots left out).
fn top_author(merged: &[(String, String)]) -> Option<String> {
    let mut n: BTreeMap<&str, usize> = BTreeMap::new();
    for (a, _) in merged {
        if !crate::people::is_bot(a, "") {
            *n.entry(a.as_str()).or_default() += 1;
        }
    }
    n.into_iter()
        .max_by_key(|(a, c)| (*c, std::cmp::Reverse(*a)))
        .map(|(a, _)| a.to_string())
}

fn merge_item(label: &str, github: Option<&str>, m: &Merge) -> Item {
    let branch =
        crate::gitlog::merged_branch_name(&m.subject).unwrap_or_else(|| "a side branch".into());
    let summary = m.subject.split_once(": ").map(|(_, s)| s.to_string());
    let title = match (&summary, crate::gitlog::pr_number(&m.subject)) {
        (Some(s), _) => format!("merge {branch}: {s}"),
        (None, Some(n)) => format!("merge {branch} (PR #{n})"),
        (None, None) => format!("merge {branch}"),
    };
    let mut facts = vec![format!(
        "{} commit(s), merge commit {}",
        m.merged.len(),
        short(&m.sha)
    )];
    facts.extend(m.merged.iter().take(5).map(|(_, s)| s.clone()));
    let mut body = format!("{}\nMerged commits:\n", m.subject);
    for (a, s) in m.merged.iter().take(30) {
        body.push_str(&format!("- {s} ({a})\n"));
    }
    let size = (m.merged.len() as i64 / 4).min(5);
    Item {
        id: format!("git:{label}:sha:{}", short(&m.sha)),
        source: "git".into(),
        repo: Some(label.to_string()),
        title,
        summary: Some(m.subject.clone()),
        facts,
        body: Some(crate::util::truncate(&body, 4000)),
        url: github.map(|g| format!("https://github.com/{g}/commit/{}", m.sha)),
        author: top_author(&m.merged),
        at: m.at,
        score_parts: [
            ("base".to_string(), base::MERGE),
            ("size".to_string(), size),
        ]
        .into(),
        kind_hint: Some("news".into()),
        seconds_hint: Some(20),
        dedupe_key: Some(format!("sha:{}", short(&m.sha))),
        ..Default::default()
    }
}

fn tag_item(label: &str, github: Option<&str>, t: &Tag, now: DateTime<Utc>) -> Item {
    let fresh = (now - t.at).num_hours() < 12;
    Item {
        id: format!("git:{label}:tag:{}", t.name),
        source: "git".into(),
        repo: Some(label.to_string()),
        title: if t.subject.is_empty() || t.subject == t.name {
            format!("tag {}", t.name)
        } else {
            format!("tag {}: {}", t.name, t.subject)
        },
        facts: (!t.subject.is_empty())
            .then(|| t.subject.clone())
            .into_iter()
            .collect(),
        url: github.map(|g| format!("https://github.com/{g}/releases/tag/{}", t.name)),
        author: (!t.who.is_empty() && !crate::people::is_bot(&t.who, "")).then(|| t.who.clone()),
        at: t.at,
        score_parts: [("base".to_string(), base::TAG)].into(),
        kind_hint: Some(if fresh { "breaking" } else { "news" }.into()),
        seconds_hint: Some(if fresh { 15 } else { 20 }),
        dedupe_key: Some(format!("tag:{}", t.name)),
        ..Default::default()
    }
}

/// The items of one repo entry from all its clones. An error only when no clone could be read.
pub fn items(
    label: &str,
    github: Option<&str>,
    clones: &[PathBuf],
    since: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Result<Vec<Item>> {
    if clones.is_empty() {
        bail!("no local clone found");
    }
    let mut by_id: HashMap<String, Item> = HashMap::new();
    let mut errors = Vec::new();
    let mut read = 0;
    // Clones are read in parallel; results are merged in clone order (first clone wins).
    let results: Vec<Result<(Vec<Merge>, Vec<Tag>)>> = std::thread::scope(|s| {
        let hs: Vec<_> = clones
            .iter()
            .map(|dir| {
                s.spawn(move || {
                    merges(dir, since, now).and_then(|m| Ok((m, tags(dir, since, now)?)))
                })
            })
            .collect();
        hs.into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("git reader panicked")))
            })
            .collect()
    });
    for (dir, r) in clones.iter().zip(results) {
        match r {
            Ok((ms, ts)) => {
                read += 1;
                for m in ms {
                    let it = merge_item(label, github, &m);
                    by_id.entry(it.id.clone()).or_insert(it);
                }
                for t in ts {
                    let it = tag_item(label, github, &t, now);
                    by_id.entry(it.id.clone()).or_insert(it);
                }
            }
            Err(e) => errors.push(format!("{}: {e:#}", crate::cfgfile::tilde(dir))),
        }
    }
    if read == 0 {
        bail!("{}", errors.join("; "));
    }
    let mut v: Vec<Item> = by_id.into_values().collect();
    v.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(v)
}
