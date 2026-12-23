//! S2: `plan`: fill the day's slots due soon (docs/slots-design.md section 4).

use super::parse_now;
use anyhow::{Result, bail};
use chrono::{NaiveDate, NaiveTime};
use clap::Args;
use radio_writer::progress::exit;
use radio_writer::slots::plan::{self, Busy, Horizon, Opts};
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Args)]
pub struct PlanFlags {
    /// Fill slots due up to this local time today (earlier than now = tomorrow).
    #[arg(long, value_name = "HH:MM", conflicts_with = "ahead")]
    until: Option<String>,
    /// Fill slots due up to now + MIN minutes (default: [schedule] lead_minutes, 45).
    #[arg(long, value_name = "MIN")]
    ahead: Option<u32>,
    /// Only these slots, whatever their time (the TUI's "fill now"). Repeatable.
    #[arg(long = "slot", value_name = "ID")]
    slots: Vec<String>,
    /// With --slot: a new version even if the slot is voicing/ready (slot-<id>-rN, `replaces`
    /// the old script); works on a locked slot and keeps it locked.
    #[arg(long)]
    regenerate: bool,
    /// With --regenerate: keep the old script's words, change only the speaker and voice (cast:
    /// the studio swapped the speaker of a user-edited slot).
    #[arg(long, requires = "regenerate")]
    keep_text: bool,
    /// Plan another day's file (YYYY-MM-DD). Without --until/--ahead: the whole day.
    #[arg(long, value_name = "YYYY-MM-DD")]
    date: Option<String>,
    /// Read only: print what would happen per slot; write nothing.
    #[arg(long)]
    dry_run: bool,
    /// JSON lines on stdout while working ({"v":1,"event":"start|slot|done|error",..}); the
    /// human log goes to stderr.
    #[arg(long)]
    json_progress: bool,
    /// With --dry-run: the plan as one JSON document instead of a table.
    #[arg(long)]
    json: bool,
    /// Template words only (no model, no `gh`).
    #[arg(long)]
    no_llm: bool,
    /// Pretend it is this time (RFC 3339; tests and demos).
    #[arg(long, hide = true)]
    now: Option<String>,
    /// Use the inbox cache as it is, never refresh it (tests and demos).
    #[arg(long, hide = true)]
    no_refresh: bool,
    /// Weather CI from <dir>/<owner>__<name>.{runs,prs}.json instead of `gh` (tests).
    #[arg(long, hide = true)]
    weather_fixtures: Option<PathBuf>,
    /// When config.toml has no repos, read the git repo of the current folder (never
    /// implicitly: the player starts plan from wherever it was started).
    #[arg(long)]
    cwd_repo: bool,
}

fn json_line(v: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

/// The human line of an event (stderr).
fn human(v: &Value) -> Option<String> {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    match v["event"].as_str()? {
        "start" => Some(format!(
            "plan {}: {} slot(s) to look at, up to {}",
            s("date"),
            v["slots"],
            s("until")
        )),
        "slot" => {
            let mut l = format!("  {} -> {}", s("id"), s("state"));
            for k in ["reason", "wait", "headline", "script_id", "note"] {
                if let Some(x) = v[k].as_str() {
                    l.push_str(&format!(" | {k}: {x}"));
                }
            }
            Some(l)
        }
        "done" => Some(format!(
            "done: {} filled, {} skipped, {} waiting, {} unchanged, {} error(s)",
            v["filled"], v["skipped"], v["waiting"], v["unchanged"], v["errors"]
        )),
        _ => None,
    }
}

fn table(plan: &[Value]) -> String {
    let mut out = String::new();
    for r in plan {
        let s = |k: &str| r[k].as_str().unwrap_or("").to_string();
        let what = match s("action").as_str() {
            "fill" => format!(
                "fill: {}{}",
                s("headline"),
                r["source_ids"]
                    .as_array()
                    .filter(|a| !a.is_empty())
                    .map(|a| format!(
                        " [{}]",
                        a.iter()
                            .filter_map(|x| x.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ))
                    .unwrap_or_default()
            ),
            "skip" => format!(
                "skip: {}{}",
                s("reason"),
                r["note"]
                    .as_str()
                    .map(|n| format!(" ({n})"))
                    .unwrap_or_default()
            ),
            "wait" => format!("wait: {}", s("wait")),
            _ => format!(
                "unchanged ({}{})",
                s("state"),
                if r["locked"] == true { ", locked" } else { "" }
            ),
        };
        let kind = match r["routine"].as_str() {
            Some(x) => format!("{}·{x}", s("kind")),
            None => s("kind"),
        };
        out.push_str(&format!(
            "{} {:<20} {:<8} {what}\n",
            s("local"),
            kind,
            s("state")
        ));
    }
    out
}

pub fn plan_cmd(home: &Path, f: PlanFlags) -> Result<()> {
    let now = parse_now(f.now.as_deref())?;
    let mut o = Opts::new(now);
    if let Some(u) = &f.until {
        let t = NaiveTime::parse_from_str(u, "%H:%M")
            .map_err(|_| anyhow::anyhow!("--until {u}: want HH:MM"))?;
        o.horizon = Horizon::Until(t);
    } else if let Some(a) = f.ahead {
        o.horizon = Horizon::Ahead(a);
    }
    if f.regenerate && f.slots.is_empty() {
        usage(f.json_progress, "--regenerate needs --slot ID");
    }
    if f.json && !f.dry_run {
        usage(f.json_progress, "--json goes with --dry-run");
    }
    o.slots = f.slots;
    o.regenerate = f.regenerate;
    o.keep_text = f.keep_text;
    o.date = match &f.date {
        Some(d) => Some(
            NaiveDate::parse_from_str(d, "%Y-%m-%d")
                .map_err(|_| anyhow::anyhow!("--date {d}: want YYYY-MM-DD"))?,
        ),
        None => None,
    };
    o.dry_run = f.dry_run;
    o.no_llm = f.no_llm;
    o.refresh = !f.no_refresh;
    o.weather_fixtures = f.weather_fixtures;
    o.cwd_repo = if f.cwd_repo {
        std::env::current_dir()
            .ok()
            .and_then(|d| radio_writer::gitlog::Repo::open(&d).ok())
            .map(|r| r.path)
    } else {
        None
    };
    o.cancel = Some(radio_writer::progress::cancel_flag());
    let jp = f.json_progress;
    let quiet_doc = f.dry_run && f.json;
    let mut sink = |v: &Value| {
        if jp && !quiet_doc {
            json_line(v);
        }
        if let Some(l) = human(v) {
            eprintln!("{l}");
        }
    };
    match plan::run(home, &o, &mut sink) {
        Ok(sum) => {
            if f.dry_run {
                if f.json {
                    let doc = serde_json::json!({"v": 1, "dry_run": true, "now": radio_writer::slots::day::ts(now), "slots": sum.plan,
                        "filled": sum.filled, "skipped": sum.skipped, "waiting": sum.waiting, "unchanged": sum.unchanged});
                    println!("{}", serde_json::to_string_pretty(&doc)?);
                } else if !jp {
                    print!("{}", table(&sum.plan));
                }
            }
            Ok(())
        }
        Err(e) if e.is::<Busy>() => {
            if jp {
                json_line(
                    &serde_json::json!({"v": 1, "event": "error", "code": "busy", "message": e.to_string()}),
                );
            }
            eprintln!("{e}");
            std::process::exit(exit::NOT_FOUND)
        }
        Err(e) => {
            if jp {
                json_line(
                    &serde_json::json!({"v": 1, "event": "error", "code": "error", "message": format!("{e:#}")}),
                );
            }
            bail!(e)
        }
    }
}

fn usage(jp: bool, msg: &str) -> ! {
    if jp {
        json_line(&serde_json::json!({"v": 1, "event": "error", "code": "usage", "message": msg}));
    }
    eprintln!("error: {msg}");
    std::process::exit(exit::USAGE)
}
