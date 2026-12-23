//! Plays the contract fixture through the real binary and a real mpv,
//! always silently (`--ao null`).

use std::io::{BufRead as _, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_radio-player");

fn fixture(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../contracts/fixtures/segments")
        .join(name);
    assert!(path.exists(), "missing fixture {}", path.display());
    path
}

fn headless(args: &[&str]) -> (Vec<Value>, bool) {
    let output = Command::new(BIN)
        .arg("--headless")
        .args(args)
        // Never touch the user's spool from tests.
        .env(
            "RADIO_HOME",
            std::env::temp_dir().join("radio-player-it-home"),
        )
        .output()
        .expect("cannot run radio-player");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let events = stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("not JSON: {l}: {e}")))
        .collect();
    (events, output.status.success())
}

fn named<'a>(events: &'a [Value], name: &str) -> Vec<&'a Value> {
    events.iter().filter(|e| e["event"] == name).collect()
}

fn alive(pid: u64) -> bool {
    Command::new("ps")
        .args(["-p", &pid.to_string()])
        .stdout(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[test]
fn plays_the_roundup_fixture_to_the_end() {
    let path = fixture("fx-002-roundup.m4a");
    let (events, ok) = headless(&[
        "--seconds",
        "40",
        "--ao",
        "null",
        "--url",
        path.to_str().unwrap(),
    ]);
    let dump = || {
        events
            .iter()
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert!(ok, "exit status was not 0:\n{}", dump());
    assert_eq!(named(&events, "playing").len(), 1, "{}", dump());

    let positions: Vec<f64> = named(&events, "position")
        .iter()
        .map(|e| e["seconds"].as_f64().unwrap())
        .collect();
    assert!(positions.len() >= 10, "too few positions: {positions:?}");
    assert!(
        positions.windows(2).all(|w| w[1] > w[0]),
        "positions must advance: {positions:?}"
    );
    assert!(*positions.last().unwrap() >= 14., "{positions:?}");

    let duration = named(&events, "duration")[0]["seconds"].as_f64().unwrap();
    assert!((duration - 15.5).abs() < 0.2, "duration {duration}");

    let ended = named(&events, "ended");
    assert_eq!(ended.len(), 1, "{}", dump());
    assert_eq!(ended[0]["reason"], "eof");
    assert_eq!(
        named(&events, "exited").len(),
        1,
        "mpv must exit: {}",
        dump()
    );

    let summary = named(&events, "summary")[0];
    assert_eq!(summary["advanced"], true);
    assert_eq!(summary["stopped_by"], "ended");

    let pid = events[0]["mpv_pid"].as_u64().unwrap();
    assert!(!alive(pid), "mpv {pid} outlived radio-player");
}

#[test]
fn a_missing_file_fails() {
    let (events, ok) = headless(&["--seconds", "5", "--url", "/nonexistent/radio.m4a"]);
    assert!(!ok);
    let ended = named(&events, "ended");
    assert_eq!(ended.len(), 1, "{events:?}");
    assert_eq!(ended[0]["reason"], "error");
    assert_eq!(named(&events, "summary")[0]["advanced"], false);
}

#[test]
fn mpv_dies_with_a_crashed_player() {
    let path = fixture("fx-002-roundup.m4a");
    let mut child = Command::new(BIN)
        .args(["--headless", "--seconds", "60", "--ao", "null", "--url"])
        .arg(&path)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let first: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
    let mpv = first["mpv_pid"].as_u64().unwrap();
    // Wait until it plays.
    for line in lines.by_ref() {
        if line.unwrap().contains(r#""event":"playing""#) {
            break;
        }
    }
    assert!(alive(mpv));
    child.kill().unwrap(); // SIGKILL: no destructors, no cleanup
    child.wait().unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while alive(mpv) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!alive(mpv), "mpv {mpv} outlived a killed radio-player");
}

#[test]
fn dropping_the_player_quits_mpv() {
    use radio_player::mpv::{Event, Options, Player, find_mpv};
    let options = Options {
        mpv: find_mpv().expect("mpv not found"),
        ao: Some("null".into()),
    };
    let (player, events) = Player::start(&options).unwrap();
    let pid = player.pid() as u64;
    player
        .play(fixture("fx-003-station-id.m4a").to_str().unwrap())
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let event = events.recv_timeout(Duration::from_secs(10)).unwrap();
        if event == Event::Playing || Instant::now() > deadline {
            break;
        }
    }
    drop(player);
    assert!(!alive(pid), "mpv {pid} survived the drop");
    let last = std::iter::from_fn(|| events.recv_timeout(Duration::from_secs(3)).ok()).last();
    assert!(matches!(last, Some(Event::Exited(_))), "{last:?}");
}

#[test]
fn a_dead_mpv_is_started_again_once() {
    use radio_player::mpv::{Event, Options, Player, find_mpv};
    let options = Options {
        mpv: find_mpv().expect("mpv not found"),
        ao: Some("null".into()),
    };
    let (player, events) = Player::start(&options).unwrap();
    let first = player.pid();
    let kill = |pid: u32| unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGKILL);
    };
    kill(first);
    // Its reader tells it died.
    let deadline = Instant::now() + Duration::from_secs(10);
    while !matches!(
        events.recv_timeout(Duration::from_secs(10)),
        Ok(Event::Exited(_))
    ) {
        assert!(Instant::now() < deadline, "no Exited");
    }
    // The next command starts a fresh mpv and goes through.
    player.set_volume_f(50.).unwrap();
    assert!(player.take_restarted());
    assert_ne!(player.pid(), first);
    assert!(alive(player.pid() as u64));
    // A filter verdict asked for later arrives without waiting.
    player
        .set_filter_later(Some("volume@v=1"), serde_json::json!({"op": "set"}))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let verdicts = loop {
        let v = player.late_verdicts();
        if !v.is_empty() || Instant::now() > deadline {
            break v;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(verdicts.len(), 1, "{verdicts:?}");
    assert_eq!(verdicts[0]["op"], "set");
    assert!(verdicts[0]["mpv"].is_string(), "{verdicts:?}");
    // Only once: a second death is an error, not a loop of restarts.
    let second = player.pid();
    kill(second);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !matches!(
        events.recv_timeout(Duration::from_secs(10)),
        Ok(Event::Exited(_))
    ) {
        assert!(Instant::now() < deadline, "no second Exited");
    }
    let mut failed = false;
    for _ in 0..20 {
        if player.set_volume_f(40.).is_err() {
            failed = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(failed, "a second dead mpv still took commands");
}

#[test]
fn help_lists_the_day_views_keys() {
    let out = Command::new(BIN).arg("--help").output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(out.status.success());
    assert_eq!(text, {
        let keys = radio_player::ui::keys_help();
        assert!(text.contains(&keys), "{text}");
        text.clone()
    });
    for k in [
        "THE PICKED ROW",
        "breaking: air now (b again)",
        "back to live",
    ] {
        assert!(text.contains(k), "{k} not in --help:\n{text}");
    }
    assert!(!text.contains("Jingle studio (j focuses"), "{text}");
}
