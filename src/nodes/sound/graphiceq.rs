// SPDX-License-Identifier: AGPL-3.0-or-later

//! Graphic EQ: ten faders, an octave apart, each how loud its part of a sound is.
//!
//! **The sound is where the faders are.** Each band is a bell, and a bell reaches into the bands beside it,
//! so ten of them set to what ten faders say come to something else: two neighbors at 6 dB make
//! 9 between them. Here what each bell is set to is worked out from all ten faders, so that what they come to *together*
//! is what the faders say at their own pitches (after Vesa Välimäki and Juho Liski, *Accurate Cascade Graphic
//! Equalizer*, 2017). [`Bells`] is that, and the curve on the node's face is drawn from it, not from the faders.

use super::filter::Tuned;
use super::{OUTPUT, Role, input, knob};
use crate::audio::engine::{EACH, In, Io, Told, Unit, unit, wave};
use crate::graph::NodeId;
use crate::nodes::cpu::Levels;
use crate::nodes::{
    Category, Choices, Control, CpuDef, CpuNode, Family, Group, InputDef, NodeDef, OptionDef,
    OptionKind, Region, Settings, TickContext,
};
use std::sync::LazyLock;

pub const BANDS: usize = 10;

/// Where each band is, in Hz.
pub const CENTERS: [f64; BANDS] = [
    31.25, 62.5, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16_000.0,
];

/// How far a fader goes either way, in dB.
pub const MOST: f32 = 12.0;

const fn fader(key: &'static str, label: &'static str) -> InputDef {
    knob(key, label, Control::num(0.0, -MOST, MOST, 0.1, "dB"))
}

/// The faders by their keys, and the one for all of it at the end.
pub const KEYS: [&str; BANDS + 1] = [
    "b31", "b63", "b125", "b250", "b500", "b1k", "b2k", "b4k", "b8k", "b16k", "gain",
];

/// The place of that one in [`KEYS`], and of its level in what the node says.
pub const ALL: usize = BANDS;

const ROWS: OptionDef = OptionDef::heading("bands", "Bands", false, OptionKind::Presentation);

pub static DEF: NodeDef = NodeDef {
    slug: "graphiceq",
    category: Category::Sound,
    family: Some(Family::Mixing),
    icon: "🏙",
    label: "Graphic EQ",
    tooltip: "Ten faders, each how loud its part of a sound is, from the lowest to the highest. Draw \
              across them in one stroke, and double-click one to put it back to 0. The line is what \
              the sound goes through, and behind each fader is how loud that part is now. Open \
              Bands to cable something into a fader. Several notes come out as one sound.",
    inputs: &[
        input("input", "Sound In"),
        fader(KEYS[0], "31 Hz"),
        fader(KEYS[1], "63 Hz"),
        fader(KEYS[2], "125 Hz"),
        fader(KEYS[3], "250 Hz"),
        fader(KEYS[4], "500 Hz"),
        fader(KEYS[5], "1 kHz"),
        fader(KEYS[6], "2 kHz"),
        fader(KEYS[7], "4 kHz"),
        fader(KEYS[8], "8 kHz"),
        fader(KEYS[9], "16 kHz"),
        fader(KEYS[ALL], "Output"),
    ],
    row_headings: &[ROWS.key],
    groups: &[Group {
        heading: ROWS.key,
        rows: &KEYS,
    }],
    options: &[ROWS],
    outputs: &[OUTPUT],
    regions: &[Region::GraphicEq],
    cpu: Some(CpuDef {
        create: || Box::new(Lights::default()),
        integrates: false,
        live: false,
    }),
    sound: Some(Role::Adds(|s| {
        unit(GraphicEq {
            input: s.input("input"),
            faders: KEYS.map(|key| s.input(key)),
            falls: wave::toward(0.3),
            goes: wave::toward(0.02 / f64::from(STANDS)),
        })
    })),
    ..NodeDef::EMPTY
};

/// Shapes to start from, by key and name, and what each sets the ten to.
pub const PRESETS: Choices = &[
    ("flat", "Flat"),
    ("bass", "Bass Lift"),
    ("smile", "Smile"),
    ("warm", "Warm"),
    ("voice", "Clear Voice"),
    ("bright", "Bright"),
    ("bite", "Guitar Bite"),
    ("room", "Less Mud"),
    ("night", "Night"),
    ("telephone", "Telephone"),
];
const SHAPES: [[f32; BANDS]; PRESETS.len()] = [
    [0.0; BANDS],
    [5.0, 6.0, 4.5, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [5.0, 4.5, 2.5, 0.0, -2.0, -2.5, -1.0, 2.0, 4.0, 5.0],
    [1.0, 2.5, 3.5, 3.0, 1.0, 0.0, -1.0, -2.0, -3.0, -4.0],
    [-10.0, -7.0, -3.0, -1.5, 0.0, 1.5, 3.5, 3.5, 1.5, 0.0],
    [0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 1.5, 3.0, 4.5, 6.0],
    [-9.0, -5.0, 0.0, -1.0, -2.0, 1.5, 4.5, 5.0, 0.0, -5.0],
    [0.0, 0.0, -2.0, -5.0, -3.5, 0.0, 0.5, 1.0, 1.0, 0.5],
    [-8.0, -6.0, -3.5, -1.0, 0.0, 0.0, 0.0, -1.0, -2.5, -4.0],
    [-12.0, -12.0, -12.0, -6.0, 3.0, 6.0, 5.0, -4.0, -12.0, -12.0],
];

/// All that puts a shape on a node. Output is not a part of one.
pub fn settings(place: usize) -> Settings {
    Settings {
        options: Vec::new(),
        controls: KEYS.into_iter().zip(SHAPES[place]).collect(),
    }
}

/// Which shape these are, where they are one.
pub fn shape_of(faders: &[f32; BANDS]) -> Option<usize> {
    let same = |shape: &[f32; BANDS]| shape.iter().zip(faders).all(|(a, b)| (a - b).abs() < 0.05);
    SHAPES.iter().position(same)
}

/// How narrow each bell is. They are as wide as leaves ten at one height flat within a dB or so, and the last two are
/// wider: a filter's pitches are stretched up there, and 8 and 16 kHz stand further apart than an octave.
const NARROW: [f64; BANDS] = [1.1, 1.1, 1.1, 1.1, 1.1, 1.1, 1.1, 1.1, 0.8, 0.6];
/// The most a bell is set to, in dB, when its neighbors pull against it.
const FAR: f64 = 30.0;

/// What a dB is in doublings of a loudness, over two: the root of what a bell's top is.
const ROOT: f64 = 0.083_048_202_372_184_05;
/// And what a doubling of a power is, in dB.
const TWICE: f64 = 3.010_299_956_639_812;

/// How loud a bell of `gain` dB, so `narrow`, has what is so many times as far up as its middle, in dB.
fn bell(gain: f64, narrow: f64, along: f64) -> f64 {
    let root = wave::exp2(gain * ROOT);
    let (off, wide) = ((1.0 - along * along).powi(2), along / narrow);
    let (top, foot) = ((root * wide).powi(2), (wide / root).powi(2));
    TWICE * wave::log2((off + top) / (off + foot))
}

type Square = [[f64; BANDS]; BANDS];

/// What each bell reaches of each band for each dB it is set to, turned round: what to set each to for a dB of
/// each band.
static APART: LazyLock<Square> = LazyLock::new(|| {
    let middles = CENTERS.map(Tuned::slope);
    let like = 6.0;
    let mut a: Square = std::array::from_fn(|i| {
        std::array::from_fn(|j| bell(like, NARROW[j], middles[i] / middles[j]) / like)
    });
    let mut b: Square =
        std::array::from_fn(|i| std::array::from_fn(|j| f64::from(u8::from(i == j))));
    // Each row taken from every other. A bell is most of its own band, so none of them is nothing.
    for i in 0..BANDS {
        let by = 1.0 / a[i][i];
        (a[i], b[i]) = (a[i].map(|v| v * by), b[i].map(|v| v * by));
        let (one, other) = (a[i], b[i]);
        for j in (0..BANDS).filter(|j| *j != i) {
            let much = a[j][i];
            for k in 0..BANDS {
                a[j][k] -= one[k] * much;
                b[j][k] -= other[k] * much;
            }
        }
    }
    b
});

/// What the ten bells are set to, in dB, for what they come to together to be what the faders say.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bells([f64; BANDS]);

impl Bells {
    pub fn new(faders: [f64; BANDS]) -> Self {
        let (apart, middles) = (&*APART, CENTERS.map(Tuned::slope));
        let mut bells = Self([0.0; BANDS]);
        // A bell twice as high reaches a little less than twice as far, so once is near and three times is there.
        let mut off = faders;
        for _ in 0..3 {
            for (gain, row) in bells.0.iter_mut().zip(apart) {
                let more: f64 = row.iter().zip(off).map(|(a, b)| a * b).sum();
                *gain = (*gain + more).clamp(-FAR, FAR);
            }
            off = std::array::from_fn(|i| faders[i] - bells.at_slope(middles[i], &middles));
        }
        bells
    }

    fn at_slope(&self, slope: f64, middles: &[f64; BANDS]) -> f64 {
        let each = self.0.iter().zip(NARROW).zip(middles);
        each.map(|((gain, narrow), middle)| bell(*gain, narrow, slope / middle))
            .sum()
    }

    /// How loud each of these pitches comes out, in dB.
    pub fn curve(&self, pitches: impl Iterator<Item = f64>) -> Vec<f64> {
        let middles = CENTERS.map(Tuned::slope);
        pitches
            .map(|hertz| self.at_slope(Tuned::slope(hertz), &middles))
            .collect()
    }
}

struct GraphicEq {
    input: In,
    faders: [In; BANDS + 1],
    /// How much of the way down a light goes in a sample.
    falls: f64,
    /// How much of its way a bell goes each time they are set.
    goes: f64,
}

/// How many samples the filters stand for, while a fader moves.
const STANDS: u8 = 8;

/// A bell's filter, and how much of its band is added to the sound: now, more each sample, and once it has stood.
#[derive(Clone, Copy, Default)]
struct Bell {
    tuned: Tuned,
    now: f64,
    each: f64,
    to: f64,
}

#[derive(Clone)]
struct State {
    /// Where the faders are as far as the bells know, which follow them, and how long the bells have stood.
    at: [f64; BANDS],
    stood: u8,
    bells: [Bell; BANDS],
    z: [[f64; 2]; BANDS],
    /// The loudest lately of each band, and of it all.
    lit: [f64; BANDS + 1],
}

impl Unit for GraphicEq {
    type State = State;

    fn start(&self) -> State {
        State {
            at: [f64::NAN; BANDS],
            stood: 0,
            bells: [Bell::default(); BANDS],
            z: [[0.0; 2]; BANDS],
            lit: [0.0; BANDS + 1],
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        if s.stood == 0 {
            for bell in &mut s.bells {
                (bell.now, bell.each) = (bell.to, 0.0);
            }
            let is_new = s.at[0].is_nan();
            let at: [f64; BANDS] = std::array::from_fn(|i| {
                let to = io.get(self.faders[i]).clamp(-24.0, 24.0);
                let off = to - s.at[i];
                if is_new || off.abs() < 0.01 {
                    to
                } else {
                    s.at[i] + off * self.goes
                }
            });
            if at != s.at {
                s.at = at;
                let set = Bells::new(at).0;
                for (i, bell) in s.bells.iter_mut().enumerate() {
                    let root = wave::exp2(set[i] * ROOT);
                    bell.tuned = Tuned::new(CENTERS[i], NARROW[i] * root);
                    bell.to = root * root - 1.0;
                    if is_new {
                        bell.now = bell.to;
                    }
                    bell.each = (bell.to - bell.now) / f64::from(STANDS);
                }
            }
        }
        s.stood = (s.stood + 1) % STANDS;
        let mut x = io.get(self.input);
        let mut lit = |place: usize, now: f64| {
            let was = &mut s.lit[place];
            *was = (*was - *was * self.falls).max(now.abs());
        };
        for (i, (bell, z)) in s.bells.iter_mut().zip(&mut s.z).enumerate() {
            bell.now += bell.each;
            let band = bell.tuned.step(z, x).1;
            x += band * bell.now;
            lit(i, band * (bell.now + 1.0));
        }
        let out = x * wave::exp2(io.get(self.faders[ALL]) * 2.0 * ROOT);
        lit(ALL, out);
        out
    }

    fn tells(&self, s: &State) -> Option<Told> {
        let mut each = [0.0; EACH];
        for (share, lit) in each.iter_mut().zip(s.lit) {
            // From 60 dB under full up to it.
            *share = (1.0 + wave::log2(lit.max(1e-9)) * 2.0 * TWICE / 60.0).clamp(0.0, 1.0) as f32;
        }
        Some(Told {
            each: Some(each),
            ..Told::default()
        })
    }
}

/// The half that knows how loud each band is.
#[derive(Default)]
struct Lights(Option<Told>);

impl CpuNode for Lights {
    fn reset(&mut self) {
        self.0 = None;
    }

    fn reset_in_place(&self) -> bool {
        true
    }

    fn tick(&mut self, _: NodeId, ctx: &mut TickContext<'_>) {
        self.0 = ctx.told();
    }

    fn levels(&self) -> Option<Levels> {
        self.0?.each
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::sound::bench::{Bench, level, peak};

    /// How loud a sine at `pitch` comes out, in dB.
    fn through(pitch: f64, faders: &[f32; BANDS]) -> f64 {
        let mut bench = Bench::new("graphiceq");
        for (key, to) in KEYS.iter().zip(faders) {
            bench.set(key, f64::from(*to));
        }
        let tone = bench.add("tone");
        bench.set_of(tone, "pitch", pitch);
        bench.set_of(tone, "level", 0.1);
        bench.cable(tone, "sound", bench.under, "input");
        let sound = bench.play(1.5);
        20.0 * (level(&sound[24_000..]) / (0.1 / 2f64.sqrt())).log10()
    }

    /// What goes in at a band's pitch comes out as loud as its fader says, whatever the others say, and what is
    /// between is where the curve on the face has it.
    #[test]
    fn the_sound_is_where_the_faders_are() {
        for shape in SHAPES {
            let bells = Bells::new(shape.map(f64::from));
            for (i, center) in CENTERS.into_iter().enumerate() {
                let got = through(center, &shape);
                let want = f64::from(shape[i]);
                assert!((got - want).abs() < 0.5, "{shape:?} {center}: {got}");
            }
            for pitch in [44.0, 700.0, 2900.0, 11_000.0] {
                let (got, drawn) = (through(pitch, &shape), bells.curve([pitch].into_iter())[0]);
                assert!(
                    (got - drawn).abs() < 0.1,
                    "{shape:?} {pitch}: {got} {drawn}"
                );
            }
        }
    }

    /// All ten at one height is flat between them, and one fader alone leaves the others where they were.
    #[test]
    fn neighbors_do_not_add_up() {
        let pitches = || (0..90).map(|i| 31.25 * 2f64.powf(f64::from(i) / 10.0));
        for all in [-12.0, 6.0, 12.0] {
            let curve = Bells::new([all; BANDS]).curve(pitches());
            let off = curve.iter().map(|v| (v - all).abs()).fold(0.0, f64::max);
            assert!(off < 1.25, "{all}: {off}");
        }
        for up in [-12.0, 12.0] {
            let mut faders = [0.0; BANDS];
            faders[5] = up;
            let curve = Bells::new(faders).curve(CENTERS.into_iter());
            for (got, want) in curve.iter().zip(faders) {
                assert!((got - want).abs() < 0.3, "{curve:?}");
            }
        }
    }

    /// With every fader at 0 it is the sound, to the bit.
    #[test]
    fn flat_is_the_sound_itself() {
        let saw_of = |bench: &mut Bench, node| {
            bench.option_of(node, "waveform", "saw");
            bench.set_of(node, "level", 0.3);
        };
        let mut plain = Bench::new("tone");
        let under = plain.under;
        saw_of(&mut plain, under);
        let mut bench = Bench::new("graphiceq");
        let saw = bench.add("tone");
        saw_of(&mut bench, saw);
        bench.cable(saw, "sound", bench.under, "input");
        assert_eq!(bench.play(0.5), plain.play(0.5));
    }

    /// Every fader thrown from end to end over and over: no click in it, and nothing runs away.
    #[test]
    fn faders_move_without_a_click() {
        let mut bench = Bench::new("graphiceq");
        for (i, key) in KEYS[..BANDS].iter().enumerate() {
            for t in 0..40 {
                let up = (t + i as i64) % 2 == 0;
                bench.turn(key, t * 4800, if up { 12.0 } else { -12.0 });
            }
        }
        let tone = bench.add("tone");
        bench.set_of(tone, "pitch", 100.0);
        bench.set_of(tone, "level", 0.1);
        bench.cable(tone, "sound", bench.under, "input");
        let sound = bench.play(4.0);
        assert!(peak(&sound) < 0.6, "{}", peak(&sound));
        // The steepest of a sine of 12 dB more at 100 Hz, and what the move itself adds over 2 ms.
        let steps = sound.windows(2).map(|w| (w[1] - w[0]).abs());
        let step = steps.fold(0.0, f32::max);
        assert!(step < 0.02, "{step}");
    }

    #[test]
    fn a_shape_is_known_again() {
        for (i, (key, _)) in PRESETS.iter().enumerate() {
            let set = settings(i).controls;
            let faders: [f32; BANDS] = std::array::from_fn(|i| set[i].1);
            assert_eq!(shape_of(&faders), Some(i), "{key}");
        }
        assert_eq!(shape_of(&[1.0; BANDS]), None);
    }
}
