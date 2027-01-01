// SPDX-License-Identifier: AGPL-3.0-or-later

//! The last few seconds of a sound, for a node that gives them back later, and the slow wave that
//! sweeps one.

use crate::audio::engine::SECOND;

/// A line of samples, written one at a time and read any way back. What was never written is
/// silence.
#[derive(Clone)]
pub struct Line {
    samples: Vec<f32>,
    /// Where the next goes.
    head: usize,
}

impl Line {
    /// One that remembers `samples` samples.
    pub fn new(samples: usize) -> Self {
        Self {
            samples: vec![0.0; samples.max(1)],
            head: 0,
        }
    }

    /// Silence, all of it.
    pub fn clear(&mut self) {
        self.samples.fill(0.0);
    }

    #[inline]
    pub fn write(&mut self, v: f64) {
        self.samples[self.head] = v as f32;
        self.head += 1;
        if self.head == self.samples.len() {
            self.head = 0;
        }
    }

    /// The sample written `back` writes ago, 1 being the last.
    #[inline]
    pub fn read(&self, back: usize) -> f64 {
        let len = self.samples.len();
        let back = back.clamp(1, len);
        let at = self.head + len - back;
        f64::from(self.samples[if at >= len { at - len } else { at }])
    }

    /// The same between two samples, in a straight line.
    #[inline]
    pub fn read_at(&self, back: f64) -> f64 {
        let whole = back.floor();
        let (a, b) = (self.read(whole as usize), self.read(whole as usize + 1));
        a + (b - a) * (back - whole)
    }

    /// The same on a curve through the four around it, for one that is read from all the time at a
    /// place that moves: a straight line dulls what is high. `back` is 2 or more.
    #[inline]
    pub fn read_smooth(&self, back: f64) -> f64 {
        let whole = back.floor();
        let (i, t) = (whole as usize, back - whole);
        let [a, b, c, d] = [i - 1, i, i + 1, i + 2].map(|i| self.read(i));
        let (one, two) = ((c - a) * 0.5, (d - b) * 0.5);
        let bend = b - c;
        b + t * (one + t * (-3.0 * bend - 2.0 * one - two + t * (2.0 * bend + one + two)))
    }
}

/// Something that goes round and round, for what is swept by itself.
#[derive(Clone, Copy, Default)]
pub struct Round {
    turn: f64,
}

impl Round {
    /// Where it is in its turn, from 0 to 1, and then on by a sample at `hertz`.
    #[inline]
    pub fn turns(&mut self, hertz: f64) -> f64 {
        let at = self.turn;
        self.turn += hertz.clamp(0.0, 1000.0) / SECOND;
        self.turn -= self.turn.floor();
        at
    }
}
