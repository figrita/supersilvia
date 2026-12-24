// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::graph::NodeId;
use crate::timeline::words::Words;
use crate::timeline::{Blend, Fit, Knob, Layer, Picture, Showing};

const A: &str = "assets/a.mp4";

fn video(seconds: f64, sound: bool) -> (Source, Shape) {
    let shape = Shape {
        seconds: Some(seconds),
        size: Some((1920, 1080)),
        fps: Some(30.0),
        sound,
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

/// **Only words go on a row of captions**: anything else let go of over one goes to the nearest
/// row that takes it, behind the captions before in front of them.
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
    let front = timeline.apply(&moving(&timeline, &held, ids[0], 0, 3));
    let front = front.unwrap();
    assert_eq!(on(&front, ids[0]), 3, "past them is in front of them");

    // With no room behind them, a new row in front is nearer than the one two back.
    let full = placing(&timeline, &[video(3.0, false)], 0, 1).0;
    let full = timeline.apply(&full).unwrap();
    let (changes, placed) = placing(&full, &[video(2.0, false)], 0, 2);
    let after = full.apply(&changes).unwrap();
    assert_eq!(on(&after, placed[0]), 3);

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

#[test]
fn a_stretch_plays_the_same_part_in_another_time() {
    let (timeline, ids) = with(&[(0, 60)]);
    let after = timeline
        .apply(&stretching(&timeline, ids[0], End::Finish, 120))
        .unwrap();
    let clip = after.clip(ids[0]).unwrap();
    assert_eq!(clip.length, 120);
    assert!((clip.speed - 0.5).abs() < 1e-9);
    assert!((clip.second_at(clip.end(), after.fps) - 3.0).abs() < 1e-9);
    // Faster than the fastest is refused rather than played short.
    assert_eq!(stretching(&timeline, ids[0], End::Finish, 1), []);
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
    assert_eq!(slow.clip(ids[0]).unwrap().end(), 119);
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
    assert_eq!(lifted.length(), 60);
    let (changes, copies) = lifted.pasted(&timeline, 200);
    let after = timeline.apply(&changes).unwrap();
    assert_eq!(copies.len(), 2);
    assert!(copies.iter().all(|c| !placed.contains(c)));
    assert_eq!(after.linked(copies[0]), copies.iter().copied().collect());
    assert!(copies.iter().all(|c| after.clip(*c).unwrap().start == 200));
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
    let long = stretching(&timeline, id, End::Finish, 130);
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
struct Dice(u64);

impl Dice {
    fn roll(&mut self, below: i64) -> i64 {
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
            let kind = dice.roll(26);
            let changes = match kind {
                0 | 1 => {
                    let media = video(dice.roll(90) as f64 / 10.0, dice.roll(2) == 0);
                    placing(&timeline, &[media], at, dice.roll(3) as usize).0
                }
                2 | 3 => moving(&timeline, &chosen, id, at - 300, dice.roll(5) as i32 - 2),
                4 | 5 => trimming(&timeline, id, end, at, ten),
                6 => stretching(&timeline, id, end, at),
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
                    let words = Source::Text(Words::new("Hello"));
                    let level = dice.roll(4) as usize;
                    placing(&timeline, &[(words, Shape::default())], at, level).0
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
            timeline = match timeline.apply(&changes) {
                Ok(after) => after,
                Err(fault) => {
                    panic!("seed {seed} step {step} kind {kind}: {fault:?}\n{changes:#?}")
                }
            };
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
                assert!(
                    low > -1e-6 && high < 10.0 + 1e-6,
                    "seed {seed} step {step} kind {kind}: plays {low} to {high}"
                );
            }
            let whole = timeline.apply(&[Change::Fps(Fps::ALL[dice.roll(8) as usize])]);
            assert!(whole.is_ok(), "seed {seed} step {step}: another rate");
        }
    }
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
