use std::path::{Path, PathBuf};

/// `$RADIO_HOME`, default `~/.samurai-radio`.
pub fn default_radio_home() -> PathBuf {
    if let Ok(h) = std::env::var("RADIO_HOME") {
        if !h.is_empty() {
            return PathBuf::from(h);
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".samurai-radio")
}

pub fn config_path(home: &Path) -> PathBuf {
    home.join("writer.toml")
}

pub fn db_path(home: &Path) -> PathBuf {
    home.join("writer.db")
}
