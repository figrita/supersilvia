// SPDX-License-Identifier: AGPL-3.0-or-later

//! Two clips that meet, made to give way to each other, and how long that lasts.
//!
//! **Nothing moves for it.** The cut stays the middle of the crossing and what comes after stays
//! where it is, so words and music on other rows keep their time. The clip before plays on past
//! the cut and the one after begins ahead of it, each from what its file has there. Where the one
//! has too little the other gives more, and where neither has enough a picture stands still, on
//! its last frame or its first. A sound has nothing to stand still on, so its crossing is only as
//! long as there is sound for.

use super::{Change, restating, source_left, trimmed};
use crate::timeline::{Clip, ClipId, End, Frames, Row, RowKind, Shape, Source, Timeline};
use std::collections::BTreeSet;

/// The clip before `id` on its row, where the two meet or cross, and how many frames they cross
/// for: none where they only meet.
pub fn before(timeline: &Timeline, id: ClipId) -> Option<(ClipId, Frames)> {
    let (row, _) = timeline.find(id)?;
    let (first, second) = pair(row, id)?;
    Some((first.id, first.end() - second.start))
}

/// `id` and the clip before it on `row`, where they meet or cross.
fn pair(row: &Row, id: ClipId) -> Option<(&Clip, &Clip)> {
    let at = row.clips.iter().position(|c| c.id == id)?;
    let (first, second) = (row.clips.get(at.checked_sub(1)?)?, &row.clips[at]);
    (first.end() >= second.start).then_some((first, second))
}

/// Every one of `ids` crossing with the clip it meets for `long` frames, given how many it does
/// already, and their own sounds with them. Worked out from `began`, the timeline a drag began on,
/// as what is left to change in `now`.
pub fn crossing(
    now: &Timeline,
    began: &Timeline,
    ids: &BTreeSet<ClipId>,
    long: impl Fn(Frames) -> Frames,
    shape: impl Fn(&Source) -> Shape,
) -> Vec<Change> {
    let mut named = ids.clone();
    let mut after = began.clone();
    let firsts: BTreeSet<ClipId> = (ids.iter())
        .filter_map(|id| Some(before(began, *id)?.0))
        .collect();
    let (firsts, seconds) = (began.with_links(&firsts), began.with_links(ids));
    let meeting: Vec<ClipId> = (began.clips())
        .filter(|c| seconds.contains(&c.id))
        .filter(|c| before(began, c.id).is_some_and(|(first, _)| firsts.contains(&first)))
        .map(|c| c.id)
        .collect();
    for id in meeting {
        let Some((row, _)) = after.find(id) else {
            continue;
        };
        let Some((first, second)) = pair(row, id) else {
            continue;
        };
        let over = first.end() - second.start;
        let left = |clip: &Clip, end| {
            source_left(clip, end, after.fps, shape(&clip.source).seconds).unwrap_or(Frames::MAX)
        };
        let left = (left(first, End::Finish), left(second, End::Start));
        let (end, start) = around(row, id, long(over).max(0), left);
        let put = |clip: &Clip, side, by| Change::Put {
            row: row.id,
            clip: trimmed(clip.clone(), side, by, after.fps),
        };
        let changes = [
            put(first, End::Finish, end - first.end()),
            put(second, End::Start, start - second.start),
        ];
        named.extend([first.id, second.id]);
        if let Ok(next) = after.apply(&changes) {
            after = next;
        }
    }
    restating(now, &after, &named)
}

/// Where the clip before `id` ends and `id` begins for the two to cross for `long` frames about
/// the middle of where they do. `left` is how much further out the source of each goes.
///
/// Neither covers the other whole, and neither reaches a third clip.
fn around(row: &Row, id: ClipId, long: Frames, left: (Frames, Frames)) -> (Frames, Frames) {
    let at = row.clips.iter().position(|c| c.id == id).unwrap_or(0);
    let (first, second) = (&row.clips[at - 1], &row.clips[at]);
    let third = at.checked_sub(2).and_then(|i| row.clips.get(i));
    let next = row.clips.get(at + 1);
    let soonest = (first.start + 1).max(third.map_or(0, Clip::end));
    let latest = (second.end() - 1).min(next.map_or(Frames::MAX, |c| c.start));
    // Each as far as it may go, the one making up for what the other has not.
    let meet = |start: Frames, soonest: Frames, latest: Frames| {
        let start = start.max(soonest);
        let end = (start + long).min(latest);
        (end, (end - long).max(soonest).min(start))
    };
    let middle = second.start + (first.end() - second.start) / 2;
    let (end, start) = meet(
        middle - long / 2,
        soonest.max(second.start.saturating_sub(left.1)),
        latest.min(first.end().saturating_add(left.0)),
    );
    let short = long - (end - start);
    if row.kind == RowKind::Sound || short == 0 {
        return (end, start);
    }
    meet(start - short / 2, soonest, latest)
}

#[cfg(test)]
mod tests {
    use super::super::linking;
    use super::super::tests::{places, set, ten, with};
    use super::*;

    /// `ids` crossing for `long`, however long they do already.
    fn crossed(timeline: &Timeline, ids: &[u32], long: Frames, seconds: f64) -> Timeline {
        let shape = |s: &Source| Shape {
            seconds: Some(seconds),
            ..ten(s)
        };
        let changes = crossing(timeline, timeline, &set(ids), |_| long, shape);
        timeline.apply(&changes).unwrap()
    }

    /// `id` beginning at `second` of its file.
    fn from(timeline: &Timeline, id: ClipId, second: f64) -> Timeline {
        let changes = super::super::setting(timeline, &BTreeSet::from([id]), |c| c.from = second);
        timeline.apply(&changes).unwrap()
    }

    #[test]
    fn a_cut_is_the_middle_of_what_it_becomes() {
        // Each begins a second into ten seconds of file, so there is some on both sides.
        let (cut, ids) = with(&[(0, 60), (60, 60), (120, 60)]);
        let fade = crossed(&cut, &[ids[1].0], 15, 10.0);
        assert_eq!(places(&fade), [[(0, 68), (53, 120), (120, 180)]]);
        let second = fade.clip(ids[1]).unwrap();
        assert!(
            (second.from - (1.0 - 7.0 / 30.0)).abs() < 1e-9,
            "the same picture at 60"
        );
        // Longer, shorter and gone, about the same place.
        let longer = crossed(&fade, &[ids[1].0], 30, 10.0);
        assert_eq!(places(&longer), [[(0, 75), (45, 120), (120, 180)]]);
        assert_eq!(places(&crossed(&fade, &[ids[1].0], 0, 10.0)), places(&cut));
        // One that begins the row, and one with a gap before it, meet nothing.
        assert_eq!(crossed(&cut, &[ids[0].0], 15, 10.0), cut);
        let (apart, ids) = with(&[(0, 60), (61, 60)]);
        assert_eq!(before(&apart, ids[1]), None);
        assert_eq!(crossed(&apart, &[ids[1].0], 15, 10.0), apart);
    }

    #[test]
    fn one_file_makes_up_for_what_the_other_has_not() {
        let (cut, ids) = with(&[(0, 60), (60, 60)]);
        let second = ids[1].0;
        // The first has played its three seconds out: the second gives all of it.
        assert_eq!(
            places(&crossed(&cut, &[second], 15, 3.0)),
            [[(0, 60), (45, 120)]]
        );
        // The second is at its file's beginning: the first gives all of it.
        let begun = from(&cut, ids[1], 0.0);
        assert_eq!(
            places(&crossed(&begun, &[second], 15, 10.0)),
            [[(0, 75), (60, 120)]]
        );
        // Neither has any: a picture stands still at both ends.
        assert_eq!(
            places(&crossed(&begun, &[second], 15, 3.0)),
            [[(0, 68), (53, 120)]]
        );
        // Four frames before the second begins, and none after the first.
        let little = from(&cut, ids[1], 4.0 / 30.0);
        assert_eq!(
            places(&crossed(&little, &[second], 15, 3.0)),
            [[(0, 66), (51, 120)]]
        );
    }

    #[test]
    fn a_crossing_reaches_no_third_clip_and_covers_none_whole() {
        let (cut, ids) = with(&[(0, 60), (60, 10), (70, 60)]);
        // The first may not hide the last frame of the second, nor the second all of the first.
        let wide = crossed(&cut, &[ids[1].0], 90, 10.0);
        assert_eq!(places(&wide), [[(0, 69), (1, 70), (70, 130)]]);
        // Every cut of a row at once, a short clip in between.
        let all = crossed(&cut, &[ids[0].0, ids[1].0, ids[2].0], 8, 10.0);
        assert_eq!(places(&all), [[(0, 64), (56, 74), (66, 130)]]);
    }

    #[test]
    fn their_own_sounds_cross_with_them_for_as_long_as_there_is_sound() {
        let (cut, ids) = with(&[(0, 60), (60, 60)]);
        let row = cut.outward(RowKind::Sound)[0].id;
        let sound = |id, start| {
            let mut clip = Clip::new(ClipId(id), Source::Sound("assets/a.mp4".into()), start, 60);
            clip.from = 1.0;
            Change::Put { row, clip }
        };
        let cut = cut.apply(&[sound(50, 0), sound(51, 60)]).unwrap();
        let heard = |timeline: &Timeline| {
            let row = timeline.row(row).unwrap();
            let places = row.clips.iter().map(|c| (c.start, c.end()));
            places.collect::<Vec<_>>()
        };
        let alone = crossed(&cut, &[ids[1].0], 15, 10.0);
        assert_eq!(heard(&alone), [(0, 60), (60, 120)], "music is nobody's own");
        let own = [[ids[0].0, 50], [ids[1].0, 51]];
        let cut = own.iter().fold(cut, |timeline, pair| {
            timeline.apply(&linking(&timeline, &set(pair))).unwrap()
        });
        assert_eq!(
            heard(&crossed(&cut, &[ids[1].0], 15, 10.0)),
            [(0, 68), (53, 120)]
        );
        // Three seconds of file: the first has no more to say, and the second begins at its own.
        let begun = from(&from(&cut, ids[1], 0.0), ClipId(51), 0.0);
        let still = crossed(&begun, &[ids[1].0], 15, 3.0);
        assert_eq!(places(&still), [[(0, 68), (53, 120)]]);
        assert_eq!(heard(&still), [(0, 60), (60, 120)]);
    }

    #[test]
    fn a_drag_is_worked_out_from_where_it_began() {
        let (cut, ids) = with(&[(0, 60), (60, 60)]);
        let mut now = cut.clone();
        // Out past what the first clip's other end allows, and back again.
        for (long, place) in [(200, (1, 119)), (15, (53, 68)), (0, (60, 60))] {
            let changes = crossing(&now, &cut, &set(&[ids[1].0]), |_| long, ten);
            now = now.apply(&changes).unwrap();
            let there = &places(&now)[0];
            assert_eq!((there[1].0, there[0].1), place);
        }
        assert_eq!(now, cut);
    }
}
