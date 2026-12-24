// SPDX-License-Identifier: AGPL-3.0-or-later

//! A speed that moves over the whole of a clip, made in one go: slow into a moment and out of it,
//! or from fast to slow.
//!
//! **What it makes is keys of the speed** and nothing else is kept, so they are changed and taken
//! off like any keys.
//!
//! **The clip stays on its frames and plays the part of its source it played.** Its keys come to
//! what the speed it had did, so a choice after another is of that speed as well, and an even one
//! is that speed again. A ramp that would go faster or slower than a clip can is a flatter one.
//!
//! **What is linked to it stays in step**, frame by frame. Where that begins before it or ends
//! after it, it goes there at the speed there was.

use super::pace::{Keys, Paces, lead, pacing_all};
use super::{motion, setting};
use crate::timeline::curve::{Curve, Ease, Key};
use crate::timeline::{Clip, ClipId, Frames, Knob, SPEEDS, Shape, Source, Timeline};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ramp {
    /// One speed all the way through.
    Even,
    SlowMiddle,
    FastMiddle,
    SlowDown,
    SpeedUp,
}

/// How much is left of a ramp that is too flat to be one.
const FLAT: f64 = 1e-3;

/// How far off a ramp's own a key may be and still be of it, as a share of how far that goes: a
/// clip that was stretched has its keys on whole frames.
const NEAR: f32 = 0.02;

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

    /// Its keys: how much of the clip is before each, and how fast it is there.
    fn shape(self) -> &'static [(f64, f32)] {
        match self {
            Self::Even => &[],
            Self::SlowMiddle => &[(0.0, 2.0), (0.35, 0.5), (0.65, 0.5), (1.0, 2.0)],
            Self::FastMiddle => &[(0.0, 0.5), (0.35, 2.0), (0.65, 2.0), (1.0, 0.5)],
            Self::SlowDown => &[(0.0, 2.0), (1.0, 0.5)],
            Self::SpeedUp => &[(0.0, 0.5), (1.0, 2.0)],
        }
    }

    /// The line it makes over a clip this `long`, from twice as fast to half as fast. `None` for an
    /// even one, and where there are fewer frames than keys.
    pub fn line(self, long: Frames) -> Option<Curve> {
        let shape = self.shape();
        let last = (long - 1) as f64;
        let keys = shape.iter().map(|(share, value)| Key {
            at: (share * last).round() as Frames,
            value: *value,
            ease: Ease::Smooth,
        });
        let fits = long >= shape.len() as Frames;
        Curve::try_from(keys.collect::<Vec<_>>())
            .ok()
            .filter(|_| fits)
    }

    /// The same as the speed of `clip`: as much all in all as the one it has, and no key of it
    /// faster or slower than a clip plays. `None` where that leaves nothing of it.
    fn over(self, clip: &Clip) -> Option<Curve> {
        let goes = goes(clip);
        let mut line = self.line(clip.length).filter(|_| goes > 0.0)?;
        let (mean, whole) = (mean(clip), line.sum(goes) / goes);
        // How far a key is from the mean, and how much of the way there is room for.
        let off = |value: f32| f64::from(value) / whole - 1.0;
        let room = |off: f64| {
            let end = if off > 0.0 { SPEEDS.1 } else { SPEEDS.0 };
            (end / mean - 1.0) / off
        };
        let rooms = line.keys().iter().map(|key| room(off(key.value)));
        let room = rooms.fold(1.0, f64::min);
        line.fit(|value| (mean * (1.0 + room * off(value))) as f32);
        (room > FLAT).then_some(line)
    }

    /// `clip` with this ramp.
    fn given(self, clip: &Clip) -> Clip {
        let mut given = clip.clone();
        given.curves.remove(&Knob::Speed);
        given.speed = clip.speed.signum() * mean(clip);
        if let Some(ramp) = self.over(clip) {
            given.speed = clip.speed.signum();
            given.curves.insert(Knob::Speed, ramp);
        }
        given
    }
}

/// How many frames of its own a clip goes through its part in. Backwards, the last one is the
/// part's first and takes none of it.
fn goes(clip: &Clip) -> f64 {
    (clip.length - Frames::from(clip.speed < 0.0)) as f64
}

/// How fast a clip is all in all.
fn mean(clip: &Clip) -> f64 {
    let goes = goes(clip).max(1.0);
    let mean = clip.speed.abs() * clip.gone(goes) / goes;
    // Keys are kept to seven digits, and a speed that somebody chose has two after the point.
    let said = (mean * 100.0).round() / 100.0;
    if (mean - said).abs() < 1e-5 * mean {
        said
    } else {
        mean
    }
}

/// Take `clip`, which is linked to `was`, along as that becomes `now`: on each frame both are on it
/// is where it was beside it, and at the speed there was where it is alone.
fn follow(clip: &mut Clip, was: &Clip, now: &Clip, of: &Timeline) {
    if !clip.source.is_timed() || clip.speed == 0.0 {
        return;
    }
    let had = clip.clone();
    clip.curves.remove(&Knob::Speed);
    clip.speed = now.speed;
    let begins = now.start - clip.start;
    if let Some(ramp) = now.ramp() {
        let mut keys = ramp.later(begins).keys().to_vec();
        let alone = |at| Key {
            at,
            value: mean(was) as f32,
            ease: Ease::Hold,
        };
        if clip.end() > now.end() {
            keys.iter_mut()
                .last()
                .into_iter()
                .for_each(|key| key.ease = Ease::Hold);
            keys.push(alone(begins + now.length));
        }
        if begins > 0 {
            keys.insert(0, alone(0));
        }
        let keys = Curve::try_from(keys).ok();
        clip.curves.extend(keys.map(|keys| (Knob::Speed, keys)));
    }
    let off = had.second_at(now.start, of.fps) - clip.second_at(now.start, of.fps);
    if off.abs() > 1e-6 {
        clip.from = (clip.from + off).max(0.0);
    }
    // Its other keys stay on what they were on.
    let has = clip.clone();
    let along = |at: Frames| has.into_at(had.second_in(at as f64, of.fps), of.fps);
    for (_, curve) in clip
        .curves
        .iter_mut()
        .filter(|(knob, _)| **knob != Knob::Speed)
    {
        curve.retime(|at| along(at).map_or(at, |at| at.round() as Frames));
    }
    if motion::moves(&had, of.frame) {
        motion::spread(clip);
    }
}

/// The ramp that a clip has over the whole of it, or that what it is linked to has. `None` where
/// its speed has other keys, or they are somewhere else on it.
pub fn ramp_of(timeline: &Timeline, clip: &Clip) -> Option<Ramp> {
    let clip = lead(timeline, &timeline.linked(clip.id)).unwrap_or(clip);
    let Some(is) = clip.ramp() else {
        return Some(Ramp::Even);
    };
    let has = |ramp: &Ramp| {
        let over = ramp.over(clip);
        over.is_some_and(|over| {
            let values = || over.keys().iter().map(|key| key.value);
            let far = values().fold(0.0, f32::max) - values().fold(f32::MAX, f32::min);
            let near = |(is, of): (&Key, &Key)| {
                let on = (is.at - of.at).abs() <= 1 && is.ease == of.ease;
                on && (is.value - of.value).abs() <= NEAR * far
            };
            is.keys().len() == over.keys().len() && is.keys().iter().zip(over.keys()).all(near)
        })
    };
    Ramp::ALL.into_iter().find(has)
}

/// The timeline with each of these clips, and what is linked to it, at this ramp. One that is held
/// goes at the speed it came at first.
pub fn ramping(
    timeline: &Timeline,
    of: Paces<'_>,
    ramp: Ramp,
    shape: impl Fn(&Source) -> Shape,
) -> Timeline {
    let open = &*timeline.unlocked();
    let held = |id: &ClipId| lead(open, &open.linked(*id)).is_none();
    let held = of.ids.iter().copied().filter(held).collect();
    let going = Paces {
        ids: &held,
        keys: Keys::Put,
        ..of
    };
    let mut then = if ramp == Ramp::Even {
        timeline.clone()
    } else {
        pacing_all(timeline, going, shape, |clip, _| clip.speed = 1.0)
    };
    let mut left = of.ids.clone();
    while let Some(id) = left.pop_first() {
        let linked = open.linked(id);
        left.retain(|other| !linked.contains(other));
        let Some(was) = lead(&then, &linked).cloned() else {
            continue;
        };
        let now = ramp.given(&was);
        let changes = setting(&then, &linked, |clip| follow(clip, &was, &now, &then));
        if let Ok(next) = then.apply(&changes) {
            then = next;
        }
    }
    then
}

#[cfg(test)]
mod tests {
    use super::super::tests::{places, set, speeding, ten, with};
    use super::super::{Change, End, trimming};
    use super::*;
    use crate::timeline::RowKind;

    /// The clips the ramps are given to.
    const RAMPS: [Ramp; 4] = [
        Ramp::SlowMiddle,
        Ramp::FastMiddle,
        Ramp::SlowDown,
        Ramp::SpeedUp,
    ];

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
        let keys = timeline.clip(id).unwrap().ramp().into_iter();
        let keys = keys.flat_map(Curve::keys);
        keys.map(|key| (key.at, key.value)).collect()
    }

    fn has(timeline: &Timeline, id: ClipId) -> Option<Ramp> {
        ramp_of(timeline, timeline.clip(id).unwrap())
    }

    /// Where each frame of the timeline is in a clip's source.
    fn seconds(timeline: &Timeline, id: ClipId) -> impl Fn(Frames) -> f64 + use<> {
        let (clip, fps) = (timeline.clip(id).unwrap().clone(), timeline.fps);
        move |at| clip.second_at(at, fps)
    }

    fn near(is: &[(Frames, f32)], want: &[(Frames, f32)]) {
        assert_eq!(is.len(), want.len(), "{is:?}");
        for (is, want) in is.iter().zip(want) {
            assert!(
                is.0 == want.0 && (is.1 - want.1).abs() < 1e-4,
                "{is:?}, {want:?}"
            );
        }
    }

    /// Of 94 frames the way from 2 to a half is 33 at one and a quarter, 27 are at a half, 33 go
    /// back and the last is at 2: 98 in all, so all of it is 94/98 of that. From 2 to a half over
    /// 101 frames is 125 and a half.
    #[test]
    fn a_ramp_comes_to_the_speed_there_was() {
        let (timeline, ids) = with(&[(0, 94), (94, 30)]);
        let then = given(&timeline, &ids[..1], Ramp::SlowMiddle, false);
        let (fast, slow) = (188.0 / 98.0, 47.0 / 98.0);
        near(
            &keys(&then, ids[0]),
            &[(0, fast), (33, slow), (60, slow), (93, fast)],
        );
        assert_eq!(places(&then), places(&timeline));

        let (timeline, ids) = with(&[(0, 101)]);
        let then = given(&timeline, &ids, Ramp::SlowDown, false);
        near(
            &keys(&then, ids[0]),
            &[(0, 202.0 / 125.5), (100, 50.5 / 125.5)],
        );
    }

    /// Whichever way a clip goes, however fast and however long it is.
    #[test]
    fn a_ramp_changes_neither_the_frames_nor_the_part() {
        for long in [1, 3, 4, 5, 31, 94, 100, 1000] {
            let (timeline, ids) = with(&[(7, long), (7 + long, 30)]);
            let id = ids[0];
            for speed in [
                1.0,
                0.25,
                0.5,
                1.7,
                4.0,
                16.0,
                1.0 / 16.0,
                -1.0,
                -0.25,
                -4.0,
                -16.0,
            ] {
                let changes = super::super::setting(&timeline, &set(&[id.0]), |c| c.speed = speed);
                let at = if speed == 1.0 {
                    timeline.clone()
                } else {
                    timeline.apply(&changes).unwrap()
                };
                let was = seconds(&at, id);
                // Backwards, the last frame is where its part begins.
                let ends = [7, 7 + long - Frames::from(speed < 0.0)];
                let mut each = at.clone();
                for ramp in RAMPS.into_iter().chain(RAMPS.into_iter().rev()) {
                    for then in [
                        given(&at, &[id], ramp, true),
                        given(&each, &[id], ramp, false),
                    ] {
                        let what = format!("{ramp:?} at {speed} over {long}");
                        assert_eq!(places(&then), places(&at), "{what}");
                        let now = seconds(&then, id);
                        for end in ends {
                            let off = (now(end) - was(end)).abs();
                            assert!(off < 1e-4 * speed.abs().max(1.0), "{what}: {off} at {end}");
                        }
                        let fast = keys(&then, id);
                        let plays = |v: f32| (SPEEDS.0..=SPEEDS.1).contains(&f64::from(v));
                        assert!(fast.iter().all(|(_, v)| plays(*v)), "{what}: {fast:?}");
                        let room = long >= 4 && (0.1..10.0).contains(&speed.abs());
                        if room {
                            assert_eq!(has(&then, id), Some(ramp), "{what}");
                        }
                        each = then;
                    }
                }
                assert_eq!(
                    given(&each, &[id], Ramp::Even, false),
                    at,
                    "{speed} over {long}"
                );
            }
        }
    }

    /// Ten times as fast, a key at 1.918 times that would be faster than anything goes. There is
    /// room for 0.6 of the 0.918, and so for as much of the 0.520 that the slow part is under it.
    #[test]
    fn a_ramp_with_no_room_is_a_flatter_one() {
        let (timeline, ids) = with(&[(0, 94)]);
        let fast = |speed| {
            let change = |c: &mut Clip| c.speed = speed;
            let changes = super::super::setting(&timeline, &set(&[ids[0].0]), change);
            timeline.apply(&changes).unwrap()
        };
        let then = given(&fast(10.0), &ids, Ramp::SlowMiddle, false);
        near(
            &keys(&then, ids[0]),
            &[(0, 16.0), (33, 6.6), (60, 6.6), (93, 16.0)],
        );
        assert_eq!(has(&then, ids[0]), Some(Ramp::SlowMiddle));
        // At the fastest there is none.
        let then = given(&fast(16.0), &ids, Ramp::SlowMiddle, false);
        assert_eq!(then, fast(16.0));
    }

    /// A sound that begins before its picture and ends after it, and one that is on for less, are
    /// where they were beside it on every frame. What is alone is as it was.
    #[test]
    fn a_sound_stays_in_step_with_its_picture() {
        let (timeline, ids) = with(&[(20, 94)]);
        let picture = ids[0];
        for (start, end) in [
            (20, 114),
            (5, 114),
            (20, 130),
            (5, 130),
            (31, 100),
            (5, 100),
        ] {
            let mut clip = timeline.clip(picture).unwrap().clone();
            (clip.from, clip.link) = (2.0, Some(90));
            let mut sound = clip.clone();
            (sound.id, sound.source) = (ClipId(80), Source::Sound("assets/a.mp4".into()));
            (sound.start, sound.length) = (start, end - start);
            sound.from = 2.0 + timeline.fps.lasts((start - 20) as f64);
            let row = |kind| timeline.outward(kind)[0].id;
            let puts = [(RowKind::Picture, clip), (RowKind::Sound, sound)];
            let puts = puts.map(|(kind, clip)| Change::Put {
                row: row(kind),
                clip,
            });
            let at = timeline.apply(&puts).unwrap();
            let mut then = at.clone();
            // Whichever of the two is chosen.
            for (ramp, id) in RAMPS
                .into_iter()
                .zip([picture, ClipId(80)].into_iter().cycle())
            {
                then = given(&then, &[id], ramp, false);
                assert_eq!(places(&then), places(&at));
                let [saw, heard] = [picture, ClipId(80)].map(|id| seconds(&then, id));
                let was = seconds(&at, ClipId(80));
                for frame in start..=end {
                    let beside = if (20..=114).contains(&frame) {
                        saw(frame)
                    } else {
                        was(frame)
                    };
                    let off = (heard(frame) - beside).abs();
                    assert!(off < 1e-5, "{ramp:?}, {start} to {end}: {off} at {frame}");
                }
                assert_eq!(
                    [picture, ClipId(80)].map(|id| has(&then, id)),
                    [Some(ramp); 2]
                );
            }
            let even = given(&then, &[picture], Ramp::Even, false);
            let (was, now) = (at.clip(ClipId(80)).unwrap(), even.clip(ClipId(80)).unwrap());
            assert!((was.from - now.from).abs() < 1e-5);
            assert_eq!((now.speed, now.ramp()), (1.0, None));
            assert_eq!(even.clip(picture), at.clip(picture));
        }
    }

    #[test]
    fn keys_of_a_hand_s_making_are_no_ramp_s() {
        let (timeline, ids) = with(&[(0, 100)]);
        let id = ids[0];
        let ramped = given(&timeline, &ids, Ramp::SlowDown, false);
        // Trimmed it is on the pictures it was, and another choice is over the rest, at the speed
        // that goes at.
        let short = trimming(&ramped, id, End::Finish, 70, ten);
        let short = ramped.apply(&short).unwrap();
        assert_eq!(has(&short, id), None);
        let again = given(&short, &ids, Ramp::SlowDown, false);
        assert_eq!(
            (places(&again), has(&again, id)),
            (places(&short), Some(Ramp::SlowDown))
        );
        let [was, now] = [&short, &again].map(|t| seconds(t, id)(70));
        assert!((was - now).abs() < 1e-5);

        // Stretched it is the ramp it was, over as long.
        let long = super::super::stretching(&ramped, id, End::Finish, 163, ten);
        let long = ramped.apply(&long).unwrap();
        assert_eq!(has(&long, id), Some(Ramp::SlowDown));

        // One key is turned, and the clip is as long as that makes it.
        let turned = speeding(&timeline, id, 1.0, ten);
        let turned = timeline.apply(&turned).unwrap();
        let of = Paces {
            ids: &set(&[id.0]),
            head: 0,
            keys: Keys::Held,
            rippling: false,
        };
        let turned = given(&turned, &ids, Ramp::SlowDown, false);
        let turned = pacing_all(&turned, of, ten, |c, into| c.turn(Knob::Speed, into, 4.0));
        let clip = turned.clip(id).unwrap();
        assert!(clip.length < 70, "{}", clip.length);
        assert_eq!(has(&turned, id), None);
        let even = given(&turned, &ids, Ramp::Even, false);
        assert_eq!(
            (places(&even), has(&even, id)),
            (places(&turned), Some(Ramp::Even))
        );
        let [was, now] = [&turned, &even].map(|t| seconds(t, id)(clip.length));
        assert!((was - now).abs() < 1e-5);

        // One that is held goes, for as long as it is on, and an even speed leaves it held.
        let held = super::super::setting(&timeline, &set(&[id.0]), |c| c.speed = 0.0);
        let held = timeline.apply(&held).unwrap();
        let goes = given(&held, &ids, Ramp::SpeedUp, false);
        assert_eq!(
            (has(&goes, id), places(&goes)),
            (Some(Ramp::SpeedUp), places(&held))
        );
        assert_eq!(given(&held, &ids, Ramp::Even, false), held);
    }
}
