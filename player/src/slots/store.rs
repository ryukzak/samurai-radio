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
    match read_raw(path)? {
        None => Ok(None),
        Some(Ok(day)) => Ok(Some(day)),
        Some(Err(e)) => Err(e).with_context(|| format!("{} does not parse", path.display())),
    }
}

/// The file's bytes parsed: None when it is missing; Some(Err) when it
/// does not parse.
fn read_raw(path: &Path) -> Result<Option<serde_json::Result<DayFile>>> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
    };
    Ok(Some(serde_json::from_slice(&bytes)))
}

/// How long a write waits for another writer's lock at most (the UI
/// thread writes: it must not hang on a stuck holder; the next tick tries
/// again).
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_millis(100);

/// An exclusive flock on `<file>.lock`, released on drop.
struct Lock(File);

impl Lock {
    /// Non-blocking: tries for up to [`LOCK_WAIT`], then gives up ("busy").
    fn take(file: &Path) -> Result<Self> {
        let mut name = file.as_os_str().to_owned();
        name.push(".lock");
        let f = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(PathBuf::from(&name))
            .with_context(|| format!("cannot open {}", PathBuf::from(&name).display()))?;
        let until = std::time::Instant::now() + LOCK_WAIT;
        loop {
            // SAFETY: flock(2) on a descriptor we own; LOCK_NB never blocks.
            let rc = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if rc == 0 {
                return Ok(Self(f));
            }
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() != Some(libc::EWOULDBLOCK) {
                anyhow::bail!("flock: {e}");
            }
            if std::time::Instant::now() >= until {
                anyhow::bail!("{} is busy (another writer holds it)", file.display());
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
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
    update_noting(path, create, change).map(|(day, _)| day)
}

/// [`update`]; a file that does not parse is moved aside as
/// `<file>.broken-<stamp>` and a fresh one made with `create`; the note
/// says so (for the LOG).
pub fn update_noting(
    path: &Path,
    create: impl FnOnce() -> DayFile,
    change: impl FnOnce(&mut DayFile) -> bool,
) -> Result<(DayFile, Option<String>)> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("cannot make {}", dir.display()))?;
    }
    let _lock = Lock::take(path)?;
    let mut note = None;
    let (mut day, fresh) = match read_raw(path)? {
        Some(Ok(day)) => (day, false),
        Some(Err(e)) => {
            let aside = broken_name(path);
            std::fs::rename(path, &aside)
                .with_context(|| format!("cannot move {} aside", path.display()))?;
            note = Some(format!(
                "{} was broken ({e}); kept as {}; a fresh day from the clock",
                path.display(),
                aside.display()
            ));
            (create(), true)
        }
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
    Ok((day, note))
}

/// `<file>.broken-YYYYMMDD-HHMMSS`.
fn broken_name(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(
        ".broken-{}",
        chrono::Local::now().format("%Y%m%d-%H%M%S")
    ));
    PathBuf::from(name)
}
