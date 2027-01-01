// SPDX-License-Identifier: AGPL-3.0-or-later

//! What everything that plays a file does with its samples: read between two of them, keep to a part
//! of them, and fade.

use crate::audio::engine::SECOND;

/// The least of a file that plays, in samples: 5 ms.
const SHORTEST: i64 = SECOND as i64 / 200;

/// Sample `i`, which is silence before the first and after the last.
#[inline]
pub fn at(sound: &[f32], i: i64) -> f32 {
    let there = usize::try_from(i).ok().and_then(|i| sound.get(i));
    there.copied().unwrap_or(0.0)
}

/// The sound `place` samples in: a curve through the two on each side of it, which keeps what is
/// bright in it where a straight line would not.
#[inline]
pub fn between(sound: &[f32], place: f64) -> f64 {
    between_of(|i| at(sound, i), place)
}

/// The same of a sound whose sample `i` is `of(i)`.
#[inline]
pub fn between_of(of: impl Fn(i64) -> f32, place: f64) -> f64 {
    let i = place.floor() as i64;
    let t = place - i as f64;
    let one = |k: i64| f64::from(of(i + k));
    let (a, b) = (one(0), one(1));
    if t == 0.0 {
        return a;
    }
    let (before, after) = (one(-1), one(2));
    let (rise_a, rise_b) = ((b - before) * 0.5, (after - a) * 0.5);
    let (square, cube) = (t * t, t * t * t);
    a * (2.0 * cube - 3.0 * square + 1.0)
        + rise_a * (cube - 2.0 * square + t)
        + b * (3.0 * square - 2.0 * cube)
        + rise_b * (cube - square)
}

/// The first sample that plays of `len`, and the one after the last, between two ends of 0 to 1.
/// Either way round is the same part.
pub fn part(len: usize, ends: [f64; 2]) -> [i64; 2] {
    let len = len as i64;
    let [a, b] = ends.map(|end| (end.clamp(0.0, 1.0) * len as f64).round() as i64);
    let to = a.max(b).max(a.min(b) + SHORTEST).min(len);
    [a.min(b).min(to - SHORTEST).max(0), to]
}

/// Something on its way in or out: how many samples are left of it, of how many.
#[derive(Clone, Copy, Default)]
pub struct Fade {
    pub left: usize,
    of: usize,
}

impl Fade {
    pub fn over(of: usize) -> Self {
        Self { left: of, of }
    }

    /// How much is left of it at this sample.
    #[inline]
    pub fn next(&mut self) -> f64 {
        if self.left == 0 {
            return 0.0;
        }
        let share = self.left as f64 / self.of as f64;
        self.left -= 1;
        share
    }
}
