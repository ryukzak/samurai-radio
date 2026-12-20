//! L4: which backends can write the words right now, and the fallback when the default one, the
//! local model, cannot.
//!
//! - **Before a run** ([`super::chain`]): a local model that is not in this build, unknown, or
//!   whose file is missing is left out of the chain; the next backend writes (with no fallback
//!   set: a signed-in Claude CLI, else the templates). One clear line says so, once per run
//!   ([`note_once`]): "local model missing: ~/.samurai-radio/models/llm/...gguf (get it, 2.33 GiB:
//!   radio-writer models download qwen3-4b); using Claude".
//! - **During a run**: when `llm-serve` cannot start, exits, or times out, the local model is
//!   switched off for the rest of this process ([`after_local_error`]); every later jingle goes
//!   straight to the next backend instead of waiting out another timeout. A restart of the worker
//!   tries the local model again.
//! - **Claude is ready** when its binary is found (on `PATH`, or `$RADIO_WRITER_CLAUDE`) and
//!   `claude auth status` says it is signed in ([`claude_ready`]); asked once per process, and
//!   only when the implicit Claude fallback is about to be used.

use super::LlmCfg;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Why the local model cannot run here (`None`: it can): switched off for this run, not in this
/// build, an unknown model, or its file missing (with how to get it).
pub fn local_missing(cfg: &LlmCfg) -> Option<String> {
    if let Some(why) = local_down() {
        return Some(why);
    }
    if !super::local::BUILT {
        return Some("local model not in this build (built without the local-llm feature)".into());
    }
    let p = match super::local::model_path(&cfg.model) {
        Ok(p) => p,
        Err(e) => return Some(format!("local model: {e}")),
    };
    if p.is_file() {
        return None;
    }
    Some(format!(
        "local model missing: {} ({})",
        crate::cfgfile::tilde(&p),
        get_it(&cfg.model)
    ))
}

/// How to get a missing model: the download command (with its size) for a known one.
pub fn get_it(model: &str) -> String {
    match super::models::pin(model) {
        Some(p) if !model.trim().ends_with(".gguf") && !model.contains('/') => format!(
            "get it, {}: {} models download {}",
            super::models::gib(p.bytes),
            writer_cmd(),
            p.name
        ),
        _ => "put the .gguf there, or set [writer.llm] model".into(),
    }
}

/// How to run this writer from a shell: `radio-writer` when that is what PATH finds, else its
/// full path (a Homebrew install keeps it in libexec, off PATH).
fn writer_cmd() -> String {
    let Ok(exe) = std::env::current_exe() else {
        return "radio-writer".into();
    };
    if exe.file_name().is_none_or(|n| n != "radio-writer") {
        return "radio-writer".into();
    }
    let on_path = find(
        OsStr::new("radio-writer"),
        std::env::var_os("PATH").as_deref(),
    );
    match on_path {
        Some(p) if same_file(&p, &exe) => "radio-writer".into(),
        _ => crate::cfgfile::tilde(&exe),
    }
}

fn same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// `bin` as a program: a path (with a `/`) when it exists, else the first match in `path`.
pub fn find(bin: &OsStr, path: Option<&OsStr>) -> Option<PathBuf> {
    let b = PathBuf::from(bin);
    if bin.as_encoded_bytes().contains(&b'/') {
        return b.is_file().then_some(b);
    }
    std::env::split_paths(path?)
        .map(|d| d.join(bin))
        .find(|p| p.is_file())
}

/// Whether `bin` (looked up in `path`) is a Claude CLI that is signed in: `<bin> auth status`
/// within 10 s, its JSON `loggedIn` (or, without JSON, its exit status). The output is never
/// logged (it names the account).
pub fn claude_ready(bin: &str, path: Option<&OsStr>) -> bool {
    let Some(exe) = find(OsStr::new(bin), path) else {
        return false;
    };
    let Ok(mut child) = Command::new(&exe)
        .args(["auth", "status"])
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < Duration::from_secs(10) => {
                std::thread::sleep(Duration::from_millis(50))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
    let Ok(out) = child.wait_with_output() else {
        return false;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    match serde_json::from_str::<serde_json::Value>(text.trim()) {
        Ok(v) => v.get("loggedIn").and_then(|x| x.as_bool()) == Some(true),
        Err(_) => out.status.success(),
    }
}

static READY: Mutex<Option<HashMap<String, bool>>> = Mutex::new(None);

/// [`claude_ready`] on this process's PATH, asked once per binary per process.
pub fn claude_ready_cached(bin: &str) -> bool {
    if let Some(r) = READY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|m| m.get(bin))
    {
        return *r;
    }
    let r = claude_ready(bin, std::env::var_os("PATH").as_deref());
    READY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(bin.to_string(), r);
    r
}

static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Say `msg` once per process (stderr, and a progress line under `--json`); later calls with
/// the same text are silent. The last one is [`last_note`] (the watch worker's status).
pub fn note_once(msg: &str) {
    let mut n = NOTES.lock().unwrap_or_else(|e| e.into_inner());
    if n.iter().any(|m| m == msg) {
        return;
    }
    n.push(msg.to_string());
    drop(n);
    eprintln!("radio-writer: {msg}");
    crate::progress::stage("check", msg);
}

/// The last fallback line of this run, if any.
pub fn last_note() -> Option<String> {
    NOTES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .last()
        .cloned()
}

static DOWN: Mutex<Option<String>> = Mutex::new(None);

/// Why the local model is off for the rest of this run (`None`: it is not).
pub fn local_down() -> Option<String> {
    DOWN.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Whether a local model error means it cannot run at all (start, load, a dead child, a
/// timeout), as opposed to one bad reply or a cancel.
pub fn trips(err: &str) -> bool {
    let e = err.to_ascii_lowercase();
    if e.contains("cancelled") {
        return false;
    }
    [
        "timed out",
        "start ",
        "process exited",
        "does not take requests",
        "file is missing",
        "not in this build",
        "load ",
        "bad model path",
    ]
    .iter()
    .any(|k| e.contains(k))
}

/// After a failed local reply: when it [`trips`], the local model is off for this run (one line).
pub fn after_local_error(err: &anyhow::Error) {
    let e = format!("{err:#}");
    if !trips(&e) {
        return;
    }
    let why = format!(
        "local model off for the rest of this run ({}); the next backend writes the words",
        crate::util::truncate(&crate::util::one_line(&e), 160)
    );
    *DOWN.lock().unwrap_or_else(|e| e.into_inner()) = Some(why.clone());
    note_once(&why);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_path(body: Option<&str>) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        if let Some(b) = body {
            let p = d.path().join("claude");
            std::fs::write(&p, format!("#!/bin/sh\n{b}\n")).unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        d
    }

    /// A fake PATH: a signed-in claude, a signed-out one, a non-JSON one, none at all.
    #[test]
    fn claude_ready_on_a_fake_path() {
        let d = fake_path(Some(
            r#"echo '{"loggedIn": true, "authMethod": "claude.ai"}'"#,
        ));
        assert!(claude_ready("claude", Some(d.path().as_os_str())));
        let d = fake_path(Some(r#"echo '{"loggedIn": false}'; exit 1"#));
        assert!(!claude_ready("claude", Some(d.path().as_os_str())));
        let d = fake_path(Some("echo 'Logged in'"));
        assert!(claude_ready("claude", Some(d.path().as_os_str())));
        let d = fake_path(Some("echo 'Not logged in' >&2; exit 1"));
        assert!(!claude_ready("claude", Some(d.path().as_os_str())));
        let d = fake_path(None);
        assert!(!claude_ready("claude", Some(d.path().as_os_str())));
        assert!(!claude_ready("claude", None));
        assert!(!claude_ready("/nonexistent/claude", None));
    }

    #[test]
    fn what_switches_the_local_model_off() {
        for e in [
            "start /x/radio-writer llm-serve: No such file or directory",
            "the local model timed out after 90 s (load and reply)",
            "the local model process exited (signal: 9)",
            "the local model file is missing: /x.gguf (run: radio-writer models download)",
            "the local model is not in this build (built without the local-llm feature)",
        ] {
            assert!(trips(e), "{e}");
        }
        for e in [
            "cancelled (worker stopping)",
            "the local model's reply was cut at max_tokens = 400",
            "the local model gave an empty reply",
        ] {
            assert!(!trips(e), "{e}");
        }
    }

    #[test]
    fn a_missing_model_says_how_to_get_it() {
        let g = get_it("qwen3-4b");
        assert!(g.starts_with("get it, 2.33 GiB: "), "{g}");
        assert!(g.ends_with(" models download qwen3-4b"), "{g}");
        assert!(get_it("").ends_with("models download qwen3-4b"));
        assert_eq!(
            get_it("/x/m.gguf"),
            "put the .gguf there, or set [writer.llm] model"
        );
        let c = LlmCfg {
            model: "/nonexistent/m.gguf".into(),
            ..Default::default()
        };
        let why = local_missing(&c).unwrap();
        if super::super::local::BUILT && local_down().is_none() {
            assert_eq!(
                why,
                "local model missing: /nonexistent/m.gguf (put the .gguf there, or set [writer.llm] model)"
            );
        }
    }
}
