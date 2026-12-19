//! `radio-writer calendar` (what is coming, for the studio and the desk inbox later) and
//! `radio-writer reminder` (write one reminder script now).

use super::plan::{self, Upcoming};
use super::poller::CalState;
use super::{Access, CalendarCfg, CalendarSource, NoCalendar};
use crate::news::{Gen, Origin, ts};
use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Local, Utc};
use serde_json::json;
use std::path::{Path, PathBuf};

/// Exit codes: 2 = no calendar matches / no such event, 3 = no permission or calendar off.
pub const EXIT_NOT_FOUND: i32 = 2;
pub const EXIT_NO_ACCESS: i32 = 3;

#[derive(clap::Args, Debug)]
pub struct CalendarArgs {
    /// Machine-readable output (for the studio's desk inbox).
    #[arg(long)]
    pub json: bool,
    /// Also list the events that get no reminder (all-day, free, declined, ...), with the reason.
    #[arg(long)]
    pub all: bool,
    /// List every calendar title (to pick the `match` text of [writer.calendar]); no events read.
    #[arg(long)]
    pub calendars: bool,
    /// Print the documented [writer.calendar] table (every key at its default) to paste into
    /// config.toml; reads no calendar.
    #[arg(long)]
    pub print_config: bool,
    /// Pretend it is this time (RFC 3339).
    #[arg(long)]
    pub now: Option<String>,
    /// Read this fake calendar JSON instead of macOS Calendar (tests, demo).
    #[arg(long, hide = true)]
    pub fake: Option<PathBuf>,
}

/// config.toml has its own `[writer.calendar]` table (else the defaults apply).
fn has_table(home: &Path) -> bool {
    std::fs::read_to_string(crate::cfgfile::path(home))
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
        .is_some_and(|t| t.get("writer").and_then(|w| w.get("calendar")).is_some())
}

#[derive(clap::Args, Debug)]
#[command(group(clap::ArgGroup::new("which").required(true).args(["uid", "next"])))]
pub struct ReminderArgs {
    /// The event's uid (from `radio-writer calendar --json`): its next occurrence.
    #[arg(long)]
    pub uid: Option<String>,
    /// The next upcoming meeting that gets a reminder.
    #[arg(long)]
    pub next: bool,
    /// Where to write (default $RADIO_HOME/scripts, where the voice picks it up).
    #[arg(long)]
    pub out_dir: Option<PathBuf>,
    /// Template words, never the Claude CLI.
    #[arg(long)]
    pub offline: bool,
    /// Write it again even if it is already in the spool (same id), or skipped.
    #[arg(long)]
    pub force: bool,
    /// Pretend it is this time (RFC 3339).
    #[arg(long)]
    pub now: Option<String>,
    /// Read this fake calendar JSON instead of macOS Calendar (tests, demo).
    #[arg(long, hide = true)]
    pub fake: Option<PathBuf>,
}

fn parse_now(s: Option<&str>) -> Result<DateTime<Utc>> {
    match s {
        None => Ok(Utc::now()),
        Some(t) => Ok(DateTime::parse_from_rfc3339(t)
            .with_context(|| format!("--now {t}: want RFC 3339"))?
            .with_timezone(&Utc)),
    }
}

fn source(fake: Option<&Path>) -> Box<dyn CalendarSource> {
    match fake {
        Some(p) => Box::new(super::fake::FakeSource::file(p.to_path_buf())),
        None => super::open_source(),
    }
}

fn hm(t: DateTime<Utc>) -> String {
    t.with_timezone(&Local).format("%H:%M").to_string()
}

fn day_hm(t: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let l = t.with_timezone(&Local);
    if l.date_naive() == now.with_timezone(&Local).date_naive() {
        l.format("%H:%M").to_string()
    } else {
        l.format("%a %H:%M").to_string()
    }
}

/// Where a reminder stands in the spool.
fn spool_state(home: &Path, id: &str) -> &'static str {
    if home.join("aired").join(format!("{id}.aired.json")).exists() {
        "aired"
    } else if home
        .join("segments")
        .join(format!("{id}.segment.json"))
        .exists()
    {
        "voiced"
    } else if crate::reminder::path(&home.join("scripts"), id).exists() {
        "written"
    } else {
        "upcoming"
    }
}

/// Fail with the one-line reason and the exit code (JSON mode: a JSON object on stdout too).
fn fail(json_out: bool, access: &Access, msg: &str, code: i32) -> ! {
    if json_out {
        println!(
            "{}",
            json!({"v": 1, "access": access.as_str(), "error": msg, "events": []})
        );
    }
    eprintln!("{msg}");
    std::process::exit(code);
}

/// Access or exit 3, asking once (the macOS prompt) when never asked.
fn access_or_exit(src: &dyn CalendarSource, json_out: bool) {
    let a = super::ensure_access(src);
    match &a {
        Access::Granted => {}
        Access::Unavailable(why) => fail(
            json_out,
            &a,
            &format!("calendar: unavailable ({why})"),
            EXIT_NO_ACCESS,
        ),
        _ => fail(json_out, &a, &super::no_permission_line(), EXIT_NO_ACCESS),
    }
}

/// Upcoming events and their plan, or exit.
fn read_plan(
    src: &dyn CalendarSource,
    cfg: &CalendarCfg,
    now: DateTime<Utc>,
    json_out: bool,
) -> (Vec<super::CalInfo>, Vec<Upcoming>) {
    let to = now + Duration::hours(cfg.lookahead_hours as i64);
    match super::read_events(src, &cfg.matches, now, to) {
        Ok((cals, ev)) => (cals, plan::plan(&ev, cfg, now)),
        Err(e) => {
            let code = if e.is::<NoCalendar>() {
                EXIT_NOT_FOUND
            } else {
                1
            };
            fail(
                json_out,
                &Access::Granted,
                &format!("calendar: {e:#}"),
                code,
            )
        }
    }
}

pub fn calendar_cmd(home: &Path, a: CalendarArgs) -> Result<()> {
    if a.print_config {
        print!("{}", super::config::section_text());
        return Ok(());
    }
    let cfg = crate::cfgfile::load_or_exit(home)?.calendar;
    let now = parse_now(a.now.as_deref())?;
    let src = source(a.fake.as_deref());
    if !cfg.enabled && !a.calendars {
        let msg = "calendar: off ([writer.calendar] enabled = false)";
        if a.json {
            println!(
                "{}",
                json!({"v": 1, "enabled": false, "access": src.access().as_str(), "events": []})
            );
        } else {
            println!("{msg}");
        }
        return Ok(());
    }
    access_or_exit(src.as_ref(), a.json);
    if a.calendars {
        let all = src.calendars()?;
        let m = super::matched(&all, &cfg.matches);
        if a.json {
            let v: Vec<_> = all
                .iter()
                .map(|c| json!({"title": c.title, "account": c.account, "matched": m.contains(c)}))
                .collect();
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({"v": 1, "calendars": v}))?
            );
        } else {
            println!(
                "{} calendars; [writer.calendar] match = {:?} reads the ones marked *:",
                all.len(),
                cfg.matches
            );
            for c in &all {
                let mark = if m.contains(c) { "*" } else { " " };
                println!("  {mark} {:<40} ({})", c.title, c.account);
            }
        }
        return Ok(());
    }
    let (cals, p) = read_plan(src.as_ref(), &cfg, now, a.json);
    let shown: Vec<&Upcoming> = p.iter().filter(|u| a.all || u.skip.is_none()).collect();
    if a.json {
        let events: Vec<_> = shown
            .iter()
            .map(|u| {
                let e = &u.event;
                json!({
                    "id": u.id,
                    "uid": e.uid,
                    "title": e.title,
                    "title_on_air": u.title_on_air,
                    "title_hidden": u.title_hidden,
                    "starts_at": ts(e.starts_at),
                    "ends_at": ts(e.ends_at),
                    "calendar": e.calendar,
                    "location": e.location,
                    "place": u.place.spoken(),
                    "will_remind_at": u.skip.is_none().then(|| ts(u.remind_at)),
                    "writes_at": u.skip.is_none().then(|| ts(u.write_at)),
                    "skip": u.skip.map(|s| s.as_str()),
                    "state": if u.skip.is_some() { "skipped" } else { spool_state(home, &u.id) },
                })
            })
            .collect();
        let out = json!({
            "v": 1,
            "now": ts(now),
            "enabled": true,
            "access": "granted",
            "calendars": cals.iter().map(|c| c.title.clone()).collect::<Vec<_>>(),
            "lead_minutes": cfg.lead_minutes,
            "lookahead_hours": cfg.lookahead_hours,
            "events": events,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    let names: Vec<&str> = cals.iter().map(|c| c.title.as_str()).collect();
    println!(
        "calendar: {} ({}), next {} h, reminders {} min before",
        names.join(", "),
        if names.len() == 1 {
            "1 calendar".to_string()
        } else {
            format!("{} calendars", names.len())
        },
        cfg.lookahead_hours,
        cfg.lead_minutes
    );
    if !has_table(home) {
        println!(
            "  (default settings: `radio-writer calendar --print-config >> {}` adds the documented [writer.calendar] table)",
            crate::cfgfile::path(home).display()
        );
    }
    if shown.is_empty() {
        println!("  no meetings ahead");
    }
    for u in shown {
        let e = &u.event;
        let when = if e.all_day {
            "all day".to_string()
        } else {
            format!("{}-{}", day_hm(e.starts_at, now), hm(e.ends_at))
        };
        let title = match (&u.title_on_air, u.title_hidden) {
            (Some(t), _) => t.clone(),
            (None, Some("read_titles_off")) => "(title not read)".into(),
            (None, Some("deny_word")) => "(title hidden: deny word)".into(),
            (None, _) => "(no title)".into(),
        };
        let tail = match u.skip {
            Some(s) => format!("no reminder: {}", s.as_str()),
            None => match spool_state(home, &u.id) {
                "upcoming" => format!(
                    "reminder at {}, written at {}",
                    hm(u.remind_at),
                    hm(u.write_at.max(now))
                ),
                st => format!("reminder at {}, {st}", hm(u.remind_at)),
            },
        };
        let place = u.place.spoken();
        let place = if place.is_empty() {
            String::new()
        } else {
            format!(" {place}")
        };
        println!("  {when:<16} {title}{place}  [{tail}]");
    }
    Ok(())
}

pub fn reminder_cmd(home: &Path, a: ReminderArgs) -> Result<()> {
    let wc = crate::cfgfile::load_or_exit(home)?;
    let cfg = wc.calendar.clone();
    let now = parse_now(a.now.as_deref())?;
    if !cfg.enabled {
        eprintln!("calendar: off ([writer.calendar] enabled = false); nothing written");
        std::process::exit(EXIT_NO_ACCESS);
    }
    let src = source(a.fake.as_deref());
    access_or_exit(src.as_ref(), false);
    let (_, p) = read_plan(src.as_ref(), &cfg, now, false);
    let pick = match &a.uid {
        Some(uid) => p
            .iter()
            .find(|u| &u.event.uid == uid && u.event.starts_at > now),
        None => p.iter().find(|u| u.skip.is_none()),
    };
    let Some(u) = pick else {
        eprintln!(
            "calendar: {} in the next {} h; nothing written",
            match &a.uid {
                Some(uid) => format!("no upcoming event with uid {uid:?}"),
                None => "no meeting that gets a reminder".into(),
            },
            cfg.lookahead_hours
        );
        std::process::exit(EXIT_NOT_FOUND);
    };
    if let Some(s) = u.skip
        && !a.force
    {
        eprintln!(
            "calendar: that event gets no reminder ({}); --force writes one anyway",
            s.as_str()
        );
        std::process::exit(EXIT_NOT_FOUND);
    }
    let spool = home.join("scripts");
    let out_dir = a.out_dir.clone().unwrap_or_else(|| spool.clone());
    let to_spool = std::fs::canonicalize(&out_dir).ok() == std::fs::canonicalize(&spool).ok()
        || out_dir == spool;
    let target = crate::reminder::path(&out_dir, &u.id);
    if !a.force && (target.exists() || (to_spool && crate::reminder::present(home, &u.id))) {
        eprintln!(
            "reminder {} is already {} (same meeting, same time): not written again (--force rewrites)",
            u.id,
            spool_state(home, &u.id)
        );
        println!("{}", target.display());
        return Ok(());
    }
    let s = wc.settings;
    let mut g = Gen::from_settings(&s, a.offline);
    g.recent = crate::watch::recent_aired(home, crate::watch::RECENT_AIRED);
    let (rs, b) = crate::reminder::script(&g, u, now, plan::system_local);
    let path = crate::reminder::write(&out_dir, &rs)?;
    if to_spool {
        let mut st = CalState::load(home);
        st.record(u, now);
        st.save(home, now)?;
        // S2: its one-off hard slot in the day file (the spool's reminders only).
        if let Err(e) = crate::slots::oneoff::reminder(
            home,
            &u.event.uid,
            u.event.starts_at,
            u.remind_at,
            &rs.id,
            &rs.title,
            now,
        ) {
            eprintln!("reminder slot: {e:#}");
        }
    }
    eprintln!(
        "reminder for {} at {} ({}): airs from {}, expires {} ({})",
        u.title_on_air.as_deref().unwrap_or("a meeting"),
        day_hm(u.event.starts_at, now),
        u.event.calendar,
        hm(u.remind_at),
        hm(u.event.starts_at),
        match b.origin {
            Origin::Template => "template words".to_string(),
            o => format!("words by {}", o.as_str()),
        }
    );
    println!("{}", path.display());
    Ok(())
}
