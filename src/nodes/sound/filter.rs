// SPDX-License-Identifier: AGPL-3.0-or-later

//! Filter: takes the top, the bottom, all but a band or one band out of a sound.
//!
//! 12 dB an octave: a state variable filter solved by the trapezoid rule (Andrew Simper, *Linear
//! Trapezoidal Integrated State Variable Filter*, 2013), which gives what silvia's biquad does where it
//! stands still. What it holds is a part of the sound whatever it is set to, so it may be set anew at
//! every sample, and a sound may be cabled into Cutoff.
//!
//! And a [`ladder`], which is a Low Pass by the same two knobs: 24 dB an octave,
//! thicker the louder what comes in is, and a tone of its own at the top of Resonance. A Multiply
//! before it is its drive.

use super::ladder::{self, Rungs, hushed};
use super::{OUTPUT, Role, input, knob, moved};
use crate::audio::engine::{In, Io, SECOND, Unit, unit, wave};
use crate::nodes::{Category, Control, Family, NodeDef, OptionDef, OptionKind};

pub static DEF: NodeDef = NodeDef {
    slug: "filter",
    category: Category::Sound,
    family: Some(Family::Parts),
    icon: "☕",
    label: "Filter",
    tooltip: "Lets part of a sound through: what is under Cutoff, over it, near it, or all but \
              that. Resonance makes it ring there. Move Cutoff with an Envelope or an Oscillator. \
              Ladder is a Moog's low pass: steeper, thicker the louder the sound that goes in, \
              and from a Resonance of about 20 it sings by itself at Cutoff.",
    inputs: &[
        input("input", "Sound In"),
        moved(
            "cutoff",
            "Cutoff",
            Control::num_log(1000.0, 20.0, 20_000.0, 0.01, "Hz"),
        ),
        knob(
            "resonance",
            "Resonance",
            Control::num_log(0.707, 0.1, 30.0, 0.01, ""),
        ),
    ],
    options: &[OptionDef {
        key: "mode",
        label: "Mode",
        default: "lowpass",
        choices: &[
            ("lowpass", "Low Pass"),
            ("highpass", "High Pass"),
            ("bandpass", "Band Pass"),
            ("notch", "Notch"),
            ("ladder", "Ladder"),
        ],
        kind: OptionKind::Runtime,
        ..OptionDef::EMPTY
    }],
    outputs: &[OUTPUT],
    sound: Some(Role::Makes(|s| {
        unit(Filter {
            input: s.input("input"),
            cutoff: s.input("cutoff"),
            resonance: s.input("resonance"),
            mode: match s.option("mode") {
                "highpass" => Mode::High,
                "bandpass" => Mode::Band,
                "notch" => Mode::Notch,
                "ladder" => Mode::Ladder,
                _ => Mode::Low,
            },
        })
    })),
    ..NodeDef::EMPTY
};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Low,
    High,
    Band,
    Notch,
    Ladder,
}

struct Filter {
    input: In,
    cutoff: In,
    resonance: In,
    mode: Mode,
}

/// What the first four modes are set to. Other nodes have such a filter in them too.
#[derive(Clone, Copy, Default)]
pub(super) struct Tuned {
    /// The tangent of half the angle that Cutoff turns in a sample.
    go: f64,
    /// One over Resonance.
    damp: f64,
    /// What the two are solved by.
    by: f64,
}

impl Tuned {
    /// The tangent of half the angle that `cutoff` turns in a sample.
    #[inline]
    pub(super) fn slope(cutoff: f64) -> f64 {
        let half = cutoff.clamp(20.0, SECOND / 2.0 - 20.0) / SECOND / 2.0;
        wave::sin(half) / wave::cos(half)
    }

    pub(super) fn new(cutoff: f64, resonance: f64) -> Self {
        let go = Self::slope(cutoff);
        let damp = 1.0 / resonance.max(0.1);
        Self {
            go,
            damp,
            by: 1.0 / (1.0 + go * (go + damp)),
        }
    }

    /// One sample into it, `z` being what it holds: what is under Cutoff, and what is near it, as
    /// loud there as it came.
    #[inline]
    pub(super) fn step(self, z: &mut [f64; 2], x: f64) -> (f64, f64) {
        let Self { go, damp, by } = self;
        let [z1, z2] = *z;
        let band = by * (z1 + go * (x - z2));
        let low = z2 + go * band;
        *z = [2.0 * band - z1, 2.0 * low - z2].map(hushed);
        (low, damp * band)
    }
}

#[derive(Clone)]
struct State {
    /// What it was set for: the mode, Cutoff and Resonance.
    at: Option<(Mode, f64, f64)>,
    tuned: Tuned,
    /// The band and the low, which mean the same in each of the four modes.
    z: [f64; 2],
    ladder: ladder::Set,
    rungs: Rungs,
}

impl State {
    fn set(&mut self, at: (Mode, f64, f64)) {
        let (mode, cutoff, resonance) = at;
        let is_ladder = mode == Mode::Ladder;
        // What the other kind holds is of a sound that is long gone.
        if self
            .at
            .is_some_and(|was| (was.0 == Mode::Ladder) != is_ladder)
        {
            self.z = [0.0; 2];
            self.rungs = Rungs::default();
        }
        self.at = Some(at);
        if is_ladder {
            self.ladder = ladder::Set::new(cutoff, resonance);
        } else {
            self.tuned = Tuned::new(cutoff, resonance);
        }
    }
}

impl Unit for Filter {
    type State = State;

    fn start(&self) -> State {
        State {
            at: None,
            tuned: Tuned::default(),
            z: [0.0; 2],
            ladder: ladder::Set::default(),
            rungs: Rungs::default(),
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        let at = (self.mode, io.get(self.cutoff), io.get(self.resonance));
        if s.at != Some(at) {
            s.set(at);
        }
        let x = io.get(self.input);
        if self.mode == Mode::Ladder {
            return s.rungs.step(s.ladder, x);
        }
        let (low, band) = s.tuned.step(&mut s.z, x);
        match self.mode {
            Mode::High => x - band - low,
            Mode::Band => band,
            Mode::Notch => x - band,
            Mode::Low | Mode::Ladder => low,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::sound::bench::{Bench, level, peak, power_at};

    /// How loud a sine at `pitch` comes out, against how loud it goes in, in dB.
    fn through(mode: &str, pitch: f64, resonance: f64) -> f64 {
        let mut bench = Bench::new("filter");
        bench.option("mode", mode);
        bench.set("resonance", resonance);
        let tone = bench.add("tone");
        bench.option_of(tone, "waveform", "sine");
        bench.set_of(tone, "pitch", pitch);
        bench.set_of(tone, "level", 0.5);
        bench.cable(tone, "sound", bench.under, "input");
        let sound = bench.play(1.0);
        20.0 * (level(&sound[24_000..]) / (0.5 / 2f64.sqrt())).log10()
    }

    /// Flat where it lets through, 3 dB down at Cutoff, 12 dB an octave past it.
    #[test]
    fn each_mode_lets_its_part_through() {
        let near = |got: f64, want: f64, by: f64| assert!((got - want).abs() < by, "{got} {want}");
        near(through("lowpass", 100.0, 0.707), 0.0, 0.1);
        near(through("lowpass", 1000.0, 0.707), -3.0, 0.1);
        near(through("lowpass", 4000.0, 0.707), -24.0, 0.6);
        near(through("highpass", 8000.0, 0.707), 0.0, 0.1);
        near(through("highpass", 1000.0, 0.707), -3.0, 0.1);
        near(through("highpass", 250.0, 0.707), -24.0, 0.6);
        near(through("bandpass", 1000.0, 2.0), 0.0, 0.1);
        assert!(through("bandpass", 100.0, 2.0) < -24.0);
        assert!(through("notch", 1000.0, 2.0) < -60.0);
        near(through("notch", 100.0, 2.0), 0.0, 0.1);
        near(through("lowpass", 1000.0, 10.0), 20.0, 0.1);
        // Right down at the bottom, where a cosine is next to 1.
        let mut bench = Bench::new("filter");
        bench.set("cutoff", 20.0);
        bench.input_number("input", 0.5);
        let sound = bench.play(1.0);
        near(f64::from(sound[47_999]), 0.5, 1e-3);
    }

    /// A Low Pass's own Cutoff and Resonance, and twice as steep.
    #[test]
    fn a_ladder_is_a_steeper_low_pass() {
        // Quiet, where nothing is bent.
        let quiet = |pitch: f64, resonance: f64| {
            let mut bench = Bench::new("filter");
            bench.option("mode", "ladder");
            bench.set("resonance", resonance);
            let tone = bench.add("tone");
            bench.set_of(tone, "pitch", pitch);
            bench.set_of(tone, "level", 0.01);
            bench.cable(tone, "sound", bench.under, "input");
            let sound = bench.play(1.0);
            20.0 * (level(&sound[24_000..]) / (0.01 / 2f64.sqrt())).log10()
        };
        let near = |got: f64, want: f64, by: f64| assert!((got - want).abs() < by, "{got} {want}");
        near(quiet(50.0, 0.707), 0.0, 0.1);
        near(quiet(1000.0, 0.707), -3.0, 0.2);
        near(quiet(8000.0, 0.707) - quiet(4000.0, 0.707), -25.0, 1.5);
        near(quiet(50.0, 5.0), 0.0, 0.2);
        near(quiet(1000.0, 5.0), 14.0, 1.0);
    }

    /// Cutoff thrown about in each of the four, by a tone and by a hiss, over all it has
    /// and past it.
    #[test]
    fn each_mode_holds_whatever_its_cutoff_does() {
        for mode in ["lowpass", "highpass", "bandpass", "notch"] {
            for (by, pitch, resonance) in [
                ("1000 + a * 500", 2000.0, 5.0),
                ("1000 + a * 500", 2000.0, 30.0),
                ("a * 20000", 8000.0, 0.707),
                ("a * 30000", 0.0, 30.0),
            ] {
                let mut bench = Bench::new("filter");
                bench.option("mode", mode);
                bench.set("resonance", resonance);
                let mover = bench.add(if pitch > 0.0 { "tone" } else { "hiss" });
                if pitch > 0.0 {
                    bench.set_of(mover, "pitch", pitch);
                }
                bench.set_of(mover, "level", 1.0);
                let (moved, saw) = (bench.add("formula"), bench.add("tone"));
                bench.formula(moved, by);
                bench.cable(mover, "sound", moved, "a");
                bench.cable(moved, "output", bench.under, "cutoff");
                bench.option_of(saw, "waveform", "saw");
                bench.set_of(saw, "pitch", 110.0);
                bench.cable(saw, "sound", bench.under, "input");
                let most = peak(&bench.play(2.0));
                assert!(most < 5.0, "{mode} {by} {resonance}: {most}");
            }
        }
    }

    /// Another Mode is heard though no number moves, and leaves nothing behind of the one before.
    #[test]
    fn another_mode_is_heard_at_once() {
        const MODES: [Mode; 5] = [Mode::Low, Mode::High, Mode::Band, Mode::Notch, Mode::Ladder];
        let filter = |mode| Filter {
            input: In::at(0),
            cutoff: In::at(1),
            resonance: In::at(2),
            mode,
        };
        // A saw at 110 Hz.
        let run = |mode, s: &mut State, from: usize, to: usize| -> Vec<f64> {
            let steps = (from..to).map(|i| {
                let x = 0.6 * (i as f64 * 110.0 / SECOND).fract() - 0.3;
                Io::standing(&[x, 1000.0, 2.0], |io| filter(mode).step(s, io))
            });
            steps.collect()
        };
        for was in MODES {
            for now in MODES {
                let (mut kept, mut fresh) = (filter(was).start(), filter(now).start());
                run(was, &mut kept, 0, 4800);
                run(now, &mut kept, 4800, 9600);
                run(now, &mut fresh, 0, 9600);
                let kept = run(now, &mut kept, 9600, 12_000);
                let fresh = run(now, &mut fresh, 9600, 12_000);
                let off = kept.iter().zip(&fresh).map(|(a, b)| (a - b).abs());
                assert!(off.fold(0.0, f64::max) < 1e-6);
                assert!(fresh.iter().any(|v| v.abs() > 0.01));
            }
        }
    }

    /// Louder in, more that was not in it, and never more than so loud out.
    #[test]
    fn a_ladder_thickens_as_it_is_driven() {
        let driven = |by: f64| {
            let mut bench = Bench::new("filter");
            bench.option("mode", "ladder");
            bench.set("cutoff", 4000.0);
            let (tone, loud) = (bench.add("tone"), bench.add("multiply"));
            bench.set_of(tone, "pitch", 220.0);
            bench.set_of(tone, "level", 1.0);
            bench.cable(tone, "sound", loud, "a");
            bench.set_of(loud, "b", by);
            bench.cable(loud, "output", bench.under, "input");
            let sound = bench.play(1.0);
            let third = power_at(&sound, 660.0) / power_at(&sound, 220.0);
            (10.0 * third.log10(), peak(&sound))
        };
        assert!(driven(0.03).0 < -60.0, "{:?}", driven(0.03));
        assert!((-33.0..-27.0).contains(&driven(1.0).0), "{:?}", driven(1.0));
        assert!((-15.0..-9.0).contains(&driven(8.0).0), "{:?}", driven(8.0));
        assert!(driven(8.0).1 < 3.0, "{:?}", driven(8.0));
    }

    /// With nothing in it, at the top of Resonance, it is a tone at Cutoff to 3 cents.
    #[test]
    fn a_ladder_sings_in_tune() {
        for cutoff in [110.0, 440.0, 1000.0, 2500.0, 5000.0, 9000.0] {
            let mut bench = Bench::new("filter");
            bench.option("mode", "ladder");
            bench.set("cutoff", cutoff);
            bench.set("resonance", 30.0);
            let sound = &bench.play(4.0)[96_000..];
            let ups: Vec<f64> = (1..sound.len())
                .filter(|i| sound[i - 1] < 0.0 && sound[*i] >= 0.0)
                .map(|i| {
                    let (a, b) = (f64::from(sound[i - 1]), f64::from(sound[i]));
                    i as f64 - b / (b - a)
                })
                .collect();
            let got = (ups.len() - 1) as f64 * 48_000.0 / (ups[ups.len() - 1] - ups[0]);
            let cents = 1200.0 * (got / cutoff).log2();
            assert!(cents.abs() < 3.0, "{cutoff}: {cents}");
            assert!(
                (0.2..0.35).contains(&peak(sound)),
                "{cutoff}: {}",
                peak(sound)
            );
        }
    }

    /// Cutoff thrown about at every sample over all it has, at full resonance and driven hard.
    #[test]
    fn a_ladder_holds_whatever_its_cutoff_does() {
        let mut bench = Bench::new("filter");
        bench.option("mode", "ladder");
        bench.set("resonance", 30.0);
        let (hiss, wild) = (bench.add("hiss"), bench.add("formula"));
        bench.set_of(hiss, "level", 1.0);
        bench.formula(wild, "a * 30000");
        bench.cable(hiss, "sound", wild, "a");
        bench.cable(wild, "output", bench.under, "cutoff");
        let (tone, loud) = (bench.add("tone"), bench.add("multiply"));
        bench.option_of(tone, "waveform", "square");
        bench.set_of(tone, "level", 1.0);
        bench.set_of(loud, "b", 3.0);
        bench.cable(tone, "sound", loud, "a");
        bench.cable(loud, "output", bench.under, "input");
        let sound = bench.play(5.0);
        assert!(peak(&sound) < 8.0, "{}", peak(&sound));
    }
}
