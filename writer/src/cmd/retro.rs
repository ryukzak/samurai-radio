//! `retro`: today or this week in a local git repo, one script.

use super::parse_now;
use super::words::{WordsFlags, phrase_note, report};
use anyhow::Result;
use clap::Args;
use radio_writer::news;
use radio_writer::progress;
use radio_writer::retro::Period;
use std::path::{Path, PathBuf};

#[derive(Args)]
pub struct RetroFlags {
    #[arg(long, value_enum, default_value = "day")]
    period: Period,
    #[arg(long, default_value = ".")]
    repo: PathBuf,
    /// End of the period (RFC 3339; default now). The period starts at local midnight
    /// (day) or Monday midnight (week).
    #[arg(long)]
    now: Option<String>,
    #[arg(long)]
    out_dir: PathBuf,
    /// Use the built-in template instead of a model (local or Claude).
    #[arg(long)]
    offline: bool,
    #[command(flatten)]
    pub words: WordsFlags,
}

pub fn retro(home: &Path, f: RetroFlags) -> Result<()> {
    let RetroFlags {
        period,
        repo,
        now,
        out_dir,
        offline,
        words,
    } = f;
    let now = parse_now(now.as_deref())?;
    let (g, _) = words.words_gen(home, offline, false, &out_dir);
    progress::stage("collect", &format!("git history of {}", repo.display()));
    let (s, by, sum) = radio_writer::retro::retro(&g, &repo, period, now)?;
    let c = s.covers.as_ref().map(|c| (c.from.as_str(), c.to.as_str()));
    eprintln!(
        "retro {} ({} .. {}) from {}: {}; people: {}",
        s.covers
            .as_ref()
            .map(|c| c.label.as_str())
            .unwrap_or(period.label()),
        c.map(|c| c.0).unwrap_or("?"),
        c.map(|c| c.1).unwrap_or("?"),
        repo.display(),
        if sum.is_quiet() {
            "a quiet period".into()
        } else {
            sum.counts_phrase()
        },
        if sum.people.is_empty() {
            "none".into()
        } else {
            sum.people.join(", ")
        }
    );
    eprintln!("  ({})", phrase_note(&g, &s.id));
    let m = news::write_fresh(&out_dir, home, s, by.origin, by.fallback)?;
    report(&[m], serde_json::json!({}));
    Ok(())
}
