// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reverb: the room a sound is in.
//!
//! Eight echoes of lengths with nothing in common, each fed by all eight, so a click is thousands
//! of repeats before it can be heard as any. Two short all-pass filters blur it first. What goes
//! round loses exactly what makes it 60 dB quieter after Time.

use super::line::Line;
use super::{OUTPUT, Role, input, knob};
use crate::audio::engine::{In, Io, SECOND, Unit, unit, wave};
use crate::nodes::{Category, Control, NodeDef};

pub static DEF: NodeDef = NodeDef {
    slug: "reverb",
    category: Category::Sound,
    icon: "⛪",
    label: "Reverb",
    tooltip: "The room a sound is in. Time is how long it rings, Damping how soon the bright part \
              of it goes, and Mix how much of the room there is. Several notes come out \
              as one sound.",
    inputs: &[
        input("input", "Sound In"),
        knob("time", "Time", Control::num_log(2.0, 0.1, 20.0, 0.01, "s")),
        knob("damping", "Damping", Control::num(0.4, 0.0, 1.0, 0.01, "")),
        knob("mix", "Mix", Control::num(0.3, 0.0, 1.0, 0.01, "")),
    ],
    outputs: &[OUTPUT],
    sound: Some(Role::Adds(|s| {
        unit(Reverb {
            input: s.input("input"),
            time: s.input("time"),
            damping: s.input("damping"),
            mix: s.input("mix"),
        })
    })),
    ..NodeDef::EMPTY
};

struct Reverb {
    input: In,
    time: In,
    damping: In,
    mix: In,
}

/// How long each echo is, in samples: primes from 25 to 60 ms.
const ECHOES: [usize; 8] = [1201, 1409, 1621, 1847, 2089, 2341, 2609, 2879];
/// How long the blurs are.
const BLURS: [usize; 3] = [149, 211, 353];

/// Written out, as a system's own `log2` is not the same everywhere.
const LOG2_1000: f64 = 9.965_784_284_662_087;

#[derive(Clone)]
struct State {
    echoes: [Line; 8],
    blurs: [Line; 3],
    dull: [f64; 8],
    /// The Time each echo's loss was worked out for, and the losses.
    time: f64,
    keeps: [f64; 8],
}

impl Unit for Reverb {
    type State = State;

    fn start(&self) -> State {
        State {
            echoes: ECHOES.map(Line::new),
            blurs: BLURS.map(Line::new),
            dull: [0.0; 8],
            time: f64::NAN,
            keeps: [0.0; 8],
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        let time = io.get(self.time);
        if time.to_bits() != s.time.to_bits() {
            s.time = time;
            // 60 dB is a thousandth, which is two to nearly the minus ten.
            let fall = -LOG2_1000 / (time.max(0.05) * SECOND);
            s.keeps = ECHOES.map(|len| wave::exp2(fall * len as f64));
        }
        let dry = io.get(self.input);
        let mut x = dry;
        for (line, len) in s.blurs.iter_mut().zip(BLURS) {
            let was = line.read(len);
            let v = x + was * 0.6;
            line.write(v);
            x = was - v * 0.6;
        }
        let bright = 1.0 - io.get(self.damping).clamp(0.0, 1.0) * 0.8;
        let mut out = [0.0; 8];
        for i in 0..8 {
            s.dull[i] += (s.echoes[i].read(ECHOES[i]) - s.dull[i]) * bright;
            if s.dull[i].abs() < 1e-18 {
                s.dull[i] = 0.0;
            }
            out[i] = s.dull[i] * s.keeps[i];
        }
        // Each is fed itself less a quarter of them all, which loses nothing and mixes everything.
        let all: f64 = out.iter().sum();
        for (line, v) in s.echoes.iter_mut().zip(out) {
            line.write(x + v - all * 0.25);
        }
        // Turned over by turns, so the first of them do not pile up.
        let wet: f64 = out
            .iter()
            .enumerate()
            .map(|(i, v)| if i % 2 == 0 { *v } else { -v })
            .sum();
        let mix = io.get(self.mix).clamp(0.0, 1.0);
        dry * (1.0 - mix) + wet * 0.35 * mix
    }
}

#[cfg(test)]
mod tests {
    use crate::nodes::action::Edge;
    use crate::nodes::sound::bench::{Bench, level};

    /// A burst of noise rings on and is 60 dB down after Time, near enough.
    #[test]
    fn it_rings_for_its_time() {
        for time in [0.5, 2.0] {
            let mut bench = Bench::new("reverb");
            bench.set("time", time);
            bench.set("damping", 0.0);
            bench.set("mix", 1.0);
            let (hiss, gate, both) = (
                bench.add("hiss"),
                bench.add("envelope"),
                bench.add("multiply"),
            );
            bench.set_of(gate, "release", 0.0);
            bench.press_of(gate, "gate", 0, Edge::Down);
            bench.press_of(gate, "gate", 4800, Edge::Up);
            bench.cable(hiss, "sound", both, "a");
            bench.cable(gate, "sound", both, "b");
            bench.cable(both, "output", bench.under, "input");
            let sound = bench.play(0.2 + time);
            let around = |t: f64| {
                let at = ((0.1 + t) * 48_000.0) as usize;
                20.0 * level(&sound[at..at + 2400]).log10()
            };
            let fell = around(0.1 * time) - around(0.8 * time);
            assert!((fell - 42.0).abs() < 5.0, "{time}: {fell}");
            assert!(
                (0.01..0.5).contains(&level(&sound[..9600])),
                "{}",
                level(&sound[..9600])
            );
        }
    }
}
