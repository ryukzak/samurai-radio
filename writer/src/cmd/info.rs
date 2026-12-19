//! Read-only commands: `people`, `status`, `config`, `settings`, `show`.

use anyhow::{Context, Result};
use chrono::Utc;
use clap::Args;
use radio_writer::gitlog;
use radio_writer::progress::exit;
use std::path::{Path, PathBuf};

#[derive(Args)]
pub struct PeopleFlags {
    /// Repository to read (default: the current directory).
    #[arg(long, default_value = ".")]
    repo: PathBuf,
    /// Look back this far (7d, 24h, 2w or a date).
    #[arg(long, default_value = "7d")]
    since: String,
    /// Instead of --since: the merges and tags after this commit (as git-news --since-commit).
    #[arg(long)]
    since_commit: Option<String>,
    /// Never ask gh for pull request authors.
    #[arg(long)]
    offline: bool,
}

#[derive(Args)]
pub struct ShowFlags {
    files: Vec<PathBuf>,
    /// T3e: one line per script: id, title (the headline) and the first 60 characters of text.
    #[arg(long)]
    brief: bool,
}

/// T3d `people`: who the news would credit.
pub fn people(home: &Path, f: PeopleFlags) -> Result<()> {
    let PeopleFlags {
        repo,
        since,
        since_commit,
        offline,
    } = f;
    let s = radio_writer::settings::load(home);
    let namer = radio_writer::people::Namer::new(s.people.clone(), !offline);
    let now = Utc::now();
    let r = radio_writer::gitlog::Repo::open(&repo)?;
    let events = match since_commit {
        Some(c) => r.merges_since_commit(&c, now)?,
        None => r.events(radio_writer::gitlog::parse_since(&since, now)?, now)?,
    };
    for e in &events {
        let names = namer.names(e);
        println!(
            "{:<44} {}",
            radio_writer::speak::headline(e),
            if names.is_empty() {
                "(nobody to name)".to_string()
            } else {
                names.join(", ")
            }
        );
    }
    let crew = namer.crew(&events);
    println!("roundup crew: {}", radio_writer::people::crew_phrase(&crew));
    Ok(())
}

/// `status`: the watch worker's status line.
pub fn status(home: &Path) -> Result<()> {
    let p = radio_writer::status::status_path(home);
    let v: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&p).with_context(|| format!("read {}", p.display()))?,
    )?;
    let age = radio_writer::util::parse_ts(v.get("updated_at"))
        .map(|t| (Utc::now() - t).num_seconds())
        .unwrap_or(-1);
    let stale = if age > 90 { " STALE" } else { "" };
    println!(
        "{:<8} {} (updated {age} s ago{stale})",
        v["state"].as_str().unwrap_or("?"),
        v["message"].as_str().unwrap_or("")
    );
    Ok(())
}

/// `config`: config.toml as the writer reads it.
pub fn config(home: &Path) -> Result<()> {
    let p = radio_writer::cfgfile::path(home);
    match radio_writer::cfgfile::load(home) {
        Ok(l) => {
            if let Some(m) = &l.migrated {
                println!("{m}");
            }
            println!("{}: ok", p.display());
            for w in &l.warnings {
                println!("  warning: {w}");
            }
            let c = &l.cfg;
            println!("repos ({}):", c.repos.len());
            for r in &c.repos {
                println!(
                    "  {:<28} {}",
                    r.github
                        .clone()
                        .unwrap_or_else(|| format!("({})", r.name())),
                    r.gives()
                );
                for raw in &r.paths {
                    println!("    paths: {raw}");
                }
                for lp in r.local_paths() {
                    let git = gitlog::Repo::open(&lp).is_ok();
                    let origin = radio_writer::cfgfile::origin_of(&lp)
                        .map(|o| format!(", origin {o}"))
                        .unwrap_or_default();
                    println!(
                        "      {} {}{origin}",
                        if git { "git" } else { "NOT A GIT REPO" },
                        radio_writer::cfgfile::tilde(&lp)
                    );
                }
            }
            let gh = c.collectors();
            println!(
                "sources: orgs [{}], blog {}",
                gh.github.orgs.join(", "),
                if gh.blog.enabled { "on" } else { "off" }
            );
            let k = &c.calendar;
            println!(
                "calendar reminders {}: calendars matching {:?}, {} min before, next {} h, titles {}",
                if k.enabled { "on" } else { "off" },
                k.matches,
                k.lead_minutes,
                k.lookahead_hours,
                if k.read_titles { "read" } else { "not read" }
            );
            println!(
                "weather window {} h, languages {}",
                c.settings.weather_window_hours,
                radio_writer::lang::codes(&c.settings.languages)
            );
        }
        Err(e) => {
            println!("{e}");
            std::process::exit(exit::ERROR);
        }
    }
    Ok(())
}

/// `settings --schema`: the settings v1 descriptor.
pub fn settings(schema: bool) -> Result<()> {
    if !schema {
        anyhow::bail!("use: radio-writer settings --schema");
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&radio_writer::settings::descriptor())?
    );
    Ok(())
}

/// `show`: the spoken text of script files.
pub fn show(f: ShowFlags) -> Result<()> {
    let ShowFlags { files, brief } = f;
    for f in files {
        let v: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(&f).with_context(|| format!("read {}", f.display()))?,
        )?;
        if brief {
            let text = radio_writer::util::one_line(v["text"].as_str().unwrap_or(""));
            println!(
                "{}\n    title: {}\n    text:  {}",
                v["id"].as_str().unwrap_or("?"),
                v["title"].as_str().unwrap_or("(none)"),
                text.chars().take(60).collect::<String>()
            );
            continue;
        }
        let title = v["title"]
            .as_str()
            .map(|t| format!("title: {t}\n"))
            .unwrap_or_default();
        println!(
            "--- {} ({}, ~{} s) ---\n{title}{}\n",
            v["id"].as_str().unwrap_or("?"),
            v["kind"].as_str().unwrap_or("?"),
            v["target_seconds"],
            v["text"].as_str().unwrap_or("")
        );
    }
    Ok(())
}
