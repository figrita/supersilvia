// SPDX-License-Identifier: AGPL-3.0-or-later

//! Amp: a tube amplifier, from the jack to the speaker, in four voicings.
//!
//! **Up to the tone knobs it is the circuit.** A [`Triode`] is a 12AX7 by Norman Koren's formula on the resistors it
//! stands on, and what is at its grid and its cathode goes up and down with what is played: a hard note shifts where
//! the next stage rests, so it squashes and comes back. The [`Tones`] are each amp's own capacitors and knobs, so
//! Bass, Middle and Treble reach into each other, and all three at the middle are not flat.
//!
//! **From there on it is by ear**: the two output tubes, the supply that gives way under them
//! ([`Sag`](Power::supply)), and a speaker. The speaker is a handful of filters in the shape such a cabinet measures, and
//! a cone that lets go of the highs as the lows push it out.

use super::circuit::{Net, Over, Part, RATE, Under, corner};
use super::filter::Tuned;
use super::ladder::hushed;
use super::{OUTPUT, Role, input, knob};
use crate::audio::engine::{In, Io, Unit, unit, wave};
use crate::nodes::{Category, Choices, Control, Family, NodeDef, OptionDef, OptionKind};
use std::sync::LazyLock;

const TYPES: Choices = &[
    ("american", "American"),
    ("chime", "Chime"),
    ("british", "British"),
    ("modern", "Modern"),
];

const SPEAKERS: Choices = &[
    ("off", "Off"),
    ("small", "1 × 8"),
    ("open", "1 × 12"),
    ("pair", "2 × 12"),
    ("closed", "4 × 12"),
];

const fn part(default: f32) -> Control {
    Control::num(default, 0.0, 1.0, 0.01, "")
}

const SPEAKER: &str = "speaker";

pub static DEF: NodeDef = NodeDef {
    slug: "amp",
    category: Category::Sound,
    family: Some(Family::Effects),
    icon: "🔌",
    label: "Amp",
    tooltip: "A tube amplifier and its speaker. American stays clean and breaks up late, Chime is \
              bright and gives way early, British crunches, and Modern has the most gain. Gain is how \
              hard the first tubes are pushed and Power the last ones, which Sag lets sink under a \
              hard note. Put a Dirt before it, and Speaker off where an impulse of a real one comes \
              after. Several notes come out as one sound.",
    inputs: &[
        input("input", "Sound In"),
        knob("gain", "Gain", part(0.5)),
        knob("bass", "Bass", part(0.5)),
        knob("middle", "Middle", part(0.5)),
        knob("treble", "Treble", part(0.5)),
        knob("presence", "Presence", part(0.3)),
        knob("power", "Power", part(0.4)),
        knob("sag", "Sag", part(0.4)),
        knob("level", "Level", part(0.5)),
    ],
    options: &[
        OptionDef {
            key: "type",
            label: "Type",
            default: "british",
            choices: TYPES,
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: SPEAKER,
            label: "Speaker",
            default: "closed",
            choices: SPEAKERS,
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
    ],
    outputs: &[OUTPUT],
    sound: Some(Role::Adds(|s| {
        let place = |all: Choices, key: &str| all.iter().position(|(k, _)| *k == key).unwrap_or(0);
        let speaker = place(SPEAKERS, s.option(SPEAKER));
        unit(Amp {
            input: s.input("input"),
            gain: s.input("gain"),
            tones: ["bass", "middle", "treble"].map(|key| s.input(key)),
            presence: s.input("presence"),
            power: s.input("power"),
            sag: s.input("sag"),
            level: s.input("level"),
            kind: place(TYPES, s.option("type")),
            triodes: std::array::from_fn(|i| {
                let kind = &KINDS[place(TYPES, s.option("type"))];
                kind.triodes.get(i).map(Triode::new)
            }),
            cabinet: speaker.checked_sub(1).map(|i| Cabinet::new(&SHAPES[i])),
        })
    })),
    ..NodeDef::EMPTY
};

/// How many volts a sound of 1 is.
const VOLTS: f64 = 0.5;
/// How often knobs that turn are worked out, in samples.
const EVERY: i64 = 16;

/// What a triode hangs on: the supply and the resistor from there to its plate.
const SUPPLY: f64 = 300.0;
const PLATE: f64 = 100e3;

/// How many volts at the grid, against the cathode, the table of [`PLATES`] is from, how many a place, and how many
/// places.
const LEAST: f64 = -10.0;
const FINE: f64 = 1.0 / 64.0;
const PLACES: usize = 896;

/// How many amperes go through a 12AX7 (Norman Koren, *Improved Vacuum Tube Models for SPICE Simulations*, 1996), with so many
/// volts at its plate and its grid.
fn koren(plate: f64, grid: f64) -> f64 {
    const MU: f64 = 100.0;
    const EX: f64 = 1.4;
    const KG: f64 = 1060.0;
    const KP: f64 = 600.0;
    const KVB: f64 = 300.0;
    let ln = |x: f64| wave::log2(x) * std::f64::consts::LN_2;
    let plate = plate.max(0.0);
    let by = KP * (1.0 / MU + grid / (KVB + plate * plate).sqrt());
    let e = plate / KP
        * if by > 30.0 {
            by
        } else {
            ln(1.0 + wave::exp(by))
        };
    if e <= 0.0 {
        return 0.0;
    }
    2.0 * wave::exp2(EX * wave::log2(e)) / KG
}

/// What goes through one on its resistor, a place for each volt at its grid. Its cathode is a volt or two up, next to
/// nothing beside the supply.
static PLATES: LazyLock<Vec<f64>> = LazyLock::new(|| {
    let at = |place: usize| {
        let grid = LEAST + place as f64 * FINE;
        // More goes through the less is at the plate, and the other way round: where the two meet.
        let (mut low, mut high) = (0.0, SUPPLY / PLATE);
        for _ in 0..40 {
            let middle = f64::midpoint(low, high);
            if koren(SUPPLY - 1.5 - middle * PLATE, grid) > middle {
                low = middle;
            } else {
                high = middle;
            }
        }
        f64::midpoint(low, high)
    };
    (0..PLACES).map(at).collect()
});

/// The same between two places, on a curve through four.
#[inline]
fn through(plates: &[f64], grid: f64) -> f64 {
    let at = ((grid - LEAST) / FINE).clamp(1.0, (PLACES - 3) as f64);
    let (i, t) = (at as usize, at - at.floor());
    let [a, b, c, d] = [plates[i - 1], plates[i], plates[i + 1], plates[i + 2]];
    let (one, two) = ((c - a) * 0.5, (d - b) * 0.5);
    let bend = b - c;
    b + t * (one + t * (-3.0 * bend - 2.0 * one - two + t * (2.0 * bend + one + two)))
}

/// What stands round one triode: how much of what was before it comes to it, the capacitor and the resistors that is by,
/// and the resistor and the capacitor under its cathode.
struct Around {
    share: f64,
    couples: f64,
    source: f64,
    leak: f64,
    cathode: f64,
    cathode_farads: f64,
}

struct Triode {
    share: f64,
    /// The way in as a resistor, its source with it, and what the capacitor is as one.
    into: f64,
    slow: f64,
    leak: f64,
    cathode: f64,
    fills: f64,
    /// Where it rests: its cathode's volts and what goes through it.
    rests: (f64, f64),
    /// How dull it is by what it has from plate to grid.
    dulls: f64,
}

#[derive(Clone, Copy)]
struct Tube {
    couples: f64,
    cathode: f64,
    plate: Under,
}

/// How many ohms a grid is that is over its cathode, and from how many volts.
const GRID: f64 = 2700.0;
const GRID_FROM: f64 = -0.2;

impl Triode {
    fn new(around: &Around) -> Self {
        let plates = &*PLATES;
        let (mut low, mut high) = (0.0, 10.0);
        for _ in 0..50 {
            let middle = f64::midpoint(low, high);
            if through(plates, -middle) * around.cathode > middle {
                low = middle;
            } else {
                high = middle;
            }
        }
        let slow = 1.0 / (2.0 * around.couples * RATE);
        Self {
            share: around.share,
            into: 1.0 / (around.source + slow),
            slow,
            leak: 1.0 / around.leak,
            cathode: around.cathode,
            fills: 1.0 / (around.cathode_farads * RATE),
            rests: (low, through(plates, -low)),
            dulls: corner(14_000.0),
        }
    }

    fn start(&self) -> Tube {
        Tube {
            couples: 0.0,
            cathode: self.rests.0,
            plate: Under::default(),
        }
    }

    /// Volts at the last plate to volts at this one, both from where they rest.
    #[inline]
    fn step(&self, s: &mut Tube, plates: &[f64], x: f64) -> f64 {
        let from = x * self.share - s.couples;
        let mut grid = from * self.into / (self.into + self.leak);
        let over = s.cathode + GRID_FROM;
        if grid > over {
            // It lets some in, which the capacitor keeps, and so it rests lower for a while.
            grid = (from * self.into + over / GRID) / (self.into + self.leak + 1.0 / GRID);
        }
        let flows = (from - grid) * self.into;
        s.couples = hushed(s.couples + 2.0 * self.slow * flows);
        let goes = through(plates, grid - s.cathode);
        // What the cathode's capacitor is filled by, and by how much it is less the fuller it is.
        let fills = self.fills / (1.0 + self.fills / self.cathode);
        s.cathode += (goes - s.cathode / self.cathode) * fills;
        -s.plate.step(self.dulls, (goes - self.rests.1) * PLATE)
    }
}

/// The parts round the three knobs: what feeds them, the treble's capacitor, the slope resistor, the capacitors of
/// bass and middle, and the three knobs. On some the middle's capacitor is at its knob's wiper, and on some at its end.
struct Tones {
    source: f64,
    treble_farads: f64,
    slope: f64,
    bass_farads: f64,
    middle_farads: f64,
    knobs: [f64; 3],
    at_wiper: bool,
}

impl Tones {
    fn net(&self, [bass, middle, treble]: [f64; 3]) -> Net<3> {
        let [bass_ohms, middle_ohms, treble_ohms] = self.knobs;
        // The bass knob does most of it near its end, as one made for ears does.
        let bass = (wave::exp2(bass * 6.34) - 1.0) / 80.0;
        let (over, wiper) = if self.at_wiper {
            (middle_ohms * (1.0 - middle), 8)
        } else {
            (0.0, 6)
        };
        Net::new(
            &[
                Part::Ohms(1, 2, self.source),
                Part::Farads(2, 3, self.treble_farads),
                Part::Ohms(2, 4, self.slope),
                Part::Farads(4, 5, self.bass_farads),
                Part::Farads(4, wiper, self.middle_farads),
                Part::Ohms(3, 7, treble_ohms * (1.0 - treble)),
                Part::Ohms(7, 5, treble_ohms * treble),
                Part::Ohms(5, 6, bass_ohms * bass),
                Part::Ohms(6, 8, over),
                Part::Ohms(8, 0, middle_ohms * middle),
                Part::Ohms(7, 0, 1e6),
            ],
            7,
        )
    }
}

/// An amplifier: its triodes, after which of them the gain knob and the tone knobs are, its output tubes and how loud it is.
struct Kind {
    triodes: &'static [Around],
    tones: Tones,
    toned_after: usize,
    /// How many volts the triodes give the output tubes when they are pushed.
    full: f64,
    /// How much less they do with a quiet sound, which is how cold they are set.
    cold: f64,
    /// How much of the supply goes under them, at a Sag of 1.
    sinks: f64,
    loud: f64,
}

const fn tube(share: f64, cathode: f64, cathode_farads: f64) -> Around {
    Around {
        share,
        couples: 22e-9,
        source: 68e3,
        leak: 470e3,
        cathode,
        cathode_farads,
    }
}

static KINDS: [Kind; 4] = [
    Kind {
        triodes: &[tube(1.0, 1500.0, 25e-6), tube(1.0, 1500.0, 25e-6)],
        tones: Tones {
            source: 38e3,
            treble_farads: 250e-12,
            slope: 100e3,
            bass_farads: 100e-9,
            middle_farads: 47e-9,
            knobs: [250e3, 10e3, 250e3],
            at_wiper: false,
        },
        toned_after: 1,
        full: 15.0,
        cold: 0.1,
        sinks: 0.35,
        loud: 0.5,
    },
    Kind {
        triodes: &[tube(1.0, 1500.0, 25e-6), tube(0.5, 1500.0, 25e-6)],
        tones: Tones {
            source: 1000.0,
            treble_farads: 50e-12,
            slope: 100e3,
            bass_farads: 22e-9,
            middle_farads: 22e-9,
            knobs: [1e6, 20e3, 1e6],
            at_wiper: false,
        },
        toned_after: 2,
        full: 14.0,
        cold: 0.0,
        sinks: 0.5,
        loud: 0.5,
    },
    Kind {
        triodes: &[
            tube(1.0, 2700.0, 0.68e-6),
            tube(0.7, 10e3, 0.1e-6),
            tube(0.5, 820.0, 25e-6),
        ],
        tones: Tones {
            source: 1300.0,
            treble_farads: 470e-12,
            slope: 33e3,
            bass_farads: 22e-9,
            middle_farads: 22e-9,
            knobs: [1e6, 25e3, 250e3],
            at_wiper: true,
        },
        toned_after: 3,
        full: 40.0,
        cold: 0.1,
        sinks: 0.35,
        loud: 0.35,
    },
    Kind {
        triodes: &[
            tube(1.0, 1800.0, 1e-6),
            tube(0.6, 1800.0, 1e-6),
            tube(0.4, 39e3, 0.1e-6),
            tube(0.4, 1800.0, 1e-6),
        ],
        tones: Tones {
            source: 1300.0,
            treble_farads: 500e-12,
            slope: 47e3,
            bass_farads: 22e-9,
            middle_farads: 22e-9,
            knobs: [1e6, 25e3, 250e3],
            at_wiper: true,
        },
        toned_after: 4,
        full: 37.0,
        cold: 0.05,
        sinks: 0.2,
        loud: 0.35,
    },
];

/// The two output tubes and what feeds them.
#[derive(Clone, Copy)]
struct Power {
    /// How much of its volts the supply has, 0 to 1.
    supply: f64,
    bright: Under,
    still: Under,
    pushed: Under,
}

/// How fast the supply gives way and comes back, in seconds.
const GIVES: f64 = 0.02;
const BACK: f64 = 0.15;

impl Power {
    const NEW: Self = Self {
        supply: 1.0,
        bright: Under(0.0),
        still: Under(0.0),
        pushed: Under(0.0),
    };
}

/// A shape a cabinet measures: what is under it goes (Hz, and how much it rings there), what stands out and what dips (Hz, how
/// narrow, dB), and what is over it goes, 24 dB an octave.
struct Shape {
    under: (f64, f64),
    bells: [(f64, f64, f64); 4],
    over: f64,
}

static SHAPES: [Shape; 4] = [
    Shape {
        under: (160.0, 1.3),
        bells: [
            (420.0, 0.8, 3.0),
            (900.0, 1.2, -2.0),
            (2200.0, 1.3, 5.0),
            (3900.0, 3.0, 4.0),
        ],
        over: 4600.0,
    },
    Shape {
        under: (95.0, 1.2),
        bells: [
            (210.0, 1.0, 2.0),
            (500.0, 0.8, -3.0),
            (2600.0, 1.0, 6.0),
            (4200.0, 3.0, 3.0),
        ],
        over: 5600.0,
    },
    Shape {
        under: (85.0, 1.2),
        bells: [
            (170.0, 1.2, 2.5),
            (430.0, 0.9, -3.5),
            (2400.0, 1.1, 6.0),
            (3600.0, 2.5, 4.0),
        ],
        over: 5300.0,
    },
    Shape {
        under: (80.0, 1.4),
        bells: [
            (125.0, 1.2, 3.5),
            (420.0, 0.8, -4.0),
            (2200.0, 1.2, 5.0),
            (3300.0, 2.2, 5.0),
        ],
        over: 4800.0,
    },
];

struct Cabinet {
    under: Tuned,
    bells: [(Tuned, f64); 4],
    over: [Tuned; 2],
}

type Cabineted = [[f64; 2]; 7];

impl Cabinet {
    fn new(shape: &Shape) -> Self {
        let bell = |(hertz, narrow, db): (f64, f64, f64)| {
            let half = wave::exp2(db * std::f64::consts::LOG2_10 / 40.0);
            (Tuned::new(hertz, narrow * half), half * half - 1.0)
        };
        Self {
            under: Tuned::new(shape.under.0, shape.under.1),
            bells: shape.bells.map(bell),
            over: [0.541, 1.307].map(|rings| Tuned::new(shape.over, rings)),
        }
    }

    fn step(&self, s: &mut Cabineted, x: f64) -> f64 {
        let [under, bells @ .., one, two] = s;
        let (low, band) = self.under.step(under, x);
        let mut x = x - low - band;
        for ((tuned, by), s) in self.bells.iter().zip(bells) {
            x += tuned.step(s, x).1 * by;
        }
        let x = self.over[0].step(one, x).0;
        self.over[1].step(two, x).0
    }
}

struct Amp {
    input: In,
    gain: In,
    tones: [In; 3],
    presence: In,
    power: In,
    sag: In,
    level: In,
    kind: usize,
    triodes: [Option<Triode>; 4],
    cabinet: Option<Cabinet>,
}

#[derive(Clone)]
struct State {
    /// What of [`KINDS`] it is set for, and where its three knobs are.
    set: Option<(usize, [f64; 3], Net<3>)>,
    tubes: [Tube; 4],
    held: [f64; 3],
    power: Power,
    over: Over,
    cabinet: Cabineted,
}

/// A knob whose middle is a tenth of its way, and which never shuts.
fn tapered(knob: f64) -> f64 {
    0.02 + 0.98 * (wave::exp2(knob * 6.34) - 1.0) / 80.0
}

impl Unit for Amp {
    type State = State;

    fn start(&self) -> State {
        let none = Tube {
            couples: 0.0,
            cathode: 0.0,
            plate: Under::default(),
        };
        State {
            set: None,
            tubes: std::array::from_fn(|i| self.triodes[i].as_ref().map_or(none, Triode::start)),
            held: [0.0; 3],
            power: Power::NEW,
            over: Over::new(),
            cabinet: [[0.0; 2]; 7],
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        let at = |knob: In| io.get(knob).clamp(0.0, 1.0);
        let kind = &KINDS[self.kind];
        let tones = self.tones.map(at);
        if s.set.is_some_and(|(was, ..)| was != self.kind) {
            let over = s.over.clone();
            *s = State {
                over,
                ..self.start()
            };
        }
        let turned = s.set.as_ref().is_none_or(|(_, was, _)| *was != tones);
        if s.set.is_none() || (turned && io.now() % EVERY == 0) {
            s.set = Some((self.kind, tones, kind.tones.net(tones)));
        }
        let Some((_, _, net)) = &s.set else {
            return 0.0;
        };
        let (gain, presence) = (tapered(at(self.gain)), at(self.presence));
        // From a tenth to ten times what it takes, and made up for where it is less.
        let (power, sag) = (
            0.1 * wave::exp2(at(self.power) * 6.64),
            at(self.sag) * kind.sinks,
        );
        let drive = power / kind.full;
        let made_up = (1.0 + 1.0 / (power * power)).sqrt();
        let gives = if self.cabinet.is_some() { 0.35 } else { 0.0 };
        let plates = &*PLATES;
        let (bright, still, pushed) = (*BRIGHT, *STILL, *PUSHED);
        let x = io.get(self.input) * VOLTS;
        let (tubes, held, power) = (&mut s.tubes, &mut s.held, &mut s.power);
        let y = s.over.step(x, |x| {
            let mut x = x;
            for (i, (triode, tube)) in self.triodes.iter().zip(&mut *tubes).enumerate() {
                let Some(triode) = triode else { break };
                if i == 1 {
                    x *= gain;
                }
                x = triode.step(tube, plates, x);
                if i + 1 == kind.toned_after {
                    x = net.step(held, x);
                }
            }
            let x = x + (x - power.bright.step(bright, x)) * presence * 2.5;
            let x = x * drive;
            // Two tubes that take turns: a little less where neither has all of it, and flat where the supply ends.
            let x = x * (1.0 - kind.cold / (1.0 + 30.0 * x * x));
            let bent = x / power.supply;
            let out = x / (1.0 + bent * bent).sqrt();
            let to = 1.0 - sag * out.abs();
            let long = if to < power.supply { GIVES } else { BACK };
            power.supply += (to - power.supply) / (long * RATE);
            // The transformer lets nothing through that stands still, and the cone is out of its magnet the further the
            // lows have pushed it.
            let out = out - power.still.step(still, out);
            let far = power.pushed.step(pushed, out);
            out / (1.0 + gives * far * far) * made_up
        });
        let y = match &self.cabinet {
            Some(cabinet) => cabinet.step(&mut s.cabinet, y),
            None => y,
        };
        y * kind.loud * 2.0 * at(self.level)
    }
}

/// Where Presence begins, what stands still, and what pushes a cone.
static BRIGHT: LazyLock<f64> = LazyLock::new(|| corner(2400.0));
static STILL: LazyLock<f64> = LazyLock::new(|| corner(25.0));
static PUSHED: LazyLock<f64> = LazyLock::new(|| corner(160.0));

#[cfg(test)]
mod tests {
    use super::super::circuit::tests::at;
    use super::*;
    use crate::audio::engine::SECOND;
    use crate::nodes::sound::bench::{Bench, level, peak, power_at};

    fn played(kind: &str, pitch: f64, loud: f64, set: impl Fn(&mut Bench)) -> Vec<f32> {
        let mut bench = Bench::new("amp");
        bench.option("type", kind);
        set(&mut bench);
        let tone = bench.add("tone");
        bench.set_of(tone, "pitch", pitch);
        bench.set_of(tone, "level", loud);
        bench.cable(tone, "sound", bench.under, "input");
        bench.play(1.0).split_off(24_000)
    }

    /// How much there is over a pitch beside how much there is at it.
    fn over(sound: &[f32], pitch: f64) -> f64 {
        let more = (2..20).map(|n| power_at(sound, pitch * f64::from(n)));
        (more.sum::<f64>() / power_at(sound, pitch)).sqrt()
    }

    /// A 12AX7 as it is on most schematics, 1.5 and 100 kiloohms on 300 volts: about a milliampere, 200 volts at the
    /// plate, and 50 to 60 times as much out as in.
    #[test]
    fn a_triode_stands_where_one_does() {
        let triode = Triode::new(&tube(1.0, 1500.0, 25e-6));
        let (cathode, flows) = triode.rests;
        assert!((1.2..1.6).contains(&cathode), "{cathode}");
        assert!((0.0008..0.0011).contains(&flows), "{flows}");
        let (mut s, mut most) = (triode.start(), 0.0f64);
        for i in 0..40_000 {
            let x = 0.01 * wave::sin(f64::from(i) * 1000.0 / RATE);
            let y = triode.step(&mut s, &PLATES, x);
            if i > 20_000 {
                most = most.max(y);
            }
        }
        assert!((50.0..60.0).contains(&(most * 100.0)), "{most}");
    }

    /// With all three knobs at the middle there is less of the middle than of what is at either end of it, and with
    /// Middle alone turned up there is no such dip.
    #[test]
    fn the_tone_knobs_scoop() {
        for kind in &KINDS {
            let net = kind.tones.net([0.5; 3]);
            let [low, middle, high] = [80.0, 500.0, 5000.0].map(|pitch| at(&net, pitch));
            assert!(low > middle + 2.0 && high > middle + 3.0);
            let net = kind.tones.net([0.0, 1.0, 0.0]);
            let [low, middle, high] = [100.0, 500.0, 5000.0].map(|pitch| at(&net, pitch));
            assert!((high - middle).abs() < 2.5 && low < middle + 0.5);
        }
    }

    /// As they are set at first, each is dirtier than the one before it, and a quiet sound is clean in the first.
    #[test]
    fn each_has_more_gain_than_the_last() {
        let all = [0, 1, 2, 3].map(|i| {
            let sound = played(TYPES[i].0, 200.0, 0.3, |b| b.option("speaker", "off"));
            over(&sound, 200.0)
        });
        assert!(all.is_sorted(), "{all:?}");
        assert!(all[0] < 0.06 && all[3] > 0.3, "{all:?}");
    }

    /// Sag takes the front of a hard note down after it, and a quiet note is let be.
    #[test]
    fn sag_gives_way_under_a_hard_note() {
        let falls = |loud: f64, sag: f64| {
            let mut bench = Bench::new("amp");
            for (key, to) in [("sag", sag), ("power", 0.9), ("gain", 0.6)] {
                bench.set(key, to);
            }
            let (tone, gate, hit) = (
                bench.add("tone"),
                bench.add("envelope"),
                bench.add("multiply"),
            );
            bench.set_of(tone, "pitch", 400.0);
            bench.set_of(tone, "level", loud);
            bench.set_of(gate, "attack", 0.0);
            bench.set_of(gate, "sustain", 1.0);
            bench.press_of(gate, "gate", 24_000, crate::nodes::action::Edge::Down);
            bench.cable(tone, "sound", hit, "a");
            bench.cable(gate, "sound", hit, "b");
            bench.cable(hit, "output", bench.under, "input");
            let sound = bench.play(1.0);
            level(&sound[24_120..24_360]) / level(&sound[36_000..40_800])
        };
        assert!(falls(0.5, 1.0) > falls(0.5, 0.0) + 0.15);
        assert!((falls(0.001, 1.0) / falls(0.001, 0.0) - 1.0).abs() < 0.05);
    }

    /// A high note bent hard has next to nothing under it that is not its own, and the speaker keeps back the highs.
    #[test]
    fn what_is_over_the_top_stays_there() {
        let pitch = 4100.0;
        let sound = played("modern", pitch, 0.5, |b| b.option("speaker", "off"));
        let own: f64 = (1..6).map(|n| power_at(&sound, pitch * f64::from(n))).sum();
        // What is over half the rate comes back at as much under it.
        let strays = (6..20).map(|n| {
            let hertz = (pitch * f64::from(n)).rem_euclid(SECOND);
            let hertz = hertz.min(SECOND - hertz);
            // Nobody hears what is over 19 kHz.
            if hertz < 19_000.0 {
                power_at(&sound, hertz)
            } else {
                0.0
            }
        });
        let strays = 10.0 * (strays.sum::<f64>() / own).log10();
        assert!(strays < -50.0, "{strays}");
        let open = played("modern", 200.0, 0.5, |b| b.option("speaker", "off"));
        let closed = played("modern", 200.0, 0.5, |_| ());
        let highs = |s: &[f32]| {
            (40..60)
                .map(|n| power_at(s, 200.0 * f64::from(n)))
                .sum::<f64>()
        };
        assert!(highs(&closed) < 0.01 * highs(&open));
    }

    /// Silence is silence, whatever goes in comes out within bounds, and it is the same a few samples at a time.
    #[test]
    fn it_holds_whatever_is_done_to_it() {
        for (kind, _) in TYPES {
            let mut bench = Bench::new("amp");
            bench.option("type", kind);
            bench.sounds(bench.under, "input");
            assert!(peak(&bench.play(0.3)) < 1e-6, "{kind}");

            let mut bench = Bench::new("amp");
            bench.option("type", kind);
            for key in [
                "gain", "bass", "treble", "presence", "power", "sag", "level",
            ] {
                bench.set(key, 1.0);
            }
            bench.glide("middle", 2000, 1.0, 9000);
            let hiss = bench.add("hiss");
            let loud = bench.add("multiply");
            bench.cable(hiss, "sound", loud, "a");
            bench.set_of(loud, "b", 50.0);
            bench.cable(loud, "output", bench.under, "input");
            let sound = bench.play(0.5);
            assert!(peak(&sound) < 6.0, "{kind} {}", peak(&sound));
            assert!(level(&sound[12_000..]) > 0.1, "{kind}");
            assert_eq!(sound, bench.play_by(0.5, 37).0);
        }
    }
}
