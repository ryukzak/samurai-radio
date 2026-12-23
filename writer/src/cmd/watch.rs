//! `watch`: the long-running git news worker (stops on SIGTERM / SIGINT).

use anyhow::{Context, Result};
use clap::Args;
use radio_writer::gitlog;
use radio_writer::watch::{self, WatchArgs};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

#[derive(Args)]
pub struct WatchFlags {
    /// Repo to watch (repeatable). The paths of config.toml [[writer.repos]] win when set.
    #[arg(long = "repo")]
    repos: Vec<PathBuf>,
    /// With no repo set (config.toml or --repo): watch the git repo of the current folder
    /// (never implicitly).
    #[arg(long)]
    cwd_repo: bool,
    /// Seconds between scans (default 60; the `interval_seconds` setting wins when set).
    #[arg(long)]
    interval: Option<u64>,
    /// Use the built-in templates, never a model (local or Claude).
    #[arg(long)]
    offline: bool,
    /// S2: do not fill the day's slots (by default the worker runs `plan` every minute).
    #[arg(long)]
    no_plan: bool,
}

pub fn watch(home: &Path, f: WatchFlags) -> Result<()> {
    let WatchFlags {
        repos,
        interval,
        offline,
        no_plan,
        cwd_repo,
    } = f;
    let stop = Arc::new(AtomicBool::new(false));
    for sig in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        signal_hook::flag::register(sig, stop.clone()).context("install signal handler")?;
    }
    let start_repo = if cwd_repo {
        std::env::current_dir()
            .ok()
            .and_then(|d| gitlog::Repo::open(&d).ok())
            .map(|r| r.path)
    } else {
        None
    };
    watch::run(
        WatchArgs {
            home: home.to_path_buf(),
            repos,
            interval,
            offline,
            start_repo,
            plan: !no_plan,
        },
        stop,
    )?;
    Ok(())
}
