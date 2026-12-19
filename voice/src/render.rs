//! One script -> one segment: clone in the station voice, lay out stings and silences, then one
//! ffmpeg pass for tempo, the optional baked am_1930s chain, loudness and 44.1 kHz.

use crate::config::Config;
use crate::script::{self, Script, Segment};
use crate::signals;
use crate::text::Split;
use crate::{audio, fsutil, lang, radio, stings, tts};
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
        let pause = (cfg.sentence_pause * 1000.0).round() as u32;
        self.speak_as(text, &cfg.voice, Some(pause), cfg.language_mode())
    }

    /// Speak `text` in station voice `voice` (seed 7, sentence split). `sentence_pause_ms` scales
    /// the pauses between sentences; None keeps the splitter's own pauses (the library jingles).
    pub fn speak_as(
        &mut self,
        text: &str,
        voice: &str,
        sentence_pause_ms: Option<u32>,
        language: lang::Mode,
    ) -> Result<(Vec<f32>, u32)> {
        if !self.prompts.contains_key(voice) {
            let (wav, txt) = ref_files(voice);
            let ref_text = std::fs::read_to_string(&txt)
                .with_context(|| format!("reading {}", txt.display()))?;
            if !wav.exists() {
                bail!("station reference not found: {}", wav.display());
            }
            let p = tts::clone_prompt(&self.model, &wav, Some(ref_text.trim()))?;
            self.prompts.insert(voice.to_string(), p);
        }
        let voice = tts::Voice::Clone {
            prompt: &self.prompts[voice],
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
        tts::render(
            &self.model,
            &voice,
            text,
            Split::Sentence,
            language,
            &knobs,
            sentence_pause_ms,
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

/// The scratch WAV the layout is written to before the final ffmpeg pass (a tmp name of
/// `<id>.work.wav`, so it is never a final file).
fn work_name(id: &str) -> String {
    format!("{id}.work.wav")
}

/// Remove this process's in-flight files for script `id` in `out_dir` (used on failure and on
/// shutdown). Tmp names are per process (`fsutil`), so another writer's files are left alone.
pub fn remove_tmp(out_dir: &Path, id: &str) {
    fsutil::remove_own_tmps(
        out_dir,
        &[
            work_name(id),
            script::audio_name(id),
            format!("{id}.segment.json"),
        ],
    );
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
        stings::layout(cfg.sting_for(s.kind), cfg.stings),
        stings::sting_gain_db(cfg.bake_effect),
        cfg.intro_silence * cfg.speed,
        cfg.outro_for(s) * cfg.speed,
    );
    let work = fsutil::tmp_path(&out_dir.join(work_name(&s.id)));
    audio::write_wav_direct(&work, &laid, rate)?;
    let audio_name = script::audio_name(&s.id);
    let audio_path = out_dir.join(&audio_name);
    let tmp = fsutil::tmp_path(&audio_path);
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
        kind: s.kind.for_segment(),
        priority: s.priority,
        expires_at: s.expires_at.clone(),
        created_at: Some(s.created_at.clone()),
        voiced_at: Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
        audio: audio_name,
        duration_seconds: (duration * 1000.0).round() / 1000.0,
        loudness_lufs: lufs,
        transcript: s.text.clone(),
        effect: if cfg.bake_effect {
            None
        } else {
            Some("am_1930s".into())
        },
        routine: s.routine,
        covers: s.covers.clone(),
        desk: s.desk.clone(),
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

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../contracts/fixtures/scripts")
                .join(format!("{name}.script.json")),
        )
        .unwrap()
    }

    /// Run contracts/validate.py on `dir` when python3 + jsonschema are there.
    fn validate(dir: &Path) {
        let v = Command::new("python3")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../contracts/validate.py"))
            .arg(dir)
            .output();
        match v {
            Ok(v) if String::from_utf8_lossy(&v.stderr).contains("No module named") => {
                eprintln!("validate.py not run: no jsonschema")
            }
            Ok(v) => {
                let text = String::from_utf8_lossy(&v.stdout);
                eprintln!("validate.py: {}", text.trim());
                assert!(v.status.success(), "validate.py failed:\n{text}");
            }
            Err(e) => eprintln!("validate.py not run: {e}"),
        }
    }

    /// fx-011 (writer desk v2) through the post-model pipeline: title, draft, origin, replaces and
    /// air_hint land in the segment unchanged, created_at is the script's, voiced_at is set, and
    /// validate.py accepts the result.
    #[test]
    fn desk_fields_and_times_copy_through_to_the_segment() {
        let dir = std::env::temp_dir().join(format!("rv-desk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rate = 24_000;
        let voice: Vec<f32> = (0..rate)
            .map(|i| 0.2 * (std::f32::consts::TAU * 140.0 * i as f32 / rate as f32).sin())
            .collect();
        let raw = fixture("fx-011-desk-v2");
        let s = Script::parse(&raw).unwrap();
        let before = chrono::Utc::now() - chrono::Duration::seconds(1);
        finish(&s, &voice, rate, &Config::default(), &dir).unwrap();
        let seg: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(script::segment_path(&dir, &s.id)).unwrap(),
        )
        .unwrap();
        let src: serde_json::Value = serde_json::from_str(&raw).unwrap();
        for k in [
            "title",
            "draft",
            "origin",
            "replaces",
            "air_hint",
            "created_at",
        ] {
            assert_eq!(seg[k], src[k], "{k}");
        }
        assert!(seg.get("sources").is_none());
        let voiced = chrono::DateTime::parse_from_rfc3339(seg["voiced_at"].as_str().unwrap())
            .unwrap()
            .with_timezone(&chrono::Utc);
        assert!(voiced >= before && voiced <= chrono::Utc::now(), "{voiced}");
        validate(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Every jingle kind through the post-model pipeline (synthetic voice, no model): the segment
    /// carries kind/routine/covers, the sting follows the per-kind setting, closing lingers,
    /// an unknown kind renders like news, and validate.py accepts every segment.
    #[test]
    fn every_kind_renders_a_valid_segment_with_its_sting() {
        let dir = std::env::temp_dir().join(format!("rv-kinds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rate = 24_000;
        let voice: Vec<f32> = (0..rate)
            .map(|i| 0.2 * (std::f32::consts::TAU * 140.0 * i as f32 / rate as f32).sin())
            .collect();
        let cfg = Config {
            bake_effect: false,
            intro_silence: 0.2,
            outro_silence: 0.4,
            closing_outro_silence: 1.5,
            sting_news: crate::stings::Choice::None,
            ..Config::default()
        };
        const CHIME: f64 = 1.74 + 0.35;
        const FLASH: f64 = 1.6 + 0.35 + 0.35 + 1.74;
        let fx006 = fixture("fx-006-routine-intro");
        let fx007 = fixture("fx-007-news");
        let with_id = |j: &str, from: &str, to: &str| j.replace(from, to);
        // (script json, kind out, routine out, covers?, sting seconds, outro seconds)
        type Case = (String, &'static str, Option<&'static str>, bool, f64, f64);
        let cases: Vec<Case> = vec![
            (fx006.clone(), "routine", Some("intro"), false, CHIME, 0.4),
            (
                with_id(&fx006, "\"intro\"", "\"closing\"")
                    .replace("fx-006-routine-intro", "closing"),
                "routine",
                Some("closing"),
                false,
                CHIME,
                1.5,
            ),
            (fx007.clone(), "news", None, false, 0.0, 0.4),
            (fixture("fx-008-retro-day"), "retro", None, true, CHIME, 0.4),
            (
                fixture("fx-001-breaking"),
                "breaking",
                None,
                false,
                FLASH,
                0.4,
            ),
            (fixture("fx-002-roundup"), "roundup", None, false, 0.0, 0.4),
            (
                fixture("fx-003-station-id"),
                "station_id",
                None,
                false,
                CHIME,
                0.4,
            ),
            (
                with_id(&fx007, "\"news\"", "\"aside\"").replace("fx-007-news", "aside"),
                "aside",
                None,
                false,
                0.0,
                0.4,
            ),
            (
                with_id(&fx007, "\"news\"", "\"obituary\"").replace("fx-007-news", "future"),
                "news",
                None,
                false,
                0.0,
                0.4,
            ),
            (
                with_id(&fx006, "\"intro\"", "\"sunrise\"")
                    .replace("fx-006-routine-intro", "future-routine"),
                "routine",
                None,
                false,
                CHIME,
                0.4,
            ),
        ];
        for (json, kind, routine, covers, sting, outro) in cases {
            let s = Script::parse(&json).unwrap();
            let seg = finish(&s, &voice, rate, &cfg, &dir).unwrap();
            let j = serde_json::to_value(&seg).unwrap();
            assert_eq!(j["kind"], kind, "{}", s.id);
            assert_eq!(
                j.get("routine").and_then(|r| r.as_str()),
                routine,
                "{}",
                s.id
            );
            assert_eq!(j.get("covers").is_some(), covers, "{}", s.id);
            let expect = 0.2 + (sting + 1.0) / 1.05 + outro;
            assert!(
                (seg.duration_seconds - expect).abs() < 0.1,
                "{}: {} vs {expect}",
                s.id,
                seg.duration_seconds
            );
        }
        let retro: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(script::segment_path(&dir, "fx-008-retro-day")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            retro["covers"],
            serde_json::json!({"from": "2026-12-18T08:00:00Z", "to": "2026-12-18T17:00:00Z", "label": "today"})
        );
        validate(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
