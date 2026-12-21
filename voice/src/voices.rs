//! Station voices: every `station-<NAME>.wav` + `station-<NAME>.txt` pair in the reference folder
//! (`render::ref_dir()`) is a choice for the `voice` setting. A new voice (say a female station
//! voice `station-F1`) is added by dropping its two files there; no code change.

use std::path::Path;

/// Shipped voices, used when the reference folder cannot be read (so the descriptor stays valid).
pub const FALLBACK: &[&str] = &["C", "B", "D", "G"];

/// The default station voice: Buster's (the VM1 pick). B stays a choice.
pub const DEFAULT: &str = "C";

/// A usable voice name: 1-32 chars of `A-Z a-z 0-9 _ -` (it becomes part of a file name and a
/// TOML value, so nothing else).
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Voice names with both files present in `dir`: the default first, the rest sorted.
/// Empty when the folder cannot be read or holds no complete pair.
pub fn scan(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let file = e.file_name().into_string().ok()?;
            let name = file.strip_prefix("station-")?.strip_suffix(".wav")?;
            (valid_name(name) && dir.join(format!("station-{name}.txt")).is_file())
                .then(|| name.to_string())
        })
        .collect();
    names.sort_by(|a, b| (a != DEFAULT, a).cmp(&(b != DEFAULT, b)));
    names
}

/// The `voice` choices right now: a scan of the reference folder, or `FALLBACK`.
pub fn available() -> Vec<String> {
    let found = scan(&crate::render::ref_dir());
    if found.is_empty() {
        FALLBACK.iter().map(|s| s.to_string()).collect()
    } else {
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_finds_complete_pairs_default_first() {
        let dir = std::env::temp_dir().join(format!("rv-voices-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(scan(&dir).is_empty());
        for f in [
            "station-D.wav",
            "station-D.txt",
            "station-B.wav",
            "station-B.txt",
            "station-C.wav",
            "station-C.txt",
            "station-F1.wav",
            "station-F1.txt",
            "station-A.wav",
            "station-A.txt",
            "station-nopair.wav", // no transcript: skipped
            "station-x y.wav",    // bad name: skipped
            "station-x y.txt",
            "station-.wav", // empty name: skipped
            "station-.txt",
            "README.md",
            "other-C.wav",
        ] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        assert_eq!(scan(&dir), ["C", "A", "B", "D", "F1"]);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(scan(&dir).is_empty());
    }

    #[test]
    fn shipped_refs_are_found() {
        let found = scan(&Path::new(env!("CARGO_MANIFEST_DIR")).join("ref"));
        assert_eq!(found[0], DEFAULT);
        assert!(
            ["B", "D", "G"].iter().all(|w| found.iter().any(|v| v == w)),
            "{found:?}"
        );
    }

    #[test]
    fn names() {
        assert!(valid_name("F1") && valid_name("night_owl-2"));
        assert!(
            !valid_name("")
                && !valid_name("a/b")
                && !valid_name("é")
                && !valid_name(&"a".repeat(33))
        );
    }
}
