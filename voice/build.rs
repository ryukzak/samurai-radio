//! Sets `cfg(models_absent)` when the clone model is not on disk, so the real-model integration
//! test is marked #[ignore] instead of failing on a machine without the weights.
use std::path::PathBuf;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(models_absent)");
    println!("cargo::rerun-if-env-changed=RADIO_VOICE_MODELS");
    let models = std::env::var_os("RADIO_VOICE_MODELS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("models")
        });
    let needed = [
        models.join("0.6b-base/model.safetensors"),
        models.join("speech_tokenizer/model.safetensors"),
    ];
    for p in &needed {
        println!("cargo::rerun-if-changed={}", p.display());
    }
    if !needed.iter().all(|p| p.exists()) {
        println!("cargo::rustc-cfg=models_absent");
    }
}
