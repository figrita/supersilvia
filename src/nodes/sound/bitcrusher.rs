// SPDX-License-Identifier: AGPL-3.0-or-later

//! Bitcrusher: a sound as an early sampler or a game console had it.
//!
//! **Rate** is how many times a second it looks at the sound, and it holds what it saw until the next. Nothing
//! is taken out first, so what is over half of Rate comes back as tones that were not there, which is the sound of it.
//! **Bits** is how many heights it knows. Nought is one of them, so a tail breaks up and then is gone.

use super::{OUTPUT, Role, input, knob};
use crate::audio::engine::{In, Io, SECOND, Unit, unit, wave};
use crate::nodes::{Category, Control, Family, NodeDef};

pub static DEF: NodeDef = NodeDef {
    slug: "bitcrusher",
    category: Category::Sound,
    family: Some(Family::Effects),
    icon: "🍟",
    label: "Bitcrusher",
    tooltip: "A sound as an old sampler or game console had it. Bits is how finely it knows how \
              loud: fewer is rougher, and a tail breaks up. Rate is how many times a second it \
              looks: lower is duller, with tones that were not there. Several notes come out as \
              one sound.",
    inputs: &[
        input("input", "Sound In"),
        knob("bits", "Bits", Control::num(8.0, 1.0, 16.0, 0.1, "")),
        knob(
            "rate",
            "Rate",
            Control::num_log(8000.0, 100.0, 48_000.0, 1.0, "Hz"),
        ),
        knob("mix", "Mix", Control::num(1.0, 0.0, 1.0, 0.01, "")),
    ],
    outputs: &[OUTPUT],
    sound: Some(Role::Adds(|s| {
        unit(Bitcrusher {
            input: s.input("input"),
            bits: s.input("bits"),
            rate: s.input("rate"),
            mix: s.input("mix"),
        })
    })),
    ..NodeDef::EMPTY
};

struct Bitcrusher {
    input: In,
    bits: In,
    rate: In,
    mix: In,
}

#[derive(Clone)]
struct State {
    held: f64,
    /// How much of the way to the next look it is. At 1 it looks.
    due: f64,
}

/// The nearest height that so many bits know, from -1 to 1.
fn crushed(x: f64, bits: f64) -> f64 {
    let steps = wave::exp2(bits.clamp(1.0, 24.0) - 1.0);
    (x.clamp(-1.0, 1.0) * steps).round() / steps
}

impl Unit for Bitcrusher {
    type State = State;

    fn start(&self) -> State {
        State {
            held: 0.0,
            due: 1.0,
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        let x = io.get(self.input);
        if s.due >= 1.0 {
            s.due -= s.due.floor();
            s.held = crushed(x, io.get(self.bits));
        }
        s.due += (io.get(self.rate) / SECOND).clamp(0.0, 1.0);
        let mix = io.get(self.mix).clamp(0.0, 1.0);
        x * (1.0 - mix) + s.held * mix
    }
}

#[cfg(test)]
mod tests {
    use crate::nodes::sound::bench::{Bench, peak, power_at};

    fn crush(pitch: f64, level: f64, set: &[(&str, f64)]) -> Vec<f32> {
        let mut bench = Bench::new("bitcrusher");
        for (key, to) in set {
            bench.set(key, *to);
        }
        let tone = bench.add("tone");
        bench.set_of(tone, "pitch", pitch);
        bench.set_of(tone, "level", level);
        bench.cable(tone, "sound", bench.under, "input");
        bench.play(1.0)
    }

    fn heights(sound: &[f32]) -> usize {
        let mut all: Vec<u32> = sound.iter().map(|v| (v + 2.0).to_bits()).collect();
        all.sort_unstable();
        all.dedup();
        all.len()
    }

    /// Three bits are four steps up, four down and nought, and one bit is up, down and nought.
    #[test]
    fn bits_are_heights() {
        let whole = ("rate", 48_000.0);
        assert_eq!(heights(&crush(100.0, 1.0, &[("bits", 3.0), whole])), 9);
        assert_eq!(heights(&crush(100.0, 1.0, &[("bits", 1.0), whole])), 3);
        // Under half a step there is nothing.
        assert_eq!(peak(&crush(100.0, 0.1, &[("bits", 3.0), whole])), 0.0);
    }

    /// It changes Rate times a second, and a tone over half of that comes back under it.
    #[test]
    fn rate_is_how_often_it_looks() {
        let sound = crush(3000.0, 0.8, &[("bits", 16.0), ("rate", 4000.0)]);
        let moves = sound.windows(2).filter(|w| w[0] != w[1]).count();
        assert!((3000..=4000).contains(&moves), "{moves}");
        let (folded, real) = (power_at(&sound, 1000.0), power_at(&sound, 3000.0));
        assert!(folded > real * 2.0, "{folded} {real}");
    }

    /// With all of both it is the sound, to a step of 16 bits, and with no Mix to the bit.
    #[test]
    fn at_its_finest_it_is_the_sound() {
        let mut plain = Bench::new("tone");
        plain.set("pitch", 440.0);
        plain.set("level", 0.5);
        let plain = plain.play(1.0);
        let fine = crush(440.0, 0.5, &[("bits", 16.0), ("rate", 48_000.0)]);
        for (a, b) in fine.iter().zip(&plain) {
            assert!((a - b).abs() < 2e-5, "{a} {b}");
        }
        assert_eq!(crush(440.0, 0.5, &[("mix", 0.0)]), plain);
    }
}
