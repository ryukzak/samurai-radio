//! Real-model render of contracts/fixtures/scripts/fx-003-station-id.script.json.
//! These tests load the TTS model, so they run only with `RADIO_VOICE_REAL_TESTS=1`
//! (`make -C voice test-real`); otherwise build.rs marks them #[ignore]. Asked for, they fail
//! when the weights are missing (`make models-base`).

use std::path::{Path, PathBuf};
use std::process::Command;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// The weights must be there when the real tests are asked for: `radio-voice model-dir` (the
/// binary's own lookup) with the test's RADIO_HOME.
fn require_models(home: &Path) {
    let r = Command::new(env!("CARGO_BIN_EXE_radio-voice"))
        .arg("model-dir")
        .env("RADIO_HOME", home)
        .output()
        .unwrap();
    assert!(
        r.status.success(),
        "RADIO_VOICE_REAL_TESTS=1 but no voice model (make models-base): {}",
        String::from_utf8_lossy(&r.stderr)
    );
}

#[test]
#[cfg_attr(
    real_tests_off,
    ignore = "loads the TTS model: RADIO_VOICE_REAL_TESTS=1 (make -C voice test-real)"
)]
fn renders_station_id_fixture_with_the_real_model() {
    let home = std::env::temp_dir().join(format!("rv-it-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    require_models(&home);
    let out = home.join("segments");
    std::fs::create_dir_all(&out).unwrap();
    let script = repo().join("contracts/fixtures/scripts/fx-003-station-id.script.json");
    let r = Command::new(env!("CARGO_BIN_EXE_radio-voice"))
        .args([
            "render",
            script.to_str().unwrap(),
            "--out-dir",
            out.to_str().unwrap(),
        ])
        .env("RADIO_HOME", &home) // no config.toml -> defaults
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&r.stderr);
    assert!(r.status.success(), "render failed:\n{stderr}");
    let seg_path = out.join("fx-003-station-id.segment.json");
    assert_eq!(
        String::from_utf8_lossy(&r.stdout).trim(),
        seg_path.display().to_string()
    );

    let seg: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&seg_path).unwrap()).unwrap();
    assert_eq!(seg["v"], 1);
    assert_eq!(seg["id"], "fx-003-station-id");
    assert_eq!(seg["script_id"], "fx-003-station-id");
    assert_eq!(seg["kind"], "station_id");
    assert_eq!(seg["priority"], 10);
    // Default bake_effect = true: the chain is baked in, so the segment has no `effect`.
    assert!(seg.get("effect").is_none(), "{seg}");
    assert_eq!(
        seg["transcript"],
        "You're listening to Samurai Radio! ... Stay tuned!"
    );
    let dur = seg["duration_seconds"].as_f64().unwrap();
    // intro 0.2 + chime 1.74 + gap 0.35 + ~2-4 s of speech + outro 0.4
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
    match Command::new("python3")
        .arg(repo().join("contracts/validate.py"))
        .arg(&out)
        .output()
    {
        Ok(v) => {
            let text = String::from_utf8_lossy(&v.stdout);
            eprintln!("validate.py: {}", text.trim());
            assert!(
                v.status.success(),
                "validate.py failed:\n{text}{}",
                String::from_utf8_lossy(&v.stderr)
            );
        }
        Err(e) => eprintln!("validate.py not run: {e}"),
    }
    std::fs::remove_dir_all(&home).unwrap();
}

/// A three-language line through `preview`: one render, each sentence in its own language,
/// the am_1930s chain always baked in.
#[test]
#[cfg_attr(
    real_tests_off,
    ignore = "loads the TTS model: RADIO_VOICE_REAL_TESTS=1 (make -C voice test-real)"
)]
fn renders_a_three_language_line_with_the_real_model() {
    let home = std::env::temp_dir().join(format!("rv-it3-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    require_models(&home);
    std::fs::create_dir_all(home.join("config")).unwrap();
    // bake_effect = false in the settings: the preview bakes the chain anyway.
    std::fs::write(home.join("config/voice.toml"), "bake_effect = false\n").unwrap();
    let line = "Good evening, ladies and gentlemen! Добрый вечер, друзья! ¡Buenas noches, amigos! This is Samurai Radio.";
    let r = Command::new(env!("CARGO_BIN_EXE_radio-voice"))
        .args(["preview", "--text", line])
        .env("RADIO_HOME", &home)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&r.stderr);
    assert!(r.status.success(), "preview failed:\n{stderr}");
    let langs: Vec<&str> = stderr
        .lines()
        .filter_map(|l| {
            l.trim_start()
                .strip_prefix('[')?
                .split_once("] [")?
                .1
                .get(..2)
        })
        .collect();
    assert_eq!(langs, ["en", "ru", "es", "en"], "{stderr}");
    assert!(!stderr.contains("hit frame cap"), "{stderr}");
    let dir = home.join("cache/voice/preview");
    let wav = dir.join("preview.wav");
    assert_eq!(
        String::from_utf8_lossy(&r.stdout).trim(),
        wav.display().to_string()
    );
    let seg: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("preview.segment.json")).unwrap())
            .unwrap();
    assert!(seg.get("effect").is_none(), "preview must be baked: {seg}");
    assert_eq!(seg["transcript"], line);
    let dur = seg["duration_seconds"].as_f64().unwrap();
    // intro 0.4 + chime 1.74 + gap 0.35 + ~6-10 s of speech + outro 0.6
    assert!((6.0..20.0).contains(&dur), "duration {dur}");
    let lufs = seg["loudness_lufs"].as_f64().unwrap();
    assert!((lufs + 16.0).abs() < 1.5, "loudness {lufs}");
    std::fs::remove_dir_all(&home).unwrap();
}
