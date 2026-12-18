//! Clean shutdown for `render`, `preview` and `watch`: SIGINT/SIGTERM/SIGHUP set a flag; a guard
//! thread notices it, kills the running ffmpeg, runs the caller's cleanup and exits. The model
//! call itself cannot be interrupted, so exiting from the guard thread is the only way to stop
//! promptly mid-render. Every output is written as `.tmp` + rename, so the cleanup only has to
//! remove `.tmp` files.

use anyhow::{Context, Result};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

static SIGNAL: AtomicI32 = AtomicI32::new(0);
/// pid of the ffmpeg we are waiting on (0 = none).
static CHILD: AtomicI32 = AtomicI32::new(0);

extern "C" fn on_signal(sig: libc::c_int) {
    SIGNAL.store(sig, Ordering::SeqCst);
}

pub fn received() -> i32 {
    SIGNAL.load(Ordering::SeqCst)
}

/// Install the handlers and start the guard thread. `tick` runs about every `tick_every`
/// (status heartbeats); `on_stop(signal)` runs once a signal arrives, then the process exits
/// with `exit_code(signal)`.
pub fn guard(
    tick_every: Duration,
    mut tick: impl FnMut() + Send + 'static,
    on_stop: impl FnOnce(i32) + Send + 'static,
    exit_code: fn(i32) -> i32,
) {
    for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        let handler: extern "C" fn(libc::c_int) = on_signal;
        // SAFETY: the handler only performs an atomic store, which is async-signal-safe.
        unsafe { libc::signal(sig, handler as libc::sighandler_t) };
    }
    std::thread::spawn(move || {
        let mut last = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(50));
            let sig = received();
            if sig != 0 {
                let pid = CHILD.load(Ordering::SeqCst);
                if pid > 0 {
                    // SAFETY: plain kill(2) of our own child.
                    unsafe { libc::kill(pid, libc::SIGKILL) };
                }
                on_stop(sig);
                std::process::exit(exit_code(sig));
            }
            if last.elapsed() >= tick_every {
                last = Instant::now();
                tick();
            }
        }
    });
}

/// Run ffmpeg (or another tool) with captured output, registered so the guard can kill it.
pub fn run(cmd: &mut Command) -> Result<Output> {
    let child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("failed to start {:?} (is it on PATH?)", cmd.get_program()))?;
    CHILD.store(child.id() as i32, Ordering::SeqCst);
    let out = child.wait_with_output();
    CHILD.store(0, Ordering::SeqCst);
    Ok(out?)
}

pub fn check(out: &Output, what: &str) -> Result<()> {
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("{what} failed ({}): {}", fmt_status(out.status), err.trim());
    }
    Ok(())
}

fn fmt_status(s: ExitStatus) -> String {
    s.to_string()
}
