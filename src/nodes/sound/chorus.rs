// SPDX-License-Identifier: AGPL-3.0-or-later

//! Chorus: one sound as several that are never quite together.
//!
//! Each singer is the sound some 12 ms late, by a little more and less, so a little sharp and
//! a little flat by turns. They sing it at different places in the turn, so no two are out alike.
//! **All Mix and one singer is a vibrato**: the wavering with nothing to hear it against.

use super::line::{Line, Round};
use super::{OUTPUT, Role, input, knob};
use crate::audio::engine::{In, Io, SECOND, Unit, unit, wave};
use crate::nodes::{Category, Control, Family, NodeDef, OptionDef, OptionKind};

/// How late a singer is in the middle, and how far either way at a Depth of 1, in samples.
const LATE: f64 = 0.012 * SECOND;
const SWING: f64 = 0.005 * SECOND;

pub static DEF: NodeDef = NodeDef {
    slug: "chorus",
    category: Category::Sound,
    family: Some(Family::Effects),
    icon: "🐸",
    label: "Chorus",
    tooltip: "One sound as several that are never quite together, each a little sharp and a \
              little flat by turns. Singers is how many there are beside the sound itself. One \
              singer with Mix at 1 is a vibrato. Several notes come out as one sound.",
    inputs: &[
        input("input", "Sound In"),
        knob(
            "rate",
            "Rate",
            Control::num_log(0.8, 0.01, 10.0, 0.01, "Hz"),
        ),
        knob("depth", "Depth", Control::num(0.4, 0.0, 1.0, 0.01, "")),
        knob("mix", "Mix", Control::num(0.5, 0.0, 1.0, 0.01, "")),
    ],
    options: &[OptionDef {
        key: "singers",
        label: "Singers",
        default: "2",
        choices: &[("1", "1"), ("2", "2"), ("3", "3"), ("4", "4")],
        kind: OptionKind::Runtime,
        ..OptionDef::EMPTY
    }],
    outputs: &[OUTPUT],
    sound: Some(Role::Adds(|s| {
        let singers = s.option("singers").parse().unwrap_or(2).clamp(1, 4);
        unit(Chorus {
            input: s.input("input"),
            rate: s.input("rate"),
            depth: s.input("depth"),
            mix: s.input("mix"),
            singers,
            each: 1.0 / f64::from(singers).sqrt(),
        })
    })),
    ..NodeDef::EMPTY
};

struct Chorus {
    input: In,
    rate: In,
    depth: In,
    mix: In,
    singers: u32,
    /// How loud each is, so that more of them are not louder.
    each: f64,
}

#[derive(Clone)]
struct State {
    line: Line,
    round: Round,
}

impl Unit for Chorus {
    type State = State;

    fn start(&self) -> State {
        State {
            line: Line::new((LATE + SWING) as usize + 4),
            round: Round::default(),
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        let turn = s.round.turns(io.get(self.rate));
        let swing = io.get(self.depth).clamp(0.0, 1.0) * SWING;
        let dry = io.get(self.input);
        s.line.write(dry);
        let singers = (0..self.singers).map(|i| {
            let at = turn + f64::from(i) / f64::from(self.singers);
            // Each a little later than the one before, or two that stand still would be one.
            let late = LATE * (1.0 - 0.13 * f64::from(i));
            s.line.read_smooth(late + wave::sin(at) * swing)
        });
        let wet = singers.sum::<f64>() * self.each;
        let mix = io.get(self.mix).clamp(0.0, 1.0);
        dry * (1.0 - mix) + wet * mix
    }
}

#[cfg(test)]
mod tests {
    use crate::nodes::sound::bench::{Bench, level, peak};

    /// The pitch of a sine in each fiftieth of a second of two, after one that is late is there.
    fn pitches(sound: &[f32]) -> Vec<f64> {
        let ups: Vec<f64> = (4801..sound.len())
            .filter(|i| sound[i - 1] < 0.0 && sound[*i] >= 0.0)
            .map(|i| {
                let (a, b) = (f64::from(sound[i - 1]), f64::from(sound[i]));
                i as f64 - b / (b - a)
            })
            .collect();
        let turns = ups.windows(21).step_by(20);
        turns.map(|w| 20.0 * 48_000.0 / (w[20] - w[0])).collect()
    }

    /// One singer alone is a vibrato as deep as it is worked out to be, and round the note it was given.
    #[test]
    fn one_singer_is_a_vibrato() {
        let mut bench = Bench::new("chorus");
        bench.option("singers", "1");
        for (key, to) in [("mix", 1.0), ("rate", 2.0), ("depth", 0.4)] {
            bench.set(key, to);
        }
        let tone = bench.add("tone");
        bench.set_of(tone, "pitch", 1000.0);
        bench.cable(tone, "sound", bench.under, "input");
        let got = pitches(&bench.play(2.1));
        let most = got.iter().fold(0.0, |a: f64, b| a.max(*b));
        let least = got.iter().fold(f64::MAX, |a, b| a.min(*b));
        // 2 ms either way twice a second.
        let want = 1000.0 * std::f64::consts::TAU * 2.0 * 0.002;
        assert!((most - 1000.0 - want).abs() < 1.0, "{most}");
        assert!((1000.0 - least - want).abs() < 1.0, "{least}");
    }

    /// More of them are not louder, and nothing is far louder than it came.
    #[test]
    fn a_crowd_is_as_loud_as_one() {
        let loud = |singers: &str| {
            let mut bench = Bench::new("chorus");
            bench.option("singers", singers);
            bench.set("mix", 1.0);
            bench.set("depth", 1.0);
            let hiss = bench.add("hiss");
            bench.cable(hiss, "sound", bench.under, "input");
            let sound = bench.play(4.0);
            assert!(peak(&sound) < 2.0);
            20.0 * level(&sound[4800..]).log10()
        };
        for singers in ["2", "3", "4"] {
            let more = loud(singers) - loud("1");
            assert!(more.abs() < 0.5, "{singers}: {more}");
        }
    }
}
