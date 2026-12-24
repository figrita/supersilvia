// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which clips a timeline needs at one moment: those on the frame, those about to be, and the
//! ones a patch that is looked at is to be made of while none of its clips is on. Words, which
//! are quick to draw and small to keep, are wanted from farther off.

use crate::graph::NodeId;
use crate::timeline::{Clip, ClipId, Fps, Frames, Row, RowKind, Source, Timeline};

/// How long before it is seen a clip is made ready, in seconds.
pub const AHEAD: f64 = 1.0;

/// How many clips of one row are made ready at once, where they are short.
const NEXT: usize = 4;

/// How far from the playhead words are drawn when nothing else is to be, in seconds.
pub const ABOUT: f64 = 10.0;

/// Where a timeline is, and which way it is going.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub frame: Frames,
    pub playing: bool,
    pub backward: bool,
    /// The first frame of the film this is before: what is on that one warms up.
    pub before: Option<Frames>,
}

/// What a timeline is told of the Outputs its clips are shown through.
pub struct Patches<'a> {
    pub exists: &'a dyn Fn(NodeId) -> bool,
    /// Those that are looked at, whether or not one of their clips is on the frame.
    pub looked_at: &'a [NodeId],
}

/// A picture clip, and the frame of the timeline to have it ready for.
#[derive(Debug, Clone, Copy)]
pub struct Want<'a> {
    pub row: &'a Row,
    pub clip: &'a Clip,
    pub frame: Frames,
    /// The Output its picture is shown through, where that is in the project.
    pub through: Option<NodeId>,
}

impl Want<'_> {
    /// The Output that draws what is seen of it, where one does.
    fn patch(&self) -> Option<NodeId> {
        self.clip.source.output().or(self.through)
    }
}

/// The picture clips a timeline needs, on rows that are shown.
#[derive(Debug, Default)]
pub struct Near<'a> {
    pub frame: Frames,
    /// On the frame.
    pub showing: Vec<Want<'a>>,
    /// What a patch with no clip of its own on the frame is made of: for one that warms up, the
    /// clip it does that for, and for one that is only looked at, the clip nearest to it.
    pub beside: Vec<Want<'a>>,
    /// Soon on it, each for the first frame it will be on.
    pub next: Vec<Want<'a>>,
    /// Text clips within [`ABOUT`] of the playhead that are none of those, nearest first, each
    /// for its first frame.
    pub about: Vec<Want<'a>>,
    /// The Outputs that are soon on the frame and are not on it, where it plays. Before the
    /// first frame of a film, those that are on that one: a warm-up is for them.
    pub warming: Vec<NodeId>,
}

impl<'a> Near<'a> {
    pub fn of(timeline: &'a Timeline, place: Place, patches: &Patches<'_>) -> Self {
        let frame = place.frame;
        let want = |row: &'a Row, clip: &'a Clip, frame| Want {
            row,
            clip,
            frame,
            through: clip.through.filter(|output| (patches.exists)(*output)),
        };
        let mut near = Self {
            frame,
            ..Self::default()
        };
        for row in shown(timeline) {
            let on = row.clips_on().filter(|c| c.holds(frame));
            near.showing.extend(on.map(|clip| want(row, clip, frame)));
            let next = if place.backward {
                before(row, frame, timeline.fps)
            } else {
                after(timeline, row, place)
            };
            let next = next.into_iter().map(|(clip, at)| want(row, clip, at));
            near.next.extend(next);
            let about = about(row, frame, timeline.fps);
            near.about.extend(about.map(|c| want(row, c, c.start)));
        }
        near.about.sort_by_key(|want| away(want.clip, frame));
        if place.playing {
            let first = place.before.map(|from| {
                let rows = shown(timeline).flat_map(|row| row.clips_on().map(move |c| (row, c)));
                let on = rows.filter(move |(_, clip)| clip.holds(from));
                on.map(move |(row, clip)| want(row, clip, clip.start))
            });
            let first: Vec<_> = first.into_iter().flatten().collect();
            near.warm(&first);
        }
        for output in patches.looked_at {
            let through = |want: &Want<'_>| want.through == Some(*output);
            if !near.showing.iter().chain(&near.beside).any(through) {
                let nearest = nearest(timeline, *output, frame);
                near.beside
                    .extend(nearest.map(|(row, clip, at)| want(row, clip, at)));
            }
        }
        near
    }

    /// Say which Outputs warm up, for a clip that is next or for one of the `first` of a film,
    /// and take each clip that is shown through one of those out of what is merely next: the
    /// frames its patch remembers are to be of it.
    fn warm(&mut self, first: &[Want<'a>]) {
        for want in self.next.iter().chain(first).copied().collect::<Vec<_>>() {
            let Some(output) = want.patch() else {
                continue;
            };
            let on = |want: &Want<'_>| want.patch() == Some(output);
            if self.warming.contains(&output) || self.showing.iter().any(on) {
                continue;
            }
            self.warming.push(output);
            if want.through.is_some() {
                self.next
                    .retain(|next| (next.clip.id, next.frame) != (want.clip.id, want.frame));
                self.beside.push(want);
            }
        }
    }

    /// Those whose picture is part of what is drawn now: on the frame, and beside it.
    pub fn now(&self) -> usize {
        self.showing.len() + self.beside.len()
    }

    /// All of them, those that are part of what is drawn now first.
    pub fn wants(&self) -> impl Iterator<Item = &Want<'a>> {
        self.showing.iter().chain(&self.beside).chain(&self.next)
    }

    /// The clips on the frame that are shown through an Output, front first, and without those
    /// whose picture is not `there`.
    pub fn front_first(&self, there: impl Fn(ClipId) -> bool) -> Vec<Want<'a>> {
        let mut front: Vec<Want<'a>> = Vec::new();
        // The rows are front first, and in one row the clip that comes in is over the other.
        for want in &self.showing {
            if want.through.is_some() && there(want.clip.id) {
                let row = front.iter().position(|held| held.row.id == want.row.id);
                front.insert(row.unwrap_or(front.len()), *want);
            }
        }
        front
    }
}

/// The picture rows that are not off.
fn shown(timeline: &Timeline) -> impl Iterator<Item = &Row> {
    let shown = |row: &&Row| row.kind == RowKind::Picture && !row.off;
    timeline.rows.iter().filter(shown)
}

/// The clip nearest to `frame` that is shown through `output`, and its frame that is: its first
/// after it, its last before it. One that is off, or on a row that is, only where there is no
/// other.
fn nearest(timeline: &Timeline, output: NodeId, frame: Frames) -> Option<(&Row, &Clip, Frames)> {
    let rows = timeline.rows.iter().filter(|r| r.kind == RowKind::Picture);
    let clips = rows.flat_map(|row| row.clips.iter().map(move |clip| (row, clip)));
    clips
        .filter(|(_, clip)| clip.through == Some(output))
        .map(|(row, clip)| (row, clip, frame.clamp(clip.start, clip.end() - 1)))
        .min_by_key(|(row, clip, at)| (row.off || clip.off, (at - frame).abs()))
}

/// The text clips of `row` near `frame` that are not on it.
fn about(row: &Row, frame: Frames, fps: Fps) -> impl Iterator<Item = &Clip> {
    let reach = fps.frames(ABOUT).ceil() as Frames;
    let first = row.clips.partition_point(|c| c.end() < frame - reach);
    let near = row.clips[first..].iter();
    near.take_while(move |c| c.start <= frame + reach)
        .filter(move |c| matches!(c.source, Source::Text(_)) && !c.off && !c.holds(frame))
}

/// How far a clip is from `frame`, and nothing where it is on it.
pub fn away(clip: &Clip, frame: Frames) -> Frames {
    (clip.start - frame).max(frame - clip.end()).max(0)
}

/// The clips of `row` that come up after `frame`, nearest first, and those a loop goes back to,
/// each with the frame it is to be ready for.
fn after<'a>(timeline: &'a Timeline, row: &'a Row, place: Place) -> Vec<(&'a Clip, Frames)> {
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
    let mut next: Vec<(&Clip, Frames)> = (first..row.clips.len())
        .take_while(|i| row.clips[*i].start < until)
        .filter(|i| !row.clips[*i].off)
        // One that goes on from the clip before it is already open, there.
        .filter(|i| *i == 0 || !goes_on(&row.clips[i - 1], &row.clips[*i], fps))
        .map(|i| (&row.clips[i], row.clips[i].start))
        .collect();
    let left = frame + reach + 1 - to;
    if loops && left > 0 {
        let again = row
            .clips_on()
            .filter(|c| c.end() > from && c.start < (from + left).min(to));
        next.extend(again.map(|clip| (clip, clip.start.max(from))));
    }
    next.truncate(NEXT);
    next
}

/// The clips of `row` that `frame` comes back to going backwards, nearest first, each at its
/// last frame.
fn before(row: &Row, frame: Frames, fps: Fps) -> Vec<(&Clip, Frames)> {
    let reach = fps.frames(AHEAD).ceil() as Frames;
    let last = row.clips.partition_point(|c| c.end() <= frame);
    let goes_on = |i: usize| {
        let after = row.clips.get(i + 1);
        after.is_some_and(|after| goes_on(&row.clips[i], after, fps))
    };
    (0..last)
        .rev()
        .take_while(|i| frame - row.clips[*i].end() < reach)
        .filter(|i| !row.clips[*i].off)
        .filter(|i| !goes_on(*i))
        .map(|i| (&row.clips[i], row.clips[i].end() - 1))
        .take(NEXT)
        .collect()
}

/// Whether `after` starts where `clip` ends, in its source too and through the same Output, and both
/// are on: a cut that shows no cut.
fn goes_on(clip: &Clip, after: &Clip, fps: Fps) -> bool {
    let apart = (after.from - clip.second_at(after.start, fps)).abs();
    let same = clip.source == after.source && clip.through == after.through;
    let on = !clip.off && !after.off;
    same && on && clip.end() == after.start && apart < fps.seconds(1) / 2.0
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
            before: None,
        }
    }

    /// With every patch there, and none looked at.
    fn of(timeline: &Timeline, place: Place) -> Near<'_> {
        looked_at(timeline, place, &[])
    }

    fn looked_at<'a>(timeline: &'a Timeline, place: Place, patches: &[u32]) -> Near<'a> {
        let looked_at: Vec<NodeId> = patches.iter().copied().map(NodeId).collect();
        let patches = Patches {
            exists: &|output| output != NodeId(99),
            looked_at: &looked_at,
        };
        Near::of(timeline, place, &patches)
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
        let near = of(&timeline, at(69));
        assert_eq!(ids(&near.showing), [(3, 69)]);
        assert_eq!(ids(&near.next), [], "31 frames off");
        let near = of(&timeline, at(70));
        assert_eq!(ids(&near.next), [(4, 60)], "30 off, at the first it shows");
        let near = of(&timeline, at(100));
        assert_eq!(ids(&near.showing), [(4, 60)]);
        assert_eq!(ids(&near.next), []);
    }

    #[test]
    fn captions_are_wanted_before_they_are_on_however_short() {
        let said = |i: u32| {
            let words = Source::Text(crate::timeline::words::Words::new(format!("{i}")));
            Clip::new(ClipId(10 + i), words, i64::from(i) * 15, 15)
        };
        let timeline = row((0..80).map(said).collect());
        for frame in 0..900 {
            let near = of(&timeline, at(frame));
            let on = 10 + frame as u32 / 15;
            assert_eq!(near.showing[0].clip.id.0, on);
            // Each for a second before it is, so two of them.
            let next: Vec<u32> = near.next.iter().map(|w| w.clip.id.0).collect();
            assert_eq!(next[..2], [on + 1, on + 2], "{frame}");
            let about: Vec<u32> = near.about.iter().map(|w| w.clip.id.0).collect();
            assert!(about[..3].contains(&(on + 1)), "nearest first");
            assert!(!about.contains(&on));
            let far = |id: &u32| (i64::from(id - 10) * 15 - frame).abs();
            assert!(about.iter().all(|id| far(id) <= 316));
            assert!(about.len() >= 20);
        }
        // Nothing but words is wanted from there.
        assert!(of(&row(vec![video(3, 100, 5)]), at(0)).about.is_empty());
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
        assert_eq!(ids(&of(&timeline, back(130)).next), []);
        assert_eq!(ids(&of(&timeline, back(129)).next), [(3, 99)]);
    }

    #[test]
    fn a_cut_that_shows_no_cut_wants_nothing_new() {
        let mut second = video(4, 100, 50);
        second.from = 100.0 / 30.0;
        let near = |second: Clip| {
            let timeline = row(vec![video(3, 0, 100), second]);
            let forward = of(&timeline, at(90)).next.len();
            let back = Place {
                backward: true,
                ..at(110)
            };
            (forward, of(&timeline, back).next.len())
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
        assert_eq!(ids(&of(&timeline, at(89)).next), [(4, 0)]);
        assert_eq!(
            ids(&of(&timeline, at(95)).next),
            [(4, 0), (3, 20)],
            "from where the loop starts, inside the clip"
        );
        let still = Place {
            playing: false,
            ..at(95)
        };
        assert_eq!(ids(&of(&timeline, still).next), [(4, 0)]);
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
        let next = ids(&of(&timeline, at(1)).next);
        assert_eq!(next, [(4, 240), (5, 210), (6, 180), (7, 150)]);
        for off in [0, 1] {
            timeline.rows[0].clips[off].off = true;
        }
        let near = of(&timeline, at(1));
        assert!(near.showing.is_empty(), "nor a clip that is");
        assert_eq!(ids(&near.next), [(5, 210), (6, 180), (7, 150), (8, 120)]);
        let back = Place {
            backward: true,
            ..at(9)
        };
        assert!(of(&timeline, back).next.is_empty());
        timeline.rows[0].off = true;
        let near = of(&timeline, at(1));
        assert!(near.showing.is_empty() && near.next.is_empty());
    }

    /// The one after a clip that is off has to be opened, though it goes on from it.
    #[test]
    fn a_clip_is_made_ready_where_the_one_it_goes_on_from_is_off() {
        let mut second = video(4, 50, 50);
        second.from = 50.0 / 30.0;
        let mut timeline = row(vec![video(3, 0, 50), second]);
        assert_eq!(ids(&of(&timeline, at(40)).next), []);
        timeline.rows[0].clips[0].off = true;
        assert_eq!(ids(&of(&timeline, at(40)).next), [(4, 50)]);
    }

    #[test]
    fn an_output_warms_before_its_clip_and_before_a_film() {
        let timeline = row(vec![
            output(3, 70, 0, 50),
            output(4, 71, 50, 10),
            output(5, 70, 60, 10),
        ]);
        let warming = |frame, before| {
            let place = Place {
                before,
                ..at(frame)
            };
            of(&timeline, place).warming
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

    /// `clip` shown through the Output `node`.
    fn through(node: u32, clip: Clip) -> Clip {
        Clip {
            through: Some(NodeId(node)),
            ..clip
        }
    }

    /// The picture clips of `rows`, the front row first.
    fn rows(rows: Vec<Vec<Clip>>) -> Timeline {
        let mut timeline = row(Vec::new());
        let one = timeline.rows[0].clone();
        timeline.rows = (rows.into_iter().enumerate())
            .map(|(i, clips)| Row {
                id: crate::timeline::RowId(50 + i as u32),
                clips,
                ..one.clone()
            })
            .collect();
        timeline
    }

    /// Each clip of `wants` that is shown through an Output, that Output and the frame.
    fn through_of(wants: &[Want<'_>]) -> Vec<(u32, u32, Frames)> {
        let all = wants.iter();
        all.filter_map(|w| Some((w.clip.id.0, w.through?.0, w.frame)))
            .collect()
    }

    #[test]
    fn a_patch_looked_at_is_of_the_clip_nearest_to_it() {
        let still = |frame| Place {
            playing: false,
            ..at(frame)
        };
        let timeline = row(vec![
            through(70, video(3, 100, 50)),
            video(4, 150, 50),
            through(70, video(5, 300, 50)),
        ]);
        let of = |frame, patches: &[u32]| {
            through_of(&looked_at(&timeline, still(frame), patches).beside)
        };
        assert_eq!(of(0, &[70]), [(3, 70, 100)], "its first frame before it");
        assert_eq!(of(149, &[70]), [], "on the frame, it is not beside it");
        assert_eq!(of(160, &[70]), [(3, 70, 149)], "its last after it");
        assert_eq!(of(224, &[70]), [(3, 70, 149)]);
        assert_eq!(of(225, &[70]), [(5, 70, 300)], "the next is nearer");
        assert_eq!(of(900, &[70]), [(5, 70, 349)]);
        assert_eq!(of(0, &[]), [], "nobody looks");
        assert_eq!(of(0, &[71]), [], "none is shown through it");
    }

    #[test]
    fn a_row_that_is_off_has_the_nearest_clip_only_where_no_other_has_one() {
        let mut timeline = rows(vec![
            vec![through(70, video(3, 0, 50)), through(71, video(4, 50, 50))],
            vec![through(70, video(5, 400, 50))],
        ]);
        timeline.rows[0].off = true;
        let near = looked_at(&timeline, at(10), &[70, 71]);
        assert!(near.showing.is_empty());
        assert_eq!(through_of(&near.beside), [(5, 70, 400), (4, 71, 50)]);
        timeline.rows[0].off = false;
        timeline.rows[0].clips[0].off = true;
        let near = looked_at(&timeline, at(10), &[70]);
        assert_eq!(through_of(&near.beside), [(5, 70, 400)], "nor a clip");
    }

    #[test]
    fn the_clips_through_an_output_are_front_first() {
        let timeline = rows(vec![
            vec![video(3, 0, 50)],
            vec![through(70, video(4, 0, 50)), through(70, video(5, 40, 50))],
            vec![through(70, video(6, 0, 90)), through(71, video(7, 90, 9))],
        ]);
        let front = |frame, gone: u32| {
            let near = of(&timeline, at(frame));
            through_of(&near.front_first(|clip| clip.0 != gone))
        };
        assert_eq!(front(10, 0), [(4, 70, 10), (6, 70, 10)]);
        let three = [(5, 70, 45), (4, 70, 45), (6, 70, 45)];
        assert_eq!(
            front(45, 0),
            three,
            "the one that comes in is over the other"
        );
        assert_eq!(front(10, 4), [(6, 70, 10)], "one with no picture");
        assert_eq!(front(90, 0), [(7, 71, 90)]);
    }

    /// The frames a patch remembers are to be of the clip it warms up for, so that clip's
    /// picture is one of those that are drawn now.
    #[test]
    fn a_patch_warms_up_on_the_first_frame_of_its_clip() {
        let timeline = row(vec![
            through(70, video(3, 0, 50)),
            video(4, 50, 50),
            through(70, video(5, 100, 50)),
            through(71, video(6, 150, 50)),
        ]);
        let near = |frame, before| {
            let place = Place {
                before,
                ..at(frame)
            };
            let near = looked_at(&timeline, place, &[70]);
            let next: Vec<u32> = near.next.iter().map(|w| w.clip.id.0).collect();
            let warming: Vec<u32> = near.warming.iter().map(|n| n.0).collect();
            (through_of(&near.beside), next, warming)
        };
        assert_eq!(near(60, None), (vec![(3, 70, 49)], vec![], vec![]));
        assert_eq!(near(80, None), (vec![(5, 70, 100)], vec![], vec![70]));
        assert_eq!(near(130, None), (vec![(6, 71, 150)], vec![], vec![71]));
        assert_eq!(
            near(-60, Some(20)),
            (vec![(3, 70, 0)], vec![], vec![70]),
            "before a film, for what is on its first frame"
        );
        let still = Place {
            playing: false,
            ..at(80)
        };
        let still = looked_at(&timeline, still, &[]);
        assert!(still.warming.is_empty() && still.beside.is_empty());
        assert_eq!(ids(&still.next), [(5, 0)], "made ready all the same");
    }

    #[test]
    fn a_clip_whose_patch_is_gone_is_shown_through_nothing() {
        let timeline = row(vec![through(99, video(3, 0, 50))]);
        let near = looked_at(&timeline, at(10), &[99]);
        assert!(near.showing[0].through.is_none() && near.front_first(|_| true).is_empty());
    }

    #[test]
    fn a_cut_into_a_patch_is_a_cut() {
        let mut second = video(4, 100, 50);
        second.from = 100.0 / 30.0;
        let next = |second: Clip| {
            let timeline = row(vec![through(70, video(3, 0, 100)), second]);
            let near = of(&timeline, at(90));
            near.next.len() + near.beside.len()
        };
        assert_eq!(next(through(70, second.clone())), 0);
        assert_eq!(next(through(71, second)), 1, "another patch is to warm up");
    }
}
