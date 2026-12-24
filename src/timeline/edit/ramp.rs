// SPDX-License-Identifier: AGPL-3.0-or-later

//! A speed that moves over the whole of a clip, made in one go: slow into a moment and out of it,
//! or from fast to slow.
//!
//! **What it makes is keys of the speed** and nothing else is kept, so they are changed and taken
//! off like any keys. The clip plays the part of its source it played, and the keys are spread
//! over as long as that takes.
//!
//! **Each is twice as fast and half as fast as the clip was.** What that is is read off the keys of
//! the one it has already, so a choice after another starts from the same speed.

use super::pace::{Keys, Paces, pacing_all};
use crate::timeline::curve::{Curve, Ease, Key};
use crate::timeline::{Clip, Frames, Knob, SPEEDS, Shape, Source, Timeline};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ramp {
    /// One speed all the way through.
    Even,
    SlowMiddle,
    FastMiddle,
    SlowDown,
    SpeedUp,
}

/// How far off its place a key may be and the ramp still be over the whole of its clip. A length is
/// whole frames: what is left of the part, less than one at the speed it goes all in all, is up to
/// three at the slow end of a ramp.
const NEAR: Frames = 3;

impl Ramp {
    pub const ALL: [Self; 5] = [
        Self::Even,
        Self::SlowMiddle,
        Self::FastMiddle,
        Self::SlowDown,
        Self::SpeedUp,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Even => "Even",
            Self::SlowMiddle => "Slow in the middle",
            Self::FastMiddle => "Fast in the middle",
            Self::SlowDown => "Slow down",
            Self::SpeedUp => "Speed up",
        }
    }

    /// Its keys: how much of the clip is before each, and how many times as fast as the clip was it
    /// is there.
    fn shape(self) -> &'static [(f64, f64)] {
        match self {
            Self::Even => &[],
            Self::SlowMiddle => &[(0.0, 2.0), (0.35, 0.5), (0.65, 0.5), (1.0, 2.0)],
            Self::FastMiddle => &[(0.0, 0.5), (0.35, 2.0), (0.65, 2.0), (1.0, 0.5)],
            Self::SlowDown => &[(0.0, 2.0), (1.0, 0.5)],
            Self::SpeedUp => &[(0.0, 0.5), (1.0, 2.0)],
        }
    }

    /// The same as the speed of a clip this `long` that goes at `base`. An even one has no keys.
    pub fn over(self, long: Frames, base: f64) -> Option<Curve> {
        let last = (long - 1) as f64;
        let mut before = -1;
        let keys = self.shape().iter().map(|(share, times)| {
            before = ((share * last).round() as Frames).max(before + 1);
            Key {
                at: before,
                value: (base * times) as f32,
                ease: Ease::Smooth,
            }
        });
        Curve::try_from(keys.collect::<Vec<_>>()).ok()
    }

    /// Give a clip this ramp, over as many frames as the part it plays then takes, or `most`.
    fn put(self, clip: &mut Clip, most: Option<Frames>) {
        let held = clip.speed == 0.0;
        if held {
            clip.speed = 1.0;
        }
        // Twice and half of it are speeds as well.
        let base = base(clip).clamp(SPEEDS.0 * 2.0, SPEEDS.1 / 2.0);
        if self == Self::Even {
            clip.set(Knob::Speed, base as f32);
            return;
        }
        // Backwards, the last frame is the part's first and takes none of it.
        let ends = Frames::from(clip.speed < 0.0);
        let part = clip.speed.abs() * clip.gone((clip.length - ends) as f64);
        let fits = |long: Frames| {
            let ramp = self.over(long, base);
            ramp.is_some_and(|ramp| ramp.sum((long - ends) as f64) <= part + 1e-3)
        };
        let long = if held {
            clip.length
        } else {
            let (mut low, mut high) = (1, 2);
            while fits(high) {
                (low, high) = (high, high * 2);
            }
            while high - low > 1 {
                let half = low + (high - low) / 2;
                if fits(half) {
                    low = half;
                } else {
                    high = half;
                }
            }
            low
        };
        let long = most.map_or(long, |most| long.min(most));
        if let Some(ramp) = self.over(long, base) {
            clip.speed = clip.speed.signum();
            clip.curves.insert(Knob::Speed, ramp);
        }
    }
}

/// Which ramp has these keys, of a clip at what speed, wherever they are on it.
fn made(ramp: &Curve) -> Option<(Ramp, f64)> {
    let keys = ramp.keys();
    let mut all = Ramp::ALL.into_iter().map(|ramp| (ramp, ramp.shape()));
    all.find_map(|(ramp, shape)| {
        let (_, times) = shape.first()?;
        let base = f64::from(keys[0].value) / times;
        let near =
            |key: &Key, times: f64| (f64::from(key.value) / (base * times) - 1.0).abs() < 1e-3;
        let is = keys.len() == shape.len()
            && (keys.iter().zip(shape))
                .all(|(k, (_, times))| k.ease == Ease::Smooth && near(k, *times));
        is.then_some((ramp, base))
    })
}

/// How fast a clip goes that a ramp is given to: what the ramp it has was made from, or as fast as
/// it is all in all.
fn base(clip: &Clip) -> f64 {
    let Some(ramp) = clip.ramp() else {
        return clip.speed.abs();
    };
    made(ramp).map_or_else(
        || {
            let whole = clip.length as f64;
            (ramp.sum(whole) / whole * 100.0).round() / 100.0
        },
        |(_, base)| base,
    )
}

/// The ramp that a clip has over the whole of it. `None` where its speed has other keys, or they
/// are somewhere else on it.
pub fn ramp_of(clip: &Clip) -> Option<Ramp> {
    let Some(is) = clip.ramp() else {
        return Some(Ramp::Even);
    };
    let (ramp, base) = made(is)?;
    let over = ramp.over(clip.length, base)?;
    let mut both = is.keys().iter().zip(over.keys());
    both.all(|(is, over)| (is.at - over.at).abs() <= NEAR)
        .then_some(ramp)
}

/// The timeline with each of these clips, and what is linked to it, at this ramp.
pub fn ramping(
    timeline: &Timeline,
    of: Paces<'_>,
    ramp: Ramp,
    shape: impl Fn(&Source) -> Shape,
) -> Timeline {
    let of = Paces {
        keys: Keys::Put,
        ..of
    };
    let over = |found: Option<&Timeline>| {
        pacing_all(timeline, of, &shape, |clip, _| {
            let found = found.and_then(|found| found.clip(clip.id));
            ramp.put(clip, found.map(|clip| clip.length));
        })
    };
    // One that is held short by what is after it has all of the ramp before that.
    over(Some(&over(None)))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{places, set, speeding, ten, with};
    use super::super::{End, setting, trimming};
    use super::*;
    use crate::timeline::ClipId;

    fn given(timeline: &Timeline, ids: &[ClipId], ramp: Ramp, rippling: bool) -> Timeline {
        let ids: Vec<u32> = ids.iter().map(|id| id.0).collect();
        let of = Paces {
            ids: &set(&ids),
            head: 0,
            keys: Keys::Follow,
            rippling,
        };
        ramping(timeline, of, ramp, ten)
    }

    fn keys(timeline: &Timeline, id: ClipId) -> Vec<(Frames, f32)> {
        let keys = timeline.clip(id).unwrap().ramp().unwrap().keys().iter();
        keys.map(|key| (key.at, key.value)).collect()
    }

    /// Where a clip begins in its source and where it ends.
    fn part(timeline: &Timeline, id: ClipId) -> [f64; 2] {
        let clip = timeline.clip(id).unwrap();
        [clip.start, clip.end()].map(|at| clip.second_at(at, timeline.fps))
    }

    /// Smoothly from 2 to a half is one and a quarter all in all, so 100 frames are 80. The one
    /// that is slow in the middle is 0.7 of the way at that and 0.3 at a half, 1.025.
    #[test]
    fn a_ramp_is_over_all_of_a_clip_that_plays_what_it_played() {
        let (timeline, ids) = with(&[(0, 100)]);
        let id = ids[0];
        for (ramp, long, is) in [
            (Ramp::SlowDown, 80, vec![(0, 2.0), (79, 0.5)]),
            (Ramp::SpeedUp, 80, vec![(0, 0.5), (79, 2.0)]),
            (
                Ramp::SlowMiddle,
                97,
                vec![(0, 2.0), (34, 0.5), (62, 0.5), (96, 2.0)],
            ),
        ] {
            let then = given(&timeline, &ids, ramp, false);
            let clip = then.clip(id).unwrap();
            assert!((clip.length - long).abs() <= 1, "{ramp:?}: {}", clip.length);
            for ((at, value), (near, is)) in keys(&then, id).into_iter().zip(is) {
                assert!((at - near).abs() <= 1, "{ramp:?}: {at} for {near}");
                assert_eq!(value, is, "{ramp:?}");
            }
        }
        // Whichever way it goes and however fast, and each after each.
        for speed in [1.0, -1.0, 0.5, -4.0, 1.7] {
            let at = timeline.apply(&speeding(&timeline, id, speed, ten));
            let at = at.unwrap();
            let [from, to] = part(&at, id);
            let mut then = at.clone();
            for ramp in Ramp::ALL.into_iter().chain(Ramp::ALL.into_iter().rev()) {
                then = given(&then, &ids, ramp, false);
                let clip = then.clip(id).unwrap();
                assert_eq!(ramp_of(clip), Some(ramp), "{speed}");
                assert!((base(clip) - speed.abs()).abs() < 1e-6, "{speed}, {ramp:?}");
                assert_eq!(clip.speed < 0.0, speed < 0.0);
                // To a frame of the timeline for each time its length was made whole.
                let now = part(&then, id);
                assert!((now[0] - from).abs() < 1e-6, "{now:?} for {from}");
                assert!(
                    (now[1] - to).abs() < 1.0,
                    "{speed}, {ramp:?}: {now:?} for {to}"
                );
            }
        }
    }

    /// Slowing down it is 80 frames, and slow in the middle 97, seven of them after the next one
    /// begins.
    #[test]
    fn a_ramp_that_has_no_room_is_over_all_there_is() {
        let (timeline, ids) = with(&[(0, 100), (100, 30)]);
        let down = given(&timeline, &ids[..1], Ramp::SlowDown, false);
        let next = setting(&down, &set(&[ids[1].0]), |c| c.start = 90);
        let down = down.apply(&next).unwrap();
        let then = given(&down, &ids[..1], Ramp::SlowMiddle, false);
        assert_eq!(places(&then), [[(0, 90), (90, 120)]]);
        let is = [(0, 2.0), (31, 0.5), (58, 0.5), (89, 2.0)];
        assert_eq!(keys(&then, ids[0]), is);

        // Where it ripples nothing is in the way, and both have it.
        let gap = 90 - down.clip(ids[0]).unwrap().end();
        let then = given(&down, &ids, Ramp::SlowMiddle, true);
        let [first, second] = [0, 1].map(|i| then.clip(ids[i]).unwrap());
        assert!((first.length - 97).abs() <= 1, "{}", first.length);
        assert_eq!(second.start - first.end(), gap);
        assert_eq!([first, second].map(ramp_of), [Some(Ramp::SlowMiddle); 2]);
    }

    #[test]
    fn keys_of_a_hand_s_making_are_no_ramp_s() {
        let (timeline, ids) = with(&[(0, 100)]);
        let id = ids[0];
        let ramped = given(&timeline, &ids, Ramp::SlowDown, false);
        // Trimmed it is on the pictures it was, and another choice is over the rest.
        let long = ramped.clip(id).unwrap().length;
        let short = trimming(&ramped, id, End::Finish, long - 30, ten);
        let short = ramped.apply(&short).unwrap();
        assert_eq!(ramp_of(short.clip(id).unwrap()), None);
        let again = given(&short, &ids, Ramp::SlowDown, false);
        let clip = again.clip(id).unwrap();
        assert_eq!((ramp_of(clip), base(clip)), (Some(Ramp::SlowDown), 1.0));
        assert_eq!(keys(&again, id)[0], (0, 2.0));

        let turned = setting(&ramped, &set(&[id.0]), |c| {
            c.turn(Knob::Speed, 0, 3.0);
        });
        let turned = ramped.apply(&turned).unwrap();
        let clip = turned.clip(id).unwrap();
        assert_eq!(ramp_of(clip), None);
        // As fast as it is all in all, from 3 to a half.
        assert!((base(clip) - 1.75).abs() < 0.04, "{}", base(clip));
        let even = given(&turned, &ids, Ramp::Even, false);
        let even = even.clip(id).unwrap();
        assert_eq!(ramp_of(even), Some(Ramp::Even));
        assert!((even.length - long).abs() <= 1);

        // One that is held goes, for as long as it is on.
        let held = setting(&timeline, &set(&[id.0]), |c| c.speed = 0.0);
        let held = timeline.apply(&held).unwrap();
        let goes = given(&held, &ids, Ramp::SpeedUp, false);
        let clip = goes.clip(id).unwrap();
        assert_eq!((ramp_of(clip), clip.length), (Some(Ramp::SpeedUp), 100));
    }
}
