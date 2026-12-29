// SPDX-License-Identifier: AGPL-3.0-or-later

//! A sound that comes from outside, a tick's samples at a time: [`Given`], what a row of a timeline
//! is in a patch.

use super::PUT;
use crate::graph::{NodeId, PortRef};
use std::collections::VecDeque;

/// What a sound from outside is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Outside {
    /// What an output gives.
    Port(PortRef),
    /// How loud a timeline has a node on it, at every sample: the clips that are of it.
    Clips { timeline: NodeId, of: NodeId },
}

/// A sound that something else has made, waiting to be played.
///
/// It is played as it is, sample for sample, while the next stretch of it is there as the last ends.
/// Where one is late, or is not what was to come next, it is eased to where it goes on over [`PUT`]
/// rather than cut. How loud a clip is stays as it was where the next is late.
#[derive(Clone)]
pub(super) struct Given {
    pub from: Outside,
    waiting: VecDeque<f32>,
    /// What it gave last. `None` before its first sample, which begins as it is.
    last: Option<f64>,
    /// It ran dry.
    dry: bool,
    /// The next sample is not what follows the last.
    broken: bool,
    /// How far off what it plays it was where that broke, and how many samples it still is.
    off: f64,
    left: usize,
}

impl Given {
    pub fn new(from: Outside) -> Self {
        Self {
            from,
            waiting: VecDeque::new(),
            last: None,
            dry: false,
            broken: false,
            off: 0.0,
            left: 0,
        }
    }

    /// The stretch that is played from the next sample on, in place of any that is left.
    pub fn take(&mut self, sound: &[f32]) {
        if sound.is_empty() {
            return;
        }
        self.broken |= !self.waiting.is_empty();
        self.waiting.clear();
        self.waiting.extend(sound);
    }

    pub fn fill(&mut self, block: &mut [f64]) {
        for v in block {
            let mut next = self.waiting.pop_front();
            if next.is_none() && matches!(self.from, Outside::Clips { .. }) {
                next = self.last.map(|last| last as f32);
            }
            self.broken |= next.is_none() != self.dry;
            self.dry = next.is_none();
            let next = next.map_or(0.0, f64::from);
            if std::mem::take(&mut self.broken)
                && let Some(last) = self.last
            {
                (self.off, self.left) = (last - next, PUT);
            }
            *v = next;
            if self.left > 0 {
                self.left -= 1;
                *v += self.off * self.left as f64 / PUT as f64;
            }
            self.last = Some(*v);
        }
    }
}
