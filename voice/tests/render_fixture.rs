//! Real-model render of contracts/fixtures/scripts/fx-003-station-id.script.json.
//! Marked #[ignore] at build time when the model weights are absent (see build.rs).

use std::path::{Path, PathBuf};
use std::process::Command;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

#[test]
#[cfg_attr(models_absent, ignore = "Qwen3-TTS 0.6B Base not in voice/models (make models-base)")]
fn renders_station_id_fixture_with_the_real_model() {
    let home = std::env::temp_dir().join(format!("rv-it-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let out = home.join("segments");
    std::fs::create_dir_all(&out).unwrap();
    let script = repo().join("contracts/fixtures/scripts/fx-003-station-id.script.json");
    let r = Command::new(env!("CARGO_BIN_EXE_radio-voice"))
        .args(["render", script.to_str().unwrap(), "--out-dir", out.to_str().unwrap()])
        .env("RADIO_HOME", &home) // no config/voice.toml -> defaults
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&r.stderr);
    assert!(r.status.success(), "render failed:\n{stderr}");
    let seg_path = out.join("fx-003-station-id.segment.json");
    assert_eq!(String::from_utf8_lossy(&r.stdout).trim(), seg_path.display().to_string());

    let seg: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&seg_path).unwrap()).unwrap();
    assert_eq!(seg["v"], 1);
    assert_eq!(seg["id"], "fx-003-station-id");
    assert_eq!(seg["script_id"], "fx-003-station-id");
    assert_eq!(seg["kind"], "station_id");
    assert_eq!(seg["priority"], 10);
    assert_eq!(seg["effect"], "am_1930s");
    assert_eq!(seg["transcript"], "You're listening to Samurai Radio! ... Stay tuned!");
    let dur = seg["duration_seconds"].as_f64().unwrap();
    // intro 0.4 + chime 1.74 + gap 0.35 + ~2-4 s of speech + outro 0.6
    assert!((4.0..12.0).contains(&dur), "duration {dur}");
    let lufs = seg["loudness_lufs"].as_f64().unwrap();
    assert!((lufs + 16.0).abs() < 1.5, "loudness {lufs}");
    let audio = out.join(seg["audio"].as_str().unwrap());
    assert!(audio.is_file());
    let leftovers: Vec<_> = std::fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    // The contract validator (a dev tool), when python3 + jsonschema are available.
    match Command::new("python3").arg(repo().join("contracts/validate.py")).arg(&out).output() {
        Ok(v) => {
            let text = String::from_utf8_lossy(&v.stdout);
            eprintln!("validate.py: {}", text.trim());
            assert!(v.status.success(), "validate.py failed:\n{text}{}", String::from_utf8_lossy(&v.stderr));
        }
        Err(e) => eprintln!("validate.py not run: {e}"),
    }
    std::fs::remove_dir_all(&home).unwrap();
}
