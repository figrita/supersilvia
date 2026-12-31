// SPDX-License-Identifier: AGPL-3.0-or-later

//! One voice of the chip: NEC's µPD931, which was in home keyboards of the early eighties.
//!
//! **A sound is two waves.** Each goes up or down by 0, 1, 2, 4 or 8 at each of sixteen steps, twice
//! in a turn of the note, and is heard in some of every four turns, played back or upside down in
//! every other one. One envelope says how loud the two are, and may let one go as it brings the other
//! in: a consonant and then a vowel.
//!
//! How its envelope moves is from Robin Whittle's notes on the chip and from the model of it in MAME
//! (`upd931.cpp`, Devin Acker, BSD-3-Clause), and the times are the same to a clock. Three things are
//! not as that model has them but as two keyboards sound: how quick the last part is, how quick the second
//! speed of the first part, which Whittle has too, and that a tone struck again goes on from where it is.
//!
//! **How deep the vibrato is has never been published.** [`bend`] is the circuit of a patent of the same maker
//! and year, JPS585797A, on the clock that Whittle found.

use crate::audio::engine::{SECOND, wave};
use std::sync::OnceLock;

/// The crystal, in Hz.
const CRYSTAL: f64 = 4_946_864.0;

/// How many times a sample the envelopes move.
pub const MOVES: f64 = CRYSTAL / 8.0 / SECOND;

/// How many samples there are from one strike of a tone that is struck again and again to the next.
/// The vibrato goes up for one and down for the next.
pub const BEAT: f64 = 393_216.0 / CRYSTAL * SECOND;

/// An envelope at its loudest, and one of the 256 levels that can be heard of it.
const FULL: f64 = 8_355_840.0;
const LEVEL: f64 = 32_768.0;

/// Steps in a turn of the note, and in what a wave repeats after.
pub const STEPS: f64 = 32.0;
const ALL: usize = 64;

/// What the two waves do while the second part of the envelope passes. A is the vowel, and B the
/// consonant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Neither is any different.
    Both,
    /// B goes.
    Leaves,
    /// A comes.
    Comes,
    /// One after the other.
    Crosses,
}

/// The slow end of a fall: where it begins, and whether it is at half speed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Last {
    Half,
    Quarter,
    SlowHalf,
    SlowQuarter,
    Never,
}

/// How a tone comes and goes. The numbers are places among the chip's eight speeds for each part.
#[derive(Debug, Clone, Copy)]
pub struct Set {
    pub mode: Mode,
    pub first: usize,
    pub second: usize,
    pub third: usize,
    pub last: Last,
}

/// How far each part goes at a time. 0 is at once, but in the third, where it stays.
const FIRST: [f64; 8] = [0.0, 2048.0, 640.0, 256.0, 160.0, 80.0, 32.0, 8.0];
const SECOND_PART: [f64; 8] = [0.0, 2048.0, 256.0, 128.0, 64.0, 32.0, 16.0, 8.0];
const THIRD: [f64; 8] = [2048.0, 640.0, 160.0, 32.0, 16.0, 8.0, 2.0, 0.0];

/// How far the last part goes at a time, and at half speed. What is under an eighth takes twice as long.
const LAST: [f64; 2] = [8.0, 4.0];

/// How a note ends once its key is let go of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ends {
    pub sustains: bool,
    /// What is under an eighth takes 1.7 seconds more.
    pub rings: bool,
}

/// A note that is let go of as it comes in is all there first, but no part of that takes over 27 ms.
const HURRIES: f64 = 512.0;

/// Under this the last of a note slows down, or rings on where it does.
const RINGS: f64 = 32.0 * LEVEL;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Over,
    First,
    Second,
    Third,
    Fourth,
    Out,
}

/// How loud the two waves of a voice are.
#[derive(Debug, Clone, Copy)]
pub struct Loud {
    part: Part,
    /// It was let go of before it was all there.
    hurries: bool,
    at: f64,
    waves: [f64; 2],
}

impl Loud {
    pub const SILENT: Self = Self {
        part: Part::Over,
        hurries: false,
        at: 0.0,
        waves: [0.0; 2],
    };

    pub fn strike(&mut self) {
        *self = Self {
            part: Part::First,
            ..Self::SILENT
        };
    }

    /// Again, by the clock and not by a hand: from the beginning, but from as loud as it is. So the
    /// further one strike has fallen the longer the next one holds, and no two are alike at first.
    pub fn strike_again(&mut self) {
        if !self.is_out() {
            self.part = Part::First;
        }
    }

    pub fn release(&mut self) {
        match self.part {
            Part::Over => {}
            Part::First | Part::Second => self.hurries = true,
            _ => self.part = Part::Out,
        }
    }

    pub fn is_over(&self) -> bool {
        self.part == Part::Over
    }

    pub fn is_out(&self) -> bool {
        self.hurries || matches!(self.part, Part::Over | Part::Out)
    }

    /// How loud each wave is, 0 to 1, in the chip's own 256 steps.
    #[inline]
    pub fn waves(&self) -> [f64; 2] {
        self.waves.map(|at| (at / LEVEL).floor() / 255.0)
    }

    /// Go on for so many of its clocks.
    #[inline]
    pub fn step(&mut self, set: &Set, ends: Ends, mut left: f64) {
        let least = if self.hurries { HURRIES } else { 0.0 };
        while left > 0.0 {
            match self.part {
                Part::Over => return,
                Part::First => {
                    let comes = matches!(set.mode, Mode::Comes | Mode::Crosses);
                    if set.first == 0 {
                        // There is none, and one that was struck again is as far into the second as
                        // it was.
                        self.waves = [if comes { 0.0 } else { FULL }, FULL];
                        self.part = Part::Second;
                        continue;
                    }
                    // The quick ones slow down for the last eighth.
                    let slows = (1..4).contains(&set.first);
                    let bend = FULL * 0.875;
                    let (to, by) = if slows && self.at < bend {
                        (bend, FIRST[set.first])
                    } else if slows {
                        (FULL, 160.0)
                    } else {
                        (FULL, FIRST[set.first])
                    };
                    let there = self.rise(to, by.max(least), &mut left);
                    self.waves = [if comes { 0.0 } else { self.at }, self.at];
                    if there && to == FULL {
                        self.part = Part::Second;
                        self.at = 0.0;
                    }
                }
                Part::Second => {
                    let by = SECOND_PART[set.second];
                    let by = if by > 0.0 { by.max(least) } else { by };
                    let there = self.rise(FULL, by, &mut left);
                    if matches!(set.mode, Mode::Comes | Mode::Crosses) {
                        self.waves[0] = self.at;
                    }
                    if matches!(set.mode, Mode::Leaves | Mode::Crosses) {
                        self.waves[1] = FULL - self.at;
                    }
                    if there && self.hurries {
                        (self.part, self.hurries) = (Part::Out, false);
                    } else if there {
                        self.part = Part::Third;
                    }
                }
                Part::Third => {
                    let to = match set.last {
                        Last::Half | Last::SlowHalf => 128.0 * LEVEL,
                        Last::Quarter | Last::SlowQuarter => 64.0 * LEVEL,
                        Last::Never => 0.0,
                    };
                    let by = THIRD[set.third];
                    let there = by > 0.0 && self.fall(to, by, &mut left);
                    if by == 0.0 {
                        left = 0.0;
                    }
                    self.follow();
                    if there {
                        self.part = if self.at > 0.0 {
                            Part::Fourth
                        } else {
                            Part::Over
                        };
                    }
                }
                Part::Fourth => {
                    let is_low = self.at <= RINGS;
                    let slow = matches!(set.last, Last::SlowHalf | Last::SlowQuarter);
                    let by = match (is_low, ends.rings) {
                        (true, true) => 1.0,
                        (true, false) => LAST[usize::from(slow)] / 2.0,
                        _ => LAST[usize::from(slow)],
                    };
                    let to = if is_low { 0.0 } else { RINGS };
                    if self.fall(to, by, &mut left) && to == 0.0 {
                        self.part = Part::Over;
                    }
                    self.follow();
                }
                Part::Out => {
                    let rings = ends.rings && self.at <= RINGS;
                    let by = match (rings, ends.sustains) {
                        (true, _) => 1.0,
                        (_, true) => 16.0,
                        _ => 512.0,
                    };
                    let to = if ends.rings && !rings { RINGS } else { 0.0 };
                    if self.fall(to, by, &mut left) && to == 0.0 {
                        self.part = Part::Over;
                    }
                    self.waves = self.waves.map(|w| w.min(self.at));
                }
            }
        }
    }

    /// Both are as loud as the envelope, but one that has gone, which stays away.
    fn follow(&mut self) {
        self.waves[0] = self.at;
        if self.waves[1] > 0.0 {
            self.waves[1] = self.at;
        }
    }

    /// Up to `to` by so much a clock, and whether it is there. 0 is at once.
    fn rise(&mut self, to: f64, by: f64, left: &mut f64) -> bool {
        let needs = if by > 0.0 { (to - self.at) / by } else { 0.0 };
        if needs <= *left {
            *left -= needs;
            self.at = to;
            return true;
        }
        self.at += by * *left;
        *left = 0.0;
        false
    }

    fn fall(&mut self, to: f64, by: f64, left: &mut f64) -> bool {
        let needs = ((self.at - to) / by).max(0.0);
        if needs <= *left {
            *left -= needs;
            self.at = to.min(self.at);
            return true;
        }
        self.at -= by * *left;
        *left = 0.0;
        false
    }
}

/// How deep the vibrato is, and whether each note has it come in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Vibrato {
    Off,
    Narrow,
    Wide,
    Late,
}

/// How long it takes to come in, in samples. Nobody knows, and this is by ear: the patent has a tenth of a
/// second as an example.
const COMES: f64 = 0.4 * SECOND;

/// A quarter of a sine in eight steps of three bits, as many as the patent has. Which they are it does not say.
const QUARTER: [u32; 8] = [1, 2, 3, 4, 5, 6, 7, 7];

/// Ticks of the vibrato's clock in a [`BEAT`], and what its counter goes round after. The chip's own rate adds
/// 4 on each, which is a thirty-second of a turn.
pub const TICKS: f64 = 16.0;
pub const ROUND: u32 = 128;

/// What the vibrato multiplies a pitch by, where its counter is at `count`, `age` samples into the note.
///
/// `depth` is not the chip's, but made as it would: the number moves up so many bits, so each is twice as far, in
/// steps twice as coarse. At 6 they go more than an octave down.
///
/// **The chip has no multiplier**, so it adds a whole number, up to 7, to the ten bits that say how fast a note
/// goes in the lowest octave. That is less to a B than to a C, so from C to F it adds three quarters of it. The
/// jump from F to F sharp is the chip's own. One that comes in is cut off flat at as much as has come.
pub fn bend((vibrato, depth): (Vibrato, u32), count: u32, age: f64, hertz: f64) -> f64 {
    let place = count % ROUND / 4;
    let quarter = (place % 8) as usize;
    let full = QUARTER[if place & 8 == 0 { quarter } else { 7 - quarter }];
    let by = match vibrato {
        Vibrato::Off => return 1.0,
        Vibrato::Narrow => full >> 1,
        Vibrato::Wide => full,
        Vibrato::Late => full.min((age / COMES * 8.0) as u32),
    };
    // How far it is over the lowest C there is a name for, in octaves, from half way to the B under it.
    let over = wave::log2(hertz / 440.0) + 9.5 / 12.0;
    let over = over - over.floor();
    let by = by << depth.min(6);
    let by = if over < 0.5 {
        (by >> 1) + (by >> 2)
    } else {
        by
    };
    // An A is 749 of those a sample, and this pitch as many more or less as it is over it.
    let goes = 749.0 * wave::exp2(over - 9.5 / 12.0);
    let by = f64::from(by) / goes;
    if place < 16 { 1.0 + by } else { 1.0 - by }
}

/// What every other turn of the waves is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trick {
    None,
    /// Upside down.
    Over,
    /// From its end to its beginning.
    Back,
    BackOver,
}

/// Which turns of four a wave is heard in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turns {
    All,
    /// Every other one.
    Halves,
    /// The first.
    Quarter,
    /// The first two.
    Pair,
}

/// The two waves of a tone over all that they repeat after: where each is after every step, and how
/// far that is from where it was.
#[derive(Clone)]
pub struct Waves {
    pub at: [[f64; 2]; ALL],
    by: [[f64; 2]; ALL],
    edge: &'static [f64],
}

impl Waves {
    pub fn new(steps: &[[i8; 16]; 2], trick: Trick, turns: [Turns; 2]) -> Self {
        let mut at = [[0.0; 2]; ALL];
        let mut by = [[0.0; 2]; ALL];
        for w in 0..2 {
            let mut now: i32 = 0;
            for (i, (at, by)) in at.iter_mut().zip(&mut by).enumerate() {
                let (turn, step) = (i / 16, i % 16);
                let is_odd = turn % 2 == 1;
                let is_heard = match turns[w] {
                    Turns::All => true,
                    Turns::Halves => !is_odd,
                    Turns::Quarter => turn == 0,
                    Turns::Pair => turn < 2,
                };
                let goes_back = is_odd && matches!(trick, Trick::Back | Trick::BackOver);
                let is_over = is_odd && matches!(trick, Trick::Over | Trick::BackOver);
                let step = i32::from(steps[w][if goes_back { 15 - step } else { step }]);
                let was = now;
                if is_heard {
                    // It has six bits, and goes round past them.
                    now = (now + if is_over { -step } else { step } + 32).rem_euclid(64) - 32;
                }
                at[w] = f64::from(now);
                by[w] = f64::from(now - was);
            }
        }
        Self {
            at,
            by,
            edge: edge(),
        }
    }

    /// Both waves where a voice is `at` steps into them and goes `go` steps a sample, with nothing in
    /// them over what can be heard. It begins [`REACH`] samples before its first step.
    #[inline]
    pub fn read(&self, at: f64, go: f64) -> [f64; 2] {
        let reach = go * REACH;
        let first = ((at - reach).ceil() as i64).max(0);
        let last = (at + reach).floor() as i64;
        let place = |k: i64| k.rem_euclid(ALL as i64) as usize;
        let mut out = if first == 0 {
            [0.0; 2]
        } else {
            self.at[place(first - 1)]
        };
        // How far past an edge this is, in places of the table, and how much nearer the next is.
        let each = FINE / go;
        let mut past = (at - first as f64) * each + REACH * FINE;
        for k in first..=last {
            let by = self.by[place(k)];
            if by != [0.0; 2] {
                let i = past.max(0.0);
                let whole = (i as usize).min(self.edge.len() - 2);
                let (low, high) = (self.edge[whole], self.edge[whole + 1]);
                let up = low + (high - low) * (i - whole as f64);
                out[0] += by[0] * up;
                out[1] += by[1] * up;
            }
            past -= each;
        }
        out
    }
}

/// How many samples an edge takes on each side of its middle, and places in the table a sample.
pub const REACH: f64 = 8.0;
const FINE: f64 = 64.0;

/// A step from 0 to 1 with nothing in it that a sample cannot hold: a windowed sinc, added up.
fn edge() -> &'static [f64] {
    static EDGE: OnceLock<Vec<f64>> = OnceLock::new();
    EDGE.get_or_init(|| {
        // The highest it lets by, as a part of the samples a second.
        const HIGHEST: f64 = 0.43;
        let half = (REACH * FINE) as i64;
        let mut sum = 0.0;
        let mut all: Vec<f64> = (-half..half)
            .map(|i| {
                let x = (i as f64 + 0.5) / FINE;
                let turns = 2.0 * HIGHEST * x;
                let sinc = wave::sin(turns / 2.0) / (std::f64::consts::PI * turns);
                let part = x / REACH / 2.0;
                let window = 0.42 + 0.5 * wave::cos(part) + 0.08 * wave::cos(2.0 * part);
                sum += sinc * window;
                sum
            })
            .collect();
        all.insert(0, 0.0);
        all.iter().map(|v| v / sum).collect()
    })
}
