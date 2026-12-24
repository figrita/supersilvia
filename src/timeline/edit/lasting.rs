// SPDX-License-Identifier: AGPL-3.0-or-later

//! A clip as long as it is asked to be.

use super::pace::berth;
use super::{Change, trimming};
use crate::timeline::{ClipId, End, Frames, Shape, Source, Timeline};

/// The end of a clip and of what is linked to it where the clip is `long` frames, as far as there is
/// something to play and up to the clip after it. A hand that draws an end over the next clip makes a
/// transition, and a length that was only asked for makes none.
pub fn lasting(
    timeline: &Timeline,
    id: ClipId,
    long: Frames,
    shape: impl Fn(&Source) -> Shape,
) -> Vec<Change> {
    let timeline = &*timeline.unlocked();
    let Some(clip) = timeline.clip(id) else {
        return Vec::new();
    };
    let linked = timeline.linked(id);
    let linked = linked.iter().filter_map(|id| timeline.clip(*id));
    let room = linked.map(|clip| berth(timeline, clip.id).1 - clip.length);
    let longer = (long.max(1) - clip.length).min(room.min().unwrap_or(0));
    trimming(timeline, id, End::Finish, clip.end() + longer, shape)
}

#[cfg(test)]
mod tests {
    use super::super::ripple::{Along, resizing};
    use super::super::tests::{places, set, ten, with};
    use super::*;
    use crate::timeline::edit::{pacing, setting};

    fn long(timeline: &Timeline, id: ClipId, to: Frames, rippling: bool) -> Timeline {
        let mut along = Along::default();
        let along = rippling.then_some(&mut along);
        let changes = resizing(timeline, id, along, |timeline| {
            lasting(timeline, id, to, ten)
        });
        timeline.apply(&changes).unwrap()
    }

    #[test]
    fn a_clip_is_as_long_as_it_is_asked_to_be() {
        // Ten seconds of 30 frames, and each begins a second into them: 270 are left.
        let (timeline, ids) = with(&[(0, 150), (150, 100), (300, 60), (400, 30)]);
        let is = |n: usize, to| places(&long(&timeline, ids[n], to, false))[0][n];
        // It begins where it did, and leaves a gap or fills one.
        assert_eq!([is(0, 90), is(1, 120)], [(0, 90), (150, 270)]);
        assert_eq!(is(0, 0), (0, 1));
        // As far as the next one, and as far as there is something to play.
        assert_eq!([is(0, 500), is(1, 500)], [(0, 150), (150, 300)]);
        assert_eq!(is(3, 500), (400, 670));
        // What crosses goes on crossing for as long as it did.
        let (crossing, two) = with(&[(0, 100), (90, 60)]);
        let is = long(&crossing, two[0], 200, false);
        assert_eq!(places(&is), [[(0, 100), (90, 150)]]);
    }

    #[test]
    fn what_comes_after_goes_along_where_it_ripples() {
        let (timeline, ids) = with(&[(0, 150), (150, 100), (250, 60), (400, 30)]);
        let is = long(&timeline, ids[1], 40, true);
        let shorter = [(0, 150), (150, 190), (190, 250), (340, 370)];
        assert_eq!(places(&is), [shorter]);
        let is = long(&timeline, ids[1], 200, true);
        let longer = [(0, 150), (150, 350), (350, 410), (500, 530)];
        assert_eq!(places(&is), [longer]);
    }

    #[test]
    fn a_clip_goes_with_what_is_linked_to_it_and_plays_what_it_did() {
        let (timeline, ids) = with(&[(0, 60), (100, 60)]);
        let linked = setting(&timeline, &set(&[ids[0].0, ids[1].0]), |c| {
            c.link = Some(77);
        });
        let linked = timeline.apply(&linked).unwrap();
        let is = long(&linked, ids[0], 45, false);
        assert_eq!(places(&is), [[(0, 45), (100, 145)]]);
        // At twice the speed nine seconds are half as long.
        let sped = timeline
            .apply(&pacing(&timeline, ids[1], 2.0, ten))
            .unwrap();
        let is = long(&sped, ids[1], 900, false);
        assert_eq!(places(&is)[0][1], (100, 235));
        assert_eq!(is.clip(ids[1]).unwrap().from, 1.0);
    }
}
