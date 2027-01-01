// SPDX-License-Identifier: AGPL-3.0-or-later

//! Flanger: a sound beside itself a few thousandths of a second late, by more and less.
//!
//! Two tape machines playing one song, and a thumb on the flange of one reel. What is late by half of
//! its own wave is gone, and so is what is late by one and a half, and two and a half: **a comb of notches
//! evenly spaced**, all the way up, that opens and closes as the delay does. That is the jet
//! going over, and it wants something with a lot in it, a hiss, a cymbal or a saw.

use super::line::{Line, Round};
use super::{OUTPUT, Role, input, knob, moved};
use crate::audio::engine::{In, Io, SECOND, Unit, unit, wave};
use crate::nodes::{Category, Control, Family, NodeDef};

/// The longest Delay, in milliseconds.
const LONGEST: f32 = 10.0;

/// How many octaves the sweep goes either way at a Depth of 1.
const OCTAVES: f64 = 2.0;

pub static DEF: NodeDef = NodeDef {
    slug: "flanger",
    category: Category::Sound,
    family: Some(Family::Effects),
    icon: "🛫",
    label: "Flanger",
    tooltip: "A sound beside itself a moment late, by more and less: the jet going over. Delay is \
              how late, and Depth how far it swings. Feedback makes it ring like a pipe, and \
              under 0 like a hollow one. At a Depth of 0 it stands still, for a cable into Delay \
              to move. Several notes come out as one sound.",
    inputs: &[
        input("input", "Sound In"),
        knob(
            "rate",
            "Rate",
            Control::num_log(0.2, 0.01, 10.0, 0.01, "Hz"),
        ),
        knob("depth", "Depth", Control::num(0.7, 0.0, 1.0, 0.01, "")),
        moved(
            "delay",
            "Delay",
            Control::num_log(1.5, 0.1, LONGEST, 0.01, "ms"),
        ),
        knob(
            "feedback",
            "Feedback",
            Control::num(0.5, -0.95, 0.95, 0.01, ""),
        ),
        knob("mix", "Mix", Control::num(0.5, 0.0, 1.0, 0.01, "")),
    ],
    outputs: &[OUTPUT],
    sound: Some(Role::Adds(|s| {
        unit(Flanger {
            input: s.input("input"),
            rate: s.input("rate"),
            depth: s.input("depth"),
            delay: s.input("delay"),
            feedback: s.input("feedback"),
            mix: s.input("mix"),
        })
    })),
    ..NodeDef::EMPTY
};

struct Flanger {
    input: In,
    rate: In,
    depth: In,
    delay: In,
    feedback: In,
    mix: In,
}

#[derive(Clone)]
struct State {
    line: Line,
    round: Round,
}

impl Unit for Flanger {
    type State = State;

    fn start(&self) -> State {
        let most = f64::from(LONGEST) / 1000.0 * SECOND * wave::exp2(OCTAVES);
        State {
            line: Line::new(most as usize + 4),
            round: Round::default(),
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        let sweep = wave::sin(s.round.turns(io.get(self.rate)));
        let octaves = sweep * io.get(self.depth).clamp(0.0, 1.0) * OCTAVES;
        let delay = io.get(self.delay).clamp(0.0, f64::from(LONGEST));
        let back = (delay / 1000.0 * SECOND * wave::exp2(octaves)).max(2.0);
        let dry = io.get(self.input);
        let feedback = io.get(self.feedback).clamp(-0.95, 0.95);
        // The ring of it makes noise louder by this, which is taken off again.
        let even = (1.0 - feedback * feedback).sqrt();
        let late = s.line.read_smooth(back);
        s.line.write(dry * even + late * feedback);
        let mix = io.get(self.mix).clamp(0.0, 1.0);
        dry * (1.0 - mix) + late * mix
    }
}

#[cfg(test)]
mod tests {
    use crate::nodes::sound::bench::{Bench, level, peak};

    /// How loud a sine at `pitch` comes out of one that stands still at 1 ms, in dB.
    fn through(pitch: f64) -> f64 {
        let mut bench = Bench::new("flanger");
        for (key, to) in [("depth", 0.0), ("delay", 1.0), ("feedback", 0.0)] {
            bench.set(key, to);
        }
        let tone = bench.add("tone");
        bench.set_of(tone, "pitch", pitch);
        bench.set_of(tone, "level", 0.5);
        bench.cable(tone, "sound", bench.under, "input");
        let sound = bench.play(1.0);
        20.0 * (level(&sound[24_000..]) / (0.5 / 2f64.sqrt())).log10()
    }

    /// A millisecond late, what goes round an odd number of times in two of them is gone, and a whole
    /// number of times in one is all there.
    #[test]
    fn its_notches_are_evenly_spaced() {
        for i in 0..8 {
            let (gone, there) = (500.0 + 1000.0 * f64::from(i), 1000.0 * f64::from(i + 1));
            assert!(through(gone) < -50.0, "{gone}: {}", through(gone));
            assert!(through(there).abs() < 0.1, "{there}: {}", through(there));
        }
    }

    /// Everything at its most either way, and a noise at Delay.
    #[test]
    fn it_holds_whatever_is_done_to_it() {
        for feedback in [-0.95, 0.95] {
            let mut bench = Bench::new("flanger");
            for (key, to) in [("rate", 10.0), ("depth", 1.0), ("mix", 1.0)] {
                bench.set(key, to);
            }
            bench.set("feedback", feedback);
            let (hiss, wild, tone) = (bench.add("hiss"), bench.add("formula"), bench.add("tone"));
            bench.set_of(hiss, "level", 1.0);
            bench.formula(wild, "a * 20");
            bench.cable(hiss, "sound", wild, "a");
            bench.cable(wild, "output", bench.under, "delay");
            bench.option_of(tone, "waveform", "saw");
            bench.cable(tone, "sound", bench.under, "input");
            let most = peak(&bench.play(5.0));
            assert!(most < 4.0, "{feedback}: {most}");
        }
    }
}
