// SPDX-License-Identifier: AGPL-3.0-or-later

//! Clips cut to the beats of the music: one after another, each for so many beats.

use super::{Change, lifted, longest, pushed, seat};
use crate::timeline::{Clip, ClipId, Fps, Frames, RowKind, Shape, Source, Timeline};
use std::collections::{BTreeMap, BTreeSet};

/// The beats of music and, past the last of them, the ones it would have gone on with.
struct Beats<'a> {
    heard: &'a [Frames],
    /// Frames from one to the next, about.
    apart: f64,
}

impl Beats<'_> {
    fn at(&self, i: usize) -> Frames {
        let last = self.heard.len() - 1;
        let past = i.saturating_sub(last) as f64;
        self.heard[i.min(last)] + (past * self.apart).round() as Frames
    }

    /// The one nearest `frame`.
    fn near(&self, frame: Frames) -> usize {
        let last = self.heard[self.heard.len() - 1];
        let past = ((frame - last).max(0) as f64 / self.apart).round() as usize;
        let near = (0..self.heard.len()).min_by_key(|i| (self.heard[*i] - frame).abs());
        near.unwrap_or(0) + past
    }
}

/// The pictures among `ids` one after another on each row, every one for `each` beats of `beats`,
/// which are frames of the timeline in order. The cuts between them are on beats and nothing
/// crosses over. Each plays from where it did, and one whose file is over sooner goes on the last
/// beat it can, or where it is over if that is before any.
///
/// The first stays where it is, against what is before it. What is after them goes later for as
/// much as they need, with what is linked to it. A video's own sound is cut with it.
pub fn beating(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    beats: &[Frames],
    each: usize,
    shape: impl Fn(&Source) -> Shape,
) -> Vec<Change> {
    let [first, .., last] = beats[..] else {
        return Vec::new();
    };
    let apart = (last - first) as f64 / (beats.len() - 1) as f64;
    if apart < 1.0 || each == 0 {
        return Vec::new();
    }
    let beats = Beats {
        heard: beats,
        apart,
    };
    let timeline = &*timeline.unlocked();
    // Where each clip goes, and by how much what is after them does.
    let mut to: BTreeMap<ClipId, (Frames, Frames)> = BTreeMap::new();
    let mut later: BTreeMap<ClipId, Frames> = BTreeMap::new();
    for row in timeline.outward(RowKind::Picture) {
        let (on, off): (Vec<&Clip>, Vec<&Clip>) =
            row.clips.iter().partition(|c| ids.contains(&c.id));
        let Some(start) = on.first().map(|c| c.start) else {
            continue;
        };
        let spans = laid(&on, start, &beats, each, timeline.fps, &shape);
        let end = spans.last().map_or(start, |(_, (_, end))| *end);
        to.extend(spans);
        let after = off.iter().filter(|c| c.start >= start);
        let Some(by) = after
            .clone()
            .map(|c| end - c.start)
            .max()
            .filter(|by| *by > 0)
        else {
            continue;
        };
        let taken: Vec<Change> = (timeline.with_links(ids).iter())
            .map(|id| Change::Take(*id))
            .collect();
        let rest = timeline.apply(&taken).unwrap_or_default();
        let after = after.map(|c| c.id).filter(|id| rest.clip(*id).is_some());
        for id in pushed(&rest, &after.collect(), by) {
            let most = later.entry(id).or_default();
            *most = by.max(*most);
        }
    }
    // A sound that is a video's own goes as far as the video does, at either end.
    let mut moved: BTreeMap<ClipId, (Frames, Frames)> = BTreeMap::new();
    for (id, (start, end)) in &to {
        let Some(clip) = timeline.clip(*id) else {
            continue;
        };
        for linked in timeline.linked(*id) {
            if linked == *id || !to.contains_key(&linked) {
                moved.insert(linked, (start - clip.start, end - start - clip.length));
            }
        }
    }
    let named: BTreeSet<ClipId> = moved.keys().chain(later.keys()).copied().collect();
    let mut clips = lifted(timeline, &named);
    for (_, _, clip) in &mut clips {
        if let Some((by, longer)) = moved.get(&clip.id) {
            clip.start += by;
            clip.length = (clip.length + longer).max(1);
            clip.fit_fades(crate::timeline::End::Start);
        } else {
            clip.start += later.get(&clip.id).copied().unwrap_or(0);
        }
    }
    let same = |clip: &Clip| timeline.clip(clip.id) == Some(clip);
    if clips.iter().all(|(_, _, clip)| same(clip)) {
        return Vec::new();
    }
    seat(timeline, clips)
}

/// Where each of `clips` begins and ends, one after another from `start`.
fn laid(
    clips: &[&Clip],
    start: Frames,
    beats: &Beats<'_>,
    each: usize,
    fps: Fps,
    shape: &impl Fn(&Source) -> Shape,
) -> Vec<(ClipId, (Frames, Frames))> {
    let (mut at, mut beat) = (start, beats.near(start));
    let mut spans = Vec::new();
    for clip in clips {
        let over = longest(clip, fps, shape(&clip.source).seconds);
        let over = over.map_or(Frames::MAX, |long| at.saturating_add(long));
        let on = (beat + 1..=beat + each).rev();
        let mut on = on.filter(|i| (at + 1..=over).contains(&beats.at(*i)));
        let end = match on.next() {
            Some(last) => {
                beat = last;
                beats.at(last)
            }
            // Never a gap: the next begins there, and is back on the beat by its end.
            None => over,
        };
        spans.push((clip.id, (at, end)));
        at = end;
        // One over before a beat has not used it up.
        while beats.at(beat + 1) <= at {
            beat += 1;
        }
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::super::linking;
    use super::super::tests::{places, set, ten, with};
    use super::*;

    /// A beat every half second from the third frame on.
    fn half() -> Vec<Frames> {
        (0..40).map(|i| 3 + i * 15).collect()
    }

    fn beaten(timeline: &Timeline, ids: &[ClipId], each: usize) -> Timeline {
        let ids: Vec<u32> = ids.iter().map(|id| id.0).collect();
        let changes = beating(timeline, &set(&ids), &half(), each, ten);
        timeline.apply(&changes).unwrap()
    }

    #[test]
    fn every_cut_is_on_a_beat_and_what_is_after_makes_room() {
        // Three clips of uneven lengths with a gap and a crossing between them, and one after.
        let (timeline, ids) = with(&[(0, 50), (60, 40), (90, 20), (110, 60)]);
        let one = beaten(&timeline, &ids[..3], 1);
        // Beats are at 3, 18, 33, 48: the first stays at nought and goes at 18.
        assert_eq!(places(&one), [[(0, 18), (18, 33), (33, 48), (110, 170)]]);
        assert_eq!(one.clip(ids[1]).unwrap().from, 1.0, "from where it did");
        let four = beaten(&timeline, &ids[..3], 4);
        assert_eq!(
            places(&four),
            [[(0, 63), (63, 123), (123, 183), (183, 243)]]
        );
        // All of them again changes nothing.
        assert_eq!(beaten(&four, &ids[..3], 4), four);
        // One chosen by itself pushes the two after it only as far as it needs.
        let alone = beaten(&timeline, &ids[..1], 4);
        assert_eq!(
            places(&alone),
            [[(0, 63), (63, 103), (93, 113), (113, 173)]]
        );
    }

    #[test]
    fn a_file_over_too_soon_goes_on_the_last_beat_it_has() {
        // Each plays from a second in, so with ten seconds of file there are 270 frames of it.
        let (timeline, ids) = with(&[(0, 50), (50, 40), (90, 20)]);
        let short = |seconds: f64, each| {
            let shape = |_: &Source| Shape {
                seconds: Some(seconds),
                ..Shape::default()
            };
            let changes = beating(
                &timeline,
                &BTreeSet::from_iter(ids.clone()),
                &half(),
                each,
                shape,
            );
            places(&timeline.apply(&changes).unwrap())
        };
        // Forty frames each: two beats and not four.
        assert_eq!(short(1.0 + 40.0 / 30.0, 4), [[(0, 33), (33, 63), (63, 93)]]);
        // Ten each, less than any beat: one after the other, and no gap.
        assert_eq!(short(1.0 + 10.0 / 30.0, 1), [[(0, 10), (10, 18), (18, 28)]]);
    }

    #[test]
    fn a_video_takes_its_own_sound_and_the_music_stays() {
        let (timeline, ids) = with(&[(0, 60), (60, 60)]);
        let row = timeline.outward(RowKind::Sound)[0].id;
        let outer = timeline.outward(RowKind::Sound).len();
        assert_eq!(outer, 1);
        let sound = |id, start, length| Change::Put {
            row,
            clip: Clip::new(
                ClipId(id),
                Source::Sound("assets/a.mp4".into()),
                start,
                length,
            ),
        };
        let timeline = timeline
            .apply(&[sound(50, 0, 60), sound(51, 60, 60)])
            .unwrap();
        let own = [[ids[0].0, 50], [ids[1].0, 51]];
        let timeline = own.iter().fold(timeline, |timeline, pair| {
            timeline.apply(&linking(&timeline, &set(pair))).unwrap()
        });
        let cut = beaten(&timeline, &ids, 2);
        assert_eq!(places(&cut), [[(0, 33), (33, 63)]]);
        let heard = &cut.row(row).unwrap().clips;
        let heard: Vec<_> = heard.iter().map(|c| (c.start, c.end())).collect();
        assert_eq!(heard, [(0, 33), (33, 63)]);
        // Sound alone is not cut to its own beats, and there is nothing to cut to without any.
        assert!(beating(&timeline, &set(&[50]), &half(), 1, ten).is_empty());
        assert!(beating(&timeline, &set(&[ids[0].0]), &[7], 1, ten).is_empty());
    }

    #[test]
    fn the_beat_goes_on_after_the_music() {
        let (timeline, ids) = with(&[(0, 30), (30, 30), (60, 30)]);
        let changes = beating(&timeline, &BTreeSet::from_iter(ids), &[0, 15, 30], 2, ten);
        assert_eq!(
            places(&timeline.apply(&changes).unwrap()),
            [[(0, 30), (30, 60), (60, 90)]]
        );
    }
}
