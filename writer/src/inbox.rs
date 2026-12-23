//! W3: `radio-writer inbox mark <id>... --seen|--archived|--new`: the user's state of inbox
//! items, in `$RADIO_HOME/inbox/state.json` (inbox.v1 `$defs/state_file`). Items not listed are
//! new, so `--new` removes the entry. Written `.tmp` + rename under a flock, so two marks at
//! once never lose each other's changes.

use crate::sources::{state_path, ts};
use anyhow::{Result, bail};
use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};
use std::path::Path;

pub const STATES: [&str; 3] = ["new", "seen", "archived"];

/// Set `ids` to `state` (new | seen | archived). Returns how many entries changed.
pub fn mark(home: &Path, ids: &[String], state: &str, now: DateTime<Utc>) -> Result<usize> {
    if !STATES.contains(&state) {
        bail!("unknown state {state:?} (new, seen, archived)");
    }
    // Held while state.json is read, changed and written: a flock (released by the kernel
    // when a process dies, so no stale lock file to break).
    let _lock = crate::slots::day::Flock::take(&crate::sources::dir(home).join("state.lock"))?;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Review fix: marks from many threads at once (each its own flock) lose nothing, and a
    /// lock file left behind by a crash does not stall them.
    #[test]
    fn concurrent_marks_lose_nothing() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().to_path_buf();
        std::fs::create_dir_all(crate::sources::dir(&home)).unwrap();
        std::fs::write(crate::sources::dir(&home).join("state.lock"), "").unwrap();
        let now = Utc::now();
        let hs: Vec<_> = (0..8)
            .map(|i| {
                let home = home.clone();
                std::thread::spawn(move || {
                    mark(&home, &[format!("item-{i}")], "seen", now).unwrap()
                })
            })
            .collect();
        for h in hs {
            assert_eq!(h.join().unwrap(), 1);
        }
        let v: Value =
            serde_json::from_str(&std::fs::read_to_string(state_path(&home)).unwrap()).unwrap();
        assert_eq!(v["items"].as_object().unwrap().len(), 8);
    }
}
