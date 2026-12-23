//! Where the station keeps its files: `$RADIO_HOME`, default `~/.samurai-radio`.

use std::path::PathBuf;

/// The repo `g` reads: the News repo setting (`setting`), else the start
/// folder's git top level.
pub fn news_repo(setting: &str) -> Option<PathBuf> {
    if setting.is_empty() {
        git_toplevel()
    } else {
        Some(PathBuf::from(setting))
    }
}

/// The spool root.
pub fn radio_home() -> PathBuf {
    if let Some(home) = std::env::var_os("RADIO_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(home);
    }
    let user_home = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    user_home.join(".samurai-radio")
}

/// `$RADIO_HOME/cache`.
pub fn cache_dir() -> PathBuf {
    radio_home().join("cache")
}

/// Writes `bytes` to `<path>.<pid>.<n>.tmp` (a name no other writer, thread
/// or process, uses at once), then renames it over `path`, so a reader
/// never sees a half-written file. Creates the parent folder.
pub fn write_atomically(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let tmp = PathBuf::from(tmp);
    if let Err(e) = std::fs::write(&tmp, bytes) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// The git top level of the folder the player was started in (asked once;
/// None outside a repo or without git).
pub fn git_toplevel() -> Option<PathBuf> {
    static TOP: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    TOP.get_or_init(|| {
        let out = std::process::Command::new("git")
            .args(["rev-parse", "--show-toplevel"])
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        let text = String::from_utf8(out.stdout).ok()?;
        let top = text.trim();
        (out.status.success() && !top.is_empty()).then(|| PathBuf::from(top))
    })
    .clone()
}

/// `$RADIO_HOME/<name>`.
pub fn dir(name: &str) -> PathBuf {
    radio_home().join(name)
}
