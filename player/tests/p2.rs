//! P2 through the real binary and a real mpv, always silent (`--ao null`,
//! headless): seeks, `--start-at`, resume and auto-advance. The feed is a
//! fake cache in a temporary `$RADIO_HOME` whose episodes are the contract
//! fixtures, so no network is needed.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_radio-player");

fn fixture(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../contracts/fixtures/segments")
        .join(name)
        .canonicalize()
        .unwrap();
    assert!(path.exists(), "missing fixture {}", path.display());
    path
}

/// A fresh `$RADIO_HOME` for one test.
fn home(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("radio-player-p2-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A feed cache, fetched "now", with three episodes made of fixtures:
/// 3 = station id (2.9 s), 2 = roundup (15.5 s), 1 = breaking (10.7 s).
fn fake_feed(home: &Path) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let episode = |number: u32, file: &str, seconds: u64| {
        json!({
            "number": number,
            "title": format!("Fixture {number}"),
            "url": fixture(file).to_str().unwrap(),
            "length_bytes": 0,
            "duration_seconds": seconds,
        })
    };
    let cache = json!({
        "v": 1,
        "source": "test",
        "fetched_at_unix": now,
        "episodes": [
            episode(3, "fx-003-station-id.m4a", 3),
            episode(2, "fx-002-roundup.m4a", 16),
            episode(1, "fx-001-breaking.m4a", 11),
        ],
    });
    std::fs::create_dir_all(home.join("cache")).unwrap();
    std::fs::write(home.join("cache/mfp.json"), cache.to_string()).unwrap();
}

fn state_path(home: &Path) -> PathBuf {
    home.join("state/player.json")
}

fn write_state(home: &Path, episode: u32, position: f64, volume: u32) {
    std::fs::create_dir_all(home.join("state")).unwrap();
    let state = json!({"v": 1, "episode": episode, "title": "x",
                       "position_seconds": position, "volume": volume});
    std::fs::write(state_path(home), state.to_string()).unwrap();
}

fn read_state(home: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(state_path(home)).unwrap()).unwrap()
}

struct Run {
    events: Vec<Value>,
    ok: bool,
}

impl Run {
    fn named(&self, name: &str) -> Vec<&Value> {
        self.events.iter().filter(|e| e["event"] == name).collect()
    }
    fn first(&self, name: &str) -> &Value {
        self.named(name)
            .first()
            .copied()
            .unwrap_or_else(|| panic!("no {name} event in\n{}", self.dump()))
    }
    fn dump(&self) -> String {
        self.events
            .iter()
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }
    fn positions(&self) -> Vec<f64> {
        self.named("position")
            .iter()
            .map(|e| e["seconds"].as_f64().unwrap())
            .collect()
    }
}

fn headless(home: &Path, args: &[&str]) -> Run {
    let output = Command::new(BIN)
        .arg("--headless")
        .args(["--ao", "null"])
        .args(args)
        .env("RADIO_HOME", home)
        .output()
        .expect("cannot run radio-player");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let events = stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("not JSON: {l}: {e}")))
        .collect();
    Run {
        events,
        ok: output.status.success(),
    }
}

fn near(actual: &Value, expected: f64, tolerance: f64) -> bool {
    actual
        .as_f64()
        .is_some_and(|a| (a - expected).abs() <= tolerance)
}

/// A silent 16-bit mono WAV of `seconds` seconds (exactly seekable).
fn silent_wav(path: &Path, seconds: u32) {
    let rate = 8000u32;
    let data_len = rate * 2 * seconds;
    let mut bytes = Vec::with_capacity(44 + data_len as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&1u16.to_le_bytes()); // mono
    bytes.extend_from_slice(&rate.to_le_bytes());
    bytes.extend_from_slice(&(rate * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    bytes.resize(44 + data_len as usize, 0);
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn seeks_on_the_roundup_fixture_clamp_at_the_end_and_at_zero() {
    let home = home("seek-fixture");
    let path = fixture("fx-002-roundup.m4a");
    let run = headless(&home, &["--seek-test", "--url", path.to_str().unwrap()]);
    assert!(run.ok, "exit status was not 0:\n{}", run.dump());
    let seeks = run.named("seek");
    assert_eq!(seeks.len(), 2, "{}", run.dump());
    // +30 s from ~1 s of a 15.5 s file stops 3 s before the end...
    assert_eq!(seeks[0]["delta"], 30.0);
    assert!(near(&seeks[0]["target"], 12.5, 0.01), "{}", seeks[0]);
    assert!(near(&seeks[0]["landed"], 12.5, 2.), "{}", seeks[0]);
    // ...and −30 s from there stops at 0.
    assert_eq!(seeks[1]["delta"], -30.0);
    assert!(near(&seeks[1]["target"], 0., 0.01), "{}", seeks[1]);
    assert!(near(&seeks[1]["landed"], 0., 2.), "{}", seeks[1]);
    assert!(seeks.iter().all(|s| s["ok"] == true));
    assert_eq!(
        run.named("ended").len(),
        0,
        "a clamped seek must not end the track"
    );
    let summary = run.first("summary");
    assert_eq!(summary["seeks_ok"], true);
    assert_eq!(summary["stopped_by"], "seek-test");
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn seeks_move_30_seconds_each_way_in_a_long_file() {
    let home = home("seek-long");
    let wav = home.join("silence.wav");
    silent_wav(&wav, 120);
    let run = headless(
        &home,
        &[
            "--seek-test",
            "--start-at",
            "40",
            "--url",
            wav.to_str().unwrap(),
        ],
    );
    assert!(run.ok, "{}", run.dump());
    assert!(near(&run.first("started")["start_at"], 40., 0.01));
    let first = run.positions()[0];
    assert!((first - 40.).abs() <= 2., "--start-at 40 began at {first}");
    let seeks = run.named("seek");
    assert_eq!(seeks.len(), 2, "{}", run.dump());
    let from = seeks[0]["from"].as_f64().unwrap();
    assert!((from - 41.).abs() <= 2., "{}", seeks[0]);
    assert!(near(&seeks[0]["target"], from + 30., 0.01), "{}", seeks[0]);
    assert!(near(&seeks[0]["landed"], from + 30., 2.), "{}", seeks[0]);
    let from = seeks[1]["from"].as_f64().unwrap();
    assert!(near(&seeks[1]["target"], from - 30., 0.01), "{}", seeks[1]);
    assert!(near(&seeks[1]["landed"], from - 30., 2.), "{}", seeks[1]);
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn resumes_the_saved_episode_a_little_early_and_saves_on_exit() {
    let home = home("resume");
    fake_feed(&home);
    write_state(&home, 2, 9., 40);
    // 6 s: mpv may take 2 s to start under load, and the verdict needs the position to move.
    let run = headless(&home, &["--resume", "--seconds", "6"]);
    assert!(run.ok, "{}", run.dump());
    let started = run.first("started");
    assert_eq!(started["episode"], 2, "{started}");
    assert_eq!(started["resumed"], true);
    assert_eq!(started["place"], 2);
    assert_eq!(started["of"], 3);
    assert!(
        near(&started["start_at"], 6., 0.01),
        "9 s minus 3: {started}"
    );
    assert_eq!(started["volume"], 40);
    let first = run.positions()[0];
    assert!((5.5..=7.5).contains(&first), "began at {first}");

    // The run saved where it stopped: at or a little after the last
    // position it printed (mpv's exact position is read on the way out,
    // which under load can be a second or two later), and never before it.
    let saved = read_state(&home);
    assert_eq!(saved["episode"], 2, "{saved}");
    assert_eq!(saved["volume"], 40);
    assert_eq!(saved["title"], "Fixture 2");
    let last = run.positions().last().copied().unwrap();
    let saved_at = saved["position_seconds"].as_f64().unwrap();
    assert!(
        saved_at >= last - 0.6 && saved_at <= last + 3.,
        "{saved} vs last printed {last}"
    );
    assert!(saved_at > 6., "it played on from 6 s: {saved}");
    assert!(!home.join("state/player.json.tmp").exists());

    // And the next start picks exactly that up, 3 s early (no timing in
    // this check: it compares the file with the start it caused).
    let again = headless(&home, &["--resume", "--seconds", "2"]);
    let start = saved_at - 3.;
    assert!(
        near(&again.first("started")["start_at"], start, 0.01),
        "{}",
        again.dump()
    );
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn fresh_and_plain_headless_ignore_the_saved_state() {
    let home = home("fresh");
    fake_feed(&home);
    write_state(&home, 2, 9., 40);
    let before = std::fs::read(state_path(&home)).unwrap();

    // Plain headless: newest episode, state untouched.
    let run = headless(&home, &["--seconds", "1.5"]);
    let started = run.first("started");
    assert_eq!(started["episode"], 3, "{started}");
    assert_eq!(started["resumed"], false);
    assert_eq!(started["start_at"], 0.0);
    assert_eq!(std::fs::read(state_path(&home)).unwrap(), before);

    // --fresh: the newest from 0, but the saved volume stays.
    let run = headless(&home, &["--resume", "--fresh", "--seconds", "1.5"]);
    let started = run.first("started");
    assert_eq!(started["episode"], 3, "{started}");
    assert_eq!(started["resumed"], false);
    assert_eq!(started["volume"], 40);
    assert_eq!(read_state(&home)["episode"], 3, "--resume still saves");

    // A saved episode gone from the feed: the newest.
    write_state(&home, 77, 100., 50);
    let run = headless(&home, &["--resume", "--seconds", "1"]);
    assert_eq!(run.first("started")["episode"], 3);
    assert_eq!(run.first("started")["resumed"], false);
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn an_ended_episode_advances_to_the_next_older_one_and_the_oldest_wraps() {
    let home = home("advance");
    fake_feed(&home);
    let run = headless(
        &home,
        &["--episode", "2", "--start-at", "13", "--seconds", "6"],
    );
    assert!(run.ok, "{}", run.dump());
    let advance = run.first("advance");
    assert_eq!(
        (advance["from"].as_u64(), advance["to"].as_u64()),
        (Some(2), Some(1))
    );
    assert!(
        advance["url"]
            .as_str()
            .unwrap()
            .ends_with("fx-001-breaking.m4a"),
        "{advance}"
    );
    assert_eq!(run.named("ended")[0]["reason"], "eof");
    assert_eq!(
        run.named("playing").len(),
        2,
        "both episodes played: {}",
        run.dump()
    );
    let summary = run.first("summary");
    assert_eq!(summary["episode"], 1);
    assert_eq!(summary["stopped_by"], "time");

    // After the oldest (1) comes the newest (3).
    let run = headless(
        &home,
        &["--episode", "1", "--start-at", "9", "--seconds", "4"],
    );
    let advance = run.first("advance");
    assert_eq!(
        (advance["from"].as_u64(), advance["to"].as_u64()),
        (Some(1), Some(3))
    );
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn flags_that_need_headless() {
    for flag in ["--seek-test", "--resume"] {
        let output = Command::new(BIN).arg(flag).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{flag}");
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(err.contains("only goes with --headless"), "{err}");
    }
}
