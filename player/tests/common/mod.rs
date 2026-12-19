//! Helpers shared by the player's integration tests: poll-until waits (no
//! fixed sleeps), throwaway homes, a silent WAV, and the real TUI in a
//! pseudo-terminal with a small screen model, so a test can wait for what
//! is on screen rather than for bytes (ratatui sends only changed cells).
#![allow(dead_code)] // each test binary uses its own part

use std::fs::File;
use std::io::{Read as _, Write as _};
use std::os::fd::{FromRawFd as _, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How often a wait looks again.
pub const POLL: Duration = Duration::from_millis(25);

/// Polls `f` until it holds; false if `limit` passes first. The limit is a
/// generous upper bound for a loaded machine, never a delay.
pub fn wait_until(limit: Duration, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + limit;
    loop {
        if f() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(POLL);
    }
}

/// Polls `f` until it returns a value; `None` if `limit` passes first.
pub fn poll_for<T>(limit: Duration, mut f: impl FnMut() -> Option<T>) -> Option<T> {
    let mut found = None;
    wait_until(limit, || {
        found = f();
        found.is_some()
    });
    found
}

/// A fresh, empty directory under the temp dir, unique per test binary.
pub fn temp_home(prefix: &str, name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("radio-{prefix}-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// `seconds` of 16-bit mono silence at 8 kHz.
pub fn silent_wav(path: &Path, seconds: u32) {
    let rate = 8000u32;
    let data = rate * seconds * 2;
    let mut b = Vec::with_capacity(44 + data as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // mono
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    b.resize(44 + data as usize, 0);
    std::fs::write(path, b).unwrap();
}

/// The terminal size the pty tests use (the wide screen).
pub const COLS: usize = 170;
pub const ROWS: usize = 60;

/// The real TUI in a 170 × 60 pseudo-terminal, on a generated tone, silent.
pub struct Tui {
    pub child: Child,
    pub input: File,
    pub output: Arc<Mutex<Vec<u8>>>,
    /// Set by [`Tui::hang_up`]: the reader lets go of the pty master.
    hang: Arc<std::sync::atomic::AtomicBool>,
    reader: Option<std::thread::JoinHandle<()>>,
}

impl Tui {
    pub fn start(home: &Path) -> Tui {
        Tui::spawn(home, false)
    }

    /// As [`Tui::start`], but the pty is the player's controlling terminal
    /// (its own session, as under a shell in a terminal window or tmux):
    /// closing the master hangs the terminal up, SIGHUP and all.
    pub fn start_controlling(home: &Path) -> Tui {
        Tui::spawn(home, true)
    }

    fn spawn(home: &Path, controlling: bool) -> Tui {
        let mut master = 0;
        let mut slave = 0;
        let mut size = libc::winsize {
            ws_row: ROWS as u16,
            ws_col: COLS as u16,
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
        // The master stays ours: a child holding a copy would keep the
        // terminal from ever hanging up.
        // SAFETY: fcntl on the descriptor openpty just gave us.
        unsafe { libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC) };
        // SAFETY: each dup is a new descriptor owned by one Stdio / File.
        let io = |fd| unsafe { OwnedFd::from_raw_fd(libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0)) };
        let mut command = Command::new(env!("CARGO_BIN_EXE_radio-player"));
        if controlling {
            use std::os::unix::process::CommandExt as _;
            // SAFETY: only async-signal-safe calls between fork and exec.
            unsafe {
                command.pre_exec(|| {
                    if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        let child = command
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
        // SAFETY: the master descriptor is ours alone from here on.
        let mut reader = File::from(unsafe { OwnedFd::from_raw_fd(master) });
        let output = Arc::new(Mutex::new(vec![]));
        let sink = output.clone();
        let hang = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let hung = hang.clone();
        let reader = std::thread::spawn(move || {
            let mut buf = [0u8; 65536];
            loop {
                if hung.load(std::sync::atomic::Ordering::SeqCst) {
                    break; // drops the master
                }
                let mut fds = libc::pollfd {
                    fd: master,
                    events: libc::POLLIN,
                    revents: 0,
                };
                // SAFETY: one valid pollfd, a short timeout.
                if unsafe { libc::poll(&mut fds, 1, 50) } <= 0 {
                    continue;
                }
                match reader.read(&mut buf) {
                    Ok(n) if n > 0 => sink.lock().unwrap().extend_from_slice(&buf[..n]),
                    _ => break,
                }
            }
        });
        Tui {
            child,
            input,
            output,
            hang,
            reader: Some(reader),
        }
    }

    /// Bytes received so far (a mark for [`Tui::wait_for`]).
    pub fn len(&self) -> usize {
        self.output.lock().unwrap().len()
    }

    /// Waits until the output since `from` contains `what` (or the time is up).
    pub fn wait_for(&self, from: usize, what: &[u8], secs: u64) -> bool {
        wait_until(Duration::from_secs(secs), || {
            let out = self.output.lock().unwrap();
            out[from.min(out.len())..]
                .windows(what.len())
                .any(|w| w == what)
        })
    }

    /// The screen as drawn so far (see [`Screen`]).
    pub fn screen(&self) -> Screen {
        let out = self.output.lock().unwrap();
        Screen::of(&out)
    }

    /// Waits until the screen shows `what` somewhere (or the time is up).
    pub fn wait_screen(&self, what: &str, secs: u64) -> bool {
        wait_until(Duration::from_secs(secs), || self.screen().contains(what))
    }

    /// A left click (press and release) at a 1-based column and row.
    pub fn click(&mut self, x: usize, y: usize) {
        write!(self.input, "\x1b[<0;{x};{y}M\x1b[<0;{x};{y}m").unwrap();
        self.input.flush().unwrap();
    }

    /// Closes every descriptor of the pty master, as a terminal window or a
    /// tmux session does when it is killed: the player's terminal reads
    /// end (EOF / EIO).
    pub fn hang_up(&mut self) {
        self.input = File::open("/dev/null").unwrap();
        self.hang.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }

    /// Sends `sig` to the player.
    pub fn signal(&self, sig: libc::c_int) {
        // SAFETY: kill(2) on our own child's pid.
        unsafe { libc::kill(self.child.id() as libc::pid_t, sig) };
    }

    /// The pids of the player's child processes (its mpvs).
    pub fn children(&self) -> Vec<u32> {
        children_of(self.child.id())
    }

    pub fn exited(&mut self, secs: u64) -> Option<std::process::ExitStatus> {
        poll_for(Duration::from_secs(secs), || self.child.try_wait().unwrap())
    }
}

/// The pids whose parent is `pid` (`pgrep -P`).
pub fn children_of(pid: u32) -> Vec<u32> {
    let out = Command::new("pgrep")
        .args(["-P", &pid.to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .filter_map(|p| p.parse().ok())
        .collect()
}

/// True while `pid` is alive (a zombie counts as gone).
pub fn alive(pid: u32) -> bool {
    let out = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let stat = String::from_utf8_lossy(&out.stdout);
    !stat.trim().is_empty() && !stat.trim().starts_with('Z')
}

impl Drop for Tui {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A minimal terminal screen: enough of VT100 to follow what ratatui's
/// crossterm backend sends (cursor moves, clears, text; colours and modes
/// are ignored). Every character takes one column.
pub struct Screen {
    pub rows: Vec<Vec<char>>,
}

impl Screen {
    pub fn of(bytes: &[u8]) -> Screen {
        let blank = || vec![' '; COLS];
        let mut rows = vec![blank(); ROWS];
        let (mut r, mut c) = (0usize, 0usize);
        let text = String::from_utf8_lossy(bytes);
        let mut it = text.chars().peekable();
        while let Some(ch) = it.next() {
            match ch {
                '\x1b' => match it.next() {
                    Some('[') => {
                        let mut params = String::new();
                        let mut fin = None;
                        for p in it.by_ref() {
                            if ('\x40'..='\x7e').contains(&p) {
                                fin = Some(p);
                                break;
                            }
                            params.push(p);
                        }
                        let nums: Vec<usize> = params
                            .trim_start_matches('?')
                            .split(';')
                            .map(|n| n.parse().unwrap_or(0))
                            .collect();
                        let n = |i: usize| nums.get(i).copied().filter(|&v| v > 0).unwrap_or(1);
                        match fin {
                            Some('H') | Some('f') => {
                                r = (n(0) - 1).min(ROWS - 1);
                                c = (n(1) - 1).min(COLS - 1);
                            }
                            Some('J') if nums.first() == Some(&2) => {
                                rows = vec![blank(); ROWS];
                            }
                            Some('K') => {
                                for x in rows[r].iter_mut().skip(c) {
                                    *x = ' ';
                                }
                            }
                            Some('A') => r = r.saturating_sub(n(0)),
                            Some('B') => r = (r + n(0)).min(ROWS - 1),
                            Some('C') => c = (c + n(0)).min(COLS - 1),
                            Some('D') => c = c.saturating_sub(n(0)),
                            Some('G') => c = (n(0) - 1).min(COLS - 1),
                            _ => {}
                        }
                    }
                    Some(']') => {
                        // OSC: up to BEL or ST.
                        while let Some(p) = it.next() {
                            if p == '\x07' || (p == '\x1b' && it.peek() == Some(&'\\')) {
                                break;
                            }
                        }
                    }
                    _ => {}
                },
                '\r' => c = 0,
                '\n' => r = (r + 1).min(ROWS - 1),
                ch if ch < ' ' => {}
                ch => {
                    rows[r][c] = ch;
                    c = (c + 1).min(COLS - 1);
                }
            }
        }
        Screen { rows }
    }

    pub fn contains(&self, what: &str) -> bool {
        self.rows
            .iter()
            .any(|row| row.iter().collect::<String>().contains(what))
    }

    pub fn text(&self) -> String {
        self.rows
            .iter()
            .map(|row| row.iter().collect::<String>().trim_end().to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }
}
