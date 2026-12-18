//! W3: `radio-writer inbox mark <id>... --seen|--archived|--new`: the user's state of inbox
//! items, in `$RADIO_HOME/inbox/state.json` (inbox.v1 `$defs/state_file`). Items not listed are
//! new, so `--new` removes the entry. Written `.tmp` + rename under a lock file, so two marks at
//! once never lose each other's changes.

use crate::sources::{state_path, ts};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};
use std::path::Path;

pub const STATES: [&str; 3] = ["new", "seen", "archived"];

/// Held while state.json is read, changed and written.
struct Lock(std::path::PathBuf);

impl Lock {
    fn take(home: &Path) -> Result<Lock> {
        let p = crate::sources::dir(home).join("state.lock");
        std::fs::create_dir_all(crate::sources::dir(home))?;
        let t0 = std::time::Instant::now();
        loop {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&p)
            {
                Ok(_) => return Ok(Lock(p)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    // A lock older than 10 s is left over from a crash.
                    let stale = std::fs::metadata(&p)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|m| m.elapsed().ok())
                        .is_some_and(|a| a.as_secs() > 10);
                    if stale {
                        let _ = std::fs::remove_file(&p);
                    } else if t0.elapsed().as_secs() > 5 {
                        bail!("{} is held by another writer", p.display());
                    } else {
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                }
                Err(e) => return Err(e).with_context(|| format!("create {}", p.display())),
            }
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Set `ids` to `state` (new | seen | archived). Returns how many entries changed.
pub fn mark(home: &Path, ids: &[String], state: &str, now: DateTime<Utc>) -> Result<usize> {
    if !STATES.contains(&state) {
        bail!("unknown state {state:?} (new, seen, archived)");
    }
    let _lock = Lock::take(home)?;
    let p = state_path(home);
    let mut items: Map<String, Value> = std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v["items"].as_object().cloned())
        .unwrap_or_default();
    let mut changed = 0;
    for id in ids {
        let id = id.trim();
        if id.is_empty() {
            continue;
        }
        let now_state = items
            .get(id)
            .and_then(|x| x["state"].as_str())
            .unwrap_or("new")
            .to_string();
        if now_state == state {
            continue;
        }
        changed += 1;
        if state == "new" {
            items.remove(id);
        } else {
            items.insert(
                id.to_string(),
                json!({"state": state, "changed_at": ts(now)}),
            );
        }
    }
    if changed > 0 || !p.exists() {
        let v = json!({"v": 1, "updated_at": ts(now), "items": items});
        let mut t = serde_json::to_string_pretty(&v)?;
        t.push('\n');
        crate::util::write_atomic(&p, t.as_bytes())?;
    }
    Ok(changed)
}
