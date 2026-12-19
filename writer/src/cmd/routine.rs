//! `intro` and `routine` (the weather included): one routine jingle each.

use super::parse_now;
use super::words::{WordsFlags, report};
use anyhow::Result;
use chrono::{Duration, Utc};
use clap::Args;
use radio_writer::progress::{self, exit};
use radio_writer::routine::{self, Routine};
use radio_writer::{gitlog, news, weather};
use std::path::{Path, PathBuf};

#[derive(Args)]
pub struct IntroFlags {
    #[arg(long)]
    out_dir: PathBuf,
    /// Use the built-in template instead of the Claude CLI.
    #[arg(long)]
    offline: bool,
    #[command(flatten)]
    pub words: WordsFlags,
}

#[derive(Args)]
pub struct RoutineFlags {
    #[arg(value_enum)]
    which: Routine,
    #[arg(long)]
    out_dir: PathBuf,
    /// Use the built-in template instead of the Claude CLI.
    #[arg(long)]
    offline: bool,
    /// Pretend it is this time (RFC 3339); the greetings and the time check follow the local time.
    #[arg(long)]
    now: Option<String>,
    /// Weather: read CI runs / pull requests from <dir>/<owner>__<name>.{runs,prs}.json
    /// instead of `gh` (tests).
    #[arg(long, hide = true)]
    weather_fixtures: Option<PathBuf>,
    /// Weather: look back this many hours (default: the weather_window_hours setting).
    #[arg(long)]
    window_hours: Option<u32>,
    #[command(flatten)]
    pub words: WordsFlags,
}

pub fn intro(home: &Path, f: IntroFlags) -> Result<()> {
    progress::stage("collect", "intro: no sources");
    let (g, _) = f.words.words_gen(home, f.offline, false, &f.out_dir);
    let (s, by) = news::intro(&g, Utc::now());
    let m = news::write_fresh(&f.out_dir, home, s, by.origin, by.fallback)?;
    report(&[m], serde_json::json!({}));
    Ok(())
}

pub fn routine(home: &Path, f: RoutineFlags) -> Result<()> {
    let now = parse_now(f.now.as_deref())?;
    let (g, settings) = f.words.words_gen(home, f.offline, false, &f.out_dir);
    let (s, by) = if f.which == Routine::Weather {
        progress::stage(
            "collect",
            "the weather in the repos (CI, pull requests, commits)",
        );
        let wc = radio_writer::cfgfile::load_or_exit(home)?;
        let mut entries = wc.repos.clone();
        if entries.is_empty() {
            let cwd = std::env::current_dir()?;
            match gitlog::Repo::open(&cwd) {
                Ok(r) => entries.push(weather::entry_for_dir(&r.path)),
                Err(_) => progress::fail(
                    "not_found",
                    &format!(
                        "no repos for the weather: add [[writer.repos]] to {} (or run in a git repo); nothing written",
                        radio_writer::cfgfile::path(home).display()
                    ),
                    exit::NOT_FOUND,
                ),
            }
        }
        let hours = f
            .window_hours
            .unwrap_or(settings.weather_window_hours)
            .max(1);
        let from = now - Duration::hours(hours as i64);
        let fx = f.weather_fixtures.map(weather::FixtureCi);
        let ci: Option<&dyn weather::CiSource> = match &fx {
            Some(f) => Some(f),
            None if weather::gh_available() => Some(&weather::GhCi),
            None => None,
        };
        let ws = weather::gather(&entries, ci, from, now);
        progress::check_cancel();
        eprintln!("the weather in the repos, last {hours} h:");
        for w in &ws {
            eprintln!("  {:<18} {}", w.name, w.facts());
            for n in &w.notes {
                eprintln!("  {:<18}   ({n})", "");
            }
        }
        weather::script(&g, &ws, hours, from, now)
    } else {
        progress::stage(
            "collect",
            &format!("routine {}: the clock", f.which.as_str()),
        );
        routine::routine(&g, f.which, now)
    };
    let m = news::write_fresh(&f.out_dir, home, s, by.origin, by.fallback)?;
    report(&[m], serde_json::json!({}));
    Ok(())
}
