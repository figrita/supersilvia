// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which clips a timeline needs at one moment: those on the frame and those about to be, on the
//! rows that are shown and in the tags that something reads. Words, which are quick to draw and
//! small to keep, are wanted from farther off.

use crate::graph::NodeId;
use crate::timeline::tag::Of;
use crate::timeline::{Clip, Fps, Frames, Row, RowKind, Source, Timeline};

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

/// A picture clip, and the frame of the timeline to have it ready for.
#[derive(Debug, Clone, Copy)]
pub struct Want<'a> {
    pub row: &'a Row,
    pub clip: &'a Clip,
    pub frame: Frames,
}

/// The picture clips a timeline needs.
#[derive(Debug, Default)]
pub struct Near<'a> {
    pub frame: Frames,
    /// On the frame.
    pub showing: Vec<Want<'a>>,
    /// Soon on it, each for the first frame it will be on.
    pub next: Vec<Want<'a>>,
    /// Text clips within [`ABOUT`] of the playhead that are none of those, nearest first, each
    /// for its first frame.
    pub about: Vec<Want<'a>>,
    /// The Outputs that are soon on the frame and are not on it, where it plays. Before the
    /// first frame of a film, those that are on that one: a warm-up is for them.
    pub warming: Vec<NodeId>,
}

/// Which clips are seen: of a row that is not off, or in one of these tags, whether it is or not.
#[derive(Clone, Copy)]
struct Seen<'t>(&'t [&'t Of]);

impl Seen<'_> {
    /// The picture rows with such a clip on them.
    fn rows<'a>(&self, timeline: &'a Timeline) -> impl Iterator<Item = &'a Row> {
        let any = |row: &Row| !row.off || row.clips.iter().any(|clip| self.holds(row, clip));
        let rows = timeline.rows.iter();
        rows.filter(move |row| row.kind == RowKind::Picture && any(row))
    }

    fn holds(&self, row: &Row, clip: &Clip) -> bool {
        !clip.off && (!row.off || self.0.iter().any(|of| of.holds(row, clip)))
    }
}

impl<'a> Near<'a> {
    /// What `timeline` needs at `place`, with these tags of it read. `exists` says whether an Output
    /// is in the project.
    pub fn of(
        timeline: &'a Timeline,
        place: Place,
        tags: &[&Of],
        exists: impl Fn(NodeId) -> bool,
    ) -> Self {
        let frame = place.frame;
        let seen = Seen(tags);
        let want = |row: &'a Row, clip: &'a Clip, frame| Want { row, clip, frame };
        let mut near = Self {
            frame,
            ..Self::default()
        };
        for row in seen.rows(timeline) {
            let on = row.clips.iter().filter(|c| c.holds(frame));
            let on = on.filter(|clip| seen.holds(row, clip));
            near.showing.extend(on.map(|clip| want(row, clip, frame)));
            let next = if place.backward {
                before(row, frame, timeline.fps, seen)
            } else {
                after(timeline, row, place, seen)
            };
            let next = next.into_iter().map(|(clip, at)| want(row, clip, at));
            near.next.extend(next);
            let about = about(row, frame, timeline.fps, seen);
            near.about.extend(about.map(|c| want(row, c, c.start)));
        }
        near.about.sort_by_key(|want| away(want.clip, frame));
        if place.playing {
            // Those next, and what is on the first frame of a film.
            let mut soon: Vec<&Clip> = near.next.iter().map(|want| want.clip).collect();
            if let Some(from) = place.before {
                for row in seen.rows(timeline) {
                    let on = row.clips.iter().filter(|c| c.holds(from));
                    soon.extend(on.filter(|clip| seen.holds(row, clip)));
                }
            }
            for output in soon.into_iter().filter_map(Clip::patch) {
                let on = near.showing.iter().any(|w| w.clip.patch() == Some(output));
                if !on && !near.warming.contains(&output) && exists(output) {
                    near.warming.push(output);
                }
            }
        }
        near
    }

    /// All of them, those on the frame first.
    pub fn wants(&self) -> impl Iterator<Item = &Want<'a>> {
        self.showing.iter().chain(&self.next)
    }
}

/// The text clips of `row` near `frame` that are not on it.
fn about<'a>(
    row: &'a Row,
    frame: Frames,
    fps: Fps,
    seen: Seen<'_>,
) -> impl Iterator<Item = &'a Clip> {
    let reach = fps.frames(ABOUT).ceil() as Frames;
    let first = row.clips.partition_point(|c| c.end() < frame - reach);
    let near = row.clips[first..].iter();
    near.take_while(move |c| c.start <= frame + reach)
        .filter(move |c| matches!(c.source, Source::Text(_)) && !c.holds(frame))
        .filter(move |c| seen.holds(row, c))
}

/// How far a clip is from `frame`, and nothing where it is on it.
pub fn away(clip: &Clip, frame: Frames) -> Frames {
    (clip.start - frame).max(frame - clip.end()).max(0)
}

/// The clips of `row` that come up after `frame`, nearest first, and those a loop goes back to,
/// each with the frame it is to be ready for.
fn after<'a>(
    timeline: &'a Timeline,
    row: &'a Row,
    place: Place,
    seen: Seen<'_>,
) -> Vec<(&'a Clip, Frames)> {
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
        .filter(|i| seen.holds(row, &row.clips[*i]))
        // One that goes on from the clip before it is already open, there.
        .filter(|i| *i == 0 || !goes_on(&row.clips[i - 1], &row.clips[*i], fps))
        .map(|i| (&row.clips[i], row.clips[i].start))
        .collect();
    let left = frame + reach + 1 - to;
    if loops && left > 0 {
        let again = (row.clips.iter())
            .filter(|c| seen.holds(row, c))
            .filter(|c| c.end() > from && c.start < (from + left).min(to));
        next.extend(again.map(|clip| (clip, clip.start.max(from))));
    }
    next.truncate(NEXT);
    next
}

/// The clips of `row` that `frame` comes back to going backwards, nearest first, each at its
/// last frame.
fn before<'a>(row: &'a Row, frame: Frames, fps: Fps, seen: Seen<'_>) -> Vec<(&'a Clip, Frames)> {
    let reach = fps.frames(AHEAD).ceil() as Frames;
    let last = row.clips.partition_point(|c| c.end() <= frame);
    let goes_on = |i: usize| {
        let after = row.clips.get(i + 1);
        after.is_some_and(|after| goes_on(&row.clips[i], after, fps))
    };
    (0..last)
        .rev()
        .take_while(|i| frame - row.clips[*i].end() < reach)
        .filter(|i| seen.holds(row, &row.clips[*i]))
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

    /// With no tag read, and every patch there but one.
    fn of(timeline: &Timeline, place: Place) -> Near<'_> {
        read(timeline, place, &[])
    }

    fn read<'a>(timeline: &'a Timeline, place: Place, tags: &[&Of]) -> Near<'a> {
        Near::of(timeline, place, tags, |output| output != NodeId(99))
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

    #[test]
    fn a_patch_warms_up_for_the_clip_that_is_shown_through_it() {
        let timeline = row(vec![
            through(70, video(3, 0, 50)),
            video(4, 50, 50),
            through(70, video(5, 100, 50)),
            through(99, video(6, 150, 50)),
        ]);
        let warming = |frame, before| {
            let place = Place {
                before,
                ..at(frame)
            };
            let near = of(&timeline, place);
            (near.warming.clone(), near.next.len())
        };
        assert_eq!(warming(60, None), (vec![], 0));
        assert_eq!(warming(80, None), (vec![NodeId(70)], 1));
        assert_eq!(warming(130, None), (vec![], 1), "one that is gone");
        assert_eq!(warming(-60, Some(20)), (vec![NodeId(70)], 0));
        let still = Place {
            playing: false,
            ..at(80)
        };
        let still = of(&timeline, still);
        assert!(still.warming.is_empty());
        assert_eq!(ids(&still.next), [(5, 0)], "made ready all the same");
    }

    /// The clips of a row that is off are wanted where a tag of them is read, and no others.
    #[test]
    fn a_tag_that_is_read_wants_its_clips_on_a_row_that_is_off() {
        let mut other = video(5, 60, 50);
        other.from = 9.0;
        let mut timeline = row(vec![video(3, 0, 50), video(4, 50, 10), other]);
        timeline.rows[0].off = true;
        let on = timeline.rows[0].id;
        assert!(of(&timeline, at(40)).wants().next().is_none());
        let near = read(&timeline, at(40), &[&Of::Row(on)]);
        assert_eq!(ids(&near.showing), [(3, 40)]);
        assert_eq!(ids(&near.next), [(4, 0), (5, 270)]);
        let near = read(&timeline, at(40), &[&Of::clip(ClipId(5))]);
        assert!(near.showing.is_empty());
        assert_eq!(ids(&near.next), [(5, 270)]);
        timeline.rows[0].clips[2].off = true;
        let near = read(&timeline, at(40), &[&Of::clip(ClipId(5))]);
        assert!(near.wants().next().is_none(), "nor one that is off itself");
    }

    #[test]
    fn a_cut_into_a_patch_is_a_cut() {
        let mut second = video(4, 100, 50);
        second.from = 100.0 / 30.0;
        let next = |second: Clip| {
            let timeline = row(vec![through(70, video(3, 0, 100)), second]);
            of(&timeline, at(90)).next.len()
        };
        assert_eq!(next(through(70, second.clone())), 0);
        assert_eq!(next(through(71, second)), 1, "another patch is to warm up");
    }
}
