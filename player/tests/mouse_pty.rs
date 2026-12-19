//! The real TUI in a 170 × 60 pseudo-terminal, clicked with the bytes a
//! terminal sends (SGR mouse reports, as iTerm2 and Terminal.app send
//! them): mouse capture is turned on, a click on the key bar opens the
//! settings, a click outside closes them, a click on "q" quits, and the
//! capture is released on the way out. With `mouse = false` in
//! config.toml, clicks do nothing and q (the key) still quits.
//! Silent (--ao null) and offline (a generated tone).

use std::fs::File;
use std::io::{Read as _, Write as _};
use std::os::fd::{FromRawFd as _, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The wide screen's key bar (its last row).
const BAR: &str = "space play/pause  ←/→ seek (jingle ±5s)  k skip jingle  n/b next/prev  +/- vol  p playlist  j studio  tab focus  ↑/↓ pick  a add here  [/] ±1 min  s settings  q quit  ";

/// 1-based column of `word` in the key bar (every character is one column).
fn column(word: &str) -> usize {
    BAR[..BAR.find(word).unwrap()].chars().count() + 1
}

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

    fn len(&self) -> usize {
        self.output.lock().unwrap().len()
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

    /// A left click (press and release) at a 1-based column and row.
    fn click(&mut self, x: usize, y: usize) {
        write!(self.input, "\x1b[<0;{x};{y}M\x1b[<0;{x};{y}m").unwrap();
        self.input.flush().unwrap();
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
    let dir = std::env::temp_dir().join(format!("radio-p3c-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("config")).unwrap();
    dir
}

#[test]
fn clicks_in_a_real_pty_open_settings_close_them_and_quit() {
    let home = home("on");
    let mut tui = Tui::start(&home);
    assert!(
        tui.wait_for(0, b"\x1b[?1006h", 10),
        "mouse capture (SGR) turned on"
    );
    assert!(tui.wait_for(0, b"JINGLE", 10), "the wide screen is drawn");
    for mode in ["1000", "1002", "1003", "1015", "1006"] {
        let on = format!("\x1b[?{mode}h");
        assert!(tui.wait_for(0, on.as_bytes(), 1), "{mode} on");
    }
    println!("capture on: ESC[?1000h ESC[?1002h ESC[?1003h ESC[?1015h ESC[?1006h");
    let mark = tui.len();
    tui.click(column("s settings"), 60);
    assert!(
        tui.wait_for(mark, b"SETTINGS", 5),
        "a click on s opens the settings"
    );
    println!(
        "click 's settings' (col {}, row 60): SETTINGS drawn",
        column("s settings")
    );
    let mark = tui.len();
    tui.click(1, 1);
    // The studio list's first row sits under the dialog: redrawn once it
    // closes (ratatui only sends cells that changed).
    assert!(
        tui.wait_for(mark, b"no jingles yet", 5),
        "a click outside closes them"
    );
    println!("click (1,1) outside the dialog: closed, the studio list drawn again");
    let mark = tui.len();
    tui.click(column("q quit"), 60);
    let status = tui.exited(10).expect("a click on q quits");
    assert!(status.success(), "{status}");
    println!(
        "click 'q quit' (col {}, row 60): exited, {status}",
        column("q quit")
    );
    let out = tui.output.lock().unwrap()[mark..].to_vec();
    let released = |s: &[u8]| out.windows(s.len()).any(|w| w == s);
    assert!(
        released(b"\x1b[?1006l") && released(b"\x1b[?1000l"),
        "mouse capture released on exit"
    );
    println!("capture released on exit: ESC[?1006l ESC[?1000l");
    drop(tui);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn with_the_mouse_setting_off_clicks_do_nothing_and_keys_still_work() {
    let home = home("off");
    std::fs::write(home.join("config.toml"), "[player]\nmouse = false\n").unwrap();
    let mut tui = Tui::start(&home);
    assert!(tui.wait_for(0, b"JINGLE", 10), "drawn");
    assert!(
        !tui.wait_for(0, b"\x1b[?1006h", 1),
        "no mouse capture when the setting is off"
    );
    tui.click(column("q quit"), 60);
    assert!(tui.exited(2).is_none(), "the click did not quit");
    tui.input.write_all(b"q").unwrap();
    let status = tui.exited(10).expect("q quits");
    assert!(status.success());
    println!("mouse = false: no capture, a click is ignored, the q key quits ({status})");
    drop(tui);
    std::fs::remove_dir_all(home).unwrap();
}
