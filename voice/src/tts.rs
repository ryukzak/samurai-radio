//! Qwen3-TTS rendering through the qwen3-tts crate (Candle, Metal on Apple Silicon).

use crate::audio;
use crate::lang::{self, Lang};
use crate::text::{self, Split};
use anyhow::{Context, Result, bail};
use qwen3_tts::{AudioBuffer, Language, Qwen3TTS, SynthesisOptions, VoiceClonePrompt};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// The voice models folder: the one lookup every command (and, through `radio-voice model-dir`,
/// every script) uses. `$RADIO_VOICE_MODELS` if set; else the first of `voice/models` of the build
/// checkout (may be a symlink), `$RADIO_HOME/models`, `~/.samurai-radio/models` that has the clone
/// model; else `voice/models` (so the error names it).
pub fn default_models_dir() -> PathBuf {
    let var = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    pick_models_dir(
        var("RADIO_VOICE_MODELS"),
        Path::new(env!("CARGO_MANIFEST_DIR")).join("models"),
        var("RADIO_HOME"),
        var("HOME"),
    )
}

fn pick_models_dir(
    env: Option<PathBuf>,
    build: PathBuf,
    radio_home: Option<PathBuf>,
    home: Option<PathBuf>,
) -> PathBuf {
    if let Some(dir) = env {
        return dir;
    }
    let candidates = [
        Some(build.clone()),
        radio_home.map(|h| h.join("models")),
        home.map(|h| h.join(".samurai-radio/models")),
    ];
    candidates
        .into_iter()
        .flatten()
        .find(|d| d.join(CLONE_MODEL).is_dir())
        .unwrap_or(build)
}

/// The clone model and the speech tokenizer are both in `dir`.
pub fn models_present(dir: &Path) -> bool {
    dir.join(CLONE_MODEL).join("model.safetensors").is_file()
        && dir
            .join("speech_tokenizer")
            .join("model.safetensors")
            .is_file()
}

pub const DESIGN_MODEL: &str = "1.7b-voicedesign";
pub const CLONE_MODEL: &str = "0.6b-base";

/// Sampling knobs shared by design and clone.
#[derive(Debug, Clone)]
pub struct Knobs {
    pub seed: u64,
    pub temperature: f64,
    pub top_p: f64,
}

impl Knobs {
    fn options(&self, chunk_text: &str) -> SynthesisOptions {
        SynthesisOptions {
            seed: Some(self.seed),
            temperature: self.temperature,
            top_p: self.top_p,
            max_length: text::max_frames_for(chunk_text),
            ..Default::default()
        }
    }
}

/// Qwen3-TTS language tag for a detected sentence language. The same station reference is used
/// for every language (a cross-lingual clone).
pub fn qwen_language(l: Lang) -> Language {
    match l {
        Lang::En => Language::English,
        Lang::Ru => Language::Russian,
        Lang::Es => Language::Spanish,
    }
}

/// What to condition the voice on.
pub enum Voice<'a> {
    Design { description: &'a str },
    Clone { prompt: &'a VoiceClonePrompt },
}

/// Per-run statistics, printed as one JSON line on stderr and optionally written to a file.
#[derive(Debug, Default)]
pub struct Stats {
    pub model: String,
    pub mode: &'static str,
    pub chunks: usize,
    pub chars: usize,
    pub load_s: f64,
    pub prompt_s: f64,
    pub synth_s: f64,
    pub audio_s: f64,
}

impl Stats {
    pub fn to_json(&self) -> String {
        format!(
            "{{\"model\":\"{}\",\"mode\":\"{}\",\"chunks\":{},\"chars\":{},\"load_s\":{:.2},\"prompt_s\":{:.2},\"synth_s\":{:.2},\"audio_s\":{:.2},\"rtf\":{:.3}}}",
            self.model,
            self.mode,
            self.chunks,
            self.chars,
            self.load_s,
            self.prompt_s,
            self.synth_s,
            self.audio_s,
            if self.audio_s > 0.0 {
                self.synth_s / self.audio_s
            } else {
                0.0
            }
        )
    }
}

pub fn load_model(dir: &Path, device: &str) -> Result<Qwen3TTS> {
    if !dir.join("model.safetensors").exists() {
        bail!(
            "model not found in {} (run `make models-design` / `make models-base`)",
            dir.display()
        );
    }
    let device = qwen3_tts::parse_device(device)?;
    eprintln!("device: {}", qwen3_tts::device_info(&device));
    Qwen3TTS::from_pretrained(dir.to_str().context("non-UTF-8 model path")?, device)
}

/// Build a clone prompt from our own reference clip. With `ref_text` it is an ICL prompt
/// (best quality); without, only the speaker embedding is used.
pub fn clone_prompt(
    model: &Qwen3TTS,
    ref_wav: &Path,
    ref_text: Option<&str>,
) -> Result<VoiceClonePrompt> {
    let ref_audio =
        AudioBuffer::load(ref_wav).with_context(|| format!("reading {}", ref_wav.display()))?;
    model.create_voice_clone_prompt(&ref_audio, ref_text)
}

/// Speaker embedding (ECAPA-TDNN, Base models only) of a WAV, as a plain vector.
pub fn speaker_embedding(model: &Qwen3TTS, wav: &Path) -> Result<Vec<f32>> {
    let p = clone_prompt(model, wav, None)?;
    Ok(p.speaker_embedding
        .flatten_all()?
        .to_dtype(candle_core::DType::F32)?
        .to_vec1::<f32>()?)
}

/// Render every chunk in its own language, trim each one, join with pauses.
/// Returns (samples, sample_rate).
#[allow(clippy::too_many_arguments)]
pub fn render(
    model: &Qwen3TTS,
    voice: &Voice,
    full_text: &str,
    split: Split,
    language: lang::Mode,
    knobs: &Knobs,
    sentence_pause_ms: Option<u32>,
    stats: &mut Stats,
) -> Result<(Vec<f32>, u32)> {
    let mut chunks = lang::chunks(full_text, split, language);
    if let Some(sp) = sentence_pause_ms {
        for (c, _) in &mut chunks {
            c.pause_ms = text::scale_pause(c.pause_ms, sp);
        }
    }
    if chunks.is_empty() {
        return Err(crate::render::ScriptFault("nothing to say: text is empty".into()).into());
    }
    stats.chunks = chunks.len();
    stats.chars = chunks.iter().map(|(c, _)| c.text.chars().count()).sum();
    let mut parts = Vec::with_capacity(chunks.len());
    let mut rate = 24_000;
    let t_all = Instant::now();
    for (i, (c, l)) in chunks.iter().enumerate() {
        let t = Instant::now();
        let language = qwen_language(*l);
        let say = text::speakable(&c.text);
        let opts = Some(knobs.options(&say));
        let buf = match voice {
            Voice::Design { description } => {
                model.synthesize_voice_design(&say, description, language, opts)?
            }
            Voice::Clone { prompt } => {
                model.synthesize_voice_clone(&say, prompt, language, opts)?
            }
        };
        rate = buf.sample_rate;
        let raw_s = buf.duration();
        let mut s = audio::trim_silence(&buf.samples, rate, 0.01, 60);
        audio::fade_edges(&mut s, rate, 8);
        let wall = t.elapsed().as_secs_f64();
        let cap_s = text::max_frames_for(&c.text) as f64 / 12.5;
        let warn = if raw_s as f64 >= cap_s - 0.5 {
            "  WARNING: hit frame cap (no EOS)"
        } else {
            ""
        };
        eprintln!(
            "  [{}/{}] [{}] {:5.1}s audio in {:5.1}s (rtf {:.2}) \"{}\"{}",
            i + 1,
            chunks.len(),
            l.code(),
            raw_s,
            wall,
            wall / raw_s.max(0.01) as f64,
            preview(&say),
            warn
        );
        parts.push((s, c.pause_ms));
    }
    stats.synth_s = t_all.elapsed().as_secs_f64();
    let mut out = audio::join(&parts, rate);
    audio::normalize_peak(&mut out, 0.89);
    stats.audio_s = out.len() as f64 / rate as f64;
    Ok((out, rate))
}

fn preview(s: &str) -> String {
    let p: String = s.chars().take(48).collect();
    if p.chars().count() < s.chars().count() {
        format!("{p}...")
    } else {
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_lookup_order() {
        let t = std::env::temp_dir().join(format!("rv-models-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let (build, rh, home) = (t.join("build/models"), t.join("rh"), t.join("home"));
        let pick = || pick_models_dir(None, build.clone(), Some(rh.clone()), Some(home.clone()));
        assert_eq!(pick(), build, "nothing anywhere: the build folder");
        std::fs::create_dir_all(home.join(".samurai-radio/models").join(CLONE_MODEL)).unwrap();
        assert_eq!(pick(), home.join(".samurai-radio/models"));
        std::fs::create_dir_all(rh.join("models").join(CLONE_MODEL)).unwrap();
        assert_eq!(pick(), rh.join("models"));
        // voice/models as a symlink to the shared folder counts.
        std::fs::create_dir_all(build.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(home.join(".samurai-radio/models"), &build).unwrap();
        assert_eq!(pick(), build);
        assert_eq!(
            pick_models_dir(Some(t.join("x")), build.clone(), None, None),
            t.join("x")
        );
        assert!(!models_present(&build));
        std::fs::write(build.join(CLONE_MODEL).join("model.safetensors"), b"").unwrap();
        std::fs::create_dir_all(build.join("speech_tokenizer")).unwrap();
        std::fs::write(build.join("speech_tokenizer/model.safetensors"), b"").unwrap();
        assert!(models_present(&build));
        std::fs::remove_dir_all(&t).unwrap();
    }
}
