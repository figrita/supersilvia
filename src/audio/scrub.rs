// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a playhead that stands is heard as when a hand puts it somewhere: a short piece of what
//! is there.
//!
//! **A piece is the frame the playhead was put on**, whole, at its own pitch and forwards
//! whichever way the hand goes, with a hundredth of a second either side of it to come and go in.
//! So a clap is heard on the frame it is on.
//!
//! **One at a time.** The next begins as the last goes, and is of where the playhead is by then.
//! A slow hand hears every frame in its turn, and a fast one as many as there is time for.

use super::tape::Stereo;
use super::track::RATE;

/// How many samples a piece comes in over, and goes out over.
const EASE: i64 = RATE as i64 / 100;

/// The fewest it is whole for, a thirtieth of a second: a shorter frame is more a click than a
/// sound.
const SHORTEST: i64 = RATE as i64 / 30;

/// The pieces being heard.
#[derive(Debug, Default)]
pub(super) struct Scrub {
    /// Where on the timeline the frame begins that the playhead was last put on, and how long it
    /// is, both in samples. Nothing once a piece of it has begun.
    put: Option<(i64, i64)>,
    /// The one that is on, and the one it follows until that has gone.
    pieces: Vec<Piece>,
}

#[derive(Debug, Clone, Copy)]
struct Piece {
    /// The sample of the clock it begins to come in on.
    begins: i64,
    /// The sample of the timeline that is.
    from: i64,
    /// How many samples it is whole for.
    whole: i64,
}

impl Piece {
    /// When it begins to go.
    fn goes(&self) -> i64 {
        self.begins + EASE + self.whole
    }

    fn ends(&self) -> i64 {
        self.goes() + EASE
    }

    /// How loud it is on this sample of the clock. What one has lost as it goes the next has as it
    /// comes.
    fn loud(&self, at: i64) -> f32 {
        let into = (at - self.begins).min(self.ends() - at);
        let across = (into as f32 / EASE as f32).clamp(0.0, 1.0);
        (across * std::f32::consts::FRAC_PI_2).sin().powi(2)
    }
}

impl Scrub {
    /// The playhead was put on the frame that begins on sample `from` and is `long` samples.
    pub fn put(&mut self, from: i64, long: i64) {
        self.put = Some((from, long));
    }

    /// Nothing more of any of them.
    pub fn stop(&mut self) {
        *self = Self::default();
    }

    /// `len` samples of the clock from `first` on. `read` has so many samples of the timeline from
    /// this one on.
    pub fn play(
        &mut self,
        first: i64,
        len: usize,
        read: impl Fn(i64, usize) -> Vec<Stereo>,
    ) -> Vec<Stereo> {
        let end = first + len as i64;
        let free = self.pieces.last().map_or(first, |p| p.goes().max(first));
        if free < end
            && let Some((from, long)) = self.put.take()
        {
            self.pieces.push(Piece {
                begins: free,
                from: from - EASE,
                whole: long.max(SHORTEST),
            });
        }
        let mut out = vec![[0.0; 2]; len];
        for piece in &self.pieces {
            let (from, to) = (piece.begins.max(first), piece.ends().min(end));
            let run = usize::try_from(to - from).unwrap_or(0);
            let sound = read(piece.from + from - piece.begins, run);
            let on = out.iter_mut().skip((from - first) as usize);
            for ((at, to), s) in (from..).zip(on).zip(sound) {
                let loud = piece.loud(at);
                to[0] += s[0] * loud;
                to[1] += s[1] * loud;
            }
        }
        self.pieces.retain(|piece| piece.ends() > end);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A timeline where every sample is one, played 800 at a time, put somewhere before each of
    /// the first `moves`.
    fn dragged(moves: usize, whole: i64) -> (Vec<Stereo>, Vec<i64>) {
        let asked = std::cell::RefCell::new(Vec::new());
        let mut scrub = Scrub::default();
        let mut out = Vec::new();
        for k in 0..moves + 6 {
            if k < moves {
                scrub.put(10_000 * k as i64, whole);
            }
            out.extend(scrub.play(800 * k as i64, 800, |from, len| {
                asked.borrow_mut().push(from);
                vec![[1.0; 2]; len]
            }));
        }
        (out, asked.into_inner())
    }

    /// Dragged on it is as loud all through: each comes in as the last one goes, and is of where
    /// the hand is by then.
    #[test]
    fn a_hand_that_goes_on_is_heard_without_a_hole() {
        let (out, asked) = dragged(8, 1600);
        // The first goes from 2080 on, in the play of 1600 to 2400, and is gone by 2560. The next
        // begins there and is of the third place, and those after it at 4160 and at 6240.
        let pieces: Vec<i64> = asked.iter().map(|from| (from + 480) / 10_000).collect();
        assert_eq!(pieces, [0, 0, 0, 2, 0, 2, 2, 2, 5, 5, 5, 7, 5, 7, 7, 7]);
        assert!(out[480..8320].iter().all(|s| (s[0] - 1.0).abs() < 1e-6));
        assert_eq!(out[8800..], vec![[0.0; 2]; out.len() - 8800]);
    }

    #[test]
    fn a_frame_too_short_to_hear_is_heard_with_what_comes_after_it() {
        let (out, _) = dragged(1, 400);
        let whole = out.iter().filter(|s| s[0] == 1.0).count();
        assert_eq!(whole, 1601);
    }
}
