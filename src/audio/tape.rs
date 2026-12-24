// SPDX-License-Identifier: AGPL-3.0-or-later

//! The sound of a file being made: what the sources play, summed on the show's clock.
//!
//! A [`Tape`] is a run of stereo at [`RATE`] whose first sample is the file's first moment. The
//! sources add to it as they play ([`super::monitor::Send`]) and the file's writer takes it off in
//! order ([`Tape::take`]). It is the same sound the speakers get, sample for sample, before the
//! device's own rate.
//!
//! **A sample's place is its moment on the clock**, not its turn. A clip or a sound file knows
//! which moments it played ([`Tape::add`]), so what a picture showed and what was heard with it
//! are at one place in the file, at any frame rate, live or rendered. A device's sound comes in
//! blocks from a thread of its own with nothing but its arrival to date it: its blocks follow one
//! another, and are put back on the clock only where the device has drifted from it by more than
//! [`DRIFT`], since a block moved for every tick of jitter would click ([`Tape::follow`]).
//! [`Tape::lag`] is how long the writer leaves such a block to arrive.
//!
//! The sum is held under full by a [`Limiter`], which looks at what comes next before it gives a
//! sample out. So the writer has each a few milliseconds later than it could, at its own place
//! ([`Tape::take`]), and the last of them when there is no more ([`Tape::rest`]).

use super::limit::Limiter;
use super::track::RATE;
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

/// One moment of sound: left and right.
pub type Stereo = [f32; 2];

/// What a file listens to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Takes {
    /// The Main Input's sound at its own level, whatever its Monitor is set to: a show played to
    /// the room's own sound has it turned down, or it would howl.
    #[default]
    Main,
    /// Everything that is turned up, as loud as it is turned up.
    Heard,
    /// One timeline's own sound, whatever else is playing and however loud it is turned up.
    Timeline(crate::graph::NodeId),
}

/// How far a device may be from the clock before its sound is put back on it, in samples: 60 ms.
pub(super) const DRIFT: i64 = RATE as i64 * 60 / 1000;

/// How long a live recording leaves a device's block to arrive, in seconds.
pub const LAG: f64 = 0.15;

/// The first sample at or after `seconds`. One moment is one sample whatever arithmetic
/// reached it.
pub fn grid(seconds: f64) -> i64 {
    (seconds * f64::from(RATE) - 1e-4).ceil() as i64
}

/// A file's sound as it is made. See the module.
#[derive(Debug)]
pub struct Tape {
    takes: Takes,
    /// The clock's sample the file starts on, and the wall at that moment.
    start: i64,
    began: Instant,
    lag: i64,
    inner: Mutex<Inner>,
}

#[derive(Debug)]
struct Inner {
    /// The first sample still here, counted from the file's start.
    base: i64,
    mix: VecDeque<Stereo>,
    /// Where each device's next block goes, by its channel.
    follows: HashMap<u64, i64>,
    limit: Limiter,
    /// What the limiter still gives out from before the file: the silence it starts with.
    early: usize,
}

impl Tape {
    /// A tape from `start` on the show's clock, which is now, whose writer leaves a device
    /// `lag` seconds.
    pub fn new(takes: Takes, start: f64, lag: f64) -> Self {
        let limit = Limiter::new(RATE);
        Self {
            takes,
            start: grid(start),
            began: Instant::now(),
            lag: grid(lag),
            inner: Mutex::new(Inner {
                base: 0,
                mix: VecDeque::new(),
                follows: HashMap::new(),
                early: limit.ahead(),
                limit,
            }),
        }
    }

    pub fn takes(&self) -> Takes {
        self.takes
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Add `sound`, played from sample `at` of the show's clock.
    pub fn add(&self, at: i64, sound: &[Stereo], gain: f32) {
        self.inner().add(at - self.start, sound, gain);
    }

    /// Add a device's next block, which has just arrived.
    pub fn follow(&self, channel: u64, sound: &[Stereo], gain: f32) {
        self.arrive(
            channel,
            sound,
            gain,
            grid(self.began.elapsed().as_secs_f64()),
        );
    }

    /// [`Self::follow`], with `now` samples of the file gone by.
    fn arrive(&self, channel: u64, sound: &[Stereo], gain: f32, now: i64) {
        let len = i64::try_from(sound.len()).unwrap_or(0);
        let mut inner = self.inner();
        let due = now - len;
        let at = match inner.follows.get(&channel) {
            Some(at) if (at - due).abs() <= DRIFT => *at,
            _ => due,
        };
        inner.follows.insert(channel, at + len);
        inner.add(at, sound, gain);
    }

    /// The next of the file, held under full, from where the last ended: everything up to `now` on
    /// the show's clock that no source can still add to, but for the few milliseconds that wait to
    /// be seen with what follows them. Silence where nothing played.
    pub fn take(&self, now: f64) -> Vec<Stereo> {
        self.inner().take(grid(now) - self.start - self.lag, 0)
    }

    /// The last of a file that ends at `now`: all that [`Self::take`] has not given, to the sample.
    pub fn rest(&self, now: f64) -> Vec<Stereo> {
        let mut inner = self.inner();
        let ahead = inner.limit.ahead();
        inner.take(grid(now) - self.start - self.lag, ahead)
    }
}

impl Inner {
    /// What comes out of the limiter as the mix goes in up to sample `end`, and `after` samples of
    /// silence behind it.
    fn take(&mut self, end: i64, after: usize) -> Vec<Stereo> {
        let len = usize::try_from(end - self.base).unwrap_or(0);
        self.base += i64::try_from(len).unwrap_or(0);
        let there = len.min(self.mix.len());
        let silence = std::iter::repeat_n([0.0; 2], len - there + after);
        let sound = self.mix.drain(..there).chain(silence);
        let mut out: Vec<Stereo> = sound.map(|s| self.limit.next(s)).collect();
        let early = self.early.min(out.len());
        self.early -= early;
        out.drain(..early);
        out
    }

    fn add(&mut self, at: i64, sound: &[Stereo], gain: f32) {
        // What was before the file, or came too late for it, is not in it.
        let skip = usize::try_from(self.base - at).unwrap_or(0);
        let Some(sound) = sound.get(skip..).filter(|s| !s.is_empty()) else {
            return;
        };
        let from = usize::try_from(at - self.base).unwrap_or(0);
        if self.mix.len() < from + sound.len() {
            self.mix.resize(from + sound.len(), [0.0; 2]);
        }
        for (to, s) in self.mix.range_mut(from..from + sound.len()).zip(sound) {
            to[0] += s[0] * gain;
            to[1] += s[1] * gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn left(sound: &[Stereo]) -> Vec<f32> {
        sound.iter().map(|s| s[0]).collect()
    }

    /// Two sources land on the moments they played, summed, with silence where neither did, and
    /// what was before the file began is not in it.
    #[test]
    fn sources_sum_where_they_played() {
        let tape = Tape::new(Takes::Heard, 1.0, 0.0);
        let start = i64::from(RATE);
        tape.add(start - 2, &[[0.1, 0.0]; 4], 1.0);
        tape.add(start + 1, &[[0.2, 0.4]; 2], 0.5);
        let second = 1.0 + 6.0 / f64::from(RATE);
        let out = tape.rest(second);
        for (got, want) in left(&out).into_iter().zip([0.1, 0.2, 0.1, 0.0, 0.0, 0.0]) {
            assert!((got - want).abs() < 1e-6, "{out:?}");
        }
        assert_eq!(out.len(), 6);
        assert!((out[2][1] - 0.2).abs() < 1e-6, "each side is its own");
        assert_eq!(tape.take(second), Vec::<Stereo>::new(), "taken once");
        tape.add(start, &[[0.5; 2]; 3], 1.0);
        let late = tape.take(second + 0.01);
        assert!(late.len() == 480 && left(&late).iter().all(|s| *s == 0.0));
    }

    /// A device's blocks follow one another through the jitter of their arriving, and go back to
    /// the clock when it has drifted.
    #[test]
    fn a_device_follows_itself_until_it_has_drifted() {
        let tape = Tape::new(Takes::Heard, 0.0, 0.0);
        let block = [[0.5; 2]; 480];
        for (i, jitter) in [0, 300, -200, 90].into_iter().enumerate() {
            tape.arrive(7, &block, 1.0, 480 * (i as i64 + 1) + jitter);
        }
        let mut out = tape.take(0.04);
        tape.arrive(7, &block, 1.0, 48_000);
        out.extend(tape.rest(1.0));
        assert_eq!(out.len(), 48_000);
        let (first, after) = out.split_at(1920);
        assert!(
            first.iter().all(|s| *s == [0.5; 2]),
            "no gap and no overlap"
        );
        assert_eq!(after.iter().filter(|s| s[0] > 0.0).count(), 480);
        assert_eq!(out.last(), Some(&[0.5; 2]), "back on the clock");
    }

    /// A loud sum is one sound however it is taken, a sample at a time or all at once, and every
    /// sample of it is at its place: the click over full is where it was played.
    #[test]
    fn a_file_is_the_same_however_it_is_taken() {
        let len = 4800;
        let mut sound: Vec<Stereo> = (0..len).map(|i| [(i as f32 * 0.05).sin(); 2]).collect();
        sound[3000] = [1.98, 0.0];
        let taken = |blocks: &[i64]| {
            let tape = Tape::new(Takes::Heard, 0.0, 0.0);
            tape.add(0, &sound, 1.0);
            let mut out = Vec::new();
            for end in blocks {
                out.extend(tape.take(*end as f64 / f64::from(RATE)));
            }
            out.extend(tape.rest(len as f64 / f64::from(RATE)));
            out
        };
        let whole = taken(&[]);
        assert_eq!(whole.len(), len);
        assert!((whole[3000][0] - 0.99).abs() < 1e-5, "{:?}", whole[3000]);
        assert_eq!(taken(&(0..4800).collect::<Vec<_>>()), whole);
        assert_eq!(taken(&[7, 239, 240, 241, 2999, 3001, 4790]), whole);
    }
}
