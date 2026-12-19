//! The day file on disk: `state/slots-YYYY-MM-DD.json`. Readers do not
//! lock. Every write takes `flock(LOCK_EX)` on `<file>.lock`, re-reads the
//! file, changes it, bumps `rev`, writes `<file>.<pid>.<n>.tmp` and renames
//! it over the file, then unlocks (contracts/README.md "Who writes what").

use std::fs::File;
use std::os::fd::AsRawFd as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context as _, Result};
use chrono::NaiveDate;

use super::DayFile;

/// `<dir>/slots-YYYY-MM-DD.json`.
pub fn path(dir: &Path, date: NaiveDate) -> PathBuf {
    dir.join(format!("slots-{}.json", date.format("%Y-%m-%d")))
}

/// The file, if it is there (an error when it does not parse).
pub fn read(path: &Path) -> Result<Option<DayFile>> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
    };
    let day = serde_json::from_slice(&bytes)
        .with_context(|| format!("{} does not parse", path.display()))?;
    Ok(Some(day))
}

/// An exclusive flock on `<file>.lock`, released on drop.
struct Lock(File);

impl Lock {
    fn take(file: &Path) -> Result<Self> {
        let mut name = file.as_os_str().to_owned();
        name.push(".lock");
        let f = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(PathBuf::from(&name))
            .with_context(|| format!("cannot open {}", PathBuf::from(&name).display()))?;
        // SAFETY: flock(2) on a descriptor we own; it blocks for
        // milliseconds only (no one holds it across slow work).
        let rc = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) };
        anyhow::ensure!(rc == 0, "flock: {}", std::io::Error::last_os_error());
        Ok(Self(f))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // SAFETY: unlocking the descriptor we locked.
        unsafe {
            libc::flock(self.0.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

static TMP_N: AtomicU64 = AtomicU64::new(0);

/// Writes `day` as `<file>.<pid>.<n>.tmp`, then renames it into place.
fn write(path: &Path, day: &DayFile) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("cannot make {}", dir.display()))?;
    }
    let mut bytes = serde_json::to_vec_pretty(day).context("day file as JSON")?;
    bytes.push(b'\n');
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        TMP_N.fetch_add(1, Ordering::Relaxed)
    ));
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, &bytes).with_context(|| format!("cannot write {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("cannot rename into {}", path.display()))
}

/// The locked read-modify-write: under the lock, reads the file (or makes
/// it with `create` when it is missing, and writes it), applies `change`;
/// when `change` says it changed something, bumps `rev` and writes. Returns
/// the day as it is now on disk.
pub fn update(
    path: &Path,
    create: impl FnOnce() -> DayFile,
    change: impl FnOnce(&mut DayFile) -> bool,
) -> Result<DayFile> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("cannot make {}", dir.display()))?;
    }
    let _lock = Lock::take(path)?;
    let (mut day, fresh) = match read(path)? {
        Some(day) => (day, false),
        None => (create(), true),
    };
    let changed = change(&mut day);
    if changed {
        day.rev += 1;
        day.sort();
    }
    if changed || fresh {
        write(path, &day)?;
    }
    Ok(day)
}
