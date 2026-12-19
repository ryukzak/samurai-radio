//! AIR-3: a second player on the same RADIO_HOME refuses to start (exit 3,
//! names the pid) instead of airing every jingle a second time.

use std::process::Command;

#[test]
fn a_second_player_on_one_home_is_refused() {
    let home = std::env::temp_dir().join(format!("radio-single-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let held = radio_player::lock::take(&home.join("state/player.lock"))
        .unwrap()
        .expect("the test holds the lock");
    // A pending restart marker must survive the refused start.
    std::fs::write(home.join("state/player-restart.json"), "{}").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_radio-player"))
        .args(["--url", "av://lavfi:sine=frequency=220", "--ao", "null"])
        .env("RADIO_HOME", &home)
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "stderr: {err}");
    assert!(err.contains("another player is already on air"), "{err}");
    assert!(
        err.contains(&format!("pid {}", std::process::id())),
        "{err}"
    );
    assert!(home.join("state/player-restart.json").exists());
    drop(held);
    let _ = std::fs::remove_dir_all(&home);
}
