//! Advisory locks (flock(2)) under `$RADIO_HOME/state/`, voice-private files:
//! - `voice.lock`: held by `radio-voice watch` for its whole life, so there is one voice worker
//!   per RADIO_HOME (a second one exits with a clear message);
//! - `voice.model.lock`: held while a process has the voice model in memory (the worker between
//!   its load and its release, `radio-voice library` while it renders), so two models never sit
//!   in RAM at once: the other one waits.
//!
//! The kernel drops a lock when its holder exits, also on kill -9, so a stale file never blocks.

use anyhow::{Context, Result};
use std::fs::File;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

/// The worker lock.
pub fn worker_path(home: &Path) -> PathBuf {
    home.join("state").join("voice.lock")
}

/// The model lock.
pub fn model_path(home: &Path) -> PathBuf {
    home.join("state").join("voice.model.lock")
}

/// A held lock; dropping it (closing the file) releases it.
#[derive(Debug)]
pub struct Held(#[allow(dead_code)] File);

fn open(path: &Path) -> Result<File> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))
}

fn flock(f: &File, op: libc::c_int) -> std::io::Result<()> {
    // SAFETY: flock(2) on a file descriptor we own.
    let r = unsafe { libc::flock(f.as_raw_fd(), op) };
    if r == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Record our pid in the lock file (for the message of whoever finds it held).
fn stamp(mut f: File) -> Held {
    let _ = f.set_len(0);
    let _ = writeln!(f, "{}", std::process::id());
    Held(f)
}

/// Take the lock at `path` without waiting: `Ok(None)` when another process holds it.
pub fn try_lock(path: &Path) -> Result<Option<Held>> {
    let f = open(path)?;
    match flock(&f, libc::LOCK_EX | libc::LOCK_NB) {
        Ok(()) => Ok(Some(stamp(f))),
        Err(e) if e.raw_os_error() == Some(libc::EWOULDBLOCK) => Ok(None),
        Err(e) => Err(e).with_context(|| format!("locking {}", path.display())),
    }
}

/// Take the lock at `path`, waiting for its holder to let go.
pub fn lock(path: &Path) -> Result<Held> {
    let f = open(path)?;
    loop {
        match flock(&f, libc::LOCK_EX) {
            Ok(()) => return Ok(stamp(f)),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e).with_context(|| format!("locking {}", path.display())),
        }
    }
}

/// The pid written by the lock's last holder, if any.
pub fn holder(path: &Path) -> Option<u32> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// `try_lock`, else wait for the lock, logging once who is holding it and what for.
pub fn lock_logged(path: &Path, waiting_for: &str) -> Result<Held> {
    if let Some(h) = try_lock(path)? {
        return Ok(h);
    }
    crate::log(&format!(
        "waiting for {waiting_for} (pid {}) to let go of the voice model ({})",
        holder(path).map_or("?".to_string(), |p| p.to_string()),
        path.display()
    ));
    lock(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_lock_is_refused_until_dropped() {
        let dir = std::env::temp_dir().join(format!("rv-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = worker_path(&dir);
        let first = try_lock(&p).unwrap().expect("free");
        assert_eq!(holder(&p), Some(std::process::id()));
        // flock locks belong to the open file: a second open in the same process is refused too.
        assert!(try_lock(&p).unwrap().is_none());
        drop(first);
        let again = try_lock(&p).unwrap();
        assert!(again.is_some());
        drop(again);
        let waited = lock(&p).unwrap();
        drop(waited);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
