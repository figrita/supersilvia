// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::graph::NodeId;
use crate::timeline::curve::Ease;
use crate::timeline::paint::Paint;
use crate::timeline::words::Words;
use crate::timeline::{Blend, Fit, Knob, Layer, Picture, SPEEDS, Showing};

mod locked;

const A: &str = "assets/a.mp4";

fn video(seconds: f64, sound: bool) -> (Source, Shape) {
    let shape = Shape {
        seconds: Some(seconds),
        size: Some((1920, 1080)),
        fps: Some(30.0),
        sound,
        ..Shape::default()
    };
    (Source::Video(A.into()), shape)
}

/// Every file ten seconds long.
pub(super) fn ten(_: &Source) -> Shape {
    Shape {
        seconds: Some(10.0),
        ..Shape::default()
    }
}

/// A clip at one speed all the way through.
pub(super) fn even(speed: f64) -> impl Fn(&mut Clip) {
    move |clip| {
        clip.curves.remove(&Knob::Speed);
        clip.speed = speed;
    }
}

pub(super) fn speeding(
    timeline: &Timeline,
    id: ClipId,
    speed: f64,
    shape: impl Fn(&Source) -> Shape,
) -> Vec<Change> {
    keying(timeline, id, None, shape, even(speed))
}

pub(super) fn set(ids: &[u32]) -> BTreeSet<ClipId> {
    ids.iter().copied().map(ClipId).collect()
}

/// A timeline with `starts` and lengths of the one video on its picture row.
pub(super) fn with(clips: &[(Frames, Frames)]) -> (Timeline, Vec<ClipId>) {
    let mut timeline = Timeline::default();
    let mut ids = Vec::new();
    for (start, length) in clips {
        let id = ClipId(timeline.next());
        let row = timeline.outward(RowKind::Picture)[0].id;
        let mut clip = Clip::new(id, Source::Video(A.into()), *start, *length);
        clip.from = 1.0;
        let changes = [Change::Put { row, clip }];
        timeline = timeline.apply(&changes).expect("room for it");
        ids.push(id);
    }
    (timeline, ids)
}

pub(super) fn places(timeline: &Timeline) -> Vec<Vec<(Frames, Frames)>> {
    places_of(timeline, RowKind::Picture)
}

fn sounds(timeline: &Timeline) -> Vec<Vec<(Frames, Frames)>> {
    places_of(timeline, RowKind::Sound)
}

fn places_of(timeline: &Timeline, kind: RowKind) -> Vec<Vec<(Frames, Frames)>> {
    let rows = timeline.outward(kind).into_iter();
    rows.map(|r| r.clips.iter().map(|c| (c.start, c.end())).collect())
        .collect()
}

#[test]
fn a_video_brings_its_sound_and_the_first_gives_the_timeline_its_shape() {
    let mut media = video(10.0, true);
    media.1.size = Some((1081, 1920));
    media.1.fps = Some(23.976);
    let (changes, placed) = placing(&Timeline::default(), &[media], 0, 0);
    let timeline = Timeline::default().apply(&changes).unwrap();
    assert_eq!(timeline.frame, (1080, 1920), "even sides");
    assert_eq!(timeline.fps, Fps::ntsc(24));
    assert_eq!(placed.len(), 2);
    let (picture, sound) = (
        timeline.clip(placed[0]).unwrap(),
        timeline.clip(placed[1]).unwrap(),
    );
    assert_eq!(picture.length, 239, "the whole frames of ten seconds");
    assert_eq!(sound.source, Source::Sound(A.into()));
    assert_eq!((sound.start, sound.length), (picture.start, picture.length));
    assert_eq!(timeline.linked(placed[0]), placed.iter().copied().collect());

    let (changes, _) = placing(&timeline, &[video(1.0, false)], 500, 0);
    let after = timeline.apply(&changes).unwrap();
    assert_eq!(after.fps, timeline.fps, "the second changes neither");

    // Two seconds in is two seconds in at the rate it gives: 47.95 of its frames.
    let mut media = video(10.0, false);
    media.1.fps = Some(23.976);
    let (changes, _) = placing(&Timeline::default(), &[media], 60, 0);
    let after = Timeline::default().apply(&changes).unwrap();
    assert_eq!(places(&after), [vec![(48, 48 + 239)]]);
}

/// **A part of a file is a clip of that part**, its sound with it, and all of the file is there to
/// trim out to.
#[test]
fn a_part_of_a_file_is_a_clip_of_that_part() {
    let (source, shape) = video(10.0, true);
    let part = [(source, shape.cut_to(Some((2.0, 3.5))))];
    let (changes, placed) = placing(&Timeline::default(), &part, 60, 0);
    let timeline = Timeline::default().apply(&changes).unwrap();
    for id in &placed {
        let clip = timeline.clip(*id).unwrap();
        assert_eq!((clip.start, clip.length, clip.from), (60, 45, 2.0));
    }
    // Two seconds before it are sixty frames, and the timeline begins there too.
    let out = trimming(&timeline, placed[0], End::Start, -100, ten);
    let clip = timeline.apply(&out).unwrap();
    let clip = clip.clip(placed[0]).unwrap();
    assert_eq!((clip.start, clip.length, clip.from), (0, 105, 0.0));
    let out = trimming(&timeline, placed[0], End::Finish, 1000, ten);
    let clip = timeline.apply(&out).unwrap();
    // To the end of the file, eight seconds after the part begins.
    assert_eq!(clip.clip(placed[0]).unwrap().end(), 60 + 240);
    assert_eq!(shape.cut_to(None), shape);
}

/// **A new clip crosses none that is there.** Let go of over one it begins where that ends, if it
/// fits before the next; and where it does not, it is on a row further out, where it was let go of.
#[test]
fn a_clip_put_over_another_goes_after_it() {
    let (timeline, ids) = with(&[(0, 100), (140, 60)]);
    let put = |seconds: f64, at: Frames| {
        let (changes, _) = placing(&timeline, &[video(seconds, false)], at, 0);
        places(&timeline.apply(&changes).unwrap())
    };
    // Forty frames between the two, and one second is thirty.
    for at in [1, 20, 99] {
        assert_eq!(put(1.0, at), [vec![(0, 100), (100, 130), (140, 200)]]);
        let beside = [vec![(0, 100), (140, 200)], vec![(at, at + 60)]];
        assert_eq!(put(2.0, at), beside, "no room for two");
    }
    // At its beginning it is not over it, and in the gap it is only in the way of the next.
    assert_eq!(put(1.0, 0), [vec![(0, 100), (140, 200)], vec![(0, 30)]]);
    assert_eq!(put(1.0, 110), [vec![(0, 100), (110, 140), (140, 200)]]);
    assert_eq!(
        put(1.0, 120),
        [vec![(0, 100), (140, 200)], vec![(120, 150)]]
    );
    // After the last there is always room.
    let last = vec![(0, 100), (140, 200), (200, 500)];
    assert_eq!(put(10.0, 150), [last]);

    // Several go one after another from there, and with their sounds.
    let (changes, _) = placing(&timeline, &[video(1.0, true), video(2.0, true)], 150, 0);
    let after = timeline.apply(&changes).unwrap();
    let pictures = vec![(0, 100), (140, 200), (200, 230), (230, 290)];
    assert_eq!(places(&after), [pictures]);
    assert_eq!(sounds(&after), [vec![(200, 230), (230, 290)]]);
    // The first with no room takes the rest along to its row.
    let (changes, _) = placing(&timeline, &[video(2.0, false), video(1.0, false)], 20, 0);
    let after = timeline.apply(&changes).unwrap();
    let there = vec![(0, 100), (140, 200)];
    assert_eq!(places(&after), [there, vec![(20, 80), (80, 110)]]);

    // A copy is a new clip as well.
    let copies = Lifted::of(&timeline, &BTreeSet::from([ids[0]]));
    let (changes, _) = copies.pasted(&timeline, 50);
    let after = timeline.apply(&changes).unwrap();
    let there = vec![(0, 100), (140, 200)];
    assert_eq!(places(&after), [there.clone(), vec![(50, 150)]]);
    let (changes, _) = copies.pasted(&timeline, 170);
    let after = timeline.apply(&changes).unwrap();
    assert_eq!(places(&after), [[&there[..], &[(200, 300)]].concat()]);
}

/// **Clips added one by one are one after another**, from where the playhead is, and none is cut
/// short or put on another row for want of room. A sound begins on the playhead.
#[test]
fn what_is_added_goes_after_what_is_there() {
    let (timeline, _) = with(&[(0, 100), (140, 60), (200, 50)]);
    let at = |seconds: &[f64], from: Frames| {
        let media: Vec<_> = seconds.iter().map(|s| video(*s, true)).collect();
        clear_from(&timeline, &media, from)
    };
    // Thirty frames fit between the first two, and sixty do not.
    assert_eq!(at(&[1.0], 0), 100);
    assert_eq!(at(&[1.0], 105), 105);
    assert_eq!(at(&[1.0], 111), 250);
    assert_eq!(at(&[2.0], 0), 250);
    assert_eq!(at(&[1.0, 1.0], 0), 250, "all of them in one place");
    assert_eq!(at(&[2.0], 300), 300);
    let song = Source::Sound("assets/song.ogg".into());
    assert_eq!(clear_from(&timeline, &[(song.clone(), ten(&song))], 20), 20);

    let mut timeline = Timeline::default();
    for _ in 0..3 {
        let one = [video(1.0, true)];
        let (changes, _) = placing(&timeline, &one, clear_from(&timeline, &one, 0), 0);
        timeline = timeline.apply(&changes).unwrap();
    }
    assert_eq!(places(&timeline), [vec![(0, 30), (30, 60), (60, 90)]]);
    assert_eq!(sounds(&timeline), places(&timeline));
}

/// Where a video goes is for its picture to say: a sound that is there sends its sound further
/// out and it nowhere.
#[test]
fn a_sound_in_the_way_does_not_put_a_video_later() {
    let song = Source::Sound("assets/song.ogg".into());
    let song = [(song.clone(), ten(&song))];
    let timeline = Timeline::default();
    let timeline = timeline.apply(&placing(&timeline, &song, 0, 0).0).unwrap();
    let (changes, _) = placing(&timeline, &[video(1.0, true)], 40, 0);
    let after = timeline.apply(&changes).unwrap();
    assert_eq!(places(&after), [vec![(40, 70)]]);
    assert_eq!(sounds(&after), [vec![(0, 300)], vec![(40, 70)]]);
}

/// **Only words go on a row of captions**, and what else is let go of over one or past it stays
/// behind it.
#[test]
fn only_words_go_among_the_captions() {
    let (mut timeline, ids) = with(&[(0, 60)]);
    let row = |id: u32, captions: bool| {
        let mut row = Row::new(RowId(id), RowKind::Picture);
        row.captions = captions.then(Style::captions);
        Change::AddRow { row, at: 0 }
    };
    timeline = timeline.apply(&[row(50, false), row(51, true)]).unwrap();
    let on = |timeline: &Timeline, id: ClipId| {
        let rows = timeline.outward(RowKind::Picture).into_iter();
        let mut rows = rows.map(|r| r.clips.iter().any(|c| c.id == id));
        rows.position(|holds| holds).unwrap()
    };

    // Put down at the captions, a video, a picture and a patch each go one row in.
    for source in [
        Source::Video(A.into()),
        Source::Picture("assets/a.png".into()),
        Source::Output(NodeId(7)),
    ] {
        assert_eq!(nearest(&timeline, &source, 2), 1);
        let (changes, placed) = placing(&timeline, &[(source, Shape::default())], 0, 2);
        assert_eq!(on(&timeline.apply(&changes).unwrap(), placed[0]), 1);
    }
    // And a drag to them, and what is copied from as far out.
    let held = BTreeSet::from([ids[0]]);
    let moved = timeline.apply(&moving(&timeline, &held, ids[0], 0, 2));
    let moved = moved.unwrap();
    assert_eq!(on(&moved, ids[0]), 1);
    let past = timeline.apply(&moving(&timeline, &held, ids[0], 0, 3));
    let past = past.unwrap();
    assert_eq!(on(&past, ids[0]), 2, "past them is a new row behind them");
    assert!(past.outward(RowKind::Picture)[3].captions.is_some());

    // With no room behind them, a new row there is nearer than the one two back.
    let full = placing(&timeline, &[video(3.0, false)], 0, 1).0;
    let full = timeline.apply(&full).unwrap();
    let (changes, placed) = placing(&full, &[video(2.0, false)], 0, 2);
    let after = full.apply(&changes).unwrap();
    assert_eq!(on(&after, placed[0]), 2);
    assert!(after.outward(RowKind::Picture)[3].captions.is_some());

    // Words stay where they are put, and look as the row says.
    let words = Source::Text(Words::new("Hello"));
    let (changes, placed) = placing(&timeline, &[(words, Shape::default())], 0, 0);
    let timeline = timeline.apply(&changes).unwrap();
    let from = on(&timeline, placed[0]) as i32;
    let held = BTreeSet::from([placed[0]]);
    let onto = moving(&timeline, &held, placed[0], 0, 2 - from);
    let onto = timeline.apply(&onto).unwrap();
    assert_eq!(on(&onto, placed[0]), 2);
    assert!(matches!(
        onto.clip(placed[0]).unwrap().source,
        Source::Text(_)
    ));

    // Nothing else gets there by another way.
    let video = timeline.clip(ids[0]).unwrap().clone();
    let put = Change::Put {
        row: RowId(51),
        clip: video,
    };
    assert_eq!(timeline.apply(&[put]), Err(Fault::WrongRow(ids[0])));
    let turned = Change::Captions(timeline.rows[2].id, Some(Style::captions()));
    assert!(timeline.apply(&[turned]).is_err());
}

/// The picture rows from the back, a `C` for one of captions, with where the clips on each start.
fn stack(timeline: &Timeline) -> Vec<(char, Vec<Frames>)> {
    let rows = timeline.outward(RowKind::Picture).into_iter();
    rows.map(|row| {
        let sort = if row.captions.is_some() { 'C' } else { 'P' };
        (sort, row.clips.iter().map(|c| c.start).collect())
    })
    .collect()
}

/// A video from 0 to `end` with two lines of captions over it, from 0 and from 30, and what they
/// are called.
fn captioned(end: Frames) -> (Timeline, ClipId, [ClipId; 2]) {
    let (timeline, ids) = with(&[(0, end)]);
    let line = |from: f64, to: f64, text: &str| crate::timeline::words::Caption {
        from,
        to,
        text: text.into(),
    };
    let lines = [line(0.0, 0.9, "One"), line(1.0, 2.0, "Two")];
    let (changes, row) = crate::timeline::words::captioning(&timeline, &lines);
    let timeline = timeline.apply(&changes).unwrap();
    let lines = timeline.row(row).unwrap();
    let lines = [lines.clips[0].id, lines.clips[1].id];
    (timeline, ids[0], lines)
}

/// Whatever makes a row for a picture makes it behind the captions, which stay in front of all of
/// them.
#[test]
fn a_new_row_of_pictures_is_behind_the_captions() {
    let (timeline, film, lines) = captioned(60);
    let captions = ('C', vec![0, 30]);
    assert_eq!(stack(&timeline), [('P', vec![0]), captions.clone()]);
    let on_top = |changes: Vec<Change>, at: Frames| {
        let after = timeline.apply(&changes).unwrap();
        let rows = [('P', vec![0]), ('P', vec![at]), captions.clone()];
        assert_eq!(stack(&after), rows);
    };
    // Dropped where the main row is taken, on the captions, and past them.
    for level in 0..3 {
        on_top(placing(&timeline, &[video(1.0, true)], 0, level).0, 0);
    }
    // A copy put down on what it is a copy of.
    let copy = Lifted::of(&timeline, &BTreeSet::from([film]));
    on_top(copy.pasted(&timeline, 0).0, 0);

    // With the lines of it, which stay among the captions where there is room for them.
    let scene = Lifted::of(&timeline, &BTreeSet::from([film, lines[0]]));
    let after = timeline.apply(&scene.pasted(&timeline, 60).0).unwrap();
    assert_eq!(stack(&after), [('P', vec![0, 60]), ('C', vec![0, 30, 60])]);
    let after = timeline.apply(&scene.pasted(&timeline, 0).0).unwrap();
    let look = Some(Style::captions());
    let rows = [
        ('P', vec![0]),
        ('P', vec![0]),
        ('C', vec![0, 30]),
        ('C', vec![0]),
    ];
    assert_eq!(stack(&after), rows, "a line over a line is on captions too");
    assert_eq!(after.outward(RowKind::Picture)[3].captions, look);

    // Words of a look of their own are no captions, wherever they are put but on them.
    let title = (Source::Text(Words::new("Title")), Shape::default());
    let long = captioned(200).0;
    for level in [0, 2] {
        let put = placing(&long, std::slice::from_ref(&title), 0, level).0;
        let rows = [('P', vec![0]), ('P', vec![0]), captions.clone()];
        assert_eq!(stack(&long.apply(&put).unwrap()), rows);
    }

    // Dragged out a row, a video takes no line of captions with it.
    let both = BTreeSet::from([film, lines[0], lines[1]]);
    let out = timeline.apply(&moving(&timeline, &both, film, 10, 2));
    let rows = [('P', vec![]), ('P', vec![10]), ('C', vec![10, 40])];
    assert_eq!(stack(&out.unwrap()), rows);
}

/// Behind the nearest row of captions, and in front of one only where a hand has a row there.
#[test]
fn a_row_in_front_of_the_captions_is_only_for_what_is_put_on_it() {
    let (timeline, film, _) = captioned(60);
    let row = Row::new(RowId(90), RowKind::Picture);
    let timeline = timeline.apply(&[Change::AddRow { row, at: 0 }]).unwrap();
    let after = |changes: Vec<Change>| stack(&timeline.apply(&changes).unwrap());
    let lines = ('C', vec![0, 30]);
    let front = placing(&timeline, &[video(1.0, false)], 10, 2).0;
    let rows = [('P', vec![0]), lines.clone(), ('P', vec![10])];
    assert_eq!(after(front), rows);
    // One with no room behind them does not go over them, though there is a row that has it.
    let back = placing(&timeline, &[video(1.0, false)], 0, 0).0;
    let rows = [('P', vec![0]), ('P', vec![0]), lines.clone(), ('P', vec![])];
    assert_eq!(after(back), rows);
    let there = moving(&timeline, &BTreeSet::from([film]), film, 0, 2);
    let rows = [('P', vec![]), lines.clone(), ('P', vec![0])];
    assert_eq!(after(there), rows);

    // Nothing but captions: a picture still goes behind them.
    let bare = timeline.apply(&[
        Change::RemoveRow(RowId(90)),
        Change::RemoveRow(timeline.outward(RowKind::Picture)[0].id),
    ]);
    let bare = bare.unwrap();
    assert_eq!(stack(&bare), vec![lines.clone()]);
    for level in 0..2 {
        let put = placing(&bare, &[video(1.0, false)], 10, level).0;
        let rows = [('P', vec![10]), lines.clone()];
        assert_eq!(stack(&bare.apply(&put).unwrap()), rows);
    }
}

/// A line of captions looks the same where it is no longer among them.
#[test]
fn a_line_taken_off_the_captions_keeps_its_look() {
    let (timeline, _, lines) = captioned(60);
    let look = |timeline: &Timeline, id: ClipId| {
        let (row, clip) = timeline.find(id).unwrap();
        let Source::Text(words) = &clip.source else {
            panic!("no words")
        };
        Timeline::style_of(row, words).clone()
    };
    // From 30 back to 60, where the video leaves the main row free.
    let off = moving(&timeline, &BTreeSet::from([lines[1]]), lines[1], 40, -1);
    let off = timeline.apply(&off).unwrap();
    assert_eq!(stack(&off), [('P', vec![0, 70]), ('C', vec![0])]);
    assert_eq!(look(&off, lines[1]), Style::captions());
    // Copied to a timeline that has no captions.
    let copy = Lifted::of(&timeline, &BTreeSet::from([lines[0]]));
    let (changes, ids) = copy.pasted(&Timeline::default(), 0);
    let other = Timeline::default().apply(&changes).unwrap();
    assert_eq!(look(&other, ids[0]), Style::captions());
}

#[test]
fn moving_takes_what_is_linked_and_stops_at_the_start() {
    let (changes, placed) = placing(&Timeline::default(), &[video(2.0, true)], 10, 0);
    let timeline = Timeline::default().apply(&changes).unwrap();
    let grabbed = placed[1];
    let moved = moving(&timeline, &BTreeSet::from([grabbed]), grabbed, -40, 0);
    let after = timeline.apply(&moved).unwrap();
    assert!(after.clips().all(|c| c.start == 0));
    // Up a row, the sound's own row is made and the picture stays on its.
    let moved = moving(&timeline, &BTreeSet::from([grabbed]), grabbed, 0, 1);
    let after = timeline.apply(&moved).unwrap();
    assert_eq!(after.outward(RowKind::Sound).len(), 2);
    assert_eq!(after.outward(RowKind::Picture).len(), 1);
    assert_eq!(
        after.find(grabbed).unwrap().0.id,
        after.rows.last().unwrap().id
    );
}

#[test]
fn two_clips_can_trade_places() {
    let (timeline, ids) = with(&[(0, 50), (50, 50)]);
    let row = timeline.rows[0].id;
    let at = |id, start| {
        let mut clip = timeline.clip(id).unwrap().clone();
        clip.start = start;
        Change::Put { row, clip }
    };
    let after = timeline.apply(&[at(ids[0], 50), at(ids[1], 0)]).unwrap();
    assert_eq!(after.rows[0].clips[0].id, ids[1]);
}

#[test]
fn a_trim_keeps_what_plays_where_it_was_and_stops_where_the_source_does() {
    let (timeline, ids) = with(&[(60, 60)]);
    let trimmed = |end, to| {
        let changes = trimming(&timeline, ids[0], end, to, ten);
        timeline
            .apply(&changes)
            .unwrap()
            .clip(ids[0])
            .unwrap()
            .clone()
    };
    let later = trimmed(End::Start, 75);
    assert_eq!((later.start, later.end()), (75, 120));
    assert!((later.from - 1.5).abs() < 1e-9);
    // One second of it is before its start, and eight after its end.
    assert_eq!(trimmed(End::Start, 0).start, 30);
    assert_eq!(trimmed(End::Finish, 9000).end(), 330);
    assert_eq!(trimmed(End::Finish, 0).length, 1);
    // A still has no end.
    let (changes, still) = placing(
        &timeline,
        &[(Source::Picture("assets/p.png".into()), Shape::default())],
        400,
        0,
    );
    let timeline = timeline.apply(&changes).unwrap();
    let changes = trimming(&timeline, still[0], End::Finish, 9000, ten);
    let after = timeline.apply(&changes).unwrap();
    assert_eq!(after.clip(still[0]).unwrap().end(), 9000);
}

#[test]
fn a_reversed_clip_trims_from_the_other_end_of_its_source() {
    let (timeline, ids) = with(&[(300, 60)]);
    let timeline = timeline
        .apply(&speeding(&timeline, ids[0], -1.0, ten))
        .unwrap();
    let clip = timeline.clip(ids[0]).unwrap();
    assert_eq!(clip.length, 60);
    // Its last frame, first; and its first, last.
    assert!((clip.from - (1.0 + 59.0 / 30.0)).abs() < 1e-9);
    assert!((clip.second_at(clip.end() - 1, timeline.fps) - 1.0).abs() < 1e-9);
    let end = trimming(&timeline, ids[0], End::Finish, 9000, ten);
    let end = timeline.apply(&end).unwrap();
    assert_eq!(
        end.clip(ids[0]).unwrap().length,
        90,
        "back to the file's start"
    );
    let start = trimming(&timeline, ids[0], End::Start, 0, ten);
    let start = timeline.apply(&start).unwrap();
    let start = start.clip(ids[0]).unwrap();
    assert!(start.from < 10.0 && start.from > 9.9, "{}", start.from);
    // And round again is where it was.
    let back = timeline
        .apply(&speeding(&timeline, ids[0], 1.0, ten))
        .unwrap();
    assert!((back.clip(ids[0]).unwrap().from - 1.0).abs() < 1e-9);
}

#[test]
fn a_trim_over_the_next_clip_is_a_transition_and_never_a_third() {
    let (timeline, ids) = with(&[(0, 50), (50, 50), (100, 50)]);
    let changes = trimming(&timeline, ids[0], End::Finish, 60, ten);
    let after = timeline.apply(&changes).unwrap();
    let row = &after.rows[0];
    assert!(matches!(row.showing(49), Some(Showing::One(c)) if c.id == ids[0]));
    let Some(Showing::Between(a, b, gone)) = row.showing(50) else {
        panic!("{:?}", row.showing(50));
    };
    assert_eq!((a.id, b.id), (ids[0], ids[1]));
    assert!((gone - 0.05).abs() < 1e-9);
    assert!(matches!(row.showing(60), Some(Showing::One(c)) if c.id == ids[1]));
    assert_eq!(row.showing(150), None);
    let changes = trimming(&timeline, ids[0], End::Finish, 9000, ten);
    let after = timeline.apply(&changes).unwrap();
    assert_eq!(after.clip(ids[0]).unwrap().end(), 99);
}

#[test]
fn a_cut_leaves_every_frame_as_it_was() {
    let (changes, placed) = placing(&Timeline::default(), &[video(4.0, true)], 0, 0);
    let mut timeline = Timeline::default().apply(&changes).unwrap();
    let faded = fading(&timeline, placed[0], End::Start, 20);
    timeline = timeline.apply(&faded).unwrap();
    let second = |t: &Timeline, frame| {
        let Some(Showing::One(c)) = t.rows[0].showing(frame) else {
            panic!("one clip at {frame}");
        };
        c.second_at(frame, t.fps)
    };
    let after = timeline
        .apply(&cutting(&timeline, &BTreeSet::new(), 45))
        .unwrap();
    assert_eq!(after.clips().count(), 4);
    for frame in 0..120 {
        assert!((second(&timeline, frame) - second(&after, frame)).abs() < 1e-9);
    }
    // Each side keeps its own sound.
    let right = after.rows[0].clips[1].id;
    assert_eq!(after.linked(right).len(), 2);
    assert_eq!(after.linked(placed[0]), placed.iter().copied().collect());
    assert_eq!(after.rows[0].clips[0].fade, (20, 0));
    assert_eq!(after.rows[0].clips[1].fade, (0, 0));
    // Where a clip already begins there is nothing to cut.
    assert_eq!(cutting(&after, &BTreeSet::new(), 45), []);
}

#[test]
fn a_cut_is_of_the_clips_chosen_where_one_is_there() {
    let (timeline, ids) = with(&[(0, 100)]);
    let (changes, over) = placing(&timeline, &[video(2.0, false)], 10, 1);
    let timeline = timeline.apply(&changes).unwrap();
    let cut = |chosen: &[ClipId]| {
        let chosen = chosen.iter().copied().collect();
        let after = timeline.apply(&cutting(&timeline, &chosen, 30)).unwrap();
        places(&after).iter().map(Vec::len).collect::<Vec<_>>()
    };
    assert_eq!(cut(&[over[0]]), [1, 2]);
    assert_eq!(cut(&[ids[0]]), [2, 1]);
    assert_eq!(cut(&[]), [2, 2]);
}

#[test]
fn a_cut_in_a_transition_makes_a_cut_of_it() {
    let (timeline, _) = with(&[(0, 100), (80, 100)]);
    for at in 80..=100 {
        let after = timeline.apply(&cutting(&timeline, &BTreeSet::new(), at));
        assert_eq!(places(&after.unwrap()), [vec![(0, at), (at, 180)]], "{at}");
    }
}

/// **Cut inside a transition, a video keeps the long part of its sound**: the two pictures meet
/// there, and the sounds, which only met, are cut a little to one side. What is cut off is a clip of
/// its own, whichever of the two rows crosses.
#[test]
fn a_cut_in_a_transition_leaves_each_picture_its_own_sound() {
    for crossing in [RowKind::Picture, RowKind::Sound] {
        let (mut timeline, ids) = with(&[(0, 60), (60, 60)]);
        let row = timeline.outward(RowKind::Sound)[0].id;
        for (id, start) in [(50, 0), (51, 60)] {
            let mut clip = Clip::new(ClipId(id), Source::Sound(A.into()), start, 60);
            clip.from = 1.0;
            timeline = timeline.apply(&[Change::Put { row, clip }]).unwrap();
        }
        for (picture, sound) in [(ids[0].0, 50), (ids[1].0, 51)] {
            let link = linking(&timeline, &set(&[picture, sound]));
            timeline = timeline.apply(&link).unwrap();
        }
        // The one row crosses from 53 to 68, and the other only meets.
        for row in timeline.rows.iter_mut().filter(|r| r.kind == crossing) {
            row.clips[0].length = 68;
            (row.clips[1].start, row.clips[1].length) = (53, 67);
        }
        for at in [56, 60, 64] {
            let changes = cutting(&timeline, &BTreeSet::new(), at);
            let after = timeline.apply(&changes).unwrap();
            let own = |id: u32| {
                let linked = after.linked(ClipId(id)).into_iter();
                let places = linked.map(|id| after.clip(id).unwrap());
                let mut places: Vec<_> = places.map(|c| (c.start, c.end())).collect();
                places.sort_unstable();
                places
            };
            let near = at.min(60);
            assert_eq!(own(ids[0].0), [(0, near), (0, at)], "{crossing:?} {at}");
            let near = at.max(60);
            assert_eq!(own(ids[1].0), [(at, 120), (near, 120)], "{crossing:?} {at}");
        }
    }
}

#[test]
fn a_stretch_plays_the_same_part_in_another_time() {
    let (timeline, ids) = with(&[(0, 60)]);
    let after = timeline
        .apply(&stretching(&timeline, ids[0], End::Finish, 120, ten))
        .unwrap();
    let clip = after.clip(ids[0]).unwrap();
    assert_eq!(clip.length, 120);
    assert!((clip.speed - 0.5).abs() < 1e-9);
    assert!((clip.second_at(clip.end(), after.fps) - 3.0).abs() < 1e-9);
}

/// **A stretch stops at the fastest and the slowest a clip plays**, as a trim does where there is
/// no more to play: every place past that is the last one that fits.
#[test]
fn a_stretch_stops_at_the_fastest_and_the_slowest() {
    for (speed, end) in [
        (1.0, End::Finish),
        (1.0, End::Start),
        (-1.0, End::Finish),
        (-1.0, End::Start),
        (3.7, End::Finish),
    ] {
        let (mut timeline, ids) = with(&[(4000, 60)]);
        let quick = setting(&timeline, &set(&[ids[0].0]), |c| {
            // Backwards there are two seconds before it.
            c.from = if speed < 0.0 { 3.0 } else { 1.0 };
            c.speed = speed;
        });
        timeline = timeline.apply(&quick).unwrap();
        let to = |by: Frames| {
            let changes = stretching(&timeline, ids[0], end, by, ten);
            let clip = timeline.apply(&changes).unwrap();
            let clip = clip.clip(ids[0]).unwrap().clone();
            assert_eq!(clip.speed, fitted_speed(clip.speed), "{speed} {end:?}");
            (clip.length, clip.speed.abs())
        };
        let (short, long) = match end {
            End::Finish => (4001, 60_000),
            End::Start => (4059, 0),
        };
        let fastest = to(short);
        assert!(fastest.0 < 60 && fastest.1 > 0.7 * SPEEDS.1, "{fastest:?}");
        let slowest = to(long);
        assert!(slowest.0 > 60 && slowest.1 < 1.1 * SPEEDS.0, "{slowest:?}");
    }
}

#[test]
fn a_faster_clip_is_shorter_and_a_slower_one_only_as_long_as_there_is_room() {
    let (timeline, ids) = with(&[(0, 60), (60, 60), (120, 60)]);
    let fast = timeline
        .apply(&speeding(&timeline, ids[0], 2.0, ten))
        .unwrap();
    assert_eq!(fast.clip(ids[0]).unwrap().length, 30);
    let slow = timeline
        .apply(&speeding(&timeline, ids[0], 0.25, ten))
        .unwrap();
    assert_eq!(slow.clip(ids[0]).unwrap().end(), 60, "up to the next one");
    let free = with(&[(0, 60), (90, 60)]);
    let slow = free.0.apply(&speeding(&free.0, free.1[0], 0.5, ten));
    assert_eq!(slow.unwrap().clip(ids[0]).unwrap().end(), 90);
    let held = timeline
        .apply(&speeding(&timeline, ids[0], 0.0, ten))
        .unwrap();
    let held = held.clip(ids[0]).unwrap();
    assert_eq!(held.length, 60);
    assert!((held.second_at(59, timeline.fps) - 1.0).abs() < 1e-9);
}

#[test]
fn a_slip_moves_what_is_played_and_not_the_clip() {
    let (timeline, ids) = with(&[(30, 60)]);
    let slipped = |by| {
        let changes = slipping(&timeline, ids[0], by, ten);
        let clip = timeline
            .apply(&changes)
            .unwrap()
            .clip(ids[0])
            .unwrap()
            .clone();
        assert_eq!((clip.start, clip.length), (30, 60));
        clip.from
    };
    assert!((slipped(0.5) - 1.5).abs() < 1e-9);
    assert!(slipped(-9.0).abs() < 1e-9);
    assert!((slipped(90.0) - 8.0).abs() < 1e-6);
}

#[test]
fn copies_are_new_clips_with_links_of_their_own() {
    let (changes, placed) = placing(&Timeline::default(), &[video(2.0, true)], 5, 0);
    let timeline = Timeline::default().apply(&changes).unwrap();
    let lifted = Lifted::of(&timeline, &BTreeSet::from([placed[0]]));
    let (changes, copies) = lifted.pasted(&timeline, 200);
    let after = timeline.apply(&changes).unwrap();
    assert_eq!(copies.len(), 2);
    assert!(copies.iter().all(|c| !placed.contains(c)));
    assert_eq!(after.linked(copies[0]), copies.iter().copied().collect());
    assert!(copies.iter().all(|c| after.clip(*c).unwrap().start == 200));
}

/// A video too large to be a frame still gives the timeline its rate.
#[test]
fn a_video_too_large_for_a_frame_gives_its_rate() {
    let mut media = video(2.0, false);
    (media.1.size, media.1.fps) = (Some((20_000, 100)), Some(25.0));
    let (changes, placed) = placing(&Timeline::default(), &[media], 0, 0);
    let timeline = Timeline::default().apply(&changes).unwrap();
    assert_eq!(timeline.frame, Timeline::default().frame);
    assert_eq!(timeline.fps, Fps::whole(25));
    assert_eq!(timeline.clip(placed[0]).unwrap().length, 50);
}

/// **The range plays as far as there are clips**, and is kept as it was set: with clips there
/// again it is as long as before.
#[test]
fn a_range_ends_where_the_clips_do() {
    let (timeline, ids) = with(&[(0, 50), (50, 50)]);
    let ranged = |range| timeline.apply(&[Change::Range(Some(range))]).unwrap();
    let set = ranged((10, 90));
    assert_eq!(set.span(), (10, 90));
    let shorter = set
        .apply(&removing(&set, &BTreeSet::from([ids[1]])))
        .unwrap();
    assert_eq!((shorter.span(), shorter.range), ((10, 50), Some((10, 90))));
    // One with no clip in it has no frame in it.
    let set = ranged((60, 90));
    let none = set
        .apply(&removing(&set, &BTreeSet::from([ids[1]])))
        .unwrap();
    assert_eq!(none.span(), (50, 50));
}

/// **A copy lasts the seconds it did on a timeline of another rate**, with its fades, and what
/// met still meets.
#[test]
fn a_copy_lasts_as_long_at_another_rate() {
    let (mut timeline, ids) = with(&[(0, 30), (30, 31), (90, 15)]);
    timeline.rows[0].clips[0].fade = (15, 6);
    let lifted = Lifted::of(&timeline, &ids.iter().copied().collect());
    let double = Timeline {
        fps: Fps::whole(60),
        ..Timeline::default()
    };
    let (changes, copies) = lifted.pasted(&double, 100);
    let after = double.apply(&changes).unwrap();
    assert_eq!(places(&after), [[(100, 160), (160, 222), (280, 310)]]);
    assert_eq!(after.clip(copies[0]).unwrap().fade, (30, 12));
}

#[test]
fn another_rate_keeps_every_clip_where_it_was_in_seconds() {
    let (timeline, ids) = with(&[(0, 30), (30, 31), (61, 1), (62, 1), (63, 1)]);
    let after = timeline.apply(&[Change::Fps(Fps::whole(60))]).unwrap();
    assert_eq!(after.clip(ids[1]).unwrap().start, 60);
    assert_eq!(after.clip(ids[1]).unwrap().end(), 122);
    // Slower, a clip of one frame is still one, and in its place.
    let after = timeline.apply(&[Change::Fps(Fps::whole(10))]).unwrap();
    assert_eq!(after.clips().count(), 5);
    assert!(after.clips().all(|c| c.length >= 1));
}

#[test]
fn an_edge_catches_on_the_nearest_thing_in_reach() {
    let (timeline, ids) = with(&[(0, 50), (100, 50)]);
    let on = catches(&timeline, &BTreeSet::from([ids[1]]), 77);
    assert_eq!(on, [0, 50, 77]);
    let clip = timeline.clip(ids[1]).unwrap();
    let edges = [clip.start, clip.end()];
    assert_eq!(caught(&edges, -47, &on, 5), (-50, Some(50)));
    assert_eq!(
        caught(&edges, -72, &on, 5),
        (-73, Some(77)),
        "its end on the playhead"
    );
    assert_eq!(caught(&edges, -40, &on, 5), (-40, None));
}

#[test]
fn a_file_that_is_no_timeline_is_refused_and_one_that_is_comes_back_itself() {
    let (timeline, ids) = with(&[(0, 100), (80, 100)]);
    let mut turned = setting(&timeline, &BTreeSet::from([ids[0]]), |clip| {
        clip.set(Knob::Turn, 0.25);
        clip.set(Knob::Opacity, 7.0);
        clip.set(Knob::Round, 0.5);
        clip.set(Knob::Feather, 2.0);
        clip.key(Knob::Round, 10);
        clip.blend = Blend::Screen;
        clip.mirror = true;
    });
    turned.push(Change::Fps(Fps::ntsc(30)));
    turned.push(Change::Marks(vec![Mark {
        at: 30,
        name: "drop".into(),
    }]));
    let timeline = timeline.apply(&turned).unwrap();
    let text = serde_json::to_string(&timeline).unwrap();
    assert!(text.contains(r#""fps":"30000/1001""#), "{text}");
    assert!(!text.contains("opacity"), "one is the default: {text}");
    let back: Timeline = serde_json::from_str(&text).unwrap();
    assert_eq!(back, timeline);
    let clip = back.clip(ids[0]).unwrap();
    let edge = [Knob::Round, Knob::Feather].map(|knob| clip.knob(knob, 50));
    assert_eq!(edge, [0.5, 0.5], "the most a fade is wide");
    assert_eq!(back.clip(ids[1]).unwrap().knob(Knob::Round, 90), 0.0);
    let bad = text.replace(r#""start":80"#, r#""start":0"#);
    assert_ne!(bad, text);
    assert!(serde_json::from_str::<Timeline>(&bad).is_err());
}

/// A number that moves is where it was on every frame, whatever is done to the clip's ends.
/// Three clips that fade one into the next, the second fade beginning on the frame the first ends.
#[test]
fn a_cut_where_two_fades_meet_cuts_the_other_rows() {
    let (timeline, ids) = with(&[(0, 60), (30, 60), (60, 60)]);
    let song = Source::Sound("assets/song.ogg".into());
    let song = [(song.clone(), ten(&song))];
    let timeline = timeline.apply(&placing(&timeline, &song, 0, 0).0).unwrap();
    let cut = timeline.apply(&cutting(&timeline, &BTreeSet::new(), 60));
    let cut = cut.unwrap();
    for id in ids {
        assert_eq!(cut.clip(id), timeline.clip(id));
    }
    let sounds = &cut.rows.last().unwrap().clips;
    assert_eq!((sounds.len(), sounds[1].start), (2, 60));
}

#[test]
fn the_most_a_number_is_at_is_while_its_clip_is_on() {
    let (timeline, ids) = with(&[(10, 60)]);
    let mut clip = timeline.clip(ids[0]).unwrap().clone();
    assert_eq!(clip.most(Knob::Scale), 1.0);
    clip.set(Knob::Scale, 0.5);
    assert_eq!(clip.most(Knob::Scale), 0.5);
    clip.key(Knob::Scale, 20);
    clip.turn(Knob::Scale, 30, 3.0);
    clip.turn(Knob::Scale, 40, 1.0);
    assert_eq!(clip.most(Knob::Scale), 3.0);
    // The key past its new end is where the number is going and not where it gets to.
    clip.length = 16;
    let last = clip.knob(Knob::Scale, 25);
    assert!((1.0..2.0).contains(&last));
    assert_eq!(clip.most(Knob::Scale), last);
}

#[test]
fn a_curve_stays_where_it_was_through_a_cut_and_a_trim() {
    let (timeline, ids) = with(&[(10, 60)]);
    let ids = BTreeSet::from([ids[0]]);
    let keyed = setting(&timeline, &ids, |clip| {
        clip.key(Knob::Opacity, 20);
        clip.turn(Knob::Opacity, 20, 0.0);
        clip.turn(Knob::Opacity, 50, 1.0);
        clip.set(Knob::Scale, 2.0);
    });
    let timeline = timeline.apply(&keyed).unwrap();
    let at = |timeline: &Timeline, frame| {
        let clip = timeline.clips().find(|c| c.holds(frame)).unwrap();
        (
            clip.knob(Knob::Opacity, frame),
            clip.knob(Knob::Scale, frame),
        )
    };
    assert_eq!(at(&timeline, 10), (0.0, 2.0));
    assert_eq!(at(&timeline, 35), (0.5, 2.0), "half way, smoothly");
    assert_eq!(at(&timeline, 69), (1.0, 2.0));

    let cut = timeline.apply(&cutting(&timeline, &ids, 35)).unwrap();
    assert_eq!(cut.clips().count(), 2);
    let id = *ids.first().unwrap();
    let trimmed = trimming(&timeline, id, End::Start, 30, ten);
    let trimmed = timeline.apply(&trimmed).unwrap();
    for frame in 10..70 {
        assert_eq!(at(&cut, frame), at(&timeline, frame), "{frame}");
        if frame >= 30 {
            assert_eq!(at(&trimmed, frame), at(&timeline, frame), "{frame}");
        }
    }
    // And back out: the keys before its start were kept.
    let out = trimming(&trimmed, id, End::Start, 10, ten);
    let out = trimmed.apply(&out).unwrap();
    let curves = |t: &Timeline| t.clip(id).map(|c| c.curves.clone());
    assert_eq!(curves(&out), curves(&timeline));

    // Twice as long, it takes twice as long to come in; moved, it takes its keys along.
    let long = stretching(&timeline, id, End::Finish, 130, ten);
    let long = timeline.apply(&long).unwrap();
    assert_eq!(at(&long, 10 + 2 * 25), (0.5, 2.0));
    let moved = moving(&timeline, &ids, id, 7, 0);
    let moved = timeline.apply(&moved).unwrap();
    assert_eq!(at(&moved, 42), (0.5, 2.0));
}

#[test]
fn a_picture_is_as_large_as_its_fit_and_scale_make_it() {
    let clip = Clip::new(ClipId(1), Source::Picture("assets/a.png".into()), 0, 10);
    let picture = Picture::Output(NodeId(1));
    let half = |fit, scale, size, frame| {
        let mut clip = clip.clone();
        clip.fit = fit;
        clip.set(Knob::Scale, scale);
        Timeline::shot(&clip, 0, picture).half(size, frame)
    };
    let (wide, square) = ((1920, 960), (500, 500));
    assert_eq!(half(Fit::Inside, 1.0, square, wide), [1.0, 1.0]);
    assert_eq!(half(Fit::Fill, 1.0, square, wide), [2.0, 2.0]);
    assert_eq!(
        half(Fit::Blurred, 1.0, square, wide),
        [1.0, 1.0],
        "in front"
    );
    assert_eq!(half(Fit::Inside, 0.5, wide, wide), [1.0, 0.5]);
    // 16:9 but for a rounding: 1079.16 of the frame's 1080 rows.
    let hd = half(Fit::Inside, 1.0, (854, 480), (1920, 1080));
    assert_eq!(hd, [16.0 / 9.0, 1.0]);
    let own = half(Fit::Own, 2.0, (240, 480), wide);
    assert_eq!(own, [0.5, 1.0]);
}

#[test]
fn turning_a_number_makes_a_key_only_where_it_moves() {
    let mut clip = Clip::new(ClipId(1), Source::Video(A.into()), 100, 50);
    clip.turn(Knob::X, 110, 0.5);
    assert_eq!((clip.knob(Knob::X, 100), clip.curves.len()), (0.5, 0));
    clip.key(Knob::X, 110);
    assert!(clip.knobs.is_empty(), "one place for it");
    clip.turn(Knob::X, 120, 9.0);
    assert_eq!(clip.curves[&Knob::X].keys().len(), 2);
    assert_eq!(clip.knob(Knob::X, 149), 4.0, "inside its range");
    clip.unkey(Knob::X, 115);
    assert_eq!(clip.curves[&Knob::X].keys().len(), 2, "no key there");
    clip.unkey(Knob::X, 110);
    clip.unkey(Knob::X, 120);
    assert!(clip.curves.is_empty());
    assert_eq!(clip.knob(Knob::X, 100), 4.0, "still, where the last had it");
}

#[test]
fn layers_are_back_first_and_a_transition_is_one_of_them() {
    let (timeline, ids) = with(&[(0, 100), (80, 100)]);
    let (changes, over) = placing(&timeline, &[video(3.0, false)], 60, 1);
    let timeline = timeline.apply(&changes).unwrap();
    let port = |c: &Clip| Some(Picture::Output(crate::graph::NodeId(c.id.0)));
    let layers = timeline.layers(90, port);
    let ids_of = |l: &[Layer]| l.iter().map(|l| l.clip).collect::<Vec<_>>();
    assert_eq!(ids_of(&layers), [ids[0], over[0]]);
    let second = layers[0].over.as_ref().unwrap();
    assert_eq!(second.clip, ids[1]);
    assert!((second.amount - 0.525).abs() < 1e-6);
    // A picture that is not there yet leaves the other shown whole.
    let layers = timeline.layers(90, |c| (c.id != ids[0]).then(|| port(c)).flatten());
    assert_eq!(ids_of(&layers), [ids[1], over[0]]);
    assert_eq!(layers[0].over, None);
    // And so does one that is off, whichever of the two it is.
    for (off, left) in [(0, 1), (1, 0)] {
        let changes = turning_off(&timeline, &BTreeSet::from([ids[off]]));
        let layers = timeline.apply(&changes).unwrap().layers(90, port);
        assert_eq!(ids_of(&layers), [ids[left], over[0]]);
        assert_eq!(layers[0].over, None);
    }
    // A row that is off is not there: neither drawn nor beneath anything.
    let row = timeline
        .rows
        .iter()
        .find(|r| r.clips.iter().any(|c| c.id == ids[0]));
    let off = Change::SetRow {
        id: row.unwrap().id,
        name: String::new(),
        off: true,
    };
    let timeline = timeline.apply(&[off]).unwrap();
    assert_eq!(ids_of(&timeline.layers(90, port)), over);
}

/// Numbers that look random and are the same every run.
pub(super) struct Dice(pub(super) u64);

impl Dice {
    pub(super) fn roll(&mut self, below: i64) -> i64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as i64) % below.max(1)
    }
}

/// Whatever is done to it, in whatever order, every edit lands and leaves a timeline that is one.
#[test]
fn any_run_of_edits_leaves_a_timeline_that_is_one() {
    for seed in 0..60 {
        let mut dice = Dice(seed * 7919 + 1);
        let mut timeline = Timeline::default();
        for step in 0..150 {
            let ids: Vec<ClipId> = timeline.clips().map(|c| c.id).collect();
            let id = ids
                .get(dice.roll(ids.len() as i64) as usize)
                .copied()
                .unwrap_or_default();
            let end = if dice.roll(2) == 0 {
                End::Start
            } else {
                End::Finish
            };
            let at = dice.roll(600);
            let chosen: BTreeSet<ClipId> = ids
                .iter()
                .copied()
                .filter(|_| dice.roll(4) == 0)
                .chain([id])
                .collect();
            let kind = dice.roll(31);
            let changes = match kind {
                0 | 1 => {
                    let media = video(dice.roll(90) as f64 / 10.0, dice.roll(2) == 0);
                    placing(&timeline, &[media], at, dice.roll(3) as usize).0
                }
                2 | 3 => moving(&timeline, &chosen, id, at - 300, dice.roll(5) as i32 - 2),
                4 | 5 => trimming(&timeline, id, end, at, ten),
                6 => stretching(&timeline, id, end, at, ten),
                7 => speeding(&timeline, id, dice.roll(40) as f64 / 10.0 - 2.0, ten),
                8 | 9 => cutting(
                    &timeline,
                    &if step % 2 == 0 { chosen } else { set(&[]) },
                    at,
                ),
                10 => removing(&timeline, &BTreeSet::from([id])),
                11 => {
                    Lifted::of(&timeline, &BTreeSet::from([id]))
                        .pasted(&timeline, at)
                        .0
                }
                12 | 13 => {
                    let made = if dice.roll(3) == 0 {
                        Source::Color(Paint::default())
                    } else {
                        Source::Text(Words::new("Hello"))
                    };
                    let level = dice.roll(4) as usize;
                    placing(&timeline, &[(made, Shape::default())], at, level).0
                }
                // Captions anywhere among the rows, and at most two rows of them.
                14 if timeline
                    .rows
                    .iter()
                    .filter(|r| r.captions.is_some())
                    .count()
                    < 2 =>
                {
                    let mut row = Row::new(RowId(timeline.next()), RowKind::Picture);
                    row.captions = Some(Style::captions());
                    let pictures = timeline.outward(RowKind::Picture).len();
                    let at = dice.roll(pictures as i64 + 1) as usize;
                    vec![Change::AddRow { row, at }]
                }
                16 => match timeline.find(id) {
                    // Half of the time where there is one: after a clip.
                    Some((row, clip)) => closing(&timeline, row.id, clip.end() + at % 9),
                    None => Vec::new(),
                },
                17 => extracting(&timeline, &chosen),
                18 => trimming_to(
                    &timeline,
                    &if step % 2 == 0 { chosen } else { set(&[]) },
                    end,
                    at,
                ),
                19 => nudging(&timeline, &chosen, at - 300),
                20 | 21 => {
                    let after = timeline.find(id).and_then(|(row, clip)| {
                        let at = row.clips.iter().position(|c| c.id == clip.id)?;
                        row.clips.get(at + 1).filter(|n| n.start <= clip.end())
                    });
                    after.map_or(Vec::new(), |next| {
                        rolling(&timeline, (id, next.id), at - 300, ten)
                    })
                }
                22 => {
                    let on = timeline.clip(id).map_or(at, |c| c.start + at % c.length);
                    freezing(&timeline, id, on).map_or(Vec::new(), |(changes, _)| changes)
                }
                // A key of the speed put, turned, taken, moved or let go of another way.
                26..=30 => {
                    let clip = timeline.clip(id);
                    let on = clip.map_or(0, |c| at % c.length);
                    let (to, value) = (dice.roll(300), dice.roll(1600) as f32 / 100.0);
                    let keys = clip.and_then(Clip::ramp).map_or(&[][..], |c| c.keys());
                    let near = keys.get(dice.roll(4) as usize).map_or(on, |key| key.at);
                    let stays = [Some(on), None, None, Some(to), None][kind as usize - 26];
                    keying(&timeline, id, stays, ten, |clip| match kind {
                        26 => clip.key(Knob::Speed, clip.start + on),
                        27 => clip.turn(Knob::Speed, clip.start + near, value),
                        28 => clip.unkey(Knob::Speed, clip.start + near),
                        29 => clip.curves.values_mut().for_each(|c| c.shift_key(near, to)),
                        _ => {
                            let ease = Ease::ALL[(to % 5) as usize];
                            clip.curves.values_mut().for_each(|c| c.ease(near, ease));
                        }
                    })
                }
                23 | 24 => {
                    let (source, shape) = video(dice.roll(100) as f64 / 10.0, dice.roll(2) == 0);
                    let source = match dice.roll(3) {
                        0 => Source::Picture("assets/still.png".into()),
                        1 => Source::Sound(A.into()),
                        _ => source,
                    };
                    replacing(&timeline, id, &source, shape)
                }
                _ => slipping(&timeline, id, at as f64 / 100.0 - 3.0, ten),
            };
            if ids.is_empty() && kind > 1 {
                continue;
            }
            let before = timeline;
            timeline = match before.apply(&changes) {
                Ok(after) => after,
                Err(fault) => {
                    panic!("seed {seed} step {step} kind {kind}: {fault:?}\n{changes:#?}")
                }
            };
            if kind == 7 {
                let rows = |t: &Timeline| t.rows.iter().map(|r| r.clips.len()).collect::<Vec<_>>();
                assert_eq!(rows(&before), rows(&timeline), "seed {seed} step {step}");
            }
            for row in timeline.rows.iter().filter(|r| r.captions.is_some()) {
                let words = |c: &Clip| matches!(c.source, Source::Text(_));
                assert!(
                    row.clips.iter().all(words),
                    "seed {seed} step {step} kind {kind}: only words among captions"
                );
            }
            for clip in timeline.clips().filter(|c| c.source.is_timed()) {
                let last = clip.second_at(clip.end() - 1, timeline.fps);
                let (low, high) = (clip.from.min(last), clip.from.max(last));
                // What keys come to is right to a thousandth of a frame.
                let slack = if clip.ramp().is_some() { 1e-4 } else { 1e-6 };
                assert!(
                    low > -slack && high < 10.0 + slack,
                    "seed {seed} step {step} kind {kind}: plays {low} to {high}"
                );
            }
            let whole = timeline.apply(&[Change::Fps(Fps::ALL[dice.roll(8) as usize])]);
            assert!(whole.is_ok(), "seed {seed} step {step}: another rate");
        }
    }
}

/// A transition is no longer for a clip being slower, and as long for its being faster as leaves
/// the one coming in a frame of its own.
#[test]
fn another_speed_keeps_a_clip_in_its_place() {
    // The second comes in over the last 20 frames of the first, and goes over 10 of the third.
    let (timeline, ids) = with(&[(0, 60), (40, 60), (90, 60)]);
    let at = |speed: f64| {
        let after = timeline.apply(&speeding(&timeline, ids[1], speed, ten));
        let after = after.unwrap();
        let clip = after.clip(ids[1]).unwrap().clone();
        assert_eq!(after.rows.len(), 2, "no row of its own at {speed}");
        (clip.start, clip.end(), clip.speed)
    };
    assert_eq!(at(0.5), (40, 100, 0.5), "it crosses the third as it did");
    assert_eq!(at(2.0), (40, 70, 2.0));
    // 21 frames are the least, and the 60 it plays are all in them.
    assert_eq!(at(16.0), (40, 61, 60.0 / 21.0));
    // Backwards its last frame is the part's first and takes none of it: 59 over 20.
    assert_eq!(at(-16.0), (40, 61, -59.0 / 20.0));

    // Its sound is as long as it is, whatever is on the row of sounds.
    let (changes, pair) = placing(&timeline, &[video(4.0, true)], 150, 0);
    let timeline = timeline.apply(&changes).unwrap();
    let back = moving(&timeline, &BTreeSet::from([pair[0]]), pair[0], -20, 0);
    let timeline = timeline.apply(&back).unwrap();
    let after = timeline.apply(&speeding(&timeline, pair[1], 16.0, ten));
    let after = after.unwrap();
    let [picture, sound] = [pair[0], pair[1]].map(|id| after.clip(id).unwrap());
    // From 130 to 150 is the transition.
    assert_eq!((picture.start, picture.end()), (130, 151));
    assert_eq!((sound.start, sound.end()), (130, 151));
    assert_eq!((picture.speed, sound.speed), (120.0 / 21.0, 120.0 / 21.0));

    // One that was held has little left to play, and is no shorter for it.
    let mut held = timeline.clip(ids[1]).unwrap().clone();
    (held.speed, held.from) = (0.0, 9.9);
    let row = timeline.find(ids[1]).unwrap().0.id;
    let timeline = timeline.apply(&[Change::Put { row, clip: held }]).unwrap();
    let after = timeline.apply(&speeding(&timeline, ids[1], 1.0, ten));
    let after = after.unwrap();
    let clip = after.clip(ids[1]).unwrap();
    assert_eq!((clip.start, clip.end(), clip.speed), (40, 61, 1.0));
    assert!(
        (clip.from - 9.3).abs() < 1e-9,
        "the last 21 frames there are"
    );
    assert_eq!(after.rows.len(), timeline.rows.len());
}

/// Each moment of a drag, sent after the one before it, leaves what it would have alone.
#[test]
fn a_drag_restated_is_the_drag() {
    let (began, ids) = with(&[(0, 60), (100, 60)]);
    let held = BTreeSet::from([ids[0]]);
    let mut now = began.clone();
    // Along, onto a row of its own, further out than there are rows, and back again.
    for (by, out) in [(10, 0), (80, 0), (80, 1), (300, 1), (5, 0)] {
        let then = began
            .apply(&moving(&began, &held, ids[0], by, out))
            .unwrap();
        let sent = restating(&now, &then, &held);
        let named = Edit::live("Move clip", sent.clone()).clips();
        assert_eq!(named, held, "{by} {out}");
        now = now.apply(&sent).unwrap();
        assert_eq!(now.rows, then.rows, "{by} {out}");
        assert!(restating(&now, &then, &held).is_empty());
    }
    let sent = restating(&now, &began, &held);
    assert_eq!(now.apply(&sent).unwrap().rows, began.rows);
}

/// A sound can go on after its picture and begin before it. The two stay linked, and what each
/// plays when is as it was.
#[test]
fn an_end_trimmed_alone_leaves_what_it_is_linked_to() {
    let media = [video(10.0, true)];
    let timeline = Timeline::default();
    let timeline = timeline
        .apply(&placing(&timeline, &media, 60, 0).0)
        .unwrap();
    let [picture, sound] =
        [RowKind::Picture, RowKind::Sound].map(|kind| timeline.outward(kind)[0].clips[0].id);
    let changes = trimming(&timeline, picture, End::Start, 100, ten);
    let timeline = timeline.apply(&changes).unwrap();
    let alone = |id, end, to| {
        let changes = trimming_alone(&timeline, id, end, to, ten);
        let then = timeline.apply(&changes).unwrap();
        let [picture, sound] = [picture, sound].map(|id| then.clip(id).unwrap());
        assert!(picture.link.is_some() && picture.link == sound.link);
        let [seen, heard] = [picture, sound].map(|c| c.second_at(200, then.fps));
        assert!((seen - heard).abs() < 1e-9);
        [picture, sound].map(|c| (c.start, c.end()))
    };
    assert_eq!(alone(sound, End::Start, 80), [(100, 360), (80, 360)]);
    assert_eq!(alone(sound, End::Start, 0), [(100, 360), (60, 360)]);
    assert_eq!(alone(picture, End::Finish, 300), [(100, 300), (100, 360)]);
}

/// A copy of what is held goes where that would, as a new clip: over nothing, and its original
/// stays.
#[test]
fn a_copy_leaves_what_it_is_of_and_lies_over_nothing() {
    let (timeline, ids) = with(&[(0, 50), (50, 40), (200, 30)]);
    let a = ids[0];
    let copy = |by, out| {
        let (changes, copies) = copying(&timeline, &BTreeSet::from([a]), a, by, out);
        let then = timeline.apply(&changes).unwrap();
        let was: Vec<&Clip> = timeline.clips().collect();
        let stay: Vec<&Clip> = then.clips().filter(|c| ids.contains(&c.id)).collect();
        assert_eq!(stay, was);
        let is = copies.get(&a).and_then(|id| then.find(*id));
        is.map(|(row, clip)| {
            let level = then.outward(row.kind).iter().position(|r| r.id == row.id);
            (level.unwrap(), clip.start)
        })
    };
    assert_eq!(copy(120, 0), Some((0, 120)), "where there is room");
    assert_eq!(
        copy(60, 0),
        Some((0, 90)),
        "after the one it is let go of on"
    );
    assert_eq!(
        copy(10, 0),
        Some((1, 10)),
        "with none after that, a row out"
    );
    assert_eq!(copy(170, 0), Some((1, 170)));
    assert_eq!(copy(-20, 1), Some((1, 0)));
    assert_eq!(copy(0, 0), None);
}
