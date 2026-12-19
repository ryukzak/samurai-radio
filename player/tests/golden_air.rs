//! R0 safety net: the headless air test (`--headless --air-test --ao null`,
//! the `make demo-p3-headless` run) as a golden file. Its JSON lines, with
//! what depends on timing left out, must stay byte-identical across
//! refactors: tests/golden/air-test.jsonl. `UPDATE_GOLDEN=1` rewrites it
//! (only for an intended, reviewed change of behaviour).
//!
//! Left out: the clock (`t`), pids, positions, and the events whose count
//! depends on timing (position, volume ramp steps, mpv's duration, loading,
//! buffering, playing and paused notices).

use serde_json::Value;
use std::path::Path;
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_radio-player");

/// Events whose number or order depends on timing.
const VOLATILE_EVENTS: &[&str] = &[
    "position",
    "volume",
    "duration",
    "buffering",
    "playing",
    "loading",
    "paused",
];

/// Fields that depend on timing or on the machine.
const VOLATILE_FIELDS: &[&str] = &[
    "t",
    "mpv_pid",
    "segment_mpv_pid",
    "music_volume",
    "first_position",
    "last_position",
];

fn strip(v: &mut Value, home: &str) {
    match v {
        Value::Object(m) => {
            for k in VOLATILE_FIELDS {
                m.remove(*k);
            }
            for x in m.values_mut() {
                strip(x, home);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| strip(x, home)),
        Value::String(s) if s.contains(home) => *s = s.replace(home, "$RADIO_HOME"),
        _ => {}
    }
}

/// The normalized JSON lines of one run.
pub fn normalize(stdout: &str, home: &str) -> String {
    let mut out = String::new();
    for line in stdout.lines() {
        let mut v: Value =
            serde_json::from_str(line).unwrap_or_else(|e| panic!("not JSON: {line}: {e}"));
        let event = v["event"].as_str().unwrap_or_default();
        if VOLATILE_EVENTS.contains(&event) {
            continue;
        }
        strip(&mut v, home);
        out.push_str(&v.to_string());
        out.push('\n');
    }
    out
}

#[test]
fn the_headless_air_test_matches_its_golden_file() {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    // demo/p3-home.sh copies the feed cache from $HOME/.samurai-radio when
    // there: an empty HOME keeps the run independent of this machine.
    let tmp = std::env::temp_dir().join(format!("radio-golden-air-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let made = Command::new("sh")
        .arg(crate_dir.join("demo/p3-home.sh"))
        .env("HOME", &tmp)
        .env("TMPDIR", &tmp)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    let home = String::from_utf8(made.stdout).unwrap().trim().to_string();
    let run = Command::new(BIN)
        .args([
            "--headless",
            "--air-test",
            "--ao",
            "null",
            "--url",
            "av://lavfi:sine=frequency=220:sample_rate=44100",
        ])
        .env("RADIO_HOME", &home)
        .env("HOME", &tmp)
        .output()
        .unwrap();
    let stdout = String::from_utf8(run.stdout).unwrap();
    assert!(run.status.success(), "air test failed:\n{stdout}");
    let got = normalize(&stdout, &home);
    let path = crate_dir.join("tests/golden/air-test.jsonl");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &got).unwrap();
    }
    let want = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e} (UPDATE_GOLDEN=1 writes it)", path.display()));
    if got != want {
        let first = got
            .lines()
            .zip(want.lines())
            .position(|(a, b)| a != b)
            .unwrap_or(got.lines().count().min(want.lines().count()));
        panic!(
            "the air test differs from {} at line {}:\n got: {}\nwant: {}\n\nfull run:\n{got}",
            path.display(),
            first + 1,
            got.lines().nth(first).unwrap_or("<end>"),
            want.lines().nth(first).unwrap_or("<end>"),
        );
    }
    let _ = std::fs::remove_dir_all(&tmp);
}
