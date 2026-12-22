//! Episodes kept on disk (`$RADIO_HOME/cache/music/`): starting a remote mp3
//! in its middle takes half a minute (mpv reads up to the spot), a local file
//! starts at once. The episode that plays is fetched in the background
//! (curl, `<name>.part` then renamed); at most [`KEEP`] episodes are kept
//! (100–450 MB each), the oldest go.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;

/// Episodes kept.
pub const KEEP: usize = 3;

static FETCHING: Mutex<Option<HashSet<String>>> = Mutex::new(None);
/// Fetching is on in the TUI only (not headless runs, not tests).
static ENABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The TUI fetches the episodes it plays.
pub fn enable() {
    ENABLED.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn dir() -> PathBuf {
    crate::home::cache_dir().join("music")
}

/// The cache file for `url` (its last path part), if `url` is remote.
fn file_for(url: &str) -> Option<PathBuf> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return None;
    }
    let name = url.split('?').next()?.rsplit('/').next()?;
    (!name.is_empty() && !name.starts_with('.')).then(|| dir().join(name))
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
    if ENABLED.load(std::sync::atomic::Ordering::Relaxed) {
        fetch(url.to_string(), file);
    }
    url.to_string()
}

fn fetch(url: String, file: PathBuf) {
    {
        let mut f = FETCHING.lock().unwrap_or_else(|e| e.into_inner());
        if !f.get_or_insert_with(HashSet::new).insert(url.clone()) {
            return;
        }
    }
    let _ = std::thread::Builder::new()
        .name("radio-music-cache".into())
        .spawn(move || {
            let _ = std::fs::create_dir_all(dir());
            let part = file.with_extension("part");
            let ok = std::process::Command::new("curl")
                .args(["-sSfL", "--retry", "2", "-o"])
                .arg(&part)
                .arg(&url)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if ok && std::fs::rename(&part, &file).is_ok() {
                trim();
            } else {
                let _ = std::fs::remove_file(&part);
            }
            if let Some(f) = FETCHING.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                f.remove(&url);
            }
        });
}

/// Keeps the [`KEEP`] most recently used episodes.
fn trim() {
    let Ok(rd) = std::fs::read_dir(dir()) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x != "part"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    for (_, p) in files.into_iter().skip(KEEP) {
        let _ = std::fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_urls_map_to_a_file_local_ones_do_not() {
        let f = file_for("https://datashat.net/music_for_programming_64-strepsil.mp3?x=1").unwrap();
        assert!(f.ends_with("music/music_for_programming_64-strepsil.mp3"));
        assert_eq!(file_for("/tmp/a.mp3"), None);
        assert_eq!(file_for("https://host/"), None);
    }
}
