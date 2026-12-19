//! Helpers shared by the writer's integration tests: poll-until waits (no fixed sleeps),
//! throwaway output dirs under target/, git with a fixed identity, and stub `claude` / `gh`
//! paths so a test never reaches the real CLIs on this machine.
#![allow(dead_code)] // each test binary uses its own part

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

pub const BIN: &str = env!("CARGO_BIN_EXE_radio-writer");

/// How often a wait looks again.
pub const POLL: Duration = Duration::from_millis(25);

/// Polls `f` until it holds; false if `limit` passes first. The limit is a generous upper
/// bound for a loaded machine, never a delay.
pub fn wait_until(limit: Duration, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + limit;
    loop {
        if f() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(POLL);
    }
}

/// [`wait_until`] that fails the test with `what` when the time is up.
pub fn wait_for(what: &str, secs: u64, f: impl FnMut() -> bool) {
    assert!(
        wait_until(Duration::from_secs(secs), f),
        "timed out after {secs} s: {what}"
    );
}

/// A fresh `target/<group>/<name>` dir (kept after the run for contracts/validate.py).
pub fn out_dir(group: &str, name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(group)
        .join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A path that is never a program: `RADIO_WRITER_CLAUDE` / `RADIO_WRITER_GH` for runs that
/// must not reach the real CLIs.
pub const NO_BIN: &str = "/nonexistent/bin";

/// `git -C repo args...` with a fixed identity and date, no user or system config.
pub fn git(repo: &Path, who: (&str, &str), date: &str, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_AUTHOR_NAME", who.0)
        .env("GIT_AUTHOR_EMAIL", who.1)
        .env("GIT_COMMITTER_NAME", who.0)
        .env("GIT_COMMITTER_EMAIL", who.1)
        .env("GIT_AUTHOR_DATE", date)
        .env("GIT_COMMITTER_DATE", date)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// `git rev-parse <rev>` in `repo`.
pub fn rev_parse(repo: &Path, rev: &str) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", rev])
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// Writes an executable shell script.
pub fn script(path: &Path, body: &str) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_path_buf()
}
