//! The real TUI when its terminal goes away (a killed tmux session or
//! terminal window) or it is signalled: it quits as q does, within 2 s,
//! with both mpvs stopped and the resume point saved, never left spinning
//! with no parent. Exit 0 means it left through the q path (resume point
//! saved, jingle on air recorded, terminal restored). Silent (--ao null) and offline (a generated tone).

mod common;
use common::{Tui, alive, temp_home, wait_until};
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn home(name: &str) -> PathBuf {
    let dir = temp_home("orphan", name);
    std::fs::create_dir_all(dir.join("config")).unwrap();
    dir
}

/// Starts the TUI and waits until the music plays and both mpvs run.
fn on_air(tui: Tui) -> (Tui, Vec<u32>) {
    assert!(tui.wait_screen("● ON AIR", 20), "{}", tui.screen().text());
    let mut mpvs = vec![];
    assert!(
        wait_until(Duration::from_secs(10), || {
            mpvs = tui.children();
            mpvs.len() >= 2
        }),
        "two mpvs: {mpvs:?}"
    );
    (tui, mpvs)
}

/// The player exits 0 within 2 s of `cause` with no mpv left; returns
/// the bytes it wrote after `cause`.
fn leaves_cleanly(tui: Tui, name: &str, cause: impl FnOnce(&mut Tui)) -> Vec<u8> {
    let (mut tui, mpvs) = on_air(tui);
    let mark = tui.len();
    let asked = Instant::now();
    cause(&mut tui);
    let status = tui.exited(2).unwrap_or_else(|| {
        panic!("{name}: still running after 2 s");
    });
    println!("{name}: exited in {:?} ({status})", asked.elapsed());
    assert!(status.success(), "{name}: the q path, exit 0: {status}");
    assert!(
        wait_until(Duration::from_secs(2), || mpvs.iter().all(|&p| !alive(p))),
        "{name}: an mpv is left: {mpvs:?}"
    );
    println!("{name}: both mpvs gone {mpvs:?}");
    let out = tui.output.lock().unwrap()[mark..].to_vec();
    drop(tui);
    out
}

/// The terminal was put back: alternate screen left, mouse released.
fn restored(out: &[u8]) -> bool {
    let has = |s: &[u8]| out.windows(s.len()).any(|w| w == s);
    has(b"\x1b[?1049l") && has(b"\x1b[?1000l")
}

/// A killed terminal window or tmux session: the pty is the player's
/// controlling terminal, so the hang-up comes with SIGHUP and reads that
/// fail (crossterm alone spun on them at 100% CPU).
#[test]
fn closing_the_controlling_terminal_quits_within_2s_with_no_mpv_left() {
    let home = home("hangup-ctty");
    leaves_cleanly(
        Tui::start_controlling(&home),
        "controlling pty master closed",
        Tui::hang_up,
    );
    std::fs::remove_dir_all(home).unwrap();
}

/// No SIGHUP at all (the pty is not the controlling terminal): end of
/// file on the terminal's input alone is a quit.
#[test]
fn end_of_input_alone_quits_within_2s_with_no_mpv_left() {
    let home = home("hangup-eof");
    leaves_cleanly(
        Tui::start(&home),
        "pty master closed (EOF only)",
        Tui::hang_up,
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn sigterm_quits_cleanly() {
    let home = home("sigterm");
    let out = leaves_cleanly(Tui::start(&home), "SIGTERM", |t| t.signal(libc::SIGTERM));
    assert!(restored(&out), "terminal restored");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn sighup_quits_cleanly() {
    let home = home("sighup");
    let out = leaves_cleanly(Tui::start(&home), "SIGHUP", |t| t.signal(libc::SIGHUP));
    assert!(restored(&out), "terminal restored");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn sigint_quits_cleanly() {
    let home = home("sigint");
    let out = leaves_cleanly(Tui::start(&home), "SIGINT", |t| t.signal(libc::SIGINT));
    assert!(restored(&out), "terminal restored");
    std::fs::remove_dir_all(home).unwrap();
}
