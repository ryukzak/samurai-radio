//! Episodes kept on disk (`$RADIO_HOME/cache/music/`): starting a remote mp3
//! in its middle takes half a minute (mpv reads up to the spot), a local file
//! starts at once. The episode that plays is fetched in the background
//! (curl, `<name>.part` then renamed); at most [`KEEP`] episodes are kept
//! (100–450 MB each), the oldest go.

use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

/// Episodes kept.
pub const KEEP: usize = 3;

/// The episode being fetched now (one at a time: each is 100–450 MB).
static FETCHING: Mutex<Option<String>> = Mutex::new(None);
/// The running curl's pid (= its process group), 0 when none.
static CURL: AtomicI32 = AtomicI32::new(0);
/// Fetching is on in the TUI only (not headless runs, not tests).
static ENABLED: AtomicBool = AtomicBool::new(false);

/// The TUI fetches the episodes it plays. A `.part` left by a run that
/// ended mid-fetch goes.
pub fn enable() {
    ENABLED.store(true, Ordering::Relaxed);
    remove_parts(&dir());
}

/// The player quits: a running fetch is stopped (its whole group), and
/// no new one starts.
pub fn stop() {
    ENABLED.store(false, Ordering::Relaxed);
    let pid = CURL.swap(0, Ordering::SeqCst);
    if pid > 0 {
        // SAFETY: kill(2) with a negative pid signals that process group.
        unsafe {
            libc::kill(-pid, libc::SIGTERM);
        }
    }
}

fn dir() -> PathBuf {
    crate::home::cache_dir().join("music")
}

/// FNV-1a, 64 bits: stable across builds (the cache outlives them).
fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The cache file name for `url`: a hash of the whole URL (two episodes
/// with the same last path part, or the same one with another query, do
/// not collide) plus its extension. None when `url` is not remote.
fn name_for(url: &str) -> Option<String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return None;
    }
    let last = url.split(['?', '#']).next()?.rsplit('/').next()?;
    let ext = last
        .rsplit_once('.')
        .map(|(_, e)| e)
        .filter(|e| !e.is_empty() && e.len() <= 5 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_else(|| "audio".into());
    if ext == "part" {
        return None;
    }
    Some(format!("{:016x}.{ext}", hash(url)))
}

/// The cache file for `url`, if `url` is remote.
fn file_for(url: &str) -> Option<PathBuf> {
    name_for(url).map(|n| dir().join(n))
}

/// What to give mpv: the local copy when there is one, else `url` (and
/// the copy is fetched for next time).
pub fn local_or_fetch(url: &str) -> String {
    let Some(file) = file_for(url) else {
        return url.to_string();
    };
    if file.is_file() {
        // Fresh: kept over older ones.
        let _ =
            std::fs::File::open(&file).and_then(|f| f.set_modified(std::time::SystemTime::now()));
        return file.display().to_string();
    }
    if ENABLED.load(Ordering::Relaxed) {
        fetch(url.to_string(), file);
    }
    url.to_string()
}

fn fetch(url: String, file: PathBuf) {
    {
        let mut f = FETCHING.lock().unwrap_or_else(|e| e.into_inner());
        if f.is_some() {
            // One at a time: this one is fetched when it plays again.
            return;
        }
        *f = Some(url.clone());
    }
    let started = std::thread::Builder::new()
        .name("radio-music-cache".into())
        .spawn(move || {
            let _ = std::fs::create_dir_all(dir());
            let part = file.with_extension("part");
            let child = std::process::Command::new("curl")
                .args(["-sSfL", "--retry", "2", "-o"])
                .arg(&part)
                .arg(&url)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .process_group(0)
                .spawn();
            let ok = match child {
                Ok(mut c) => {
                    CURL.store(c.id() as i32, Ordering::SeqCst);
                    let ok = ENABLED.load(Ordering::Relaxed) && c.wait().is_ok_and(|s| s.success());
                    if !ok {
                        stop_group(c.id() as i32);
                        let _ = c.wait();
                    }
                    CURL.store(0, Ordering::SeqCst);
                    ok
                }
                Err(_) => false,
            };
            if ok && std::fs::rename(&part, &file).is_ok() {
                trim();
            } else {
                let _ = std::fs::remove_file(&part);
            }
            *FETCHING.lock().unwrap_or_else(|e| e.into_inner()) = None;
        });
    if started.is_err() {
        *FETCHING.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

fn stop_group(pid: i32) {
    // SAFETY: kill(2) with a negative pid signals that process group.
    unsafe {
        libc::kill(-pid, libc::SIGKILL);
    }
}

/// Every `.part` in `dir` (a fetch that never finished).
fn remove_parts(dir: &std::path::Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        if e.path().extension().is_some_and(|x| x == "part") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Keeps the [`KEEP`] most recently used episodes; stale `.part`s go
/// (only one fetch runs, and it has just finished).
fn trim() {
    trim_in(&dir(), KEEP);
}

fn trim_in(dir: &std::path::Path, keep: usize) {
    remove_parts(dir);
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some())
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    for (_, p) in files.into_iter().skip(keep) {
        let _ = std::fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_urls_map_to_a_file_local_ones_do_not() {
        let n = name_for("https://datashat.net/music_for_programming_64-strepsil.mp3?x=1").unwrap();
        assert!(n.ends_with(".mp3") && n.len() == 20, "{n}");
        assert_eq!(name_for("/tmp/a.mp3"), None);
        assert!(name_for("https://host/").unwrap().ends_with(".audio"));
    }

    #[test]
    fn episodes_with_the_same_file_name_or_query_do_not_collide() {
        let a = name_for("https://a.example/feed/episode.mp3").unwrap();
        let b = name_for("https://b.example/feed/episode.mp3").unwrap();
        let c = name_for("https://a.example/play.mp3?id=1").unwrap();
        let d = name_for("https://a.example/play.mp3?id=2").unwrap();
        assert_ne!(a, b);
        assert_ne!(c, d);
        assert_eq!(a, name_for("https://a.example/feed/episode.mp3").unwrap());
    }

    #[test]
    fn trimming_drops_stale_parts_and_keeps_the_newest() {
        let dir = crate::settings::tests::temp_dir("music-cache-trim");
        std::fs::create_dir_all(&dir).unwrap();
        for (i, n) in ["a.mp3", "b.mp3", "c.mp3"].iter().enumerate() {
            let p = dir.join(n);
            std::fs::write(&p, "x").unwrap();
            let t = std::time::SystemTime::now() - std::time::Duration::from_secs(100 - i as u64);
            std::fs::File::open(&p).unwrap().set_modified(t).unwrap();
        }
        std::fs::write(dir.join("d.part"), "half").unwrap();
        trim_in(&dir, 2);
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["b.mp3", "c.mp3"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
