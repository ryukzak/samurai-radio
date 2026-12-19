//! Programs (docs/rundown-design.md Part A): `radio-writer program list|show|start|stop|rundown`.

use super::parse_now;
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveTime, Utc};
use clap::{Args, Subcommand};
use radio_writer::slots::clock::Schedule;
use radio_writer::slots::day;
use radio_writer::slots::program::{self, Origin, Programs, Running};
use radio_writer::slots::rundown::{self, Ctx};
use radio_writer::slots::view;
use std::path::Path;

#[derive(Subcommand)]
pub enum ProgramCmd {
    /// The programs: the four presets and config.toml's [[program]] tables (a user program
    /// with a preset's name replaces it). --toml: all of them as commented [[program]] tables,
    /// ready to copy into config.toml.
    List {
        #[arg(long)]
        json: bool,
        #[arg(long, conflicts_with = "json")]
        toml: bool,
        #[arg(long, hide = true)]
        now: Option<String>,
    },
    /// One program: its settings and the rundown it would make if started now (or --at).
    /// --toml: the program as a commented [[program]] table (every key, what it means).
    Show {
        /// Name (case-insensitive) or preset id (focus-2h, half-day-4h, long-6h, workday).
        name: String,
        #[arg(long, value_name = "HH:MM")]
        at: Option<String>,
        #[arg(long)]
        toml: bool,
        #[arg(long, conflicts_with = "toml")]
        json: bool,
        #[arg(long, hide = true)]
        now: Option<String>,
    },
    /// Start a program now (or today at --at HH:MM): written into the day file(s) as the
    /// program on air (a program already on air is replaced), its rundown expanded, meetings
    /// from the calendar planned as silences. Prints the rundown.
    Start(StartFlags),
    /// Stop the program on air: its future jingles leave the rundown, future meeting silences
    /// are cancelled, the [schedule] clock comes back.
    Stop {
        #[arg(long, hide = true)]
        now: Option<String>,
    },
    /// The day's rundown as text (header, ribbon, dayparts, meeting brackets, held rows).
    Rundown {
        /// YYYY-MM-DD (default today).
        #[arg(long)]
        date: Option<String>,
        /// The day file as JSON instead.
        #[arg(long)]
        json: bool,
        #[arg(long, hide = true)]
        now: Option<String>,
    },
}

#[derive(Args)]
pub struct StartFlags {
    /// Name (case-insensitive) or preset id.
    name: String,
    /// Start today at this local time instead of now.
    #[arg(long, value_name = "HH:MM")]
    at: Option<String>,
    /// Print nothing but the started program's line.
    #[arg(long)]
    quiet: bool,
    /// Pretend it is this time (RFC 3339; tests and demos).
    #[arg(long, hide = true)]
    now: Option<String>,
}

fn at_time(s: &Option<String>) -> Result<Option<NaiveTime>> {
    s.as_deref()
        .map(|a| {
            NaiveTime::parse_from_str(a, "%H:%M")
                .map_err(|_| anyhow::anyhow!("--at {a}: want HH:MM"))
        })
        .transpose()
}

fn load(home: &Path) -> Result<(Programs, Schedule)> {
    Ok((Programs::load(home)?, Schedule::load(home)?))
}

pub fn program_cmd(home: &Path, c: ProgramCmd) -> Result<()> {
    match c {
        ProgramCmd::List { json, toml, now } => list(home, json, toml, parse_now(now.as_deref())?),
        ProgramCmd::Show {
            name,
            at,
            toml,
            json,
            now,
        } => show(
            home,
            &name,
            at_time(&at)?,
            toml,
            json,
            parse_now(now.as_deref())?,
        ),
        ProgramCmd::Start(f) => start(home, f),
        ProgramCmd::Stop { now } => stop(home, parse_now(now.as_deref())?),
        ProgramCmd::Rundown { date, json, now } => {
            let now = parse_now(now.as_deref())?;
            let date = match date {
                Some(d) => NaiveDate::parse_from_str(&d, "%Y-%m-%d")
                    .map_err(|_| anyhow::anyhow!("--date {d}: want YYYY-MM-DD"))?,
                None => now.with_timezone(&Local).date_naive(),
            };
            rundown_cmd(home, date, json, now)
        }
    }
}

fn on_air(home: &Path, now: DateTime<Utc>) -> Option<day::DayProgram> {
    let d = day::read(home, now.with_timezone(&Local).date_naive()).ok()??;
    d.program.filter(|p| p.on_air(now))
}

fn list(home: &Path, json: bool, toml: bool, now: DateTime<Utc>) -> Result<()> {
    let (ps, _) = load(home)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&ps.list)?);
        return Ok(());
    }
    if toml {
        for e in &ps.list {
            println!("{}", program::documented_toml(&e.program));
        }
        return Ok(());
    }
    let air = on_air(home, now);
    println!(
        "  {:<18} {:<13} {:<26} {:<8} {:<7} FROM",
        "NAME", "PRESET", "WHEN", "TALK", "AUTO"
    );
    for e in &ps.list {
        let p = &e.program;
        let mark = if air.as_ref().is_some_and(|a| a.name == p.name) {
            "▶"
        } else {
            ""
        };
        println!(
            "{:<2}{:<18} {:<13} {:<26} {:<8} {:<7} {}",
            mark,
            p.name,
            p.preset.as_deref().unwrap_or("-"),
            p.span_text(),
            format!("{} min/h", p.base.talk_cap_min_per_hour),
            if p.auto { "auto" } else { "" },
            match e.origin {
                Origin::Preset => "preset",
                Origin::Config => "config.toml",
            }
        );
    }
    if let Some(a) = air {
        println!(
            "\non air: {} (started {} by {})",
            a.name,
            local_hm(&a.started_at),
            a.started_by
        );
    }
    Ok(())
}

fn local_hm(ts: &str) -> String {
    day::parse(ts)
        .map(|t| t.with_timezone(&Local).format("%H:%M").to_string())
        .unwrap_or_else(|| ts.to_string())
}

fn show(
    home: &Path,
    name: &str,
    at: Option<NaiveTime>,
    toml: bool,
    json: bool,
    now: DateTime<Utc>,
) -> Result<()> {
    let (ps, sched) = load(home)?;
    let p = ps
        .find(name)
        .with_context(|| format!("no program {name:?} (see `radio-writer program list`)"))?;
    if toml {
        print!("{}", program::documented_toml(p));
        return Ok(());
    }
    if json {
        println!("{}", serde_json::to_string_pretty(p)?);
        return Ok(());
    }
    println!("{} · {}", p.name, p.span_text());
    // The rundown it would make (in memory, no calendar).
    let (s, e) = p.span_for_start(now, at, &Local)?;
    let r = Running::new(p, s, e, None, &Local);
    let date = s.with_timezone(&Local).date_naive();
    let mut d = sched.new_day(date, &Local);
    d.program = Some(r.day_program("user"));
    let ctx = Ctx {
        sched: &sched,
        programs: &ps,
        tz: &Local,
        now,
        events: None,
    };
    rundown::refresh(&mut d, &ctx);
    println!(
        "preview (started {}; meetings from the calendar are added when it starts):\n",
        s.with_timezone(&Local).format("%H:%M")
    );
    print!(
        "{}",
        view::render_cast(
            &d,
            Some(&r),
            now,
            &Local,
            Some(&radio_writer::cast::Station::load_or_default(home))
        )
    );
    Ok(())
}

fn start(home: &Path, f: StartFlags) -> Result<()> {
    let now = parse_now(f.now.as_deref())?;
    let (ps, sched) = load(home)?;
    let p = ps
        .find(&f.name)
        .with_context(|| format!("no program {:?} (see `radio-writer program list`)", f.name))?;
    let (s, e) = p.span_for_start(now, at_time(&f.at)?, &Local)?;
    let wd = s.with_timezone(&Local).weekday();
    if !p.runs_on(wd) {
        eprintln!(
            "note: {} runs on {}; started anyway ({} today)",
            p.name,
            p.days.join(", "),
            wd
        );
    }
    let r = Running::new(p, s, e, None, &Local);
    let cfg = radio_writer::slots::plan::read_cfg(home).calendar;
    let events = if p.meetings == "silence" {
        let ev = rundown::read_meetings(&cfg, s - chrono::Duration::hours(1), e);
        if ev.is_none() {
            eprintln!("note: the calendar could not be read; meetings are added when it can");
        }
        ev
    } else {
        None
    };
    let ctx = Ctx {
        sched: &sched,
        programs: &ps,
        tz: &Local,
        now,
        events: events.as_deref(),
    };
    let days = rundown::start_program(home, &r, "user", &ctx)?;
    println!(
        "started {} {}-{}{}",
        p.name,
        s.with_timezone(&Local).format("%H:%M"),
        e.with_timezone(&Local).format("%H:%M"),
        p.mode
            .as_ref()
            .map(|m| format!(" ({m})"))
            .unwrap_or_default()
    );
    if !f.quiet {
        for d in &days {
            println!();
            print!(
                "{}",
                view::render_cast(
                    d,
                    Some(&r),
                    now,
                    &Local,
                    Some(&radio_writer::cast::Station::load_or_default(home))
                )
            );
        }
    }
    Ok(())
}

fn stop(home: &Path, now: DateTime<Utc>) -> Result<()> {
    let (ps, sched) = load(home)?;
    let ctx = Ctx {
        sched: &sched,
        programs: &ps,
        tz: &Local,
        now,
        events: None,
    };
    match rundown::stop_program(home, &ctx)? {
        Some(n) => println!(
            "stopped {n} at {}",
            now.with_timezone(&Local).format("%H:%M")
        ),
        None => bail!("no program on air"),
    }
    Ok(())
}

fn rundown_cmd(home: &Path, date: NaiveDate, json: bool, now: DateTime<Utc>) -> Result<()> {
    let (ps, _) = load(home)?;
    let Some(d) = day::read(home, date)? else {
        bail!("no day file for {date} yet (radio-writer plan or program start makes it)");
    };
    if json {
        print!("{}", d.to_json());
        return Ok(());
    }
    let r = rundown::running_of(&d, &ps, &Local);
    print!(
        "{}",
        view::render_cast(
            &d,
            r.as_ref(),
            now,
            &Local,
            Some(&radio_writer::cast::Station::load_or_default(home))
        )
    );
    Ok(())
}
