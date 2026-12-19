//! Original station stings, synthesised sample by sample (a port of the ffmpeg stings the old shell
//! pipeline made; the library and one-off jingles now use these too, see `library`):
//! - chime: an ascending D-major vibraphone arpeggio (D4 F#4 A4 D5, 180 ms apart, 1.74 s);
//! - flash: a 1 kHz telegraph "flash" (three dots, a pause, then dots again, 1.6 s);
//! - a 0.35 s gap between a sting and the voice.

use std::f64::consts::TAU;

pub const GAP_S: f64 = 0.35;
/// ffmpeg's `sine` source has amplitude 1/8; the stings the user approved were made with it,
/// so their level relative to the voice is kept.
const SINE_AMP: f64 = 0.125;

/// In dry mode the stings, at their original level, sit well under the voice: the original
/// jingles went through the am_1930s compressor, which lifted them. Dry mode has no compressor,
/// so the stings are lifted to sit about 4 dB under the voice (decision taken in V2b).
/// Measured on a dry station_id render (loudest 100 ms RMS, chime vs speech): the chime sat
/// 13.9 dB under the speech unlifted (the V2 report rounded this to "about 12"), and 5.9 dB under
/// with an 8 dB lift, so the lift is 10 dB. The baked chain keeps the original level.
pub const DRY_UNDER_VOICE_DB: f64 = 14.0;
pub const TARGET_UNDER_VOICE_DB: f64 = 4.0;

/// Gain for the stings, in dB: the lift in dry mode, 0 when the chain is baked.
pub fn sting_gain_db(bake_effect: bool) -> f64 {
    if bake_effect {
        0.0
    } else {
        DRY_UNDER_VOICE_DB - TARGET_UNDER_VOICE_DB
    }
}

pub fn db_to_gain(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sting {
    Chime,
    Flash,
}

/// The per-kind sting setting (`sting_routine`, `sting_news`, `sting_breaking`, `sting_retro`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Chime,
    Flash,
    None,
}

impl Choice {
    pub const ALL: [&'static str; 3] = ["chime", "flash", "none"];

    pub fn parse(s: &str) -> Option<Choice> {
        match s.trim().to_lowercase().as_str() {
            "chime" => Some(Choice::Chime),
            "flash" => Some(Choice::Flash),
            "none" => Some(Choice::None),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Choice::Chime => "chime",
            Choice::Flash => "flash",
            Choice::None => "none",
        }
    }
}

/// Stings before and after the voice for a sting choice (`enabled` = the `stings` master switch).
/// chime: a chime before; flash: the bulletin pattern, a telegraph flash before and a chime
/// after; none: nothing.
pub fn layout(choice: Choice, enabled: bool) -> (Option<Sting>, Option<Sting>) {
    if !enabled {
        return (None, None);
    }
    match choice {
        Choice::Chime => (Some(Sting::Chime), None),
        Choice::Flash => (Some(Sting::Flash), Some(Sting::Chime)),
        Choice::None => (None, None),
    }
}

fn secs(s: f64, rate: u32) -> usize {
    (s * rate as f64).round() as usize
}

pub fn silence(s: f64, rate: u32) -> Vec<f32> {
    vec![0.0; secs(s.max(0.0), rate)]
}

/// Four decaying sines (exp(-3.2 t), 1.2 s each) at 0/180/360/540 ms, summed, x0.5; it ends
/// with the last note at 1.74 s (the original's `atrim=0:2.0` never extended it).
pub fn chime(rate: u32) -> Vec<f32> {
    const NOTES: [(f64, f64); 4] = [(293.66, 0.0), (369.99, 0.18), (440.0, 0.36), (587.33, 0.54)];
    let n = secs(1.74, rate);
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
            if on {
                (0.35 * SINE_AMP * (TAU * 1000.0 * t).sin()) as f32
            } else {
                0.0
            }
        })
        .collect()
}

pub fn render(s: Sting, rate: u32) -> Vec<f32> {
    match s {
        Sting::Chime => chime(rate),
        Sting::Flash => flash(rate),
    }
}

/// A sting at `gain_db` (0 = the original level).
pub fn render_at(s: Sting, rate: u32, gain_db: f64) -> Vec<f32> {
    let g = db_to_gain(gain_db) as f32;
    render(s, rate).into_iter().map(|x| x * g).collect()
}

/// Where the voice starts in `assemble`'s output, in samples.
pub fn voice_offset(rate: u32, pre: Option<Sting>, intro_s: f64) -> usize {
    silence(intro_s, rate).len()
        + pre.map_or(0, |s| render(s, rate).len() + silence(GAP_S, rate).len())
}

/// Lay out a jingle: intro silence, [sting, gap], voice, [gap, sting], outro silence.
/// Stings are played at `sting_gain_db` (see [`sting_gain_db`]).
pub fn assemble(
    voice: &[f32],
    rate: u32,
    (pre, post): (Option<Sting>, Option<Sting>),
    sting_gain_db: f64,
    intro_s: f64,
    outro_s: f64,
) -> Vec<f32> {
    let mut out = silence(intro_s, rate);
    if let Some(s) = pre {
        out.extend(render_at(s, rate, sting_gain_db));
        out.extend(silence(GAP_S, rate));
    }
    out.extend_from_slice(voice);
    if let Some(s) = post {
        out.extend(silence(GAP_S, rate));
        out.extend(render_at(s, rate, sting_gain_db));
    }
    out.extend(silence(outro_s, rate));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sting_layout_per_choice() {
        assert_eq!(
            layout(Choice::Flash, true),
            (Some(Sting::Flash), Some(Sting::Chime))
        );
        assert_eq!(layout(Choice::Chime, true), (Some(Sting::Chime), None));
        assert_eq!(layout(Choice::None, true), (None, None));
        for c in [Choice::Chime, Choice::Flash, Choice::None] {
            assert_eq!(layout(c, false), (None, None));
            assert_eq!(Choice::parse(c.as_str()), Some(c));
        }
        assert_eq!(Choice::parse(" Flash "), Some(Choice::Flash));
        assert_eq!(Choice::parse("gong"), None);
    }

    #[test]
    fn chime_shape() {
        let c = chime(24_000);
        assert_eq!(c.len(), 41_760);
        assert_eq!(c[0], 0.0);
        let peak = c.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak > 0.03 && peak < 0.125, "{peak}");
        // decays: the last 100 ms are far quieter than the first note
        let tail = c[c.len() - 2400..]
            .iter()
            .fold(0.0f32, |m, x| m.max(x.abs()));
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

    fn db(x: f64) -> f64 {
        20.0 * x.log10()
    }

    /// Peak and RMS match the ffmpeg originals of the old shell pipeline, measured with
    /// `ffmpeg -af astats` at 44.1 kHz: chime -18.36 / -31.24 dB, flash -27.18 / -34.77 dB.
    /// ffmpeg evaluates `volume=exp(-3.2*t)` once per audio frame (a stepped decay), which makes
    /// its chime about 0.3 dB louder in RMS than this smooth decay; 0.5 dB tolerance.
    #[test]
    fn levels_match_the_ffmpeg_originals() {
        for (s, peak_db, rms_db) in [
            (chime(44_100), -18.36, -31.24),
            (flash(44_100), -27.18, -34.77),
        ] {
            let peak = s.iter().fold(0.0f64, |m, x| m.max(x.abs() as f64));
            let rms = (s.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / s.len() as f64).sqrt();
            assert!(
                (db(peak) - peak_db).abs() < 0.5,
                "peak {} vs {peak_db}",
                db(peak)
            );
            assert!(
                (db(rms) - rms_db).abs() < 0.5,
                "rms {} vs {rms_db}",
                db(rms)
            );
        }
    }

    #[test]
    fn assemble_lengths() {
        let r = 1000;
        let v = vec![0.5; 3000];
        let gap = secs(GAP_S, r);
        let a = assemble(&v, r, layout(Choice::Flash, true), 0.0, 0.4, 0.6);
        assert_eq!(a.len(), 400 + 1600 + gap + 3000 + gap + 1740 + 600);
        assert_eq!(a[400 + 1600 + gap], 0.5);
        assert_eq!(
            assemble(&v, r, layout(Choice::Chime, true), 0.0, 0.0, 0.0).len(),
            1740 + gap + 3000
        );
        assert_eq!(
            assemble(&v, r, layout(Choice::None, true), 8.0, 0.0, 0.0),
            v
        );
        assert_eq!(
            assemble(&v, r, layout(Choice::Flash, false), 8.0, 0.1, 0.2).len(),
            100 + 3000 + 200
        );
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
    }

    /// Dry: lifted from ~14 dB under the voice to ~4 dB under it (+10 dB). Baked: unchanged.
    #[test]
    fn dry_stings_are_lifted_10_db_and_baked_ones_are_not() {
        assert_eq!(sting_gain_db(false), 10.0);
        assert_eq!(sting_gain_db(true), 0.0);
        assert!((db_to_gain(10.0) - 3.162_278).abs() < 1e-5);
        assert_eq!(db_to_gain(0.0), 1.0);
        let r = 24_000;
        for s in [Sting::Chime, Sting::Flash] {
            let (base, lifted) = (render(s, r), render_at(s, r, sting_gain_db(false)));
            assert_eq!(render_at(s, r, sting_gain_db(true)), base);
            let gained = db(rms(&lifted)) - db(rms(&base));
            assert!((gained - 10.0).abs() < 1e-3, "{gained}");
            // Lifted, the loudest sting still peaks well under the voice's 0.89 peak normalisation.
            let peak = lifted.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(peak < 0.45, "{peak}");
        }
        // Where the stings sit relative to the voice: 14 dB under before, 4 dB under after.
        assert_eq!(
            DRY_UNDER_VOICE_DB - sting_gain_db(false),
            TARGET_UNDER_VOICE_DB
        );
        // In the layout, the sting samples (and only they) are lifted.
        let v = vec![0.5f32; 1000];
        let a = assemble(&v, r, layout(Choice::Chime, true), 10.0, 0.0, 0.0);
        let c = chime(r);
        let k = 1000; // a sample inside the first note
        assert!((a[k] / c[k] - 3.162_278).abs() < 1e-3);
        assert_eq!(&a[a.len() - 1000..], &v[..]);
    }
}
