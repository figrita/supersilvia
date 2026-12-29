// SPDX-License-Identifier: AGPL-3.0-or-later

//! The last few seconds of a sound, for a node that gives them back later.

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
}
