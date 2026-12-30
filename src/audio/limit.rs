// SPDX-License-Identifier: AGPL-3.0-or-later

//! Holding a sum of sounds under full, in the speakers and in a file.
//!
//! What stays under [`FULL`] comes out sample for sample. A peak over it is turned down, and what
//! is around it with it, so the wave keeps its shape: the level is down by the time the peak comes,
//! over the [`AHEAD`] before it, stays down for [`HOLD`] and comes back over [`BACK`]. Both sides
//! are turned down together, or a loud one would pull the picture of the room to the other.
//!
//! The level is a sum of whole numbers, so it is exactly 1 again after a peak, however long ago the
//! limiter was started.

use super::tape::Stereo;
use std::collections::VecDeque;

/// The loudest that comes out: a tenth of a decibel under full.
pub const FULL: f32 = 0.99;

/// How long before a peak its level starts down, in seconds. A sound comes out this much later
/// than it went in.
const AHEAD: f64 = 0.005;

/// How long the level stays down after a peak. Longer than half a wave of the lowest note there is,
/// so a steady tone is turned down and not bent.
const HOLD: f64 = 0.025;

/// How long the level takes to come back from nothing to 1. A peak at twice full is over in half
/// of it.
const BACK: f64 = 0.5;

/// A level of 1.
const ONE: u32 = 1 << 30;

/// How many samples of `rate` so many seconds are, at least one.
fn samples(seconds: f64, rate: u32) -> f64 {
    (seconds * f64::from(rate)).round().max(1.0)
}

/// A limiter, one sample at a time. See the module.
#[derive(Debug)]
pub struct Limiter {
    /// Samples taken.
    at: u64,
    ahead: usize,
    hold: u64,
    back: u32,
    /// The samples not given out yet.
    sound: VecDeque<Stereo>,
    /// The levels asked for that are still to count, by the sample that asked, each lower than the
    /// one before it is dropped for: the first is the lowest.
    lowest: VecDeque<(u64, u32)>,
    /// The last of the levels held, which the one given is the mean of, and their sum.
    held: VecDeque<u32>,
    sum: u64,
}

impl Limiter {
    /// One for sound at `rate`.
    pub fn new(rate: u32) -> Self {
        let samples = |seconds: f64| samples(seconds, rate);
        let (ahead, hold) = (Self::ahead_at(rate), samples(HOLD) as u64);
        Self {
            at: 0,
            ahead,
            hold,
            back: (f64::from(ONE) / samples(BACK)).ceil() as u32,
            sound: std::iter::repeat_n([0.0; 2], ahead).collect(),
            lowest: VecDeque::with_capacity(ahead + hold as usize + 2),
            held: std::iter::repeat_n(ONE, ahead + 1).collect(),
            sum: (ahead as u64 + 1) * u64::from(ONE),
        }
    }

    /// [`Self::ahead`] of one for sound at `rate`.
    pub fn ahead_at(rate: u32) -> usize {
        samples(AHEAD, rate) as usize
    }

    /// How many samples later a sound comes out than it went in.
    pub fn ahead(&self) -> usize {
        self.ahead
    }

    /// Take the next sample, and give the one from [`Self::ahead`] before it.
    pub fn next(&mut self, sample: Stereo) -> Stereo {
        let peak = sample[0].abs().max(sample[1].abs());
        let level = if peak > FULL {
            (f64::from(FULL) / f64::from(peak) * f64::from(ONE)) as u32
        } else {
            ONE
        };
        // The lowest asked for from HOLD before the sample that is given to AHEAD after it.
        while self.lowest.back().is_some_and(|(_, l)| *l >= level) {
            self.lowest.pop_back();
        }
        self.lowest.push_back((self.at, level));
        let (oldest, low) = self.lowest[0];
        if oldest + self.hold + self.ahead as u64 == self.at {
            self.lowest.pop_front();
        }
        self.at += 1;
        // Down at once and back slowly. Every level the mean is of covers the sample given, so
        // the mean is never over what that sample asked for.
        let last = self.held[self.ahead];
        let held = low.min(last.saturating_add(self.back));
        self.held.push_back(held);
        self.sum += u64::from(held);
        self.sum -= u64::from(self.held.pop_front().unwrap_or(ONE));

        self.sound.push_back(sample);
        let given = self.sound.pop_front().unwrap_or_default();
        let whole = self.held.len() as u64 * u64::from(ONE);
        if self.sum == whole {
            return given;
        }
        let level = self.sum as f64 / whole as f64;
        given.map(|s| (f64::from(s) * level) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    const RATE: u32 = 48_000;

    fn tone(hertz: f64, loud: f64, i: usize) -> f32 {
        (loud * (TAU * hertz * i as f64 / f64::from(RATE)).sin()) as f32
    }

    /// `sound` through a limiter, each sample where it was.
    fn limited(sound: &[Stereo]) -> Vec<Stereo> {
        let mut limiter = Limiter::new(RATE);
        let after = vec![[0.0; 2]; limiter.ahead()];
        let all = sound.iter().chain(&after).map(|s| limiter.next(*s));
        all.collect::<Vec<_>>().split_off(after.len())
    }

    /// How much of `sound` is not the tone it should be, 0 to 1.
    fn bent(sound: &[f32], hertz: f64) -> f64 {
        let (mut a, mut b, mut all) = (0.0, 0.0, 0.0);
        for (i, s) in sound.iter().enumerate() {
            let (sin, cos) = (TAU * hertz * i as f64 / f64::from(RATE)).sin_cos();
            a += f64::from(*s) * sin;
            b += f64::from(*s) * cos;
            all += f64::from(*s).powi(2);
        }
        let is = (a * a + b * b) * 2.0 / sound.len() as f64;
        ((all - is).max(0.0) / all).sqrt()
    }

    /// Up to full it is not touched at all.
    #[test]
    fn a_sound_under_full_comes_out_as_it_went_in() {
        let sound: Vec<Stereo> = (0..RATE as usize)
            .map(|i| [tone(440.0, 0.98, i), tone(97.0, 0.99, i)])
            .collect();
        assert_eq!(limited(&sound), sound);
    }

    /// Steady tones over full, low and high, are turned down whole: tenths of a percent of what
    /// comes out is anything but the tone, and none of it is over.
    #[test]
    fn a_tone_over_full_is_turned_down_and_not_bent() {
        for (hertz, loud) in [(30.0, 1.4), (100.0, 1.4), (1000.0, 1.4), (440.0, 4.0)] {
            let sound: Vec<Stereo> = (0..2 * RATE as usize)
                .map(|i| [tone(hertz, loud, i); 2])
                .collect();
            let out: Vec<f32> = limited(&sound).iter().map(|s| s[0]).collect();
            let most = out.iter().fold(0.0f32, |most, s| most.max(s.abs()));
            assert!(most < 0.9901 && most > 0.98, "{hertz} Hz: {most}");
            let bent = bent(&out[RATE as usize..], hertz);
            assert!(bent < 0.002, "{hertz} Hz at {loud}: {bent}");
        }
    }

    /// One click at twice full: it stands where it was at 0.99, what is around it is down for as
    /// long as it takes to come back, on both sides alike, and then nothing is touched again.
    #[test]
    fn a_peak_takes_what_is_around_it_down_and_lets_it_go() {
        let mut sound = vec![[0.5f32, -0.25]; RATE as usize];
        sound[10_000] = [0.1, 1.98];
        let out = limited(&sound);
        // Half, on both sides.
        assert!((out[10_000][1] - 0.99).abs() < 1e-5);
        assert!((out[10_000][0] - 0.05).abs() < 1e-5);
        // It starts down 240 samples before and not sooner.
        assert_eq!(out[..10_000 - 240], sound[..10_000 - 240]);
        assert!(out[10_000 - 120][0] < 0.45 && out[10_000 - 120][0] > 0.3);
        // Halfway back: held for 1200 samples, then half of what is missing in 6000 more, with the
        // 120 of the mean.
        let halfway = out[10_000 + 1200 + 6000 + 120][0];
        assert!((halfway - 0.375).abs() < 0.001, "{halfway}");
        for (s, was) in out.iter().zip(&sound).filter(|(_, was)| was[0] == 0.5) {
            assert!((s[0] / was[0] - s[1] / was[1]).abs() < 1e-6, "one level");
        }
        let after = 10_000 + 1200 + 12_000 + 260;
        assert!(out[after..] == sound[after..], "untouched again");
    }

    /// Whatever goes in, nothing comes out over full.
    #[test]
    fn nothing_comes_out_over_full() {
        let mut seed = 1u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f64::from(seed) / f64::from(u32::MAX) * 2.0 - 1.0
        };
        let sound: Vec<Stereo> = (0..3 * RATE as usize)
            .map(|i| {
                // Bursts of all lengths and up to eight times full.
                let loud = 8.0 * noise().abs().powi(6) + f64::from((i / 700 % 5) as u8) * 0.4;
                [(noise() * loud) as f32, (noise() * loud) as f32]
            })
            .collect();
        assert!(sound.iter().flatten().any(|s| s.abs() > 6.0));
        for s in limited(&sound).iter().flatten() {
            assert!(s.abs() <= 0.9901, "{s}");
        }
    }
}
