// SPDX-License-Identifier: AGPL-3.0-or-later

//! Slicer: a sound let through in a pattern of steps, in time, and the pattern itself as an envelope.
//!
//! **It is worked out from where it is and remembers nothing of the pattern.** [`Shape::at`] says how
//! far open it is at a place in steps, and the face draws that same function. So it is right wherever
//! the clock is put, runs backwards on a clock that does, and is the same in a render. All that a
//! sample keeps is the moment of smoothing that stops an edge from clicking.
//!
//! **The place comes from the node's tick** ([`PLACE`], [`NodeDef::tells`]): it reads Time by a
//! [`Clock`], as the sequencers do, and the sound goes in a line from one tick's to the next. So
//! an edge is on its own sample and not on a frame's.
//!
//! **Length, Attack and Release are parts of a step, not seconds**, so the shape is the same at any tempo.
//! A fade in is a part of the time a step is open, and Release of what is left after it, so the two always fit.
//! A step that is tied goes on from the one before it: the two are one, at two heights.
//!
//! **A step has a pitch and a filter of its own too**, so a chord that is held is a line of them. The pitch is the
//! [`pitchshifter`](super::pitchshifter)'s, and a step at 0 in both is the sound itself.
//!
//! **Where a slice is between Left and Right is worked out from where the pattern is as well** ([`Motion::spot`]).

use super::analogkit::place;
use super::filter::Tuned;
use super::hiss::Dice;
use super::line::Line;
use super::pitchshifter::Shifter;
use super::{OUTPUT, Role, input, knob};
use crate::audio::engine::{In, Io, Unit, unit, wave};
use crate::graph::{Node, NodeId};
use crate::nodes::sequencer::{Clock, Went};
use crate::nodes::{
    Category, Choices, Control, CpuDef, CpuNode, Family, InputDef, NodeDef, OptionDef, OptionKind,
    OutputDef, Region, Settings, TickContext, Timing, timing,
};

/// The most steps there are.
pub const STEPS: usize = 16;

/// How high each step is, and whether it goes on from the one before, by their keys.
pub const LEVELS: [&str; STEPS] = [
    "step1", "step2", "step3", "step4", "step5", "step6", "step7", "step8", "step9", "step10",
    "step11", "step12", "step13", "step14", "step15", "step16",
];
pub const TIES: [&str; STEPS] = [
    "tie1", "tie2", "tie3", "tie4", "tie5", "tie6", "tie7", "tie8", "tie9", "tie10", "tie11",
    "tie12", "tie13", "tie14", "tie15", "tie16",
];
/// How many semitones up each is, and how it is filtered: under 0 what is high goes, over 0 what is low.
pub const PITCHES: [&str; STEPS] = [
    "pitch1", "pitch2", "pitch3", "pitch4", "pitch5", "pitch6", "pitch7", "pitch8", "pitch9",
    "pitch10", "pitch11", "pitch12", "pitch13", "pitch14", "pitch15", "pitch16",
];
pub const FILTERS: [&str; STEPS] = [
    "filter1", "filter2", "filter3", "filter4", "filter5", "filter6", "filter7", "filter8",
    "filter9", "filter10", "filter11", "filter12", "filter13", "filter14", "filter15", "filter16",
];
/// How many of them there are before it begins again.
pub const LONG: &str = "steps";

/// The numbers that are drawn on the face, in the order of [`NodeDef::hidden`]. A new one is the first of
/// [`PRESETS`].
const OWN: &[InputDef] = &[
    knob("step1", "Step 1", part(1.0)),
    knob("step2", "Step 2", part(0.0)),
    knob("step3", "Step 3", part(0.67)),
    knob("step4", "Step 4", part(1.0)),
    knob("step5", "Step 5", part(0.0)),
    knob("step6", "Step 6", part(0.67)),
    knob("step7", "Step 7", part(1.0)),
    knob("step8", "Step 8", part(0.0)),
    knob("step9", "Step 9", part(0.67)),
    knob("step10", "Step 10", part(1.0)),
    knob("step11", "Step 11", part(0.0)),
    knob("step12", "Step 12", part(0.67)),
    knob("step13", "Step 13", part(1.0)),
    knob("step14", "Step 14", part(0.0)),
    knob("step15", "Step 15", part(1.0)),
    knob("step16", "Step 16", part(0.0)),
    knob("tie1", "Tie 1", Control::num(0.0, 0.0, 1.0, 1.0, "")),
    knob("tie2", "Tie 2", Control::num(0.0, 0.0, 1.0, 1.0, "")),
    knob("tie3", "Tie 3", Control::num(0.0, 0.0, 1.0, 1.0, "")),
    knob("tie4", "Tie 4", Control::num(0.0, 0.0, 1.0, 1.0, "")),
    knob("tie5", "Tie 5", Control::num(0.0, 0.0, 1.0, 1.0, "")),
    knob("tie6", "Tie 6", Control::num(0.0, 0.0, 1.0, 1.0, "")),
    knob("tie7", "Tie 7", Control::num(0.0, 0.0, 1.0, 1.0, "")),
    knob("tie8", "Tie 8", Control::num(0.0, 0.0, 1.0, 1.0, "")),
    knob("tie9", "Tie 9", Control::num(0.0, 0.0, 1.0, 1.0, "")),
    knob("tie10", "Tie 10", Control::num(0.0, 0.0, 1.0, 1.0, "")),
    knob("tie11", "Tie 11", Control::num(0.0, 0.0, 1.0, 1.0, "")),
    knob("tie12", "Tie 12", Control::num(0.0, 0.0, 1.0, 1.0, "")),
    knob("tie13", "Tie 13", Control::num(0.0, 0.0, 1.0, 1.0, "")),
    knob("tie14", "Tie 14", Control::num(0.0, 0.0, 1.0, 1.0, "")),
    knob("tie15", "Tie 15", Control::num(0.0, 0.0, 1.0, 1.0, "")),
    knob("tie16", "Tie 16", Control::num(0.0, 0.0, 1.0, 1.0, "")),
    knob("pitch1", "Pitch 1", PITCH),
    knob("pitch2", "Pitch 2", PITCH),
    knob("pitch3", "Pitch 3", PITCH),
    knob("pitch4", "Pitch 4", PITCH),
    knob("pitch5", "Pitch 5", PITCH),
    knob("pitch6", "Pitch 6", PITCH),
    knob("pitch7", "Pitch 7", PITCH),
    knob("pitch8", "Pitch 8", PITCH),
    knob("pitch9", "Pitch 9", PITCH),
    knob("pitch10", "Pitch 10", PITCH),
    knob("pitch11", "Pitch 11", PITCH),
    knob("pitch12", "Pitch 12", PITCH),
    knob("pitch13", "Pitch 13", PITCH),
    knob("pitch14", "Pitch 14", PITCH),
    knob("pitch15", "Pitch 15", PITCH),
    knob("pitch16", "Pitch 16", PITCH),
    knob("filter1", "Filter 1", FILTER),
    knob("filter2", "Filter 2", FILTER),
    knob("filter3", "Filter 3", FILTER),
    knob("filter4", "Filter 4", FILTER),
    knob("filter5", "Filter 5", FILTER),
    knob("filter6", "Filter 6", FILTER),
    knob("filter7", "Filter 7", FILTER),
    knob("filter8", "Filter 8", FILTER),
    knob("filter9", "Filter 9", FILTER),
    knob("filter10", "Filter 10", FILTER),
    knob("filter11", "Filter 11", FILTER),
    knob("filter12", "Filter 12", FILTER),
    knob("filter13", "Filter 13", FILTER),
    knob("filter14", "Filter 14", FILTER),
    knob("filter15", "Filter 15", FILTER),
    knob("filter16", "Filter 16", FILTER),
    knob(
        LONG,
        "Steps",
        Control::num(STEPS as f32, 1.0, STEPS as f32, 1.0, ""),
    ),
];

/// The most semitones a step is up or down.
pub const OCTAVE: f32 = 12.0;
const PITCH: Control = Control::num(0.0, -OCTAVE, OCTAVE, 1.0, "st");
const FILTER: Control = Control::num(0.0, -1.0, 1.0, 0.01, "");

const fn part(default: f32) -> Control {
    Control::num(default, 0.0, 1.0, 0.01, "")
}

pub const LENGTH: &str = "length";
pub const ATTACK: &str = "attack";
pub const RELEASE: &str = "release";
pub const SWING: &str = "swing";
/// Where between two steps the one between them is, in hundredths.
const STRAIGHT: f32 = 50.0;

/// How long a step is, and how many of each are in a bar.
pub const SIZE: &str = "size";
const SIZES: Choices = &[
    ("4", "1/4"),
    ("8", "1/8"),
    ("8t", "1/8 T"),
    ("16", "1/16"),
    ("16t", "1/16 T"),
    ("32", "1/32"),
];

/// How many steps are in a bar, by what Step Size is set to.
pub fn in_a_bar(size: &str) -> u32 {
    match size {
        "4" => 4,
        "8" => 8,
        "8t" => 12,
        "16t" => 24,
        "32" => 32,
        _ => 16,
    }
}

/// Which way the slices go between Left and Right.
pub const MOTION: &str = "motion";
const MOTIONS: Choices = &[
    ("still", "Still"),
    ("pingpong", "Ping-Pong"),
    ("random", "Random"),
    ("sweep", "Sweep"),
    ("cross", "Cross"),
    ("around", "Around"),
];

/// What the tick says to the sound: where the node is, in bars.
const PLACE: &str = "place";

const ENVELOPE: &str = "envelope";

const TIMING: Timing = Timing::repeating(0.5, bars);

pub static DEF: NodeDef = NodeDef {
    slug: "slicer",
    category: Category::Sound,
    family: Some(Family::Effects),
    icon: "🍞",
    label: "Slicer",
    tooltip: "Chops a sound into a rhythm. Draw across the steps in one stroke: how loud each is, \
              under that how many semitones up or down, and under that its filter. So one held chord \
              becomes a melody. Click under a step to tie it to the one before. Attack under 0 fades \
              each slice in, and over 0 makes it punch. Motion moves the slices between Left and \
              Right. Envelope is the rhythm by itself, to move anything else. Speed 1 is 120 beats a \
              minute, or cable a Master Gear a bar long into Time.",
    inputs: timing::inputs![
        TIMING;
        input("input", "Sound In"),
        knob("mix", "Mix", part(1.0)),
        knob(LENGTH, "Length", part(0.6)),
        knob(ATTACK, "Attack", Control::num(0.0, -1.0, 1.0, 0.01, "")),
        knob(RELEASE, "Release", part(0.3)),
        knob(SWING, "Swing", Control::num(STRAIGHT, STRAIGHT, 75.0, 1.0, "%")),
    ],
    hidden: OWN,
    timing: Some(TIMING),
    options: timing::options![
        OptionDef {
            key: SIZE,
            label: "Step Size",
            default: "16",
            choices: SIZES,
            kind: OptionKind::Runtime,
            in_region: true,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: MOTION,
            label: "Motion",
            default: "still",
            choices: MOTIONS,
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        }
    ],
    row_headings: timing::ROW_HEADINGS,
    outputs: &[
        OUTPUT,
        OutputDef {
            key: "left",
            label: "Left",
            ..OUTPUT
        },
        OutputDef {
            key: "right",
            label: "Right",
            ..OUTPUT
        },
        OutputDef {
            key: ENVELOPE,
            label: "Envelope",
            ..OUTPUT
        },
    ],
    regions: &[Region::Slicer],
    cpu: Some(CpuDef {
        create: || Box::new(Walk::default()),
        integrates: false,
        live: false,
    }),
    tells: Some(PLACE),
    sound: Some(Role::Adds(|s| {
        unit(Slicer {
            input: s.input("input"),
            mix: s.input("mix"),
            length: s.input(LENGTH),
            attack: s.input(ATTACK),
            release: s.input(RELEASE),
            swing: s.input(SWING),
            levels: std::array::from_fn(|i| s.hidden(i)),
            ties: std::array::from_fn(|i| s.hidden(STEPS + i)),
            pitches: std::array::from_fn(|i| s.hidden(2 * STEPS + i)),
            filters: std::array::from_fn(|i| s.hidden(3 * STEPS + i)),
            long: s.hidden(4 * STEPS),
            place: s.told(),
            in_a_bar: f64::from(in_a_bar(s.option(SIZE))),
            gives: match s.output() {
                ENVELOPE => Gives::Envelope,
                "left" => Gives::Side(-1.0),
                "right" => Gives::Side(1.0),
                _ => Gives::Sound,
            },
            motion: Motion::of(s.option(MOTION)),
            seed: u64::from(s.id().0),
            tints: wave::toward(0.002),
            moves: wave::toward(0.003),
            dulls: wave::toward(1.0 / (std::f64::consts::TAU * DULL)),
            quick: wave::toward(0.001),
        })
    })),
    ..NodeDef::EMPTY
};

/// How every step is shaped, and how many there are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub long: usize,
    pub length: f64,
    /// Under 0 how much of it is a fade in, and over 0 how hard it strikes.
    pub attack: f64,
    pub release: f64,
    /// Where the second of two steps is, as a part of both.
    pub swing: f64,
}

/// How much louder than the step an Attack of 1 strikes, and how much quieter the rest of it is then.
const STRIKES: f64 = 0.5;
const SINKS: f64 = 0.4;
/// The loudest a step gets, 1 being the sound as it came.
pub const LOUDEST: f64 = 1.0 + STRIKES;
/// How long a strike is, as a part of a step.
const STRIKE: f64 = 0.3;

impl Shape {
    fn long(&self) -> i64 {
        self.long.clamp(1, STEPS) as i64
    }

    /// Which step is on `at` so many steps, counted from the start of the show.
    #[inline]
    fn step(&self, at: f64) -> i64 {
        let even = 2 * (at / 2.0).floor() as i64;
        even + i64::from(at >= place(even + 1, self.swing))
    }

    /// How far open it is `at` so many steps, where step `i` is `level(i)` high, 0 to 1, and goes on from
    /// the one before it if `is_tied(i)`. It is 1 at the most, or [`LOUDEST`] where it strikes.
    #[inline]
    pub fn at(
        &self,
        at: f64,
        level: impl Fn(usize) -> f64,
        is_tied: impl Fn(usize) -> bool,
    ) -> f64 {
        let long = self.long();
        let of = |step: i64| step.rem_euclid(long) as usize;
        let step = self.step(at);
        let high = level(of(step)).clamp(0.0, 1.0);
        if high <= 0.0 {
            return 0.0;
        }
        let strikes = self.attack.clamp(0.0, 1.0);
        let (mut head, mut tail) = (step, step);
        while is_tied(of(head)) {
            head -= 1;
            if step - head >= long {
                // Every one is tied, so it never begins and never ends.
                return high * (1.0 - SINKS * strikes);
            }
        }
        while is_tied(of(tail + 1)) {
            tail += 1;
        }
        let edge = |step: i64| place(step, self.swing);
        let (from, last, end) = (edge(head), edge(tail), edge(tail + 1));
        let open = (last - from) + (end - last) * self.length.clamp(0.0, 1.0);
        let along = at - from;
        // Hard at first, and then under what the step is, so that what is struck stands out.
        let struck = (1.0 - along / (STRIKE * (edge(head + 1) - from))).max(0.0);
        let high = high * (1.0 + strikes * ((STRIKES + SINKS) * struck * struck - SINKS));
        if along < open {
            let rises = open * (-self.attack).clamp(0.0, 1.0);
            return if along < rises {
                high * along / rises
            } else {
                high
            };
        }
        let falls = (end - from - open) * self.release.clamp(0.0, 1.0);
        let left = 1.0 - (along - open) / falls.max(f64::MIN_POSITIVE);
        // Quick at first, as what rings does.
        high * left.max(0.0).powi(2)
    }
}

/// How many slices begin in the steps up to each of these, in the first `long`: one that is heard, and
/// does not go on from another that is.
fn counted(
    long: usize,
    level: impl Fn(usize) -> f64,
    is_tied: impl Fn(usize) -> bool,
) -> [i64; STEPS] {
    let mut count = 0;
    std::array::from_fn(|i| {
        let goes_on = || is_tied(i) && level((i + long - 1) % long) > 0.0;
        if i < long && level(i) > 0.0 && !goes_on() {
            count += 1;
        }
        count
    })
}

/// Which way the slices go.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Motion {
    Still,
    PingPong,
    Random,
    Sweep,
    Cross,
    Around,
}

impl Motion {
    fn of(key: &str) -> Self {
        match key {
            "pingpong" => Self::PingPong,
            "random" => Self::Random,
            "sweep" => Self::Sweep,
            "cross" => Self::Cross,
            "around" => Self::Around,
            _ => Self::Still,
        }
    }

    /// Whether it goes round by itself, and not from slice to slice.
    fn turns(self) -> bool {
        matches!(self, Self::Sweep | Self::Cross | Self::Around)
    }

    /// Where slice `slice` of the show is, of `many` in a pattern, and where one that `turns` has got to: from
    /// left to right, -1 to 1, and from behind to in front.
    fn spot(self, slice: i64, many: i64, turn: f64, seed: u64) -> [f64; 2] {
        match self {
            Self::Still => [0.0, 1.0],
            Self::PingPong => [if slice.rem_euclid(2) == 0 { -1.0 } else { 1.0 }, 1.0],
            Self::Random => {
                // The same slice of the pattern is in the same place every time round.
                let slice = slice.rem_euclid(many.max(1)) as u64;
                let mut dice = Dice::new(seed.wrapping_mul(977).wrapping_add(slice));
                dice.roll();
                [(dice.roll() * 1.5).round().clamp(-1.0, 1.0), 1.0]
            }
            Self::Sweep => [wave::sin(turn), 1.0],
            Self::Cross => [wave::sin(turn), wave::sin(2.0 * turn)],
            Self::Around => [wave::sin(turn), wave::cos(turn)],
        }
    }
}

/// How many steps one that turns takes to come round: whole patterns, and sixteen steps or more.
fn round(long: usize) -> usize {
    long * STEPS.div_ceil(long)
}

/// What one of its outputs is.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Gives {
    Sound,
    Envelope,
    /// The ear at the left, -1, or at the right, 1.
    Side(f64),
}

struct Slicer {
    input: In,
    mix: In,
    length: In,
    attack: In,
    release: In,
    swing: In,
    levels: [In; STEPS],
    ties: [In; STEPS],
    pitches: [In; STEPS],
    filters: [In; STEPS],
    long: In,
    place: In,
    in_a_bar: f64,
    gives: Gives,
    motion: Motion,
    seed: u64,
    tints: f64,
    moves: f64,
    dulls: f64,
    quick: f64,
}

/// So little is none. One that goes on halving is slow to work out.
const OVER: f64 = 1e-6;

/// How many octaves a filter at either end is from open, and how much it rings.
const REACH: f64 = 7.0;
const RINGS: f64 = 1.8;
/// How often a filter that moves is worked out, in samples.
const EVERY: i64 = 16;

/// One of a step's two filters: what takes what is high, or what takes what is low.
#[derive(Clone, Default)]
struct Tint {
    /// How far it is closed, and how much of it is heard. Each goes to where it should be by itself, so that one
    /// that comes in over the other does not click.
    at: f64,
    on: f64,
    was: Option<f64>,
    tuned: Tuned,
    z: [f64; 2],
}

impl Tint {
    /// A sample `x` through it, closed by `to`, 0 to 1. At 0 it is not there.
    fn step(&mut self, takes_low: bool, to: f64, quick: f64, now: i64, x: f64) -> f64 {
        let is_on = to > 0.0;
        self.at += (to - self.at) * quick;
        self.on += (f64::from(u8::from(is_on)) - self.on) * quick;
        if !is_on && self.on < OVER {
            // As one that has been open all along would be, so that it comes in with no thump.
            *self = Self {
                z: [0.0, x],
                ..Self::default()
            };
            return x;
        }
        if self.was.is_none() || (now % EVERY == 0 && self.was != Some(self.at)) {
            let (open, way) = if takes_low {
                (30.0, REACH)
            } else {
                (18_000.0, -REACH)
            };
            self.tuned = Tuned::new(open * wave::exp2(self.at * way), RINGS);
            self.was = Some(self.at);
        }
        let (low, band) = self.tuned.step(&mut self.z, x);
        let through = if takes_low { x - low - band } else { low };
        x + (through - x) * self.on
    }
}

/// How much quieter and duller one behind is, in Hz.
const BEHIND: f64 = 0.35;
const DULL: f64 = 2000.0;
/// How much later the far ear hears what is all the way to one side, in samples, halved.
const LATER: f64 = 13.0;

/// Where a slice is heard.
#[derive(Clone)]
struct Ear {
    spot: Option<[f64; 2]>,
    dull: f64,
    line: Line,
}

#[derive(Clone)]
struct State {
    /// How far open it is, twice over, each going to the one before it. `None` before the first sample.
    open: Option<[f64; 2]>,
    shifter: Shifter,
    highs: Tint,
    lows: Tint,
    ear: Ear,
}

impl Slicer {
    /// What one ear hears of `x`.
    fn heard(&self, ear: &mut Ear, side: f64, to: [f64; 2], x: f64) -> f64 {
        let spot = ear.spot.get_or_insert(to);
        for (is, to) in spot.iter_mut().zip(to) {
            *is += (to - *is) * self.moves;
        }
        let [across, front] = *spot;
        let mut x = x;
        if matches!(self.motion, Motion::Cross | Motion::Around) {
            ear.line.write(x);
            x = ear
                .line
                .read_smooth(2.0 + LATER * (1.0 - side * across).max(0.0));
            ear.dull += (x - ear.dull) * self.dulls;
            if ear.dull.abs() < 1e-18 {
                ear.dull = 0.0;
            }
            let behind = 0.5 - 0.5 * front;
            x = (ear.dull + (x - ear.dull) * (1.0 - 0.85 * behind)) * (1.0 - BEHIND * behind);
        }
        // As loud in all from anywhere, and in the middle as it came.
        x * (1.0 + side * across).max(0.0).sqrt()
    }

    /// Where the slice that is on at step `step` is.
    fn spot(&self, io: &Io<'_>, shape: &Shape, at: f64) -> [f64; 2] {
        let long = shape.long();
        let step = shape.step(at);
        let (slice, many) = if self.motion.turns() {
            (0, 1)
        } else {
            let level = |i: usize| io.get(self.levels[i]);
            let slices = counted(long as usize, level, |i| io.get(self.ties[i]) > 0.5);
            let many = slices[long as usize - 1];
            let before = slices[step.rem_euclid(long) as usize] - 1;
            (step.div_euclid(long) * many + before, many)
        };
        let turn = at / round(long as usize) as f64;
        self.motion
            .spot(slice, many, turn - turn.floor(), self.seed)
    }
}

impl Unit for Slicer {
    type State = State;

    fn start(&self) -> State {
        State {
            open: None,
            shifter: Shifter::new(),
            highs: Tint::default(),
            lows: Tint::default(),
            ear: Ear {
                spot: None,
                dull: 0.0,
                line: Line::new(64),
            },
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        let shape = Shape {
            long: io.get(self.long).round() as usize,
            length: io.get(self.length),
            attack: io.get(self.attack),
            release: io.get(self.release),
            swing: swung(io.get(self.swing)),
        };
        let at = io.get(self.place) * self.in_a_bar;
        let to = shape.at(
            at,
            |i| io.get(self.levels[i]),
            |i| io.get(self.ties[i]) > 0.5,
        );
        let open = s.open.get_or_insert([to; 2]);
        open[0] += (to - open[0]) * self.quick;
        open[1] += (open[0] - open[1]) * self.quick;
        if to == 0.0 && open[1] < OVER {
            *open = [0.0; 2];
        }
        let open = open[1];
        if self.gives == Gives::Envelope {
            return open;
        }
        let step = shape.step(at).rem_euclid(shape.long()) as usize;
        let dry = io.get(self.input);
        let wet = s.shifter.step(io.get(self.pitches[step]), dry);
        let tint = io.get(self.filters[step]).clamp(-1.0, 1.0);
        let (quick, now) = (self.tints, io.now());
        let wet = s.highs.step(false, (-tint).max(0.0), quick, now, wet);
        let wet = s.lows.step(true, tint.max(0.0), quick, now, wet);
        let mix = io.get(self.mix).clamp(0.0, 1.0);
        let sound = dry * (1.0 - mix) + wet * open * mix;
        match self.gives {
            Gives::Side(side) if self.motion != Motion::Still => {
                let to = self.spot(io, &shape, at);
                self.heard(&mut s.ear, side, to, sound)
            }
            _ => sound,
        }
    }
}

/// Swing as a part of two steps.
pub fn swung(percent: f64) -> f64 {
    percent.clamp(50.0, 75.0) / 100.0
}

/// How many steps a node has.
pub fn long(node: &Node) -> usize {
    (node.number(LONG).round() as usize).clamp(1, STEPS)
}

/// How many bars it comes back in: the least shift that leaves every step as it is, an even one where every
/// second step is late, and one that leaves the slices where they are between Left and Right.
#[expect(clippy::unnecessary_wraps, reason = "Timing::repeating asks for one")]
fn bars(node: &Node) -> Option<f64> {
    let long = long(node);
    let level = |i: usize| f64::from(node.number(LEVELS[i % long]));
    let is_tied = |i: usize| node.number(TIES[i % long]) > 0.5;
    let step = |i: usize| {
        let own = [LEVELS, PITCHES, FILTERS].map(|keys| node.number(keys[i % long]).to_bits());
        // What is silent is silent, tied or not, but a tie to it is another step's length.
        (own, is_tied(i))
    };
    let is_back =
        |by: &usize| long.is_multiple_of(*by) && (0..long).all(|i| step(i) == step(i + by));
    let least = (1..=long).find(is_back).unwrap_or(long);
    let motion = Motion::of(node.option(MOTION));
    let least = match motion {
        Motion::Random => long,
        _ if motion.turns() => round(long),
        _ => least,
    };
    let is_straight = timing::known(node, SWING) == Some(STRAIGHT);
    let least = if is_straight || least.is_multiple_of(2) {
        least
    } else {
        2 * least
    };
    // An odd number of slices is on the other side the next time round.
    let begins = |i: &usize| level(*i) > 0.0 && !(is_tied(*i) && level(i + long - 1) > 0.0);
    let is_odd = motion == Motion::PingPong && (0..least).filter(begins).count() % 2 == 1;
    let least = if is_odd { 2 * least } else { least };
    Some(least as f64 / f64::from(in_a_bar(node.option(SIZE))))
}

/// The half that knows where it is.
#[derive(Default)]
struct Walk {
    clock: Clock,
    at: Option<f64>,
}

impl CpuNode for Walk {
    fn reset(&mut self) {
        *self = Self::default();
    }

    /// Where it is in the pattern, in steps.
    fn playhead(&self) -> Option<f32> {
        self.at.map(|at| at as f32)
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let went = self.clock.read(id, ctx, 1.0);
        let bars = match went {
            Went::First(at) | Went::Jumped(at) => {
                ctx.jump(id, PLACE);
                at
            }
            Went::Stood(at) | Went::Moved(_, at) => at,
        };
        ctx.publish(id, PLACE, bars);
        self.at = ctx.node(id).map(|node| {
            let steps = bars * f64::from(in_a_bar(node.option(SIZE)));
            steps.rem_euclid(long(node) as f64)
        });
    }
}

/// A pattern to start from: a digit a step, 9 as high as it goes and 0 silent, `-` tied to the one before.
struct Preset {
    steps: &'static str,
    size: &'static str,
    /// Length, Attack and Release.
    shape: [f32; 3],
    /// Semitones, and the filter in tenths, a step each and over again where there are fewer.
    pitch: &'static [i8],
    filter: &'static [i8],
}

macro_rules! presets {
    ($($key:literal $name:literal: $size:literal $steps:literal, $shape:expr, $pitch:expr, $filter:expr;)*) => {
        /// Their names, in the order the list has them.
        pub const PRESETS: Choices = &[$(($key, $name)),*];
        const PATTERNS: &[Preset] = &[$(Preset {
            steps: $steps,
            size: $size,
            shape: $shape,
            pitch: &$pitch,
            filter: &$filter,
        }),*];
    };
}

// Pitches that are in tune over a chord of any kind: its octaves, fifths and fourths.
presets! {
    "trance" "Trance Gate": "16" "9069069069069090", [0.6, 0.0, 0.3], [0], [0];
    "pump" "Pump": "4" "9", [1.0, -0.75, 0.0], [0], [0];
    "offbeat" "Offbeat": "8" "09", [0.7, 0.0, 0.4], [0], [0];
    "tresillo" "Tresillo": "8" "9--9--9-", [0.6, 0.0, 0.6], [0], [0];
    "gallop" "Gallop": "16" "9066", [0.5, 0.0, 0.4], [0], [0];
    "chops" "Hard Chops": "16" "9990999099909990", [0.3, 1.0, 0.1], [0], [0];
    "stutter" "Stutter": "32" "9---9---90909090", [0.7, 0.4, 0.2], [0], [0];
    "triplet" "Triplets": "8t" "955", [0.4, 0.3, 0.6], [0], [0];
    "open" "All Open": "16" "9999999999999999", [1.0, 0.0, 0.0], [0], [0];
    "tremolo" "Tremolo": "8" "9", [0.5, -1.0, 1.0], [0], [0];
    "flutter" "Flutter": "32" "9", [0.5, -1.0, 1.0], [0], [0];
    "swell" "Swells": "8" "9---9-9-", [1.0, -1.0, 0.0], [0], [0];
    "pluck" "Plucks": "16" "9395", [0.0, 0.5, 1.0], [0], [0];
    "octaves" "Octaves": "8" "98", [0.5, 0.3, 0.5], [0, 12], [0];
    "fifths" "Fifths": "16" "9797", [0.5, 0.3, 0.6], [0, 7, 12, 7], [0];
    "runner" "Runner": "16" "9676967696769676", [0.5, 0.4, 0.5], [0, 7, 12, 7, 0, 5, 12, 5], [0];
    "cascade" "Cascade": "16" "9888978896889788", [0.6, 0.2, 0.6], [12, 7, 5, 0, 7, 5, 0, -5, 5, 0, -5, -7, 0, -5, -7, -12], [0];
    "undertow" "Undertow": "16" "9069069096069069", [0.7, 0.5, 0.4], [-12, 0, -12, -12, 0, 0, -12, 0, -5, -5, 0, -5, -7, 0, 0, -5], [0];
    "climb" "Climb": "8t" "988988988988", [0.5, 0.3, 0.7], [-12, -7, -5, 0, 5, 7, 12, 7, 5, 0, -5, -7], [0];
    "skips" "Skips": "16" "9009009090090090", [0.6, 0.6, 0.8], [0, 0, 0, 12, 0, 0, 7, 0, 0, 0, 5, 0, 0, 12, 0, 0], [0];
    "bells" "High Bells": "16" "9050907050907050", [0.0, 0.6, 1.0], [12, 12, 7, 7, 12, 12, 5, 5], [2];
    "wah" "Wah Steps": "8" "9898", [0.8, 0.0, 0.4], [0], [-6, -3];
    "closing" "Closing": "16" "9999999999999999", [0.7, 0.2, 0.3], [0], [0, -1, -2, -3, -4, -5, -6, -7];
    "opening" "Opening": "16" "9999999999999999", [0.7, 0.2, 0.3], [0], [-7, -6, -5, -4, -3, -2, -1, 0];
    "radio" "Radio": "16" "9-9-90999-9-9099", [0.7, 0.3, 0.2], [0], [0, 0, 7, 7, 0, 0, 7, 8, 0, 0, 7, 7, 5, 0, 8, 7];
    "robot" "Robot": "16" "9990990999909090", [0.4, 0.8, 0.2], [0, 0, 12, 0, -12, -12, 0, 7, 0, 12, 0, 0, -12, 0, 5, 0], [0, -4, 4, 0, 0, -5, 0, 5];
    "submarine" "Submarine": "16t" "955955955955", [0.3, 0.2, 1.0], [-12, 0, 0, -12, 0, 7], [-5, -4, -3, -6, -4, -2];
}

/// All that puts preset `place` on a node. Mix, Swing and Motion are no part of one.
pub fn settings(place: usize) -> Settings {
    let preset = &PATTERNS[place];
    let steps = preset.steps.as_bytes();
    let mut controls = written(steps);
    for i in 0..STEPS {
        let of = |all: &[i8]| f32::from(all[i % steps.len() % all.len()]);
        controls.push((PITCHES[i], of(preset.pitch)));
        controls.push((FILTERS[i], of(preset.filter) / 10.0));
    }
    controls.extend([LENGTH, ATTACK, RELEASE].into_iter().zip(preset.shape));
    Settings {
        options: vec![(SIZE, preset.size.to_owned())],
        controls,
    }
}

/// The steps of a pattern as the numbers of a node. It is written out to the end of the sixteen, so making it
/// longer by hand goes on with it.
fn written(steps: &[u8]) -> Vec<(&'static str, f32)> {
    let mut out = vec![(LONG, steps.len() as f32)];
    let mut high = 1.0;
    for i in 0..STEPS {
        let letter = steps[i % steps.len()];
        if letter != b'-' {
            high = f32::from(letter - b'0') / 9.0;
            high = (high * 100.0).round() / 100.0;
        }
        out.push((LEVELS[i], high));
        out.push((TIES[i], f32::from(u8::from(letter == b'-'))));
    }
    out
}

/// Which preset a node is, where it is one.
pub fn preset_of(node: &Node) -> Option<usize> {
    (0..PRESETS.len()).find(|place| {
        let settings = settings(*place);
        let same = |(key, value): &(&str, f32)| (node.number(key) - value).abs() < 0.005;
        node.option(SIZE) == PATTERNS[*place].size && settings.controls.iter().all(same)
    })
}

/// What a rolled step is up or down by, the likelier the oftener it is here.
const ROLLED: [f32; 8] = [0.0, 0.0, 12.0, 7.0, 7.0, 5.0, -5.0, -12.0];

/// A new rhythm for a node of so many steps, and a new line where its steps have pitches. The beats are likelier
/// than what is between them.
pub fn rolled(node: &Node, seed: u64) -> Settings {
    let mut dice = Dice::new(seed);
    let mut chance = || f64::midpoint(dice.roll(), 1.0);
    let mut steps = Vec::new();
    for i in 0..long(node) {
        let likely = if i.is_multiple_of(4) { 0.85 } else { 0.5 };
        let was = steps.last().copied().unwrap_or(b'0');
        // The dice are thrown alike whatever comes up.
        let (is_on, is_tied, high) = (chance() < likely, chance() < 0.3, chance());
        steps.push(match (is_on, high) {
            (true, _) if is_tied && was != b'0' => b'-',
            (true, ..0.55) => b'9',
            (true, ..0.8) => b'6',
            (true, _) => b'4',
            (false, _) => b'0',
        });
    }
    if steps.iter().all(|step| *step == b'0') {
        steps[0] = b'9';
    }
    let mut controls = written(&steps);
    controls.retain(|(key, _)| *key != LONG);
    if PITCHES.iter().any(|key| node.number(key) != 0.0) {
        let roll = |_| ROLLED[((chance() * ROLLED.len() as f64) as usize).min(ROLLED.len() - 1)];
        let line: [f32; STEPS] = std::array::from_fn(roll);
        controls.extend(PITCHES.into_iter().zip(line));
    }
    Settings {
        options: Vec::new(),
        controls,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::sound::bench::{Bench, level, power_at};

    /// A bar of a node set to a preset, at 120 beats a minute, by what is heard at `out`.
    fn bar(preset: &str, out: &'static str, with: impl FnOnce(&mut Bench)) -> Vec<f32> {
        let mut bench = Bench::new("slicer");
        let place = PRESETS.iter().position(|(key, _)| *key == preset).unwrap();
        let settings = settings(place);
        for (key, value) in settings.options {
            bench.option(key, &value);
        }
        let ports = [LENGTH, ATTACK, RELEASE];
        for (key, value) in settings.controls {
            if ports.contains(&key) {
                bench.set(key, f64::from(value));
            } else {
                bench.keep(key, f64::from(value));
            }
        }
        bench.input_number("input", 1.0);
        bench.glide(PLACE, 0, 1.0, 96_000);
        with(&mut bench);
        bench.play_of(out, 2.0)
    }

    /// The pattern is heard: each step is as loud as it is high, and what is between is silent.
    #[test]
    fn a_step_is_as_loud_as_it_is_high() {
        let sound = bar("trance", "sound", |_| {});
        for (i, step) in "9069069069069090".bytes().enumerate() {
            let middle = sound[i * 6000 + 1800];
            let high = f32::from(step - b'0') / 9.0;
            assert!((middle - high).abs() < 0.01, "step {i}: {middle}");
            assert!(sound[i * 6000 + 5950] < 0.01, "after step {i}");
        }
    }

    /// Nothing clicks, and an edge is on its sample: half way there within a millisecond or two.
    #[test]
    fn an_edge_is_on_time_and_does_not_click() {
        for (preset, _) in PRESETS {
            let sound = bar(preset, "sound", |_| {});
            // From where the 1 that goes in has been on for a while: that it began is a click of its own.
            let steps = sound[4800..].windows(2).map(|w| (w[1] - w[0]).abs());
            let most = steps.fold(0.0, f32::max);
            // One that strikes is as much steeper as it is louder.
            assert!(most < 0.01 * LOUDEST as f32, "{preset}: {most}");
        }
        let sound = bar("offbeat", "sound", |_| {});
        let opens = sound.iter().position(|v| *v > 0.5).unwrap();
        assert!((12_000..12_120).contains(&opens), "{opens}");
    }

    /// Envelope is the pattern with no sound cabled in and whatever Mix is, and Mix is how much of the sound is chopped.
    #[test]
    fn the_envelope_is_the_whole_pattern() {
        let whole = bar("gallop", "sound", |_| {});
        let half = bar("gallop", "sound", |b| b.set("mix", 0.25));
        let envelope = bar("gallop", ENVELOPE, |b| b.set("mix", 0.25));
        assert_eq!(envelope, whole);
        for (half, whole) in half.iter().zip(&whole) {
            assert!((half - (0.75 + 0.25 * whole)).abs() < 1e-5);
        }
    }

    /// The same to the bit however it is cut.
    #[test]
    fn it_is_the_same_however_it_is_cut() {
        let mut bench = Bench::new("slicer");
        bench.input_number("input", 1.0);
        bench.glide(PLACE, 0, 0.5, 24_000);
        let whole = bench.play(0.5);
        for cut in [1, 63, 800] {
            assert!(bench.play_by(0.5, cut).0 == whole, "{cut}");
        }
    }

    const GATE: Shape = Shape {
        long: 4,
        length: 0.5,
        attack: 0.0,
        release: 0.0,
        swing: 0.5,
    };

    /// A tied step goes on from the one before with no gap, over the end of the pattern too.
    #[test]
    fn a_tie_closes_the_gap() {
        let at = |at: f64, ties: [bool; 4]| GATE.at(at, |_| 1.0, |i| ties[i]);
        assert_eq!(at(0.75, [false; 4]), 0.0);
        assert_eq!(at(0.75, [false, true, false, false]), 1.0);
        assert_eq!(at(1.75, [false, true, false, false]), 0.0);
        assert_eq!(at(3.75, [true, false, false, false]), 1.0);
        assert_eq!(at(-0.25, [true, false, false, false]), 1.0);
        assert_eq!(at(0.75, [true; 4]), 1.0);
    }

    /// Attack and Release fit in the step whatever Length is, and Swing moves every second step.
    #[test]
    fn a_step_is_shaped() {
        let open = |shape: Shape, at: f64| shape.at(at, |_| 1.0, |_| false);
        let swell = Shape {
            length: 1.0,
            attack: -1.0,
            ..GATE
        };
        assert!((open(swell, 0.5) - 0.5).abs() < 1e-9);
        let pluck = Shape {
            length: 0.0,
            release: 1.0,
            ..GATE
        };
        assert!((open(pluck, 0.0) - 1.0).abs() < 1e-9);
        assert!((open(pluck, 0.5) - 0.25).abs() < 1e-9);
        let late = Shape {
            swing: 0.75,
            ..GATE
        };
        assert_eq!((open(late, 1.3), open(late, 1.5)), (0.0, 1.0));
        assert_eq!((open(late, 1.62), open(late, 1.8)), (1.0, 0.0));
    }

    /// A loop is as short as the pattern, and no shorter than two steps where every second one is late.
    #[test]
    fn it_comes_back_as_soon_as_it_does() {
        let mut bench = Bench::new("slicer");
        let node = bench.graph.get_mut(bench.under).unwrap();
        let mut back = |preset: usize, swing: f32| {
            let settings = settings(preset);
            for (key, value) in settings.options {
                node.options.insert(key, value);
            }
            for (key, value) in settings.controls.into_iter().chain([(SWING, swing)]) {
                let value = crate::graph::ControlValue::Float(value);
                node.controls.insert(key, value);
            }
            assert_eq!(preset_of(node), Some(preset));
            bars(node).unwrap()
        };
        assert_eq!(back(0, 50.0), 1.0);
        assert_eq!(back(1, 50.0), 0.25);
        assert_eq!(back(1, 60.0), 0.5);
        assert_eq!(back(4, 50.0), 0.25);
    }

    /// A held note is another note at each step that has a pitch, and a step at 0 is the sound itself.
    #[test]
    fn a_held_note_is_a_line() {
        let mut bench = Bench::new("slicer");
        for (i, key) in PITCHES.iter().enumerate() {
            bench.keep(key, [0.0, 7.0, 12.0, -12.0][i / 4]);
            bench.keep(LEVELS[i], 1.0);
        }
        bench.set(LENGTH, 1.0);
        let tone = bench.add("tone");
        bench.option_of(tone, "waveform", "sine");
        bench.set_of(tone, "pitch", 440.0);
        bench.set_of(tone, "level", 0.4);
        bench.cable(tone, "sound", bench.under, "input");
        bench.glide(PLACE, 0, 1.0, 96_000);
        let sound = bench.play_of("sound", 2.0);
        for (beat, pitch) in [440.0, 659.26, 880.0, 220.0].into_iter().enumerate() {
            let heard = &sound[beat * 24_000 + 4000..][..18_000];
            let whole = power_at(heard, pitch) / (0.4f64 / 4.0).powi(2);
            assert!((0.8..1.2).contains(&whole), "{pitch}: {whole}");
        }
    }

    /// A step's filter takes what it says, and one at 0 takes nothing.
    #[test]
    fn a_filter_takes_one_end() {
        let through = |filter: f64, pitch: f64| {
            let mut bench = Bench::new("slicer");
            for i in 0..STEPS {
                bench.keep(FILTERS[i], filter);
                bench.keep(LEVELS[i], 1.0);
            }
            bench.set(LENGTH, 1.0);
            let tone = bench.add("tone");
            bench.option_of(tone, "waveform", "sine");
            bench.set_of(tone, "pitch", pitch);
            bench.cable(tone, "sound", bench.under, "input");
            bench.glide(PLACE, 0, 0.5, 48_000);
            level(&bench.play_of("sound", 1.0)[4800..])
        };
        for (pitch, takes, leaves) in [(100.0, 0.7, -0.7), (8000.0, -0.7, 0.7)] {
            let whole = through(0.0, pitch);
            assert!(through(takes, pitch) < 0.1 * whole, "{pitch}");
            let left = through(leaves, pitch) / whole;
            assert!((0.8..1.3).contains(&left), "{pitch}: {left}");
        }
    }

    /// An Attack of 1 is half as loud again at first as the sound was, and never more.
    #[test]
    fn it_strikes() {
        let struck = Shape {
            length: 1.0,
            attack: 1.0,
            ..GATE
        };
        let at = |at: f64| struck.at(at, |_| 1.0, |_| false);
        assert!((at(0.0) - LOUDEST).abs() < 1e-9);
        assert!((at(0.5) - 0.6).abs() < 1e-9);
        assert!((0..400).all(|i| at(f64::from(i) / 100.0) <= LOUDEST));
    }

    /// The two ears of every Motion: as loud in all as it came, and for Still the sound itself.
    #[test]
    fn the_slices_go_from_side_to_side() {
        let ears = |motion: &str| {
            let with = |b: &mut Bench| b.option(MOTION, motion);
            ["left", "right"].map(|ear| bar("offbeat", ear, with))
        };
        let [left, right] = ears("still");
        assert!(left == right && left == bar("offbeat", "sound", |_| {}));
        // The middle of each of its four slices.
        let middles = |ear: &[f32]| [0, 1, 2, 3].map(|i| ear[12_000 + i * 24_000 + 4000]);
        let [left, right] = ears("pingpong").map(|ear| middles(&ear));
        for i in 0..4 {
            let (on, off) = if i % 2 == 0 {
                (left[i], right[i])
            } else {
                (right[i], left[i])
            };
            assert!((on - 2f32.sqrt()).abs() < 0.01 && off < 0.01, "{on} {off}");
        }
        for motion in ["random", "sweep"] {
            let [left, right] = ears(motion).map(|ear| middles(&ear));
            for (l, r) in left.iter().zip(&right) {
                assert!((l * l + r * r - 2.0).abs() < 0.02, "{motion}: {l} {r}");
            }
        }
        for motion in ["cross", "around"] {
            let [left, right] = ears(motion);
            assert_ne!(left, right);
            for ear in [left, right] {
                assert!(ear.windows(2).all(|w| (w[1] - w[0]).abs() < 0.02));
            }
        }
    }

    /// A slice that goes on from another is not counted again, over the end of the pattern too.
    #[test]
    fn slices_are_counted() {
        let count = |levels: [f64; 4], ties: [bool; 4]| counted(4, |i| levels[i], |i| ties[i]);
        let (on, off) = ([1.0; 4], [false; 4]);
        assert_eq!(count(on, off)[..4], [1, 2, 3, 4]);
        assert_eq!(count([1.0, 0.0, 1.0, 0.0], off)[..4], [1, 1, 2, 2]);
        assert_eq!(count(on, [false, true, false, false])[..4], [1, 1, 2, 3]);
        assert_eq!(count(on, [true, false, false, false])[..4], [0, 1, 2, 3]);
    }

    /// Motion is in what it comes back in: an odd number of slices is twice round.
    #[test]
    fn motion_comes_back_too() {
        let mut bench = Bench::new("slicer");
        let node = bench.graph.get_mut(bench.under).unwrap();
        for (key, value) in settings(1).controls {
            let value = crate::graph::ControlValue::Float(value);
            node.controls.insert(key, value);
        }
        node.options.insert(SIZE, "4".into());
        let mut back = |motion: &str| {
            node.options.insert(MOTION, motion.into());
            bars(node).unwrap()
        };
        assert_eq!(back("still"), 0.25);
        assert_eq!(back("pingpong"), 0.5);
        assert_eq!(back("around"), 4.0);
    }

    #[test]
    fn a_new_one_is_the_first_preset() {
        let bench = Bench::new("slicer");
        assert_eq!(preset_of(bench.graph.get(bench.under).unwrap()), Some(0));
    }

    /// A roll is never silent, and the same seed is the same rhythm.
    #[test]
    fn the_dice_always_leave_something() {
        let bench = Bench::new("slicer");
        let node = bench.graph.get(bench.under).unwrap();
        for seed in 0..200 {
            let roll = rolled(node, seed).controls;
            assert!(roll.iter().any(|(key, v)| LEVELS.contains(key) && *v > 0.0));
            assert_eq!(roll, rolled(node, seed).controls);
        }
    }
}
