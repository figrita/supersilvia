// SPDX-License-Identifier: AGPL-3.0-or-later

//! Dirt: five pedals that bend a sound out of shape, each worked out from its circuit.
//!
//! The resistors, capacitors, diodes and transistors are those of the schematics, so a knob does between its ends
//! what it does on the pedal, and a cable may turn it. What is left out is what is not heard: batteries,
//! switches, and the transistors that only pass a sound on.
//!
//! - **Overdrive**: an op-amp with two diodes round it. What comes in is added to what they let through, so a note
//!   keeps its edge, and only what is over 720 Hz is driven all the way.
//! - **Distortion**: an op-amp with more gain than it has speed for, into two diodes to ground.
//! - **Big Fuzz**: two transistors with diodes round each, one after the other, and a tone knob with a dip in
//!   its middle.
//! - **Round Fuzz**: two germanium transistors, each setting where the other rests, which is why it cleans up as the
//!   sound gets quieter. They are solved together ([`Pair`]).
//! - **Octave Fuzz**: one stage of the Big Fuzz into a transformer and two germanium diodes, which fold the lower half
//!   of every wave up, so a single note is an octave higher.

use super::circuit::{
    Diodes, LATE, Net, Over, Part, RATE, SILICON, Stage, Staged, Under, corner, exp,
};
use super::{OUTPUT, Role, input, knob};
use crate::audio::engine::{In, Io, Unit, unit, wave};
use crate::nodes::{Category, Choices, Control, Family, NodeDef, OptionDef, OptionKind};

const TYPES: Choices = &[
    ("overdrive", "Overdrive"),
    ("distortion", "Distortion"),
    ("bigfuzz", "Big Fuzz"),
    ("roundfuzz", "Round Fuzz"),
    ("octavefuzz", "Octave Fuzz"),
];

const fn part(default: f32) -> Control {
    Control::num(default, 0.0, 1.0, 0.01, "")
}

pub static DEF: NodeDef = NodeDef {
    slug: "dirt",
    category: Category::Sound,
    family: Some(Family::Effects),
    icon: "🐷",
    label: "Dirt",
    tooltip: "Five distortion pedals, each worked out from its circuit. Overdrive is warm and keeps \
              the edge of a note, Distortion is hard, Big Fuzz is thick and sings on, Round Fuzz \
              cleans up as the sound gets quieter, and Octave Fuzz puts a single note an octave up. \
              Several notes come out as one sound, and grind against each other as they do in a pedal.",
    inputs: &[
        input("input", "Sound In"),
        knob("drive", "Drive", part(0.5)),
        knob("tone", "Tone", part(0.5)),
        knob("level", "Level", part(0.5)),
        knob("mix", "Mix", part(1.0)),
    ],
    options: &[OptionDef {
        key: "type",
        label: "Type",
        default: "overdrive",
        choices: TYPES,
        kind: OptionKind::Runtime,
        ..OptionDef::EMPTY
    }],
    outputs: &[OUTPUT],
    sound: Some(Role::Adds(|s| {
        let (input, drive, tone) = (s.input("input"), s.input("drive"), s.input("tone"));
        let (level, mix) = (s.input("level"), s.input("mix"));
        let kind = match s.option("type") {
            "distortion" => Kind::Distortion,
            "bigfuzz" => Kind::Big,
            "roundfuzz" => Kind::Round,
            "octavefuzz" => Kind::Octave,
            _ => Kind::Overdrive,
        };
        unit(Dirt {
            input,
            drive,
            tone,
            level,
            mix,
            kind,
        })
    })),
    ..NodeDef::EMPTY
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Overdrive,
    Distortion,
    Big,
    Round,
    Octave,
}

struct Dirt {
    input: In,
    drive: In,
    tone: In,
    level: In,
    mix: In,
    kind: Kind,
}

/// How many volts a sound of 1 is, which is a guitar played hard.
const VOLTS: f64 = 0.5;

/// How often knobs that turn are worked out, in samples.
const EVERY: i64 = 16;

/// A knob whose middle is a tenth of its way, as a volume's is, from `least` of it.
fn tapered(knob: f64, least: f64) -> f64 {
    let curve = (wave::exp2(knob * 6.34) - 1.0) / 80.0;
    least + (1.0 - least) * curve
}

/// What each pedal is where its knobs are, and what it remembers.
#[derive(Clone)]
enum Pedal {
    Overdrive {
        clips: Stage,
        clipped: Staged,
        tone: Net<3>,
        held: [f64; 3],
    },
    Distortion {
        gain: Net<4>,
        held: [f64; 4],
        was: f64,
        block: Under,
        clipped: f64,
        tone: f64,
        toned: Under,
    },
    Big {
        sustain: f64,
        clipped: [Staged; 2],
        tone: Net<2>,
        held: [f64; 2],
    },
    Round {
        pair: Pair,
        fuzz: f64,
        block: Under,
        tone: f64,
        toned: Under,
    },
    Octave {
        gain: f64,
        clipped: Staged,
        folded: f64,
        block: Under,
        tone: f64,
        toned: Under,
    },
}

/// 51 kΩ, and the knob's 500 kΩ.
fn overdriven(drive: f64) -> Stage {
    Stage {
        ohms: 4700.0,
        farads: 47e-9,
        back: 51e3 + 500e3 * tapered(drive, 0.0),
        back_farads: 51e-12,
        diodes: SILICON,
    }
}

/// The overdrive's second op-amp: what is over 720 Hz goes down, and comes back up as Tone is turned.
fn overdrive_tone(tone: f64) -> Net<3> {
    let pot = 20e3;
    Net::new(
        &[
            Part::Ohms(1, 2, 1000.0),
            Part::Farads(2, 0, 0.22e-6),
            Part::Ohms(2, 0, 10e3),
            Part::Ohms(2, 3, pot * tone),
            Part::Ohms(3, 4, pot * (1.0 - tone)),
            Part::Ohms(3, 5, 220.0),
            Part::Farads(5, 0, 0.22e-6),
            Part::Op(2, 4, 6),
            Part::Ohms(6, 4, 1000.0),
            // What feeds the next pedal.
            Part::Farads(6, 7, 1e-6),
            Part::Ohms(7, 0, 110e3),
        ],
        7,
    )
}

/// The distortion's op-amp. It is slow: what it can do at a pitch is a megahertz over that.
fn distorted(drive: f64) -> Net<4> {
    Net::new(
        &[
            Part::Ohms(3, 2, 100e3 * tapered(drive, 0.0005)),
            Part::Farads(3, 2, 100e-12),
            Part::Ohms(2, 4, 47.0),
            Part::Farads(4, 0, 2.2e-6),
            Part::Ohms(2, 5, 560.0),
            Part::Farads(5, 0, 4.7e-6),
            Part::Slow(1, 2, 3, 1e6),
        ],
        3,
    )
}

/// One of the two stages of the Big Fuzz.
const BIG: Stage = Stage {
    ohms: 10e3,
    farads: 100e-9,
    back: 270e3,
    back_farads: 470e-12,
    diodes: SILICON,
};

/// A way for what is low and a way for what is high, with the knob between the two.
fn big_tone(tone: f64) -> Net<2> {
    Net::new(
        &[
            Part::Ohms(1, 2, 39e3),
            Part::Farads(2, 0, 10e-9),
            Part::Farads(1, 3, 3.9e-9),
            Part::Ohms(3, 0, 22e3),
            Part::Ohms(2, 4, 100e3 * tone),
            Part::Ohms(4, 3, 100e3 * (1.0 - tone)),
            Part::Ohms(4, 0, 400e3),
        ],
        4,
    )
}

const GERMANIUM: Diodes = Diodes {
    leaks: 2e-7,
    volts: 0.0335,
};

/// What two diodes at the ends of a transformer let through to 100 kΩ: the one or the other, whichever is up.
fn folded(x: f64, was: f64) -> f64 {
    let Diodes { leaks, volts } = GERMANIUM;
    let (by, x) = (1.0 / 100e3, x.abs().min(6.0) / volts);
    let both = leaks * (exp(x) + exp(-x));
    // Near where it is, as how much goes through is near what it was.
    let near = both / (2.0 * leaks + by * was.max(0.0));
    let mut at = volts * std::f64::consts::LN_2 * wave::log2(near);
    for _ in 0..8 {
        let through = both * exp(-at / volts);
        let to = at + (through - 2.0 * leaks - by * at) / (through / volts + by);
        let moved = (to - at).abs();
        at = to;
        if moved < 1e-7 {
            break;
        }
    }
    at
}

/// The two transistors of the Round Fuzz, and what stands on its four wires: the base and the collector of the first,
/// the emitter and the collector of the second. The first's collector is the second's base.
#[derive(Clone)]
struct Pair {
    at: [f64; 4],
    /// The capacitor it comes in by and the one that Drive is over.
    held: [f64; 2],
}

/// An AC128, turned the right way up: how much it leaks, e times as much at so many volts, and how much more goes
/// through than in, the right way round and the wrong.
const LEAKS: f64 = 2e-7;
const WARM: f64 = 0.0259;
const GAINS: [f64; 2] = [80.0, 120.0];
const WRONG: f64 = 10.0;

const BATTERY: f64 = 9.0;
/// The guitar and its lead, the way in, what the first's collector hangs on, what the second's does, the way back
/// and the knob.
const SOURCE: f64 = 10e3;
const COUPLES: f64 = 2.2e-6;
const FIRST: f64 = 33e3;
const SECOND: f64 = 8.67e3;
const BACK: f64 = 100e3;
const KNOB: f64 = 1000.0;
const KNOB_FARADS: f64 = 20e-6;

/// What goes through a junction, and how that changes with its volts. From a third of an ampere on, which is more than
/// there is, it goes on straight, so that a guess far off is not out of all reach.
#[inline]
fn junction(volts: f64) -> (f64, f64) {
    const MOST: f64 = 14.5;
    let at = volts / WARM;
    let flows = LEAKS * exp(at.min(MOST));
    let more = (at - MOST).max(0.0);
    (flows * (1.0 + more) - LEAKS, flows / WARM)
}

/// What a transistor takes at its base and its collector, and how that changes with the volts from base to emitter and
/// to collector.
#[inline]
fn transistor(gain: f64, emitter: f64, collector: f64) -> [[f64; 3]; 2] {
    let ((right, a), (wrong, b)) = (junction(emitter), junction(collector));
    [
        [right / gain + wrong / WRONG, a / gain, b / WRONG],
        [right - wrong - wrong / WRONG, a, -b - b / WRONG],
    ]
}

impl Pair {
    /// At rest, which is where one that has been switched on for a while is.
    fn new(fuzz: f64) -> Self {
        let mut pair = Self {
            at: [0.15, 0.6, 0.45, 4.5],
            held: [0.0; 2],
        };
        for _ in 0..8 {
            pair.solve(None, (1.0 / KNOB, 0.0));
        }
        // What each holds to let nothing through.
        pair.held[0] = -pair.at[0];
        pair.held[1] = 2.0 * KNOB_FARADS * RATE * pair.at[2] * fuzz;
        pair
    }

    /// Where the four wires stand, by Newton: what comes in, by how much and from what volts, and what the knob is to
    /// the second's emitter.
    fn solve(&mut self, comes: Option<(f64, f64)>, (knob, knob_flows): (f64, f64)) {
        let (into, from) = comes.unwrap_or((0.0, 0.0));
        for _ in 0..40 {
            let [base, middle, emitter, out] = self.at;
            let [b1, c1] = transistor(GAINS[0], base, base - middle);
            let [b2, c2] = transistor(GAINS[1], middle - emitter, middle - out);
            let back = 1.0 / BACK;
            // What flows out of each wire, which is to be nothing.
            let flows = [
                b1[0] + (base - emitter) * back + (base - from) * into,
                c1[0] + b2[0] - (BATTERY - middle) / FIRST,
                emitter * knob - knob_flows + (emitter - base) * back - b2[0] - c2[0],
                c2[0] - (BATTERY - out) / SECOND,
            ];
            let both = [b2[1] + c2[1], b2[2] + c2[2]];
            let mut rows = [
                [b1[1] + b1[2] + back + into, -b1[2], -back, 0.0],
                [
                    c1[1] + c1[2],
                    b2[1] + b2[2] - c1[2] + 1.0 / FIRST,
                    -b2[1],
                    -b2[2],
                ],
                [-back, -both[0] - both[1], both[0] + knob + back, both[1]],
                [0.0, c2[1] + c2[2], -c2[1], 1.0 / SECOND - c2[2]],
            ];
            let mut by = flows;
            for i in 0..4 {
                let row = rows[i];
                for j in i + 1..4 {
                    let share = rows[j][i] / row[i];
                    for (v, of) in rows[j].iter_mut().zip(row).skip(i) {
                        *v -= share * of;
                    }
                    by[j] -= share * by[i];
                }
            }
            for i in (0..4).rev() {
                let rest: f64 = (i + 1..4).map(|j| rows[i][j] * by[j]).sum();
                by[i] = (by[i] - rest) / rows[i][i];
            }
            let most = by.iter().fold(0.0f64, |most, v| most.max(v.abs()));
            // A junction a tenth of a volt off is e to the 4 off, and a whole step from there goes too far.
            let most_by = [0.1, 0.5, 0.1, 2.0];
            for ((at, by), most) in self.at.iter_mut().zip(by).zip(most_by) {
                *at -= by.clamp(-most, most);
            }
            if most < 1e-6 {
                break;
            }
        }
    }

    /// The second's collector, in volts.
    #[inline]
    fn step(&mut self, fuzz: f64, x: f64) -> f64 {
        let slow = 1.0 / (2.0 * COUPLES * RATE);
        let into = 1.0 / (SOURCE + slow);
        let from = x - self.held[0];
        // The knob: what is over its wiper, and under that the rest of it beside the capacitor.
        let over = (KNOB * (1.0 - fuzz)).max(1.0);
        let goes = 2.0 * KNOB_FARADS * RATE;
        let under = 1.0 / (KNOB * fuzz).max(1.0) + goes;
        let share = 1.0 / (1.0 + over * under);
        self.solve(Some((into, from)), (under * share, self.held[1] * share));
        let flows = (from - self.at[0]) * into;
        self.held[0] += 2.0 * slow * flows;
        let wiper = (self.at[2] / over + self.held[1]) * over * share;
        self.held[1] = 2.0 * goes * wiper - self.held[1];
        self.at[3]
    }
}

/// A knob that takes the highs off after the pedal, for the two that had none.
fn lid(tone: f64) -> f64 {
    corner(700.0 * wave::exp2(tone * 4.0))
}

/// What the op-amp goes to, and how far it gets in a sample, in volts.
const RAILS: f64 = 4.2;
const SLEW: f64 = 0.3e6 / RATE;

impl Pedal {
    fn new(kind: Kind, drive: f64, tone: f64) -> Self {
        match kind {
            Kind::Overdrive => Self::Overdrive {
                clips: overdriven(drive),
                clipped: Staged::default(),
                tone: overdrive_tone(tone),
                held: [0.0; 3],
            },
            Kind::Distortion => Self::Distortion {
                gain: distorted(drive),
                held: [0.0; 4],
                was: 0.0,
                block: Under::default(),
                clipped: 0.0,
                tone: rat(tone),
                toned: Under::default(),
            },
            Kind::Big => Self::Big {
                sustain: tapered(drive, 0.01),
                clipped: [Staged::default(); 2],
                tone: big_tone(tone),
                held: [0.0; 2],
            },
            Kind::Round => {
                let pair = Pair::new(drive);
                Self::Round {
                    block: Under(pair.at[3]),
                    pair,
                    fuzz: drive,
                    tone: lid(tone),
                    toned: Under::default(),
                }
            }
            Kind::Octave => Self::Octave {
                gain: tapered(drive, 0.02),
                clipped: Staged::default(),
                folded: 0.0,
                block: Under::default(),
                tone: lid(tone),
                toned: Under::default(),
            },
        }
    }

    fn turn(&mut self, to: f64, toned: f64) {
        match self {
            Self::Overdrive { clips, tone, .. } => {
                (*clips, *tone) = (overdriven(to), overdrive_tone(toned));
            }
            Self::Distortion { gain, tone, .. } => (*gain, *tone) = (distorted(to), rat(toned)),
            Self::Big { sustain, tone, .. } => {
                (*sustain, *tone) = (tapered(to, 0.01), big_tone(toned));
            }
            Self::Round { fuzz, tone, .. } => (*fuzz, *tone) = (to, lid(toned)),
            Self::Octave { gain, tone, .. } => (*gain, *tone) = (tapered(to, 0.02), lid(toned)),
        }
    }

    /// Volts in, and about as loud a sound out from each of them.
    #[inline]
    fn step(&mut self, x: f64) -> f64 {
        match self {
            Self::Overdrive {
                clips,
                clipped,
                tone,
                held,
            } => {
                let x = x.clamp(-RAILS, RAILS);
                let over = (x + clips.step(clipped, x)).clamp(-RAILS, RAILS);
                tone.step(held, over) * LOUD[0]
            }
            Self::Distortion {
                gain,
                held,
                was,
                block,
                clipped,
                tone,
                toned,
            } => {
                let to = gain.step(held, x).clamp(-RAILS, RAILS);
                *was += (to - *was).clamp(-SLEW, SLEW);
                let x = *was - block.step(DIRECT, *was);
                let by = 1.0 / 1000.0;
                *clipped = SILICON.across(x * by, by, *clipped);
                toned.step(*tone, *clipped) * LOUD[1]
            }
            Self::Big {
                sustain,
                clipped: [one, two],
                tone,
                held,
            } => {
                let x = -BIG.step(one, x * BOOST * *sustain);
                let x = -BIG.step(two, x);
                tone.step(held, x) * LOUD[2]
            }
            Self::Round {
                pair,
                fuzz,
                block,
                tone,
                toned,
            } => {
                let x = pair.step(*fuzz, x);
                toned.step(*tone, x - block.step(DIRECT, x)) * LOUD[3]
            }
            Self::Octave {
                gain,
                clipped,
                folded: was,
                block,
                tone,
                toned,
            } => {
                // The transformer gives each diode the whole of it, and twice as many volts.
                let x = BIG.step(clipped, x * BOOST * *gain) * 2.0;
                *was = folded(x, *was);
                let x = *was - block.step(DIRECT, *was);
                toned.step(*tone, x) * LOUD[4]
            }
        }
    }
}

/// How much the Big Fuzz is turned up before its first diodes.
const BOOST: f64 = 12.0;

/// A capacitor that keeps back what stands still: under 15 Hz.
const DIRECT: f64 = 15.0 * std::f64::consts::TAU / RATE;

/// What each comes out at, so that they are about as loud as one another.
const LOUD: [f64; 5] = [0.8, 0.42, 1.75, 0.066, 1.6];

/// The distortion's tone knob, the other way round from the pedal's, where up is duller: 475 Hz to 20 kHz.
fn rat(tone: f64) -> f64 {
    let ohms = 1500.0 + 100e3 * (wave::exp2((1.0 - tone) * 6.0) - 1.0) / 63.0;
    corner(1.0 / (std::f64::consts::TAU * ohms * 3.3e-9))
}

#[derive(Clone)]
struct State {
    /// The pedal, and where the knobs are that it is set for. `None` before the first sample.
    pedal: Option<(Pedal, (f64, f64))>,
    over: Over,
    /// The sound itself, as late as what is beside it.
    dry: [f64; LATE],
    place: usize,
}

impl Unit for Dirt {
    type State = (Kind, State);

    fn start(&self) -> Self::State {
        let state = State {
            pedal: None,
            over: Over::new(),
            dry: [0.0; LATE],
            place: 0,
        };
        (self.kind, state)
    }

    fn step(&self, (kind, s): &mut Self::State, io: &Io<'_>) -> f64 {
        let [drive, tone, level, mix] =
            [self.drive, self.tone, self.level, self.mix].map(|knob| io.get(knob).clamp(0.0, 1.0));
        if *kind != self.kind {
            (*kind, s.pedal) = (self.kind, None);
        }
        let (pedal, at) = s
            .pedal
            .get_or_insert_with(|| (Pedal::new(self.kind, drive, tone), (drive, tone)));
        if io.now() % EVERY == 0 && *at != (drive, tone) {
            pedal.turn(drive, tone);
            *at = (drive, tone);
        }
        let x = io.get(self.input);
        let wet = s.over.step(x * VOLTS, |x| pedal.step(x));
        let dry = std::mem::replace(&mut s.dry[s.place], x);
        s.place = (s.place + 1) % LATE;
        dry * (1.0 - mix) + wet * mix * 2.0 * level
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::sound::bench::{Bench, level, peak, power_at};

    const KINDS: [Kind; 5] = [
        Kind::Overdrive,
        Kind::Distortion,
        Kind::Big,
        Kind::Round,
        Kind::Octave,
    ];

    /// A sine into a pedal.
    fn bent(kind: &str, pitch: f64, loud: f64, set: impl Fn(&mut Bench)) -> Vec<f32> {
        let mut bench = Bench::new("dirt");
        bench.option("type", kind);
        set(&mut bench);
        let tone = bench.add("tone");
        bench.set_of(tone, "pitch", pitch);
        bench.set_of(tone, "level", loud);
        bench.cable(tone, "sound", bench.under, "input");
        bench.play(1.0).split_off(24_000)
    }

    /// Whatever goes in, where the knobs are, what comes out is not past all bounds, and ends when it does.
    #[test]
    fn it_holds_whatever_is_done_to_it() {
        for kind in KINDS {
            for drive in [0.0, 0.5, 1.0] {
                let mut pedal = Pedal::new(kind, drive, 1.0);
                let mut by = 1u32;
                for i in 0..120_000 {
                    by = by.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let hiss = f64::from(by) / 2f64.powi(31) - 1.0;
                    let x = if i % 20 < 10 { hiss } else { 1.0 };
                    let y = pedal.step(50.0 * x);
                    assert!(y.abs() < 20.0, "{kind:?} {drive} {i}: {y}");
                }
            }
        }
    }

    /// A tone knob takes off the highs as it goes down, on every one of them.
    #[test]
    fn tone_is_dull_to_bright() {
        for (kind, _) in TYPES {
            let highs = |tone: f64| {
                let sound = bent(kind, 200.0, 0.3, |b| b.set("tone", tone));
                let all = |from: u32, to: u32| {
                    let each = (from..to).map(|n| power_at(&sound, 200.0 * f64::from(n)));
                    each.sum::<f64>()
                };
                all(15, 40) / all(1, 5)
            };
            let all = [0.0, 0.5, 1.0].map(highs);
            assert!(all.is_sorted() && all[2] > 4.0 * all[0], "{kind} {all:?}");
        }
    }

    /// Octave Fuzz has more an octave over a note than at it, and the rest do not.
    #[test]
    fn only_the_octave_is_one_up() {
        for (kind, _) in TYPES {
            let sound = bent(kind, 300.0, 0.1, |_| ());
            let up = power_at(&sound, 600.0) > power_at(&sound, 300.0);
            assert_eq!(up, *kind == "octavefuzz", "{kind}");
        }
    }

    /// Round Fuzz is nearly clean with a quiet sound, which Big Fuzz is not.
    #[test]
    fn a_round_fuzz_cleans_up() {
        let rough = |kind: &str, loud: f64| {
            let sound = bent(kind, 300.0, loud, |_| ());
            let more = (2..20).map(|n| power_at(&sound, 300.0 * f64::from(n)));
            (more.sum::<f64>() / power_at(&sound, 300.0)).sqrt()
        };
        let all = [
            rough("roundfuzz", 0.003),
            rough("roundfuzz", 0.5),
            rough("bigfuzz", 0.003),
        ];
        assert!(all[0] < 0.1 && all[1] > 0.3 && all[2] > 0.1, "{all:?}");
    }

    /// At the same Level, they are about as loud as one another.
    #[test]
    fn they_are_about_as_loud_as_one_another() {
        for (kind, _) in TYPES {
            let loud = level(&bent(kind, 200.0, 0.3, |_| ()));
            assert!((0.15..0.35).contains(&loud), "{kind} {loud}");
        }
    }

    /// With Mix at 0 it is the sound itself, as late as what is beside it, and silence is silence.
    #[test]
    fn what_goes_round_it_is_the_sound() {
        for (kind, _) in TYPES {
            let mut bench = Bench::new("dirt");
            bench.option("type", kind);
            bench.sounds(bench.under, "input");
            assert!(peak(&bench.play(0.2)) < 1e-6, "{kind}");
        }
        let dry = bent("bigfuzz", 200.0, 0.5, |b| b.set("mix", 0.0));
        assert!((peak(&dry) - 0.5).abs() < 1e-3);
        assert!(power_at(&dry, 400.0) < 1e-9);
    }

    /// The same a few samples at a time, with both knobs on their way.
    #[test]
    fn it_is_the_same_however_it_is_cut() {
        for (kind, _) in TYPES {
            let mut bench = Bench::new("dirt");
            bench.option("type", kind);
            bench.glide("drive", 3000, 1.0, 9000);
            bench.glide("tone", 1000, 0.0, 12_000);
            let hiss = bench.add("hiss");
            bench.cable(hiss, "sound", bench.under, "input");
            assert_eq!(bench.play(0.4), bench.play_by(0.4, 37).0, "{kind}");
        }
    }
}
