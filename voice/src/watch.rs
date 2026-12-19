//! `radio-voice watch`: the long-running voice worker.
//!
//! Polls `$RADIO_HOME/scripts/` every couple of seconds and renders the highest-priority script
//! that has no segment and no aired file yet and has not expired. The model stays loaded between
//! renders; `config.toml` is checked every second (a change applies from the next render, a bad
//! edit is logged and shown in the worker status while the last good values stay). A failed script is logged and
//! skipped until its file changes.

use crate::cfgfile::{self, Watched};
use crate::render::{self, Engine};
use crate::script;
use crate::signals;
use crate::status::{Shared, State};
use anyhow::Result;
use chrono::{Local, Utc};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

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

pub fn run(home: &Path, opts: Opts) -> Result<()> {
    let segments = home.join("segments");
    std::fs::create_dir_all(&segments)?;
    std::fs::create_dir_all(home.join("scripts"))?;
    let status = Shared::new(home, segments_today(&segments));
    status.write();
    crate::log(&format!(
        "voice worker pid {} watching {}",
        std::process::id(),
        home.join("scripts").display()
    ));

    let beat = status.clone();
    let stop = status.clone();
    let seg_dir = segments.clone();
    signals::guard(
        HEARTBEAT,
        move || beat.update(|_| {}),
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

    let mut engine = match Engine::load(&opts.device) {
        Ok(e) => e,
        Err(e) => {
            status.update(|s| {
                s.state = State::Error;
                s.note = format!("model load failed: {e:#}");
            });
            return Err(e);
        }
    };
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

    let mut failed: HashMap<String, Option<SystemTime>> = HashMap::new();
    let mut reported: HashSet<String> = HashSet::new();
    loop {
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
        let c = cfg.lock().unwrap_or_else(|e| e.into_inner()).config.clone();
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
        let result = render::render_script(&mut engine, &next, &c, &segments);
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
    }
    status.update(|s| {
        s.state = State::Stopped;
        s.queue = 0;
        s.note = "queue empty, exited (--exit-when-idle)".into();
    });
    crate::log("queue empty, exiting");
    Ok(())
}
