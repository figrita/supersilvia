// SPDX-License-Identifier: AGPL-3.0-or-later

//! What an organ has running inside: twelve shafts, and every pitch there is as so many times one of them.
//!
//! **On the Tonewheel a shaft is a shaft.** A motor of 20 turns a second drives twelve through a pair of gears each, and
//! the wheels on one have 2, 4, 8 teeth and so on, to 128. So the octaves of a note are to each other exactly as
//! they should be, and the notes of the scale are nearly: no gear has the twelfth root of two. The seven highest wheels have 192
//! teeth, on shafts that are a fourth up.
//!
//! **On the other two it is an oscillator**, in tune, and its octaves are it divided by two again and again,
//! which locks them together as well.

use super::BARS;
use crate::audio::engine::{SECOND, wave};
use std::sync::LazyLock;

/// How far over a key each drawbar sounds, in semitones.
pub const OVER: [i32; BARS] = [-12, 7, 0, 12, 19, 24, 28, 31, 36];

/// As many pitches as a keyboard of MIDI has keys.
pub const PITCHES: usize = 128;

/// The gears of each shaft from C up.
const GEARS: [(f64, f64); 12] = [
    (85.0, 104.0),
    (71.0, 82.0),
    (67.0, 73.0),
    (35.0, 36.0),
    (69.0, 67.0),
    (12.0, 11.0),
    (37.0, 32.0),
    (49.0, 40.0),
    (48.0, 37.0),
    (11.0, 8.0),
    (67.0, 46.0),
    (54.0, 35.0),
];
const MOTOR: f64 = 20.0;

/// The wheels the keys have, as MIDI counts: twelve more under them are the pedals'. A drawbar that would be past
/// either end sounds an octave nearer.
pub const WHEELS: [i32; 2] = [36, 114];
/// The same of the oscillators, to just under 8 kHz.
const DIVIDED: [i32; 2] = [12, 119];
/// Where the wheels of 192 teeth begin.
const FINEST: usize = 108;

/// One pitch: the shaft it is on, how many of it there are in a turn of that, and how often a second.
#[derive(Clone, Copy, Default)]
pub struct Pitch {
    pub shaft: usize,
    pub times: f64,
    pub hertz: f64,
}

/// The shafts of one kind of organ.
pub struct Shafts {
    /// How much of a turn each goes in a sample.
    pub goes: [f64; 12],
    pub pitches: [Pitch; PITCHES],
    ends: [i32; 2],
}

impl Shafts {
    fn new(hertz: [f64; 12], ends: [i32; 2], finest: usize) -> Self {
        let pitches = std::array::from_fn(|p| {
            // The lowest of a shaft is C at 16 Hz, the twelfth.
            let (shaft, times) = if p >= finest {
                ((p + 5) % 12, 192.0)
            } else {
                (p % 12, wave::exp2((p / 12) as f64 - 1.0))
            };
            Pitch {
                shaft,
                times,
                hertz: hertz[shaft] * times,
            }
        });
        Self {
            goes: hertz.map(|hertz| hertz / SECOND),
            pitches,
            ends,
        }
    }

    /// The pitch that each drawbar sounds on a key.
    pub fn of(&self, key: i32) -> [u8; BARS] {
        let [low, high] = self.ends;
        OVER.map(|over| {
            let p = key + over;
            let up = (low - p).max(0) + 11;
            let down = (p - high).max(0) + 11;
            (p + up / 12 * 12 - down / 12 * 12) as u8
        })
    }
}

/// How high a key is, in Hz.
pub fn hertz(key: i32) -> f64 {
    440.0 * wave::exp2(f64::from(key - 69) / 12.0)
}

pub static GEARED: LazyLock<Shafts> =
    LazyLock::new(|| Shafts::new(GEARS.map(|(a, b)| MOTOR * a / b), WHEELS, FINEST));
pub static EVEN: LazyLock<Shafts> = LazyLock::new(|| {
    let lowest = std::array::from_fn(|i| hertz(12 + i as i32));
    Shafts::new(lowest, DIVIDED, PITCHES)
});

/// How many samples a wave of [`Wave`] has, and how many of them there are: each with twice the overtones of
/// the one before.
const LONG: usize = 2048;
const TABLES: usize = 9;

/// The highest overtone, in Hz. What a vibrato adds to it is still under half the rate of a sound.
const HIGHEST: f64 = 20_000.0;

/// How many octaves are over a pitch, for [`Fit::new`].
pub fn octaves_over(hertz: f64) -> f64 {
    wave::log2(HIGHEST / hertz)
}

/// An oscillator's two waves, Tone at 0 and at 1, with as many overtones as there is room for at a pitch.
pub struct Wave(Vec<[f32; 2]>);

/// Which of its tables a pitch has: the fuller one, and how much of that there is over the one before it.
#[derive(Clone, Copy)]
pub struct Fit {
    table: usize,
    much: f64,
}

impl Fit {
    pub const EMPTY: Self = Self {
        table: 0,
        much: 0.0,
    };

    /// For a pitch with so many octaves over it up to the highest overtone there is.
    pub fn new(octaves: f64) -> Self {
        let x = octaves.clamp(0.0, (TABLES - 1) as f64);
        Self {
            table: x as usize,
            much: x - x.floor(),
        }
    }
}

impl Wave {
    /// Made of sines, each as loud as `loud` says of its number.
    fn new(loud: [fn(f64) -> f64; 2]) -> Self {
        let mut all = vec![[0.0; 2]; (LONG + 1) * TABLES];
        let mut now = vec![[0.0; 2]; LONG];
        let mut next = 1;
        // Each as loud as the others, with all its overtones.
        let even = loud.map(|loud| {
            let power: f64 = (1..=1 << (TABLES - 1))
                .map(|n| loud(f64::from(n)).powi(2))
                .sum();
            1.0 / power.sqrt()
        });
        for (table, to) in all.chunks_mut(LONG + 1).enumerate() {
            while next <= 1_usize << table {
                let n = next as f64;
                let each = [0, 1].map(|w| loud[w](n) * even[w]);
                for (i, v) in now.iter_mut().enumerate() {
                    let sine = wave::sin((i * next % LONG) as f64 / LONG as f64);
                    *v = [0, 1].map(|w| v[w] + each[w] * sine);
                }
                next += 1;
            }
            for (i, to) in to.iter_mut().enumerate() {
                *to = now[i % LONG].map(|v| v as f32);
            }
        }
        Self(all)
    }

    /// The wave where it is `turn` along, `reed` of the way to the brighter.
    #[inline]
    pub fn read(&self, turn: f64, fit: Fit, reed: f64) -> f64 {
        let at = (turn - turn.floor()) * LONG as f64;
        let i = (at as usize).min(LONG - 1);
        let t = at - i as f64;
        let of = |table: usize| {
            let from = table * (LONG + 1) + i;
            let [a, b] = [self.0[from], self.0[from + 1]];
            let [soft, bright] = [0, 1].map(|w| f64::from(a[w]) + f64::from(b[w] - a[w]) * t);
            soft + (bright - soft) * reed
        };
        let less = of(fit.table.saturating_sub(1));
        less + (of(fit.table) - less) * fit.much
    }
}

fn is_odd(n: f64) -> bool {
    n % 2.0 > 0.5
}

/// The Transistor: a square with its top off, and a brighter one that has a part of its even overtones too.
pub static TRANSISTOR: LazyLock<Wave> = LazyLock::new(|| {
    Wave::new([
        |n| (if is_odd(n) { 1.0 } else { 0.15 }) / n / (1.0 + (n / 1.8).powi(2)),
        |n| (if is_odd(n) { 1.0 } else { 0.6 }) / n / (1.0 + (n / 12.0).powi(2)),
    ])
});

/// The Combo: what is soft in it is hollow, and its reed is a narrow pulse, which is thin below and sharp above.
pub static ITALIAN: LazyLock<Wave> = LazyLock::new(|| {
    Wave::new([
        |n| (if is_odd(n) { 1.0 } else { 0.35 }) / n / (1.0 + (n / 3.5).powi(2)),
        |n| wave::sin(n * 0.09) / (1.0 + 1.0 / n) / (1.0 + n / 4.0) / (1.0 + (n / 24.0).powi(2)),
    ])
});
