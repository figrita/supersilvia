// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reverb: the room a sound is in.
//!
//! Eight echoes of lengths with nothing in common, each fed by all eight, so a click is thousands
//! of repeats before it can be heard as any. Two short all-pass filters blur it first. What goes
//! round loses exactly what makes it 60 dB quieter after Time.
//!
//! And [`spring`](super::spring), a guitar amplifier's, by the same three knobs.

use super::line::Line;
use super::spring::{self, Springs};
use super::{OUTPUT, Role, input, knob};
use crate::audio::engine::{In, Io, SECOND, Unit, unit, wave};
use crate::nodes::{Category, Control, Family, NodeDef, OptionDef, OptionKind};

pub static DEF: NodeDef = NodeDef {
    slug: "reverb",
    category: Category::Sound,
    family: Some(Family::Effects),
    icon: "⛪",
    label: "Reverb",
    tooltip: "The room a sound is in. Time is how long it rings, Damping how soon the bright part \
              of it goes, and Mix how much of the room there is. Spring is the one in a \
              guitar amplifier, that drips. Several notes come out as one sound.",
    inputs: &[
        input("input", "Sound In"),
        knob("time", "Time", Control::num_log(2.0, 0.1, 20.0, 0.01, "s")),
        knob("damping", "Damping", Control::num(0.4, 0.0, 1.0, 0.01, "")),
        knob("mix", "Mix", Control::num(0.3, 0.0, 1.0, 0.01, "")),
    ],
    options: &[OptionDef {
        key: "mode",
        label: "Mode",
        default: "room",
        choices: &[("room", "Room"), ("spring", "Spring")],
        kind: OptionKind::Runtime,
        ..OptionDef::EMPTY
    }],
    outputs: &[OUTPUT],
    sound: Some(Role::Adds(|s| {
        unit(Reverb {
            input: s.input("input"),
            time: s.input("time"),
            damping: s.input("damping"),
            mix: s.input("mix"),
            is_spring: s.option("mode") == "spring",
        })
    })),
    ..NodeDef::EMPTY
};

struct Reverb {
    input: In,
    time: In,
    damping: In,
    mix: In,
    is_spring: bool,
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
    /// The springs, what each keeps in a turn, and whether it is they that are heard.
    springs: Springs,
    spring_keeps: [f64; 2],
    was_spring: bool,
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
            springs: Springs::new(),
            spring_keeps: [0.0; 2],
            was_spring: self.is_spring,
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        let time = io.get(self.time);
        if time.to_bits() != s.time.to_bits() {
            s.time = time;
            // 60 dB is a thousandth, which is two to nearly the minus ten.
            let fall = -LOG2_1000 / (time.max(0.05) * SECOND);
            s.keeps = ECHOES.map(|len| wave::exp2(fall * len as f64));
            s.spring_keeps = spring::TURNS.map(|long| wave::exp2(fall * long));
        }
        let dry = io.get(self.input);
        let mix = io.get(self.mix).clamp(0.0, 1.0);
        if s.was_spring != self.is_spring {
            // What the other one still has in it is of long ago, the next time it is chosen.
            s.was_spring = self.is_spring;
            s.springs.clear();
            s.echoes
                .iter_mut()
                .chain(&mut s.blurs)
                .for_each(Line::clear);
            s.dull = [0.0; 8];
        }
        if self.is_spring {
            let bright = 1.0 - io.get(self.damping).clamp(0.0, 1.0) * 0.8;
            return dry * (1.0 - mix) + s.springs.step(dry, s.spring_keeps, bright) * mix;
        }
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
        dry * (1.0 - mix) + wet * 0.35 * mix
    }
}

#[cfg(test)]
mod tests {
    use crate::nodes::action::Edge;
    use crate::nodes::sound::bench::{Bench, level, power_at};

    /// A burst of noise rings on and is 60 dB down after Time, near enough.
    #[test]
    fn it_rings_for_its_time() {
        for (mode, time) in [
            ("room", 0.5),
            ("room", 2.0),
            ("spring", 1.0),
            ("spring", 3.0),
        ] {
            let mut bench = Bench::new("reverb");
            bench.option("mode", mode);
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
            assert!((fell - 42.0).abs() < 5.0, "{mode} {time}: {fell}");
            assert!(
                (0.01..0.5).contains(&level(&sound[..9600])),
                "{}",
                level(&sound[..9600])
            );
        }
    }

    /// A click comes back off a spring with its low part first, and nothing over what one carries.
    #[test]
    fn a_spring_drips() {
        let mut bench = Bench::new("reverb");
        bench.option("mode", "spring");
        bench.set("mix", 1.0);
        bench.set("damping", 0.0);
        let click = bench.add("formula");
        bench.formula(click, "n = before(n, 0) + 1\nn == 101");
        bench.sounds(click, "a");
        bench.cable(click, "output", bench.under, "input");
        let sound = bench.play(0.2);
        // When the first of it at a pitch is loudest, in samples after the click.
        let comes = |hz: f64| {
            let places = (0..60).map(|i| 101 + i * 50);
            places
                .max_by(|a, b| {
                    let at = |i: usize| power_at(&sound[i..i + 480], hz);
                    at(*a).total_cmp(&at(*b))
                })
                .unwrap()
        };
        let (low, high) = (comes(500.0), comes(3800.0));
        assert!(high > low + 200, "{low} {high}");
        let over = power_at(&sound, 8000.0) / power_at(&sound, 1000.0);
        assert!(10.0 * over.log10() < -24.0, "{over}");
    }

    /// The other mode begins with nothing in it, whatever it was left with.
    #[test]
    fn a_mode_starts_empty() {
        use super::*;
        let made = |is_spring| Reverb {
            input: In::at(0),
            time: In::at(1),
            damping: In::at(2),
            mix: In::at(3),
            is_spring,
        };
        for first in [false, true] {
            let mut s = made(first).start();
            let mut run = |is_spring: bool, x: f64, n: usize| {
                let step = |_| {
                    Io::standing(&[x, 2.0, 0.4, 1.0], |io| made(is_spring).step(&mut s, io)).abs()
                };
                (0..n).map(step).fold(0.0, f64::max)
            };
            assert!(run(first, 0.5, 9600) > 0.0);
            assert_eq!(run(!first, 0.0, 9600), 0.0);
            assert_eq!(run(first, 0.0, 9600), 0.0);
        }
    }
}
