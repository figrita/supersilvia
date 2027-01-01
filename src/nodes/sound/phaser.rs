// SPDX-License-Identifier: AGPL-3.0-or-later

//! Phaser: notches that wander up and down through a sound.
//!
//! The sound goes through a row of filters that turn its phase and leave its loudness alone, the more
//! the higher it is. Added to the sound as it was, whatever has been turned right over is gone: a notch
//! for every two of them. **Nothing in it is an echo**, so the notches are not evenly spaced as a
//! Flanger's are, and there are few. The pedals of the 1970s had four such filters, so two notches.

use super::filter::Tuned;
use super::ladder::hushed;
use super::line::Round;
use super::{OUTPUT, Role, input, knob, moved};
use crate::audio::engine::{In, Io, Unit, unit, wave};
use crate::nodes::{Category, Control, Family, NodeDef, OptionDef, OptionKind};

pub static DEF: NodeDef = NodeDef {
    slug: "phaser",
    category: Category::Sound,
    family: Some(Family::Effects),
    icon: "🖖",
    label: "Phaser",
    tooltip: "Notches that wander up and down through a sound, for a slow, liquid swirl. Center \
              is where they wander round, and Depth how far. Feedback makes it ring and quack. \
              Stages is how many filters make them, two to a notch. At a Depth of 0 it stands \
              still, for a cable into Center to move. Several notes come out as one sound.",
    inputs: &[
        input("input", "Sound In"),
        knob(
            "rate",
            "Rate",
            Control::num_log(0.5, 0.01, 10.0, 0.01, "Hz"),
        ),
        knob("depth", "Depth", Control::num(0.7, 0.0, 1.0, 0.01, "")),
        moved(
            "center",
            "Center",
            Control::num_log(700.0, 50.0, 8000.0, 0.1, "Hz"),
        ),
        knob(
            "feedback",
            "Feedback",
            Control::num(0.3, 0.0, 0.95, 0.01, ""),
        ),
        knob("mix", "Mix", Control::num(0.5, 0.0, 1.0, 0.01, "")),
    ],
    options: &[OptionDef {
        key: "stages",
        label: "Stages",
        default: "4",
        choices: &[("2", "2"), ("4", "4"), ("6", "6"), ("8", "8"), ("12", "12")],
        kind: OptionKind::Runtime,
        ..OptionDef::EMPTY
    }],
    outputs: &[OUTPUT],
    sound: Some(Role::Adds(|s| {
        unit(Phaser {
            input: s.input("input"),
            rate: s.input("rate"),
            depth: s.input("depth"),
            center: s.input("center"),
            feedback: s.input("feedback"),
            mix: s.input("mix"),
            stages: s.option("stages").parse().unwrap_or(4).min(MOST),
        })
    })),
    ..NodeDef::EMPTY
};

const MOST: usize = 12;

/// How many octaves the sweep goes either way at a Depth of 1.
const OCTAVES: f64 = 2.0;

struct Phaser {
    input: In,
    rate: In,
    depth: In,
    center: In,
    feedback: In,
    mix: In,
    stages: usize,
}

#[derive(Clone, Default)]
struct State {
    round: Round,
    z: [f64; MOST],
    last: f64,
}

impl Unit for Phaser {
    type State = State;

    fn start(&self) -> State {
        State::default()
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        let sweep = wave::sin(s.round.turns(io.get(self.rate)));
        let octaves = sweep * io.get(self.depth).clamp(0.0, 1.0) * OCTAVES;
        let at = (io.get(self.center).max(20.0) * wave::exp2(octaves)).clamp(20.0, 20_000.0);
        let go = Tuned::slope(at);
        let (by, root) = (go / (1.0 + go), go.sqrt());
        let dry = io.get(self.input);
        let feedback = io.get(self.feedback).clamp(0.0, 0.95);
        // The ring of it makes noise louder by this, which is taken off again.
        let even = (1.0 - feedback * feedback).sqrt();
        let mut x = dry * even + s.last * feedback;
        for z in &mut s.z[..self.stages] {
            // Held by its energy, so that moving the filter neither adds to the sound nor takes
            // from it, and what goes round dies away however fast it is swept.
            let was = *z * root;
            let up = (x - was) * by;
            let low = was + up;
            *z = hushed((low + up) / root);
            x = 2.0 * low - x;
        }
        s.z[self.stages..].fill(0.0);
        s.last = x;
        let mix = io.get(self.mix).clamp(0.0, 1.0);
        dry * (1.0 - mix) + x * mix
    }
}

/// Where the first notch is beside the Center, for so many stages: each turns an equal part of the half
/// turn.
#[cfg(test)]
fn first_notch(stages: usize) -> f64 {
    (std::f64::consts::FRAC_PI_2 / stages as f64).tan()
}

#[cfg(test)]
mod tests {
    use super::first_notch;
    use crate::nodes::sound::bench::{Bench, level, peak};

    /// How loud a sine at `pitch` comes out of one that stands still, in dB.
    fn through(pitch: f64, set: impl Fn(&mut Bench)) -> f64 {
        let mut bench = Bench::new("phaser");
        bench.set("depth", 0.0);
        bench.set("center", 1000.0);
        bench.set("feedback", 0.0);
        set(&mut bench);
        let tone = bench.add("tone");
        bench.set_of(tone, "pitch", pitch);
        bench.set_of(tone, "level", 0.5);
        bench.cable(tone, "sound", bench.under, "input");
        let sound = bench.play(1.0);
        20.0 * (level(&sound[24_000..]) / (0.5 / 2f64.sqrt())).log10()
    }

    /// A notch for every two stages, where the row has turned the sound right over, and nothing lost
    /// far from them.
    #[test]
    fn two_stages_make_a_notch() {
        for stages in [2, 4, 8] {
            let notch = 1000.0 * first_notch(stages);
            let set = |bench: &mut Bench| bench.option("stages", &stages.to_string());
            assert!(
                through(notch, set) < -40.0,
                "{stages}: {}",
                through(notch, set)
            );
            assert!(
                through(20.0, set) > -1.5,
                "{stages}: {}",
                through(20.0, set)
            );
        }
        // Four of them have their second as far over the Center as the first is under it.
        let second = 1000.0 / first_notch(4);
        assert!(through(second, |_| ()) < -40.0);
        assert!(
            through(1000.0, |_| ()) > -0.1,
            "between the two it is whole"
        );
        // All of one is as loud as it came, whatever its pitch.
        for pitch in [100.0, 414.0, 1000.0, 5000.0] {
            let got = through(pitch, |bench| bench.set("mix", 1.0));
            assert!(got.abs() < 0.01, "{pitch}: {got}");
        }
    }

    /// Everything at its most, and a noise at Center.
    #[test]
    fn it_holds_whatever_is_done_to_it() {
        let mut bench = Bench::new("phaser");
        bench.option("stages", "12");
        for (key, to) in [
            ("rate", 10.0),
            ("depth", 1.0),
            ("feedback", 0.95),
            ("mix", 1.0),
        ] {
            bench.set(key, to);
        }
        let (hiss, wild, tone) = (bench.add("hiss"), bench.add("formula"), bench.add("tone"));
        bench.set_of(hiss, "level", 1.0);
        bench.formula(wild, "a * 30000");
        bench.cable(hiss, "sound", wild, "a");
        bench.cable(wild, "output", bench.under, "center");
        bench.option_of(tone, "waveform", "saw");
        bench.cable(tone, "sound", bench.under, "input");
        let most = peak(&bench.play(5.0));
        assert!(most < 4.0, "{most}");
    }
}
