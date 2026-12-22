//! After a restart for a new build, the station tells what changed: the
//! subjects of the commits since the build it last announced (kept in
//! `$RADIO_HOME/state/player-build.json`), as the brief of a breaking slot.

use std::path::{Path, PathBuf};
use std::process::Command;

/// At most this many changes are told.
pub const MAX_CHANGES: usize = 6;

fn state_path() -> PathBuf {
    crate::home::radio_home()
        .join("state")
        .join("player-build.json")
}

fn last_told() -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(state_path()).ok()?).ok()?;
    v["commit"].as_str().map(str::to_string)
}

fn remember(commit: &str) {
    let p = state_path();
    let tmp = p.with_extension("json.tmp");
    let body = serde_json::json!({"v": 1, "commit": commit}).to_string();
    if std::fs::write(&tmp, body).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

fn git_subjects(repo: &Path, range: &str, n: usize) -> Option<Vec<String>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["log", "--no-merges", "--format=%s", &format!("-{n}"), range])
        .output()
        .ok()?;
    out.status.success().then(|| {
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(tidy)
            .filter(|l| !l.is_empty())
            .collect()
    })
}

/// "player WIP: one key map …" → "player: one key map …".
fn tidy(subject: &str) -> String {
    let s = subject.trim().replace(" WIP:", ":");
    crate::slots::cut(&s, 200)
}

/// The changes since the last told build, newest first (and remembers
/// `commit` as told). The same build again: none.
pub fn changes(repo: Option<&Path>, commit: &str) -> Vec<String> {
    let Some(repo) = repo else { return vec![] };
    if commit.is_empty() {
        return vec![];
    }
    let prev = last_told();
    if prev.as_deref() == Some(commit) {
        return vec![];
    }
    let found = prev
        .and_then(|p| git_subjects(repo, &format!("{p}..{commit}"), MAX_CHANGES))
        .filter(|v| !v.is_empty())
        .or_else(|| git_subjects(repo, commit, 3))
        .unwrap_or_default();
    remember(commit);
    found
}

/// The breaking slot's brief; None without changes.
pub fn brief(commit: &str, changes: &[String]) -> Option<String> {
    if changes.is_empty() {
        return None;
    }
    Some(format!(
        "breaking news: Samurai Radio itself was just updated (build {}). What changed: {}.",
        crate::restart::short(commit),
        changes.join("; ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_brief_lists_the_changes_and_none_without_them() {
        assert_eq!(brief("abcdef0123", &[]), None);
        let b = brief(
            "abcdef0123",
            &["player: one key map".into(), "writer: maybe".into()],
        )
        .unwrap();
        assert!(b.contains("build abcdef0"), "{b}");
        assert!(b.ends_with("player: one key map; writer: maybe."), "{b}");
        assert_eq!(tidy("player WIP: x"), "player: x");
    }
}
