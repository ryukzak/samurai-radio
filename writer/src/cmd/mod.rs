//! R5: the command handlers, one file per command group. main.rs only parses and dispatches.
//!
//! - [`words`]: the generating commands' shared flags, the one generator builder and the report.
//! - [`routine`]: `intro`, `routine` (weather included). [`retro`]: `retro`.
//! - [`git_news`]: `git-news` (window, `--since-commit`, `--from`). [`polish`]: `polish`.
//! - [`desk`]: the Writer desk (`sources`, `inbox`, `regenerate`, `kinds`, `measure`).
//! - [`info`]: `people`, `status`, `config`, `settings`, `show`. [`watch`]: `watch`.
//! - [`collectors`]: the T1 GitHub/blog commands (`setup`, `collect`, `preview`, `dump-fixtures`).
//! - [`llm`]: `eval`, `llm-serve`.
//! - [`focus`]: `focus` (where breaking news comes from: show, pin, clear).
//! - [`program`]: `program list|show|start|stop|rundown` (docs/rundown-design.md Part A).

use anyhow::{Context, Result};
use chrono::Utc;

pub mod collectors;
pub mod desk;
pub mod focus;
pub mod git_news;
pub mod info;
pub mod llm;
pub mod plan;
pub mod polish;
pub mod program;
pub mod retro;
pub mod routine;
pub mod watch;
pub mod words;

/// `--now`: RFC 3339, default the real time.
pub fn parse_now(s: Option<&str>) -> Result<chrono::DateTime<Utc>> {
    match s {
        None => Ok(Utc::now()),
        Some(t) => Ok(chrono::DateTime::parse_from_rfc3339(t)
            .with_context(|| format!("--now {t}: want RFC 3339, e.g. 2026-12-18T17:30:00Z"))?
            .with_timezone(&Utc)),
    }
}

/// A file's text ("-" = stdin).
pub fn read_text(p: &std::path::Path) -> Result<String> {
    if p.as_os_str() == "-" {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?;
        Ok(s)
    } else {
        std::fs::read_to_string(p).with_context(|| format!("read {}", p.display()))
    }
}
