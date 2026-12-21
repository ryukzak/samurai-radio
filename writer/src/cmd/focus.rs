//! `focus`: where breaking news comes from ([`radio_writer::focus`]): show it, pin a repo,
//! or go back to auto.

use super::parse_now;
use anyhow::{Result, bail};
use chrono::{DateTime, Duration, Utc};
use clap::Args;
use radio_writer::focus;
use std::path::{Path, PathBuf};

#[derive(Args)]
pub struct FocusFlags {
    /// Pin the [[writer.repos]] entry holding this folder (a clone or a worktree of it).
    path: Option<PathBuf>,
    /// Drop the pin: back to auto (the clone with the newest local git activity).
    #[arg(long, conflicts_with = "path")]
    clear: bool,
    /// With a path: the pin ends after this long (30m, 2h, 1d). Default: [writer.breaking]
    /// pin_hours (0 = never).
    #[arg(long = "for", value_name = "DURATION", requires = "path")]
    for_: Option<String>,
    /// One JSON object on stdout.
    #[arg(long)]
    json: bool,
    /// The time to resolve at (RFC 3339; tests).
    #[arg(long, hide = true)]
    now: Option<String>,
}

/// `30m`, `2h`, `1d`.
pub fn parse_duration(s: &str) -> Result<Duration> {
    let s = s.trim();
    let (n, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len()));
    let n: i64 = match n.parse() {
        Ok(n) if n > 0 => n,
        _ => bail!("--for {s}: want a number and m, h or d (30m, 2h, 1d)"),
    };
    Ok(match unit {
        "m" | "min" => Duration::minutes(n),
        "h" | "" => Duration::hours(n),
        "d" => Duration::days(n),
        _ => bail!("--for {s}: want a number and m, h or d (30m, 2h, 1d)"),
    })
}

fn cfg(home: &Path) -> radio_writer::cfgfile::WriterConfig {
    match radio_writer::cfgfile::load(home) {
        Ok(l) => l.cfg,
        Err(e) => {
            eprintln!("config.toml: {e}");
            radio_writer::cfgfile::WriterConfig::defaults(&Default::default())
        }
    }
}

/// The focus now (the cwd's repo stands in when config.toml has no repos).
pub fn current(home: &Path, now: DateTime<Utc>) -> focus::Focus {
    let c = cfg(home);
    let cwd = std::env::current_dir().ok();
    focus::resolve_cfg(home, &c, cwd.as_deref(), None, now)
}

pub fn focus_cmd(home: &Path, f: FocusFlags) -> Result<()> {
    let now = parse_now(f.now.as_deref())?;
    let c = cfg(home);
    let mut said = None;
    if f.clear {
        said = Some(if focus::clear(home)? {
            "pin cleared: breaking news follows the repo you work in (auto)"
        } else {
            "no pin: breaking news already follows the repo you work in (auto)"
        });
    } else if let Some(p) = &f.path {
        let expires = match &f.for_ {
            Some(d) => Some(now + parse_duration(d)?),
            None if c.breaking.pin_hours > 0 => {
                Some(now + Duration::hours(c.breaking.pin_hours as i64))
            }
            None => None,
        };
        let cwd = std::env::current_dir().ok();
        let repos = focus::repos(&c, cwd.as_deref());
        if let Err(e) = focus::pin(home, &repos, p, expires, now) {
            if f.json {
                println!("{}", serde_json::json!({"error": format!("{e:#}")}));
            }
            return Err(e);
        }
        if c.breaking.mode != focus::Mode::Focus {
            eprintln!(
                "note: [writer.breaking] mode = \"{}\": the pin counts only in mode \"focus\"",
                c.breaking.mode.as_str()
            );
        }
    }
    let fo = current(home, now);
    if f.json {
        let mut v = fo.json();
        if let Some(s) = said {
            v["did"] = serde_json::json!(s);
        }
        println!("{v}");
    } else {
        if let Some(s) = said {
            println!("{s}");
        }
        println!("{}", fo.line());
        println!("  {}", fo.why());
    }
    Ok(())
}
