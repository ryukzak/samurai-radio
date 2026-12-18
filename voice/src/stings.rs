//! Original station stings, synthesised sample by sample (a port of integration/lib_audio.sh):
//! - chime: an ascending D-major vibraphone arpeggio (D4 F#4 A4 D5, 180 ms apart, 2.0 s);
//! - flash: a 1 kHz telegraph "flash" (three dots, a pause, then dots again, 1.6 s);
//! - a 0.35 s gap between a sting and the voice.

use crate::script::Kind;
use std::f64::consts::TAU;

pub const GAP_S: f64 = 0.35;
/// ffmpeg's `sine` source has amplitude 1/8; the stings the user approved were made with it,
/// so their level relative to the voice is kept.
const SINE_AMP: f64 = 0.125;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sting {
    Chime,
    Flash,
}

/// Stings before and after the voice for a script kind (`enabled` = the `stings` setting).
/// breaking: flash, then a closing chime; station_id and roundup: chime; aside: nothing.
pub fn for_kind(kind: Kind, enabled: bool) -> (Option<Sting>, Option<Sting>) {
    if !enabled {
        return (None, None);
    }
    match kind {
        Kind::Breaking => (Some(Sting::Flash), Some(Sting::Chime)),
        Kind::StationId | Kind::Roundup => (Some(Sting::Chime), None),
        Kind::Aside => (None, None),
    }
}

fn secs(s: f64, rate: u32) -> usize {
    (s * rate as f64).round() as usize
}

pub fn silence(s: f64, rate: u32) -> Vec<f32> {
    vec![0.0; secs(s.max(0.0), rate)]
}

/// Four decaying sines (exp(-3.2 t), 1.2 s each) at 0/180/360/540 ms, summed, x0.5, 2.0 s long.
pub fn chime(rate: u32) -> Vec<f32> {
    const NOTES: [(f64, f64); 4] = [(293.66, 0.0), (369.99, 0.18), (440.0, 0.36), (587.33, 0.54)];
    let n = secs(2.0, rate);
    (0..n)
        .map(|i| {
            let t = i as f64 / rate as f64;
            let sum: f64 = NOTES
                .iter()
                .filter(|(_, d)| t >= *d && t < d + 1.2)
                .map(|(f, d)| {
                    let u = t - d;
                    SINE_AMP * (TAU * f * u).sin() * (-3.2 * u).exp()
                })
                .sum();
            (sum * 0.5) as f32
        })
        .collect()
}

/// 1 kHz at 0.35 x 1/8 amplitude: 80 ms on / 120 ms off for 0.6 s, silent 0.6-0.8 s, then again to 1.6 s.
pub fn flash(rate: u32) -> Vec<f32> {
    let n = secs(1.6, rate);
    (0..n)
        .map(|i| {
            let t = i as f64 / rate as f64;
            let on = (t < 0.6 && t % 0.2 < 0.08) || (t > 0.8 && (t - 0.8) % 0.2 < 0.08);
            if on { (0.35 * SINE_AMP * (TAU * 1000.0 * t).sin()) as f32 } else { 0.0 }
        })
        .collect()
}

pub fn render(s: Sting, rate: u32) -> Vec<f32> {
    match s {
        Sting::Chime => chime(rate),
        Sting::Flash => flash(rate),
    }
}

/// Lay out a jingle: intro silence, [sting, gap], voice, [gap, sting], outro silence.
pub fn assemble(voice: &[f32], rate: u32, kind: Kind, stings: bool, intro_s: f64, outro_s: f64) -> Vec<f32> {
    let (pre, post) = for_kind(kind, stings);
    let mut out = silence(intro_s, rate);
    if let Some(s) = pre {
        out.extend(render(s, rate));
        out.extend(silence(GAP_S, rate));
    }
    out.extend_from_slice(voice);
    if let Some(s) = post {
        out.extend(silence(GAP_S, rate));
        out.extend(render(s, rate));
    }
    out.extend(silence(outro_s, rate));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sting_selection_by_kind() {
        assert_eq!(for_kind(Kind::Breaking, true), (Some(Sting::Flash), Some(Sting::Chime)));
        assert_eq!(for_kind(Kind::StationId, true), (Some(Sting::Chime), None));
        assert_eq!(for_kind(Kind::Roundup, true), (Some(Sting::Chime), None));
        assert_eq!(for_kind(Kind::Aside, true), (None, None));
        for k in [Kind::Breaking, Kind::StationId, Kind::Roundup, Kind::Aside] {
            assert_eq!(for_kind(k, false), (None, None));
        }
    }

    #[test]
    fn chime_shape() {
        let c = chime(24_000);
        assert_eq!(c.len(), 48_000);
        assert_eq!(c[0], 0.0);
        let peak = c.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak > 0.03 && peak < 0.125, "{peak}");
        // decays: the last 100 ms are far quieter than the first note
        let tail = c[c.len() - 2400..].iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(tail < 0.005, "{tail}");
    }

    #[test]
    fn flash_pattern() {
        let r = 24_000;
        let f = flash(r);
        assert_eq!(f.len(), secs(1.6, r));
        let loud = |a: f64, b: f64| f[secs(a, r)..secs(b, r)].iter().any(|x| x.abs() > 0.04);
        assert!(loud(0.0, 0.08));
        assert!(!loud(0.09, 0.19));
        assert!(loud(0.4, 0.48));
        assert!(!loud(0.61, 0.79)); // the pause
        assert!(loud(0.81, 0.88));
        assert!(f.iter().all(|x| x.abs() <= 0.35 * 0.125 + 1e-6));
    }

    #[test]
    fn assemble_lengths() {
        let r = 1000;
        let v = vec![0.5; 3000];
        let gap = secs(GAP_S, r);
        let a = assemble(&v, r, Kind::Breaking, true, 0.4, 0.6);
        assert_eq!(a.len(), 400 + 1600 + gap + 3000 + gap + 2000 + 600);
        assert_eq!(a[400 + 1600 + gap], 0.5);
        assert_eq!(assemble(&v, r, Kind::StationId, true, 0.0, 0.0).len(), 2000 + gap + 3000);
        assert_eq!(assemble(&v, r, Kind::Aside, true, 0.0, 0.0), v);
        assert_eq!(assemble(&v, r, Kind::Breaking, false, 0.1, 0.2).len(), 100 + 3000 + 200);
    }
}
