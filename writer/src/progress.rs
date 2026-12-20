//! W1: the JSON-lines protocol of the generating commands (`--json-progress`, alias `--json`),
//! the exit codes, and the cancel flag (SIGTERM / SIGINT).
//!
//! With `--json-progress` stdout carries only JSON lines:
//! - zero or more `{"event":"progress","stage":"collect|prompt|claude|check|write","t":1.23,
//!   "elapsed_ms":1230,"detail":"..."}`,
//! - then exactly one `{"event":"done", ...payload}` or
//!   `{"event":"error","code":"...","message":"..."}`.
//!
//! Human logs always go to stderr. Without the flag nothing here prints to stdout.

use serde_json::{Value, json};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

/// Exit codes of every command (documented in `radio-writer --help` and CHECKPOINT.md).
pub mod exit {
    pub const OK: i32 = 0;
    /// Any other failure (bad config file, git error, write error).
    pub const ERROR: i32 = 1;
    /// SIGTERM / SIGINT: the claude process group was killed and nothing was written.
    pub const CANCELLED: i32 = 2;
    /// Something named on the command line does not exist (an unknown --since-commit, no repo
    /// for the weather).
    pub const NOT_FOUND: i32 = 3;
    /// `polish` only: no usable model (local model missing, Claude missing, failing, timed out, or
    /// templates by configuration).
    pub const NO_CLAUDE: i32 = 4;
    /// `polish` only: Claude answered, but not with the asked JSON.
    pub const MALFORMED: i32 = 5;
    /// Bad command line (unknown flag, missing value).
    pub const USAGE: i32 = 64;
}

static JSON: AtomicBool = AtomicBool::new(false);
static START: OnceLock<Instant> = OnceLock::new();
static CANCEL: OnceLock<Arc<AtomicBool>> = OnceLock::new();

/// The pipeline stages, in order.
pub const STAGES: [&str; 5] = ["collect", "prompt", "claude", "check", "write"];

/// Start the clock; with `json` the progress lines go to stdout.
pub fn init(json: bool) {
    let _ = START.set(Instant::now());
    JSON.store(json, Ordering::SeqCst);
}

pub fn json() -> bool {
    JSON.load(Ordering::SeqCst)
}

fn elapsed_ms() -> u128 {
    START.get_or_init(Instant::now).elapsed().as_millis()
}

fn line(v: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

/// One progress line (JSON mode only).
pub fn stage(stage: &str, detail: &str) {
    if !json() {
        return;
    }
    let ms = elapsed_ms();
    line(&json!({
        "event": "progress",
        "stage": stage,
        "t": (ms as f64 / 1000.0 * 100.0).round() / 100.0,
        "elapsed_ms": ms as u64,
        "detail": detail,
    }));
}

/// The final `done` line: `payload` (an object) plus `"event":"done"` and `elapsed_ms`.
pub fn done(payload: Value) {
    if !json() {
        return;
    }
    let mut v = json!({"event": "done"});
    if let (Some(m), Value::Object(p)) = (v.as_object_mut(), payload) {
        m.extend(p);
        m.insert("elapsed_ms".into(), json!(elapsed_ms() as u64));
    }
    line(&v);
}

/// The final `error` line (JSON mode), or `error: <message>` on stderr; then exit.
pub fn fail(code: &str, message: &str, status: i32) -> ! {
    if json() {
        line(&json!({"event": "error", "code": code, "message": message}));
    }
    eprintln!("error: {message}");
    std::process::exit(status)
}

/// Exit 2 with `{"event":"error","code":"cancelled"}`.
pub fn cancelled() -> ! {
    fail(
        "cancelled",
        "cancelled (SIGTERM): nothing written",
        exit::CANCELLED,
    )
}

/// The process-wide cancel flag, set by SIGTERM / SIGINT once [`install_signals`] ran.
pub fn cancel_flag() -> Arc<AtomicBool> {
    CANCEL
        .get_or_init(|| Arc::new(AtomicBool::new(false)))
        .clone()
}

pub fn is_cancelled() -> bool {
    CANCEL.get().is_some_and(|c| c.load(Ordering::SeqCst))
}

/// SIGTERM / SIGINT set the cancel flag instead of killing the process at once, so a running
/// `claude` group is killed by us (it runs in its own process group, out of reach of a signal
/// sent to ours) and no half-made file is left. A second signal ends the process at once.
pub fn install_signals() -> anyhow::Result<Arc<AtomicBool>> {
    let flag = cancel_flag();
    for sig in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        signal_hook::flag::register_conditional_shutdown(sig, 1, flag.clone())?;
        signal_hook::flag::register(sig, flag.clone())?;
    }
    Ok(flag)
}

/// Exit 2 when a cancel came in (call before writing anything).
pub fn check_cancel() {
    if is_cancelled() {
        cancelled();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn stages_are_in_pipeline_order() {
        assert_eq!(
            super::STAGES,
            ["collect", "prompt", "claude", "check", "write"]
        );
    }
}
