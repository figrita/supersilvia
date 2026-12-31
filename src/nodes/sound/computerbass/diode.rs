// SPDX-License-Identifier: AGPL-3.0-or-later

//! The diode ladder: four low passes one on the other, with nothing between them to keep them apart,
//! so each loads the one before it. That is what sets it apart from the
//! [`ladder`](super::super::ladder), whose rungs stand alone.
//!
//! **Published**, by Tim Stinchcombe, *Analysis of the Moog Transistor Ladder and Derivative Filters*
//! and his pages on the diode ladder:
//!
//! - With the capacitor at the foot half of the others, the ladder is
//!   `1 / (s⁴ + 6.727 s³ + 14.142 s² + 9.514 s + 1)`, the numbers being 2^(11/4), 10√2 and 2^(13/4). Its
//!   slope comes to 24 dB an octave in the end, but bends into it so slowly that it is often called
//!   18.
//! - It would sing at 2^¼ of that `s`, where the ladder lets a seventeenth through. The full
//!   Resonance feeds back 18.7 times.
//! - The capacitors that couple the stages are high passes, in the loop and after it, with their corners
//!   between 0.7 and 92 Hz ([`IN_LOOP`], [`BEFORE`], [`AFTER`]). They thin the bass as Resonance comes
//!   up, hold the resonance of a low Cutoff back, and make a second, slight one near 10 Hz.
//!
//! **Chosen here**: that Cutoff is where it resonates; how the high passes are shared out between
//! before the ladder and after it, which only what bends can tell; how loud a sound is at the
//! diodes; and [`held`], which keeps the loop just under singing at a high Cutoff. His numbers alone
//! would sing from about 2 kHz up, and the machine does not.
//!
//! Each pair of diodes bends as a hyperbolic tangent. The four and the high passes round them are solved
//! together at every sample by the trapezoid rule, with the feedback in the same sample. How much each
//! pair bends is what was on it a sample before, which leaves straight lines to solve; and as a pair
//! only ever lets less through than a straight one, no setting makes it run away.

use super::super::ladder::hushed;
use crate::audio::engine::{SECOND, wave};
use std::f64::consts::{SQRT_2, TAU};

/// How many times it is solved for each sample that is heard.
pub const OVER: usize = 4;
/// The samples a second it runs at.
pub const RATE: f64 = SECOND * OVER as f64;

/// How much the whole of Resonance feeds back.
const BACK: f64 = 18.7;

/// The corners of the high passes in the loop, in radians a second.
const IN_LOOP: [f64; 4] = [578.1, 97.5, 38.5, 20.0];
/// The last stage in the loop, which lets the lowest through at a part: its corner, and where it
/// has come down to that.
const SHELF: (f64, f64) = (7.41, 46.5);
/// What a sound goes through before the ladder, and after it: a high pass, or one that lets the lowest
/// through at a part.
const BEFORE: [(f64, f64); 2] = [(578.1, 109.9), (97.5, 0.0)];
const AFTER: [(f64, f64); 3] = [(38.5, 34.0), (20.0, 0.0), (4.45, 0.0)];
const GAIN: f64 = 1.06;

/// The range of Cutoff, in Hz.
pub const LOWEST: f64 = 20.0;
pub const HIGHEST: f64 = 20_000.0;

/// How much of the feedback is let through at a Cutoff, so that the loop stays under singing.
fn held(cutoff: f64) -> f64 {
    // What goes round once at Cutoff with all of Resonance, to within 3 % of the whole of it.
    let round = 1.1 / (1.0 + 163.0 / cutoff);
    (0.985 / round).min(1.0)
}

/// How the ladder is set.
#[derive(Clone, Copy, Default)]
pub struct Set {
    /// How far a stage goes in half a sample.
    go: f64,
    back: f64,
}

impl Set {
    /// `cutoff` in Hz, and how much is fed back, 0 to 1.
    pub fn new(cutoff: f64, back: f64) -> Self {
        let cutoff = cutoff.clamp(LOWEST, HIGHEST);
        let turn = cutoff / RATE / 2.0;
        Self {
            go: wave::sin(turn) / wave::cos(turn) / SQRT_2,
            back: BACK * back.clamp(0.0, 1.0) * held(cutoff),
        }
    }

    /// `part` of the way from this to `to`.
    #[inline]
    #[must_use]
    pub fn toward(self, to: Self, part: f64) -> Self {
        Self {
            go: self.go + (to.go - self.go) * part,
            back: self.back + (to.back - self.back) * part,
        }
    }
}

/// The hyperbolic tangent over what it is of: 1 where it is quiet, and less the louder.
#[inline]
pub fn bent(v: f64) -> f64 {
    // The 7th convergent of its continued fraction, which is 1 at this and is held there.
    const FULL: f64 = 4.970_7;
    let far = v.abs();
    if far >= FULL {
        return 1.0 / far;
    }
    let x = v * v;
    (135_135.0 + x * (17_325.0 + x * (378.0 + x)))
        / (135_135.0 + x * (62_370.0 + x * (3150.0 + x * 28.0)))
}

/// The hyperbolic tangent.
#[inline]
pub fn tanh(v: f64) -> f64 {
    v * bent(v)
}

/// A capacitor and a resistor, as what is under their corner.
#[derive(Clone, Copy, Default)]
struct Corner(f64);

/// How far one goes in half a sample.
const fn half(corner: f64) -> f64 {
    corner / RATE / 2.0
}

impl Corner {
    /// What is over the corner, and `foot`/`corner` of what is under it.
    #[inline]
    fn step(&mut self, x: f64, (corner, foot): (f64, f64)) -> f64 {
        let go = half(corner);
        let under = (x - self.0) * go / (1.0 + go) + self.0;
        self.0 = hushed(2.0 * under - self.0);
        x - under + under * foot / corner
    }
}

/// What the ladder and its capacitors hold.
#[derive(Clone, Copy, Default)]
pub struct Diodes {
    stages: [f64; 4],
    /// What was on each pair a sample ago: what goes in, and between the stages.
    on: [f64; 5],
    loops: [Corner; 4],
    shelf: Corner,
    before: [Corner; 2],
    after: [Corner; 3],
}

impl Diodes {
    /// The next sample, of [`RATE`] a second.
    #[inline]
    pub fn step(&mut self, by: Set, x: f64) -> f64 {
        let mut x = x;
        for (corner, at) in self.before.iter_mut().zip(BEFORE) {
            x = corner.step(x, at);
        }
        let g = by.go;
        let [c0, c1, c2, c3, c4] = self.on.map(|on| g * bent(on));
        let s = self.stages;
        // What each stage comes to, as `a` of the one before it and `b` more, from the last back.
        let whole = 1.0 / (1.0 + c3 + c4);
        let (a4, b4) = (c3 * whole, s[3] * whole);
        let whole = 1.0 / (1.0 + c2 + c3 * (1.0 - a4));
        let (a3, b3) = (c2 * whole, (s[2] + c3 * b4) * whole);
        let whole = 1.0 / (1.0 + c1 + c2 * (1.0 - a3));
        let (a2, b2) = (c1 * whole, (s[1] + c2 * b3) * whole);
        // The end as `a` of the first and `b` more, and what is fed back as `p` of the end and `q` more.
        let (a, b) = (a4 * a3 * a2, a4 * (a3 * b2 + b3) + b4);
        let (mut p, mut q) = (1.0, 0.0);
        for (corner, at) in self.loops.iter().zip(IN_LOOP) {
            let whole = 1.0 / (1.0 + half(at));
            p *= whole;
            q = (q - corner.0) * whole;
        }
        {
            let (at, foot) = SHELF;
            let go = half(at);
            let (over, under) = (1.0 / (1.0 + go), go / (1.0 + go));
            let part = foot / at;
            let left = self.shelf.0 * over;
            q = q * (over + part * under) + left * (part - 1.0);
            p *= over + part * under;
        }
        // Its own capacitor is half of the others', so it goes twice as far.
        let back = by.back;
        let first = (s[0] + 2.0 * c0 * (x - back * (p * b + q)) + 2.0 * c1 * b2)
            / (1.0 + 2.0 * c0 * back * p * a + 2.0 * c1 * (1.0 - a2));
        let second = a2 * first + b2;
        let third = a3 * second + b3;
        let last = a4 * third + b4;

        let mut fed = last;
        for (corner, at) in self.loops.iter_mut().zip(IN_LOOP) {
            fed = corner.step(fed, (at, 0.0));
        }
        fed = self.shelf.step(fed, SHELF);
        self.on = [
            x - back * fed,
            first - second,
            second - third,
            third - last,
            last,
        ];
        for (held, v) in self.stages.iter_mut().zip([first, second, third, last]) {
            *held = hushed(2.0 * v - *held);
        }
        let mut out = last * GAIN;
        for (corner, at) in self.after.iter_mut().zip(AFTER) {
            out = corner.step(out, at);
        }
        out
    }
}

/// How loud `hertz` comes out of a ladder set to `cutoff` with so much fed `back`, where it is quiet:
/// Stinchcombe's transfer function, with [`held`].
pub fn loudness(hertz: f64, cutoff: f64, back: f64) -> f64 {
    let cutoff = cutoff.clamp(LOWEST, HIGHEST);
    let w = TAU * hertz;
    let times = |a: (f64, f64), b: (f64, f64)| (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0);
    let over = |a: (f64, f64), b: (f64, f64)| {
        let whole = b.0 * b.0 + b.1 * b.1;
        let (re, im) = times(a, (b.0, -b.1));
        (re / whole, im / whole)
    };
    let stage = |(corner, foot): (f64, f64)| over((foot, w), (corner, w));
    // The ladder's own `s`, a fourth root of two under where it resonates.
    let x = hertz / cutoff * 2f64.powf(0.25);
    let ladder = (
        x.powi(4) - 10.0 * SQRT_2 * x * x + 1.0,
        2f64.powf(13.0 / 4.0) * x - 2f64.powf(11.0 / 4.0) * x.powi(3),
    );
    let corners = IN_LOOP.iter().map(|corner| (*corner, 0.0));
    let fed = corners.chain([SHELF]).map(stage).fold((1.0, 0.0), times);
    let back = BACK * back * held(cutoff);
    let whole = (ladder.0 + back * fed.0, ladder.1 + back * fed.1);
    let outside = BEFORE.into_iter().chain(AFTER).map(stage);
    let (re, im) = over(outside.fold((GAIN, 0.0), times), whole);
    (re * re + im * im).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How loud `hertz` comes out of the ladder itself.
    fn measured(hertz: f64, cutoff: f64, back: f64, loud: f64) -> f64 {
        let (mut diodes, set) = (Diodes::default(), Set::new(cutoff, back));
        let settle = (RATE * 1.5) as usize;
        // A whole number of turns.
        let turns = (hertz * 0.25).ceil();
        let long = (turns / hertz * RATE).round() as usize;
        let (mut re, mut im) = (0.0, 0.0);
        for i in 0..settle + long {
            let turn = hertz * i as f64 / RATE;
            let out = diodes.step(set, loud * wave::sin(turn));
            if i >= settle {
                re += out * wave::sin(turn);
                im += out * wave::cos(turn);
            }
        }
        2.0 * (re * re + im * im).sqrt() / long as f64 / loud
    }

    fn db(v: f64) -> f64 {
        20.0 * v.log10()
    }

    /// A quiet sound goes through as the published analysis of the machine has it, far under Cutoff and
    /// over it, at every Resonance.
    #[test]
    fn it_is_the_filter_that_was_analyzed() {
        for (cutoff, back) in [
            (314.0, 0.0),
            (314.0, 1.0),
            (800.0, 0.5),
            (800.0, 0.9),
            (2394.0, 0.0),
            (2394.0, 0.9),
        ] {
            for hertz in [
                12.0, 40.0, 110.0, 314.0, 700.0, 800.0, 1500.0, 2394.0, 5000.0,
            ] {
                let is = db(measured(hertz, cutoff, back, 1e-4));
                let want = db(loudness(hertz, cutoff, back));
                assert!(
                    (is - want).abs() < 0.25,
                    "{hertz} Hz of {cutoff} at {back}: {is} and not {want} dB"
                );
            }
        }
    }

    /// Between the 18 dB an octave it is known for and the 24 it is in the end.
    #[test]
    fn it_falls_as_a_diode_ladder_does() {
        let fall = |from: f64| {
            let at = |hertz| db(measured(hertz, 500.0, 0.0, 1e-3));
            at(from) - at(from * 2.0)
        };
        let (near, far) = (fall(1000.0), fall(8000.0));
        assert!((12.0..19.0).contains(&near), "{near} dB just over Cutoff");
        assert!((21.0..25.5).contains(&far), "{far} dB far over it");
    }

    /// The peak is at Cutoff, and the bass under it goes as it comes up.
    #[test]
    fn resonance_peaks_at_cutoff_and_thins_the_bass() {
        for cutoff in [400.0, 1000.0, 3000.0] {
            let peak = (0..400)
                .map(|i| cutoff * 2f64.powf(f64::from(i) / 200.0 - 1.0))
                .max_by(|a, b| {
                    let loud = |hertz| loudness(hertz, cutoff, 0.95);
                    loud(*a).total_cmp(&loud(*b))
                })
                .unwrap();
            // A low one is pushed up a little by the high passes in the loop.
            let off = if cutoff < 500.0 { 0.08 } else { 0.05 };
            assert!((peak / cutoff - 1.0).abs() < off, "{peak} for {cutoff}");
        }
        let low = |back| db(measured(55.0, 800.0, back, 1e-3));
        assert!(low(0.0) - low(0.5) > 8.0);
        assert!(low(0.5) - low(0.95) > 2.0);
    }

    /// With all of Resonance it rings on and dies: it never sings by itself.
    #[test]
    fn it_does_not_quite_sing() {
        for cutoff in [100.0, 314.0, 1000.0, 2394.0, 6000.0, 15_000.0] {
            let (mut diodes, set) = (Diodes::default(), Set::new(cutoff, 1.0));
            let mut loud = [0.0f64; 4];
            for (i, loud) in loud.iter_mut().enumerate() {
                for k in 0..(RATE / 2.0) as usize {
                    let x = if i == 0 && k < 200 { 1.0 } else { 0.0 };
                    *loud = loud.max(diodes.step(set, x).abs());
                }
            }
            assert!(loud[3] < loud[0] * 1e-3, "{cutoff}: {loud:?}");
        }
    }

    /// Thrown from one end to the other at every sample, with a sound far too loud, it stays within
    /// what the diodes let through.
    #[test]
    fn nothing_makes_it_run_away() {
        let mut diodes = Diodes::default();
        for i in 0..400_000u32 {
            let cutoff = if i % 3 == 0 { 20.0 } else { 20_000.0 };
            let back = if i % 5 < 3 { 1.0 } else { 0.0 };
            let x = if i % 97 < 40 { 60.0 } else { -60.0 };
            let out = diodes.step(Set::new(cutoff, back), x);
            assert!(out.is_finite() && out.abs() < 60.0, "{out} at {i}");
        }
        for _ in 0..(RATE * 30.0) as usize {
            diodes.step(Set::new(300.0, 1.0), 0.0);
        }
        assert_eq!(diodes.stages, [0.0; 4], "it falls silent");
    }

    #[test]
    fn a_tangent_is_one() {
        for i in -900..900 {
            let x = f64::from(i) * 0.01;
            assert!((tanh(x) - x.tanh()).abs() < 2e-4, "{x}");
        }
    }
}
