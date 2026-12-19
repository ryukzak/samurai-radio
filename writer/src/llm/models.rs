//! L3: the local writer models on disk: `radio-writer models` (list, verify, download) and the
//! `doctor` line.
//!
//! Each known model is pinned: a Hugging Face repo at a fixed revision, one GGUF file, its size
//! and its sha256. A download states its size and the free disk first, refuses when it would
//! leave less than [`MIN_FREE_GB`] free, resumes a `.part` file, checks the sha256, and only
//! then moves the file into place. A verified file gets a `<file>.sha256` stamp (hash, size,
//! mtime), so `doctor` does not hash 2.5 GB each time; a changed file is hashed again.

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// A download must leave at least this much disk free.
pub const MIN_FREE_GB: u64 = 12;

/// One pinned model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pin {
    /// `[writer.llm] model` name.
    pub name: &'static str,
    pub repo: &'static str,
    pub revision: &'static str,
    pub file: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
    /// One line on what it is for.
    pub note: &'static str,
}

/// The known models (the recommended one first).
pub const PINS: &[Pin] = &[
    Pin {
        name: "qwen3-4b",
        // Qwen ships no GGUF of the 2507 instruct release; unsloth's plain Q4_K_M.
        repo: "unsloth/Qwen3-4B-Instruct-2507-GGUF",
        revision: "a06e946bb6b655725eafa393f4a9745d460374c9",
        file: "Qwen3-4B-Instruct-2507-Q4_K_M.gguf",
        sha256: "3605803b982cb64aead44f6c1b2ae36e3acdb41d8e46c8a94c6533bc4c67e597",
        bytes: 2_497_281_120,
        note: "recommended (L2 eval: 100% rubric)",
    },
    Pin {
        name: "qwen3-1.7b",
        repo: "Qwen/Qwen3-1.7B-GGUF",
        revision: "90862c4b9d2787eaed51d12237eafdfe7c5f6077",
        file: "Qwen3-1.7B-Q8_0.gguf",
        sha256: "061b54daade076b5d3362dac252678d17da8c68f07560be70818cace6590cb1a",
        bytes: 1_834_426_016,
        note: "low-RAM option (L2 eval: 88.9%, below the bar)",
    },
];

/// The pin of a model name (case-insensitive; empty = the recommended one).
pub fn pin(name: &str) -> Option<&'static Pin> {
    let n = name.trim();
    let n = if n.is_empty() {
        super::local::DEFAULT_MODEL
    } else {
        n
    };
    PINS.iter().find(|p| p.name.eq_ignore_ascii_case(n))
}

/// `$RADIO_HOME/models/llm` (models follow `$RADIO_HOME`, not `--home`: big and shared).
pub fn dir() -> PathBuf {
    crate::paths::default_radio_home()
        .join("models")
        .join("llm")
}

impl Pin {
    pub fn path(&self) -> PathBuf {
        dir().join(self.file)
    }

    pub fn url(&self) -> String {
        format!(
            "https://huggingface.co/{}/resolve/{}/{}",
            self.repo, self.revision, self.file
        )
    }

    /// "2.33 GiB (2497281120 bytes), unsloth/Qwen3-4B-Instruct-2507-GGUF@a06e946b".
    pub fn size_line(&self) -> String {
        format!(
            "{} ({} bytes), {}@{}",
            gib(self.bytes),
            self.bytes,
            self.repo,
            &self.revision[..8]
        )
    }
}

pub fn gib(b: u64) -> String {
    format!("{:.2} GiB", b as f64 / (1u64 << 30) as f64)
}

/// Free bytes for an unprivileged user on the disk holding `p` (its nearest existing parent).
pub fn free_bytes(p: &Path) -> Result<u64> {
    let mut at = p.to_path_buf();
    while !at.exists() {
        if !at.pop() {
            bail!("no existing parent of {}", p.display());
        }
    }
    let c = std::ffi::CString::new(at.as_os_str().as_encoded_bytes())?;
    // SAFETY: statvfs fills the struct it is given; c is a valid NUL-terminated path.
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        bail!(
            "statvfs {}: {}",
            at.display(),
            std::io::Error::last_os_error()
        );
    }
    Ok(s.f_bavail as u64 * s.f_frsize as u64)
}

/// The state of a model file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Missing,
    /// Present, but not the pinned size (a cut download, another file).
    WrongSize(u64),
    /// Present at the pinned size; the hash not checked (no stamp, `verify` not asked).
    Unverified,
    /// The sha256 matches (checked now, or by a stamp that still fits the file).
    Ok,
    /// The sha256 differs.
    BadHash(String),
}

impl State {
    pub fn ok(&self) -> bool {
        *self == State::Ok
    }

    pub fn describe(&self) -> String {
        match self {
            State::Missing => "missing".into(),
            State::WrongSize(n) => format!("wrong size ({n} bytes)"),
            State::Unverified => "present, sha256 not checked".into(),
            State::Ok => "sha256 ok".into(),
            State::BadHash(h) => format!("sha256 MISMATCH ({})", &h[..16.min(h.len())]),
        }
    }
}

fn stamp_path(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".sha256");
    PathBuf::from(s)
}

/// "sha size mtime" of a file, for the stamp.
fn stamp_of(p: &Path, sha: &str) -> Result<String> {
    let m = std::fs::metadata(p)?;
    let mtime = m
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Ok(format!("{sha} {} {mtime}\n", m.len()))
}

/// The sha256 of a file, hex.
pub fn sha256_file(p: &Path) -> Result<String> {
    let mut f = std::fs::File::open(p).with_context(|| format!("open {}", p.display()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The state of `pin`'s file at `path`: `hash` = check the sha256 when no stamp fits.
pub fn state_at(pin: &Pin, path: &Path, hash: bool) -> State {
    let Ok(m) = std::fs::metadata(path) else {
        return State::Missing;
    };
    if m.len() != pin.bytes {
        return State::WrongSize(m.len());
    }
    let stamp = stamp_path(path);
    if let (Ok(have), Ok(want)) = (std::fs::read_to_string(&stamp), stamp_of(path, pin.sha256))
        && have == want
    {
        return State::Ok;
    }
    if !hash {
        return State::Unverified;
    }
    match sha256_file(path) {
        Ok(h) if h == pin.sha256 => {
            if let Ok(s) = stamp_of(path, &h) {
                let _ = crate::util::write_atomic(&stamp, s.as_bytes());
            }
            State::Ok
        }
        Ok(h) => State::BadHash(h),
        Err(_) => State::Missing,
    }
}

/// The state of a pinned model in `$RADIO_HOME/models/llm`.
pub fn state(pin: &Pin, hash: bool) -> State {
    state_at(pin, &pin.path(), hash)
}

/// Download `pin` into `dest_dir` (resuming a `.part`), check its sha256, move it into place.
/// `say` gets the human lines (size, free disk, progress, result).
pub fn download(pin: &Pin, dest_dir: &Path, say: &mut dyn FnMut(&str)) -> Result<PathBuf> {
    let out = dest_dir.join(pin.file);
    if state_at(pin, &out, true).ok() {
        say(&format!("have {} (sha256 ok)", out.display()));
        return Ok(out);
    }
    std::fs::create_dir_all(dest_dir).with_context(|| format!("create {}", dest_dir.display()))?;
    let part = dest_dir.join(format!("{}.part", pin.file));
    let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    let need = pin.bytes.saturating_sub(have);
    let free = free_bytes(dest_dir)?;
    say(&format!(
        "download {}: {}; {} still to fetch; disk free {}",
        pin.name,
        pin.size_line(),
        gib(need),
        gib(free)
    ));
    let floor = MIN_FREE_GB << 30;
    if free.saturating_sub(need) < floor {
        bail!(
            "refusing: the download would leave {} free, under {MIN_FREE_GB} GB",
            gib(free.saturating_sub(need))
        );
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(30))
        .timeout_read(std::time::Duration::from_secs(120))
        .build();
    let mut req = agent.get(&pin.url());
    if have > 0 && have < pin.bytes {
        req = req.set("Range", &format!("bytes={have}-"));
    }
    let resp = req.call().with_context(|| format!("GET {}", pin.url()))?;
    let resumed = resp.status() == 206;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(resumed)
        .truncate(!resumed)
        .open(&part)
        .with_context(|| format!("open {}", part.display()))?;
    let mut done = if resumed { have } else { 0 };
    if resumed {
        say(&format!("resuming at {}", gib(have)));
    }
    let mut r = resp.into_reader();
    let mut buf = vec![0u8; 1 << 20];
    let mut next_report = done + pin.bytes / 10;
    let t = std::time::Instant::now();
    loop {
        let n = r
            .read(&mut buf)
            .context("download interrupted (run again to resume)")?;
        if n == 0 {
            break;
        }
        f.write_all(&buf[..n])?;
        done += n as u64;
        if done >= next_report {
            say(&format!(
                "  {:>3}%  {} of {}  {:.1} MB/s",
                done * 100 / pin.bytes.max(1),
                gib(done),
                gib(pin.bytes),
                (done - if resumed { have } else { 0 }) as f64
                    / 1e6
                    / t.elapsed().as_secs_f64().max(0.001)
            ));
            next_report += pin.bytes / 10;
        }
    }
    f.sync_all()?;
    drop(f);
    let got = sha256_file(&part)?;
    if got != pin.sha256 {
        bail!(
            "sha256 mismatch: got {got}, want {} (kept {}; delete it to start over)",
            pin.sha256,
            part.display()
        );
    }
    std::fs::rename(&part, &out)?;
    if let Ok(s) = stamp_of(&out, &got) {
        let _ = crate::util::write_atomic(&stamp_path(&out), s.as_bytes());
    }
    say(&format!(
        "ok {} ({}); sha256 {got}; disk free now {}",
        out.display(),
        gib(pin.bytes),
        gib(free_bytes(dest_dir).unwrap_or(0))
    ));
    Ok(out)
}

/// The `doctor` line for the local model: (ok, text). Whether the backend is used, which model,
/// whether its file is there and its sha256 matches, the build, and the free memory needed.
pub fn doctor_line(cfg: &super::LlmCfg, backend: super::Backend, hash: bool) -> (bool, String) {
    let used = backend == super::Backend::Local || cfg.fallback.contains(&super::Backend::Local);
    let model = if cfg.model.is_empty() {
        super::local::DEFAULT_MODEL.to_string()
    } else {
        cfg.model.clone()
    };
    let built = super::local::BUILT;
    let path = super::local::model_path(&model);
    let (file_ok, what) = match (&path, pin(&model)) {
        (Err(e), _) => (false, e.clone()),
        (Ok(p), Some(pn)) => {
            let s = state_at(pn, p, hash);
            (
                s.ok(),
                format!("{} {}", crate::cfgfile::tilde(p), s.describe()),
            )
        }
        (Ok(p), None) => (
            p.exists(),
            format!(
                "{} {}",
                crate::cfgfile::tilde(p),
                if p.exists() {
                    "present (not pinned: no sha256)"
                } else {
                    "missing"
                }
            ),
        ),
    };
    let role = if backend == super::Backend::Local {
        "backend".to_string()
    } else if used {
        "fallback".to_string()
    } else {
        format!("not used (backend {})", backend.as_str())
    };
    let ok = !used || (built && file_ok);
    let mut text = format!("{model}: {role}; {what}");
    if !built {
        text.push_str("; this build has no local-llm");
    }
    if used && !file_ok {
        text.push_str(&format!("; fix: radio-writer models download {model}"));
    }
    (ok, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_match_the_model_names() {
        for (n, f) in super::super::local::MODELS {
            let p = pin(n).unwrap();
            assert_eq!(p.file, *f);
            assert_eq!(p.sha256.len(), 64);
            assert_eq!(p.revision.len(), 40);
        }
        assert_eq!(pin("").unwrap().name, "qwen3-4b");
        assert_eq!(pin("Qwen3-4B").unwrap().name, "qwen3-4b");
        assert!(pin("gpt").is_none());
        assert!(
            pin("qwen3-4b")
                .unwrap()
                .size_line()
                .starts_with("2.33 GiB (2497281120 bytes), unsloth/")
        );
    }

    #[test]
    fn state_and_stamp() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("m.gguf");
        let body = b"hello model";
        let sha = {
            let mut h = Sha256::new();
            h.update(body);
            h.finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        let sha: &'static str = Box::leak(sha.into_boxed_str());
        let pin = Pin {
            name: "t",
            repo: "r/r",
            revision: "0123456789012345678901234567890123456789",
            file: "m.gguf",
            sha256: sha,
            bytes: body.len() as u64,
            note: "",
        };
        assert_eq!(state_at(&pin, &p, true), State::Missing);
        std::fs::write(&p, b"short").unwrap();
        assert_eq!(state_at(&pin, &p, true), State::WrongSize(5));
        std::fs::write(&p, body).unwrap();
        assert_eq!(state_at(&pin, &p, false), State::Unverified);
        assert_eq!(state_at(&pin, &p, true), State::Ok);
        // The stamp now answers without hashing.
        assert!(stamp_path(&p).exists());
        assert_eq!(state_at(&pin, &p, false), State::Ok);
        // Same size, other bytes: the stamp no longer fits (mtime), the hash says so.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(&p, b"hello MODEL").unwrap();
        assert!(matches!(state_at(&pin, &p, true), State::BadHash(_)));
    }

    /// A download that would leave under 12 GB free is refused before any byte is fetched.
    #[test]
    fn a_download_too_big_for_the_disk_is_refused() {
        let pin = Pin {
            name: "huge",
            repo: "x/y",
            revision: "0123456789012345678901234567890123456789",
            file: "huge.gguf",
            sha256: "00",
            bytes: 1 << 52,
            note: "",
        };
        let d = tempfile::tempdir().unwrap();
        let mut lines = vec![];
        let e = download(&pin, d.path(), &mut |l| lines.push(l.to_string())).unwrap_err();
        assert!(e.to_string().starts_with("refusing"), "{e}");
        assert!(lines[0].contains("disk free"), "{lines:?}");
        assert!(!d.path().join("huge.gguf.part").exists());
    }

    #[test]
    fn free_space_is_known() {
        assert!(free_bytes(Path::new("/nonexistent/deeper/x")).unwrap() > 0);
    }

    #[test]
    fn doctor_line_says_backend_and_file() {
        use super::super::{Backend, LlmCfg};
        let cfg = LlmCfg {
            model: "/nonexistent/x.gguf".into(),
            ..Default::default()
        };
        let (ok, t) = doctor_line(&cfg, Backend::Claude, false);
        assert!(ok, "{t}");
        assert!(t.contains("not used (backend claude)"), "{t}");
        let (ok, t) = doctor_line(&cfg, Backend::Local, false);
        assert!(!ok, "{t}");
        assert!(
            t.contains("backend") && t.contains("missing") && t.contains("fix:"),
            "{t}"
        );
    }

    /// The real download path on a small pinned file (network; `cargo test -- --ignored`):
    /// a fresh fetch, then a resume from a cut `.part`, both checked by sha256.
    #[test]
    #[ignore]
    fn downloads_and_resumes_a_small_pinned_file() {
        let pin = Pin {
            name: "readme",
            repo: "unsloth/Qwen3-4B-Instruct-2507-GGUF",
            revision: "a06e946bb6b655725eafa393f4a9745d460374c9",
            file: "README.md",
            sha256: "c18c2d01645e709fcc0bfd593291d3dc43e51873f5af170a082c36ccd95988c3",
            bytes: 11207,
            note: "",
        };
        let d = tempfile::tempdir().unwrap();
        let mut lines = vec![];
        let p = download(&pin, d.path(), &mut |l| lines.push(l.to_string())).unwrap();
        assert_eq!(state_at(&pin, &p, true), State::Ok);
        assert!(lines[0].contains("11207 bytes"), "{lines:?}");
        let body = std::fs::read(&p).unwrap();
        std::fs::remove_file(&p).unwrap();
        std::fs::write(d.path().join("README.md.part"), &body[..5000]).unwrap();
        let mut lines = vec![];
        let p = download(&pin, d.path(), &mut |l| lines.push(l.to_string())).unwrap();
        assert!(lines.iter().any(|l| l.contains("resuming")), "{lines:?}");
        assert_eq!(std::fs::read(&p).unwrap(), body);
    }
}
