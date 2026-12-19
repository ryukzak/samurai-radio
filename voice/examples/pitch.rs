//! Dev tool (not part of the product): a rough speaking-pitch estimate for spike reports.
//! Reads raw mono f32le at 16 kHz on stdin, prints `median_hz,p10_hz,p90_hz,voiced_pct`.
//!
//!   ffmpeg -v error -i take.wav -ac 1 -ar 16000 -f f32le - | cargo run --release --example pitch
//!
//! Method: 40 ms frames every 10 ms; frames quieter than 20 dB under the loudest are skipped;
//! the normalised square-difference function (McLeod) over 60-500 Hz, first peak at 0.9 of the
//! best one and at least 0.6 clarity counts as voiced.

use std::io::Read;

const SR: usize = 16_000;
const WIN: usize = SR * 40 / 1000;
const HOP: usize = SR / 100;

fn main() {
    let mut raw = Vec::new();
    std::io::stdin().read_to_end(&mut raw).expect("read stdin");
    let x: Vec<f32> = raw
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let mut f0 = Vec::new();
    let frames: Vec<&[f32]> = x.windows(WIN).step_by(HOP).collect();
    let rms: Vec<f32> = frames
        .iter()
        .map(|f| (f.iter().map(|v| v * v).sum::<f32>() / WIN as f32).sqrt())
        .collect();
    let loud = rms.iter().cloned().fold(0.0f32, f32::max);
    let mut speech = 0;
    for (f, r) in frames.iter().zip(&rms) {
        if *r < loud * 0.1 {
            continue;
        }
        speech += 1;
        if let Some(hz) = nsdf_pitch(f) {
            f0.push(hz);
        }
    }
    if f0.is_empty() {
        println!("0,0,0,0");
        return;
    }
    f0.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let q = |p: f32| f0[((f0.len() - 1) as f32 * p).round() as usize];
    println!(
        "{:.0},{:.0},{:.0},{:.0}",
        q(0.5),
        q(0.1),
        q(0.9),
        100.0 * f0.len() as f32 / speech.max(1) as f32
    );
}

fn nsdf_pitch(f: &[f32]) -> Option<f32> {
    let (lo, hi) = (SR / 500, SR / 60);
    let n: Vec<f32> = (0..=hi)
        .map(|tau| {
            let (mut acf, mut m) = (0.0f32, 0.0f32);
            for j in 0..f.len() - tau {
                acf += f[j] * f[j + tau];
                m += f[j] * f[j] + f[j + tau] * f[j + tau];
            }
            if m > 0.0 { 2.0 * acf / m } else { 0.0 }
        })
        .collect();
    // Local maxima after the first negative zero crossing.
    let start = (1..n.len()).find(|&i| n[i] < 0.0)?;
    let peaks: Vec<usize> = (start.max(lo)..hi)
        .filter(|&i| n[i] > n[i - 1] && n[i] >= n[i + 1] && n[i] > 0.0)
        .collect();
    let best = peaks.iter().map(|&i| n[i]).fold(0.0f32, f32::max);
    if best < 0.6 {
        return None;
    }
    let i = *peaks.iter().find(|&&i| n[i] >= 0.9 * best)?;
    // Parabolic interpolation around the peak.
    let (a, b, c) = (n[i - 1], n[i], n[i + 1]);
    let d = a - 2.0 * b + c;
    let off = if d.abs() > 1e-9 {
        0.5 * (a - c) / d
    } else {
        0.0
    };
    Some(SR as f32 / (i as f32 + off))
}
