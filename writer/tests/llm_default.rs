//! L4: the local model is the default writer; when its file is missing the words fall back to a
//! signed-in Claude CLI, else the templates, with one line that says so and how to get the model.
//! End to end against the built binary with a throwaway `$RADIO_HOME` (so no model file) and a
//! fake PATH (a stub `claude`, never the real CLI; no real model is ever loaded).

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_radio-writer");

fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-l4")
        .join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A stub `claude` in `<t>/bin`: `auth status` answers `signed_in`; a prompt gets a reply and
/// logs "asked".
fn stub(t: &Path, signed_in: bool) -> PathBuf {
    let bin = t.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let reply = serde_json::json!({"type": "result", "is_error": false,
        "result": "{\"text\": \"Flash! The station has news this afternoon. Back to the music!\", \"title\": \"Station news\"}"});
    std::fs::write(
        bin.join("claude"),
        format!(
            "#!/bin/sh\nif [ \"$1\" = auth ]; then echo '{{\"loggedIn\": {signed_in}}}'; exit 0; fi\necho asked >> '{}'\ncat <<'EOF'\n{reply}\nEOF\n",
            t.join("asked.log").display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(bin.join("claude"), std::fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

/// `radio-writer intro --json` with only `path_dir` (plus the system dirs) on PATH, and
/// `$RADIO_HOME` = the throwaway home (no models there).
fn intro(t: &Path, path_dir: &Path, config: &str) -> Output {
    let home = t.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.toml"), config).unwrap();
    let out = t.join("out");
    Command::new(BIN)
        .arg("--home")
        .arg(&home)
        .args(["intro", "--out-dir", out.to_str().unwrap(), "--json"])
        .env("RADIO_HOME", &home)
        .env_remove("RADIO_WRITER_CLAUDE")
        .env_remove("RADIO_WRITER_BACKEND")
        .env("RADIO_WRITER_GH", "/nonexistent/gh")
        .env("RADIO_WRITER_FAKE_CALENDAR", "off")
        .env("PATH", format!("{}:/usr/bin:/bin", path_dir.display()))
        .output()
        .unwrap()
}

fn done(o: &Output) -> Value {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let s = String::from_utf8_lossy(&o.stdout);
    let last = s.lines().last().expect("no JSON line");
    let v: Value = serde_json::from_str(last).unwrap();
    assert_eq!(v["event"], "done", "{v}");
    v
}

// The fallback line: "local model missing: <file> ..." in a build with the local model, or "local
// model not in this build ..." where the local-llm deps are compiled out (Linux CI, --no-default-features).
const MISSING: &str = "local model missing: ";
const NOT_BUILT: &str = "local model not in this build";
fn is_fallback(l: &str) -> bool {
    l.contains(MISSING) || l.contains(NOT_BUILT)
}
fn fallbacks(s: &str) -> usize {
    s.matches(MISSING).count() + s.matches(NOT_BUILT).count()
}

#[test]
fn unset_backend_with_no_model_falls_back_to_claude_then_templates() {
    let config = "[writer]\nlanguages = \"\"\n";
    // A signed-in claude on PATH: Claude writes, one line says why and how to get the model.
    let t = dir("claude");
    let bin = stub(&t, true);
    let o = intro(&t, &bin, config);
    let d = done(&o);
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(d["origin"], "claude", "{d}\n{err}");
    let line = err
        .lines()
        .find(|l| is_fallback(l))
        .unwrap_or_else(|| panic!("no fallback line: {err}"));
    if line.contains(MISSING) {
        assert!(
            line.contains("Qwen3-4B-Instruct-2507-Q4_K_M.gguf"),
            "{line}"
        );
        assert!(
            line.contains("(get it, 2.33 GiB: ") && line.contains(" models download qwen3-4b)"),
            "{line}"
        );
    }
    assert!(line.ends_with("; using Claude"), "{line}");
    assert_eq!(fallbacks(&err), 1, "once per run: {err}");
    assert!(t.join("asked.log").exists());
    // The same line is a progress event under --json.
    assert!(fallbacks(&String::from_utf8_lossy(&o.stdout)) > 0);

    // A claude that is not signed in: the templates, never asked.
    let t = dir("signed-out");
    let bin = stub(&t, false);
    let o = intro(&t, &bin, config);
    let d = done(&o);
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(d["origin"], "template", "{d}\n{err}");
    assert!(
        err.contains("; using the templates (no signed-in Claude CLI)"),
        "{err}"
    );
    assert!(!t.join("asked.log").exists(), "claude was asked");

    // No claude on PATH at all: the templates.
    let t = dir("no-claude");
    let empty = t.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let d = done(&intro(&t, &empty, config));
    assert_eq!(d["origin"], "template");
}

#[test]
fn explicit_choices_still_win() {
    // use_claude = true (the old switch, written): claude, no local model asked, no line.
    let t = dir("use-claude");
    let bin = stub(&t, true);
    let o = intro(&t, &bin, "[writer]\nlanguages = \"\"\nuse_claude = true\n");
    assert_eq!(done(&o)["origin"], "claude");
    assert!(fallbacks(&String::from_utf8_lossy(&o.stderr)) == 0);
    // use_claude = false: templates.
    let t = dir("use-claude-false");
    let bin = stub(&t, true);
    let d = done(&intro(
        &t,
        &bin,
        "[writer]\nlanguages = \"\"\nuse_claude = false\n",
    ));
    assert_eq!(
        (d["origin"].as_str(), d["fallback_reason"].as_str()),
        (Some("template"), Some("use_claude = false"))
    );
    assert!(!t.join("asked.log").exists());
    // backend = template wins over use_claude = true.
    let t = dir("backend-template");
    let bin = stub(&t, true);
    let d = done(&intro(
        &t,
        &bin,
        "[writer]\nlanguages = \"\"\nuse_claude = true\n[writer.llm]\nbackend = \"template\"\n",
    ));
    assert_eq!(d["fallback_reason"], "llm backend = template");
    // backend = local with fallback = template: the templates, the line says so.
    let t = dir("local-then-template");
    let bin = stub(&t, true);
    let o = intro(
        &t,
        &bin,
        "[writer]\nlanguages = \"\"\n[writer.llm]\nbackend = \"local\"\nfallback = [\"template\"]\n",
    );
    assert_eq!(done(&o)["origin"], "template");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.lines()
            .any(|l| is_fallback(l) && l.ends_with("; using the templates")),
        "{err}"
    );
    assert!(!t.join("asked.log").exists());
}

/// `doctor` names the chain and the fallback.
#[test]
fn doctor_shows_the_default_chain() {
    let t = dir("doctor");
    let bin = stub(&t, true);
    let home = t.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let o = Command::new(BIN)
        .arg("--home")
        .arg(&home)
        .arg("doctor")
        .env("RADIO_HOME", &home)
        .env_remove("RADIO_WRITER_CLAUDE")
        .env_remove("RADIO_WRITER_BACKEND")
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .output()
        .unwrap();
    let s = String::from_utf8_lossy(&o.stdout);
    assert!(
        s.contains("words by       local, claude (if the local model is missing and it is signed in) (then the templates)"),
        "{s}"
    );
    assert!(fallbacks(&s) > 0, "{s}");
}
