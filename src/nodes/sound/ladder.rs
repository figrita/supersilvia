// SPDX-License-Identifier: AGPL-3.0-or-later

//! The ladder: four gentle low passes one after another, with their end fed back against their
//! beginning, which is the filter of Robert Moog's synthesizers (US patent 3,475,623, 1969).
//!
//! Each rung bends what is loud as a pair of transistors does. That is what thickens a sound that
//! is driven into it, and what holds it still where it sings by itself.
//!
//! The four are solved together at every sample, by the trapezoid rule with the feedback in the
//! same sample (Vadim Zavalishin, *The Art of VA Filter Design*, 2012). So it is in tune as high
//! as it goes, and no Cutoff makes it run away however quickly it moves. A rung is bent by what
//! was on it half a sample before, which leaves straight lines to solve.

use crate::audio::engine::{SECOND, wave};

/// How loud a sound is at the rungs, against how loud it is outside: so that the ladder sings as
/// loud as a Tone begins.
const DRIVE: f64 = 2.0;

/// The highest Cutoff, in Hz.
const HIGHEST: f64 = 22_000.0;

/// So quiet that it is silence. A tail that goes on halving under it is many times slower to work out
/// than a sound.
const SILENCE: f64 = 1e-18;

/// What a filter holds, and nothing where that is silence.
#[inline]
pub fn hushed(v: f64) -> f64 {
    if v.abs() < SILENCE { 0.0 } else { v }
}

/// What the rungs hold.
#[derive(Clone, Copy, Default)]
pub struct Rungs([f64; 4]);

/// How the ladder is set.
#[derive(Clone, Copy, Default)]
pub struct Set {
    /// How far a rung goes toward the one before it in half a sample.
    go: f64,
    /// How much of the end is fed back. The ladder sings by itself from 4 on.
    back: f64,
}

/// How much of the end is fed back for a `resonance`.
fn fed_back(resonance: f64) -> f64 {
    let loud = resonance.clamp(0.25, 30.0);
    (4.0 * loud - 1.0) / (1.0 + loud) * (1.0 + loud / 300.0)
}

/// How loud what is `octaves` over Cutoff comes out, where 1 is what is far under it: the curve of a
/// quiet sound.
pub fn loudness(octaves: f64, resonance: f64) -> f64 {
    let back = fed_back(resonance).min(3.98);
    // (1 + ix) to the fourth, by squaring twice.
    let x = wave::exp2(octaves);
    let (a, b) = (1.0 - x * x, 2.0 * x);
    let (a, b) = (a * a - b * b + back, 2.0 * a * b);
    (1.0 + back) / a.hypot(b)
}

impl Set {
    /// `resonance` is how loud Cutoff comes out beside what is far under it, as it is in the other
    /// filters, and a tenth more fed back by the time it is 30, where the ladder sings.
    pub fn new(cutoff: f64, resonance: f64) -> Self {
        let back = fed_back(resonance);
        // Its own singing bends the rungs, which holds them back by up to 20 cents, and less high up
        // where the bend is half a sample old.
        let sings = (1.0 - 4.0 / back).max(0.0);
        let cutoff = cutoff.clamp(20.0, HIGHEST);
        let cutoff = cutoff * (1.0 + 0.23 * sings * (1.0 - cutoff / 6000.0).max(0.0));
        let turn = cutoff / SECOND / 2.0;
        Self {
            go: wave::sin(turn) / wave::cos(turn),
            back,
        }
    }

    /// `part` of the way from this to `to`.
    #[inline]
    pub fn toward(self, to: Self, part: f64) -> Self {
        Self {
            go: self.go + (to.go - self.go) * part,
            back: self.back + (to.back - self.back) * part,
        }
    }
}

/// How much of `v` a pair of transistors lets through: all of it where it is quiet, and never more
/// than about 1 in all.
#[inline]
fn bent(v: f64) -> f64 {
    1.0 / (1.0 + v * v * (2.0 / 3.0)).sqrt()
}

impl Rungs {
    /// The next sample.
    #[inline]
    pub fn step(&mut self, by: Set, x: f64) -> f64 {
        let s = &mut self.0;
        let (go, back) = (by.go, by.back);
        // Something to start from where it sings and nothing comes in.
        let x = if back > 4.0 { x + 1e-6 } else { x };
        let x = x * DRIVE;
        let gives = [x - back * s[3], s[0], s[1], s[2], s[3]].map(bent);
        // What each rung will hold, as `a` times what the ladder begins with, and `b` more.
        let (mut a, mut b) = (1.0, 0.0);
        let mut line = [(0.0, 0.0); 4];
        for i in 0..4 {
            let whole = 1.0 / (1.0 + go * gives[i + 1]);
            a *= go * gives[i] * whole;
            b = (b * go * gives[i] + s[i]) * whole;
            line[i] = (a, b);
        }
        let first = (x - back * b) / (1.0 + back * a);
        for (held, (a, b)) in s.iter_mut().zip(line) {
            *held = hushed(2.0 * (a * first + b) - *held);
        }
        (a * first + b) * (1.0 + back) / DRIVE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What was in it goes, to nothing at all and not to ever less.
    #[test]
    fn it_falls_silent() {
        for (cutoff, resonance) in [(100.0, 0.707), (1000.0, 5.0), (10_000.0, 0.707)] {
            let (mut rungs, set) = (Rungs::default(), Set::new(cutoff, resonance));
            for i in 0..4800 {
                rungs.step(set, wave::sin(f64::from(i) / 100.0));
            }
            for _ in 0..240_000 {
                rungs.step(set, 0.0);
            }
            assert_eq!(rungs.0, [0.0; 4], "{cutoff} {resonance}");
        }
    }
}
