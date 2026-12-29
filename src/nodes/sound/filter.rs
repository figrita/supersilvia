// SPDX-License-Identifier: AGPL-3.0-or-later

//! Filter: takes the top, the bottom, all but a band or one band out of a sound.
//!
//! silvia's own: Robert Bristow-Johnson's biquad, 12 dB an octave, worked out again whenever a
//! number moves, so a sound may be cabled into Cutoff.
//!
//! And a [`ladder`], which is a Low Pass by the same two knobs: 24 dB an octave,
//! thicker the louder what comes in is, and a tone of its own at the top of Resonance. A Multiply
//! before it is its drive.

use super::ladder::{self, Rungs};
use super::{OUTPUT, Role, input, knob};
use crate::audio::engine::{In, Io, SECOND, Unit, unit, wave};
use crate::nodes::{Category, Control, NodeDef, OptionDef, OptionKind};

pub static DEF: NodeDef = NodeDef {
    slug: "filter",
    category: Category::Sound,
    icon: "☕",
    label: "Filter",
    tooltip: "Lets part of a sound through: what is under Cutoff, over it, near it, or all but \
              that. Resonance makes it ring there. Move Cutoff with an Envelope or an Oscillator. \
              Ladder is a Moog's low pass: steeper, thicker the louder the sound that goes in, \
              and from a Resonance of about 20 it sings by itself at Cutoff.",
    inputs: &[
        input("input", "Sound In"),
        knob(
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

#[derive(Clone)]
struct State {
    /// What the coefficients were worked out for.
    at: (f64, f64),
    /// b0, b1, b2, a1, a2.
    by: [f64; 5],
    z: [f64; 2],
    ladder: ladder::Set,
    rungs: Rungs,
}

/// So small it is silence. A tail that goes on halving below it is hundreds of times slower to work
/// out than a sound.
const SILENCE: f64 = 1e-18;

impl Filter {
    fn coefficients(&self, cutoff: f64, resonance: f64) -> [f64; 5] {
        let turn = cutoff.clamp(20.0, SECOND / 2.0 - 20.0) / SECOND;
        let (sin, cos) = (wave::sin(turn), wave::cos(turn));
        let alpha = sin / (2.0 * resonance.max(0.1));
        let half = wave::sin(turn / 2.0);
        // 1 − cos and 1 + cos, the first by the half angle, since low down it is next to nothing.
        let (under, over) = (2.0 * half * half, 1.0 + cos);
        let b = match self.mode {
            Mode::Low => [under / 2.0, under, under / 2.0],
            Mode::High => [over / 2.0, -over, over / 2.0],
            Mode::Band => [alpha, 0.0, -alpha],
            Mode::Notch => [1.0, -2.0 * cos, 1.0],
            Mode::Ladder => [0.0; 3],
        };
        let a0 = 1.0 + alpha;
        [b[0], b[1], b[2], -2.0 * cos, 1.0 - alpha].map(|v| v / a0)
    }
}

impl Unit for Filter {
    type State = State;

    fn start(&self) -> State {
        State {
            at: (f64::NAN, f64::NAN),
            by: [0.0; 5],
            z: [0.0; 2],
            ladder: ladder::Set::default(),
            rungs: Rungs::default(),
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        let at = (io.get(self.cutoff), io.get(self.resonance));
        if at != s.at {
            s.at = at;
            match self.mode {
                Mode::Ladder => s.ladder = ladder::Set::new(at.0, at.1),
                _ => s.by = self.coefficients(at.0, at.1),
            }
        }
        let x = io.get(self.input);
        if matches!(self.mode, Mode::Ladder) {
            return s.rungs.step(s.ladder, x);
        }
        let [b0, b1, b2, a1, a2] = s.by;
        let y = b0 * x + s.z[0];
        s.z = [b1 * x - a1 * y + s.z[1], b2 * x - a2 * y];
        for z in &mut s.z {
            if z.abs() < SILENCE {
                *z = 0.0;
            }
        }
        y
    }
}

#[cfg(test)]
mod tests {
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
