// SPDX-License-Identifier: AGPL-3.0-or-later

//! What one voice of a Poly Mini sounds like: three oscillators and a noise, added up and driven into
//! the ladder, then the envelope that says how loud.
//!
//! **Its numbers are taken every 16 samples** and go in a straight line between. What is moved at
//! every sample is the envelope of its loudness, and pitch and filter where a modulation that is a
//! sound itself moves them.
//!
//! **Velocity is followed and not taken at the gate**: down a cable it comes over the 2 ms after it.

use super::super::hiss::Dice;
use super::super::ladder::{self, Rungs};
use super::super::tone::Shape;
use super::{
    CONTOUR, DRIFT, DRIVE, FILTER, FILTER_ATTACK, FILTER_DECAY, FILTER_SUSTAIN, GLIDE, HARD_FILTER,
    HARD_LOUD, LOUD, LOUD_ATTACK, LOUD_DECAY, LOUD_SUSTAIN, MIX_1, MOVED_BY, NOISE, NUMBERS, PLACE,
    RANGES, RESONANCE, TO_FILTER, TO_PITCH, TRACK, TUNE_1, TUNED, VOLUME, WAVES,
};
use crate::audio::engine::{EACH, In, Io, SECOND, Setup, Told, Unit, wave};
use crate::nodes::action::Edge;

/// How many samples its numbers are good for.
const EVERY: usize = 16;

/// How quiet a voice is when it is over: 90 dB down.
const OVER: f64 = 3e-5;

/// How quickly it goes out where Release is off, in seconds.
const OUT: f64 = 0.03;

/// What an oscillator that hears no keys is tuned to, 8 foot: middle C.
const FREE: f64 = 261.625_565;

/// How many octaves under its own pitch Lo is.
const LO: f64 = -7.0;

pub struct PolyMini {
    pitch: In,
    gate: In,
    velocity: In,
    cutoff: In,
    level: In,
    numbers: [In; NUMBERS.len()],
    /// Octaves from the note, and the wave.
    oscillators: [(f64, Shape); 3],
    third: Third,
    is_pink: bool,
    releases: bool,
    seed: u64,
}

/// How the third oscillator is used.
struct Third {
    /// It hears no keys.
    is_free: bool,
    /// It is at Lo, so it moves the others a few times a second.
    is_slow: bool,
}

/// One envelope, on its way up, down to Sustain, or out.
#[derive(Clone, Copy, Default)]
struct Shaped {
    stage: Stage,
    at: f64,
    /// How much of the way it goes in a sample, for each stage, and the seconds that is for.
    goes: [(f64, f64); 3],
    sustain: f64,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Stage {
    Up,
    Down,
    #[default]
    Out,
}

/// How far over 1 a rise is aimed, which bends it as a capacitor's does.
const AIM: f64 = 1.3;

impl Shaped {
    fn hear(&mut self, edge: Option<Edge>) {
        match edge {
            Some(Edge::Down) => self.stage = Stage::Up,
            Some(Edge::Up) => self.stage = Stage::Out,
            None => {}
        }
    }

    /// It has gone out, by itself where Sustain is 0, and takes another key to come back.
    #[inline]
    fn is_over(&self) -> bool {
        let falls = self.stage == Stage::Down && self.sustain == 0.0;
        (self.stage == Stage::Out || falls) && self.at < OVER
    }

    fn set(&mut self, [up, down, out]: [f64; 3], sustain: f64) {
        // A rise gets to 1 in its time, and a fall has a hundredth part left.
        let all = [up / 1.466, down / 4.605, out / 4.605];
        for (goes, seconds) in self.goes.iter_mut().zip(all) {
            if goes.0.to_bits() != seconds.to_bits() {
                *goes = (seconds, wave::toward(seconds));
            }
        }
        self.sustain = sustain.clamp(0.0, 1.0);
    }

    #[inline]
    fn step(&mut self) -> f64 {
        match self.stage {
            Stage::Up => {
                self.at += (AIM - self.at) * self.goes[0].1;
                if self.at >= 1.0 {
                    self.at = 1.0;
                    self.stage = Stage::Down;
                }
            }
            Stage::Down => self.at += (self.sustain - self.at) * self.goes[1].1,
            Stage::Out => self.at -= self.at * self.goes[2].1,
        }
        self.at
    }
}

/// A number on its way to where it is at the next look.
#[derive(Clone, Copy, Default)]
struct Line {
    now: f64,
    to: f64,
    by: f64,
}

impl Line {
    fn aim(&mut self, to: f64, is_new: bool) {
        let from = if is_new { to } else { self.to };
        *self = Self {
            now: from,
            to,
            by: (to - from) / EVERY as f64,
        };
    }

    #[inline]
    fn next(&mut self) -> f64 {
        let now = self.now;
        self.now += self.by;
        now
    }
}

#[derive(Clone)]
pub struct State {
    dice: Dice,
    /// How far off each oscillator and the filter of this voice are, −1 to 1, and where they have
    /// wandered to beside that.
    off: [f64; 4],
    strays: [f64; 4],
    /// Where each oscillator is in its turn.
    at: [f64; 3],
    pink: [f64; 2],
    rungs: Rungs,
    filter: Shaped,
    loud: Shaped,
    /// Samples to the next look at the numbers, and whether there was one since it was silent.
    left: usize,
    is_new: bool,
    /// The note in octaves over 1 Hz, where a glide has it. `None` before the first.
    note: Option<f64>,
    /// Each oscillator's part of a turn a sample.
    go: [Line; 3],
    mix: [Line; 4],
    gain: Line,
    tuned: Tuned,
    /// How much a modulation moves the pitch and the filter, in octaves, and how much is noise.
    moves: [f64; 3],
    /// What it moves them by where it is slow, or was a sample ago.
    moved: f64,
}

/// What the ladder is set to at the last look and at the next, and Cutoff in octaves with its
/// resonance for a modulation to start from.
#[derive(Clone, Copy, Default)]
struct Tuned {
    was: ladder::Set,
    to: ladder::Set,
    octaves: f64,
    resonance: f64,
}

impl PolyMini {
    pub fn new(s: &Setup<'_>) -> Self {
        let oscillators = std::array::from_fn(|i| {
            let octaves = match s.option(RANGES[i]) {
                "lo" => LO,
                "32" => -2.0,
                "16" => -1.0,
                "4" => 1.0,
                "2" => 2.0,
                _ => 0.0,
            };
            let shape = match s.option(WAVES[i]) {
                "shark" => Shape::Shark,
                "saw" => Shape::Saw,
                "square" => Shape::Square,
                "wide" => Shape::Pulse(0.3),
                "narrow" => Shape::Pulse(0.12),
                _ => Shape::Triangle,
            };
            (octaves, shape)
        });
        Self {
            pitch: s.input("pitch"),
            gate: s.input("gate"),
            velocity: s.input("velocity"),
            cutoff: s.input("cutoff"),
            level: s.input("level"),
            numbers: std::array::from_fn(|i| s.hidden(i)),
            oscillators,
            third: Third {
                is_free: s.option("keys3") == "off",
                is_slow: s.option(RANGES[2]) == "lo",
            },
            is_pink: s.option("color") == "pink",
            releases: s.option("release") == "on",
            seed: u64::from(s.id().0),
        }
    }

    /// Take the numbers for the next [`EVERY`] samples.
    fn look(&self, s: &mut State, io: &Io<'_>) {
        let get = |i: usize| io.get(self.numbers[i]);
        let is_new = std::mem::take(&mut s.is_new);
        s.left = EVERY;
        let out = |fall: f64| if self.releases { fall } else { OUT };
        s.filter.set(
            [
                get(FILTER_ATTACK),
                get(FILTER_DECAY),
                out(get(FILTER_DECAY)),
            ],
            get(FILTER_SUSTAIN),
        );
        s.loud.set(
            [get(LOUD_ATTACK), get(LOUD_DECAY), out(get(LOUD_DECAY))],
            get(LOUD_SUSTAIN),
        );

        // A voice's parts are each a little off, and wander about there for as long as it sounds.
        for stray in &mut s.strays {
            *stray += (s.dice.roll() - *stray) * 0.004;
        }
        let drift = get(DRIFT);
        let strays: [f64; 4] = std::array::from_fn(|i| (s.off[i] + 6.0 * s.strays[i]) * drift);

        let to = wave::log2(io.get(self.pitch).clamp(1.0, 24_000.0));
        let glide = get(GLIDE);
        let note = match s.note {
            Some(from) if glide > 0.0 => {
                let part = 1.0 - wave::exp(-(EVERY as f64) * 4.605 / (glide * SECOND));
                from + (to - from) * part
            }
            _ => to,
        };
        s.note = Some(note);

        s.moves = [
            get(TO_PITCH) / 12.0,
            get(TO_FILTER),
            get(MOVED_BY).clamp(0.0, 1.0),
        ];
        let is_slow = self.third.is_slow && s.moves[2] == 0.0;
        if is_slow {
            s.moved = self.oscillators[2].1.at(s.at[2], 0.0);
        }
        for (i, stray) in strays[..3].iter().enumerate() {
            let is_free = i == 2 && self.third.is_free;
            let from = if is_free { wave::log2(FREE) } else { note };
            // About ten cents at the most, each way.
            let mut octaves = from
                + self.oscillators[i].0
                + (get(TUNE_1 + i) + 0.07 * stray.clamp(-1.5, 1.5)) / 12.0;
            // The one that moves the others does not move itself.
            if is_slow && i < 2 {
                octaves += s.moved * s.moves[0];
            }
            s.go[i].aim((wave::exp2(octaves) / SECOND).min(0.45), is_new);
        }
        for i in 0..4 {
            s.mix[i].aim(get(MIX_1 + i), is_new);
        }
        debug_assert_eq!(MIX_1 + 3, NOISE);

        let velocity = io.get(self.velocity).clamp(0.0, 1.0);
        let softer = |by: f64| 1.0 - by * (1.0 - velocity);
        let mut octaves = wave::log2(get(TUNED).max(1.0))
            + io.get(self.cutoff)
            + get(CONTOUR) * s.filter.at * softer(get(HARD_FILTER))
            + get(TRACK) * (note - wave::log2(FREE))
            + 0.08 * strays[3];
        if is_slow {
            octaves += s.moved * s.moves[1];
        }
        let resonance = get(RESONANCE);
        let to = ladder::Set::new(wave::exp2(octaves), resonance);
        let was = if is_new { to } else { s.tuned.to };
        s.tuned = Tuned {
            was,
            to,
            octaves,
            resonance,
        };
        let loud = softer(get(HARD_LOUD));
        s.gain.aim(loud * loud * get(VOLUME), is_new);
    }
}

impl Unit for PolyMini {
    type State = State;

    fn start(&self) -> State {
        self.start_voice(0)
    }

    fn start_voice(&self, voice: usize) -> State {
        let mut dice = Dice::new(self.seed + ((voice as u64) << 32));
        // The first few of a seed are alike.
        for _ in 0..8 {
            dice.roll();
        }
        State {
            off: std::array::from_fn(|_| dice.roll()),
            // Three that began together would be one loud one.
            at: std::array::from_fn(|_| dice.roll() * 0.5 + 0.5),
            dice,
            strays: [0.0; 4],
            pink: [0.0; 2],
            rungs: Rungs::default(),
            filter: Shaped::default(),
            loud: Shaped::default(),
            left: 0,
            is_new: true,
            note: None,
            go: Default::default(),
            mix: Default::default(),
            gain: Line::default(),
            tuned: Tuned::default(),
            moves: [0.0; 3],
            moved: 0.0,
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        if io.may_be_pressed() {
            let edge = io.edge(self.gate);
            s.filter.hear(edge);
            s.loud.hear(edge);
        }
        if s.loud.is_over() {
            s.loud = Shaped::default();
            s.is_new = true;
            s.left = 0;
            return 0.0;
        }
        if s.is_new {
            // What was left in it from the note before.
            s.rungs = Rungs::default();
            s.filter.at = 0.0;
        }
        if s.left == 0 {
            self.look(s, io);
        }
        let part = (EVERY - s.left) as f64 / EVERY as f64;
        s.left -= 1;

        let white = s.dice.roll();
        let noise = if self.is_pink {
            let [a, b] = &mut s.pink;
            *a = 0.985 * *a + white * 0.12;
            *b = 0.75 * *b + white * 0.35;
            (*a + *b + white * 0.15) * 0.8
        } else {
            white
        };
        let is_slow = self.third.is_slow && s.moves[2] == 0.0;
        let bends = !is_slow && s.moves[0] > 0.0;
        let by = if bends {
            wave::exp2(s.moved * s.moves[0])
        } else {
            1.0
        };
        let mut sum = noise * s.mix[3].next() * 0.7;
        let mut last = 0.0;
        for i in 0..3 {
            let mut go = s.go[i].next();
            if bends && i < 2 {
                go = (go * by).min(0.45);
            }
            let loud = s.mix[i].next();
            if loud > 0.0 || i == 2 {
                last = self.oscillators[i].1.at(s.at[i], go);
                sum += last * loud;
            }
            let next = s.at[i] + go;
            s.at[i] = next - next.floor();
        }
        if !is_slow {
            s.moved = last + (noise - last) * s.moves[2];
        }
        let set = if !is_slow && s.moves[1] > 0.0 {
            let at = s.tuned.octaves + s.moved * s.moves[1];
            ladder::Set::new(wave::exp2(at), s.tuned.resonance)
        } else {
            s.tuned.was.toward(s.tuned.to, part)
        };
        // A tenth of what the ladder bends at, up to five times it.
        let drive = io.get(self.numbers[DRIVE]);
        let push = 0.12 + 1.6 * drive * drive;
        let sound = s.rungs.step(set, sum * push) / (0.25 + 1.1 * push);
        s.filter.step();
        let loud = s.loud.step() * s.gain.next();
        // The amplifier bends what is over full, so no Resonance is louder than that.
        let sound = sound / (1.0 + sound * sound * 0.4).sqrt();
        sound * loud * io.get(self.level)
    }

    fn tells(&self, s: &State) -> Option<Told> {
        let mut each = [0.0; EACH];
        if !s.loud.is_over() {
            each[LOUD] = s.loud.at as f32;
            each[FILTER] = s.filter.at as f32;
            let place = (s.tuned.octaves - wave::log2(20.0)) / wave::log2(1000.0);
            each[PLACE] = place.clamp(0.001, 1.0) as f32;
        }
        Some(Told {
            each: Some(each),
            ..Told::default()
        })
    }
}
