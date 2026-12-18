//! `radio-player render-break`: renders one radio break-in to a WAV file
//! so it can be heard without running the station (`make demo-pfx`).
//!
//! The sources are the ones the live player uses: ffmpeg renders the
//! music, the static bed and the tuning whistle from the same lavfi
//! graphs ([`transition::static_source`], [`transition::sweep_source`])
//! and decodes the jingle. The levels come from the same pure
//! [`Timeline`] the station follows, converted like mpv does (mpv's
//! volume is cubic: amplitude = (volume / 100)³). Then they are summed,
//! soft-limited and written as 16-bit mono WAV.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};

use crate::transition::{self, Phase, Timeline, Transition};

/// The demo's sample rate.
pub const RATE: u32 = 44100;

/// What to render.
#[derive(Clone, Debug)]
pub struct Render {
    pub out: PathBuf,
    pub jingle: PathBuf,
    /// A music file; None: a generated tune (offline).
    pub music: Option<PathBuf>,
    pub seconds: f64,
    /// When the break starts.
    pub break_at: f64,
    pub transition: Transition,
    pub duck_level: f64,
    /// Between episodes: no music under the break, the "next episode"
    /// starts after the static tail.
    pub between: bool,
}

/// A generated, offline "music" bed: a gentle four-chord arpeggio.
pub fn tune_source() -> String {
    // Chord root every 2 s (A, D, E, C), pluck every 0.25 s.
    let semi = "if(eq(mod(floor(t/2),4),0),0,if(eq(mod(floor(t/2),4),1),5,if(eq(mod(floor(t/2),4),2),7,3)))";
    let f0 = format!("(220*pow(2,{semi}/12))");
    let step = "mod(floor(t*4),4)";
    let arp = format!("if(eq({step},0),1,if(eq({step},1),1.26,if(eq({step},2),1.5,2)))");
    format!(
        "aevalsrc=exprs='0.10*sin(2*PI*{f0}*t)+0.07*sin(2*PI*{f0}*1.5*t)+0.22*sin(2*PI*{f0}*2*{arp}*t)*exp(-7*mod(t,0.25))':s={RATE},\
         lowpass=f=4000,aformat=sample_fmts=fltp:channel_layouts=mono[out0]"
    )
}

/// Decodes `args` (ffmpeg input options) to mono f32 samples at [`RATE`].
fn decode(input: &[&str], seconds: f64) -> Result<Vec<f32>> {
    let t = format!("{seconds:.3}");
    let rate = RATE.to_string();
    let mut args = vec!["-nostdin", "-v", "error"];
    args.extend_from_slice(input);
    args.extend_from_slice(&["-t", &t, "-ac", "1", "-ar", &rate, "-f", "f32le", "-"]);
    let out = Command::new("ffmpeg")
        .args(&args)
        .output()
        .context("cannot run ffmpeg (brew install ffmpeg)")?;
    if !out.status.success() {
        bail!(
            "ffmpeg {}: {}",
            input.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out
        .stdout
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect())
}

fn lavfi(graph: &str, seconds: f64) -> Result<Vec<f32>> {
    decode(&["-f", "lavfi", "-i", graph], seconds)
}

fn file(path: &Path, seconds: f64) -> Result<Vec<f32>> {
    decode(&["-i", &path.display().to_string()], seconds)
}

fn sample(v: &[f32], i: isize) -> f64 {
    if i < 0 {
        return 0.;
    }
    v.get(i as usize).copied().unwrap_or(0.) as f64
}

/// Writes 16-bit mono PCM WAV.
fn write_wav(path: &Path, samples: &[f64]) -> Result<()> {
    let data_len = (samples.len() * 2) as u32;
    let mut bytes = Vec::with_capacity(44 + data_len as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&RATE.to_le_bytes());
    bytes.extend_from_slice(&(RATE * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        let v = (s.clamp(-1., 1.) * 32767.).round() as i16;
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::home::write_atomically(path, &bytes)
        .with_context(|| format!("cannot write {}", path.display()))
}

/// A jingle's length in seconds (ffprobe).
fn length_of(path: &Path) -> Result<f64> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration", "-of"])
        .arg("csv=p=0")
        .arg(path)
        .output()
        .context("cannot run ffprobe")?;
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .with_context(|| format!("no length for {}", path.display()))
}

fn rms_db(v: &[f64]) -> f64 {
    if v.is_empty() {
        return f64::NEG_INFINITY;
    }
    let ms = v.iter().map(|x| x * x).sum::<f64>() / v.len() as f64;
    10. * ms.max(1e-12).log10()
}

fn round2(x: f64) -> f64 {
    (x * 100.).round() / 100.
}

/// Renders the break; returns JSON lines describing it (the phases with
/// their times and the loudness of each stretch).
pub fn render(r: &Render) -> Result<Vec<Value>> {
    let voice_seconds = length_of(&r.jingle)?;
    let line = Timeline::new(&r.transition, r.duck_level, voice_seconds, r.between);
    let total = r.seconds.max(r.break_at + line.done_at + 0.5);
    let music = match &r.music {
        Some(path) => file(path, total)?,
        None => lavfi(&tune_source(), total)?,
    };
    let bed = lavfi(&transition::static_source(), total)?;
    let whistle = lavfi(&transition::sweep_source(), total)?;
    let voice = file(&r.jingle, voice_seconds + 0.1)?;
    let n = (total * f64::from(RATE)) as usize;
    let voice_start = ((r.break_at + line.voice_at) * f64::from(RATE)) as isize;
    // Between episodes the music is stopped until the next one starts.
    let next_start = ((r.break_at + line.back_at) * f64::from(RATE)) as isize;
    let mut mix = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f64 / f64::from(RATE);
        let m = line.at(t - r.break_at);
        let music_amp = m.music.powi(3);
        let music_sample = if !r.between || t < r.break_at {
            sample(&music, i as isize)
        } else {
            // The next episode, from its start.
            sample(&music, i as isize - next_start)
        };
        let s = music_sample * music_amp
            + sample(&bed, i as isize) * m.noise.powi(3)
            + sample(&whistle, i as isize) * m.sweep
            + sample(&voice, i as isize - voice_start);
        // Soft limit, like the live chain's limiter.
        mix.push(s.tanh());
    }
    write_wav(&r.out, &mix)?;
    let mut lines = vec![json!({
        "event": "render",
        "file": r.out.display().to_string(),
        "seconds": round2(total),
        "rate": RATE,
        "jingle": r.jingle.display().to_string(),
        "music": r.music.as_ref().map_or("generated tune".to_string(), |p| p.display().to_string()),
        "between_tracks": r.between,
        "tuning_sweep": r.transition.tuning_sweep,
    })];
    let at = |s: f64| (s * f64::from(RATE)) as usize;
    let stretch = |a: f64, b: f64| -> f64 {
        let (a, b) = (at(a).min(n), at(b).min(n));
        round2(rms_db(&mix[a..b.max(a)]))
    };
    let b = r.break_at;
    for (phase, from, to) in [
        (Phase::Music, 0., b),
        (Phase::StaticIn, b, b + r.transition.static_in),
        (Phase::Cross, b + r.transition.static_in, b + line.voice_at),
        (Phase::Voice, b + line.voice_at, b + line.voice_end),
        (Phase::StaticOut, b + line.voice_end, b + line.back_at),
        (Phase::MusicReturn, b + line.back_at, b + line.done_at),
        (Phase::Done, b + line.done_at, total),
    ] {
        if to <= from {
            continue; // no cross between episodes
        }
        let mid = (from + to) / 2. - b;
        let m = line.at(mid);
        lines.push(json!({
            "event": "phase",
            "phase": format!("{phase:?}"),
            "from": round2(from),
            "to": round2(to),
            "rms_db": stretch(from, to),
            "mid": {"music_volume": round2(100. * m.music), "static_volume": round2(100. * m.noise), "whistle": round2(m.sweep)},
        }));
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_a_break_with_static_under_the_music() {
        let dir = crate::settings::tests::temp_dir("render");
        let jingle = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../contracts/fixtures/segments/fx-003-station-id.m4a");
        let r = Render {
            out: dir.join("b.wav"),
            jingle,
            music: None,
            seconds: 10.,
            break_at: 1.,
            transition: Transition::default(),
            duck_level: 0.15,
            between: false,
        };
        let lines = render(&r).unwrap();
        let bytes = std::fs::read(&r.out).unwrap();
        assert_eq!(&bytes[..4], b"RIFF");
        let phases: Vec<&str> = lines[1..]
            .iter()
            .map(|l| l["phase"].as_str().unwrap())
            .collect();
        assert_eq!(
            phases,
            [
                "Music",
                "StaticIn",
                "Cross",
                "Voice",
                "StaticOut",
                "MusicReturn",
                "Done"
            ]
        );
        let db = |i: usize| lines[i]["rms_db"].as_f64().unwrap();
        // The cross (static at its peak over the music going down) is
        // louder than the music alone was: the static takes over.
        assert!(db(3) > db(1), "{lines:?}");
        assert!(db(1).is_finite() && db(7).is_finite());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
