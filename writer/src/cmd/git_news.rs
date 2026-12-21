//! `git-news`: one command, three sources of stories: a window of the git history (default),
//! the merge news `--since-commit` (after a restart), or the inbox items `--from` (the desk).

use super::desk::{self, FromFlags};
use super::parse_now;
use super::words::{WordsFlags, phrase_note, report};
use anyhow::Result;
use chrono::{DateTime, Utc};
use clap::Args;
use radio_writer::news::{self, Gen};
use radio_writer::{focus, gitlog, progress};
use std::path::{Path, PathBuf};

#[derive(Args)]
pub struct GitNewsFlags {
    #[arg(long, default_value = ".")]
    repo: PathBuf,
    /// Look back: 7d, 24h, 2w or a date (YYYY-MM-DD). Default: the since_days setting.
    #[arg(long)]
    since: Option<String>,
    /// How many stories to write.
    #[arg(long, default_value_t = 1)]
    max: usize,
    /// Leave out events scoring under this (default: the min_score setting).
    #[arg(long)]
    min_score: Option<u32>,
    /// The merges (first-parent, default branch) and tags after this commit, in every repo
    /// of config.toml [[writer.repos]] (paths) and --repo that has it: one news script per
    /// item, one roundup for more than 3. Already announced items are skipped (re-running
    /// writes nothing new). Unknown commit: exit 3.
    #[arg(long, value_name = "SHA", conflicts_with_all = ["since", "max", "min_score"])]
    since_commit: Option<String>,
    /// With --since-commit: mark the scripts "air_asap": true (aired as soon as voiced, even
    /// in manual mode) with a high priority.
    #[arg(long, requires = "since_commit")]
    air_asap: bool,
    /// With --since-commit: "air_asap" only when the repo is the breaking-news repo now (the
    /// focus, [writer.breaking]; `radio-writer focus`), else the merges are regular news. What
    /// the station supervisor asks for on a restart.
    #[arg(long, requires = "since_commit", conflicts_with = "air_asap")]
    air_asap_if_focus: bool,
    #[arg(long)]
    out_dir: PathBuf,
    /// Use the built-in templates instead of a model (local or Claude).
    #[arg(long)]
    offline: bool,
    #[command(flatten)]
    pub words: WordsFlags,
    #[command(flatten)]
    from: FromFlags,
}

/// `git-news`: `--from` items, else `--since-commit` merges, else the history window.
pub fn git_news_cmd(home: &Path, f: GitNewsFlags) -> Result<()> {
    if !f.from.from.is_empty() {
        return desk::git_news_from(home, f.out_dir, f.offline, f.words, f.from);
    }
    let now = parse_now(f.from.now.as_deref())?;
    let (mut g, settings) = f.words.words_gen(home, f.offline, true, &f.out_dir);
    g.focus = Some(std::sync::Arc::new(focus_now(home, &f.repo, now)));
    match &f.since_commit {
        Some(sha) => since_commit(home, &g, &f, sha, now),
        None => {
            let since = f
                .since
                .clone()
                .unwrap_or_else(|| format!("{}d", settings.since_days));
            let min_score = f.min_score.unwrap_or(settings.min_score);
            window(home, &g, &f, since, min_score, now)
        }
    }
}

/// The merges and tags since a commit, in every configured clone and --repo.
fn since_commit(
    home: &Path,
    g: &Gen,
    f: &GitNewsFlags,
    sha: &str,
    now: DateTime<Utc>,
) -> Result<()> {
    progress::stage("collect", &format!("merges and tags since {sha}"));
    // The repos of config.toml (their local paths), then --repo.
    let mut candidates: Vec<PathBuf> = match radio_writer::cfgfile::load(home) {
        Ok(l) => l.cfg.repos.iter().flat_map(|r| r.local_paths()).collect(),
        Err(e) => {
            eprintln!("config.toml not read ({e}); using --repo only");
            vec![]
        }
    };
    candidates.push(f.repo.clone());
    let found = radio_writer::merges::find(&candidates, sha, now)?;
    let (air_asap, note) = if f.air_asap_if_focus {
        let fo = g.focus.as_ref().expect("focus resolved");
        let hit = found
            .repos
            .iter()
            .filter_map(|r| focus::common_dir(r))
            .find(|c| fo.allows_common(c));
        let name = found
            .repos
            .iter()
            .filter_map(|r| focus::common_dir(r))
            .find_map(|c| fo.repo_of_common(&c).map(|r| r.name.clone()))
            .or_else(|| {
                found
                    .repos
                    .first()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().to_string())
            })
            .unwrap_or_else(|| "this repo".into());
        eprintln!("{}; {}", fo.line(), fo.why());
        if hit.is_some() {
            eprintln!("merge news: {name} is the breaking-news repo: air_asap (breaks in)");
            (true, None)
        } else {
            let n = fo.downgrade_note(&name);
            eprintln!("merge news: {n}");
            (false, Some(n))
        }
    } else {
        (f.air_asap, None)
    };
    let rep =
        radio_writer::merges::write(g, &found, air_asap, note.as_deref(), home, &f.out_dir, now)?;
    let repos: Vec<String> = found
        .repos
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    eprintln!(
        "merge news since {sha} in {}: {} item(s), {} new, {} already announced",
        repos.join(", "),
        found.events.len(),
        rep.fresh.len(),
        rep.skipped.len()
    );
    for e in &found.events {
        let mark = if rep.skipped.iter().any(|s| s.id == e.id) {
            "  (already announced)"
        } else {
            ""
        };
        eprintln!("  {:<6} {}{mark}", e.kind.as_str(), e.title);
    }
    if rep.written.is_empty() {
        eprintln!("  nothing new to announce: no script written");
    }
    let made: Vec<news::Made> = rep
        .written
        .iter()
        .map(|(p, origin, why)| made_from_file(p, *origin, why.clone()))
        .collect();
    report(
        &made,
        serde_json::json!({
            "air_asap": air_asap,
            "skipped": rep.skipped.len(),
            "breaking_focus": g.focus.as_ref().map(|fo| fo.status_json()),
        }),
    );
    Ok(())
}

/// The top stories of a window of one repo's history.
fn window(
    home: &Path,
    g: &Gen,
    f: &GitNewsFlags,
    since: String,
    min_score: u32,
    now: DateTime<Utc>,
) -> Result<()> {
    let (repo, max) = (&f.repo, f.max);
    let since_ts = gitlog::parse_since(&since, now)?;
    progress::stage(
        "collect",
        &format!("git history of {} since {since}", repo.display()),
    );
    let (events, scripts) = news::git_news(g, repo, since_ts, max, min_score, now)?;
    progress::check_cancel();
    eprintln!(
        "git news from {} since {since} ({} events, min score {min_score}):",
        repo.display(),
        events.len()
    );
    let mut shown = 0;
    for e in &events {
        let mark = if e.score >= min_score && shown < max {
            shown += 1;
            "->"
        } else {
            "  "
        };
        eprintln!(
            " {mark} [{:>3}] {:<8} {:>4}h  {}",
            e.score,
            e.kind.as_str(),
            (now - e.ts).num_hours(),
            e.title
        );
    }
    if scripts.is_empty() {
        eprintln!("  nothing newsworthy in this window: no script written (try --since 30d)");
    }
    let mut made = vec![];
    for (s, origin, why) in scripts {
        eprintln!("  {}: {}", s.id, phrase_note(g, &s.id));
        made.push(news::write_fresh(&f.out_dir, home, s, origin, why)?);
    }
    report(
        &made,
        serde_json::json!({"events": events.len(), "since": since, "min_score": min_score}),
    );
    Ok(())
}

/// The focus now, with config.toml's repos (none: `--repo` stands in for them) and the
/// station root from `$STATION_ROOT` / the running binary (else `--repo`).
pub fn focus_now(home: &Path, repo: &Path, now: DateTime<Utc>) -> focus::Focus {
    let cfg = match radio_writer::cfgfile::load(home) {
        Ok(l) => l.cfg,
        Err(e) => {
            eprintln!("config.toml not read ({e}); breaking news: --repo only");
            radio_writer::cfgfile::WriterConfig::defaults(&Default::default())
        }
    };
    focus::resolve_cfg(home, &cfg, Some(repo), Some(repo), now)
}

/// [`news::Made`] for a script already written (the merge news path).
fn made_from_file(p: &Path, origin: news::Origin, why: Option<String>) -> news::Made {
    let v: serde_json::Value = std::fs::read_to_string(p)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let words = v["text"].as_str().unwrap_or("").split_whitespace().count();
    news::Made {
        path: p.to_path_buf(),
        id: v["id"].as_str().unwrap_or("").to_string(),
        kind: v["kind"].as_str().unwrap_or("").to_string(),
        routine: v["routine"].as_str().map(String::from),
        origin: origin.as_str(),
        fallback_reason: if origin == news::Origin::Template {
            why
        } else {
            None
        },
        words,
        seconds: radio_writer::polish::estimate_seconds(v["text"].as_str().unwrap_or("")),
        target_seconds: v["target_seconds"].as_f64().unwrap_or(0.0),
        title: v["title"].as_str().map(String::from),
    }
}
