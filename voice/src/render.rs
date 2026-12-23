//! One script -> one segment: clone in the station voice, lay out stings and silences, then one
//! ffmpeg pass for tempo, the optional baked am_1930s chain, loudness and 44.1 kHz.

use crate::config::Config;
use crate::script::{self, Line, Script, Segment};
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
/// Sampling temperature of the voice model (Qwen3-TTS).
pub const TEMPERATURE: f64 = 0.8;
pub const LOUDNORM_TP: f64 = -1.5;
pub const LOUDNORM_LRA: f64 = 7.0;

/// A failure that comes from the script itself (nothing to say, no sound): voicing the same
/// text again cannot help, so the worker skips the script until its file changes. Every other
/// failure (ffmpeg, disk, the model, a panic) is retried after a pause (`watch`).
#[derive(Debug)]
pub struct ScriptFault(pub String);

impl std::fmt::Display for ScriptFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ScriptFault {}

/// Whether `e` (or anything it wraps) is a [`ScriptFault`].
pub fn is_script_fault(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.is::<ScriptFault>())
}

/// Fail with a [`ScriptFault`] when `voice` holds no sound above the trim threshold.
fn check_sound(voice: &[f32], rate: u32, what: &str) -> Result<()> {
    if audio::trim_silence(voice, rate, 0.01, 30).is_empty() {
        return Err(ScriptFault(format!("{what}: no sound")).into());
    }
    Ok(())
}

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
            // 1.0 gave an odd mumble or swallowed syllable now and then; 0.8 keeps the
            // delivery lively with fewer of them.
            temperature: TEMPERATURE,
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

/// What speaks: the clone model, or a stub in tests (no model, same pipeline after it).
pub trait Tts {
    /// Speak `text` dry in station voice `voice`, with the sentence pause and language of `cfg`.
    fn speak_in(&mut self, text: &str, voice: &str, cfg: &Config) -> Result<(Vec<f32>, u32)>;

    /// Whether the station reference `voice` is there.
    fn has_voice(&self, voice: &str) -> bool {
        let (wav, txt) = ref_files(voice);
        wav.exists() && txt.exists()
    }
}

impl Tts for Engine {
    fn speak_in(&mut self, text: &str, voice: &str, cfg: &Config) -> Result<(Vec<f32>, u32)> {
        let pause = (cfg.sentence_pause * 1000.0).round() as u32;
        self.speak_as(text, voice, Some(pause), cfg.language_mode())
    }
}

/// Who reads a jingle or a line: the reference and the speaking speed.
#[derive(Debug, Clone, PartialEq)]
pub struct Reader {
    pub voice: String,
    pub speed: f64,
}

/// docs/cast-design.md section 8. Reference: the script's `voice`, else the speaker's `voice`
/// in the `[station]` cast, else the `voice` setting. Speed: the speaker's, else `[voice] speed`.
/// A reference that is not there falls back to the `voice` setting, with a note.
pub fn resolve(
    cfg: &Config,
    speaker: Option<&str>,
    voice: Option<&str>,
    has_voice: &dyn Fn(&str) -> bool,
    notes: &mut Vec<String>,
) -> Reader {
    let entry = speaker.and_then(|id| crate::cast::find(&cfg.cast, id));
    let who = speaker.unwrap_or("the jingle");
    if let (Some(id), None, None) = (speaker, entry, voice) {
        notes.push(format!(
            "speaker {id} is not in the cast; reading in voice {}",
            cfg.voice
        ));
    }
    let mut v = voice
        .or(entry.map(|e| e.voice.as_str()))
        .unwrap_or(&cfg.voice)
        .to_string();
    if v != cfg.voice && !has_voice(&v) {
        notes.push(format!(
            "no reference station-{v} for {who}; reading in voice {}",
            cfg.voice
        ));
        v = cfg.voice.clone();
    }
    Reader {
        voice: v,
        speed: entry.and_then(|e| e.speed).unwrap_or(cfg.speed),
    }
}

/// Gap after line `i` of a two-voice jingle, in seconds: 0.6 after a trailing "...", else
/// 0.35 +- 0.1, the same for the same script id and line.
pub fn line_gap(id: &str, i: usize, text: &str) -> f64 {
    let t = text.trim_end();
    if t.ends_with("...") || t.ends_with('\u{2026}') {
        return 0.6;
    }
    // FNV-1a: stable across builds (unlike std's hasher).
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in id.bytes().chain((i as u32).to_le_bytes()) {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    0.35 + ((h % 201) as f64 - 100.0) / 1000.0
}

/// Gated RMS over 50 ms frames (frames quieter than -40 dBFS are pauses, not speech).
pub fn speech_rms(v: &[f32], rate: u32) -> Option<f64> {
    let n = (rate as usize / 20).max(1);
    let (mut sum, mut count) = (0.0f64, 0usize);
    for f in v.chunks(n) {
        let e: f64 = f.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / f.len() as f64;
        if e.sqrt() > 0.01 {
            sum += e;
            count += 1;
        }
    }
    (count > 0).then(|| (sum / count as f64).sqrt())
}

/// Speech level every line is brought to before the join (-20 dBFS RMS), so the voices match
/// (the fallback when the loudness cannot be measured).
pub const LINE_RMS: f64 = 0.1;
/// Loudness every line is brought to before the join.
pub const LINE_LUFS: f64 = -20.0;
/// The band the baked am_1930s chain keeps: lines are matched on what is left of them on air.
const AIR_BAND: &str = "highpass=f=300:poles=2,lowpass=f=3400:poles=2,";

/// Bring a line to `LINE_LUFS` (ebur128; through the air band when the chain is baked), else
/// to `LINE_RMS`.
fn level_line(v: &mut [f32], rate: u32, baked: bool, dir: &Path, id: &str) -> Result<()> {
    let src = fsutil::tmp_path(&dir.join(line_names(id).0));
    audio::write_wav_direct(&src, v, rate)?;
    let m = measure_lufs_after(&src, if baked { AIR_BAND } else { "" });
    let _ = std::fs::remove_file(&src);
    match m {
        Ok(l) if l > -60.0 => {
            let g = 10f64.powf((LINE_LUFS - l) / 20.0) as f32;
            v.iter_mut().for_each(|x| *x *= g);
        }
        _ => match_level(v, rate),
    }
    Ok(())
}

/// Bring a line's speech to `LINE_RMS`.
pub fn match_level(v: &mut [f32], rate: u32) {
    if let Some(r) = speech_rms(v, rate) {
        let g = (LINE_RMS / r) as f32;
        v.iter_mut().for_each(|x| *x *= g);
    }
}

/// Join the lines with their gaps; returns the audio and each line's [start, end) in samples.
pub fn join_lines(parts: &[Vec<f32>], gaps: &[f64], rate: u32) -> (Vec<f32>, Vec<(usize, usize)>) {
    let mut out = Vec::new();
    let mut spans = Vec::with_capacity(parts.len());
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            out.extend(stings::silence(gaps[i - 1], rate));
        }
        spans.push((out.len(), out.len() + p.len()));
        out.extend_from_slice(p);
    }
    // Only ever turn down, so the lines stay matched.
    let peak = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    if peak > 0.89 {
        let g = 0.89 / peak;
        out.iter_mut().for_each(|x| *x *= g);
    }
    (out, spans)
}

fn line_names(id: &str) -> (String, String) {
    (format!("{id}.line.wav"), format!("{id}.line-tempo.wav"))
}

/// Pitch-preserving tempo change of one line (ffmpeg atempo), through scratch files in `dir`.
fn tempo(v: &[f32], rate: u32, t: f64, dir: &Path, id: &str) -> Result<Vec<f32>> {
    if (t - 1.0).abs() < 1e-3 {
        return Ok(v.to_vec());
    }
    let (a, b) = line_names(id);
    let (src, dst) = (
        fsutil::tmp_path(&dir.join(a)),
        fsutil::tmp_path(&dir.join(b)),
    );
    audio::write_wav_direct(&src, v, rate)?;
    let stage = radio::tempo_stage(Some(t))?;
    let out = signals::run(
        Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-i"])
            .arg(&src)
            .args(["-af", stage.trim_end_matches(',')])
            .args(["-ac", "1", "-c:a", "pcm_s16le", "-f", "wav"])
            .arg(&dst),
    );
    let _ = std::fs::remove_file(&src);
    let read = out
        .and_then(|o| signals::check(&o, "ffmpeg atempo"))
        .and_then(|_| {
            let mut r = hound::WavReader::open(&dst)?;
            Ok(r.samples::<i16>()
                .map(|x| x.map(|x| x as f32 / i16::MAX as f32))
                .collect::<std::result::Result<Vec<f32>, _>>()?)
        });
    let _ = std::fs::remove_file(&dst);
    read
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
    measure_lufs_after(path, "")
}

/// Integrated loudness after the filters `pre` (e.g. `highpass=f=300,`).
pub fn measure_lufs_after(path: &Path, pre: &str) -> Result<f64> {
    let out = signals::run(
        Command::new("ffmpeg")
            .args(["-hide_banner", "-nostats", "-i"])
            .arg(path)
            .args([
                "-af",
                &format!("{pre}ebur128=framelog=quiet"),
                "-f",
                "null",
                "-",
            ]),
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
            line_names(id).0,
            line_names(id).1,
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
    finish_cast(s, voice, rate, cfg, out_dir, None)
}

/// What a cast render adds to the segment: the lead's resolved reference, and for a two-voice
/// jingle each line (resolved `voice`) with its [start, end) in samples of the voice audio.
pub struct CastOut {
    pub voice: String,
    pub lines: Option<Vec<(Line, (usize, usize))>>,
}

/// `finish` for a script with a speaker or lines.
pub fn finish_cast(
    s: &Script,
    voice: &[f32],
    rate: u32,
    cfg: &Config,
    out_dir: &Path,
    cast: Option<&CastOut>,
) -> Result<Segment> {
    let r = finish_inner(s, voice, rate, cfg, out_dir, cast);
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
    cast: Option<&CastOut>,
) -> Result<Segment> {
    std::fs::create_dir_all(out_dir).with_context(|| format!("creating {}", out_dir.display()))?;
    let layout = stings::layout(cfg.sting_for(s.kind), cfg.stings);
    // Silences are laid out before the tempo stage, so stretch them to come out at the set length.
    let offset = stings::voice_offset(rate, layout.0, cfg.intro_silence * cfg.speed);
    let laid = stings::assemble(
        voice,
        rate,
        layout,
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
    // Everything is measured on the tmp file and the segment is built first; then the audio and
    // the segment JSON are renamed into place back to back, so a failure never leaves a final
    // audio file without its segment (the tmp is removed by the caller's `remove_tmp`).
    let duration = audio::wav_duration(&tmp)?;
    let lufs = match measure_lufs(&tmp) {
        Ok(l) => (l * 10.0).round() / 10.0,
        Err(e) => {
            crate::log(&format!(
                "loudness measure failed ({e:#}); reporting the target"
            ));
            cfg.loudness_lufs
        }
    };
    // Line times in the final audio: the tempo stage scales every sample position alike.
    let at = |n: usize| {
        let t = (offset + n) as f64 / rate as f64 / cfg.speed;
        (t.min(duration) * 1000.0).round() / 1000.0
    };
    let lines = cast.and_then(|c| c.lines.as_ref()).map(|ls| {
        ls.iter()
            .map(|(l, (a, b))| Line {
                start_seconds: Some(at(*a)),
                end_seconds: Some(at(*b)),
                ..l.clone()
            })
            .collect::<Vec<_>>()
    });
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
        transcript: s.spoken_text(),
        effect: if cfg.bake_effect {
            None
        } else {
            Some("am_1930s".into())
        },
        routine: s.routine,
        covers: s.covers.clone(),
        speaker: cast.and(s.speaker.clone()),
        voice: cast.map(|c| c.voice.clone()),
        lines,
        desk: s.desk.clone(),
    };
    std::fs::rename(&tmp, &audio_path).with_context(|| format!("renaming {}", tmp.display()))?;
    if let Err(e) = script::write_json_atomic(&script::segment_path(out_dir, &s.id), &seg) {
        let _ = std::fs::remove_file(&audio_path);
        return Err(e);
    }
    Ok(seg)
}

/// A written segment plus what the worker should report (a missing reference, an unknown
/// speaker).
pub struct Rendered {
    pub segment: Segment,
    pub notes: Vec<String>,
}

/// Render one script into `out_dir` (the caller has checked expiry). No speaker, voice or
/// lines: exactly as before the cast. A speaker: that speaker's reference and speed. Lines:
/// each in its speaker's reference and speed, level-matched, joined with short gaps into one
/// voice track; stings, the radio sound and the loudness go over the whole. One failed line
/// fails the segment.
pub fn render_script<T: Tts + ?Sized>(
    tts: &mut T,
    s: &Script,
    cfg: &Config,
    out_dir: &Path,
) -> Result<Rendered> {
    let mut notes = Vec::new();
    // An old default id (buster, viola) is read, and written to the segment, as the new one.
    let canon = canon_speakers(s, &cfg.cast);
    let s = canon.as_ref().unwrap_or(s);
    let segment = match &s.lines {
        None if s.speaker.is_none() && s.voice.is_none() => {
            let (voice, rate) = tts.speak_in(&s.text, &cfg.voice, cfg)?;
            check_sound(&voice, rate, "the voice")?;
            finish(s, &voice, rate, cfg, out_dir)?
        }
        None => {
            let has = |v: &str| tts.has_voice(v);
            let who = resolve(
                cfg,
                s.speaker.as_deref(),
                s.voice.as_deref(),
                &has,
                &mut notes,
            );
            let (voice, rate) = tts.speak_in(&s.text, &who.voice, cfg)?;
            check_sound(&voice, rate, "the voice")?;
            let c = Config {
                speed: who.speed,
                ..cfg.clone()
            };
            let out = CastOut {
                voice: who.voice,
                lines: None,
            };
            finish_cast(s, &voice, rate, &c, out_dir, Some(&out))?
        }
        Some(lines) => {
            let has = |v: &str| tts.has_voice(v);
            let readers: Vec<Reader> = lines
                .iter()
                .map(|l| resolve(cfg, Some(&l.speaker), l.voice.as_deref(), &has, &mut notes))
                .collect();
            notes.dedup();
            let r = render_lines(tts, s, lines, &readers, cfg, out_dir);
            if r.is_err() {
                remove_tmp(out_dir, &s.id);
            }
            r?
        }
    };
    for n in &notes {
        crate::log(&format!("{}: {n}", s.id));
    }
    Ok(Rendered { segment, notes })
}

/// The script with its speaker ids as the cast writes them (`buster` -> `kenta`,
/// [`crate::cast::LEGACY_IDS`]); `None` when nothing changes.
fn canon_speakers(s: &Script, cast: &[crate::cast::Speaker]) -> Option<Script> {
    let c = |id: &str| crate::cast::canon(cast, id);
    let same = s.speaker.as_deref().is_none_or(|id| c(id) == id)
        && s.lines.iter().flatten().all(|l| c(&l.speaker) == l.speaker);
    if same {
        return None;
    }
    let mut out = s.clone();
    out.speaker = s.speaker.as_deref().map(c);
    for l in out.lines.iter_mut().flatten() {
        l.speaker = c(&l.speaker);
    }
    Some(out)
}

fn render_lines<T: Tts + ?Sized>(
    tts: &mut T,
    s: &Script,
    lines: &[Line],
    readers: &[Reader],
    cfg: &Config,
    out_dir: &Path,
) -> Result<Segment> {
    std::fs::create_dir_all(out_dir).with_context(|| format!("creating {}", out_dir.display()))?;
    let mut parts = Vec::with_capacity(lines.len());
    let mut rate = 0;
    for (i, (l, who)) in lines.iter().zip(readers).enumerate() {
        let what = || format!("line {} ({})", i + 1, l.speaker);
        crate::log(&format!(
            "{}: voicing duet {}/{} lines ({}, voice {}, speed {})",
            s.id,
            i + 1,
            lines.len(),
            l.speaker,
            who.voice,
            who.speed
        ));
        let (v, r) = tts.speak_in(&l.text, &who.voice, cfg).with_context(what)?;
        if rate != 0 && r != rate {
            bail!("{}: sample rate {r} differs from {rate}", what());
        }
        rate = r;
        let v = audio::trim_silence(&v, r, 0.01, 30);
        if v.is_empty() {
            return Err(ScriptFault(format!("{}: no sound", what())).into());
        }
        let mut v = tempo(&v, r, who.speed, out_dir, &s.id).with_context(what)?;
        level_line(&mut v, r, cfg.bake_effect, out_dir, &s.id).with_context(what)?;
        parts.push(v);
    }
    let gaps: Vec<f64> = lines
        .iter()
        .enumerate()
        .map(|(i, l)| line_gap(&s.id, i, &l.text))
        .collect();
    let (voice, spans) = join_lines(&parts, &gaps, rate);
    let out = CastOut {
        voice: readers[0].voice.clone(),
        lines: Some(
            lines
                .iter()
                .zip(readers)
                .zip(spans)
                .map(|((l, who), span)| {
                    (
                        Line {
                            voice: Some(who.voice.clone()),
                            ..l.clone()
                        },
                        span,
                    )
                })
                .collect(),
        ),
    };
    // Each line already has its own speed: the final pass keeps the tempo.
    let c = Config {
        speed: 1.0,
        ..cfg.clone()
    };
    finish_cast(s, &voice, rate, &c, out_dir, Some(&out))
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

    /// Run contracts/validate.py on `dir` when python3 + jsonschema are there. In CI (`CI` set)
    /// a missing python3 or jsonschema fails the test instead of skipping the check.
    fn validate(dir: &Path) {
        let ci = std::env::var_os("CI").is_some_and(|v| !v.is_empty());
        let v = Command::new("python3")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../contracts/validate.py"))
            .arg(dir)
            .output();
        match v {
            Ok(v) if String::from_utf8_lossy(&v.stderr).contains("No module named") => {
                assert!(!ci, "validate.py could not run in CI: no jsonschema");
                eprintln!("validate.py not run: no jsonschema")
            }
            Ok(v) => {
                let text = String::from_utf8_lossy(&v.stdout);
                eprintln!("validate.py: {}", text.trim());
                assert!(v.status.success(), "validate.py failed:\n{text}");
            }
            Err(e) => {
                assert!(!ci, "validate.py could not run in CI: {e}");
                eprintln!("validate.py not run: {e}")
            }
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

    // ---------------------------------------------------------------------------------------
    // Cast: speakers and two-voice lines, through a stub voice (no model).

    /// A stand-in for the model: a buzz whose pitch and level depend on the reference (B low and
    /// loud, G higher and quiet), as long as the text (30 ms a character), with 0.2 s of silence
    /// on both sides (the trim removes it).
    #[derive(Default)]
    struct Stub {
        calls: Vec<(String, String)>,
        missing: Vec<String>,
        fail_on: Option<String>,
    }

    impl Tts for Stub {
        fn speak_in(&mut self, text: &str, voice: &str, _: &Config) -> Result<(Vec<f32>, u32)> {
            self.calls.push((voice.to_string(), text.to_string()));
            if self.fail_on.as_deref() == Some(text) {
                bail!("model ran away");
            }
            let rate = 24_000;
            let (f, a) = match voice {
                "G" => (220.0, 0.05),
                _ => (140.0, 0.4),
            };
            let n = (text.chars().count() as f32 * 0.03 * rate as f32) as usize;
            let mut v = vec![0.0; rate as usize / 5];
            v.extend(
                (0..n).map(|i| a * (std::f32::consts::TAU * f * i as f32 / rate as f32).sin()),
            );
            v.extend(vec![0.0; rate as usize / 5]);
            Ok((v, rate))
        }

        fn has_voice(&self, voice: &str) -> bool {
            !self.missing.iter().any(|m| m == voice)
        }
    }

    fn pending(name: &str) -> String {
        std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../contracts/fixtures/pending/scripts")
                .join(format!("{name}.script.json")),
        )
        .unwrap()
    }

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rv-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn files_in(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .map(|r| {
                r.map(|e| e.unwrap().file_name().to_string_lossy().to_string())
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn reference_lookup_order_and_fallback() {
        let cfg = Config {
            voice: "D".into(),
            speed: 1.05,
            ..Config::default()
        };
        let all = |_: &str| true;
        let mut notes = Vec::new();
        let r = |sp: Option<&str>,
                 v: Option<&str>,
                 has: &dyn Fn(&str) -> bool,
                 n: &mut Vec<String>| { resolve(&cfg, sp, v, has, n) };
        let rd = |v: &str, s: f64| Reader {
            voice: v.into(),
            speed: s,
        };
        // the script's voice wins, the cast's speed stays
        assert_eq!(r(Some("kenta"), Some("G"), &all, &mut notes), rd("G", 1.08));
        // else the cast (kenta: C, the VM1 pick)
        assert_eq!(r(Some("kenta"), None, &all, &mut notes), rd("C", 1.08));
        assert_eq!(r(Some("kaede"), None, &all, &mut notes), rd("G", 1.0));
        // else the setting
        assert_eq!(r(None, None, &all, &mut notes), rd("D", 1.05));
        assert_eq!(r(None, Some("B"), &all, &mut notes), rd("B", 1.05));
        assert!(notes.is_empty(), "{notes:?}");
        // an unknown speaker reads in the default voice, with a note
        assert_eq!(r(Some("zed"), None, &all, &mut notes), rd("D", 1.05));
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("zed"), "{notes:?}");
        // a missing reference falls back to the setting, with a note
        let no_g = |v: &str| v != "G";
        notes.clear();
        assert_eq!(r(Some("kaede"), None, &no_g, &mut notes), rd("D", 1.0));
        assert_eq!(
            notes,
            vec!["no reference station-G for kaede; reading in voice D".to_string()]
        );
    }

    #[test]
    fn a_cast_from_config_toml_is_used() {
        let (c, rep) = Config::from_config_toml(
            "[voice]\nvoice = \"B\"\n\n[[station.speakers]]\nid = \"ada\"\nvoice = \"D\"\nspeed = 1.2\n",
            &Config::default(),
        )
        .unwrap();
        assert!(rep.errors.is_empty(), "{rep:?}");
        let mut notes = Vec::new();
        assert_eq!(
            resolve(&c, Some("ada"), None, &|_| true, &mut notes),
            Reader {
                voice: "D".into(),
                speed: 1.2
            }
        );
        // kenta is not in this cast any more
        assert_eq!(
            resolve(&c, Some("kenta"), None, &|_| true, &mut notes).voice,
            "B"
        );
        assert_eq!(notes.len(), 1);
    }

    #[test]
    fn line_gaps_are_natural_and_stable() {
        let mut seen = std::collections::HashSet::new();
        for i in 0..20 {
            let g = line_gap("fx-014-retro-duet", i, "Hello there!");
            assert!((0.25..=0.45).contains(&g), "{g}");
            assert_eq!(g, line_gap("fx-014-retro-duet", i, "Hello there!"));
            seen.insert((g * 1000.0).round() as i64);
        }
        assert!(seen.len() > 5, "gaps vary: {seen:?}");
        assert_eq!(line_gap("x", 0, "I seem to recall Tuesday... "), 0.6);
        assert_eq!(line_gap("x", 0, "well\u{2026}"), 0.6);
    }

    #[test]
    fn lines_are_level_matched() {
        let rate = 24_000;
        let tone = |a: f32| -> Vec<f32> {
            (0..rate)
                .map(|i| a * (std::f32::consts::TAU * 200.0 * i as f32 / rate as f32).sin())
                .collect()
        };
        let (mut a, mut b) = (tone(0.5), tone(0.03));
        match_level(&mut a, rate);
        match_level(&mut b, rate);
        let (ra, rb) = (speech_rms(&a, rate).unwrap(), speech_rms(&b, rate).unwrap());
        assert!(
            (ra - LINE_RMS).abs() < 1e-3 && (rb - LINE_RMS).abs() < 1e-3,
            "{ra} {rb}"
        );
        let (j, spans) = join_lines(&[a, b], &[0.5], rate);
        assert_eq!(spans, vec![(0, 24_000), (36_000, 60_000)]);
        assert_eq!(j.len(), 60_000);
    }

    /// fx-014 (a 4-line kenta/kaede retro) through the whole pipeline with the stub voice:
    /// each line in its speaker's reference, one audio file, line times in order and inside the
    /// audio, the joined transcript, speaker/voice/lines in the segment, validate.py passes.
    #[test]
    fn a_duet_renders_one_segment_with_line_times() {
        let dir = temp("duet");
        let s = Script::parse(&pending("fx-014-retro-duet")).unwrap();
        let cfg = Config {
            bake_effect: false,
            ..Config::default()
        };
        let mut stub = Stub::default();
        let out = render_script(&mut stub, &s, &cfg, &dir).unwrap();
        assert!(out.notes.is_empty(), "{:?}", out.notes);
        let voices: Vec<&str> = stub.calls.iter().map(|(v, _)| v.as_str()).collect();
        assert_eq!(voices, ["C", "G", "C", "G"]);
        let seg = out.segment;
        assert_eq!(seg.speaker.as_deref(), Some("kenta"));
        assert_eq!(seg.voice.as_deref(), Some("C"));
        assert_eq!(seg.transcript, s.text);
        let lines = seg.lines.as_ref().unwrap();
        assert_eq!(lines.len(), 4);
        // retro: chime + gap before the voice, nothing after; no tempo on the whole
        let first = cfg.intro_silence + 1.74 + 0.35;
        assert!(
            (lines[0].start_seconds.unwrap() - first).abs() < 0.08,
            "{lines:?}"
        );
        let mut last_end = 0.0;
        for (i, l) in lines.iter().enumerate() {
            let (a, b) = (l.start_seconds.unwrap(), l.end_seconds.unwrap());
            assert!(
                a >= last_end && b > a && b <= seg.duration_seconds,
                "{lines:?}"
            );
            assert_eq!(l.voice.as_deref(), Some(if i % 2 == 0 { "C" } else { "G" }));
            // each line at its speaker's speed: kenta (Hanzō) 1.08, kaede (Gogo) 1.0
            let spoken = l.text.chars().count() as f64 * 0.03
                / if l.speaker == "kenta" { 1.08 } else { 1.0 };
            assert!(
                ((b - a) - spoken).abs() < 0.1,
                "line {i}: {} vs {spoken}",
                b - a
            );
            if i > 0 {
                let gap = a - last_end;
                let want = if lines[i - 1].text.trim_end().ends_with("...") {
                    0.6
                } else {
                    0.35
                };
                assert!((gap - want).abs() <= 0.12, "gap {i}: {gap}");
            }
            last_end = b;
        }
        assert!(seg.duration_seconds - last_end < cfg.outro_silence + 0.1);
        // one file each; no scratch files left
        let mut left = files_in(&dir);
        left.sort();
        assert_eq!(
            left,
            ["fx-014-retro-duet.segment.json", "fx-014-retro-duet.wav"]
        );
        // the quiet G voice was brought up to B's level: compare the two halves of line 1 / 2
        let r = hound::WavReader::open(dir.join(&seg.audio)).unwrap();
        let rate = r.spec().sample_rate as f64;
        let pcm: Vec<f32> = r
            .into_samples::<i16>()
            .map(|x| x.unwrap() as f32 / i16::MAX as f32)
            .collect();
        let rms_of = |l: &Line| {
            let a = (l.start_seconds.unwrap() * rate) as usize;
            let b = (l.end_seconds.unwrap() * rate) as usize;
            speech_rms(&pcm[a..b], rate as u32).unwrap()
        };
        let db = 20.0 * (rms_of(&lines[0]) / rms_of(&lines[1])).log10();
        assert!(db.abs() < 1.5, "B vs G: {db} dB");
        validate(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_line_fails_the_whole_segment() {
        let dir = temp("duet-fail");
        let s = Script::parse(&pending("fx-014-retro-duet")).unwrap();
        let mut stub = Stub {
            fail_on: Some(s.lines.as_ref().unwrap()[1].text.clone()),
            ..Stub::default()
        };
        let e = render_script(&mut stub, &s, &Config::default(), &dir)
            .err()
            .unwrap();
        assert!(
            format!("{e:#}").starts_with("line 2 (kaede): model ran away"),
            "{e:#}"
        );
        assert_eq!(stub.calls.len(), 2, "stops at the failed line");
        assert!(files_in(&dir).is_empty(), "{:?}", files_in(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_reference_falls_back_and_reports() {
        let dir = temp("duet-noref");
        let s =
            Script::parse(&pending("fx-014-retro-duet").replace("\"voice\": \"G\",", "")).unwrap();
        let mut stub = Stub {
            missing: vec!["G".into()],
            ..Stub::default()
        };
        let out = render_script(&mut stub, &s, &Config::default(), &dir).unwrap();
        // kenta's lines pin voice C in the fixture; kaede falls back to the default voice, C
        let voices: Vec<&str> = stub.calls.iter().map(|(v, _)| v.as_str()).collect();
        assert_eq!(voices, ["C", "C", "C", "C"]);
        assert_eq!(
            out.notes,
            vec!["no reference station-G for kaede; reading in voice C".to_string()]
        );
        let l = out.segment.lines.unwrap();
        assert_eq!(
            l[1].voice.as_deref(),
            Some("C"),
            "the segment says what was used"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A single-voice jingle by a speaker: that speaker's reference and speed; the segment
    /// carries speaker and voice, no lines. No speaker: as before (no cast fields).
    #[test]
    fn a_speaker_reads_in_their_own_voice_and_speed() {
        let dir = temp("speaker");
        let cfg = Config {
            bake_effect: false,
            stings: false,
            intro_silence: 0.0,
            outro_silence: 0.0,
            ..Config::default()
        };
        let raw = pending("fx-013-handoff-news");
        let spoken = |s: &Script| s.text.chars().count() as f64 * 0.03;
        let cases = [
            (raw.clone(), Some("kenta"), "C", 1.08),
            (
                raw.replace("\"voice\": \"C\"", "\"voice\": \"G\""),
                Some("kenta"),
                "G",
                1.08,
            ),
            (
                raw.replace(
                    "\"speaker\": \"kenta\",\n  \"voice\": \"C\"",
                    "\"speaker\": \"kaede\"",
                ),
                Some("kaede"),
                "G",
                1.0,
            ),
            (
                raw.replace(",\n  \"speaker\": \"kenta\",\n  \"voice\": \"C\"", ""),
                None,
                "C",
                1.05,
            ),
            // An old script by the first default cast's "viola": kaede's voice and speed, and
            // the segment names kaede.
            (
                raw.replace(
                    "\"speaker\": \"kenta\",\n  \"voice\": \"C\"",
                    "\"speaker\": \"viola\"",
                ),
                Some("kaede"),
                "G",
                1.0,
            ),
        ];
        for (json, speaker, voice, speed) in cases {
            let s = Script::parse(&json).unwrap();
            let mut stub = Stub::default();
            let seg = render_script(&mut stub, &s, &cfg, &dir).unwrap().segment;
            assert_eq!(stub.calls[0].0, voice, "{speaker:?}");
            assert_eq!(seg.speaker.as_deref(), speaker);
            assert_eq!(seg.voice.as_deref(), speaker.map(|_| voice));
            assert!(seg.lines.is_none());
            let want = (spoken(&s) + 0.4) / speed; // the stub's 0.2 s silences stay
            assert!(
                (seg.duration_seconds - want).abs() < 0.1,
                "{speaker:?}: {} vs {want}",
                seg.duration_seconds
            );
            let j: serde_json::Value = serde_json::from_str(
                &std::fs::read_to_string(script::segment_path(&dir, &s.id)).unwrap(),
            )
            .unwrap();
            assert_eq!(j.get("speaker").is_some(), speaker.is_some());
            validate(&dir);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// fx-014 as an old script wrote it (buster / viola): read as kenta / kaede, voices C / G
    /// with no note, and the segment carries only the new ids.
    #[test]
    fn a_duet_with_the_old_ids_reads_as_the_new_cast() {
        let dir = temp("legacy-duet");
        let raw = pending("fx-014-retro-duet")
            .replace("\"speaker\": \"kenta\"", "\"speaker\": \"buster\"")
            .replace("\"speaker\": \"kaede\"", "\"speaker\": \"viola\"");
        let s = Script::parse(&raw).unwrap();
        assert_eq!(s.speaker.as_deref(), Some("buster"));
        let cfg = Config {
            bake_effect: false,
            ..Config::default()
        };
        let mut stub = Stub::default();
        let out = render_script(&mut stub, &s, &cfg, &dir).unwrap();
        assert!(out.notes.is_empty(), "{:?}", out.notes);
        let voices: Vec<&str> = stub.calls.iter().map(|(v, _)| v.as_str()).collect();
        assert_eq!(voices, ["C", "G", "C", "G"]);
        assert_eq!(out.segment.speaker.as_deref(), Some("kenta"));
        let who: Vec<&str> = out
            .segment
            .lines
            .as_ref()
            .unwrap()
            .iter()
            .map(|l| l.speaker.as_str())
            .collect();
        assert_eq!(who, ["kenta", "kaede", "kenta", "kaede"]);
        let j = std::fs::read_to_string(script::segment_path(&dir, &s.id)).unwrap();
        assert!(!j.contains("buster") && !j.contains("viola"), "{j}");
        validate(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
