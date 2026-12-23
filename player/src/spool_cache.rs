//! Spool folders read again only when they changed. Every writer puts a
//! file in place by renaming it (contracts: `<name>.tmp`, then rename), so
//! a folder's mtime moves whenever a file comes, goes or is replaced. What
//! was read from a set of folders is kept with their mtimes and given back
//! while they stay the same, so the loop does not parse every script,
//! segment and airing on each tick.
//!
//! Two guards: a stamp younger than [`SETTLE`] is not trusted (a coarse
//! clock could hide a second change in the same tick), and nothing is kept
//! longer than [`MAX_AGE`].

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

/// A stamp this fresh is read again next time.
pub const SETTLE: Duration = Duration::from_secs(2);
/// Read again at least this often anyway.
pub const MAX_AGE: Duration = Duration::from_secs(30);
/// Folder sets kept (tests make many).
const KEEP: usize = 16;

/// The folders' mtimes (None: missing).
pub type Stamp = Vec<Option<SystemTime>>;

pub fn stamp(dirs: &[&Path]) -> Stamp {
    dirs.iter()
        .map(|d| std::fs::metadata(d).and_then(|m| m.modified()).ok())
        .collect()
}

/// The stamp is old enough to rely on.
pub fn settled(stamp: &Stamp) -> bool {
    let now = SystemTime::now();
    stamp
        .iter()
        .flatten()
        .all(|t| now.duration_since(*t).is_ok_and(|age| age >= SETTLE))
}

struct Entry<T> {
    dirs: Vec<PathBuf>,
    stamp: Stamp,
    at: Instant,
    value: T,
}

/// Values read from folder sets, each kept while its folders' stamp holds.
pub struct DirCache<T> {
    entries: Mutex<Vec<Entry<T>>>,
}

impl<T: Clone> DirCache<T> {
    pub const fn new() -> Self {
        Self {
            entries: Mutex::new(Vec::new()),
        }
    }

    /// The value for `dirs`: the kept one when their stamp is unchanged
    /// (and was settled when it was read), else `make()` (kept).
    pub fn get(&self, dirs: &[&Path], make: impl FnOnce() -> T) -> T {
        let now_stamp = stamp(dirs);
        let key: Vec<PathBuf> = dirs.iter().map(|d| d.to_path_buf()).collect();
        {
            let entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(e) = entries.iter().find(|e| e.dirs == key)
                && e.stamp == now_stamp
                && e.at.elapsed() < MAX_AGE
            {
                return e.value.clone();
            }
        }
        // The stamp is taken before reading: a change while reading shows
        // as a new stamp next time.
        let value = make();
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        entries.retain(|e| e.dirs != key);
        if settled(&now_stamp) {
            entries.push(Entry {
                dirs: key,
                stamp: now_stamp,
                at: Instant::now(),
                value: value.clone(),
            });
            if entries.len() > KEEP {
                entries.remove(0);
            }
        }
        value
    }
}

impl<T: Clone> Default for DirCache<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_settled_folder_is_read_once_until_it_changes() {
        let dir = crate::settings::tests::temp_dir("spool-cache");
        std::fs::create_dir_all(&dir).unwrap();
        let cache: DirCache<usize> = DirCache::new();
        let reads = std::cell::Cell::new(0);
        let read = |c: &DirCache<usize>| {
            c.get(&[&dir], || {
                reads.set(reads.get() + 1);
                reads.get()
            })
        };
        // Fresh: not trusted, read each time.
        read(&cache);
        read(&cache);
        assert_eq!(reads.get(), 2);
        // Settled (an old mtime): read once.
        let old = SystemTime::now() - Duration::from_secs(60);
        std::fs::File::open(&dir)
            .unwrap()
            .set_modified(old)
            .unwrap();
        read(&cache);
        read(&cache);
        assert_eq!(reads.get(), 3);
        // A file comes: read again.
        std::fs::write(dir.join("a"), "x").unwrap();
        read(&cache);
        assert_eq!(reads.get(), 4);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
