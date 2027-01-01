// SPDX-License-Identifier: AGPL-3.0-or-later

//! Tremolo: a sound quieter and louder, by itself.
//!
//! Four ways, each from an amplifier or a pedal. **Smooth** is a plain wave. **Lamp** is a bulb that
//! flashes at a part that lets less through in the light: it drops at once and comes back slowly.
//! **Chop** is on and off. **Harmonic** does the low part and the high part by turns, so the
//! sound turns over more than it fades. The shape of Lamp was made by ear.
//!
//! Each note of several goes through by itself, since nothing in it is remembered but the turn.

use super::filter::Tuned;
use super::line::Round;
use super::{OUTPUT, Role, input, knob};
use crate::audio::engine::{In, Io, Unit, unit, wave};
use crate::nodes::{Category, Control, Family, NodeDef, OptionDef, OptionKind};

pub static DEF: NodeDef = NodeDef {
    slug: "tremolo",
    category: Category::Sound,
    family: Some(Family::Effects),
    icon: "🫨",
    label: "Tremolo",
    tooltip: "A sound quieter and louder, Rate times a second. Depth is how much quieter: at 1 it \
              is silent in between. Smooth is a plain wave, Lamp drops at once and comes back \
              slowly as an old amplifier's does, Chop is on and off, and Harmonic fades the low \
              part and the high part by turns.",
    inputs: &[
        input("input", "Sound In"),
        knob(
            "rate",
            "Rate",
            Control::num_log(5.0, 0.05, 30.0, 0.01, "Hz"),
        ),
        knob("depth", "Depth", Control::num(0.6, 0.0, 1.0, 0.01, "")),
    ],
    options: &[OptionDef {
        key: "mode",
        label: "Mode",
        default: "smooth",
        choices: &[
            ("smooth", "Smooth"),
            ("lamp", "Lamp"),
            ("chop", "Chop"),
            ("harmonic", "Harmonic"),
        ],
        kind: OptionKind::Runtime,
        ..OptionDef::EMPTY
    }],
    outputs: &[OUTPUT],
    sound: Some(Role::Makes(|s| {
        unit(Tremolo {
            input: s.input("input"),
            rate: s.input("rate"),
            depth: s.input("depth"),
            mode: match s.option("mode") {
                "lamp" => Mode::Lamp,
                "chop" => Mode::Chop,
                "harmonic" => Mode::Harmonic,
                _ => Mode::Smooth,
            },
            // Quick enough for a chop, and slow enough not to click.
            quick: wave::toward(0.001),
            split: Tuned::new(SPLIT, 0.5),
        })
    })),
    ..NodeDef::EMPTY
};

/// Where Harmonic parts the low from the high, in Hz.
const SPLIT: f64 = 700.0;

/// How much of a turn Lamp takes to drop.
const DROP: f64 = 0.15;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Smooth,
    Lamp,
    Chop,
    Harmonic,
}

struct Tremolo {
    input: In,
    rate: In,
    depth: In,
    mode: Mode,
    quick: f64,
    split: Tuned,
}

#[derive(Clone, Default)]
struct State {
    round: Round,
    /// How far down it is, twice over, each going to the one before it.
    down: [f64; 2],
    z: [f64; 2],
}

/// From 0 up to 1 and back as `turn` goes from 0 to 1.
fn hump(turn: f64) -> f64 {
    0.5 - 0.5 * wave::cos(turn)
}

impl Unit for Tremolo {
    type State = State;

    fn start(&self) -> State {
        State::default()
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        let turn = s.round.turns(io.get(self.rate));
        let to = match self.mode {
            Mode::Smooth | Mode::Harmonic => hump(turn),
            Mode::Lamp if turn < DROP => hump(turn / DROP * 0.5),
            Mode::Lamp => hump(0.5 + (turn - DROP) / (1.0 - DROP) * 0.5),
            Mode::Chop => f64::from(u8::from(turn >= 0.5)),
        };
        s.down[0] += (to - s.down[0]) * self.quick;
        s.down[1] += (s.down[0] - s.down[1]) * self.quick;
        let down = s.down[1];
        let depth = io.get(self.depth).clamp(0.0, 1.0);
        let x = io.get(self.input);
        // Kept up in every mode, so that another one starts where the sound is.
        let (low, band) = self.split.step(&mut s.z, x);
        if self.mode == Mode::Harmonic {
            // The low, the high and both halves of what is between them are the whole sound.
            let low = low + band * 0.5;
            let high = x - low;
            return low * (1.0 - depth * down) + high * (1.0 - depth * (1.0 - down));
        }
        x * (1.0 - depth * down)
    }
}

#[cfg(test)]
mod tests {
    use crate::nodes::sound::bench::Bench;

    /// How loud a steady 1 comes out at every sample, at 5 Hz.
    fn heard(mode: &str, depth: f64) -> Vec<f32> {
        let mut bench = Bench::new("tremolo");
        bench.option("mode", mode);
        bench.set("depth", depth);
        bench.input_number("input", 1.0);
        bench.play(1.0)[9600..].to_vec()
    }

    /// Down to what Depth leaves and up to what it was, in each mode, with no step in it that
    /// clicks.
    #[test]
    fn it_goes_as_far_down_as_depth_says() {
        for mode in ["smooth", "lamp", "chop"] {
            for depth in [0.0, 0.5, 1.0] {
                let sound = heard(mode, depth);
                let least = sound.iter().copied().fold(f32::MAX, f32::min);
                let most = sound.iter().copied().fold(0.0, f32::max);
                assert!(
                    (f64::from(least) - (1.0 - depth)).abs() < 0.01,
                    "{mode} {depth}: {least}"
                );
                assert!((most - 1.0).abs() < 0.01, "{mode} {depth}: {most}");
                let steps = sound.windows(2).map(|w| (w[1] - w[0]).abs());
                let step = steps.fold(0.0, f32::max);
                assert!(step < 0.01, "{mode} {depth}: {step}");
            }
        }
    }

    /// A Lamp is gone sooner than it is back.
    #[test]
    fn a_lamp_drops_quicker_than_it_comes_back() {
        let sound = heard("lamp", 1.0);
        let falls = sound.windows(2).filter(|w| w[1] < w[0]).count();
        let share = falls as f64 / sound.len() as f64;
        assert!((share - 0.15).abs() < 0.02, "{share}");
    }

    /// Harmonic at a Depth of 0 is the sound as it came. The low is down where the high is up.
    #[test]
    fn harmonic_does_the_two_parts_by_turns() {
        let at = |pitch: f64, depth: f64| -> Vec<f32> {
            let mut bench = Bench::new("tremolo");
            bench.option("mode", "harmonic");
            bench.set("depth", depth);
            bench.set("rate", 1.0);
            let tone = bench.add("tone");
            bench.set_of(tone, "pitch", pitch);
            bench.set_of(tone, "level", 1.0);
            bench.cable(tone, "sound", bench.under, "input");
            let sound = bench.play(1.0);
            let pieces = sound.as_chunks::<4800>().0.iter();
            pieces
                .map(|p| p.iter().fold(0.0, |a: f32, b| a.max(b.abs())))
                .collect()
        };
        assert!(at(200.0, 0.0).iter().all(|v| (v - 1.0).abs() < 0.01));
        let (low, high) = (at(60.0, 1.0), at(9000.0, 1.0));
        assert!(low[0] > 0.9 && low[5] < 0.2, "{low:?}");
        assert!(high[0] < 0.2 && high[5] > 0.9, "{high:?}");
    }
}
