// SPDX-License-Identifier: AGPL-3.0-or-later

//! Envelope: an action into a shape that rises and falls at every sample, for a volume or a pitch.
//!
//! The ADSR node draws the same shape once a frame, which moves a picture well and clicks in a
//! speaker. This one starts on the sample its Gate falls on, and no part of it is quicker than
//! 3 ms. A gate that comes again goes up from where it is.

use super::{OUTPUT, Role, knob};
use crate::audio::engine::{In, Io, SECOND, Unit, unit, wave};
use crate::graph::PortType::Action;
use crate::nodes::action::Edge;
use crate::nodes::{Category, Control, Family, InputDef, NodeDef};

pub static DEF: NodeDef = NodeDef {
    slug: "envelope",
    category: Category::Sound,
    family: Some(Family::Parts),
    icon: "💌",
    label: "Envelope",
    tooltip: "A shape from 0 up to 1 and back for a sound, started by an action: up over Attack, \
              down to Sustain over Decay, held as long as the action is, then to 0 over Release. \
              Multiply a Tone by it for a note. For a picture use an ADSR.",
    inputs: &[
        InputDef {
            key: "gate",
            label: "Gate",
            ty: Action,
            control: Control::Press,
        },
        knob("attack", "Attack", Control::num(0.01, 0.0, 5.0, 0.001, "s")),
        knob("decay", "Decay", Control::num(0.2, 0.0, 5.0, 0.001, "s")),
        knob("sustain", "Sustain", Control::num(0.6, 0.0, 1.0, 0.01, "")),
        knob(
            "release",
            "Release",
            Control::num(0.3, 0.0, 5.0, 0.001, "s"),
        ),
    ],
    outputs: &[OUTPUT],
    sound: Some(Role::Makes(|s| {
        unit(Envelope {
            gate: s.input("gate"),
            attack: s.input("attack"),
            decay: s.input("decay"),
            sustain: s.input("sustain"),
            release: s.input("release"),
        })
    })),
    ..NodeDef::EMPTY
};

struct Envelope {
    gate: In,
    attack: In,
    decay: In,
    sustain: In,
    release: In,
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Attack,
    Decay,
    Release,
}

#[derive(Clone)]
struct State {
    stage: Stage,
    at: f64,
    /// The last seconds a fall was worked out for, and how much of it goes in a sample.
    fall: (f64, f64),
}

/// So little of it is none. One that goes on halving is slow to work out.
const OVER: f64 = 1e-6;

/// The quickest any part of it is, in seconds.
const QUICK: f64 = 0.003;

impl State {
    /// How much of the way to its end a fall over `seconds` goes in one sample: all but a hundredth
    /// part of it in that time.
    fn falls(&mut self, seconds: f64) -> f64 {
        if self.fall.0.to_bits() != seconds.to_bits() {
            self.fall = (seconds, wave::toward(seconds.max(QUICK) / 5.0));
        }
        self.fall.1
    }
}

impl Unit for Envelope {
    type State = State;

    fn start(&self) -> State {
        State {
            stage: Stage::Release,
            at: 0.0,
            fall: (f64::NAN, 0.0),
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        match io.edge(self.gate) {
            Some(Edge::Down) => s.stage = Stage::Attack,
            Some(Edge::Up) => s.stage = Stage::Release,
            None => {}
        }
        match s.stage {
            Stage::Attack => {
                s.at += 1.0 / (io.get(self.attack).max(QUICK) * SECOND);
                if s.at >= 1.0 {
                    s.at = 1.0;
                    s.stage = Stage::Decay;
                }
            }
            // It goes on after a Sustain that moves, so a held note follows it.
            Stage::Decay => {
                let to = io.get(self.sustain).clamp(0.0, 1.0);
                s.at += (to - s.at) * s.falls(io.get(self.decay));
                if to == 0.0 && s.at < OVER {
                    s.at = 0.0;
                }
            }
            Stage::Release => {
                s.at -= s.at * s.falls(io.get(self.release));
                if s.at < OVER {
                    s.at = 0.0;
                }
            }
        }
        s.at
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::sound::bench::Bench;

    /// It starts on its sample, is at the top after Attack, near Sustain after Decay, holds it, and
    /// is gone after Release; and nothing in it steps.
    #[test]
    fn it_takes_the_times_it_says() {
        let mut bench = Bench::new("envelope");
        bench.set("attack", 0.05);
        bench.set("decay", 0.1);
        bench.set("sustain", 0.5);
        bench.set("release", 0.2);
        bench.press("gate", 1000, Edge::Down);
        bench.press("gate", 1000 + 24_000, Edge::Up);
        let sound = bench.play(1.0);
        assert!(sound[..1000].iter().all(|v| *v == 0.0));
        assert!(sound[1000] > 0.0, "on its sample");
        assert!((sound[1000 + 1200] - 0.5).abs() < 0.01, "half way up");
        assert!((sound[1000 + 2400] - 1.0).abs() < 0.01, "at the top");
        assert!((sound[1000 + 2400 + 4800] - 0.5).abs() < 0.01);
        assert!((sound[20_000] - 0.5).abs() < 0.001, "held");
        assert!(sound[1000 + 24_000 + 9600] < 0.01, "gone");
        let leap = sound.windows(2).map(|w| (w[1] - w[0]).abs());
        assert!(leap.fold(0.0, f32::max) < 0.01);
    }

    /// Held at a Sustain of 0 it comes to nothing at all, and not to ever less.
    #[test]
    fn it_falls_silent_while_it_is_held() {
        let [gate, attack, decay, sustain, release] = [0, 1, 2, 3, 4].map(In::at);
        let envelope = Envelope {
            gate,
            attack,
            decay,
            sustain,
            release,
        };
        let mut held = envelope.start();
        (held.stage, held.at) = (Stage::Decay, 1.0);
        for _ in 0..4800 {
            Io::standing(&[0.0, 0.0, 0.01, 0.0, 0.0], |io| {
                envelope.step(&mut held, io)
            });
        }
        assert_eq!(held.at, 0.0);
    }

    /// No time at all is 3 ms, and a gate that comes again goes up from where it is.
    #[test]
    fn it_never_clicks() {
        let mut bench = Bench::new("envelope");
        for key in ["attack", "decay", "release"] {
            bench.set(key, 0.0);
        }
        for i in 0..8 {
            bench.press(
                "gate",
                1000 + i * 300,
                [Edge::Down, Edge::Up][i as usize % 2],
            );
        }
        let sound = bench.play(0.2);
        let leap = sound.windows(2).map(|w| (w[1] - w[0]).abs());
        assert!(leap.fold(0.0, f32::max) < 0.04);
    }
}
