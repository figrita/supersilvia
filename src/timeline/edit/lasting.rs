// SPDX-License-Identifier: AGPL-3.0-or-later

//! Clips as long as they are asked to be.

use super::{ripple, trimming};
use crate::timeline::{Clip, ClipId, End, Frames, Shape, Source, Timeline};
use std::collections::BTreeSet;

/// The timeline with the end of each of `ids` where it is as long as `to` says, and the clips that
/// was done to: those and what is linked to them. Each goes as far as it has something to play and
/// up to the clip after it, or `rippling` with that and all the rest going along. A hand that draws
/// an end over the next clip makes a transition, and a length that was only asked for makes none.
pub fn lasting(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    to: impl Fn(&Clip) -> Frames,
    rippling: bool,
    shape: impl Fn(&Source) -> Shape,
) -> (Timeline, BTreeSet<ClipId>) {
    let (mut after, mut done) = (timeline.clone(), BTreeSet::new());
    let mut clips: Vec<&Clip> = timeline.clips().filter(|c| ids.contains(&c.id)).collect();
    clips.sort_by_key(|c| c.start);
    for clip in clips.into_iter().map(|c| c.id) {
        if done.contains(&clip) {
            continue;
        }
        let hand = if rippling {
            ripple::group(timeline, clip)
        } else {
            timeline.linked(clip)
        };
        let ending = |at: Frames| {
            let changes = if rippling {
                ripple::trimming(&after, clip, End::Finish, at, &shape)
            } else {
                trimming(&after, clip, End::Finish, at, &shape)
            };
            after.apply(&changes).ok()
        };
        // Words may have gone with the picture they were over.
        let end = after.clip(clip).map(|now| now.start + to(now).max(1));
        let then = end.and_then(ending).and_then(|then| {
            let more = hand.iter().map(|id| over(&then, *id) - over(&after, *id));
            match more.max() {
                Some(more) if more > 0 => ending(then.clip(clip)?.end() - more),
                _ => Some(then),
            }
        });
        if let Some(then) = then {
            after = then;
        }
        done.extend(hand);
    }
    (after, done)
}

/// For how many frames the clip after this one is on as well.
fn over(timeline: &Timeline, id: ClipId) -> Frames {
    let over = timeline.find(id).and_then(|(row, clip)| {
        let next = row.clips.iter().skip_while(|c| c.id != id).nth(1)?;
        Some((clip.end() - next.start).max(0))
    });
    over.unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{places, set, ten, with};
    use super::*;
    use crate::timeline::edit::{setting, speeding};

    fn long(timeline: &Timeline, ids: &[u32], to: Frames, rippling: bool) -> Timeline {
        lasting(timeline, &set(ids), |_| to, rippling, ten).0
    }

    #[test]
    fn every_clip_is_as_long_as_it_is_asked_to_be() {
        // Ten seconds of 30 frames, and each begins a second into them: 270 are left.
        let (timeline, ids) = with(&[(0, 150), (150, 100), (300, 60), (400, 30)]);
        let [a, b, c, d] = [0, 1, 2, 3].map(|i| ids[i].0);
        // They begin where they did, and leave a gap or fill one.
        let is = long(&timeline, &[a, b, c, d], 90, false);
        assert_eq!(places(&is), [[(0, 90), (150, 240), (300, 390), (400, 490)]]);
        // As far as the next one, and as far as there is something to play.
        let is = long(&timeline, &[b, c, d], 500, false);
        assert_eq!(
            places(&is),
            [[(0, 150), (150, 300), (300, 400), (400, 670)]]
        );
        // What crosses goes on crossing for as long as it did.
        let (crossing, two) = with(&[(0, 100), (90, 60)]);
        let is = long(&crossing, &[two[0].0], 200, false);
        assert_eq!(places(&is), [[(0, 100), (90, 150)]]);
        let is = long(&timeline, &[a], 0, false);
        assert_eq!(places(&is), [[(0, 1), (150, 250), (300, 360), (400, 430)]]);
    }

    #[test]
    fn what_comes_after_each_goes_along_where_it_ripples() {
        let (timeline, ids) = with(&[(0, 150), (150, 100), (250, 60), (400, 30)]);
        let [a, b, c, d] = [0, 1, 2, 3].map(|i| ids[i].0);
        // One after another as they were, with the gap there was before the last.
        let is = long(&timeline, &[a, b, c, d], 90, true);
        assert_eq!(places(&is), [[(0, 90), (90, 180), (180, 270), (360, 450)]]);
        let is = long(&timeline, &[a, b, c, d], 200, true);
        let three = [(0, 200), (200, 400), (400, 600)];
        assert_eq!(places(&is), [[&three[..], &[(690, 890)]].concat()]);
        // One alone.
        let is = long(&timeline, &[b], 40, true);
        assert_eq!(
            places(&is),
            [[(0, 150), (150, 190), (190, 250), (340, 370)]]
        );
    }

    #[test]
    fn a_clip_goes_with_what_is_linked_to_it_and_plays_what_it_did() {
        let (timeline, ids) = with(&[(0, 60), (100, 60)]);
        let linked = setting(&timeline, &set(&[ids[0].0, ids[1].0]), |c| {
            c.link = Some(77);
        });
        let linked = timeline.apply(&linked).unwrap();
        // Two that are linked are drawn once, both as far as the first.
        let (is, done) = lasting(&linked, &set(&[ids[0].0, ids[1].0]), |_| 45, false, ten);
        assert_eq!(places(&is), [[(0, 45), (100, 145)]]);
        assert_eq!(done.len(), 2);
        // At twice the speed nine seconds are half as long.
        let sped = timeline
            .apply(&speeding(&timeline, ids[1], 2.0, ten))
            .unwrap();
        let is = long(&sped, &[ids[1].0], 900, false);
        assert_eq!(places(&is)[0][1], (100, 235));
        assert_eq!(is.clip(ids[1]).unwrap().from, 1.0);
    }
}
