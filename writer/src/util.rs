use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// A tmp name of its own for `path`: `<name>.<pid>.<n>.tmp` (contracts/README.md), so two
/// writers (two threads, two processes) never rename each other's half-written bytes.
pub fn unique_tmp(path: &Path) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let mut s = path.as_os_str().to_owned();
    s.push(format!(".{}.{n}.tmp", std::process::id()));
    PathBuf::from(s)
}

/// Write `<path>.<pid>.<n>.tmp` then rename, so readers never see a half-written file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    let tmp = unique_tmp(path);
    if let Err(e) = std::fs::write(&tmp, bytes) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("write {}", tmp.display()));
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("rename to {}", path.display()));
    }
    Ok(())
}

/// Say `msg` on stderr once per process (a broken config seen on every pass of `watch`).
pub fn warn_once(msg: &str) {
    static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.iter().any(|m| m == msg) {
        return;
    }
    seen.push(msg.to_string());
    drop(seen);
    eprintln!("radio-writer: {msg}");
}

/// A JSON state file: missing = the default; one that does not parse (or read) is moved aside
/// to `<name>.broken-<stamp>` (kept for a look) with one line on stderr, and the default
/// is used, so a corrupt state file never stops `watch`.
pub fn read_state<T: DeserializeOwned + Default>(path: &Path) -> T {
    let t = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return T::default(),
        Err(e) => {
            set_aside(path, &e.to_string());
            return T::default();
        }
    };
    match serde_json::from_str(&t) {
        Ok(v) => v,
        Err(e) => {
            set_aside(path, &e.to_string());
            T::default()
        }
    }
}

fn set_aside(path: &Path, why: &str) {
    let stamp = Utc::now().format("%Y%m%dT%H%M%SZ");
    let mut s = path.as_os_str().to_owned();
    s.push(format!(".broken-{stamp}"));
    let to = PathBuf::from(s);
    let moved = std::fs::rename(path, &to).is_ok();
    warn_once(&if moved {
        format!(
            "{} is broken ({}); moved to {}, starting afresh",
            path.display(),
            one_line(why),
            to.display()
        )
    } else {
        format!(
            "{} is broken ({}); starting afresh",
            path.display(),
            one_line(why)
        )
    });
}

/// Truncate to at most `max` chars (char-boundary safe), adding an ellipsis.
pub fn truncate(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Collapse whitespace (newlines, tabs) into single spaces.
pub fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn parse_ts(v: Option<&serde_json::Value>) -> Option<DateTime<Utc>> {
    let s = v?.as_str()?;
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

/// "3h ago", "2d ago".
pub fn ago(ts: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let secs = (now - ts).num_seconds().max(0);
    if secs < 3600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86400 {
        format!("{}h ago", secs / 3600)
    } else {
        format!("{}d ago", secs / 86400)
    }
}

/// `v` with every object's keys in sorted order. serde_json sorts keys unless its
/// `preserve_order` feature is on, and the `local-llm` build turns it on (llguidance needs it):
/// files written from a `Value` go through this so they are the same bytes in either build.
pub fn sorted_keys(v: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match v {
        Value::Object(m) => {
            let mut kv: Vec<(String, Value)> = m.into_iter().collect();
            kv.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(kv.into_iter().map(|(k, v)| (k, sorted_keys(v))).collect())
        }
        Value::Array(a) => Value::Array(a.into_iter().map(sorted_keys).collect()),
        other => other,
    }
}

#[cfg(test)]
mod sorted_keys_tests {
    #[test]
    fn keys_come_out_sorted_at_every_level() {
        let v = serde_json::json!({"v": 1, "b": [{"z": 1, "a": 2}], "a": {"y": 0, "x": 0}});
        assert_eq!(
            serde_json::to_string(&super::sorted_keys(v)).unwrap(),
            r#"{"a":{"x":0,"y":0},"b":[{"a":2,"z":1}],"v":1}"#
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_atomic_uses_a_tmp_of_its_own() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("x.json");
        let (a, b) = (unique_tmp(&p), unique_tmp(&p));
        assert_ne!(a, b);
        assert!(a.to_string_lossy().ends_with(".tmp"));
        // Two threads writing the same file: both succeed, no tmp left behind.
        let hs: Vec<_> = (0..8)
            .map(|i| {
                let p = p.clone();
                std::thread::spawn(move || {
                    for _ in 0..50 {
                        write_atomic(&p, format!("{i}").as_bytes()).unwrap();
                    }
                })
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        let left: Vec<_> = std::fs::read_dir(d.path()).unwrap().flatten().collect();
        assert_eq!(left.len(), 1);
    }

    #[test]
    fn a_broken_state_file_is_moved_aside() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("seen.json");
        let v: std::collections::BTreeMap<String, u32> = read_state(&p);
        assert!(v.is_empty(), "missing: the default");
        std::fs::write(&p, "{\"a\": 1").unwrap();
        let v: std::collections::BTreeMap<String, u32> = read_state(&p);
        assert!(v.is_empty());
        assert!(!p.exists());
        let aside: Vec<String> = std::fs::read_dir(d.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(aside.len(), 1);
        assert!(aside[0].starts_with("seen.json.broken-"), "{aside:?}");
    }
}
