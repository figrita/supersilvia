// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which clips a timeline needs at one moment: those on the frame, and those about to be.

use crate::graph::NodeId;
use crate::timeline::{Clip, Fps, Frames, Row, RowKind, Timeline};

/// How long before it is seen a clip is made ready, in seconds.
pub const AHEAD: f64 = 1.0;

/// How many clips of one row are made ready at once, where they are short.
const NEXT: usize = 4;

/// Where a timeline is, and which way it is going.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub frame: Frames,
    pub playing: bool,
    pub backward: bool,
}

/// A picture clip, and the frame of the timeline to have it ready for.
#[derive(Debug, Clone, Copy)]
pub struct Want<'a> {
    pub row: &'a Row,
    pub clip: &'a Clip,
    pub frame: Frames,
}

/// The picture clips a timeline needs, on rows that are shown.
#[derive(Debug, Default)]
pub struct Near<'a> {
    pub frame: Frames,
    /// On the frame.
    pub showing: Vec<Want<'a>>,
    /// Soon on it, each for the first frame it will be on.
    pub next: Vec<Want<'a>>,
}

impl<'a> Near<'a> {
    pub fn of(timeline: &'a Timeline, place: Place) -> Self {
        let frame = place.frame;
        let mut near = Self {
            frame,
            ..Self::default()
        };
        for row in shown(timeline) {
            let on = row.clips.iter().filter(|c| c.holds(frame));
            near.showing
                .extend(on.map(|clip| Want { row, clip, frame }));
            near.next.extend(if place.backward {
                before(row, frame, timeline.fps)
            } else {
                after(timeline, row, place)
            });
        }
        near
    }

    /// The Outputs that are soon on the frame and are not on it. Before the first frame of a
    /// film, which is `from`, those that are on that one: a warm-up is for them.
    pub fn warming(&self, timeline: &Timeline, from: Option<Frames>) -> Vec<NodeId> {
        let output = |clip: &Clip| clip.source.output();
        let first = shown(timeline)
            .flat_map(|row| &row.clips)
            .filter(|clip| from.is_some_and(|from| clip.holds(from)));
        let mut warming: Vec<NodeId> = Vec::new();
        for node in (self.next.iter().map(|want| want.clip))
            .chain(first)
            .filter_map(output)
        {
            let on = |want: &Want<'_>| output(want.clip) == Some(node);
            if !warming.contains(&node) && !self.showing.iter().any(on) {
                warming.push(node);
            }
        }
        warming
    }
}

/// The picture rows that are not off.
fn shown(timeline: &Timeline) -> impl Iterator<Item = &Row> {
    let shown = |row: &&Row| row.kind == RowKind::Picture && !row.off;
    timeline.rows.iter().filter(shown)
}

/// The clips of `row` that come up after `frame`, nearest first, and those a loop goes back to.
fn after<'a>(timeline: &'a Timeline, row: &'a Row, place: Place) -> Vec<Want<'a>> {
    let (fps, frame) = (timeline.fps, place.frame);
    let reach = fps.frames(AHEAD).ceil() as Frames;
    let (from, to) = timeline.span();
    // Past the end of the loop it plays on, to the end of everything.
    let loops = timeline.looping && place.playing && frame < to;
    let until = if loops {
        to.min(frame + reach + 1)
    } else {
        frame + reach + 1
    };
    let first = row.clips.partition_point(|c| c.start <= frame);
    let mut next: Vec<Want<'a>> = (first..row.clips.len())
        .take_while(|i| row.clips[*i].start < until)
        // One that goes on from the clip before it is already open, there.
        .filter(|i| *i == 0 || !goes_on(&row.clips[i - 1], &row.clips[*i], fps))
        .map(|i| &row.clips[i])
        .map(|clip| Want {
            row,
            clip,
            frame: clip.start,
        })
        .collect();
    let left = frame + reach + 1 - to;
    if loops && left > 0 {
        let again = row.clips.iter();
        let again = again.filter(|c| c.end() > from && c.start < (from + left).min(to));
        next.extend(again.map(|clip| Want {
            row,
            clip,
            frame: clip.start.max(from),
        }));
    }
    next.truncate(NEXT);
    next
}

/// The clips of `row` that `frame` comes back to going backwards, nearest first, each at its
/// last frame.
fn before(row: &Row, frame: Frames, fps: Fps) -> Vec<Want<'_>> {
    let reach = fps.frames(AHEAD).ceil() as Frames;
    let last = row.clips.partition_point(|c| c.end() <= frame);
    let goes_on = |i: usize| {
        let after = row.clips.get(i + 1);
        after.is_some_and(|after| goes_on(&row.clips[i], after, fps))
    };
    (0..last)
        .rev()
        .take_while(|i| frame - row.clips[*i].end() < reach)
        .filter(|i| !goes_on(*i))
        .map(|i| &row.clips[i])
        .map(|clip| Want {
            row,
            clip,
            frame: clip.end() - 1,
        })
        .take(NEXT)
        .collect()
}

/// Whether `after` starts where `clip` ends, in its source too: a cut that shows no cut.
fn goes_on(clip: &Clip, after: &Clip, fps: Fps) -> bool {
    let apart = (after.from - clip.second_at(after.start, fps)).abs();
    clip.source == after.source && clip.end() == after.start && apart < fps.seconds(1) / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::edit::Change;
    use crate::timeline::{ClipId, Source};

    fn video(id: u32, start: Frames, length: Frames) -> Clip {
        Clip::new(ClipId(id), Source::Video("a.mp4".into()), start, length)
    }

    fn output(id: u32, node: u32, start: Frames, length: Frames) -> Clip {
        Clip::new(ClipId(id), Source::Output(NodeId(node)), start, length)
    }

    /// At 30 frames a second.
    fn row(clips: Vec<Clip>) -> Timeline {
        let timeline = Timeline::default();
        let row = timeline.rows[0].id;
        let puts: Vec<_> = clips
            .into_iter()
            .map(|clip| Change::Put { row, clip })
            .collect();
        timeline.apply(&puts).unwrap()
    }

    fn at(frame: Frames) -> Place {
        Place {
            frame,
            playing: true,
            backward: false,
        }
    }

    /// Each clip wanted, and the frame of its file it is to have ready.
    fn ids(wants: &[Want<'_>]) -> Vec<(u32, i64)> {
        let second = |w: &Want<'_>| w.clip.second_at(w.frame, Fps::whole(30));
        let frame = |w| (second(w) * 30.0).round() as i64;
        wants.iter().map(|w| (w.clip.id.0, frame(w))).collect()
    }

    #[test]
    fn a_clip_is_wanted_a_second_before_it_is_on() {
        let mut second = video(4, 100, 50);
        second.from = 2.0;
        let timeline = row(vec![video(3, 0, 100), second]);
        let near = Near::of(&timeline, at(69));
        assert_eq!(ids(&near.showing), [(3, 69)]);
        assert_eq!(ids(&near.next), [], "31 frames off");
        let near = Near::of(&timeline, at(70));
        assert_eq!(ids(&near.next), [(4, 60)], "30 off, at the first it shows");
        let near = Near::of(&timeline, at(100));
        assert_eq!(ids(&near.showing), [(4, 60)]);
        assert_eq!(ids(&near.next), []);
    }

    #[test]
    fn going_back_it_is_the_one_before_at_its_last_frame() {
        let mut second = video(4, 100, 50);
        second.from = 9.0;
        let timeline = row(vec![video(3, 0, 100), second]);
        let back = |frame| Place {
            backward: true,
            ..at(frame)
        };
        assert_eq!(ids(&Near::of(&timeline, back(130)).next), []);
        assert_eq!(ids(&Near::of(&timeline, back(129)).next), [(3, 99)]);
    }

    #[test]
    fn a_cut_that_shows_no_cut_wants_nothing_new() {
        let mut second = video(4, 100, 50);
        second.from = 100.0 / 30.0;
        let near = |second: Clip| {
            let timeline = row(vec![video(3, 0, 100), second]);
            let forward = Near::of(&timeline, at(90)).next.len();
            let back = Place {
                backward: true,
                ..at(110)
            };
            (forward, Near::of(&timeline, back).next.len())
        };
        assert_eq!(near(second.clone()), (0, 0));
        second.from += 1.0 / 30.0;
        assert_eq!(near(second), (1, 1), "a frame left out is a cut");
    }

    #[test]
    fn a_loop_wants_its_start_before_its_end() {
        let mut timeline = row(vec![video(3, 0, 100), video(4, 100, 50)]);
        timeline.looping = true;
        timeline.range = Some((20, 120));
        assert_eq!(ids(&Near::of(&timeline, at(89)).next), [(4, 0)]);
        assert_eq!(
            ids(&Near::of(&timeline, at(95)).next),
            [(4, 0), (3, 20)],
            "from where the loop starts, inside the clip"
        );
        let still = Place {
            playing: false,
            ..at(95)
        };
        assert_eq!(ids(&Near::of(&timeline, still).next), [(4, 0)]);
    }

    #[test]
    fn short_clips_are_wanted_four_at_a_time_and_rows_that_are_off_are_not() {
        let clips = (0..10)
            .map(|i| {
                let mut clip = video(3 + i, i64::from(i) * 4, 4);
                clip.from = f64::from(9 - i);
                clip
            })
            .collect();
        let mut timeline = row(clips);
        let next = ids(&Near::of(&timeline, at(1)).next);
        assert_eq!(next, [(4, 240), (5, 210), (6, 180), (7, 150)]);
        timeline.rows[0].off = true;
        let near = Near::of(&timeline, at(1));
        assert!(near.showing.is_empty() && near.next.is_empty());
    }

    #[test]
    fn an_output_warms_before_its_clip_and_before_a_film() {
        let timeline = row(vec![
            output(3, 70, 0, 50),
            output(4, 71, 50, 10),
            output(5, 70, 60, 10),
        ]);
        let warming = |frame, from| {
            let near = Near::of(&timeline, at(frame));
            near.warming(&timeline, from)
        };
        assert_eq!(warming(10, None), []);
        assert_eq!(warming(45, None), [NodeId(71)], "70 is on it already");
        assert_eq!(warming(55, None), [NodeId(70)]);
        assert_eq!(
            warming(-60, Some(0)),
            [NodeId(70)],
            "two seconds before a film, what is on its first frame"
        );
    }
}
