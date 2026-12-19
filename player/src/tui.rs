//! The real terminal's plumbing for [`crate::event_loop`]: mouse capture,
//! and SIGTERM / SIGHUP turned into a polite quit.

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

/// Set by SIGTERM / SIGHUP (AIR-2): the loop leaves the way q does, so the
/// jingle on air is recorded (and re-queued), the resume point saved and
/// the terminal restored.
static TERMINATED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn on_terminate(_: libc::c_int) {
    TERMINATED.store(true, std::sync::atomic::Ordering::SeqCst);
}

pub fn catch_terminate() {
    for sig in [libc::SIGTERM, libc::SIGHUP] {
        // SAFETY: the handler only stores to an atomic (async-signal-safe).
        unsafe {
            libc::signal(sig, on_terminate as *const () as libc::sighandler_t);
        }
    }
}

pub fn terminated() -> bool {
    TERMINATED.load(std::sync::atomic::Ordering::SeqCst)
}
