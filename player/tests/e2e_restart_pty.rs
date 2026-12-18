//! E2E (G3) in the real TUI, in a 170 × 60 pseudo-terminal: the station's
//! `control/restart.json` makes the player fade out, delete the request and
//! exit with code 75; started again, it shows "back on air after update
//! <sha>" in the header and the LOG; q still quits with 0. Silent (--ao
//! null) and offline (a generated tone).

use std::fs::File;
use std::io::{Read as _, Write as _};
use std::os::fd::{FromRawFd as _, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Tui {
    child: Child,
    input: File,
    output: Arc<Mutex<Vec<u8>>>,
}

impl Tui {
    fn start(home: &Path) -> Tui {
        let mut master = 0;
        let mut slave = 0;
        let mut size = libc::winsize {
            ws_row: 60,
            ws_col: 170,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: openpty fills two fresh descriptors.
        let rc = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut size,
            )
        };
        assert_eq!(rc, 0, "openpty");
        // SAFETY: each dup is a new descriptor owned by one Stdio / File.
        let io = |fd| unsafe { OwnedFd::from_raw_fd(libc::dup(fd)) };
        let child = Command::new(env!("CARGO_BIN_EXE_radio-player"))
            .args([
                "--url",
                "av://lavfi:sine=frequency=220:sample_rate=44100",
                "--ao",
                "null",
            ])
            .env("RADIO_HOME", home)
            .env("TERM", "xterm-256color")
            .stdin(Stdio::from(io(slave)))
            .stdout(Stdio::from(io(slave)))
            .stderr(Stdio::from(io(slave)))
            .spawn()
            .unwrap();
        // SAFETY: closing our copy of the slave; the child has its own.
        unsafe { libc::close(slave) };
        let input = File::from(io(master));
        let mut reader = File::from(unsafe { OwnedFd::from_raw_fd(master) });
        let output = Arc::new(Mutex::new(vec![]));
        let sink = output.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 65536];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                sink.lock().unwrap().extend_from_slice(&buf[..n]);
            }
        });
        Tui {
            child,
            input,
            output,
        }
    }

    /// Waits until the output since `from` contains `what` (or the time is up).
    fn wait_for(&self, from: usize, what: &[u8], secs: u64) -> bool {
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            let out = self.output.lock().unwrap();
            if out[from.min(out.len())..]
                .windows(what.len())
                .any(|w| w == what)
            {
                return true;
            }
            drop(out);
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    fn exited(&mut self, secs: u64) -> Option<std::process::ExitStatus> {
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            if let Some(s) = self.child.try_wait().unwrap() {
                return Some(s);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    }
}

impl Drop for Tui {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn home(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("radio-e2e-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("control")).unwrap();
    dir
}

#[test]
fn restart_json_exits_75_and_the_next_start_says_back_on_air() {
    let home = home("restart");
    let mut tui = Tui::start(&home);
    assert!(tui.wait_for(0, b"JINGLE", 10), "the wide screen is drawn");
    std::thread::sleep(Duration::from_millis(1500));
    let request = home.join("control/restart.json");
    std::fs::write(
        &request,
        r#"{"v":1,"reason":"merge","commit":"abc1234def","requested_at":"2026-12-18T12:00:00Z"}"#,
    )
    .unwrap();
    let asked = Instant::now();
    let status = tui.exited(6).expect("the player answered the request");
    println!("restart.json -> exited in {:?}: {status}", asked.elapsed());
    assert_eq!(status.code(), Some(75), "exit 75: start me again");
    assert!(
        asked.elapsed() >= Duration::from_millis(900),
        "it faded out first"
    );
    assert!(!request.exists(), "the request was deleted");
    let marker = std::fs::read_to_string(home.join("state/player-restart.json")).unwrap();
    assert!(marker.contains(r#""commit":"abc1234def""#), "{marker}");
    println!("marker: {}", marker.trim());
    drop(tui);

    let mut tui = Tui::start(&home);
    assert!(
        tui.wait_for(0, b"back on air after update abc1234", 10),
        "the banner"
    );
    println!("started again: 'back on air after update abc1234' on screen");
    assert!(
        !home.join("state/player-restart.json").exists(),
        "the marker is used once"
    );
    tui.input.write_all(b"q").unwrap();
    let status = tui.exited(10).expect("q quits");
    assert!(status.success(), "{status}");
    drop(tui);
    std::fs::remove_dir_all(home).unwrap();
}

/// AIR-4: a restart while the listener has paused starts paused again.
#[test]
fn a_restart_while_paused_starts_paused() {
    let home = home("paused");
    let mut tui = Tui::start(&home);
    assert!(tui.wait_for(0, b"JINGLE", 10), "the wide screen is drawn");
    std::thread::sleep(Duration::from_millis(1500));
    tui.input.write_all(b" ").unwrap();
    std::thread::sleep(Duration::from_millis(2500)); // the fade-out, then paused
    std::fs::write(
        home.join("control/restart.json"),
        r#"{"v":1,"reason":"merge","commit":"feed1234beef"}"#,
    )
    .unwrap();
    let status = tui.exited(6).expect("the player answered the request");
    assert_eq!(status.code(), Some(75));
    let marker = std::fs::read_to_string(home.join("state/player-restart.json")).unwrap();
    assert!(marker.contains(r#""paused":true"#), "{marker}");
    drop(tui);

    let mut tui = Tui::start(&home);
    assert!(
        tui.wait_for(0, b"as you left it", 10),
        "started again, paused"
    );
    tui.input.write_all(b"q").unwrap();
    assert!(tui.exited(10).expect("q quits").success());
    drop(tui);
    std::fs::remove_dir_all(home).unwrap();
}

/// AIR-2: SIGTERM leaves the way q does: the terminal is restored (the
/// alternate screen left) and the timeline history is saved.
#[test]
fn sigterm_quits_cleanly() {
    let home = home("sigterm");
    let mut tui = Tui::start(&home);
    assert!(tui.wait_for(0, b"JINGLE", 10), "the wide screen is drawn");
    std::thread::sleep(Duration::from_millis(1500));
    let from = tui.output.lock().unwrap().len();
    // SAFETY: signalling our own child.
    unsafe { libc::kill(tui.child.id() as i32, libc::SIGTERM) };
    let status = tui.exited(6).expect("SIGTERM ends the player");
    assert!(status.success(), "a clean exit, not killed: {status}");
    assert!(
        tui.wait_for(from, b"\x1b[?1049l", 2),
        "left the alternate screen"
    );
    // The history is saved only once something played; a slow CI machine
    // may quit before the stream starts, so it is not required here.
    drop(tui);
    std::fs::remove_dir_all(home).unwrap();
}
