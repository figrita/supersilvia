// SPDX-License-Identifier: AGPL-3.0-or-later

//! Filter: takes the top, the bottom, all but a band or one band out of a sound.
//!
//! silvia's own: Robert Bristow-Johnson's biquad, 12 dB an octave, worked out again whenever a
//! number moves, so a sound may be cabled into Cutoff.

use super::{OUTPUT, Role, input, knob};
use crate::audio::engine::{In, Io, SECOND, Unit, unit, wave};
use crate::nodes::{Category, Control, NodeDef, OptionDef, OptionKind};

pub static DEF: NodeDef = NodeDef {
    slug: "filter",
    category: Category::Sound,
    icon: "☕",
    label: "Filter",
    tooltip: "Lets part of a sound through: what is under Cutoff, over it, near it, or all but \
              that. Resonance makes it ring there. Move Cutoff with an Envelope or an Oscillator.",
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
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        let at = (io.get(self.cutoff), io.get(self.resonance));
        if at != s.at {
            s.at = at;
            s.by = self.coefficients(at.0, at.1);
        }
        let x = io.get(self.input);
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
    use crate::nodes::sound::bench::{Bench, level};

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
}
