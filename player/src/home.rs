//! Where the station keeps its files: `$RADIO_HOME`, default `~/.samurai-radio`.

use std::path::PathBuf;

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

/// Writes `bytes` to `<path>.tmp`, then renames it over `path`, so a reader
/// never sees a half-written file. Creates the parent folder.
pub fn write_atomically(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}
