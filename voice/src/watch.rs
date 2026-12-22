//! `radio-voice watch`: the long-running voice worker.
//!
//! Polls `$RADIO_HOME/scripts/` every couple of seconds and renders the highest-priority script
//! that has no segment and no aired file yet and has not expired. The model is loaded for the
//! first script and stays loaded between renders until the memory policy (`[voice]
//! model_release`, see `memory`) lets it go: after an idle time, or when a render leaves the
//! process footprint over the limit; the next script loads it again. If dropping the model does
//! not give the memory back, the worker re-executes itself in place (same pid, same arguments)
//! with its state carried in `$RADIO_VOICE_CARRY`. `config.toml` is checked every second (a change applies from the next render, a bad
//! edit is logged and shown in the worker status while the last good values stay). A failed script is logged and
//! skipped until its file changes.

use crate::cfgfile::{self, Watched};
use crate::memory::{self, Slot, Why};
use crate::render::{self, Engine};
use crate::script;
use crate::signals;
use crate::status::{Shared, State};
use anyhow::Result;
use chrono::{Local, Utc};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub struct Opts {
    pub exit_when_idle: bool,
    pub poll: Duration,
    pub device: String,
}

/// Heartbeat period; the contract asks for at least every 30 s.
const HEARTBEAT: Duration = Duration::from_secs(10);

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// Segments written today (local time), so the counter survives a restart.
fn segments_today(dir: &Path) -> u32 {
    let today = Local::now().date_naive();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    rd.filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".segment.json"))
        .filter_map(|e| mtime(&e.path()))
        .filter(|t| chrono::DateTime::<Local>::from(*t).date_naive() == today)
        .count() as u32
}

/// Env var that carries the worker's state across an in-place re-exec.
const CARRY: &str = "RADIO_VOICE_CARRY";

/// Above this footprint after the model is dropped, the memory was not given back: re-exec.
const RESIDUE_LIMIT: u64 = 1024 * 1024 * 1024;

/// What survives an in-place re-exec: failed scripts (skipped until their file changes), the
/// failure counter and the reported skips.
#[derive(Debug, Default, PartialEq)]
struct Carry {
    failed: HashMap<String, Option<SystemTime>>,
    failed_today: u32,
    reported: HashSet<String>,
}

impl Carry {
    fn to_json(&self) -> String {
        let failed: Vec<serde_json::Value> = self
            .failed
            .iter()
            .map(|(id, t)| {
                let t = t
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| serde_json::json!([d.as_secs(), d.subsec_nanos()]));
                serde_json::json!({ "id": id, "mtime": t })
            })
            .collect();
        serde_json::json!({
            "failed": failed,
            "failed_today": self.failed_today,
            "reported": self.reported.iter().collect::<Vec<_>>(),
        })
        .to_string()
    }

    fn parse(text: &str) -> Option<Carry> {
        let v: serde_json::Value = serde_json::from_str(text).ok()?;
        let mut c = Carry {
            failed_today: v["failed_today"].as_u64().unwrap_or(0) as u32,
            ..Carry::default()
        };
        for f in v["failed"].as_array()? {
            let id = f["id"].as_str()?.to_string();
            let t = f["mtime"].as_array().and_then(|a| {
                Some(UNIX_EPOCH + Duration::new(a.first()?.as_u64()?, a.get(1)?.as_u64()? as u32))
            });
            c.failed.insert(id, t);
        }
        if let Some(r) = v["reported"].as_array() {
            c.reported = r
                .iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect();
        }
        Some(c)
    }
}

/// Drop the model and say what it gave back. Returns whether the memory stayed held (then the
/// caller re-executes the worker).
fn release(slot: &mut Slot<Engine>, why: Why, status: &Shared) -> bool {
    let before = memory::footprint_bytes();
    if !slot.unload() {
        return false;
    }
    // The Metal buffers go back when their last reference drops; give the driver a moment.
    std::thread::sleep(Duration::from_millis(300));
    let after = memory::footprint_bytes();
    let show = |b: Option<u64>| b.map_or("?".to_string(), memory::gb);
    let reason = match why {
        Why::Idle(d) => format!("after {} s idle", d.as_secs()),
        Why::OverLimit { footprint, limit } => format!(
            "at once: {} is over the {} limit",
            memory::gb(footprint),
            memory::gb(limit)
        ),
    };
    let held = after.is_some_and(|a| a > RESIDUE_LIMIT);
    crate::log(&format!(
        "model unloaded {reason} (footprint {} -> {}){}",
        show(before),
        show(after),
        if held {
            "; the memory is still held, restarting the worker in place to free it"
        } else {
            ""
        }
    ));
    status.update(|s| {
        s.model_loaded = false;
        s.footprint = after;
    });
    held
}

/// Replace this process with a fresh copy of itself (same pid, same arguments), carrying
/// `carry`. Returns only if the exec failed.
fn reexec(carry: &Carry) {
    use std::os::unix::process::CommandExt;
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            crate::log(&format!("restart in place failed: {e}; going on"));
            return;
        }
    };
    let err = std::process::Command::new(&exe)
        .args(std::env::args_os().skip(1))
        .env(CARRY, carry.to_json())
        .exec();
    crate::log(&format!(
        "restart in place ({}) failed: {err}; going on",
        exe.display()
    ));
}

pub fn run(home: &Path, opts: Opts) -> Result<()> {
    let segments = home.join("segments");
    std::fs::create_dir_all(&segments)?;
    std::fs::create_dir_all(home.join("scripts"))?;
    let carried = std::env::var(CARRY).ok().and_then(|t| Carry::parse(&t));
    let status = Shared::new(home, segments_today(&segments));
    status.update(|s| {
        s.footprint = memory::footprint_bytes();
        if let Some(c) = &carried {
            s.failed_today = c.failed_today;
        }
    });
    crate::log(&format!(
        "voice worker pid {} watching {}{}",
        std::process::id(),
        home.join("scripts").display(),
        if carried.is_some() {
            " (restarted in place to free the model's memory)"
        } else {
            ""
        }
    ));

    let models = crate::tts::default_models_dir();
    if !crate::tts::models_present(&models) {
        let msg = format!(
            "model not found in {} (run `make models-base`)",
            models.display()
        );
        status.update(|s| {
            s.state = State::Error;
            s.note = format!("model load failed: {msg}");
        });
        anyhow::bail!(msg);
    }

    let beat = status.clone();
    let stop = status.clone();
    let seg_dir = segments.clone();
    signals::guard(
        HEARTBEAT,
        move || beat.update(|s| s.footprint = memory::footprint_bytes()),
        move |sig| {
            let cur = stop
                .inner
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .current
                .clone();
            if let Some((id, _)) = &cur {
                render::remove_tmp(&seg_dir, id);
            }
            stop.update(|s| {
                s.state = State::Stopped;
                s.current = None;
                s.note = format!("stopped by signal {sig}");
            });
            crate::log(&format!(
                "signal {sig}: stopped{}",
                cur.map(|(id, _)| format!(" (abandoned {id})"))
                    .unwrap_or_default()
            ));
        },
        |_| 0,
    );

    let mut slot: Slot<Engine> = Slot::default();
    let ram = memory::ram_gb_or_default();
    let cfg = Arc::new(Mutex::new(Watched::open(home)));
    {
        let w = cfg.lock().unwrap_or_else(|e| e.into_inner());
        crate::log(&format!("config ({}): {:?}", w.path().display(), w.config));
        let note = w.note.clone();
        status.update(|s| s.config_note = note);
    }
    let st = status.clone();
    cfgfile::spawn_refresher(cfg.clone(), cfgfile::RELOAD_EVERY, move |w| {
        let note = w.note.clone();
        st.update(|s| s.config_note = note);
    });

    let Carry {
        mut failed,
        mut reported,
        ..
    } = carried.unwrap_or_default();
    let mut policy: Option<memory::Policy> = None;
    loop {
        let c = cfg.lock().unwrap_or_else(|e| e.into_inner()).config.clone();
        let p = c.memory_policy(ram);
        if policy != Some(p) {
            crate::log(&format!("memory: {}", p.describe()));
            policy = Some(p);
        }
        let carry = |failed: &HashMap<String, Option<SystemTime>>,
                     reported: &HashSet<String>,
                     status: &Shared| Carry {
            failed: failed.clone(),
            failed_today: status
                .inner
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .failed_today,
            reported: reported.clone(),
        };
        let plan = script::plan(home, Utc::now());
        for (path, err) in &plan.invalid {
            let key = format!("invalid:{}:{:?}", path.display(), mtime(path));
            if reported.insert(key) {
                crate::log(&format!("skip invalid script: {err}"));
            }
        }
        for id in &plan.expired {
            if reported.insert(format!("expired:{id}")) {
                crate::log(&format!("skip {id}: expired, never rendered"));
            }
        }
        let queue: Vec<(PathBuf, script::Script)> = plan
            .queue
            .into_iter()
            .filter(|(p, s)| !matches!(failed.get(&s.id), Some(t) if *t == mtime(p)))
            .collect();
        let Some((path, next)) = queue.first().cloned() else {
            if opts.exit_when_idle {
                break;
            }
            if let Some(why) = slot.idle_check(&p, Instant::now())
                && release(&mut slot, why, &status)
            {
                reexec(&carry(&failed, &reported, &status));
            }
            status.update(|s| {
                s.state = State::Idle;
                s.queue = 0;
            });
            std::thread::sleep(opts.poll);
            continue;
        };
        let waiting = queue.len() - 1;
        status.update(|s| {
            s.state = State::Working;
            s.queue = waiting;
            s.current = Some((next.id.clone(), Instant::now()));
        });
        let engine = match slot.get_or_load(|| Engine::load(&opts.device)) {
            Ok((e, _)) => e,
            Err(e) => {
                status.update(|s| {
                    s.state = State::Error;
                    s.current = None;
                    s.note = format!("model load failed: {e:#}");
                });
                return Err(e);
            }
        };
        status.update(|s| {
            s.model_loaded = true;
            s.footprint = memory::footprint_bytes();
        });
        crate::log(&format!(
            "render {} (kind {}, sting {}, priority {}, voice {}, {} queued after it)",
            next.id,
            next.kind.as_str(),
            if c.stings {
                c.sting_for(next.kind).as_str()
            } else {
                "off"
            },
            next.priority,
            match (&next.lines, &next.speaker) {
                (Some(l), _) => format!("duet of {} lines", l.len()),
                (None, Some(sp)) => format!("of speaker {sp}"),
                (None, None) => c.voice.clone(),
            },
            waiting
        ));
        let t = Instant::now();
        let result = render::render_script(engine, &next, &c, &segments);
        let wall = t.elapsed().as_secs_f64();
        match result {
            Ok(render::Rendered {
                segment: seg,
                notes,
            }) => {
                crate::log(&format!(
                    "wrote {} ({:.1} s audio, {} LUFS, effect {}) in {wall:.1} s{}",
                    script::segment_path(&segments, &seg.id).display(),
                    seg.duration_seconds,
                    seg.loudness_lufs,
                    seg.effect.as_deref().unwrap_or("none (baked)"),
                    if notes.is_empty() {
                        String::new()
                    } else {
                        format!("; note: {}", notes.join("; "))
                    }
                ));
                failed.remove(&next.id);
                status.update(|s| {
                    s.rendered_today += 1;
                    s.last_render_s = Some(wall);
                    s.current = None;
                    s.state = State::Idle;
                });
            }
            Err(e) => {
                crate::log(&format!(
                    "FAILED {}: {e:#} (skipped until the script changes)",
                    next.id
                ));
                render::remove_tmp(&segments, &next.id);
                failed.insert(next.id.clone(), mtime(&path));
                status.update(|s| {
                    s.failed_today += 1;
                    s.current = None;
                    s.state = State::Idle;
                });
            }
        }
        let fp = memory::footprint_bytes();
        status.update(|s| s.footprint = fp);
        if let Some(why) = slot.guard_check(&p, fp)
            && release(&mut slot, why, &status)
        {
            reexec(&carry(&failed, &reported, &status));
        }
    }
    status.update(|s| {
        s.state = State::Stopped;
        s.queue = 0;
        s.note = "queue empty, exited (--exit-when-idle)".into();
    });
    crate::log("queue empty, exiting");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carry_round_trips() {
        let mut c = Carry {
            failed_today: 3,
            ..Carry::default()
        };
        c.failed.insert(
            "fx-001".into(),
            Some(UNIX_EPOCH + Duration::new(1_766_000_000, 123_456_789)),
        );
        c.failed.insert("fx-002".into(), None);
        c.reported.insert("expired:fx-003".into());
        assert_eq!(Carry::parse(&c.to_json()), Some(c));
        assert_eq!(Carry::parse("not json"), None);
        assert_eq!(Carry::parse("{}"), None);
    }
}
