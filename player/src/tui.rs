//! The real terminal's plumbing for [`crate::event_loop`]: mouse capture,
//! SIGTERM / SIGINT / SIGHUP turned into a polite quit, and a terminal
//! that went away (a killed tmux session or window) noticed before
//! crossterm reads from it.

/// Turns mouse capture on or off (SGR reporting: iTerm2 and Terminal.app).
pub fn set_mouse(on: bool) {
    use ratatui::crossterm::event::{DisableMouseCapture, EnableMouseCapture};
    use ratatui::crossterm::execute;
    let mut out = std::io::stdout();
    let _ = if on {
        execute!(out, EnableMouseCapture)
    } else {
        execute!(out, DisableMouseCapture)
    };
}

/// On a panic the mouse is released before the terminal is restored (the
/// hook `ratatui::init` installed runs next), so the shell does not get
/// mouse codes typed into it.
pub fn release_mouse_on_panic() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        set_mouse(false);
        previous(info);
    }));
}

/// Set by SIGTERM / SIGINT / SIGHUP (AIR-2): the loop leaves the way q does, so the
/// jingle on air is recorded (and re-queued), the resume point saved and
/// the terminal restored.
static TERMINATED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn on_terminate(_: libc::c_int) {
    TERMINATED.store(true, std::sync::atomic::Ordering::SeqCst);
}

pub fn catch_terminate() {
    for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        // SAFETY: the handler only stores to an atomic (async-signal-safe).
        unsafe {
            libc::signal(sig, on_terminate as *const () as libc::sighandler_t);
        }
    }
}

pub fn terminated() -> bool {
    TERMINATED.load(std::sync::atomic::Ordering::SeqCst)
}

/// What the terminal has for us after [`wait_input`].
#[derive(Debug, PartialEq, Eq)]
pub enum Input {
    /// Bytes to read: crossterm may read them now.
    Ready,
    /// Nothing within the wait (crossterm may still hold parsed events).
    Idle,
    /// The terminal hung up, is at end of file, or cannot be read. Its
    /// reader must not be called: crossterm 0.29 retries a read that
    /// returns 0 or EIO forever, at 100% CPU, deaf to signals.
    Gone,
}

/// The descriptor crossterm reads keys from: stdin when it is a terminal,
/// else `/dev/tty` (opened once, as crossterm does).
fn tty_fd() -> libc::c_int {
    static FD: std::sync::OnceLock<libc::c_int> = std::sync::OnceLock::new();
    *FD.get_or_init(|| {
        // SAFETY: isatty / open on plain arguments; the fd is kept forever.
        unsafe {
            if libc::isatty(libc::STDIN_FILENO) == 1 {
                libc::STDIN_FILENO
            } else {
                libc::open(c"/dev/tty".as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC)
            }
        }
    })
}

/// Waits up to `wait` for the terminal's input, telling a hung-up terminal
/// from a quiet one. A signal (SIGTERM, SIGWINCH, ...) ends the wait early
/// as [`Input::Idle`], so the caller sees [`terminated`] at once.
pub fn wait_input(wait: std::time::Duration) -> Input {
    input_on(tty_fd(), wait)
}

fn input_on(fd: libc::c_int, wait: std::time::Duration) -> Input {
    if fd < 0 {
        return Input::Gone;
    }
    let mut p = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let ms = libc::c_int::try_from(wait.as_millis()).unwrap_or(libc::c_int::MAX);
    // SAFETY: one valid pollfd.
    let rc = unsafe { libc::poll(&mut p, 1, ms) };
    if rc < 0 {
        let err = std::io::Error::last_os_error();
        return if err.kind() == std::io::ErrorKind::Interrupted {
            Input::Idle
        } else {
            Input::Gone
        };
    }
    if rc == 0 {
        return Input::Idle;
    }
    if p.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
        return Input::Gone;
    }
    // Readable with nothing to read is end of file.
    let mut queued: libc::c_int = 0;
    // SAFETY: FIONREAD writes one c_int.
    let rc = unsafe { libc::ioctl(fd, libc::FIONREAD, &mut queued) };
    if rc < 0 || queued <= 0 {
        Input::Gone
    } else {
        Input::Ready
    }
}

/// Points stdout and stderr at /dev/null once the terminal is gone, so the
/// way out cannot fail on them: ratatui and `eprintln!` panic on a failed
/// write (EIO on a hung-up terminal), and a panic while the terminal is
/// dropped aborts before mpv is stopped.
pub fn detach_if_gone() {
    if input_on(tty_fd(), std::time::Duration::ZERO) != Input::Gone {
        return;
    }
    // SAFETY: open / dup2 / close on descriptors we own.
    unsafe {
        let null = libc::open(c"/dev/null".as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
        if null >= 0 {
            libc::dup2(null, libc::STDOUT_FILENO);
            libc::dup2(null, libc::STDERR_FILENO);
            libc::close(null);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn pipe() -> (libc::c_int, libc::c_int) {
        let mut fds = [0; 2];
        // SAFETY: pipe fills two descriptors.
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        (fds[0], fds[1])
    }

    #[test]
    fn quiet_input_is_idle_bytes_are_ready_a_closed_writer_is_gone() {
        let (r, w) = pipe();
        assert_eq!(input_on(r, Duration::from_millis(10)), Input::Idle);
        // SAFETY: plain writes / closes on our own pipe.
        unsafe { libc::write(w, b"q".as_ptr().cast(), 1) };
        assert_eq!(input_on(r, Duration::ZERO), Input::Ready);
        let mut b = [0u8; 1];
        unsafe { libc::read(r, b.as_mut_ptr().cast(), 1) };
        unsafe { libc::close(w) };
        let start = std::time::Instant::now();
        assert_eq!(input_on(r, Duration::from_secs(5)), Input::Gone);
        assert!(start.elapsed() < Duration::from_secs(1), "no waiting out");
        unsafe { libc::close(r) };
        assert_eq!(input_on(r, Duration::ZERO), Input::Gone, "a closed fd");
        assert_eq!(input_on(-1, Duration::ZERO), Input::Gone);
    }
}
