//! A stand-in for `radio-writer plan` (writer milestone S2), for the
//! player's slot demo and tests only: no LLM, no inbox. It fills slots the
//! way docs/slots-design.md section 4 says, with template words:
//!
//!   plan [--slot ID]... [--regenerate] [--ahead MIN] [--json-progress]
//!
//! With `--slot`: those slots. Without: every empty slot due from now
//! (inside its window) up to now + MIN (default 45). Each goes planned ->
//! writing -> voicing (a locked read-modify-write of the day file each
//! time), with `scripts/slot-<id>.script.json` (`-r2`, `-r3` on
//! regenerate). A slot the user skipped or locked meanwhile keeps its
//! state and the script is deleted. `FAKE_PLAN_NOTHING_NEW=1` skips news
//! slots (`nothing_new`). `FAKE_PLAN_SLEEP` (seconds, default 0.5)
//! pretends to write.
//!
//! Any other command goes to demo/fake-bin/radio-writer.

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Local, TimeDelta, Utc};
use radio_player::slots::{ClockConfig, Desk, Reason, Slot, SlotState, utc_secs};
use serde_json::json;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("show") {
        show();
        return;
    }
    if args.first().map(String::as_str) != Some("plan") {
        let fallback = Path::new(env!("CARGO_MANIFEST_DIR")).join("demo/fake-bin/radio-writer");
        let status = std::process::Command::new(fallback).args(&args).status();
        std::process::exit(status.ok().and_then(|s| s.code()).unwrap_or(1));
    }
    let mut ids = vec![];
    let mut regenerate = false;
    let mut ahead = None;
    let mut progress = false;
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--slot" => ids.extend(it.next().cloned()),
            "--regenerate" => regenerate = true,
            "--ahead" => ahead = it.next().and_then(|m| m.parse::<i64>().ok()),
            "--json-progress" => progress = true,
            _ => {}
        }
    }
    let home = radio_player::home::radio_home();
    let config = ClockConfig::load(&radio_player::config::path());
    let lead = ahead.unwrap_or(i64::from(config.lead_minutes));
    let mut desk = Desk::new(home.join("state"), config);
    let now = Utc::now();
    desk.refresh(now);
    let say = |v: serde_json::Value| {
        if progress {
            println!("{v}");
        }
    };
    let todo: Vec<Slot> = desk
        .slots()
        .iter()
        .filter(|s| {
            if !ids.is_empty() {
                return ids.contains(&s.id);
            }
            s.state == SlotState::Empty
                && !s.locked
                && s.at + s.window() >= now
                && s.at <= now + TimeDelta::minutes(lead)
        })
        .cloned()
        .collect();
    say(
        json!({"v": 1, "event": "start", "date": desk.day.as_ref().map(|d| d.date.clone()), "until": utc_secs::text(&(now + TimeDelta::minutes(lead))), "slots": todo.len()}),
    );
    let (mut filled, mut skipped) = (0, 0);
    let pause = std::env::var("FAKE_PLAN_SLEEP")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.5);
    for s in todo {
        if s.kind == "news" && std::env::var_os("FAKE_PLAN_NOTHING_NEW").is_some() && !regenerate {
            desk.edit(|d| {
                let Some(x) = d.get_mut(&s.id) else {
                    return false;
                };
                x.state = SlotState::Skipped;
                x.reason = Some(Reason::NothingNew);
                x.updated_at = Some(Utc::now());
                true
            });
            say(
                json!({"v": 1, "event": "slot", "id": s.id, "state": "skipped", "reason": "nothing_new"}),
            );
            skipped += 1;
            continue;
        }
        let headline = headline_of(&s);
        if !regenerate {
            for state in [SlotState::Planned, SlotState::Writing] {
                desk.edit(|d| {
                    let Some(x) = d.get_mut(&s.id) else {
                        return false;
                    };
                    if x.locked && x.state != SlotState::Empty {
                        return false;
                    }
                    x.state = state;
                    x.headline = Some(headline.clone());
                    x.updated_at = Some(Utc::now());
                    true
                });
                say(
                    json!({"v": 1, "event": "slot", "id": s.id, "state": state, "headline": headline}),
                );
            }
        }
        std::thread::sleep(Duration::from_secs_f64(pause));
        let script_id = next_script_id(&home.join("scripts"), &s.id, regenerate);
        let path = write_script(
            &home.join("scripts"),
            &script_id,
            &s,
            now,
            regenerate.then(|| s.script_id.clone()).flatten(),
        );
        let mut kept = false;
        desk.edit(|d| {
            let Some(x) = d.get_mut(&s.id) else {
                return false;
            };
            if !regenerate
                && (x.state != SlotState::Writing || (x.locked && s.state != SlotState::Empty))
            {
                return false;
            }
            x.state = SlotState::Voicing;
            x.script_id = Some(script_id.clone());
            x.segment_id = None;
            x.reason = None;
            x.headline = Some(headline.clone());
            x.updated_at = Some(Utc::now());
            kept = true;
            true
        });
        if kept {
            say(
                json!({"v": 1, "event": "slot", "id": s.id, "state": "voicing", "script_id": script_id}),
            );
            filled += 1;
        } else {
            let _ = std::fs::remove_file(&path);
            say(
                json!({"v": 1, "event": "slot", "id": s.id, "state": "unchanged", "note": "changed by the user while writing"}),
            );
        }
    }
    say(json!({"v": 1, "event": "done", "filled": filled, "skipped": skipped, "errors": 0}));
    eprintln!("fake plan: filled {filled}, skipped {skipped}");
}

/// `show`: today's slots that are not missed, one line each (the demo's
/// view of the day file).
fn show() {
    let home = radio_player::home::radio_home();
    let mut desk = Desk::new(
        home.join("state"),
        ClockConfig::load(&radio_player::config::path()),
    );
    desk.refresh(Utc::now());
    let missed = desk
        .slots()
        .iter()
        .filter(|s| s.state == SlotState::Missed)
        .count();
    println!(
        "  {} (rev {}): {} slots, {missed} missed (not shown)",
        desk.path.display(),
        desk.day.as_ref().map_or(0, |d| d.rev),
        desk.slots().len()
    );
    if let Some(p) = desk.day.as_ref().and_then(|d| d.program.as_ref()) {
        let hm = |t: chrono::DateTime<Utc>| t.with_timezone(&Local).format("%H:%M").to_string();
        println!(
            "  program {} {}-{}{} ({:?})",
            p.name,
            hm(p.started_at),
            hm(p.ends_at),
            p.stopped_at
                .map(|s| format!(", stopped {}", hm(s)))
                .unwrap_or_default(),
            p.started_by
        );
    }
    for b in desk.day.iter().flat_map(|d| d.blocks.iter()) {
        let hm = |t: chrono::DateTime<Utc>| t.with_timezone(&Local).format("%H:%M").to_string();
        println!(
            "  block {}-{} {:?} {} · {:?} · {}{}",
            hm(b.starts_at),
            hm(b.ends_at),
            b.kind,
            b.name(),
            b.action,
            b.state.word(),
            if b.locked { " · locked" } else { "" }
        );
    }
    let soon = Utc::now() + TimeDelta::minutes(30);
    let later = desk
        .slots()
        .iter()
        .filter(|s| s.state != SlotState::Missed && s.at > soon)
        .count();
    for s in desk
        .slots()
        .iter()
        .filter(|s| s.state != SlotState::Missed && s.at <= soon)
    {
        println!(
            "  {} {} {:<20} {:<8} {}{}",
            s.at.with_timezone(&Local).format("%H:%M"),
            s.state.glyph(),
            s.badge(),
            s.origin.word(),
            s.summary(),
            s.aired_at
                .map(|a| format!("  (aired {})", a.with_timezone(&Local).format("%H:%M:%S")))
                .unwrap_or_default()
        );
    }
    println!("  ... and {later} later today");
}

fn headline_of(s: &Slot) -> String {
    if let Some(b) = &s.brief {
        return radio_player::slots::cut(b, 60);
    }
    let at = s.at.with_timezone(&Local).format("%H:%M");
    match (s.kind.as_str(), s.routine.as_deref()) {
        ("routine", Some("time_check")) => format!("It is {at}, Samurai Radio"),
        ("routine", Some("weather")) => "repo weather: all green on master".into(),
        ("retro", _) => "a look back at today".into(),
        _ => format!("news for {at}: two merges, one release"),
    }
}

/// `slot-<id>`, then `-r2`, `-r3` when regenerating.
fn next_script_id(dir: &Path, slot: &str, regenerate: bool) -> String {
    let base = format!("slot-{slot}");
    if !regenerate {
        return base;
    }
    (2..)
        .map(|n| format!("{base}-r{n}"))
        .find(|id| !dir.join(format!("{id}.script.json")).exists())
        .unwrap()
}

fn write_script(
    dir: &Path,
    id: &str,
    s: &Slot,
    now: DateTime<Utc>,
    replaces: Option<String>,
) -> PathBuf {
    let at = s.at.with_timezone(&Local).format("%H:%M").to_string();
    let text = match (s.kind.as_str(), s.routine.as_deref()) {
        ("routine", Some("time_check")) => format!("Good afternoon! It is {at} on Samurai Radio, the station that never sleeps... until six."),
        ("routine", Some("weather")) => "And now the weather on the repos: clear skies over master, all builds green, a light breeze of pull requests.".to_string(),
        ("retro", _) => "And now, a look back at today on Samurai Radio! A fine day's work, folks. Good night!".to_string(),
        _ => match &s.brief {
            Some(b) => format!("A word from the team: {b}"),
            None => format!("The news at {at}: two merges landed on master, and the codegen release is out. Back to the music!"),
        },
    };
    let mut v = json!({
        "v": 1,
        "id": id,
        "kind": s.kind,
        "priority": 50,
        "created_at": utc_secs::text(&now),
        "expires_at": utc_secs::text(&(now + TimeDelta::days(1))),
        "target_seconds": 12,
        "text": text,
        "sources": [{"type": "station", "title": format!("slot {}", s.id)}],
        "air_hint": {"mode": "at", "at": utc_secs::text(&s.at)},
    });
    if let Some(r) = &s.routine {
        v["routine"] = json!(r);
    }
    if s.kind == "retro" {
        v["covers"] = json!({"from": utc_secs::text(&(now - TimeDelta::hours(9))), "to": utc_secs::text(&now), "label": "today"});
    }
    if let Some(r) = replaces {
        v["replaces"] = json!(r);
    }
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(format!("{id}.script.json"));
    let tmp = dir.join(format!("{id}.script.json.tmp"));
    std::fs::write(&tmp, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    std::fs::rename(&tmp, &path).unwrap();
    path
}
