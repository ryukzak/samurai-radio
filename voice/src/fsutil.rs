//! Atomic writes (contracts/README.md "Atomic writes"): write to `<name>.<pid>.<n>.tmp` in the
//! same folder, then rename over `<name>`. The tmp name is per process and per write, so two
//! writers (two threads, the TUI and the worker) never share a tmp file. Readers skip `*.tmp`.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static SEQ: AtomicU64 = AtomicU64::new(0);

/// `dir/out.wav` -> `dir/out.wav.<pid>.<n>.tmp`, a fresh name on every call.
pub fn tmp_path(p: &Path) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let mut s = p.as_os_str().to_owned();
    s.push(format!(".{}.{n}.tmp", std::process::id()));
    PathBuf::from(s)
}

/// Whether `file_name` is one of this process's tmp files for `name` (`<name>.<our pid>.<n>.tmp`).
pub fn is_own_tmp(file_name: &str, name: &str) -> bool {
    let Some(rest) = file_name
        .strip_prefix(name)
        .and_then(|r| r.strip_prefix(&format!(".{}.", std::process::id())))
        .and_then(|r| r.strip_suffix(".tmp"))
    else {
        return false;
    };
    !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())
}

/// Remove this process's tmp files for each of `names` in `dir` (used on failure and shutdown).
pub fn remove_own_tmps(dir: &Path, names: &[String]) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let f = e.file_name();
        let f = f.to_string_lossy();
        if names.iter().any(|n| is_own_tmp(&f, n)) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Write `bytes` to `path` atomically (tmp + rename); the tmp file is removed on failure.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = tmp_path(path);
    let r = std::fs::write(&tmp, bytes)
        .with_context(|| format!("writing {}", tmp.display()))
        .and_then(|_| {
            std::fs::rename(&tmp, path).with_context(|| format!("renaming {}", tmp.display()))
        });
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// Fill `path` atomically with whatever `write(tmp)` puts into the tmp file; the tmp file is
/// removed when `write` or the rename fails.
pub fn replace_with(path: &Path, write: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let tmp = tmp_path(path);
    let r = write(&tmp).and_then(|_| {
        std::fs::rename(&tmp, path).with_context(|| format!("renaming {}", tmp.display()))
    });
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tmp_names_are_per_process_and_per_write() {
        let p = Path::new("/a/b/out.wav");
        let (a, b) = (tmp_path(p), tmp_path(p));
        assert_ne!(a, b);
        let pid = std::process::id();
        for t in [&a, &b] {
            let name = t.file_name().unwrap().to_string_lossy().into_owned();
            assert!(name.starts_with(&format!("out.wav.{pid}.")), "{name}");
            assert!(name.ends_with(".tmp"), "{name}");
            assert!(is_own_tmp(&name, "out.wav"), "{name}");
            assert_eq!(t.parent(), p.parent());
        }
        assert!(!is_own_tmp("out.wav.tmp", "out.wav"));
        assert!(!is_own_tmp(
            &format!("out.wav.{}.3.tmp", pid + 1),
            "out.wav"
        ));
        assert!(!is_own_tmp(&format!("out.wav.{pid}..tmp"), "out.wav"));
        assert!(!is_own_tmp(&format!("other.wav.{pid}.3.tmp"), "out.wav"));
    }

    #[test]
    fn write_atomic_and_cleanup() {
        let dir = std::env::temp_dir().join(format!("rv-fsutil-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("x.json");
        write_atomic(&p, b"one").unwrap();
        write_atomic(&p, b"two").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
        let failed = replace_with(&p, |t| {
            std::fs::write(t, b"half")?;
            anyhow::bail!("boom")
        });
        assert!(failed.is_err());
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
        // A stray tmp of ours and someone else's: only ours is removed.
        let ours = tmp_path(&p);
        std::fs::write(&ours, b"").unwrap();
        let theirs = dir.join(format!("x.json.{}.0.tmp", std::process::id() + 1));
        std::fs::write(&theirs, b"").unwrap();
        remove_own_tmps(&dir, &["x.json".to_string()]);
        assert!(!ours.exists());
        assert!(theirs.exists());
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
