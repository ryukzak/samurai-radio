//! One script -> one segment: clone in the station voice, lay out stings and silences, then one
//! ffmpeg pass for tempo, the optional baked am_1930s chain, loudness and 44.1 kHz.

use crate::config::Config;
use crate::script::{self, Script, Segment};
use crate::signals;
use crate::text::Split;
use crate::{audio, radio, stings, tts};
use anyhow::{Context, Result, bail};
use qwen3_tts::{Qwen3TTS, VoiceClonePrompt};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

/// Sampling seed and split of the jingles the user approved.
pub const SEED: u64 = 7;
pub const LOUDNORM_TP: f64 = -1.5;
pub const LOUDNORM_LRA: f64 = 7.0;

/// Station references: `$RADIO_VOICE_REF`, else `voice/ref/` next to Cargo.toml.
pub fn ref_dir() -> PathBuf {
    std::env::var_os("RADIO_VOICE_REF")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("ref"))
}

pub fn ref_files(voice: &str) -> (PathBuf, PathBuf) {
    let d = ref_dir();
    (
        d.join(format!("station-{voice}.wav")),
        d.join(format!("station-{voice}.txt")),
    )
}

/// The clone model, loaded once, plus one clone prompt per station voice.
pub struct Engine {
    model: Qwen3TTS,
    prompts: HashMap<String, VoiceClonePrompt>,
}

impl Engine {
    pub fn load(device: &str) -> Result<Engine> {
        let dir = tts::default_models_dir().join(tts::CLONE_MODEL);
        let t = Instant::now();
        let model = tts::load_model(&dir, device)?;
        crate::log(&format!(
            "model {} loaded in {:.1} s",
            tts::CLONE_MODEL,
            t.elapsed().as_secs_f64()
        ));
        Ok(Engine {
            model,
            prompts: HashMap::new(),
        })
    }

    /// Speak `text` in the configured station voice: dry, trimmed, sentence by sentence, each
    /// sentence in its own language (the `language` setting).
    pub fn speak(&mut self, text: &str, cfg: &Config) -> Result<(Vec<f32>, u32)> {
        if !self.prompts.contains_key(&cfg.voice) {
            let (wav, txt) = ref_files(&cfg.voice);
            let ref_text = std::fs::read_to_string(&txt)
                .with_context(|| format!("reading {}", txt.display()))?;
            if !wav.exists() {
                bail!("station reference not found: {}", wav.display());
            }
            let p = tts::clone_prompt(&self.model, &wav, Some(ref_text.trim()))?;
            self.prompts.insert(cfg.voice.clone(), p);
        }
        let voice = tts::Voice::Clone {
            prompt: &self.prompts[&cfg.voice],
        };
        let knobs = tts::Knobs {
            seed: SEED,
            temperature: 1.0,
            top_p: 0.95,
        };
        let mut stats = tts::Stats {
            model: tts::CLONE_MODEL.into(),
            mode: "clone-icl",
            ..Default::default()
        };
        let pause = (cfg.sentence_pause * 1000.0).round() as u32;
        tts::render(
            &self.model,
            &voice,
            text,
            Split::Sentence,
            cfg.language_mode(),
            &knobs,
            Some(pause),
            &mut stats,
        )
    }
}

/// Filter after the layout: tempo, then the baked chain (with its own loudnorm) or loudnorm alone.
pub fn final_graph(cfg: &Config) -> Result<String> {
    if cfg.bake_effect {
        radio::filter_graph_lufs(Some(cfg.speed), cfg.loudness_lufs)
    } else {
        let t = radio::tempo_stage(Some(cfg.speed))?;
        Ok(format!(
            "[0:a]{t}loudnorm=I={}:TP={LOUDNORM_TP}:LRA={LOUDNORM_LRA},aresample=44100",
            cfg.loudness_lufs
        ))
    }
}

/// Integrated loudness of a file (ffmpeg ebur128).
pub fn measure_lufs(path: &Path) -> Result<f64> {
    let out = signals::run(
        Command::new("ffmpeg")
            .args(["-hide_banner", "-nostats", "-i"])
            .arg(path)
            .args(["-af", "ebur128=framelog=quiet", "-f", "null", "-"]),
    )?;
    signals::check(&out, "ffmpeg ebur128")?;
    parse_integrated(&String::from_utf8_lossy(&out.stderr))
        .context("no integrated loudness in ffmpeg output")
}

/// The `I: -16.0 LUFS` line of the ebur128 summary (the last one wins).
pub fn parse_integrated(stderr: &str) -> Option<f64> {
    stderr
        .lines()
        .filter_map(|l| {
            let l = l.trim();
            let v = l.strip_prefix("I:")?.trim().strip_suffix("LUFS")?.trim();
            v.parse::<f64>().ok()
        })
        .next_back()
}

/// Remove this script's in-flight files in `out_dir` (used on failure and on shutdown).
pub fn remove_tmp(out_dir: &Path, id: &str) {
    for name in [
        format!("{id}.work.wav.tmp"),
        format!("{}.tmp", script::audio_name(id)),
        format!("{id}.segment.json.tmp"),
    ] {
        let _ = std::fs::remove_file(out_dir.join(name));
    }
}

/// Everything after the model: layout, final ffmpeg pass, segment JSON. Audio first, the
/// segment JSON last, both `.tmp` + rename, so the player never sees a segment without audio.
pub fn finish(
    s: &Script,
    voice: &[f32],
    rate: u32,
    cfg: &Config,
    out_dir: &Path,
) -> Result<Segment> {
    let r = finish_inner(s, voice, rate, cfg, out_dir);
    if r.is_err() {
        remove_tmp(out_dir, &s.id);
    }
    r
}

fn finish_inner(
    s: &Script,
    voice: &[f32],
    rate: u32,
    cfg: &Config,
    out_dir: &Path,
) -> Result<Segment> {
    std::fs::create_dir_all(out_dir).with_context(|| format!("creating {}", out_dir.display()))?;
    // Silences are laid out before the tempo stage, so stretch them to come out at the set length.
    let laid = stings::assemble(
        voice,
        rate,
        s.kind,
        cfg.stings,
        stings::sting_gain_db(cfg.bake_effect),
        cfg.intro_silence * cfg.speed,
        cfg.outro_silence * cfg.speed,
    );
    let work = out_dir.join(format!("{}.work.wav.tmp", s.id));
    audio::write_wav_direct(&work, &laid, rate)?;
    let audio_name = script::audio_name(&s.id);
    let audio_path = out_dir.join(&audio_name);
    let tmp = audio::tmp_path(&audio_path);
    let graph = final_graph(cfg)?;
    let args = if cfg.bake_effect {
        radio::ffmpeg_args_graph(&work, &tmp, graph)?
    } else {
        let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-i"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        a.push(work.display().to_string());
        a.extend(["-filter_complex".into(), graph]);
        a.extend(["-ac", "1", "-c:a", "pcm_s16le", "-f", "wav"].map(String::from));
        a.push(tmp.display().to_string());
        a
    };
    let out = signals::run(Command::new("ffmpeg").args(&args))?;
    let _ = std::fs::remove_file(&work);
    signals::check(&out, "ffmpeg")?;
    std::fs::rename(&tmp, &audio_path)?;
    let duration = audio::wav_duration(&audio_path)?;
    let lufs = match measure_lufs(&audio_path) {
        Ok(l) => (l * 10.0).round() / 10.0,
        Err(e) => {
            crate::log(&format!(
                "loudness measure failed ({e:#}); reporting the target"
            ));
            cfg.loudness_lufs
        }
    };
    let seg = Segment {
        v: 1,
        id: s.id.clone(),
        script_id: s.id.clone(),
        kind: s.kind,
        priority: s.priority,
        expires_at: s.expires_at.clone(),
        audio: audio_name,
        duration_seconds: (duration * 1000.0).round() / 1000.0,
        loudness_lufs: lufs,
        transcript: s.text.clone(),
        effect: if cfg.bake_effect {
            None
        } else {
            Some("am_1930s".into())
        },
    };
    script::write_json_atomic(&script::segment_path(out_dir, &s.id), &seg)?;
    Ok(seg)
}

/// Render one script into `out_dir` (the caller has checked expiry).
pub fn render_script(
    engine: &mut Engine,
    s: &Script,
    cfg: &Config,
    out_dir: &Path,
) -> Result<Segment> {
    let (voice, rate) = engine.speak(&s.text, cfg)?;
    finish(s, &voice, rate, cfg, out_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script::Kind;

    #[test]
    fn dry_graph_has_tempo_and_loudness_only() {
        let c = Config {
            bake_effect: false,
            ..Config::default()
        };
        assert_eq!(
            final_graph(&c).unwrap(),
            "[0:a]atempo=1.05,loudnorm=I=-16:TP=-1.5:LRA=7,aresample=44100"
        );
        let baked = Config {
            bake_effect: true,
            loudness_lufs: -14.0,
            ..Config::default()
        };
        let g = final_graph(&baked).unwrap();
        assert!(
            g.starts_with("[0:a]atempo=1.05,aresample=22050,aformat"),
            "{g}"
        );
        assert!(g.contains("loudnorm=I=-14:TP=-1.5:LRA=7"));
    }

    #[test]
    fn parses_ebur128_summary() {
        let e = "[Parsed_ebur128_0 @ 0x1]\nSummary:\n\n  Integrated loudness:\n    I:         -16.2 LUFS\n    Threshold: -26.5 LUFS\n";
        assert_eq!(parse_integrated(e), Some(-16.2));
        assert_eq!(parse_integrated("nothing"), None);
    }

    fn script(kind: &str) -> Script {
        let j = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../contracts/fixtures/scripts/fx-003-station-id.script.json"),
        )
        .unwrap();
        Script::parse(&j.replace("\"station_id\"", &format!("{kind:?}"))).unwrap()
    }

    /// The whole post-model pipeline with a synthetic "voice" (ffmpeg, no model).
    #[test]
    fn finish_writes_a_dry_or_baked_segment() {
        let dir = std::env::temp_dir().join(format!("rv-finish-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rate = 24_000;
        // 3 s of a vowel-ish buzz at a modest level
        let voice: Vec<f32> = (0..3 * rate)
            .map(|i| {
                let t = i as f32 / rate as f32;
                0.2 * ((std::f32::consts::TAU * 140.0 * t).sin()
                    + 0.5 * (std::f32::consts::TAU * 700.0 * t).sin())
            })
            .collect();
        let s = script("breaking");
        let cfg = Config {
            bake_effect: false,
            intro_silence: 0.4,
            outro_silence: 0.6,
            ..Config::default()
        };
        let seg = finish(&s, &voice, rate, &cfg, &dir).unwrap();
        assert_eq!(seg.kind, Kind::Breaking);
        assert_eq!(seg.effect.as_deref(), Some("am_1930s"));
        assert_eq!(seg.audio, "fx-003-station-id.wav");
        // 0.4 + flash 1.6 + gap 0.35 + 3 + gap 0.35 + chime 1.74 + 0.6, tempo keeps silences at their set length
        let expect = 0.4 + (1.6 + 0.35 + 3.0 + 0.35 + 1.74) / 1.05 + 0.6;
        assert!(
            (seg.duration_seconds - expect).abs() < 0.1,
            "{} vs {expect}",
            seg.duration_seconds
        );
        assert!(
            (seg.loudness_lufs + 16.0).abs() < 1.5,
            "{}",
            seg.loudness_lufs
        );
        let r = hound::WavReader::open(dir.join(&seg.audio)).unwrap();
        assert_eq!(r.spec().sample_rate, 44_100);
        assert_eq!(r.spec().channels, 1);
        let on_disk: Segment = serde_json::from_str(
            &std::fs::read_to_string(script::segment_path(&dir, &s.id)).unwrap(),
        )
        .unwrap();
        assert_eq!(on_disk, seg);

        let baked = Config {
            bake_effect: true,
            stings: false,
            intro_silence: 0.0,
            outro_silence: 0.0,
            ..Config::default()
        };
        let seg = finish(&script("aside"), &voice, rate, &baked, &dir).unwrap();
        assert_eq!(seg.effect, None);
        assert!(
            (seg.duration_seconds - 3.0 / 1.05).abs() < 0.1,
            "{}",
            seg.duration_seconds
        );
        assert!(
            (seg.loudness_lufs + 16.0).abs() < 1.5,
            "{}",
            seg.loudness_lufs
        );
        let left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert!(
            left.iter().all(|n| !n.to_string_lossy().ends_with(".tmp")),
            "{left:?}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
