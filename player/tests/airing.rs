//! P3 through the real binary and real mpvs, always silent (`--ao null`,
//! headless): the settings descriptor, airing fixture segments over the
//! music (priority, expiry, aired/ files), the live radio effect, the pause
//! fades, and failing episodes being skipped. Each test has its own
//! temporary `$RADIO_HOME`; no network is needed.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_radio-player");

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../contracts/fixtures")
        .canonicalize()
        .unwrap()
}

/// A fresh `$RADIO_HOME` for one test.
fn home(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("radio-player-p3-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Copies a fixture segment (JSON + audio) into `home/segments`, with
/// `"effect": "am_1930s"` added when `effect`.
fn add_segment(home: &Path, id: &str, effect: bool) {
    let dir = home.join("segments");
    std::fs::create_dir_all(&dir).unwrap();
    let src = fixtures().join("segments");
    let mut json: Value =
        serde_json::from_slice(&std::fs::read(src.join(format!("{id}.segment.json"))).unwrap())
            .unwrap();
    if effect {
        json["effect"] = json!("am_1930s");
    }
    let audio = json["audio"].as_str().unwrap().to_string();
    std::fs::copy(src.join(&audio), dir.join(&audio)).unwrap();
    std::fs::write(dir.join(format!("{id}.segment.json")), json.to_string()).unwrap();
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
    fn index(&self, pred: impl Fn(&Value) -> bool) -> usize {
        self.events
            .iter()
            .position(pred)
            .unwrap_or_else(|| panic!("not found in\n{}", self.dump()))
    }
    fn dump(&self) -> String {
        self.events
            .iter()
            .filter(|e| e["event"] != "position")
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
            .join("\n")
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

#[test]
fn the_settings_descriptor_is_printed_and_valid() {
    let out = Command::new(BIN)
        .args(["settings", "--schema"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let d = radio_player::settings::Descriptor::parse(&text).unwrap();
    assert_eq!(
        (d.v, d.track.as_str(), d.title.as_str()),
        (1, "player", "Player")
    );
    let keys: Vec<&str> = d.settings.iter().map(|s| s.key.as_str()).collect();
    for k in [
        "hiss",
        "crackle",
        "hum",
        "low_cut",
        "high_cut",
        "saturation",
        "echo",
        "wow",
        "min_gap_minutes",
        "max_per_hour",
        "duck_level",
        "fade_seconds",
    ] {
        assert!(keys.contains(&k), "{k} missing");
    }
    let bad = Command::new(BIN).args(["settings"]).output().unwrap();
    assert_eq!(bad.status.code(), Some(2));
}

/// The whole of P3 in one run: settings through the form, two fixture
/// segments aired by priority (the first with the live radio effect),
/// the expired one skipped, live slider moves heard by mpv, fades.
#[test]
fn airs_by_priority_with_the_live_effect_and_fades() {
    let home = home("air");
    add_segment(&home, "fx-003-station-id", false);
    add_segment(&home, "fx-001-breaking", true);
    add_segment(&home, "fx-004-expired", false);
    let music = home.join("music.wav");
    silent_wav(&music, 120);
    let run = headless(&home, &["--air-test", "--url", music.to_str().unwrap()]);
    assert!(run.ok, "exit status was not 0:\n{}", run.dump());

    // Settings: saved through the form to [player] of config.toml.
    let toml = std::fs::read_to_string(home.join("config.toml")).unwrap();
    assert!(toml.contains("min_gap_minutes = 0"), "{toml}");
    assert!(toml.contains("low_cut = 400"), "{toml}");
    assert!(toml.contains("wow = 0.0"), "{toml}");
    assert!(toml.contains("[player]"), "{toml}");
    assert!(
        std::fs::read_dir(&home).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains(".tmp")),
        "no tmp file left"
    );

    // Priority 90 before priority 10; the expired one never on air.
    let on_air = run.named("on_air");
    let ids: Vec<&str> = on_air.iter().map(|e| e["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        ["fx-001-breaking", "fx-003-station-id"],
        "{}",
        run.dump()
    );
    assert_eq!(on_air[0]["effect"], "am_1930s");
    assert_eq!(on_air[1]["effect"], "none");
    assert_eq!(run.first("skipped")["id"], "fx-004-expired");
    assert!(!home.join("aired/fx-004-expired.aired.json").exists());

    // The music ducks before each segment and comes back after.
    let duck = run.index(|e| e["event"] == "duck" && e["id"] == "fx-001-breaking");
    let air = run.index(|e| e["event"] == "on_air" && e["id"] == "fx-001-breaking");
    let back = run.index(|e| e["event"] == "music_back");
    assert!(duck < air && air < back);
    let between: Vec<f64> = run.events[duck..air]
        .iter()
        .filter(|e| e["event"] == "volume")
        .map(|e| e["music"].as_f64().unwrap())
        .collect();
    assert!(
        between.windows(2).all(|w| w[1] < w[0]),
        "ramps down: {between:?}"
    );
    // The first volume line after on_air (other lines may come between).
    let ducked = run.events[air..]
        .iter()
        .find(|e| e["event"] == "volume")
        .expect("a volume line after on_air");
    assert!(
        (ducked["music"].as_f64().unwrap() - 53.13).abs() < 0.01,
        "15 % ducked"
    );
    assert_eq!(run.events[back]["volume"], 100.0);

    // The effect: the graph set, then live commands, then a rebuild; mpv
    // said success to each.
    let filters = run.named("filter");
    let ops: Vec<&str> = filters.iter().map(|f| f["op"].as_str().unwrap()).collect();
    assert_eq!(ops[0], "set");
    assert!(
        ops.contains(&"command") && ops.contains(&"rebuild"),
        "{ops:?}"
    );
    assert!(
        filters.iter().all(|f| f["mpv"] == "success"),
        "{}",
        run.dump()
    );
    let targets: Vec<&str> = filters
        .iter()
        .filter_map(|f| f["target"].as_str())
        .collect();
    for t in [
        "highpass@lc1",
        "highpass@lc2",
        "volume@drive",
        "acrusher@grit",
        "amix@mix",
    ] {
        assert!(targets.contains(&t), "{t} not commanded: {targets:?}");
    }
    let readbacks = run.named("filter_readback");
    let last = readbacks.last().unwrap();
    assert_eq!(last["highpass"], "highpass@lc1=f=400");
    assert_eq!(last["vibrato"], "vibrato=f=0.6:d=0");
    // All live changes happened while the effect segment was on air.
    let ended = run.index(|e| e["event"] == "aired" && e["id"] == "fx-001-breaking");
    let last_filter = run
        .events
        .iter()
        .rposition(|e| e["event"] == "filter" && e["op"] == "rebuild")
        .unwrap();
    assert!(air < last_filter && last_filter < ended);

    // aired/ files: complete, in contract shape.
    for (id, kind, played) in [
        ("fx-001-breaking", "breaking", 10.7),
        ("fx-003-station-id", "station_id", 2.95),
    ] {
        let a: Value = serde_json::from_slice(
            &std::fs::read(home.join(format!("aired/{id}.aired.json"))).unwrap(),
        )
        .unwrap();
        assert_eq!(a["v"], 1);
        assert_eq!(a["id"], id);
        assert_eq!(a["script_id"], id);
        assert_eq!(a["kind"], kind);
        assert_eq!(a["completed"], true);
        assert_eq!(a["played_seconds"], played);
        assert!(a["aired_at"].as_str().unwrap().ends_with('Z'));
        assert!(a["transcript"].as_str().unwrap().len() > 10);
        assert_eq!(a.as_object().unwrap().len(), 8, "no extra fields");
    }

    // Space: fade out to 0, then pause; space: unpause, fade in to 100.
    let fades = run.named("fade");
    assert_eq!(fades[0]["direction"], "out");
    assert_eq!(fades[1]["done"], true);
    assert_eq!(fades[2]["direction"], "in");
    let paused = run.index(|e| e["event"] == "paused" && e["paused"] == true);
    let out_done = run.index(|e| e["event"] == "fade" && e["done"] == true);
    assert!(out_done <= paused);
    let summary = run.first("summary");
    let t = &summary["air_test"];
    assert_eq!(t["ok"], true, "{summary}");
    assert_eq!(t["fade_out_then_paused"], true);
    assert_eq!(t["fade_in_to_full"], true);
    assert_eq!(t["expired_skipped"], json!(["fx-004-expired"]));
    assert_eq!(summary["stopped_by"], "air-test");
    std::fs::remove_dir_all(&home).unwrap();
}

/// A feed cache, fetched "now": #3 and #2 are missing files, #1 plays.
fn broken_feed(home: &Path, broken: &[u32]) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let episodes: Vec<Value> = [3u32, 2, 1]
        .iter()
        .map(|&n| {
            let url = if broken.contains(&n) {
                home.join(format!("missing-{n}.mp3")).display().to_string()
            } else {
                fixtures()
                    .join("segments/fx-003-station-id.m4a")
                    .display()
                    .to_string()
            };
            json!({"number": n, "title": format!("Fixture {n}"), "url": url,
                   "length_bytes": 0, "duration_seconds": 3})
        })
        .collect();
    let cache = json!({"v": 1, "source": "test", "fetched_at_unix": now, "episodes": episodes});
    std::fs::create_dir_all(home.join("cache")).unwrap();
    std::fs::write(home.join("cache/mfp.json"), cache.to_string()).unwrap();
}

#[test]
fn episodes_that_fail_are_skipped_and_three_in_a_row_stop() {
    let home = home("skip");
    broken_feed(&home, &[3, 2]);
    let run = headless(&home, &["--episode", "3", "--seconds", "4"]);
    let advances = run.named("advance");
    assert!(advances.len() >= 2, "{}", run.dump());
    assert_eq!(
        (advances[0]["from"].as_u64(), advances[0]["to"].as_u64()),
        (Some(3), Some(2))
    );
    assert_eq!(
        (advances[1]["from"].as_u64(), advances[1]["to"].as_u64()),
        (Some(2), Some(1))
    );
    assert!(run.ok, "#1 played: {}", run.dump());

    let home2 = self::home("skip-all");
    broken_feed(&home2, &[3, 2, 1]);
    let run = headless(&home2, &["--episode", "3", "--seconds", "15"]);
    assert_eq!(run.named("advance").len(), 2, "{}", run.dump());
    assert_eq!(
        run.first("summary")["stopped_by"],
        "ended",
        "{}",
        run.dump()
    );
    assert!(!run.ok);
    std::fs::remove_dir_all(&home).unwrap();
    std::fs::remove_dir_all(&home2).unwrap();
}

/// Renders `fx-002-roundup.m4a` through a graph with mpv (`--ao=pcm`, no
/// sound) and returns (rms dBFS, peak 0–1) of the 16-bit result.
fn render(graph: Option<&str>, out: &Path) -> (f64, f64) {
    let mpv = radio_player::mpv::find_mpv().expect("mpv");
    let mut cmd = Command::new(mpv);
    cmd.args([
        "--no-config",
        "--no-video",
        "--really-quiet",
        "--ao=pcm",
        "--audio-format=s16",
    ])
    .arg(format!("--ao-pcm-file={}", out.display()));
    if let Some(g) = graph {
        cmd.arg(format!("--af={}", radio_player::mpv::af_value(g)));
    }
    let status = cmd
        .arg(fixtures().join("segments/fx-002-roundup.m4a"))
        .status()
        .unwrap();
    assert!(status.success());
    let bytes = std::fs::read(out).unwrap();
    let samples: Vec<f64> = bytes[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| f64::from(i16::from_le_bytes(*c)) / 32768.)
        .collect();
    let rms = (samples.iter().map(|s| s * s).sum::<f64>() / samples.len() as f64).sqrt();
    let peak = samples.iter().fold(0f64, |m, s| m.max(s.abs()));
    (20. * rms.log10(), peak)
}

#[test]
fn the_radio_graph_renders_at_a_sane_level_at_both_extremes() {
    use radio_player::player_settings::PlayerSettings;
    let home = home("render");
    let (dry, _) = render(None, &home.join("dry.wav"));
    let mut sound = PlayerSettings::default().radio;
    let (rms, peak) = render(Some(&sound.graph()), &home.join("default.wav"));
    assert!(
        (rms - dry).abs() < 9.,
        "default {rms:.1} dB vs dry {dry:.1} dB"
    );
    assert!(peak <= 0.9, "the limiter holds: {peak}");
    sound.hiss = 1.;
    sound.crackle = 1.;
    sound.hum = 1.;
    sound.saturation = 1.;
    sound.echo = 1.;
    sound.wow = 1.;
    sound.low_cut = 500.;
    sound.high_cut = 2500.;
    let (rms_hot, peak_hot) = render(Some(&sound.graph()), &home.join("hot.wav"));
    assert!(
        (rms_hot - dry).abs() < 12.,
        "extreme {rms_hot:.1} dB vs dry {dry:.1} dB"
    );
    assert!(peak_hot <= 0.9, "{peak_hot}");
    eprintln!(
        "dry {dry:.1} dB, default {rms:.1} dB peak {peak:.2}, extreme {rms_hot:.1} dB peak {peak_hot:.2}"
    );
    std::fs::remove_dir_all(&home).unwrap();
}
