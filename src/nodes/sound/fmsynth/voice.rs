// SPDX-License-Identifier: AGPL-3.0-or-later

//! What an FM Synth sounds like: six sines, each with an envelope of four rates and four levels, that
//! bend one another's place in their turn.
//!
//! **What a DX7's numbers mean is as it was measured** by Raph Levien for Google's *music synthesizer
//! for Android* (`licenses/msfa.txt`): how loud a Level is, how quick a Rate, what a key and how hard
//! it is struck do to both. The arithmetic is this engine's own, at its own rate and in `f64`, so a
//! voice is that instrument's without its converter's grain.
//!
//! **Its numbers are looked at every [`EVERY`] samples**, counted from the key, and what comes of them
//! goes in a straight line between. So a note begins on its own sample, and two alike are alike to the
//! bit. How hard the key was struck is followed and not kept, since it comes in over the first 2 ms.

use super::algorithms::{self, Algorithm};
use super::{
    ALGORITHM, BREAK, COARSE, CURVES, DETUNE, FEEDBACK, FINE, KEY_SYNC, KEYS, LEFT, LEVEL,
    LEVEL_AT, LFO_DELAY, LFO_LEVEL, LFO_PITCH, LFO_SPEED, LFO_SYNC, NUMBERS, OPERATORS,
    PITCH_LEVEL, PITCH_RATE, RATE, RATE_KEY, RIGHT, TRANSPOSE, TREMOLO, VELOCITY, VIBRATO, WAVE,
    WAVES, WHOLES,
};
use crate::audio::engine::{EACH, In, Io, PUT, SECOND, Setup, Told, Unit, wave};
use crate::nodes::action::Edge;

/// How many samples the numbers are good for.
pub const EVERY: usize = 32;

/// How far an envelope goes at one look, beside what it was measured at: 64 samples at 44.1 kHz.
const PACE: f64 = EVERY as f64 / SECOND * 44_100.0 / 64.0;

/// Under this an operator is not worked out: 83 dB under full.
const QUIET: f64 = 1120.0 / 16_777_216.0;

/// The envelope's level that is a sine from -1 to 1. Levels are in doublings.
const FULL: f64 = 14.0;

/// One turn a second for each of the LFO's own units of speed.
const TURNS: f64 = 25_190_424.0 / 4_294_967_296.0;

/// What so many operators that are heard are multiplied by: a half, over the root of how many.
const EVEN: [f64; OPERATORS + 1] = [0.0, 0.5, 0.353_553, 0.288_675, 0.25, 0.223_607, 0.204_124];

pub struct FmSynth {
    pitch: In,
    gate: In,
    velocity: In,
    brightness: In,
    level: In,
    operators: [Operator; OPERATORS],
    whole: [In; WHOLES],
    wave: usize,
    lfo_sync: bool,
    key_sync: bool,
}

struct Operator {
    numbers: [In; NUMBERS],
    is_on: bool,
    is_fixed: bool,
    curves: [usize; 2],
}

/// A number on its way to where it is at the next look.
#[derive(Clone, Copy, Default)]
struct Line {
    now: f64,
    by: f64,
}

impl Line {
    fn aim(&mut self, to: f64) {
        self.by = (to - self.now) / EVERY as f64;
    }

    #[inline]
    fn next(&mut self) -> f64 {
        self.now += self.by;
        self.now
    }
}

/// Four rates to four levels: the first three while the key is down, the last once it is up.
#[derive(Clone, Copy)]
struct Shape {
    at: f64,
    /// Which level it is on its way to. 4 is none: it is over.
    stage: usize,
}

impl Shape {
    fn is_moving(self, is_down: bool) -> bool {
        self.stage < 3 || (self.stage == 3 && !is_down)
    }

    /// It has come as far as `to`, or goes on to `next`.
    fn land(&mut self, next: f64, to: f64, rises: bool) {
        self.at = next;
        if (rises && next >= to) || (!rises && next <= to) {
            self.at = to;
            self.stage += 1;
        }
    }
}

#[derive(Clone, Copy)]
struct Sine {
    /// Where it is in its turn.
    at: f64,
    go: Line,
    loud: Line,
    shape: Shape,
    /// What it gave last.
    was: f64,
}

#[derive(Clone)]
pub struct State {
    sines: [Sine; OPERATORS],
    algorithm: &'static Algorithm,
    /// The last two samples that were fed back, and how much of their sum is.
    fed: [f64; 2],
    feeds: f64,
    is_down: bool,
    pitch: Shape,
    lfo: f64,
    /// How far into its delay the LFO is: silent up to a half, and all there at 1.
    delay: f64,
    /// What a Random LFO is at.
    random: u32,
    /// How many samples until the next look.
    left: usize,
    /// How far what plays was from what played before it, on its way out.
    tail: f64,
    fades: usize,
    last: f64,
}

impl FmSynth {
    pub fn new(s: &Setup<'_>) -> Self {
        let place = |choices: crate::nodes::Choices, key: &str| {
            let now = s.option(key);
            choices.iter().position(|(v, _)| *v == now).unwrap_or(0)
        };
        Self {
            pitch: s.input("pitch"),
            gate: s.input("gate"),
            velocity: s.input("velocity"),
            brightness: s.input("brightness"),
            level: s.input("level"),
            operators: std::array::from_fn(|op| {
                let keys = &KEYS[op];
                Operator {
                    numbers: std::array::from_fn(|n| s.hidden(op * NUMBERS + n)),
                    is_on: s.option(keys.on) == "on",
                    is_fixed: s.option(keys.mode) == "fixed",
                    curves: [place(CURVES, keys.left), place(CURVES, keys.right)],
                }
            }),
            whole: std::array::from_fn(|n| s.hidden(OPERATORS * NUMBERS + n)),
            wave: place(WAVES, WAVE),
            lfo_sync: s.option(LFO_SYNC) == "on",
            key_sync: s.option(KEY_SYNC) == "on",
        }
    }

    /// A key goes down.
    fn strike(&self, s: &mut State) {
        s.is_down = true;
        s.left = 0;
        s.pitch.stage = 0;
        s.delay = 0.0;
        if self.lfo_sync {
            s.lfo = 0.5;
        }
        if self.key_sync {
            s.fed = [0.0; 2];
        }
        for sine in &mut s.sines {
            sine.shape.stage = 0;
            if self.key_sync {
                sine.at = 0.0;
            }
        }
    }

    fn is_over(s: &State) -> bool {
        !s.is_down
            && s.fades == 0
            && s.sines.iter().enumerate().all(|(op, sine)| {
                !s.algorithm.is_heard(op) || (sine.shape.stage > 3 && sine.loud.now < QUIET)
            })
    }

    /// How far the LFO is, 0 to 1, and how much of it there is.
    fn turn_lfo(&self, s: &mut State, whole: impl Fn(usize) -> f64) -> (f64, f64) {
        let seconds = EVERY as f64 / SECOND;
        let next = s.lfo + lfo_hz(whole(LFO_SPEED)) * seconds;
        if next >= 1.0 {
            s.random = (s.random * 179 + 17) & 0xff;
        }
        s.lfo = next - next.floor();
        s.delay = (s.delay + lfo_delay(whole(LFO_DELAY), s.delay) * seconds).min(1.0);
        let at = s.lfo;
        let now = match self.wave {
            0 => 1.0 - (2.0 * at - 1.0).abs(),
            1 => 1.0 - (at + 0.5).fract(),
            2 => (at + 0.5).fract(),
            3 => f64::from(u8::from(at < 0.5)),
            4 => 0.5 + 0.5 * wave::sin(at),
            _ => (f64::from(s.random) + 1.0) / 256.0,
        };
        (now, (2.0 * s.delay - 1.0).max(0.0))
    }

    /// Where everything goes by the next look. True where they are wired another way from here on.
    fn look(&self, s: &mut State, io: &Io<'_>) -> bool {
        let whole = |n: usize| io.get(self.whole[n]);
        let algorithm = algorithms::at(whole(ALGORITHM));
        let is_other = *algorithm != *std::mem::replace(&mut s.algorithm, algorithm);
        let feedback = whole(FEEDBACK).round();
        s.feeds = if feedback < 1.0 {
            0.0
        } else {
            wave::exp2(feedback - 9.0)
        };
        let (lfo, there) = self.turn_lfo(s, whole);
        let vibrato = vibrato(whole(VIBRATO)) * (whole(LFO_PITCH) / 99.0) * (2.0 * lfo - 1.0);
        // In doublings of a hertz.
        let pitch = wave::log2(io.get(self.pitch).max(1.0)) + whole(TRANSPOSE) / 12.0;
        let key = (69.0 + 12.0 * (pitch - wave::log2(440.0))).round() as i32;
        let bend = Self::bend(s, whole) + vibrato * there;
        let struck = io.get(self.velocity).clamp(0.0, 1.0) * 127.0;
        let bright = io.get(self.brightness).max(0.0);
        for (op, (sine, set)) in s.sines.iter_mut().zip(&self.operators).enumerate() {
            let number = |n: usize| io.get(set.numbers[n]);
            let whole_number = |n: usize| number(n).round() as i32;
            let mut most = scaled(whole_number(LEVEL));
            most += by_key(
                key - whole_number(BREAK) - 17,
                [whole_number(LEFT), whole_number(RIGHT)],
                set.curves,
            );
            let most =
                (most.min(127) * 32 + by_velocity(struck as i32, whole_number(VELOCITY))).max(0);
            let quicker = whole_number(RATE_KEY) * (key / 3 - 7).clamp(0, 31) / 8;
            go_on(&mut sine.shape, s.is_down, |stage| {
                let to = scaled(whole_number(LEVEL_AT + stage)) / 2 * 64 + most - 4256;
                let rate = (whole_number(RATE + stage) * 41 / 64 + quicker).clamp(0, 63);
                (f64::from(to.max(16)) / 256.0, rate)
            });
            let dips = number(TREMOLO).round() as usize;
            let dip = [0.0, 0.26, 0.43, 1.0][dips.min(3)] * whole(LFO_LEVEL) / 99.0 * 6.0;
            let level = sine.shape.at - dip * lfo * there;
            let mut loud = wave::exp2(level - FULL);
            if !set.is_on || level < 1.0 {
                loud = 0.0;
            }
            if !s.algorithm.is_heard(op) {
                loud *= bright;
            }
            sine.loud.aim(loud);
            let hertz = if set.is_fixed {
                let tens = f64::from(whole_number(COARSE) & 3) + number(FINE) / 100.0;
                let tuned = number(DETUNE).max(0.0) * 0.0008;
                tens * std::f64::consts::LOG2_10 + tuned
            } else {
                pitch + ratio(number(COARSE), number(FINE)) + number(DETUNE) * 0.000_751
            };
            sine.go.aim((wave::exp2(hertz + bend) / SECOND).min(0.5));
        }
        is_other
    }

    /// How far the pitch envelope is, in octaves.
    fn bend(s: &mut State, whole: impl Fn(usize) -> f64) -> f64 {
        if s.pitch.is_moving(s.is_down) {
            let to = pitch_level(whole(PITCH_LEVEL + s.pitch.stage));
            let step = pitch_rate(whole(PITCH_RATE + s.pitch.stage)) * EVERY as f64 / SECOND;
            let rises = to > s.pitch.at;
            let next = s.pitch.at + if rises { step } else { -step };
            s.pitch.land(next, to, rises);
        }
        s.pitch.at
    }
}

impl Unit for FmSynth {
    type State = State;

    fn start(&self) -> State {
        let over = Shape { at: 0.0, stage: 4 };
        State {
            sines: [Sine {
                at: 0.0,
                go: Line::default(),
                loud: Line::default(),
                shape: over,
                was: 0.0,
            }; OPERATORS],
            algorithm: &algorithms::ALGORITHMS[0],
            fed: [0.0; 2],
            feeds: 0.0,
            is_down: false,
            pitch: over,
            lfo: 0.0,
            delay: 0.0,
            random: 0,
            left: 0,
            tail: 0.0,
            fades: 0,
            last: 0.0,
        }
    }

    fn start_voice(&self, voice: usize) -> State {
        State {
            random: (voice as u32 * 37) & 0xff,
            ..self.start()
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        // What it plays may be far from what it played a sample ago.
        let mut leaps = false;
        match io.edge(self.gate) {
            Some(Edge::Down) => {
                leaps = true;
                let begins = Self::is_over(s);
                self.strike(s);
                if begins {
                    // An operator that nobody heard any more stood still where it was.
                    for sine in &mut s.sines {
                        sine.go = Line::default();
                        sine.loud = Line::default();
                        sine.shape.at = 0.0;
                    }
                    s.pitch.at = pitch_level(io.get(self.whole[PITCH_LEVEL + 3]));
                    // Its pitch is where the note is, and comes from nowhere.
                    self.look(s, io);
                    for sine in &mut s.sines {
                        sine.go.now += sine.go.by * EVERY as f64;
                        sine.go.by = 0.0;
                    }
                    s.left = EVERY;
                }
            }
            Some(Edge::Up) if s.is_down => {
                s.is_down = false;
                s.pitch.stage = 3;
                for sine in &mut s.sines {
                    sine.shape.stage = 3;
                }
            }
            _ => {}
        }
        if Self::is_over(s) {
            s.last = 0.0;
            return 0.0;
        }
        if s.left == 0 {
            leaps |= self.look(s, io);
            s.left = EVERY;
        }
        s.left -= 1;
        let mut sum = 0.0;
        let (from, to) = s.algorithm.feedback;
        for op in (0..OPERATORS).rev() {
            let mut bent = 0.0;
            let mut by = s.algorithm.bent_by[op];
            while by != 0 {
                bent += s.sines[by.trailing_zeros() as usize].was;
                by &= by - 1;
            }
            if op == to {
                bent += (s.fed[0] + s.fed[1]) * s.feeds;
            }
            let sine = &mut s.sines[op];
            let loud = sine.loud.next();
            sine.was = if loud < QUIET {
                0.0
            } else {
                wave::sin(sine.at + bent) * loud
            };
            let next = sine.at + sine.go.next();
            sine.at = next - next.floor();
            if s.algorithm.is_heard(op) {
                sum += sine.was;
            }
        }
        s.fed = [s.fed[1], s.sines[from].was];
        // Two is an operator's most. Several that are heard are as loud as one, being out of step.
        let mut sound = sum * EVEN[s.algorithm.heard.count_ones() as usize];
        if leaps {
            s.tail = s.last - sound;
            s.fades = PUT;
        }
        if s.fades > 0 {
            sound += s.tail * s.fades as f64 / PUT as f64;
            s.fades -= 1;
        }
        s.last = sound;
        sound * io.get(self.level)
    }

    fn tells(&self, s: &State) -> Option<Told> {
        let mut each = [0.0; EACH];
        for (each, sine) in each.iter_mut().zip(&s.sines) {
            // The last eight doublings, 48 dB, along the light.
            *each = if sine.loud.now < QUIET {
                0.0
            } else {
                ((wave::log2(sine.loud.now) + 7.0) / 8.0).clamp(0.0, 1.0) as f32
            };
        }
        Some(Told {
            each: Some(each),
            ..Told::default()
        })
    }
}

/// An operator's envelope, one look on. `aim` gives a stage's level and how quick it is, 0 to 63.
fn go_on(shape: &mut Shape, is_down: bool, aim: impl Fn(usize) -> (f64, i32)) {
    if !shape.is_moving(is_down) {
        // A level that a hand moves is followed while the key is held.
        if is_down && shape.stage == 3 {
            let (to, _) = aim(2);
            shape.at += (to - shape.at) * 0.1;
        }
        return;
    }
    let (to, rate) = aim(shape.stage);
    let step = f64::from((4 + (rate & 3)) << (rate >> 2)) / 65_536.0 * PACE;
    let rises = to > shape.at;
    let next = if rises {
        // It leaps over what nobody hears, and slows down as it nears the top.
        let from = shape.at.max(1716.0 / 256.0);
        from + (17.0 - from).floor().max(1.0) * step
    } else {
        shape.at - step
    };
    shape.land(next, to, rises);
}

/// A Level of 0 to 99 in steps of 0.75 dB, of which the first twenty are wider.
fn scaled(level: i32) -> i32 {
    const LOW: [i32; 20] = [
        0, 5, 9, 13, 17, 20, 23, 25, 27, 29, 31, 33, 35, 37, 39, 41, 42, 43, 45, 46,
    ];
    let level = level.clamp(0, 99);
    LOW.get(level as usize).copied().unwrap_or(28 + level)
}

/// How much louder an operator is `keys` from its Break, by the depth and the curve of that side.
fn by_key(keys: i32, depth: [i32; 2], curves: [usize; 2]) -> i32 {
    const STEEP: [i32; 33] = [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 11, 14, 16, 19, 23, 27, 33, 39, 47, 56, 66, 80, 94, 110, 126,
        142, 158, 174, 190, 206, 222, 238, 250,
    ];
    let side = usize::from(keys >= 0);
    let (group, curve) = ((keys.abs() / 3) as usize, curves[side]);
    let by = if curve == 0 || curve == 3 {
        group as i32 * depth[side] * 329 / 4096
    } else {
        STEEP[group.min(STEEP.len() - 1)] * depth[side] * 329 / 32_768
    };
    if curve < 2 { -by } else { by }
}

/// How much louder a key struck so hard is, 0 to 127, in 256ths of a doubling.
fn by_velocity(struck: i32, sensitivity: i32) -> i32 {
    const HARD: [i32; 64] = [
        0, 70, 86, 97, 106, 114, 121, 126, 132, 138, 142, 148, 152, 156, 160, 163, 166, 170, 173,
        174, 178, 181, 184, 186, 189, 190, 194, 196, 198, 200, 202, 205, 206, 209, 211, 214, 216,
        218, 220, 222, 224, 225, 227, 229, 230, 232, 233, 235, 237, 238, 240, 241, 242, 243, 244,
        246, 246, 248, 249, 250, 251, 252, 253, 254,
    ];
    let hard = HARD[(struck.clamp(0, 127) / 2) as usize] - 239;
    (sensitivity * hard + 7).div_euclid(8) * 16
}

/// An operator's pitch beside the key's, in octaves: Coarse times, a half at 0, and Fine hundredths more.
pub fn ratio(coarse: f64, fine: f64) -> f64 {
    let coarse = coarse.round();
    let times = if coarse < 1.0 { 0.5 } else { coarse };
    wave::log2(times * (1.0 + fine / 100.0))
}

/// How quick the LFO is. From 64 up it is what the instrument was heard to do, which is quicker than
/// its own numbers say.
fn lfo_hz(speed: f64) -> f64 {
    let speed = speed.clamp(0.0, 99.0);
    if speed > 63.0 {
        return 10.2 * wave::exp2((speed - 63.0) * 0.063);
    }
    TURNS * 11.0 * (165.0 * speed / 64.0).max(1.0)
}

/// How much of the LFO's delay goes by in a second.
fn lfo_delay(delay: f64, at: f64) -> f64 {
    let a = 99 - delay.round().clamp(0.0, 99.0) as i32;
    if a == 99 {
        return SECOND;
    }
    let a = (16 + (a & 15)) << (1 + (a >> 4));
    let a = if at < 0.5 { a } else { (a & 0xff80).max(0x80) };
    TURNS * f64::from(a)
}

/// How far an LFO that is all there moves the pitch, in octaves.
fn vibrato(sensitivity: f64) -> f64 {
    const FAR: [f64; 8] = [0.0, 10.0, 20.0, 33.0, 55.0, 92.0, 153.0, 255.0];
    FAR[sensitivity.round().clamp(0.0, 7.0) as usize] / 256.0
}

/// The pitch envelope's level in octaves: 50 is none, and it is four either way.
pub fn pitch_level(level: f64) -> f64 {
    const ENDS: [[f64; 17]; 2] = [
        [
            35.0, 37.0, 39.0, 41.0, 43.0, 46.0, 49.0, 52.0, 56.0, 61.0, 68.0, 76.0, 85.0, 95.0,
            104.0, 116.0, 128.0,
        ],
        [
            34.0, 35.0, 38.0, 40.0, 43.0, 46.0, 49.0, 53.0, 58.0, 65.0, 73.0, 82.0, 92.0, 103.0,
            115.0, 127.0, 127.0,
        ],
    ];
    let from = level.round().clamp(0.0, 99.0) - 50.0;
    let far = from.abs();
    let steps = if far < 34.0 {
        far
    } else {
        ENDS[usize::from(from > 0.0)][(far as usize - 34).min(16)]
    };
    steps.copysign(from) / 32.0
}

/// How many octaves a second the pitch envelope goes.
fn pitch_rate(rate: f64) -> f64 {
    const QUICK: [f64; 100] = [
        1.0, 2.0, 3.0, 3.0, 4.0, 4.0, 5.0, 5.0, 6.0, 6.0, 7.0, 7.0, 8.0, 8.0, 9.0, 9.0, 10.0, 10.0,
        11.0, 11.0, 12.0, 12.0, 13.0, 13.0, 14.0, 14.0, 15.0, 16.0, 16.0, 17.0, 18.0, 18.0, 19.0,
        20.0, 21.0, 22.0, 23.0, 24.0, 25.0, 26.0, 27.0, 28.0, 30.0, 31.0, 33.0, 34.0, 36.0, 37.0,
        38.0, 39.0, 41.0, 42.0, 44.0, 46.0, 47.0, 49.0, 51.0, 53.0, 54.0, 56.0, 58.0, 60.0, 62.0,
        64.0, 66.0, 68.0, 70.0, 72.0, 74.0, 76.0, 79.0, 82.0, 85.0, 88.0, 91.0, 94.0, 98.0, 102.0,
        106.0, 110.0, 115.0, 120.0, 125.0, 130.0, 135.0, 141.0, 147.0, 153.0, 159.0, 165.0, 171.0,
        178.0, 185.0, 193.0, 202.0, 211.0, 232.0, 243.0, 254.0, 255.0,
    ];
    QUICK[rate.round().clamp(0.0, 99.0) as usize] / 21.3
}
