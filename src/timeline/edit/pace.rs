// SPDX-License-Identifier: AGPL-3.0-or-later

//! How fast a clip goes through its source: all the way through, or by keys.

use super::{Change, Seated, lifted, longest, motion, ripple, seat, setting, whole_of};
use crate::timeline::{Clip, ClipId, End, Frames, Knob, Shape, Source, Timeline};
use std::collections::BTreeSet;

/// The fewest and the most frames a clip can be on from where it begins and stay in its place: to
/// a frame past the end of the one before it, and up to the start of the next, or as far over
/// that as it is already.
fn berth(timeline: &Timeline, id: ClipId) -> (Frames, Frames) {
    let Some((row, clip)) = timeline.find(id) else {
        return (1, Frames::MAX);
    };
    let at = row.clips.partition_point(|c| c.start < clip.start);
    let before = at.checked_sub(1).map_or(0, |i| row.clips[i].end());
    let after = row.clips.get(at + 1);
    let after = after.map_or(Frames::MAX, |next| next.start.max(clip.end()));
    ((before + 1 - clip.start).max(1), after - clip.start)
}

/// Where the keys of a speed are when it has changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keys {
    /// On the pictures they were put on.
    Follow,
    /// The same, but for the one on the playhead's frame, which a hand has there.
    Held,
    /// Where they are put.
    Put,
}

/// Clips whose speed is changed together.
#[derive(Debug, Clone, Copy)]
pub struct Paces<'a> {
    pub ids: &'a BTreeSet<ClipId>,
    /// The frame the playhead is on.
    pub head: Frames,
    pub keys: Keys,
    /// Whether what is after them goes along ([`ripple`]).
    pub rippling: bool,
}

/// What clips that are linked go at the speed of: the first of them that plays, a picture before
/// its sound.
pub(super) fn lead<'a>(timeline: &'a Timeline, linked: &BTreeSet<ClipId>) -> Option<&'a Clip> {
    let mut here = timeline.clips().filter(|c| linked.contains(&c.id));
    here.find(|c| c.source.is_timed() && c.speed != 0.0)
}

/// The timeline with each of these clips, and what is linked to it, as [`keying`] has it. `set` is
/// told how far into the clip the playhead is, or its end nearest that.
pub fn pacing_all(
    timeline: &Timeline,
    of: Paces<'_>,
    shape: impl Fn(&Source) -> Shape,
    set: impl Fn(&mut Clip, Frames),
) -> Timeline {
    let mut then = timeline.clone();
    let timeline = &*timeline.unlocked();
    let mut left = of.ids.clone();
    while let Some(id) = left.first().copied() {
        let linked = timeline.linked(id);
        let here = linked.intersection(&left).copied().collect();
        let lead = lead(timeline, &here).or_else(|| timeline.clip(id));
        left.retain(|other| *other != id && !linked.contains(other));
        let Some(clip) = lead else {
            continue;
        };
        let into = of.head.clamp(clip.start, clip.end() - 1) - clip.start;
        let set = |clip: &mut Clip| set(clip, into);
        let paced = |timeline: &Timeline| match of.keys {
            Keys::Follow => keying(timeline, clip.id, None, &shape, set),
            Keys::Held => keying(timeline, clip.id, Some(into), &shape, set),
            Keys::Put => pacing(timeline, clip.id, &shape, set),
        };
        let changes = if of.rippling {
            ripple::resizing(&then, clip.id, paced)
        } else {
            paced(&then)
        };
        if let Ok(next) = then.apply(&changes) {
            then = next;
        }
    }
    then
}

/// A clip as `set` leaves it, where that puts, takes or moves a key or turns a number. Where its
/// speed is one of them it is as long as [`pacing`] makes it, and **a key of its speed stays on
/// what it was put on in the source**: what a clip slows down for is still that when the way
/// there takes longer. Only the one that a hand puts on the frame `stays` of the clip is there.
pub fn keying(
    timeline: &Timeline,
    id: ClipId,
    stays: Option<Frames>,
    shape: impl Fn(&Source) -> Shape,
    set: impl FnOnce(&mut Clip),
) -> Vec<Change> {
    pacing(timeline, id, shape, |clip| {
        let was = clip.ramp().cloned();
        set(clip);
        if let (Some(ramp), Some(was)) = (clip.curves.get_mut(&Knob::Speed), was) {
            ramp.follow(&was, stays);
        }
    })
}

/// How far into `now` what `was` played `into` frames after its start is, where the two play one
/// part of a source at two speeds.
pub(super) fn along(was: &Clip, now: &Clip, into: f64) -> f64 {
    now.when(was.gone(into) * (was.speed / now.speed).abs())
}

/// `clip` as fast as `to` is on each frame of the timeline, whichever of them begins first.
fn paced(clip: &Clip, to: &Clip) -> Clip {
    let mut paced = clip.clone();
    if clip.source.is_timed() {
        let ramp = to.ramp().map(|ramp| ramp.later(to.start - clip.start));
        paced.curves.remove(&Knob::Speed);
        paced.curves.extend(ramp.map(|ramp| (Knob::Speed, ramp)));
        paced.speed = to.speed;
    }
    paced
}

/// A clip as `set` leaves it, and what is linked to it as fast on each frame, playing the part of
/// the source it played. It is as long as that takes, in its place: a slower one ends where the
/// next begins, and a faster one is no faster than has the part last through the transition it
/// comes in by. The other way round, it plays the same part from its end. Its other keys stay on
/// what they were on, but for those `set` moved.
///
/// A motion is over the whole of it after as it was before ([`motion`]).
///
/// Its length is whole frames, so a part of one is lost each time: a drag through many speeds
/// asks it of the timeline the drag began on.
fn pacing(
    timeline: &Timeline,
    id: ClipId,
    shape: impl Fn(&Source) -> Shape,
    set: impl FnOnce(&mut Clip),
) -> Vec<Change> {
    let timeline = &*timeline.unlocked();
    let Some(mut to) = timeline.clip(id).cloned() else {
        return Vec::new();
    };
    set(&mut to);
    to.settle();
    let clips = lifted(timeline, &timeline.linked(id));
    if (clips.iter()).all(|(_, _, clip)| paced(clip, &to) == *clip) {
        return setting(timeline, &BTreeSet::from([id]), |clip| *clip = to.clone());
    }
    // Backwards, the last frame is the part's first and takes none of it.
    let ends = Frames::from(to.speed < 0.0);
    let mut room = Frames::MAX;
    let mut slower: f64 = 1.0;
    for (_, _, clip) in &clips {
        let (least, most) = berth(timeline, clip.id);
        room = room.min(most - clip.length);
        if least > 1 && clip.source.is_timed() && clip.speed != 0.0 {
            let part = clip.speed.abs() * clip.gone((clip.length - ends) as f64);
            let least = (least - ends) as f64;
            if to.ramp().is_some() {
                slower = slower.min(part / paced(clip, &to).gone(least));
            } else {
                to.speed = to.speed.signum() * to.speed.abs().min(part / least);
            }
        }
    }
    if let Some(ramp) = to.curves.get_mut(&Knob::Speed).filter(|_| slower < 1.0) {
        ramp.fit(|value| (f64::from(value) * slower) as f32);
        to.settle();
    }
    let speed = to.speed;
    let sped = clips.into_iter().map(|(kind, level, was)| {
        let own = if was.id == id { &to } else { &was };
        let mut clip = paced(own, &to);
        if !was.source.is_timed() || paced(&was, &to) == was {
            clip.speed = was.speed;
            return (kind, level, clip);
        }
        if speed * was.speed < 0.0 {
            clip.from = was.second_at(was.end() - 1, timeline.fps).max(0.0);
        }
        let moves = motion::moves(own, timeline.frame);
        if speed != 0.0 && was.speed != 0.0 {
            let now = clip.clone();
            let along = |at: f64| along(&was, &now, at);
            // Never a frame more than the part has.
            let length = along((was.length - ends) as f64) + ends as f64;
            clip.length = whole_of(&clip, length).clamp(1, was.length + room);
            for (knob, curve) in &mut clip.curves {
                if *knob != Knob::Speed && was.curves.get(knob) == Some(curve) {
                    curve.retime(|at| along(at as f64).round() as Frames);
                }
            }
        }
        let (least, _) = berth(timeline, clip.id);
        let seconds = shape(&clip.source).seconds;
        if let Some(longest) = longest(&clip, timeline.fps, seconds) {
            // One that was held near where its source ends begins as much before that as it has
            // to be long.
            let short = (least - longest).max(0);
            clip.from = clip.second_in(-short as f64, timeline.fps).max(0.0);
            clip.length = clip.length.min(longest);
        }
        clip.length = clip.length.max(least);
        if moves {
            motion::spread(&mut clip);
        }
        clip.fit_fades(End::Start);
        (kind, level, clip)
    });
    let sped: Vec<Seated> = sped.collect();
    if sped.iter().all(|(_, _, c)| timeline.clip(c.id) == Some(c)) {
        return Vec::new();
    }
    seat(timeline, sped)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{even, set, ten, with};
    use super::super::{End, cutting, stretching, trimming};
    use super::*;
    use crate::timeline::RowKind;
    use crate::timeline::curve::{Curve, Ease, Key};

    fn curve(keys: &[(Frames, f32, Ease)]) -> Curve {
        let key = |(at, value, ease): &(Frames, f32, Ease)| Key {
            at: *at,
            value: *value,
            ease: *ease,
        };
        Curve::try_from(keys.iter().map(key).collect::<Vec<_>>()).unwrap()
    }

    /// A video of ten seconds at 30 from its second 1, on 10 to 110, with its own sound under it,
    /// and both with these keys of their speed.
    fn ramped(keys: &[(Frames, f32, Ease)]) -> (Timeline, ClipId, ClipId) {
        let (timeline, ids) = with(&[(10, 100)]);
        let mut clip = timeline.clip(ids[0]).unwrap().clone();
        clip.curves.insert(Knob::Speed, curve(keys));
        clip.link = Some(90);
        let mut sound = clip.clone();
        (sound.id, sound.source) = (ClipId(80), Source::Sound("assets/a.mp4".into()));
        let row = |kind| timeline.outward(kind)[0].id;
        let puts = [(RowKind::Picture, clip), (RowKind::Sound, sound)];
        let puts = puts.map(|(kind, clip)| Change::Put {
            row: row(kind),
            clip,
        });
        (timeline.apply(&puts).unwrap(), ids[0], ClipId(80))
    }

    const SLOW: [(Frames, f32, Ease); 4] = [
        (0, 2.0, Ease::Smooth),
        (30, 0.5, Ease::Hold),
        (60, 0.5, Ease::In),
        (90, 2.0, Ease::Hold),
    ];

    fn seconds(timeline: &Timeline, id: ClipId) -> Vec<(Frames, f64)> {
        let clip = timeline.clip(id).unwrap();
        let on = clip.start..clip.end();
        on.map(|at| (at, clip.second_at(at, timeline.fps)))
            .collect()
    }

    fn at(timeline: &Timeline, id: ClipId, knob: Knob) -> Vec<Frames> {
        let keys = timeline.clip(id).unwrap().curves[&knob].keys().iter();
        keys.map(|key| key.at).collect()
    }

    fn after(timeline: &Timeline, changes: &[Change]) -> Timeline {
        assert!(!changes.is_empty());
        timeline.apply(changes).unwrap()
    }

    /// 30 frames smoothly from 2 to a half are 37.5, the 30 at a half 15, 30 more back to 2 by a
    /// cube 26.25, and 10 at 2 are 20.
    #[test]
    fn a_clip_is_where_its_keys_have_taken_it() {
        let (timeline, id, _) = ramped(&SLOW);
        let clip = timeline.clip(id).unwrap();
        for (frame, gone) in [(0, 0.0), (30, 37.5), (60, 52.5), (90, 78.75), (100, 98.75)] {
            let second = 1.0 + gone / 30.0;
            assert!((clip.second_at(10 + frame, timeline.fps) - second).abs() < 1e-9);
            let into = clip.into_at(second, timeline.fps).unwrap();
            assert!((into - frame as f64).abs() < 1e-6, "{into} for {frame}");
        }
    }

    #[test]
    fn a_ramp_is_kept_in_a_file_and_put_right_on_the_way_out() {
        let (timeline, id, _) = ramped(&SLOW);
        let text = serde_json::to_string(&timeline).unwrap();
        let read = |text: &str| serde_json::from_str::<Timeline>(text).unwrap();
        assert_eq!(read(&text), timeline);
        // The keys say how fast, whatever else the file says, and one that is held has none.
        let keyed = "\"from\":1.0,";
        assert!(text.contains(keyed));
        for (speed, is, moves) in [("-3.0", -1.0, true), ("0.0", 0.0, false)] {
            let text = text.replace(keyed, &format!("{keyed}\"speed\":{speed},"));
            let timeline = read(&text);
            let clip = timeline.clip(id).unwrap();
            assert_eq!((clip.speed, clip.ramp().is_some()), (is, moves));
        }
    }

    #[test]
    fn a_cut_and_a_trim_leave_every_frame_on_the_picture_it_had() {
        for speed in [1.0, -1.0] {
            let (timeline, id, sound) = ramped(&SLOW);
            let changes = pacing(&timeline, id, ten, |c| c.speed = speed);
            let timeline = timeline.apply(&changes).unwrap();
            let was = seconds(&timeline, id);
            let same = |now: &[(Frames, f64)]| {
                for (at, second) in now {
                    let (_, had) = was.iter().find(|(on, _)| on == at).unwrap();
                    assert!((second - had).abs() < 1e-9, "{at}: {second} for {had}");
                }
            };
            for frame in [11, 25, 40, 55, 71, 99, 109] {
                let cut = after(&timeline, &cutting(&timeline, &set(&[]), frame));
                let halves: Vec<_> = (cut.outward(RowKind::Picture)[0].clips.iter())
                    .flat_map(|c| seconds(&cut, c.id))
                    .collect();
                assert_eq!(halves.len(), 100);
                same(&halves);
                for end in [End::Start, End::Finish] {
                    let short = after(&timeline, &trimming(&timeline, id, end, frame, ten));
                    same(&seconds(&short, id));
                    assert_eq!(seconds(&short, id), seconds(&short, sound));
                    // And out again as it was, the keys that were cut off with it.
                    let back = if end == End::Start { 10 } else { 110 };
                    let long = after(&short, &trimming(&short, id, end, back, ten));
                    assert_eq!(seconds(&long, id).len(), 100);
                    same(&seconds(&long, id));
                }
            }
        }
    }

    #[test]
    fn a_trim_goes_as_far_as_there_is_source_at_the_speed_it_goes_there() {
        let (timeline, id, _) = ramped(&SLOW);
        // From second 1 there are 270 frames of it. 98.75 are gone by the clip's end, and the
        // other 171.25 go by two at a time: 85.6 frames. Before it are 30, at two as well.
        let long = after(&timeline, &trimming(&timeline, id, End::Finish, 999, ten));
        assert_eq!(long.clip(id).unwrap().end(), 110 + 85);
        let long = after(&timeline, &trimming(&timeline, id, End::Start, -99, ten));
        assert_eq!(long.clip(id).unwrap().start, 0);
        let (mut timeline, id, _) = ramped(&SLOW);
        for row in &mut timeline.rows {
            row.clips.iter_mut().for_each(|c| c.start += 50);
        }
        let long = after(&timeline, &trimming(&timeline, id, End::Start, 0, ten));
        let clip = long.clip(id).unwrap();
        assert_eq!((clip.start, clip.from), (60 - 15, 0.0));
    }

    #[test]
    fn a_key_put_at_a_plain_speed_changes_nothing_that_is_seen() {
        let (timeline, ids) = with(&[(10, 77)]);
        let timeline = after(&timeline, &pacing(&timeline, ids[0], ten, even(1.0 / 3.0)));
        assert_eq!(timeline.clip(ids[0]).unwrap().length, 231);
        let key = |c: &mut Clip| c.key(Knob::Speed, 50);
        let keyed = after(&timeline, &keying(&timeline, ids[0], Some(40), ten, key));
        let clip = keyed.clip(ids[0]).unwrap();
        assert_eq!((clip.length, clip.speed), (231, 1.0));
        for ((_, a), (_, b)) in seconds(&timeline, ids[0])
            .iter()
            .zip(seconds(&keyed, ids[0]))
        {
            assert!((a - b).abs() < 1e-6);
        }
        // Taken away again it goes on as it was there.
        let taken = |c: &mut Clip| c.unkey(Knob::Speed, 50);
        let plain = after(&keyed, &keying(&keyed, ids[0], None, ten, taken));
        let clip = plain.clip(ids[0]).unwrap();
        assert!(clip.ramp().is_none() && (clip.speed - 1.0 / 3.0).abs() < 1e-7);
        assert_eq!(clip.length, 231);
    }

    /// The slow part slower. From 2 to a quarter smoothly the 37.5 to it are 33.3 frames; from 33,
    /// at 37.125, the 15.375 to its end are 61.5; and from 95, at 52.625, the way out is 26.125 at
    /// 0.25 + 1.75 / 4 a frame, 38.
    #[test]
    fn turning_a_key_keeps_the_part_and_what_every_key_is_on() {
        let (mut timeline, id, sound) = ramped(&SLOW);
        for row in &mut timeline.rows {
            for clip in &mut row.clips {
                let turn = curve(&[(30, 0.1, Ease::Smooth), (75, 0.2, Ease::Smooth)]);
                clip.curves.insert(Knob::Turn, turn);
            }
        }
        let was = timeline.clip(id).unwrap().clone();
        let slower = |c: &mut Clip| {
            c.turn(Knob::Speed, 40, 0.25);
            c.turn(Knob::Speed, 70, 0.25);
        };
        let now = after(&timeline, &keying(&timeline, id, None, ten, slower));
        assert_eq!(at(&now, id, Knob::Speed), [0, 33, 95, 133]);
        let clip = now.clip(id).unwrap();
        let end = clip.second_at(clip.end(), now.fps);
        let part = was.second_at(was.end(), now.fps);
        assert!(
            end <= part + 1e-6 && end > part - 2.0 / 30.0,
            "{end} of {part}"
        );
        for (a, b) in [(30, 0), (75, 1)] {
            let key = at(&now, id, Knob::Turn)[b];
            let (a, b) = (
                was.second_at(10 + a, now.fps),
                clip.second_at(10 + key, now.fps),
            );
            assert!((a - b).abs() < 0.5 / 30.0, "{a} is at {b}");
        }
        assert_eq!(seconds(&now, id), seconds(&now, sound));

        // A key in hand is where the hand is, and the ones after it stay on what they are on.
        let moved = |c: &mut Clip| c.curves.get_mut(&Knob::Speed).unwrap().shift_key(30, 20);
        let now = after(&timeline, &keying(&timeline, id, Some(20), ten, moved));
        let keys = at(&now, id, Knob::Speed);
        assert_eq!(keys[..2], [0, 20]);
        let clip = now.clip(id).unwrap();
        for (k, was_at) in [(2, 60), (3, 90)] {
            let (a, b) = (
                was.second_at(10 + was_at, now.fps),
                clip.second_at(10 + keys[k], now.fps),
            );
            assert!((a - b).abs() < 1.0 / 30.0, "{a} is at {b}");
        }
        assert_eq!(seconds(&now, id), seconds(&now, sound));
    }

    #[test]
    fn a_slower_ramp_ends_where_the_next_clip_begins() {
        let (timeline, ids) = with(&[(0, 30), (40, 20)]);
        let slow = |c: &mut Clip| {
            c.curves
                .insert(Knob::Speed, curve(&[(0, 0.5, Ease::Smooth)]));
        };
        let now = after(&timeline, &pacing(&timeline, ids[0], ten, slow));
        assert_eq!(now.clip(ids[0]).unwrap().end(), 40);
        // A plain speed again: it is 20 frames at 1, and no more of the part comes back.
        let now = after(&now, &pacing(&now, ids[0], ten, even(1.0)));
        assert_eq!(now.clip(ids[0]).unwrap().length, 20);
    }

    /// The second is 30 frames, its first ten under the first clip: it cannot be over before
    /// frame 31 of the timeline, 11 of its own, and has 30 of its source to play by then.
    #[test]
    fn a_fast_ramp_lasts_through_the_transition_it_comes_in_by() {
        let (timeline, ids) = with(&[(0, 30), (20, 30)]);
        let fast = |c: &mut Clip| {
            let keys = curve(&[(0, 16.0, Ease::Hold), (5, 8.0, Ease::Hold)]);
            c.curves.insert(Knob::Speed, keys);
        };
        let now = after(&timeline, &pacing(&timeline, ids[1], ten, fast));
        let clip = now.clip(ids[1]).unwrap();
        assert_eq!((clip.length, clip.from), (11, 1.0));
        assert!((clip.second_at(clip.end(), now.fps) - 2.0).abs() < 1e-6);
        // Five at twice the speed of the six after them.
        let keys: Vec<f32> = clip
            .ramp()
            .unwrap()
            .keys()
            .iter()
            .map(|k| k.value)
            .collect();
        assert!((keys[0] - 3.75).abs() < 1e-6 && (keys[1] - 1.875).abs() < 1e-6);
    }

    #[test]
    fn the_other_way_round_a_ramp_plays_the_same_part_as_fast_on_each_frame() {
        let (timeline, id, sound) = ramped(&SLOW);
        let turned = |timeline: &Timeline| {
            let flip = |c: &mut Clip| c.speed = -c.speed;
            after(timeline, &pacing(timeline, id, ten, flip))
        };
        let back = turned(&timeline);
        let (was, now) = (seconds(&timeline, id), seconds(&back, id));
        assert_eq!(now.len(), 100);
        assert!((now[0].1 - was[99].1).abs() < 1e-9 && (now[99].1 - was[0].1).abs() < 1e-9);
        assert_eq!(at(&back, id, Knob::Speed), at(&timeline, id, Knob::Speed));
        assert_eq!(now, seconds(&back, sound));
        for (a, b) in seconds(&turned(&back), id).iter().zip(was) {
            assert!((a.1 - b.1).abs() < 1e-9);
        }
        // Held it is one picture and has no keys, and none can be given it.
        let hold = |c: &mut Clip| {
            c.speed = 0.0;
            c.key(Knob::Speed, 20);
        };
        let held = after(&timeline, &pacing(&timeline, id, ten, hold));
        let clip = held.clip(id).unwrap();
        assert!(clip.ramp().is_none() && clip.speed == 0.0);
        assert_eq!(clip.length, 100);
    }

    #[test]
    fn stretching_a_ramp_plays_the_same_part_over_the_new_length() {
        let (timeline, id, sound) = ramped(&SLOW);
        let part = timeline.clip(id).unwrap().second_at(110, timeline.fps);
        let long = after(&timeline, &stretching(&timeline, id, End::Finish, 210, ten));
        let clip = long.clip(id).unwrap();
        assert_eq!(at(&long, id, Knob::Speed), [0, 60, 120, 180]);
        let fast: Vec<f32> = clip
            .ramp()
            .unwrap()
            .keys()
            .iter()
            .map(|k| k.value)
            .collect();
        assert_eq!(fast, [1.0, 0.25, 0.25, 1.0]);
        assert!((clip.second_at(210, long.fps) - part).abs() < 1e-6);
        assert_eq!(seconds(&long, id), seconds(&long, sound));
        // Any shorter the fast parts would have to be faster than anything goes.
        let short = after(&timeline, &stretching(&timeline, id, End::Finish, 1, ten));
        let clip = short.clip(id).unwrap();
        let fast = clip.ramp().unwrap().keys().iter().map(|k| k.value);
        let fast = fast.fold(0.0, f32::max);
        assert!((12.0..=16.0).contains(&fast), "{fast} over {}", clip.length);
        assert_eq!(seconds(&short, id), seconds(&short, sound));
    }
}
