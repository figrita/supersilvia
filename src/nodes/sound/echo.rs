// SPDX-License-Identifier: AGPL-3.0-or-later

//! Echo: a sound again, a little later, and again.
//!
//! silvia's Echo, which is her Time Delay too: at a Feedback of 0 and a Mix of 1 it is a plain
//! delay. **A cable may go round through it**, so what is between two repeats is anybody's: a
//! Filter that dulls each, a Formula that dirties it.
//!
//! Time slides to where it is put, as a tape's does, so moving it bends the pitch and never
//! clicks.

use super::line::Line;
use super::{OUTPUT, Role, input, knob, moved};
use crate::audio::engine::{In, Io, SECOND, Unit, unit, wave};
use crate::nodes::{Category, Control, Family, NodeDef, OutputDef};

/// The longest Time, in seconds.
const LONGEST: f32 = 2.0;

pub static DEF: NodeDef = NodeDef {
    slug: "echo",
    category: Category::Sound,
    family: Some(Family::Effects),
    icon: "🦇",
    label: "Echo",
    tooltip: "A sound again after Time, and again, each quieter by Feedback. For a plain delay \
              put Mix at 1 and Feedback at 0. A cable may go round through it: from its Sound \
              through a Filter and an Add back into its Sound In. Several notes come out as one \
              sound.",
    inputs: &[
        input("input", "Sound In"),
        moved(
            "time",
            "Time",
            Control::num_log(0.3, 0.001, LONGEST, 0.0001, "s"),
        ),
        knob(
            "feedback",
            "Feedback",
            Control::num(0.4, 0.0, 0.99, 0.01, ""),
        ),
        knob("mix", "Mix", Control::num(0.4, 0.0, 1.0, 0.01, "")),
    ],
    outputs: &[OutputDef {
        // What it gives is a sample late, which is what lets a cable go round.
        delayed: true,
        ..OUTPUT
    }],
    sound: Some(Role::Adds(|s| {
        unit(Echo {
            input: s.input("input"),
            time: s.input("time"),
            feedback: s.input("feedback"),
            mix: s.input("mix"),
            slide: wave::toward(0.05),
        })
    })),
    ..NodeDef::EMPTY
};

struct Echo {
    input: In,
    time: In,
    feedback: In,
    mix: In,
    slide: f64,
}

#[derive(Clone)]
struct State {
    line: Line,
    /// How far back it reads, on its way to Time. `None` before the first sample.
    back: Option<f64>,
}

impl Unit for Echo {
    type State = State;

    fn start(&self) -> State {
        State {
            line: Line::new((f64::from(LONGEST) * SECOND) as usize + 3),
            back: None,
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        // One less, since what this gives is read a sample later. What goes round inside is not.
        let to = (io.get(self.time).clamp(0.0, f64::from(LONGEST)) * SECOND - 1.0).max(1.0);
        let back = s.back.get_or_insert(to);
        if (to - *back).abs() < 0.001 {
            *back = to;
        } else {
            *back += (to - *back) * self.slide;
        }
        let x = io.get(self.input);
        let again = s.line.read_at(*back);
        let round = s.line.read_at(*back + 1.0);
        s.line
            .write(x + round * io.get(self.feedback).clamp(0.0, 0.99));
        let mix = io.get(self.mix).clamp(0.0, 1.0);
        x * (1.0 - mix) + again * mix
    }
}

#[cfg(test)]
mod tests {
    use crate::nodes::sound::bench::Bench;

    /// Every place a click comes back at, and how loud it is there.
    fn heard(sound: &[f32]) -> Vec<(usize, f32)> {
        let heard = sound.iter().enumerate().filter(|(_, v)| v.abs() > 0.01);
        heard
            .map(|(i, v)| (i, (v * 1000.0).round() / 1000.0))
            .collect()
    }

    /// One sample that is 1 at sample 100, into the Echo and round it as `patch` says.
    fn click(patch: impl Fn(&mut Bench)) -> Vec<(usize, f32)> {
        let mut bench = Bench::new("echo");
        // 1 on its sample 100, counting from 0, and 0 on every other.
        let click = bench.add("formula");
        bench.formula(click, "n = before(n, 0) + 1\nn == 101");
        bench.sounds(click, "a");
        bench.cable(click, "output", bench.under, "input");
        bench.set("time", 0.01);
        patch(&mut bench);
        heard(&bench.play(0.05))
    }

    /// It comes back after exactly Time, quieter by Feedback, and the dry sound beside it.
    #[test]
    fn it_comes_back_when_it_says() {
        let got = click(|bench| {
            bench.set("feedback", 0.5);
            bench.set("mix", 0.5);
        });
        assert_eq!(
            got[..4],
            [(101, 0.5), (580, 0.5), (1060, 0.25), (1540, 0.125)]
        );
    }

    /// Round through an Add it is the same echo, by a cable a person drew.
    #[test]
    fn a_cable_goes_round_it() {
        let got = click(|bench| {
            bench.set("feedback", 0.0);
            bench.set("mix", 1.0);
            let (half, add) = (bench.add("multiply"), bench.add("add"));
            let dry = bench.source_of(bench.under, "input");
            bench.set_of(half, "b", 0.5);
            bench.cable(bench.under, "sound", half, "a");
            bench.cable(half, "output", add, "b");
            bench.cable(dry.0, dry.1, add, "a");
            bench.cable(add, "output", bench.under, "input");
        });
        let loud: Vec<f32> = got.iter().map(|(_, v)| *v).collect();
        assert_eq!(loud, [1.0, 0.5, 0.25, 0.125]);
        let gaps: Vec<usize> = got.windows(2).map(|w| w[1].0 - w[0].0).collect();
        assert_eq!(gaps, [480; 3]);
    }
}
