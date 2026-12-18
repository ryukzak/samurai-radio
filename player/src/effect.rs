//! The live 1930s AM radio effect (`"effect": "am_1930s"` on a segment).
//!
//! The voice arrives dry; the player plays it through an mpv lavfi graph
//! adapted from the `am_1930s` ffmpeg chain in `docs/voice-research.md`:
//! a steep band-pass, horn honk, period compression, tube saturation and
//! grit, wow, a small boxy room, and hiss / crackle / hum beds generated
//! inside the graph. `loudnorm` is left out (it needs look-ahead and is
//! not live); a limiter keeps peaks in check.
//!
//! Every slider but wow maps to a filter option that takes runtime
//! commands, so a change is an `af-command` to one named filter and the
//! voice never stops. `vibrato` (wow) has no runtime options: changing wow
//! replaces the whole graph (`af set`), which mpv does without moving the
//! position.

use crate::mpv::FilterCommand;

/// The "Radio sound" settings.
#[derive(Clone, Debug, PartialEq)]
pub struct RadioSound {
    /// 0–1.
    pub hiss: f64,
    /// 0–1.
    pub crackle: f64,
    /// 0–1.
    pub hum: f64,
    /// Hz, 200–500.
    pub low_cut: f64,
    /// Hz, 2500–5000.
    pub high_cut: f64,
    /// 0–1.
    pub saturation: f64,
    /// 0–1.
    pub echo: f64,
    /// 0–1.
    pub wow: f64,
}

/// The working rate of the graph: AM radio never needed more.
const RATE: u32 = 22050;

/// How the effect is to change on a playing segment.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Nothing,
    /// Runtime commands to named filters; the graph stays.
    Commands(Vec<FilterCommand>),
    /// A new graph (`af set`).
    Rebuild(String),
}

fn f(x: f64) -> String {
    let s = format!("{x:.5}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-" {
        "0".into()
    } else {
        s.to_string()
    }
}

impl RadioSound {
    /// Pre-clip gain: 1 (clean) to 4 (hot).
    fn drive(&self) -> f64 {
        1. + 3. * self.saturation
    }
    /// After the clipper, so more drive is not much louder.
    fn trim(&self) -> f64 {
        1. / (1. + 1.5 * self.saturation)
    }
    fn grit(&self) -> f64 {
        0.5 * self.saturation
    }
    /// amix weights: dry voice, echo 23 ms, echo 37 ms, hiss, crackle, hum.
    fn weights(&self) -> String {
        [
            1.,
            0.5 * self.echo,
            0.3 * self.echo,
            0.024 * self.hiss,
            1.0 * self.crackle,
            0.06 * self.hum,
        ]
        .map(f)
        .join(" ")
    }

    /// The lavfi graph: one input (the voice), one output.
    pub fn graph(&self) -> String {
        let voice = [
            format!("aresample={RATE}"),
            "aformat=sample_fmts=fltp:channel_layouts=mono".into(),
            format!("highpass@lc1=f={}", f(self.low_cut)),
            format!("highpass@lc2=f={}", f(self.low_cut)),
            format!("lowpass@hc1=f={}", f(self.high_cut)),
            format!("lowpass@hc2=f={}", f(self.high_cut)),
            "equalizer=f=1500:t=q:w=1.2:g=5".into(),
            "acompressor=threshold=0.08:ratio=6:attack=5:release=120:makeup=3".into(),
            format!("volume@drive=volume={}", f(self.drive())),
            "asoftclip=type=atan:threshold=0.7".into(),
            format!("volume@trim=volume={}", f(self.trim())),
            format!(
                "acrusher@grit=bits=10:samples=1:mix={}:mode=log:aa=1",
                f(self.grit())
            ),
            format!("vibrato=f=0.6:d={}", f(0.04 * self.wow)),
            "asplit=3[dry][e1][e2]".into(),
        ]
        .join(",");
        let beds = [
            "[e1]adelay=delays=23[e1d]".to_string(),
            "[e2]adelay=delays=37[e2d]".into(),
            format!(
                "anoisesrc=color=pink:amplitude=1:sample_rate={RATE}:seed=7,highpass=f=400,lowpass=f=5000[hiss]"
            ),
            format!(
                "aevalsrc=exprs='if(lt(random(0),0.0006),(random(1)-0.5)*0.9,0)':s={RATE},highpass=f=800,lowpass=f=6000[crackle]"
            ),
            format!("sine=frequency=60:sample_rate={RATE}[hum]"),
            format!(
                "[dry][e1d][e2d][hiss][crackle][hum]amix@mix=inputs=6:duration=first:normalize=0:weights={},alimiter=limit=0.89",
                self.weights()
            ),
        ];
        format!("{voice};{}", beds.join(";"))
    }

    /// What to send mpv to go from `self` (playing now) to `new`.
    pub fn change_to(&self, new: &RadioSound) -> Change {
        if self == new {
            return Change::Nothing;
        }
        if self.wow != new.wow {
            return Change::Rebuild(new.graph());
        }
        let mut commands = vec![];
        let mut cmd = |target: &str, command: &str, argument: String| {
            commands.push(FilterCommand {
                target: target.into(),
                command: command.into(),
                argument,
            })
        };
        if self.low_cut != new.low_cut {
            cmd("highpass@lc1", "f", f(new.low_cut));
            cmd("highpass@lc2", "f", f(new.low_cut));
        }
        if self.high_cut != new.high_cut {
            cmd("lowpass@hc1", "f", f(new.high_cut));
            cmd("lowpass@hc2", "f", f(new.high_cut));
        }
        if self.saturation != new.saturation {
            cmd("volume@drive", "volume", f(new.drive()));
            cmd("volume@trim", "volume", f(new.trim()));
            cmd("acrusher@grit", "mix", f(new.grit()));
        }
        if self.weights() != new.weights() {
            cmd("amix@mix", "weights", new.weights());
        }
        Change::Commands(commands)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player_settings::PlayerSettings;

    #[test]
    fn the_default_graph() {
        let g = PlayerSettings::default().radio.graph();
        for part in [
            "highpass@lc1=f=300,highpass@lc2=f=300,lowpass@hc1=f=3400,lowpass@hc2=f=3400",
            "volume@drive=volume=2.5,asoftclip=type=atan:threshold=0.7,volume@trim=volume=0.57143",
            "acrusher@grit=bits=10:samples=1:mix=0.25",
            "vibrato=f=0.6:d=0.012",
            "weights=1 0.25 0.15 0.0084 0.35 0.012",
            "duration=first",
        ] {
            assert!(g.contains(part), "{part} not in {g}");
        }
        assert!(!g.contains("loudnorm"));
    }

    #[test]
    fn slider_moves_become_commands_and_wow_rebuilds() {
        let old = PlayerSettings::default().radio;
        assert_eq!(old.change_to(&old), Change::Nothing);
        let mut new = old.clone();
        new.hiss = 1.;
        new.low_cut = 400.;
        let Change::Commands(c) = old.change_to(&new) else {
            panic!()
        };
        let shown: Vec<String> = c
            .iter()
            .map(|c| format!("{} {} {}", c.target, c.command, c.argument))
            .collect();
        assert_eq!(
            shown,
            [
                "highpass@lc1 f 400",
                "highpass@lc2 f 400",
                "amix@mix weights 1 0.25 0.15 0.024 0.35 0.012",
            ]
        );
        let mut sat = old.clone();
        sat.saturation = 0.;
        let Change::Commands(c) = old.change_to(&sat) else {
            panic!()
        };
        assert_eq!(c.len(), 3);
        assert_eq!(c[0].argument, "1");
        let mut wow = old.clone();
        wow.wow = 0.;
        match old.change_to(&wow) {
            Change::Rebuild(g) => assert!(g.contains("vibrato=f=0.6:d=0,")),
            other => panic!("{other:?}"),
        }
    }
}
