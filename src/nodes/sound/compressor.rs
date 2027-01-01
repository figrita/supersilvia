// SPDX-License-Identifier: AGPL-3.0-or-later

//! Compressor: turns a sound down while it, or another, is loud.
//!
//! How loud is measured in decibels, and so is what it is turned down by, which goes there over Attack and
//! comes back over Release (Dimitrios Giannoulis, Michael Massberg and Joshua Reiss, *Digital Dynamic Range
//! Compressor Design*, 2012). Round Threshold it begins gently, over 6 dB.
//!
//! **A side chain is a cable and not another node.** With nothing at Sidechain it listens to the sound
//! itself. With a kick there, the sound makes way for the kick.

use super::{OUTPUT, Role, input, knob};
use crate::audio::engine::{In, Io, Unit, unit, wave};
use crate::nodes::{Category, Control, Family, NodeDef};

pub static DEF: NodeDef = NodeDef {
    slug: "compressor",
    category: Category::Sound,
    family: Some(Family::Mixing),
    icon: "🗜",
    label: "Compressor",
    tooltip: "Turns a sound down while it is louder than Threshold, so loud and quiet are nearer: \
              at a Ratio of 4, 4 dB over comes out as 1. Gain makes it up again. Cable a kick \
              into Sidechain and it is the kick that turns the sound down, for a pad or a bass \
              that pumps. Several notes come out as one sound.",
    inputs: &[
        input("input", "Sound In"),
        input("sidechain", "Sidechain"),
        knob(
            "threshold",
            "Threshold",
            Control::num(-24.0, -60.0, 0.0, 0.1, "dB"),
        ),
        knob("ratio", "Ratio", Control::num_log(4.0, 1.0, 20.0, 0.01, "")),
        knob(
            "attack",
            "Attack",
            Control::num_log(0.005, 0.0001, 0.5, 0.0001, "s"),
        ),
        knob(
            "release",
            "Release",
            Control::num_log(0.15, 0.01, 2.0, 0.001, "s"),
        ),
        knob("gain", "Gain", Control::num(0.0, 0.0, 36.0, 0.1, "dB")),
        knob("mix", "Mix", Control::num(1.0, 0.0, 1.0, 0.01, "")),
    ],
    outputs: &[OUTPUT],
    sound: Some(Role::Adds(|s| {
        unit(Compressor {
            input: s.input("input"),
            sidechain: s.input("sidechain"),
            threshold: s.input("threshold"),
            ratio: s.input("ratio"),
            attack: s.input("attack"),
            release: s.input("release"),
            gain: s.input("gain"),
            mix: s.input("mix"),
        })
    })),
    ..NodeDef::EMPTY
};

/// What twice as loud is, in dB.
const TWICE: f64 = 6.020_599_913_279_624;

/// How wide the bend at Threshold is, in dB.
const KNEE: f64 = 6.0;

struct Compressor {
    input: In,
    sidechain: In,
    threshold: In,
    ratio: In,
    attack: In,
    release: In,
    gain: In,
    mix: In,
}

#[derive(Clone)]
struct State {
    /// How far down it should be by now, let go of at Release, and that again, taken up at
    /// Attack: both in dB.
    top: f64,
    down: f64,
    /// The two times and how much of the way a sample goes in each.
    attack: (f64, f64),
    release: (f64, f64),
}

fn pace(held: &mut (f64, f64), time: f64) -> f64 {
    if time.to_bits() != held.0.to_bits() {
        *held = (time, wave::toward(time));
    }
    held.1
}

/// How far down a sound so far over Threshold should go, in dB.
fn wanted(over: f64, ratio: f64) -> f64 {
    let slope = 1.0 - 1.0 / ratio;
    let into = over + KNEE / 2.0;
    if into <= 0.0 {
        0.0
    } else if into < KNEE {
        slope * into * into / (2.0 * KNEE)
    } else {
        slope * over
    }
}

impl Unit for Compressor {
    type State = State;

    fn start(&self) -> State {
        State {
            top: 0.0,
            down: 0.0,
            attack: (f64::NAN, 0.0),
            release: (f64::NAN, 0.0),
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        let x = io.get(self.input);
        let heard = if io.is_cabled(self.sidechain) {
            io.get(self.sidechain)
        } else {
            x
        };
        let loud = wave::log2(heard.abs().max(1e-9)) * TWICE;
        let want = wanted(loud - io.get(self.threshold), io.get(self.ratio).max(1.0));
        let release = pace(&mut s.release, io.get(self.release).max(0.001));
        let attack = pace(&mut s.attack, io.get(self.attack).max(0.000_01));
        s.top = want.max(s.top + (want - s.top) * release);
        s.down += (s.top - s.down) * attack;
        if s.top < 1e-9 && s.down < 1e-9 {
            (s.top, s.down) = (0.0, 0.0);
        }
        let wet = x * wave::exp2((io.get(self.gain) - s.down) / TWICE);
        let mix = io.get(self.mix).clamp(0.0, 1.0);
        x * (1.0 - mix) + wet * mix
    }
}

#[cfg(test)]
mod tests {
    use crate::nodes::action::Edge;
    use crate::nodes::sound::bench::{Bench, level, peak};

    /// How loud a tone of so many dB comes out, in dB, once it has settled.
    fn through(loud: f64, set: impl Fn(&mut Bench)) -> f64 {
        let mut bench = Bench::new("compressor");
        set(&mut bench);
        let tone = bench.add("tone");
        bench.set_of(tone, "pitch", 1000.0);
        bench.set_of(tone, "level", 10f64.powf(loud / 20.0));
        bench.cable(tone, "sound", bench.under, "input");
        let sound = bench.play(1.5);
        20.0 * (level(&sound[48_000..]) * 2f64.sqrt()).log10()
    }

    /// Nothing is done under Threshold, and over it each dB more comes out as one over Ratio.
    #[test]
    fn over_threshold_it_goes_by_ratio() {
        let near = |got: f64, want: f64| assert!((got - want).abs() < 0.3, "{got} {want}");
        near(through(-40.0, |_| ()), -40.0);
        near(through(-12.0, |_| ()), -21.0);
        near(through(0.0, |_| ()), -18.0);
        near(through(0.0, |b| b.set("ratio", 1.0)), 0.0);
        near(through(0.0, |b| b.set("gain", 18.0)), 0.0);
        near(through(0.0, |b| b.set("mix", 0.0)), 0.0);
        // In the middle of the bend it has begun, by a quarter of what the bend's end has.
        near(through(-24.0, |_| ()), -24.56);
    }

    /// Something at Sidechain turns the sound down for as long as it is there, and the sound's own
    /// loudness does not.
    #[test]
    fn a_kick_makes_way_for_itself() {
        let mut bench = Bench::new("compressor");
        bench.input_number("input", 0.5);
        let (tone, gate, kick) = (
            bench.add("tone"),
            bench.add("envelope"),
            bench.add("multiply"),
        );
        bench.set_of(tone, "level", 1.0);
        bench.set_of(gate, "release", 0.0);
        bench.press_of(gate, "gate", 24_000, Edge::Down);
        bench.press_of(gate, "gate", 33_600, Edge::Up);
        bench.cable(tone, "sound", kick, "a");
        bench.cable(gate, "sound", kick, "b");
        bench.cable(kick, "output", bench.under, "sidechain");
        let sound = bench.play(2.0);
        let at = |t: f64| sound[(t * 48_000.0) as usize];
        assert!((at(0.45) - 0.5).abs() < 1e-3, "{}", at(0.45));
        assert!(at(0.6) < 0.2, "{}", at(0.6));
        assert!((at(1.9) - 0.5).abs() < 1e-3, "{}", at(1.9));
        // A silent cable there is a kick that does not come.
        let mut still = Bench::new("compressor");
        still.input_number("input", 0.5);
        still.sounds(still.under, "sidechain");
        assert!((still.play(0.5)[20_000] - 0.5).abs() < 1e-6);
    }

    /// Down in Attack and back in Release: each is two thirds of its way after its time.
    #[test]
    fn it_takes_its_times() {
        let mut bench = Bench::new("compressor");
        for (key, to) in [("attack", 0.05), ("release", 0.2), ("threshold", -40.0)] {
            bench.set(key, to);
        }
        bench.input_number("input", 0.5);
        let (loud, gate) = (bench.add("formula"), bench.add("envelope"));
        bench.formula(loud, "a > 0.5");
        bench.set_of(gate, "release", 0.0);
        bench.press_of(gate, "gate", 24_000, Edge::Down);
        bench.press_of(gate, "gate", 72_000, Edge::Up);
        bench.cable(gate, "sound", loud, "a");
        bench.cable(loud, "output", bench.under, "sidechain");
        let sound = bench.play(2.5);
        let down = |t: f64| -20.0 * (f64::from(sound[(t * 48_000.0) as usize]) / 0.5).log10();
        // 40 dB over at a Ratio of 4.
        assert!((down(1.4) - 30.0).abs() < 0.2, "{}", down(1.4));
        assert!((down(0.552) / 30.0 - 0.632).abs() < 0.04, "{}", down(0.552));
        let back = 1.0 - down(1.752) / 30.0;
        assert!((0.45..0.68).contains(&back), "{back}");
    }

    /// Everything at its most, and a noise in both.
    #[test]
    fn it_holds_whatever_is_done_to_it() {
        let mut bench = Bench::new("compressor");
        for (key, to) in [
            ("threshold", -60.0),
            ("ratio", 20.0),
            ("attack", 0.0001),
            ("release", 0.01),
        ] {
            bench.set(key, to);
        }
        let hiss = bench.add("hiss");
        bench.set_of(hiss, "level", 1.0);
        bench.cable(hiss, "sound", bench.under, "input");
        bench.cable(hiss, "sound", bench.under, "sidechain");
        assert!(peak(&bench.play(3.0)) <= 1.0);
    }
}
