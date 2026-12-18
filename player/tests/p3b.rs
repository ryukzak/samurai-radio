//! P3b, the jingle studio, through the real binary and real mpvs, always
//! silent (`--ao null`, headless), offline, each test in its own temporary
//! `$RADIO_HOME` built by `demo/p3b-home.sh` (the jingle library from the
//! contract fixtures, plus fx-002 waiting in segments/). The writer and
//! the voice are the stand-ins in `demo/fake-bin`, which write fixture
//! files.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_radio-player");

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fake(tool: &str) -> PathBuf {
    crate_dir().join("demo/fake-bin").join(tool)
}

/// A fresh home from demo/p3b-home.sh (no feed: the music is a file).
fn home() -> PathBuf {
    let out = Command::new("sh")
        .arg(crate_dir().join("demo/p3b-home.sh"))
        .arg("--no-feed")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    PathBuf::from(String::from_utf8(out.stdout).unwrap().trim())
}

struct Run {
    events: Vec<Value>,
    ok: bool,
}

impl Run {
    fn named(&self, name: &str) -> Vec<&Value> {
        self.events.iter().filter(|e| e["event"] == name).collect()
    }
    fn summary(&self) -> &Value {
        self.named("summary")
            .last()
            .copied()
            .unwrap_or_else(|| panic!("no summary in\n{}", self.dump()))
    }
    fn dump(&self) -> String {
        self.events
            .iter()
            .filter(|e| e["event"] != "position" && e["event"] != "volume")
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn headless(home: &Path, args: &[&str], env: &[(&str, &str)]) -> Run {
    let mut cmd = Command::new(BIN);
    cmd.arg("--headless")
        .args(["--ao", "null"])
        .args(args)
        .env("RADIO_HOME", home)
        .env("RADIO_WRITER_BIN", fake("radio-writer"))
        .env("RADIO_VOICE_BIN", fake("radio-voice"))
        .env("FAKE_WRITER_SLEEP", "0.2")
        .env("FAKE_VOICE_SLEEP", "0.3");
    for (k, v) in env {
        cmd.env(k, v);
    }
    let output = cmd.output().expect("cannot run radio-player");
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

fn read(path: &Path) -> Value {
    serde_json::from_slice(
        &std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display())),
    )
    .unwrap()
}

#[test]
fn the_studio_end_to_end_with_the_fake_writer_and_voice() {
    let home = home();
    let run = headless(&home, &["--studio-test"], &[]);
    assert!(run.ok, "{}", run.dump());
    let s = &run.summary()["studio_test"];
    assert_eq!(s["ok"], true, "{}", run.dump());
    for check in [
        "manual_mode",
        "segments_listed",
        "library_listed",
        "git_news_text_only",
        "news_voiced",
        "written_text_only",
        "edited",
        "hand_voiced",
        "edit_of_voiced_is_text_only_again",
        "air_now_wrote_aired",
        "scheduled_and_saved",
        "in_n_min_aired_once",
        "in_n_min_wrote_aired",
        "in_n_min_left_the_schedule",
        "after_track_aired_once",
        "schedule_empty",
        "deleted",
        "library_not_deletable",
        "manual_never_auto_aired",
    ] {
        assert_eq!(s["checks"][check], true, "{check}: {}", run.dump());
    }
    // The scheduled ones aired over the music / between tracks.
    let on_air = run.named("on_air");
    assert_eq!(on_air.len(), 3, "{}", run.dump());
    assert_eq!(
        (
            on_air[0]["scheduled"].clone(),
            on_air[0]["between_tracks"].clone()
        ),
        (json!(false), json!(false))
    );
    assert_eq!(
        (
            on_air[1]["scheduled"].clone(),
            on_air[1]["between_tracks"].clone()
        ),
        (json!(true), json!(false))
    );
    assert_eq!(
        on_air[1]["effect"], "am_1930s",
        "the voice's segment gets the radio sound"
    );
    assert_eq!(
        (
            on_air[2]["scheduled"].clone(),
            on_air[2]["between_tracks"].clone()
        ),
        (json!(true), json!(true))
    );
    assert_eq!(run.named("between_tracks").len(), 1);
    // aired/: one file per airing, aired v1 shape; fx-002 never aired.
    // The library station-id aired twice (air now, then after the track):
    // the first keeps <id>.aired.json, the repeat gets a stamped name.
    let mut aired: Vec<String> = std::fs::read_dir(home.join("aired"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    aired.sort();
    assert_eq!(aired.len(), 3, "{aired:?}");
    assert!(aired.iter().any(|a| a == "lib-station-id-F.aired.json"));
    assert!(
        aired
            .iter()
            .any(|a| a.starts_with("lib-station-id-F.2") && a.ends_with(".aired.json"))
    );
    assert!(aired.iter().any(|a| a.starts_with("git-news-")));
    assert!(!home.join("aired/fx-002-roundup.aired.json").exists());
    for a in &aired {
        let v = read(&home.join("aired").join(a));
        assert_eq!(
            (v["v"].clone(), v["completed"].clone()),
            (json!(1), json!(true)),
            "{v}"
        );
    }
    // The script the player wrote, then edited, was deleted at the end;
    // the git-news script and its segment are there.
    let scripts: Vec<PathBuf> = std::fs::read_dir(home.join("scripts"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(scripts.len(), 1, "{scripts:?}");
    assert_eq!(read(&scripts[0])["v"], 1);
    // The old voice of the edited script went aside, not away.
    assert!(
        home.join("state/replaced")
            .read_dir()
            .unwrap()
            .next()
            .is_some()
    );
    // The schedule file is empty again; the tools logged.
    assert_eq!(
        read(&home.join("state/player-schedule.json"))["entries"],
        json!([])
    );
    let writer_log = std::fs::read_to_string(home.join("logs/writer.log")).unwrap();
    assert!(writer_log.contains("fake writer: git-news"), "{writer_log}");
    let voice_log = std::fs::read_to_string(home.join("logs/voice.log")).unwrap();
    assert!(voice_log.contains("fake voice: rendering"), "{voice_log}");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_written_script_is_valid_script_v1() {
    let home = home();
    // Stop right after the hand-written script exists: a voice without
    // render keeps it as written.
    let run = headless(&home, &["--studio-test"], &[("FAKE_VOICE_NO_RENDER", "1")]);
    assert!(run.ok, "{}", run.dump());
    let hand: Vec<PathBuf> = std::fs::read_dir(home.join("scripts"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("hand-")
        })
        .collect();
    assert_eq!(hand.len(), 1);
    let v = read(&hand[0]);
    assert_eq!(v["v"], 1);
    assert_eq!(v["kind"], "aside");
    assert_eq!(
        v["text"],
        "¡Buenas noches, señoras y señores! ¿Listos para la música?\nДобрый вечер, дамы и господа."
    );
    assert_eq!(
        v["sources"],
        json!([{"type": "station", "title": "written by hand"}])
    );
    let created = chrono::DateTime::parse_from_rfc3339(v["created_at"].as_str().unwrap()).unwrap();
    let expires = chrono::DateTime::parse_from_rfc3339(v["expires_at"].as_str().unwrap()).unwrap();
    assert_eq!((expires - created).num_days(), 7);
    let keys: Vec<&String> = v.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        [
            "created_at",
            "expires_at",
            "id",
            "kind",
            "priority",
            "sources",
            "target_seconds",
            "text",
            "v"
        ]
    );
    // And the contract's own validator agrees (a dev tool; skipped
    // without python3 + jsonschema).
    let validate = crate_dir().join("../contracts/validate.py");
    if let Ok(out) = Command::new("python3")
        .arg(&validate)
        .arg(home.join("scripts"))
        .output()
    {
        let text = String::from_utf8_lossy(&out.stdout).to_string()
            + &String::from_utf8_lossy(&out.stderr);
        if !text.contains("No module named") {
            assert!(out.status.success(), "{text}");
            assert!(text.contains("0 errors"), "{text}");
        }
    }
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_voice_without_render_says_so_and_the_rest_keeps_working() {
    let home = home();
    let run = headless(&home, &["--studio-test"], &[("FAKE_VOICE_NO_RENDER", "1")]);
    assert!(run.ok, "{}", run.dump());
    let done: Vec<&Value> = run
        .named("job_done")
        .into_iter()
        .filter(|d| d["tool"] == "voice")
        .collect();
    assert_eq!(done.len(), 1, "{}", run.dump());
    assert_eq!(done[0]["message"], "voice: render not available");
    assert_eq!(done[0]["no_render"], true);
    let checks = &run.summary()["studio_test"]["checks"];
    for check in [
        "no_render_reported",
        "news_still_text_only",
        "write_still_works",
        "air_now_still_works",
        "air_now_wrote_aired",
    ] {
        assert_eq!(checks[check], true, "{check}: {}", run.dump());
    }
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_set_but_missing_tool_binary_is_named() {
    let home = home();
    let run = headless(
        &home,
        &["--studio-test", "--seconds", "5"],
        &[("RADIO_WRITER_BIN", "/nonexistent/radio-writer")],
    );
    assert!(!run.ok, "nothing to voice: the test fails");
    let studio = run.named("studio");
    assert_eq!(
        studio[0]["message"],
        "writer: RADIO_WRITER_BIN is set to /nonexistent/radio-writer, which does not exist",
        "{}",
        run.dump()
    );
    std::fs::remove_dir_all(home).unwrap();
}

/// A silent 16-bit mono WAV of `seconds` seconds: the "music".
fn silent_wav(path: &Path, seconds: u32) {
    let rate = 8000u32;
    let data_len = rate * 2 * seconds;
    let mut bytes = Vec::with_capacity(44 + data_len as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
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
fn a_saved_schedule_airs_after_a_restart_and_manual_mode_leaves_segments_alone() {
    let home = home();
    // What a previous run saved: one entry already due, one after this track.
    let due = chrono::Utc::now() - chrono::TimeDelta::minutes(1);
    let file = json!({"v": 1, "entries": [
        {"n": 1, "jingle": "lib:lib-station-id-F", "title": "station-id", "kind": "station_id",
         "when": {"type": "at", "at": due}, "said": "in 5 min", "added_at": due},
        {"n": 2, "jingle": "lib:lib-station-id-F", "title": "station-id", "kind": "station_id",
         "when": {"type": "after_track"}, "said": "after this track", "added_at": due},
    ]});
    std::fs::create_dir_all(home.join("state")).unwrap();
    std::fs::write(home.join("state/player-schedule.json"), file.to_string()).unwrap();
    let music = home.join("music.wav");
    silent_wav(&music, 8);
    let run = headless(
        &home,
        &["--url", music.to_str().unwrap(), "--seconds", "16"],
        &[],
    );
    let on_air = run.named("on_air");
    assert_eq!(on_air.len(), 2, "{}", run.dump());
    assert_eq!(on_air[0]["between_tracks"], false);
    assert_eq!(on_air[1]["between_tracks"], true);
    assert!(
        on_air
            .iter()
            .all(|e| e["id"] == "lib-station-id-F" && e["scheduled"] == true)
    );
    assert_eq!(run.named("aired").len(), 2, "{}", run.dump());
    assert_eq!(
        read(&home.join("state/player-schedule.json"))["entries"],
        json!([])
    );
    // fx-002 waited in segments/ the whole time: manual mode never aired it.
    assert!(
        run.events.iter().all(|e| e["id"] != "fx-002-roundup"),
        "{}",
        run.dump()
    );
    assert!(!home.join("aired/fx-002-roundup.aired.json").exists());
    std::fs::remove_dir_all(home).unwrap();
}
