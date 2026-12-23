//! E2E (G3) in the real TUI, in a 170 × 60 pseudo-terminal: the station's
//! `control/restart.json` makes the player fade out, delete the request and
//! exit with code 75; started again, it shows "back on air after update
//! <sha>" in the header and the LOG; q still quits with 0. Silent (--ao
//! null) and offline (a generated tone).

mod common;
use common::Tui;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::{Duration, Instant};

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
    // Ready: the music plays, so there is something to fade out.
    assert!(tui.wait_screen("● ON AIR", 20), "{}", tui.screen().text());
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
    assert!(tui.wait_screen("● ON AIR", 20), "{}", tui.screen().text());
    tui.input.write_all(b" ").unwrap();
    // The fade-out, then mpv says it paused.
    assert!(tui.wait_screen("PAUSED", 20), "{}", tui.screen().text());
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
        // The LOG line (the screen: ratatui redraws only changed cells).
        tui.wait_screen("(paused, as you left it)", 10),
        "started again, paused: {}",
        tui.screen().text()
    );
    tui.input.write_all(b"q").unwrap();
    assert!(tui.exited(10).expect("q quits").success());
    drop(tui);
    std::fs::remove_dir_all(home).unwrap();
}

/// A restart while muted starts muted again.
#[test]
fn a_restart_while_muted_starts_muted() {
    let home = home("muted");
    let mut tui = Tui::start(&home);
    assert!(tui.wait_for(0, b"JINGLE", 10), "the wide screen is drawn");
    assert!(tui.wait_screen("● ON AIR", 20), "{}", tui.screen().text());
    tui.input.write_all(b"m").unwrap();
    assert!(tui.wait_screen("muted:", 10), "{}", tui.screen().text());
    std::fs::write(
        home.join("control/restart.json"),
        r#"{"v":1,"reason":"merge","commit":"feed1234beef"}"#,
    )
    .unwrap();
    let status = tui.exited(6).expect("the player answered the request");
    assert_eq!(status.code(), Some(75));
    let marker = std::fs::read_to_string(home.join("state/player-restart.json")).unwrap();
    assert!(marker.contains(r#""muted":true"#), "{marker}");
    drop(tui);

    let mut tui = Tui::start(&home);
    assert!(
        tui.wait_screen("muted, as you left it", 10),
        "started again, muted: {}",
        tui.screen().text()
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
    // Ready: the music plays (the day view's DETAIL shows its position
    // past 0:00), so there is a stretch for the history.
    assert!(tui.wait_screen("● ON AIR", 20), "{}", tui.screen().text());
    assert!(
        common::wait_until(Duration::from_secs(20), || {
            let s = tui.screen().text();
            s.contains(" / 0:20") && !s.contains("0:00 / 0:20")
        }),
        "{}",
        tui.screen().text()
    );
    let from = tui.len();
    // SAFETY: signalling our own child.
    unsafe { libc::kill(tui.child.id() as i32, libc::SIGTERM) };
    let status = tui.exited(6).expect("SIGTERM ends the player");
    assert!(status.success(), "a clean exit, not killed: {status}");
    assert!(
        tui.wait_for(from, b"\x1b[?1049l", 2),
        "left the alternate screen"
    );
    assert!(
        home.join("state/player-history.json").exists(),
        "the played stretch is saved"
    );
    drop(tui);
    std::fs::remove_dir_all(home).unwrap();
}
