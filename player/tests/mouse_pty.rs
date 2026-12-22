//! The real TUI in a 170 × 60 pseudo-terminal, clicked with the bytes a
//! terminal sends (SGR mouse reports, as iTerm2 and Terminal.app send
//! them): mouse capture is turned on, a click on the key bar opens the
//! settings, a click outside closes them, a click on "q" quits, and the
//! capture is released on the way out. With `mouse = false` in
//! config.toml, clicks do nothing and q (the key) still quits.
//! Silent (--ao null) and offline (a generated tone).

mod common;
use common::Tui;
use std::io::Write as _;
use std::path::PathBuf;

/// The day view's key bar (its last row), on the program clock.
const BAR: &str = "space pause  ←/→ time-shift  l live  [/] ±1 min  n next song  m mute  +/- vol  ↑/↓ pick  b breaking  B source  p program  s settings  ? keys  q quit";

/// 1-based column of `word` in the key bar (every character is one column).
fn column(word: &str) -> usize {
    BAR[..BAR.find(word).unwrap()].chars().count() + 1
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
    tui.click(1, 1);
    // The day view again: its RUNDOWN on the screen, no SETTINGS.
    assert!(
        common::wait_until(std::time::Duration::from_secs(5), || {
            let s = tui.screen().text();
            s.contains("┏ RUNDOWN") && !s.contains("SETTINGS")
        }),
        "a click outside closes them:\n{}",
        tui.screen().text()
    );
    println!("click (1,1) outside the dialog: closed, the RUNDOWN drawn again");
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
