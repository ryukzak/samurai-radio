//! Sample-level helpers: trim, fade, join chunks with pauses, write WAV atomically.

use anyhow::Result;
use std::path::{Path, PathBuf};

/// `out.wav` -> `out.wav.tmp` (same folder, so the rename is atomic).
pub fn tmp_path(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".tmp");
    PathBuf::from(s)
}

fn ms_to_samples(ms: u32, rate: u32) -> usize {
    (ms as u64 * rate as u64 / 1000) as usize
}

/// Trim leading and trailing near-silence, keeping `keep_ms` of margin on each side.
/// A sample counts as sound when |x| >= `threshold`. All-silent input becomes empty.
pub fn trim_silence(samples: &[f32], rate: u32, threshold: f32, keep_ms: u32) -> Vec<f32> {
    let Some(first) = samples.iter().position(|x| x.abs() >= threshold) else {
        return Vec::new();
    };
    let last = samples
        .iter()
        .rposition(|x| x.abs() >= threshold)
        .unwrap_or(first);
    let keep = ms_to_samples(keep_ms, rate);
    let start = first.saturating_sub(keep);
    let end = (last + 1 + keep).min(samples.len());
    samples[start..end].to_vec()
}

/// Linear fade-in and fade-out of `ms` milliseconds (clamped to half the length).
pub fn fade_edges(samples: &mut [f32], rate: u32, ms: u32) {
    let n = ms_to_samples(ms, rate).min(samples.len() / 2);
    if n == 0 {
        return;
    }
    let len = samples.len();
    for i in 0..n {
        let g = i as f32 / n as f32;
        samples[i] *= g;
        samples[len - 1 - i] *= g;
    }
}

/// Concatenate rendered chunks, each followed by its pause in milliseconds.
pub fn join(parts: &[(Vec<f32>, u32)], rate: u32) -> Vec<f32> {
    let total: usize = parts
        .iter()
        .map(|(s, p)| s.len() + ms_to_samples(*p, rate))
        .sum();
    let mut out = Vec::with_capacity(total);
    for (s, pause) in parts {
        out.extend_from_slice(s);
        out.resize(out.len() + ms_to_samples(*pause, rate), 0.0);
    }
    out
}

/// Peak-normalize to `peak` (linear) if the signal is louder than that or much quieter.
pub fn normalize_peak(samples: &mut [f32], peak: f32) {
    let max = samples.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    if max > 1e-6 {
        let g = peak / max;
        for x in samples.iter_mut() {
            *x *= g;
        }
    }
}

/// Cosine similarity of two vectors (0 if either is all zeros or lengths differ).
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() {
        return 0.0;
    }
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let nb = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na * nb)
    }
}

/// Write mono 16-bit PCM WAV via `<path>.tmp` + rename.
pub fn write_wav(path: &Path, samples: &[f32], rate: u32) -> Result<()> {
    let tmp = tmp_path(path);
    write_wav_direct(&tmp, samples, rate)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Length of a WAV file in seconds.
pub fn wav_duration(path: &Path) -> Result<f64> {
    let r = hound::WavReader::open(path)?;
    let spec = r.spec();
    Ok(r.duration() as f64 / spec.sample_rate as f64)
}

/// Write mono 16-bit PCM WAV straight to `path` (for scratch files that are already `.tmp`).
pub fn write_wav_direct(tmp: &Path, samples: &[f32], rate: u32) -> Result<()> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    {
        let mut w = hound::WavWriter::create(tmp, spec)?;
        for &x in samples {
            w.write_sample((x.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16)?;
        }
        w.finalize()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tmp_path_appends_suffix() {
        assert_eq!(
            tmp_path(Path::new("/a/b/out.wav")),
            PathBuf::from("/a/b/out.wav.tmp")
        );
    }

    #[test]
    fn trim_keeps_margin() {
        // rate 1000 Hz -> 1 sample per ms
        let mut s = vec![0.0; 100];
        s[40] = 0.5;
        s[60] = -0.5;
        let t = trim_silence(&s, 1000, 0.01, 5);
        assert_eq!(t.len(), 21 + 10);
        assert_eq!(t[5], 0.5);
        assert!(trim_silence(&[0.0; 10], 1000, 0.01, 5).is_empty());
        // margin is clamped at the edges
        let mut s = vec![0.0; 10];
        s[0] = 1.0;
        assert_eq!(trim_silence(&s, 1000, 0.01, 50).len(), 10);
    }

    #[test]
    fn fade_starts_and_ends_at_zero() {
        let mut s = vec![1.0; 100];
        fade_edges(&mut s, 1000, 10);
        assert_eq!(s[0], 0.0);
        assert_eq!(s[99], 0.0);
        assert_eq!(s[50], 1.0);
        let mut tiny = vec![1.0; 3];
        fade_edges(&mut tiny, 1000, 10);
        assert_eq!(tiny[0], 0.0);
    }

    #[test]
    fn join_inserts_pauses() {
        let parts = vec![(vec![1.0; 3], 2), (vec![2.0; 2], 0)];
        let j = join(&parts, 1000);
        assert_eq!(j, vec![1.0, 1.0, 1.0, 0.0, 0.0, 2.0, 2.0]);
    }

    #[test]
    fn normalize_scales_to_peak() {
        let mut s = vec![0.1, -0.5, 0.25];
        normalize_peak(&mut s, 0.9);
        assert!((s[1] + 0.9).abs() < 1e-6);
        let mut z = vec![0.0; 4];
        normalize_peak(&mut z, 0.9);
        assert_eq!(z, vec![0.0; 4]);
    }

    #[test]
    fn cosine_basics() {
        assert!((cosine(&[1.0, 0.0], &[2.0, 0.0]) - 1.0).abs() < 1e-6);
        assert!(cosine(&[1.0, 0.0], &[0.0, 3.0]).abs() < 1e-6);
        assert!((cosine(&[1.0, 1.0], &[-1.0, -1.0]) + 1.0).abs() < 1e-6);
        assert_eq!(cosine(&[0.0, 0.0], &[1.0, 1.0]), 0.0);
        assert_eq!(cosine(&[1.0], &[1.0, 1.0]), 0.0);
    }

    #[test]
    fn wav_roundtrip() {
        let dir = std::env::temp_dir().join(format!("radio-voice-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.wav");
        write_wav(&p, &[0.0, 0.5, -0.5, 1.5], 24000).unwrap();
        assert!(!tmp_path(&p).exists());
        let r = hound::WavReader::open(&p).unwrap();
        assert_eq!(r.spec().sample_rate, 24000);
        let v: Vec<i16> = r.into_samples::<i16>().map(|x| x.unwrap()).collect();
        assert_eq!(v, vec![0, 16384, -16384, i16::MAX]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
