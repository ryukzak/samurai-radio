//! One player per `$RADIO_HOME` (AIR-3): two players would both air every
//! jingle and overwrite each other's resume point. The TUI holds an
//! exclusive `flock` on `state/player.lock` for its whole life; the kernel
//! drops it when the process exits, however it exits.

use std::fs::{File, OpenOptions};
use std::io::{Read as _, Seek as _, Write as _};
use std::os::fd::AsRawFd as _;
use std::path::{Path, PathBuf};

/// `$RADIO_HOME/state/player.lock`.
pub fn default_path() -> PathBuf {
    crate::home::dir("state").join("player.lock")
}

/// Held while the player runs; dropping it releases the lock.
#[derive(Debug)]
pub struct Lock {
    _file: File,
}

/// Takes the lock, or says who holds it: `Err(Some(pid))` (or `Err(None)`
/// if the holder did not write its pid) when another player runs.
pub fn take(path: &Path) -> std::io::Result<Result<Lock, Option<u32>>> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    // SAFETY: flock on a descriptor we own.
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
            let mut text = String::new();
            let _ = file.read_to_string(&mut text);
            return Ok(Err(text.trim().parse().ok()));
        }
        return Err(err);
    }
    file.set_len(0)?;
    file.rewind()?;
    write!(file, "{}", std::process::id())?;
    file.flush()?;
    Ok(Ok(Lock { _file: file }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_taker_is_refused_and_told_the_pid_until_the_first_lets_go() {
        let dir = std::env::temp_dir().join(format!("radio-lock-{}", std::process::id()));
        let path = dir.join("state/player.lock");
        let first = take(&path).unwrap().expect("first takes it");
        assert_eq!(take(&path).unwrap().unwrap_err(), Some(std::process::id()));
        drop(first);
        // Another test's fork may hold a copy of the descriptor until its
        // exec closes it (CLOEXEC): allow a moment.
        let free = (0..50).any(|_| {
            let ok = take(&path).unwrap().is_ok();
            if !ok {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            ok
        });
        assert!(free, "free again after drop");
        let _ = std::fs::remove_dir_all(dir);
    }
}
