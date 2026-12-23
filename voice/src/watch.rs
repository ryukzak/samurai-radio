//! `radio-voice watch`: the long-running voice worker.
//!
//! Polls `$RADIO_HOME/scripts/` every couple of seconds and renders the highest-priority script
//! that has no segment and no aired file yet and has not expired. The model is loaded for the
//! first script and stays loaded between renders until the memory policy (`[voice]
//! model_release`, see `memory`) lets it go: after an idle time, or when a render leaves the
//! process footprint over the limit; the next script loads it again. If dropping the model does
//! not give the memory back, the worker re-executes itself in place (same pid, same arguments)
//! with its state carried in `$RADIO_VOICE_CARRY`. `config.toml` is checked every second (a change applies from the next render, a bad
//! edit is logged and shown in the worker status while the last good values stay).
//!
//! A failed script is logged. A failure of the script itself (`render::ScriptFault`: nothing to
//! say, no sound) skips it until its file changes; any other failure (ffmpeg, the disk, the
//! model, a panic in the render) is tried again after 1, 5, then every 15 minutes, also across
//! a re-exec. A panic is caught (the model is dropped, it may be in a bad state) instead of
//! taking the worker down. `state/voice.inflight` names the script being rendered: when the
//! worker starts and finds it, the last worker died mid-render (a crash, kill -9), and that
//! script counts one failed attempt, so a script that kills the worker cannot crash-loop it.
//!
//! One worker per RADIO_HOME: the worker holds `state/voice.lock` (see `lock`) and exits if
//! another one has it; it holds `state/voice.model.lock` while the model is loaded.

use crate::cfgfile::{self, Watched};
use crate::lock;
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

/// Pauses before a failed script is tried again (after the 1st, 2nd, 3rd and later failure).
const RETRY_AFTER: [Duration; 3] = [
    Duration::from_secs(60),
    Duration::from_secs(5 * 60),
    Duration::from_secs(15 * 60),
];

/// A script that failed: the file version (mtime) that failed, how many times, and when it may
/// be tried again (`None`: never, the script itself is at fault; a new version of the file is
/// a new script).
#[derive(Debug, Clone, PartialEq)]
struct Failure {
    mtime: Option<SystemTime>,
    attempts: u32,
    retry_at: Option<SystemTime>,
}

impl Failure {
    /// Whether the script at `path` waits at `now`.
    fn holds(&self, path_mtime: Option<SystemTime>, now: SystemTime) -> bool {
        self.mtime == path_mtime && self.retry_at.is_none_or(|t| now < t)
    }
}

/// Record one more failure of `id` (file version `mtime`) in `failed`; returns the new entry.
fn record_failure(
    failed: &mut HashMap<String, Failure>,
    id: &str,
    mtime: Option<SystemTime>,
    script_fault: bool,
    now: SystemTime,
) -> Failure {
    let attempts = match failed.get(id) {
        Some(f) if f.mtime == mtime => f.attempts + 1,
        _ => 1,
    };
    let wait = RETRY_AFTER[(attempts as usize - 1).min(RETRY_AFTER.len() - 1)];
    let f = Failure {
        mtime,
        attempts,
        retry_at: (!script_fault).then(|| now + wait),
    };
    failed.insert(id.to_string(), f.clone());
    f
}

fn time_json(t: Option<SystemTime>) -> serde_json::Value {
    t.and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(serde_json::Value::Null, |d| {
            serde_json::json!([d.as_secs(), d.subsec_nanos()])
        })
}

fn time_parse(v: &serde_json::Value) -> Option<SystemTime> {
    let a = v.as_array()?;
    Some(UNIX_EPOCH + Duration::new(a.first()?.as_u64()?, a.get(1)?.as_u64()? as u32))
}

/// What survives an in-place re-exec: failed scripts (with their retry times), the failure
/// counter and the reported skips.
#[derive(Debug, Default, PartialEq)]
struct Carry {
    failed: HashMap<String, Failure>,
    failed_today: u32,
    reported: HashSet<String>,
}

impl Carry {
    fn to_json(&self) -> String {
        let failed: Vec<serde_json::Value> = self
            .failed
            .iter()
            .map(|(id, f)| {
                serde_json::json!({
                    "id": id,
                    "mtime": time_json(f.mtime),
                    "attempts": f.attempts,
                    "retry_at": time_json(f.retry_at),
                })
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
            let failure = Failure {
                mtime: time_parse(&f["mtime"]),
                attempts: f["attempts"].as_u64().unwrap_or(1).max(1) as u32,
                // A carry from before the retries has no retry_at: try again now.
                retry_at: match f.get("retry_at") {
                    None => Some(UNIX_EPOCH),
                    Some(t) => time_parse(t),
                },
            };
            c.failed.insert(id, failure);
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

/// `state/voice.inflight`: the script being rendered right now (id, then the script's path).
fn inflight_path(home: &Path) -> PathBuf {
    home.join("state").join("voice.inflight")
}

fn write_inflight(home: &Path, id: &str, script: &Path) {
    let body = format!("{id}\n{}\n", script.display());
    if let Err(e) = crate::fsutil::write_atomic(&inflight_path(home), body.as_bytes()) {
        crate::log(&format!(
            "cannot write {}: {e:#}",
            inflight_path(home).display()
        ));
    }
}

fn clear_inflight(home: &Path) {
    let _ = std::fs::remove_file(inflight_path(home));
}

/// The script a worker was rendering when it died: (id, script path).
fn read_inflight(home: &Path) -> Option<(String, PathBuf)> {
    let text = std::fs::read_to_string(inflight_path(home)).ok()?;
    let mut lines = text.lines();
    let id = lines.next()?.trim().to_string();
    let path = PathBuf::from(lines.next()?.trim());
    (!id.is_empty()).then_some((id, path))
}

/// The text of a caught panic.
fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic without a message".into())
}

/// How a failure is reported in the log (in parentheses after the error).
fn failure_note(f: &Failure, now: SystemTime) -> String {
    match f.retry_at {
        // The player's log tail (voice_tail.rs) strips this exact wording.
        None => "skipped until the script changes".into(),
        Some(t) => format!(
            "tried again in {} min, attempt {}",
            t.duration_since(now)
                .unwrap_or_default()
                .as_secs()
                .div_ceil(60),
            f.attempts
        ),
    }
}

pub fn run(home: &Path, opts: Opts) -> Result<()> {
    let segments = home.join("segments");
    std::fs::create_dir_all(&segments)?;
    std::fs::create_dir_all(home.join("scripts"))?;
    // One worker per RADIO_HOME, checked before anything is written (the status file is the
    // running worker's).
    let worker_lock = lock::worker_path(home);
    let Some(_worker) = lock::try_lock(&worker_lock)? else {
        anyhow::bail!(
            "another voice worker (radio-voice watch, pid {}) is already running on {}; only one \
             may voice a RADIO_HOME (lock: {})",
            lock::holder(&worker_lock).map_or("?".to_string(), |p| p.to_string()),
            home.display(),
            worker_lock.display()
        );
    };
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
    let stop_home = home.to_path_buf();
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
            // A stop by a signal is not a crash: the script it abandons is not counted.
            clear_inflight(&stop_home);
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
    if let Some((id, path)) = read_inflight(home) {
        let now = SystemTime::now();
        let f = record_failure(&mut failed, &id, mtime(&path), false, now);
        crate::log(&format!(
            "FAILED {id}: the last worker died while voicing it, a crash or kill -9 ({})",
            failure_note(&f, now)
        ));
        status.update(|s| s.failed_today += 1);
        clear_inflight(home);
    }
    // Held while the model is loaded (`lock`): `radio-voice library` waits for it.
    let mut model_lock: Option<lock::Held> = None;
    let mut policy: Option<memory::Policy> = None;
    loop {
        let c = cfg.lock().unwrap_or_else(|e| e.into_inner()).config.clone();
        let p = c.memory_policy(ram);
        if policy != Some(p) {
            crate::log(&format!("memory: {}", p.describe()));
            policy = Some(p);
        }
        let carry = |failed: &HashMap<String, Failure>,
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
        let mut seen = HashSet::new();
        for (path, err) in &plan.invalid {
            let key = format!("invalid:{}:{:?}", path.display(), mtime(path));
            if reported.insert(key.clone()) {
                crate::log(&format!("skip invalid script: {err}"));
            }
            seen.insert(key);
        }
        for id in &plan.expired {
            let key = format!("expired:{id}");
            if reported.insert(key.clone()) {
                crate::log(&format!("skip {id}: expired, never rendered"));
            }
            seen.insert(key);
        }
        // Forget what is gone: a removed (or fixed) script, a failed one that was voiced
        // elsewhere, aired or expired.
        reported.retain(|k| seen.contains(k));
        failed.retain(|id, _| plan.queue.iter().any(|(_, s)| &s.id == id));
        let now = SystemTime::now();
        let queue: Vec<(PathBuf, script::Script)> = plan
            .queue
            .into_iter()
            .filter(|(p, s)| !failed.get(&s.id).is_some_and(|f| f.holds(mtime(p), now)))
            .collect();
        let Some((path, next)) = queue.first().cloned() else {
            if opts.exit_when_idle {
                break;
            }
            if let Some(why) = slot.idle_check(&p, Instant::now()) {
                let held = release(&mut slot, why, &status);
                model_lock = None;
                if held {
                    reexec(&carry(&failed, &reported, &status));
                }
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
        if !slot.loaded() && model_lock.is_none() {
            model_lock = match lock::lock_logged(&lock::model_path(home), "radio-voice library") {
                Ok(h) => Some(h),
                Err(e) => {
                    crate::log(&format!("model lock: {e:#}; loading without it"));
                    None
                }
            };
        }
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
        write_inflight(home, &next.id, &path);
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            render::render_script(engine, &next, &c, &segments)
        }));
        clear_inflight(home);
        let wall = t.elapsed().as_secs_f64();
        let result = caught.unwrap_or_else(|p| {
            // The model may be half-way through a call: drop it, the next script loads it again.
            slot.unload();
            model_lock = None;
            status.update(|s| s.model_loaded = false);
            Err(anyhow::anyhow!("the render panicked: {}", panic_text(&*p)))
        });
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
                let now = SystemTime::now();
                let f = record_failure(
                    &mut failed,
                    &next.id,
                    mtime(&path),
                    render::is_script_fault(&e),
                    now,
                );
                crate::log(&format!(
                    "FAILED {}: {e:#} ({})",
                    next.id,
                    failure_note(&f, now)
                ));
                render::remove_tmp(&segments, &next.id);
                status.update(|s| {
                    s.failed_today += 1;
                    s.current = None;
                    s.state = State::Idle;
                });
            }
        }
        let fp = memory::footprint_bytes();
        status.update(|s| s.footprint = fp);
        if let Some(why) = slot.guard_check(&p, fp) {
            let held = release(&mut slot, why, &status);
            model_lock = None;
            if held {
                reexec(&carry(&failed, &reported, &status));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(s)
    }

    #[test]
    fn carry_round_trips() {
        let mut c = Carry {
            failed_today: 3,
            ..Carry::default()
        };
        c.failed.insert(
            "fx-001".into(),
            Failure {
                mtime: Some(UNIX_EPOCH + Duration::new(1_766_000_000, 123_456_789)),
                attempts: 2,
                retry_at: Some(at(1_766_000_300)),
            },
        );
        c.failed.insert(
            "fx-002".into(),
            Failure {
                mtime: None,
                attempts: 1,
                retry_at: None,
            },
        );
        c.reported.insert("expired:fx-003".into());
        assert_eq!(Carry::parse(&c.to_json()), Some(c));
        assert_eq!(Carry::parse("not json"), None);
        assert_eq!(Carry::parse("{}"), None);
    }

    #[test]
    fn a_carry_from_before_the_retries_tries_again_now() {
        let c = Carry::parse(r#"{"failed":[{"id":"a","mtime":[5,0]}],"failed_today":1}"#).unwrap();
        let f = &c.failed["a"];
        assert_eq!((f.attempts, f.retry_at), (1, Some(UNIX_EPOCH)));
        assert!(!f.holds(Some(at(5)), at(10)));
    }

    #[test]
    fn transient_failures_back_off_script_faults_wait_for_a_new_file() {
        let mut failed = HashMap::new();
        let m = Some(at(100));
        let mut now = at(1_000);
        for (n, wait) in [(1, 60), (2, 300), (3, 900), (4, 900)] {
            let f = record_failure(&mut failed, "x", m, false, now);
            assert_eq!(
                (f.attempts, f.retry_at),
                (n, Some(now + Duration::from_secs(wait)))
            );
            assert!(f.holds(m, now + Duration::from_secs(wait - 1)));
            assert!(!f.holds(m, now + Duration::from_secs(wait)));
            now += Duration::from_secs(wait);
        }
        // A new version of the file starts over.
        let f = record_failure(&mut failed, "x", Some(at(200)), false, now);
        assert_eq!(f.attempts, 1);
        assert!(!f.holds(Some(at(300)), now), "another version is not held");
        // The script itself at fault: held until the file changes, however long.
        let f = record_failure(&mut failed, "y", m, true, now);
        assert_eq!(f.retry_at, None);
        assert!(f.holds(m, now + Duration::from_secs(86_400 * 365)));
        assert!(!f.holds(Some(at(101)), now));
    }

    #[test]
    fn inflight_names_the_script_and_survives_only_a_crash() {
        let home = std::env::temp_dir().join(format!("rv-inflight-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join("state")).unwrap();
        assert_eq!(read_inflight(&home), None);
        write_inflight(&home, "fx-003", Path::new("/s/fx-003.script.json"));
        assert_eq!(
            read_inflight(&home),
            Some(("fx-003".into(), PathBuf::from("/s/fx-003.script.json")))
        );
        clear_inflight(&home);
        assert_eq!(read_inflight(&home), None);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_panic_is_caught_with_its_message() {
        let p = std::panic::catch_unwind(|| panic!("tensor shape {}", 3)).unwrap_err();
        assert_eq!(panic_text(&*p), "tensor shape 3");
        let p = std::panic::catch_unwind(|| panic!("plain")).unwrap_err();
        assert_eq!(panic_text(&*p), "plain");
    }
}
