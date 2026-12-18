//! The radio break-in (PFX): how the music hands over to a jingle and
//! back, as if somebody cut into the broadcast to speak.
//!
//! ```text
//!  t (s)   0          1.2        2.0                 voice end  +0.6        +2.1
//!          |-- static in --|-- cross --|-- voice ... --|-- tail --|-- music return --|
//!  static  0 ......./‾‾‾‾‾‾ peak ‾‾‾‾‾‾\_ under _______/‾‾ peak ‾‾\.................0
//!  music   100 % ‾‾‾‾‾‾‾‾‾‾‾‾\_______ duck (15 %) ___________________/‾‾‾‾‾‾‾‾‾ 100 %
//!  voice                             ▶ starts                    ■ ends
//! ```
//!
//! 1. Static in: a radio-static bed (hiss + crackle) rises under the music.
//! 2. Cross: as it peaks the music ducks, like a signal being overtaken.
//! 3. Voice: the jingle starts; the static settles to a low bed under it
//!    (0 by default: baked segments carry their own noise, dry ones get it
//!    from the live effect chain).
//! 4. Out: when the voice ends the static comes back for a short tail (an
//!    optional tuning whistle sweeps), then the music returns while the
//!    static fades away.
//!
//! Between two episodes there is no music to duck: static in, voice,
//! static tail, and the next episode starts while the static fades.
//!
//! Everything here is pure: [`Curve`]s are functions of time, built from
//! the [`Transition`] settings, and [`Timeline`] evaluates a whole break
//! at any `t` for tests and for the offline demo render. The station uses
//! the same builders with real `Instant`s.

use std::time::{Duration, Instant};

/// The "Transition" settings.
#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    /// Off: the old straight duck (fade time) with no static.
    pub on: bool,
    pub static_in: f64,
    pub overlap: f64,
    /// The static's loudness at its peak, 0–1 (of the bed's full level).
    pub static_peak: f64,
    /// The static's loudness under the voice, 0–1.
    pub static_under_voice: f64,
    pub static_out: f64,
    pub music_return: f64,
    /// A heterodyne "tuning" whistle in the static tail.
    pub tuning_sweep: bool,
}

impl Default for Transition {
    fn default() -> Self {
        Self {
            on: true,
            static_in: 1.2,
            overlap: 0.8,
            static_peak: 0.5,
            static_under_voice: 0.,
            static_out: 0.6,
            music_return: 1.5,
            tuning_sweep: false,
        }
    }
}

/// How long the static takes to settle under the voice once it starts.
pub const SETTLE: f64 = 0.3;
/// How long the static takes to come back up when the voice ends.
pub const TAIL_RISE: f64 = 0.15;
/// The shortest ramp: shorter ones click.
pub const MIN_RAMP: f64 = 0.05;

/// The working rate of the static graphs.
const RATE: u32 = 22050;

/// mpv volume factor for a loudness fraction (mpv's volume is cubic, see
/// [`crate::station::duck_factor`]).
pub fn factor(loudness: f64) -> f64 {
    loudness.clamp(0., 1.).cbrt()
}

/// The static bed, a lavfi *source* graph (`av://lavfi:` for mpv, `-f
/// lavfi -i` for ffmpeg): pink hiss band-passed like the live effect's,
/// plus crackle. Full scale is about -13 dBFS RMS, so the default peak (0.5,
/// -6 dB) sits near a jingle's level: loud enough to cover
/// the music at its peak.
pub fn static_source() -> String {
    format!(
        "anoisesrc=color=pink:amplitude=1:sample_rate={RATE}:seed=11,highpass=f=400,lowpass=f=5000[h];\
         aevalsrc=exprs='if(lt(random(0),0.0012),(random(1)-0.5)*0.9,0)':s={RATE},highpass=f=800,lowpass=f=6000[c];\
         [h][c]amix=inputs=2:normalize=0:weights=2.2 1.5,aformat=sample_fmts=fltp:channel_layouts=mono[out0]"
    )
}

/// The tuning whistle alone, a lavfi source graph: a heterodyne tone
/// gliding between about 400 Hz and 1.4 kHz, band-limited like AM.
pub fn sweep_source() -> String {
    format!(
        "{},aformat=sample_fmts=fltp:channel_layouts=mono[out0]",
        whistle()
    )
}

fn whistle() -> String {
    format!(
        "aevalsrc=exprs='0.12*sin(2*PI*(900*t+500*sin(2*PI*0.8*t)/(2*PI*0.8)))':s={RATE},lowpass=f=3000"
    )
}

/// The noise mpv's `@radio` filter: its input (the static bed) plus the
/// whistle through `volume@sweep`, which the station moves with
/// `af-command`s (0 = silent).
pub fn sweep_filter() -> String {
    format!(
        "anull[bed];{},volume@sweep=volume=0[sw];[bed][sw]amix=inputs=2:duration=first:normalize=0",
        whistle()
    )
}

/// A ramp from `from` to `to` over `length` from `start`. Smooth ones
/// follow a smoothstep (no corners at either end); linear ones are the
/// old ducks and fades.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ramp {
    pub from: f64,
    pub to: f64,
    pub start: Instant,
    pub length: Duration,
    pub smooth: bool,
}

impl Ramp {
    pub fn hold(value: f64, now: Instant) -> Self {
        Self::new(value, value, now, Duration::ZERO)
    }

    pub fn new(from: f64, to: f64, start: Instant, length: Duration) -> Self {
        Self {
            from,
            to,
            start,
            length,
            smooth: false,
        }
    }

    pub fn smooth(from: f64, to: f64, start: Instant, seconds: f64) -> Self {
        Self {
            smooth: true,
            ..Self::new(from, to, start, secs(seconds))
        }
    }

    pub fn at(&self, now: Instant) -> f64 {
        if self.done(now) {
            return self.to;
        }
        let t = (now.saturating_duration_since(self.start).as_secs_f64()
            / self.length.as_secs_f64())
        .clamp(0., 1.);
        let t = if self.smooth {
            t * t * (3. - 2. * t)
        } else {
            t
        };
        self.from + (self.to - self.from) * t
    }

    pub fn done(&self, now: Instant) -> bool {
        self.length.is_zero() || now >= self.start + self.length
    }
}

fn secs(s: f64) -> Duration {
    Duration::from_secs_f64(s.max(0.))
}

/// Ramps one after another: before a ramp starts the value holds where
/// the previous one ended.
#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    ramps: Vec<Ramp>,
}

impl From<Ramp> for Curve {
    fn from(r: Ramp) -> Self {
        Self { ramps: vec![r] }
    }
}

impl Curve {
    pub fn hold(value: f64, now: Instant) -> Self {
        Ramp::hold(value, now).into()
    }

    /// Adds a smooth ramp to `to` from `start` (which must not be before
    /// the previous ramp's end).
    fn then(mut self, to: f64, start: Instant, seconds: f64) -> Self {
        let from = self.end();
        self.ramps.push(Ramp::smooth(from, to, start, seconds));
        self
    }

    /// The value at `now`.
    pub fn at(&self, now: Instant) -> f64 {
        match self.ramps.iter().rev().find(|r| r.start <= now) {
            Some(r) => r.at(now),
            None => self.ramps[0].from,
        }
    }

    /// True once the last ramp ended.
    pub fn done(&self, now: Instant) -> bool {
        self.ramps.last().is_none_or(|r| r.done(now))
    }

    /// The value it settles at.
    pub fn end(&self) -> f64 {
        self.ramps.last().map_or(0., |r| r.to)
    }

    /// When the last ramp ends.
    pub fn ends_at(&self) -> Instant {
        let r = self.ramps.last().expect("a curve has a ramp");
        r.start + r.length
    }
}

/// The music, static and whistle levels (mpv volume factors, 0–1) for one
/// part of a break.
#[derive(Clone, Debug, PartialEq)]
pub struct Envelope {
    pub music: Curve,
    pub noise: Curve,
    pub sweep: Curve,
}

impl Transition {
    /// When the voice starts, in seconds after the break began.
    pub fn voice_after(&self, between: bool) -> f64 {
        self.static_in.max(0.) + if between { 0. } else { self.overlap.max(0.) }
    }

    /// The break-in from `start`: the static rises from `noise_now` to its
    /// peak, then the music ducks from `music_now` to `duck_to` (left
    /// alone `between` episodes). The voice starts at the returned instant.
    pub fn break_in(
        &self,
        start: Instant,
        music_now: f64,
        noise_now: f64,
        duck_to: f64,
        between: bool,
    ) -> (Envelope, Instant) {
        let peak = factor(self.static_peak);
        let rise = self.static_in.max(MIN_RAMP);
        let noise = Curve::hold(noise_now, start).then(peak, start, rise);
        let cross_at = start + secs(self.static_in);
        let music = if between {
            Curve::hold(music_now, start)
        } else {
            Curve::hold(music_now, start).then(duck_to, cross_at, self.overlap.max(MIN_RAMP))
        };
        let voice_at = start + secs(self.voice_after(between));
        (
            Envelope {
                music,
                noise,
                sweep: Curve::hold(0., start),
            },
            voice_at,
        )
    }

    /// The static as the voice starts at `start`: it settles from
    /// `noise_now` to the under-voice level.
    pub fn under_voice(&self, start: Instant, noise_now: f64) -> Curve {
        Curve::hold(noise_now, start).then(factor(self.static_under_voice), start, SETTLE)
    }

    /// The way out from `start` (the voice ended): the static tail (and
    /// the whistle, if on), then the music returns from `music_now` to
    /// full while the static fades. Returns the envelope and when the
    /// tail ends (the music starts back, or the next episode starts
    /// `between` episodes).
    pub fn break_out(
        &self,
        start: Instant,
        music_now: f64,
        noise_now: f64,
        between: bool,
    ) -> (Envelope, Instant) {
        let peak = factor(self.static_peak);
        let tail = self.static_out.max(0.);
        let back_at = start + secs(tail);
        let back = self.music_return.max(MIN_RAMP);
        let noise = Curve::hold(noise_now, start)
            .then(peak, start, TAIL_RISE.min(tail).max(MIN_RAMP))
            .then(0., back_at.max(start + secs(MIN_RAMP)), back);
        let music = if between {
            Curve::hold(music_now, start)
        } else {
            Curve::hold(music_now, start).then(1., back_at, back)
        };
        let sweep = if self.tuning_sweep {
            let up = (tail / 2.).max(MIN_RAMP);
            Curve::hold(0., start)
                .then(1., start, up)
                .then(0., start + secs(up), up + back / 2.)
        } else {
            Curve::hold(0., start)
        };
        (
            Envelope {
                music,
                noise,
                sweep,
            },
            back_at,
        )
    }
}

/// Where a break is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Before the break (music only).
    Music,
    StaticIn,
    Cross,
    Voice,
    StaticOut,
    MusicReturn,
    /// After the break (music only again).
    Done,
}

/// The levels at one moment.
#[derive(Clone, Debug, PartialEq)]
pub struct Mix {
    pub phase: Phase,
    /// Music volume factor (1 = the listener's volume).
    pub music: f64,
    /// Static volume factor (1 = the bed at full).
    pub noise: f64,
    pub sweep: f64,
    pub voice: bool,
}

/// A whole break, laid out in seconds from `t = 0` (the break starts),
/// for a voice of `voice_seconds`: what the station does, as a pure
/// function of time.
#[derive(Clone, Debug)]
pub struct Timeline {
    pub t: Transition,
    pub between: bool,
    pub duck_to: f64,
    pub voice_seconds: f64,
    base: Instant,
    inn: Envelope,
    under: Curve,
    out: Envelope,
    pub voice_at: f64,
    pub voice_end: f64,
    pub back_at: f64,
    pub done_at: f64,
}

impl Timeline {
    pub fn new(t: &Transition, duck_level: f64, voice_seconds: f64, between: bool) -> Self {
        let base = Instant::now();
        let duck_to = factor(duck_level);
        let (inn, voice) = t.break_in(base, 1., 0., duck_to, between);
        let under = t.under_voice(voice, inn.noise.at(voice));
        let end = voice + secs(voice_seconds);
        let (out, back) = t.break_out(end, inn.music.at(end), under.at(end), between);
        let s = |i: Instant| i.duration_since(base).as_secs_f64();
        let done = out.noise.ends_at().max(out.music.ends_at());
        Self {
            t: t.clone(),
            between,
            duck_to,
            voice_seconds,
            voice_at: s(voice),
            voice_end: s(end),
            back_at: s(back),
            done_at: s(done),
            base,
            inn,
            under,
            out,
        }
    }

    pub fn at(&self, t: f64) -> Mix {
        let now = self.base + secs(t);
        let phase = if t < 0. {
            Phase::Music
        } else if t < self.t.static_in {
            Phase::StaticIn
        } else if t < self.voice_at {
            Phase::Cross
        } else if t < self.voice_end {
            Phase::Voice
        } else if t < self.back_at {
            Phase::StaticOut
        } else if t < self.done_at {
            Phase::MusicReturn
        } else {
            Phase::Done
        };
        let (music, noise, sweep) = match phase {
            Phase::Music => (1., 0., 0.),
            Phase::StaticIn | Phase::Cross => (
                self.inn.music.at(now),
                self.inn.noise.at(now),
                self.inn.sweep.at(now),
            ),
            Phase::Voice => (self.inn.music.at(now), self.under.at(now), 0.),
            _ => (
                self.out.music.at(now),
                self.out.noise.at(now),
                self.out.sweep.at(now),
            ),
        };
        Mix {
            phase,
            music,
            noise,
            sweep,
            voice: phase == Phase::Voice,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn ramps_and_curves() {
        let t0 = Instant::now();
        let ms = |m: u64| t0 + Duration::from_millis(m);
        let r = Ramp::new(1., 0., t0, Duration::from_secs(1));
        assert_eq!(r.at(ms(250)), 0.75, "linear");
        let s = Ramp::smooth(0., 1., t0, 1.);
        assert!(close(s.at(ms(500)), 0.5));
        assert!(s.at(ms(100)) < 0.1 && s.at(ms(900)) > 0.9, "eased ends");
        let c = Curve::hold(0., t0).then(1., t0, 1.).then(0., ms(2000), 1.);
        assert_eq!(c.at(ms(1500)), 1., "holds between ramps");
        assert!(close(c.at(ms(2500)), 0.5));
        assert!(!c.done(ms(2999)) && c.done(ms(3000)));
        assert_eq!(c.end(), 0.);
    }

    #[test]
    fn a_break_over_the_music_with_default_timings() {
        let t = Transition::default();
        let line = Timeline::new(&t, 0.15, 10., false);
        let duck = factor(0.15);
        let peak = factor(0.5);
        assert!(close(line.voice_at, 2.0), "static in 1.2 + cross 0.8");
        assert!(close(line.voice_end, 12.0));
        assert!(close(line.back_at, 12.6));
        assert!(close(line.done_at, 14.1));
        let at = |s: f64| line.at(s);
        // Static in: the music stays, the static rises.
        assert_eq!(at(-1.).phase, Phase::Music);
        let m = at(0.6);
        assert_eq!(m.phase, Phase::StaticIn);
        assert_eq!(m.music, 1.);
        assert!(close(m.noise, peak / 2.), "{m:?}");
        // Cross: the static at its peak, the music going down.
        let m = at(1.6);
        assert_eq!(m.phase, Phase::Cross);
        assert!(close(m.noise, peak));
        assert!(close(m.music, (1. + duck) / 2.));
        // Voice: music ducked, static settles to 0 (the default).
        let m = at(2.0);
        assert!(m.voice && m.phase == Phase::Voice);
        assert!(close(m.music, duck));
        assert!(close(m.noise, peak), "the settle starts at the voice");
        assert!(close(at(2.0 + SETTLE).noise, 0.));
        assert!(close(at(8.).noise, 0.) && close(at(8.).music, duck));
        // Out: the static tail, the music still down.
        let m = at(12.3);
        assert_eq!(m.phase, Phase::StaticOut);
        assert!(close(m.noise, peak) && close(m.music, duck));
        assert_eq!(m.sweep, 0., "no whistle by default");
        // Music return: up while the static fades.
        let m = at(12.6 + 0.75);
        assert_eq!(m.phase, Phase::MusicReturn);
        assert!(close(m.music, (1. + duck) / 2.));
        assert!(close(m.noise, peak / 2.));
        let m = at(14.1);
        assert_eq!(m.phase, Phase::Done);
        assert_eq!(
            (m.music, m.noise, m.sweep),
            (1., 0., 0.),
            "all the way back"
        );
    }

    #[test]
    fn levels_never_jump() {
        for between in [false, true] {
            let t = Transition {
                static_under_voice: 0.1,
                tuning_sweep: true,
                ..Transition::default()
            };
            let line = Timeline::new(&t, 0.15, 3., between);
            let mut last = line.at(-0.01);
            let mut s = 0.;
            while s < line.done_at + 0.5 {
                let m = line.at(s);
                for (a, b, what) in [
                    (last.music, m.music, "music"),
                    (last.noise, m.noise, "noise"),
                    (last.sweep, m.sweep, "sweep"),
                ] {
                    assert!((a - b).abs() < 0.05, "{what} jumps at {s}: {a} -> {b}");
                }
                last = m;
                s += 0.005;
            }
            assert_eq!(last.music, 1.);
            assert_eq!((last.noise, last.sweep), (0., 0.));
        }
    }

    #[test]
    fn between_episodes_nothing_ducks() {
        let line = Timeline::new(&Transition::default(), 0.15, 3., true);
        assert!(close(line.voice_at, 1.2), "no cross");
        assert!(close(line.back_at, 1.2 + 3. + 0.6), "the next episode");
        for s in [0., 1., 2., 4., 5., 7.] {
            assert_eq!(line.at(s).music, 1., "at {s}");
        }
        assert_eq!(line.at(1.0).phase, Phase::StaticIn);
        assert_eq!(line.at(1.3).phase, Phase::Voice);
        assert!(line.at(4.5).noise > 0.7);
        assert_eq!(line.at(line.done_at).noise, 0.);
    }

    #[test]
    fn the_tuning_whistle_sweeps_in_the_tail() {
        let t = Transition {
            tuning_sweep: true,
            ..Transition::default()
        };
        let line = Timeline::new(&t, 0.15, 3., false);
        assert_eq!(line.at(4.9).sweep, 0., "not under the voice");
        assert!(close(line.at(5.3).sweep, 1.), "at its top mid-tail");
        assert!(line.at(5.8).sweep > 0. && line.at(5.8).sweep < 1.);
        assert_eq!(line.at(line.done_at).sweep, 0.);
    }

    #[test]
    fn zero_timings_still_ramp_without_clicks() {
        let t = Transition {
            static_in: 0.,
            overlap: 0.,
            static_out: 0.,
            music_return: 0.,
            ..Transition::default()
        };
        let line = Timeline::new(&t, 0.15, 2., false);
        assert_eq!(line.voice_at, 0.);
        assert!(line.done_at >= MIN_RAMP);
        assert!(line.at(0.).noise < 0.01);
    }
}
