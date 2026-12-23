//! The real-model integration test (tests/render_fixture.rs) loads the TTS model: ~2 GB of RAM
//! and a minute of GPU. It runs only when asked for with `RADIO_VOICE_REAL_TESTS=1`
//! (`make -C voice test-real`); otherwise this sets `cfg(real_tests_off)` and the test is
//! marked #[ignore], also on a machine that has the weights (`make ci`, scripts/release.sh).
//! The test itself checks that the weights are there (`radio-voice model-dir`).

fn main() {
    println!("cargo::rustc-check-cfg=cfg(real_tests_off)");
    println!("cargo::rerun-if-env-changed=RADIO_VOICE_REAL_TESTS");
    // Only the env var decides: no file is watched but this script (a nonexistent watched path
    // would rerun the build script on every build).
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("RADIO_VOICE_REAL_TESTS").as_deref() != Ok("1") {
        println!("cargo::rustc-cfg=real_tests_off");
    }
}
