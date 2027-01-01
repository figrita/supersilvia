// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a Drawbar Organ sounds like: nine contacts under every key, each letting one of the [`pitches`]
//! through that are running all the time.
//!
//! **A pitch is worked out once**, however many notes have it: what every contact lets through of it is added up
//! first. A note that is bent off its key has pitches of its own for as long, and slides back into the others after.

use super::pitches::{
    EVEN, Fit, GEARED, ITALIAN, PITCHES, Pitch, Shafts, TRANSISTOR, WHEELS, Wave,
};
use super::scanner::{Scanner, Setting};
use super::{BARS, COMBO, KEYS, TONEWHEEL, TYPES, pitches};
use crate::audio::engine::{In, Io, SECOND, Setup, Unit, VOICES, wave};
use crate::nodes::action::Edge;
use crate::nodes::sound::filter::Tuned;
use crate::nodes::sound::line::Round;

/// One drawbar all the way out under one key.
const FULL: f64 = 0.2;

/// How long a pitch that goes to another in a line may take to get there, in samples: a key waits so long for it.
const SETTLES: u16 = 120;

/// What is left of it a sample later, of how far a note that was bent is from the others. It is back in a tenth of a second.
const BACK: f64 = 0.999;
/// A bend that is none.
const STRAIGHT: f64 = 3e-5;

/// How much more each key that has a contact down takes from all that are on one drawbar.
const GIVES: f64 = 0.06;

/// What the two percussions are made of: the drawbars 4 and 2 2/3.
const KNOCKS: [usize; 2] = [3, 4];

/// How far the vibrato of each Type goes, as a part of the pitch, and how quick the Transistor's is.
const SWAYS: [f64; 3] = [0.0, 0.009, 0.011];
const SWAY: f64 = 6.6;

pub struct Organ {
    /// Pitch, gate and level: what there may be one of for each note.
    played: [In; 3],
    bars: [In; BARS],
    tone: In,
    rate: In,
    kind: usize,
    setting: Setting,
    is_swaying: bool,
    /// How loud each of [`KNOCKS`] is, and what is left of it a sample later.
    knocks: [f64; 2],
    falls: f64,
    /// What goes somewhere else goes there by this much a sample.
    quick: f64,
    shafts: [&'static Shafts; 3],
    waves: [&'static Wave; 2],
    over: &'static [f64; PITCHES],
    nose: Tuned,
}

/// How many octaves are over each pitch.
static OVER: std::sync::LazyLock<[f64; PITCHES]> =
    std::sync::LazyLock::new(|| EVEN.pitches.map(|pitch| pitches::octaves_over(pitch.hertz)));

/// A key and its contacts.
#[derive(Clone, Copy)]
struct Key {
    is_down: bool,
    /// Samples since it was struck, up to when it knows its pitch.
    age: u16,
    is_set: bool,
    /// The pitch it came with a sample ago, in Hz, and one over that of its key.
    hertz: f64,
    per: f64,
    bend: f64,
    /// The pitches under its contacts, on wheels and on oscillators.
    at: [[u8; BARS]; 2],
    /// How far each contact is closed, and for how many samples it stays as it is.
    shut: [f64; BARS],
    waits: [u16; BARS],
    /// How far each is ahead of the pitch it is one of, in turns, by having been bent.
    ahead: [f64; BARS],
    is_bent: bool,
    /// While it is bent, which table each of its pitches has, and how much there is of each, on oscillators.
    fits: [Fit; BARS],
    there: [f64; BARS],
}

impl Key {
    const UP: Self = Self {
        is_down: false,
        age: 0,
        is_set: false,
        hertz: 0.0,
        per: 0.0,
        bend: 0.0,
        at: [[0; BARS]; 2],
        shut: [0.0; BARS],
        waits: [0; BARS],
        ahead: [0.0; BARS],
        is_bent: false,
        fits: [Fit::EMPTY; BARS],
        there: [1.0; BARS],
    };

    fn is_over(&self) -> bool {
        !self.is_down && self.shut == [0.0; BARS]
    }

    /// It is for this pitch.
    fn set(&mut self, hertz: f64) {
        let key = (69.0 + 12.0 * wave::log2(hertz / 440.0)).round();
        let key = key.clamp(0.0, 127.0) as i32;
        self.at = [&GEARED, &EVEN].map(|shafts| shafts.of(key));
        self.per = 1.0 / pitches::hertz(key);
        self.is_set = true;
    }
}

/// The two keys a voice has, so that one it has let go of may still be on its way up, and which is its own.
#[derive(Clone, Copy)]
struct Pair {
    keys: [Key; 2],
    own: usize,
}

#[derive(Clone)]
pub struct State {
    pairs: [Pair; VOICES],
    many: usize,
    /// How many keys are down, and how many ever were.
    held: u32,
    struck: u32,
    /// Where each shaft is, in turns.
    turns: [f64; 12],
    /// How much there is of each Type, and of each vibrato.
    shares: [f64; 3],
    sway: f64,
    round: Round,
    /// The drawbars as they were last seen and how loud each is by that, and the same of Tone and how much a contact
    /// closes in a sample.
    set: [f64; BARS],
    loud: [f64; BARS],
    tone: f64,
    closes: f64,
    knocks: [f64; 2],
    /// The percussion, and what is heard of it, which is a moment behind.
    hit: f64,
    heard: f64,
    scanner: Scanner,
    nose: [f64; 2],
}

/// How loud a drawbar is: 3 dB a step, and the first one from nothing.
fn pulled(out: f64) -> f64 {
    let out = out.clamp(0.0, 8.0);
    if out < 1.0 {
        out * wave::exp2(-3.5)
    } else {
        wave::exp2((out - 8.0) * 0.5)
    }
}

/// From 0 to 1 with no corner at either end.
#[inline]
fn eased(t: f64) -> f64 {
    if t >= 1.0 {
        return 1.0;
    }
    t * t * (3.0 - 2.0 * t)
}

/// Which of what is cabled in a voice has.
fn whose(v: usize, many: usize) -> (usize, usize) {
    if v < many { (v, many) } else { (0, 1) }
}

impl Organ {
    pub fn new(s: &Setup<'_>) -> Self {
        let kind = s.option("type");
        let loud = if s.option("strength") == "soft" {
            0.5
        } else {
            1.0
        };
        let long = if s.option("decay") == "slow" {
            4.0
        } else {
            1.0
        };
        Self {
            played: ["pitch", "gate", "level"].map(|key| s.input(key)),
            bars: KEYS.map(|key| s.input(key)),
            tone: s.input("tone"),
            rate: s.hidden(0),
            kind: TYPES.iter().position(|(k, _)| *k == kind).unwrap_or(0),
            setting: Setting::of(s.option("scanner")),
            is_swaying: s.option("vibrato") == crate::nodes::ON,
            knocks: match s.option("percussion") {
                "second" => [loud, 0.0],
                "third" => [0.0, loud],
                _ => [0.0; 2],
            },
            // To a thousandth, which is nearly the tenth halving.
            falls: wave::exp2(-9.965_784_284_662_087 / (long * SECOND)),
            quick: wave::toward(0.006),
            shafts: [&GEARED, &EVEN, &EVEN],
            waves: [&TRANSISTOR, &ITALIAN],
            over: &OVER,
            nose: Tuned::new(2100.0, 0.8),
        }
    }

    /// What every key does at this sample.
    fn hear(&self, s: &mut State, io: &Io<'_>, many: usize) {
        for v in 0..many {
            let edge = io.voice_edge(self.played[1], (v, many));
            let pair = &mut s.pairs[v];
            match edge {
                Some(Edge::Down) => {
                    if pair.keys[pair.own].is_down {
                        pair.keys[pair.own].is_down = false;
                        s.held -= 1;
                    }
                    if s.held == 0 {
                        s.hit = 1.0;
                    }
                    s.held += 1;
                    s.struck = s.struck.wrapping_add(1);
                    if !pair.keys[pair.own].is_over() {
                        pair.own = 1 - pair.own;
                    }
                    pair.keys[pair.own] = Key {
                        is_down: true,
                        waits: self.apart(s.struck, s.tone),
                        ..Key::UP
                    };
                }
                Some(Edge::Up) => s.let_go(v),
                None => {}
            }
        }
    }

    /// How many samples after the key each of its contacts meets: a little by itself, and more on a worn one.
    fn apart(&self, struck: u32, tone: f64) -> [u16; BARS] {
        let most = if self.kind == TONEWHEEL {
            20.0 + 130.0 * tone.clamp(0.0, 1.0)
        } else {
            12.0
        };
        std::array::from_fn(|i| {
            let n = struck.wrapping_mul(0x9e37_79b9) ^ (i as u32 + 1).wrapping_mul(0x85eb_ca6b);
            let n = (n ^ (n >> 15)).wrapping_mul(0xc2b2_ae35);
            (f64::from(n >> 16) / 65_536.0 * most) as u16
        })
    }

    /// The numbers that stand still most of the time.
    fn look(&self, s: &mut State, io: &Io<'_>) {
        for (i, bar) in self.bars.iter().enumerate() {
            let now = io.get(*bar);
            if now.to_bits() != s.set[i].to_bits() {
                (s.set[i], s.loud[i]) = (now, pulled(now));
            }
        }
        let tone = io.get(self.tone).clamp(0.0, 1.0);
        if tone.to_bits() != s.tone.to_bits() {
            s.tone = tone;
        }
        // From 5 ms to a sixth of one on wheels, whose click is this. The others close alike whatever Tone is.
        let long = if self.kind == TONEWHEEL {
            5.0 * wave::exp2(-5.0 * tone)
        } else {
            1.5
        };
        s.closes = 1.0 / (long * 0.001 * SECOND);
    }

    /// A key is so far off its pitch, as a part of it.
    fn bend(&self, key: &mut Key, bend: f64) {
        key.bend = bend;
        let up = wave::log2(1.0 + bend);
        for (i, p) in key.at[1].into_iter().enumerate() {
            let hertz = EVEN.pitches[usize::from(p)].hertz * (1.0 + bend);
            // Nothing that would come back as another pitch.
            key.there[i] = ((21_000.0 - hertz) * 0.001).clamp(0.0, 1.0);
            key.fits[i] = Fit::new(self.over[usize::from(p)] - up);
        }
    }

    /// Move a key and its contacts on by a sample.
    fn press(&self, key: &mut Key, hertz: Option<f64>, closes: f64) {
        if let Some(hertz) = hertz {
            let hertz = hertz.clamp(1.0, 20_000.0);
            if !key.is_set {
                key.age += 1;
                if hertz.to_bits() == key.hertz.to_bits() || key.age > SETTLES {
                    key.set(hertz);
                }
                key.hertz = hertz;
                if !key.is_set {
                    return;
                }
            }
            let bend = hertz * key.per - 1.0;
            let bend = if bend.abs() < STRAIGHT { 0.0 } else { bend };
            if bend.to_bits() != key.bend.to_bits() {
                self.bend(key, bend);
            }
        }
        for (shut, waits) in key.shut.iter_mut().zip(&mut key.waits) {
            if *waits > 0 {
                *waits -= 1;
            } else if key.is_down {
                *shut = (*shut + closes).min(1.0);
            } else {
                *shut = (*shut - closes).max(0.0);
            }
        }
        if key.bend == 0.0 && !key.is_bent {
            return;
        }
        let of = usize::from(self.kind != TONEWHEEL);
        key.is_bent = key.bend != 0.0;
        for (ahead, p) in key.ahead.iter_mut().zip(key.at[of]) {
            if key.bend == 0.0 {
                *ahead *= BACK;
                if ahead.abs() < 1e-6 {
                    *ahead = 0.0;
                }
                key.is_bent |= *ahead != 0.0;
            } else {
                let hertz = self.shafts[self.kind].pitches[usize::from(p)].hertz;
                *ahead += hertz * key.bend / SECOND;
                *ahead -= ahead.round();
            }
        }
    }

    /// All that one Type gives at this sample.
    fn sing(&self, s: &State, kind: usize, each: &[f64; VOICES]) -> f64 {
        let is_wheels = kind == TONEWHEEL;
        let of = usize::from(!is_wheels);
        let keys = || {
            let pairs = s.pairs.iter().zip(each);
            let keys = pairs.flat_map(|(pair, loud)| pair.keys.iter().map(move |key| (key, *loud)));
            keys.filter(|(key, _)| key.is_set && !key.is_over())
        };
        // The contacts of one drawbar are wired together, so each that closes takes a little of the others.
        let mut bars = s.loud;
        if is_wheels {
            for (i, bar) in bars.iter_mut().enumerate() {
                let down: f64 = keys().map(|(key, _)| eased(key.shut[i])).sum();
                *bar *= (1.0 + GIVES) / (1.0 + GIVES * down);
            }
        }
        for (knock, i) in s.knocks.iter().zip(KNOCKS) {
            bars[i] += knock * s.heard;
        }
        let mut all = [0.0; PITCHES];
        let mut sum = 0.0;
        for (key, loud) in keys() {
            for (i, bar) in bars.iter().enumerate() {
                let much = eased(key.shut[i]) * bar * loud;
                if much == 0.0 {
                    continue;
                }
                let p = usize::from(key.at[of][i]);
                if !key.is_bent {
                    all[p] += much;
                    continue;
                }
                let pitch = &self.shafts[kind].pitches[p];
                sum += much * key.there[i] * self.wave(s, kind, pitch, key.ahead[i], key.fits[i]);
            }
        }
        if is_wheels {
            // What the next wheels to one pick up of it.
            let leaks = 0.05 * s.tone * s.tone;
            let [low, high] = WHEELS.map(|p| p as usize);
            let mut before = 0.0;
            for p in low..=high {
                let here = all[p];
                let after = if p < high { all[p + 1] } else { 0.0 };
                let much = here + leaks * (before + after);
                before = here;
                if much != 0.0 {
                    let pitch = &self.shafts[kind].pitches[p];
                    sum += much * self.wave(s, kind, pitch, 0.0, Fit::EMPTY);
                }
            }
            return sum;
        }
        for (p, much) in all.iter().enumerate().filter(|(_, much)| **much != 0.0) {
            let pitch = &self.shafts[kind].pitches[p];
            sum += much * self.wave(s, kind, pitch, 0.0, Fit::new(self.over[p]));
        }
        sum
    }

    #[inline]
    fn wave(&self, s: &State, kind: usize, pitch: &Pitch, ahead: f64, fit: Fit) -> f64 {
        let turn = s.turns[pitch.shaft] * pitch.times + ahead;
        if kind == TONEWHEEL {
            let sine = wave::sin(turn);
            // A worn wheel is not quite round.
            sine + 0.06 * s.tone * s.tone * (sine * sine - 0.5)
        } else {
            self.waves[kind - 1].read(turn, fit, s.tone)
        }
    }
}

impl State {
    fn let_go(&mut self, v: usize) {
        let pair = &mut self.pairs[v];
        let key = &mut pair.keys[pair.own];
        if key.is_down {
            key.is_down = false;
            key.waits = key.waits.map(|waits| waits / 2);
            self.held -= 1;
        }
    }
}

impl Unit for Organ {
    type State = State;

    fn start(&self) -> State {
        State {
            pairs: [Pair {
                keys: [Key::UP; 2],
                own: 0,
            }; VOICES],
            many: 0,
            held: 0,
            struck: 0,
            turns: [0.0; 12],
            shares: std::array::from_fn(|kind| f64::from(u8::from(kind == self.kind))),
            sway: 0.0,
            round: Round::default(),
            set: [0.0; BARS],
            loud: [0.0; BARS],
            tone: 0.0,
            closes: 0.0,
            knocks: self.knocks,
            hit: 0.0,
            heard: 0.0,
            scanner: Scanner::new(self.setting),
            nose: [0.0; 2],
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        let many = io.widest(&self.played).min(VOICES);
        if many != s.many {
            (many..VOICES).for_each(|v| s.let_go(v));
            s.many = many;
        }
        self.look(s, io);
        if io.may_be_pressed() {
            self.hear(s, io, many);
        }
        let goes = |now: &mut f64, to: f64| {
            *now += (to - *now) * self.quick;
            if (to - *now).abs() < 1e-6 {
                *now = to;
            }
        };
        for (kind, share) in s.shares.iter_mut().enumerate() {
            goes(share, f64::from(u8::from(kind == self.kind)));
        }
        for (now, to) in s.knocks.iter_mut().zip(self.knocks) {
            goes(now, to);
        }
        let sways = if self.is_swaying {
            SWAYS[self.kind]
        } else {
            0.0
        };
        goes(&mut s.sway, sways);
        s.hit *= self.falls;
        s.heard += (s.hit - s.heard) * 0.05;

        let [pitch, _, level] = self.played;
        // A list at Level is how loud each note is. Anything else is how loud it all is.
        let is_each = io.is_several(level);
        let mut each = [1.0; VOICES];
        let mut is_any = false;
        for (v, pair) in s.pairs.iter_mut().enumerate() {
            let of = whose(v, many);
            if is_each {
                each[v] = io.voice(level, of);
            }
            for key in pair.keys.iter_mut().filter(|key| !key.is_over()) {
                is_any = true;
                let hertz = key.is_down.then(|| io.voice(pitch, of));
                self.press(key, hertz, s.closes);
            }
        }

        let hertz = if self.kind == COMBO {
            io.get(self.rate)
        } else {
            SWAY
        };
        let sway = 1.0 + s.sway * wave::sin(s.round.turns(hertz));
        for (turn, goes) in s.turns.iter_mut().zip(self.shafts[self.kind].goes) {
            *turn += goes * sway;
            *turn -= turn.floor();
        }

        let mut x = [0.0; 3];
        if is_any {
            for (kind, x) in x.iter_mut().enumerate() {
                if s.shares[kind] > 0.0 {
                    *x = self.sing(s, kind, &each) * s.shares[kind] * FULL;
                }
            }
        }
        // What is sharp in the Combo is a filter of its own, whatever key it is.
        x[COMBO] += self.nose.step(&mut s.nose, x[COMBO]).1 * 0.7;
        let out = s.scanner.step(&self.setting, x[TONEWHEEL]) + x[1] + x[COMBO];
        if is_each { out } else { out * io.get(level) }
    }
}
