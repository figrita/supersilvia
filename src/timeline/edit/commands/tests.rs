// SPDX-License-Identifier: AGPL-3.0-or-later

use super::super::tests::{places, set, ten, with};
use super::super::{cutting, linking};
use super::*;
use crate::timeline::Knob;
use crate::timeline::curve::Curve;

const B: &str = "assets/b.mp4";

/// `clips` on the sound row, each its number and its first frame and length.
fn sounds(timeline: &Timeline, clips: &[(u32, Frames, Frames)]) -> Timeline {
    let row = timeline.outward(RowKind::Sound)[0].id;
    let clip = |(id, start, length): &(u32, Frames, Frames)| {
        let source = Source::Sound("assets/a.mp4".into());
        let mut clip = Clip::new(ClipId(*id), source, *start, *length);
        clip.from = 1.0;
        Change::Put { row, clip }
    };
    let changes: Vec<Change> = clips.iter().map(clip).collect();
    timeline.apply(&changes).unwrap()
}

/// `timeline` with these pairs of clips linked.
fn linked(timeline: Timeline, pairs: &[[u32; 2]]) -> Timeline {
    pairs.iter().fold(timeline, |timeline, pair| {
        timeline.apply(&linking(&timeline, &set(pair))).unwrap()
    })
}

fn heard(timeline: &Timeline) -> Vec<(Frames, Frames)> {
    let row = timeline.outward(RowKind::Sound)[0];
    row.clips.iter().map(|c| (c.start, c.end())).collect()
}

fn first(timeline: &Timeline) -> RowId {
    timeline.outward(RowKind::Picture)[0].id
}

#[test]
fn a_gap_closes_and_what_is_linked_goes_along() {
    // A at 0, a gap of 40, B and C after it. B has its own sound, and there is music under all.
    let (timeline, ids) = with(&[(0, 60), (100, 50), (160, 40)]);
    let timeline = sounds(&timeline, &[(50, 100, 50), (51, 300, 100)]);
    let timeline = linked(timeline, &[[ids[1].0, 50]]);
    let row = first(&timeline);
    let closed = timeline.apply(&closing(&timeline, row, 70)).unwrap();
    // The gap between B and C is no part of it.
    assert_eq!(places(&closed), [[(0, 60), (60, 110), (120, 160)]]);
    assert_eq!(heard(&closed), [(60, 110), (300, 400)]);
    // On a clip, and after the last, there is none.
    assert!(closing(&timeline, row, 59).is_empty());
    assert!(closing(&timeline, row, 100).is_empty());
    assert!(closing(&timeline, row, 200).is_empty());
    assert!(closing(&closed, row, 60).is_empty());
}

#[test]
fn the_gap_before_the_first_clip_closes_to_the_start() {
    let (timeline, _) = with(&[(30, 60), (100, 50)]);
    let closed = timeline.apply(&closing(&timeline, first(&timeline), 0));
    assert_eq!(places(&closed.unwrap()), [[(0, 60), (70, 120)]]);
}

#[test]
fn a_gap_closes_as_far_as_the_other_rows_have_room() {
    // B's sound starts at 100, and one that stays ends at 85: 15 of the 40 frames.
    let (timeline, ids) = with(&[(0, 60), (100, 50)]);
    let blocked = |end: Frames| {
        let timeline = sounds(&timeline, &[(50, 20, end - 20), (51, 100, 50)]);
        linked(timeline, &[[ids[1].0, 51]])
    };
    let row = first(&timeline);
    let timeline = blocked(85);
    let closed = timeline.apply(&closing(&timeline, row, 80)).unwrap();
    assert_eq!(places(&closed), [[(0, 60), (85, 135)]]);
    assert_eq!(heard(&closed), [(20, 85), (85, 135)]);
    // None at all, whether the two meet or cross already.
    assert!(closing(&blocked(100), row, 80).is_empty());
    assert!(closing(&blocked(110), row, 80).is_empty());
}

#[test]
fn a_gap_with_a_link_across_it_cannot_close() {
    let (timeline, ids) = with(&[(20, 40), (100, 50)]);
    let timeline = linked(timeline, &[[ids[0].0, ids[1].0]]);
    assert!(closing(&timeline, first(&timeline), 80).is_empty());
}

#[test]
fn a_clip_is_taken_out_with_the_gap_it_would_leave() {
    // Three shots with their sounds, meeting, and music that is nobody's.
    let (timeline, ids) = with(&[(0, 60), (60, 50), (110, 40)]);
    let timeline = sounds(&timeline, &[(50, 0, 60), (51, 60, 50), (52, 110, 40)]);
    let pairs = [[ids[0].0, 50], [ids[1].0, 51], [ids[2].0, 52]];
    let timeline = linked(timeline, &pairs);
    let out = |ids: &[ClipId]| {
        let ids = ids.iter().copied().collect();
        timeline.apply(&extracting(&timeline, &ids)).unwrap()
    };
    let middle = out(&ids[1..2]);
    assert_eq!(places(&middle), [[(0, 60), (60, 100)]]);
    assert_eq!(heard(&middle), [(0, 60), (60, 100)]);
    // Two gaps at once, the first of them at the start.
    let ends = out(&[ids[0], ids[1]]);
    assert_eq!(places(&ends), [[(0, 40)]]);
    assert_eq!(heard(&ends), [(0, 40)]);
    let last = out(&ids[2..]);
    assert_eq!(places(&last), [[(0, 60), (60, 110)]]);
    // Every one that is not where it was is named, and the ones gone.
    let changes = extracting(&timeline, &BTreeSet::from([ids[1]]));
    assert_eq!(named(&changes), set(&[ids[1].0, 51, ids[2].0, 52]));
}

#[test]
fn a_clip_taken_out_of_two_transitions_leaves_the_others_meeting() {
    let (timeline, ids) = with(&[(0, 70), (60, 60), (110, 40)]);
    let out = extracting(&timeline, &BTreeSet::from([ids[1]]));
    assert_eq!(
        places(&timeline.apply(&out).unwrap()),
        [[(0, 70), (70, 110)]]
    );
}

#[test]
fn an_end_goes_to_the_playhead_and_what_plays_stays_where_it_was() {
    let (timeline, ids) = with(&[(0, 60), (60, 60)]);
    let timeline = sounds(&timeline, &[(50, 60, 60), (51, 30, 20)]);
    let timeline = linked(timeline, &[[ids[1].0, 50]]);
    let trim = |ids: &BTreeSet<ClipId>, end, at| {
        let then = timeline.apply(&trimming_to(&timeline, ids, end, at));
        then.unwrap()
    };
    // Whatever is there, on every row, and the sound with its picture.
    let start = trim(&set(&[]), End::Start, 90);
    assert_eq!(places(&start), [[(0, 60), (90, 120)]]);
    assert_eq!(heard(&start), [(30, 50), (90, 120)]);
    // A second into the file, and 30 frames of it.
    assert!((start.clip(ids[1]).unwrap().from - 2.0).abs() < 1e-9);
    let end = trim(&set(&[]), End::Finish, 40);
    assert_eq!(places(&end), [[(0, 40), (60, 120)]]);
    assert_eq!(heard(&end), [(30, 40), (60, 120)]);
    // Only the ones chosen, where one of them is there.
    let one = trim(&set(&[51]), End::Finish, 40);
    assert_eq!(places(&one), places(&timeline));
    assert_eq!(heard(&one), [(30, 40), (60, 120)]);
    // Not at an edge.
    assert!(trimming_to(&timeline, &set(&[]), End::Start, 60).is_empty());
}

#[test]
fn in_a_transition_the_start_is_of_what_comes_and_the_end_of_what_goes() {
    let (timeline, ids) = with(&[(0, 80), (60, 60)]);
    let trim = |end, of: &BTreeSet<ClipId>| {
        let then = timeline.apply(&trimming_to(&timeline, of, end, 70));
        places(&then.unwrap())
    };
    assert_eq!(trim(End::Start, &set(&[])), [[(0, 80), (70, 120)]]);
    assert_eq!(trim(End::Finish, &set(&[])), [[(0, 70), (60, 120)]]);
    // The one that is going cannot start with the other.
    let first = BTreeSet::from([ids[0]]);
    assert_eq!(trim(End::Start, &first), places(&timeline));
}

#[test]
fn a_nudge_stops_at_a_neighbor() {
    let (timeline, ids) = with(&[(0, 60), (64, 40), (110, 40)]);
    let nudge = |timeline: &Timeline, by| {
        let changes = nudging(timeline, &BTreeSet::from([ids[1]]), by);
        timeline.apply(&changes).unwrap()
    };
    assert_eq!(places(&nudge(&timeline, -1))[0][1], (63, 103));
    let back = nudge(&timeline, -10);
    assert_eq!(places(&back)[0][1], (60, 100));
    assert_eq!(nudge(&back, -10), back);
    // Never past one either.
    assert_eq!(places(&nudge(&timeline, 200))[0][1], (70, 110));
}

#[test]
fn a_nudge_of_a_clip_in_a_transition_makes_it_longer_or_shorter() {
    let (timeline, ids) = with(&[(0, 60), (50, 40)]);
    let nudge = |by| {
        let changes = nudging(&timeline, &BTreeSet::from([ids[1]]), by);
        places(&timeline.apply(&changes).unwrap())[0][1]
    };
    assert_eq!(nudge(-10), (40, 80));
    assert_eq!(nudge(10), (60, 100));
    // It ends a frame after the other at the least.
    assert_eq!(nudge(-200), (21, 61));
}

/// Off goes for a clip and its sound, in its file too, and a film of it is without them. Some of
/// several off are all off, and then all of them on.
#[test]
fn a_clip_that_is_off_keeps_its_place_and_is_in_no_film() {
    let (timeline, ids) = with(&[(0, 60), (60, 60)]);
    let timeline = sounds(&timeline, &[(50, 0, 60)]);
    let timeline = linked(timeline, &[[ids[0].0, 50]]);
    let turned = |timeline: &Timeline, some: &[ClipId]| {
        let some = some.iter().copied().collect();
        timeline.apply(&turning_off(timeline, &some)).unwrap()
    };
    let one = turned(&timeline, &ids[..1]);
    assert_eq!(places(&one), places(&timeline));
    let left: Vec<ClipId> = one.filmed().iter().map(|c| c.id).collect();
    assert_eq!(left, ids[1..], "without the first and its sound");
    let kept = serde_json::to_string(&one).unwrap();
    assert_eq!(serde_json::from_str::<Timeline>(&kept).unwrap(), one);
    assert_eq!(turned(&one, &ids[..1]), timeline);
    let all = turned(&one, &ids);
    assert!(all.filmed().is_empty());
    assert_eq!(turned(&all, &ids), timeline);
    // A song ends with the last picture that is on.
    let (timeline, ids) = with(&[(0, 60), (60, 60)]);
    let long = turned(&sounds(&timeline, &[(50, 20, 90)]), &ids[1..]);
    let then = long.apply(&ending(&long, &set(&[50]))).unwrap();
    assert_eq!(heard(&then), [(20, 60)]);
}

#[test]
fn a_cut_rolls_as_far_as_both_files_go() {
    // Ten seconds a file, each from its second second: A plays 1 to 3, B from 1.
    let (timeline, ids) = with(&[(0, 60), (60, 60)]);
    let roll = |timeline: &Timeline, by| {
        let changes = rolling(timeline, (ids[0], ids[1]), by, ten);
        timeline.apply(&changes).unwrap()
    };
    let on = roll(&timeline, 20);
    assert_eq!(places(&on), [[(0, 80), (80, 120)]]);
    // What B shows is where it was.
    let b = |t: &Timeline, at| t.clip(ids[1]).unwrap().second_at(at, t.fps);
    assert!((b(&on, 100) - b(&timeline, 100)).abs() < 1e-9);
    // Back: B has a second before where it begins.
    assert_eq!(places(&roll(&timeline, -50)), [[(0, 30), (30, 120)]]);
    // On: a frame of B is left.
    assert_eq!(places(&roll(&timeline, 100)), [[(0, 119), (119, 120)]]);
}

#[test]
fn a_transition_rolls_whole_and_so_does_the_sound_under_it() {
    let (timeline, ids) = with(&[(0, 80), (60, 60)]);
    let timeline = sounds(&timeline, &[(50, 0, 70), (51, 70, 50)]);
    let timeline = linked(timeline, &[[ids[0].0, 50], [ids[1].0, 51]]);
    let roll = |by| {
        let changes = rolling(&timeline, (ids[0], ids[1]), by, ten);
        timeline.apply(&changes).unwrap()
    };
    let on = roll(10);
    assert_eq!(places(&on), [[(0, 90), (70, 120)]]);
    assert_eq!(heard(&on), [(0, 80), (80, 120)]);
    // The one going ends before the one coming does.
    assert_eq!(places(&roll(100)), [[(0, 119), (99, 120)]]);

    let changes = rolling_alone(&timeline, (ids[0], ids[1]), 10, ten);
    let on = timeline.apply(&changes).unwrap();
    assert_eq!(places(&on), [[(0, 90), (70, 120)]]);
    assert_eq!(heard(&on), heard(&timeline), "and the sounds stay");
}

#[test]
fn a_frame_is_frozen_between_the_halves() {
    let (timeline, ids) = with(&[(0, 60), (70, 50)]);
    let timeline = sounds(&timeline, &[(50, 0, 60), (51, 65, 40), (52, 300, 40)]);
    let timeline = linked(timeline, &[[ids[0].0, 50]]);
    let (changes, still) = freezing(&timeline, ids[0], 20).unwrap();
    let then = timeline.apply(&changes).unwrap();
    // Two seconds at thirty, and what was after on the row later by as much.
    let row = [(0, 20), (20, 80), (80, 120), (130, 180)];
    assert_eq!(places(&then), [row]);
    // The other half of the sound goes with its picture, and what that would run into too. What
    // is far enough on stays.
    assert_eq!(heard(&then), [(0, 20), (80, 120), (125, 165), (300, 340)]);
    let still = then.clip(still).unwrap();
    assert_eq!((still.speed, still.link), (0.0, None));
    assert!((still.from - (1.0 + 20.0 / 30.0)).abs() < 1e-9);
    // The second half goes on from the same frame.
    let row = then.outward(RowKind::Picture)[0];
    assert!((row.clips[2].from - still.from).abs() < 1e-9);
}

#[test]
fn a_frozen_frame_looks_as_it_did_and_is_not_made_of_what_does_not_play() {
    let (timeline, ids) = with(&[(0, 60)]);
    let moved = setting(&timeline, &set(&[ids[0].0]), |clip| {
        clip.key(Knob::Scale, 0);
        clip.turn(Knob::Scale, 40, 3.0);
        clip.set(Knob::Opacity, 0.5);
        clip.fade = (10, 10);
    });
    let timeline = timeline.apply(&moved).unwrap();
    let scale = timeline.clip(ids[0]).unwrap().knob(Knob::Scale, 20);
    let (changes, still) = freezing(&timeline, ids[0], 20).unwrap();
    let then = timeline.apply(&changes).unwrap();
    let still = then.clip(still).unwrap();
    assert_eq!(still.curves.get(&Knob::Scale), None::<&Curve>);
    assert!((still.knob(Knob::Scale, 50) - scale).abs() < 1e-6);
    assert_eq!((still.knob(Knob::Opacity, 50), still.fade), (0.5, (0, 0)));
    // On its first frame it goes before all of it.
    let (changes, _) = freezing(&timeline, ids[0], 0).unwrap();
    assert_eq!(
        places(&timeline.apply(&changes).unwrap()),
        [[(0, 60), (60, 120)]]
    );
    // Held already, or past the end of it.
    assert!(freezing(&then, still.id, 30).is_none());
    assert!(freezing(&timeline, ids[0], 60).is_none());
    // In a transition there are two frames.
    let (crossing, ids) = with(&[(0, 60), (40, 60)]);
    assert!(freezing(&crossing, ids[0], 50).is_none());
}

#[test]
fn another_file_plays_from_its_start_with_what_was_set() {
    let (timeline, ids) = with(&[(0, 60), (50, 60)]);
    let changes = setting(&timeline, &set(&[ids[0].0]), |clip| {
        clip.key(Knob::Scale, 10);
        clip.turn(Knob::Scale, 30, 2.0);
        (clip.fade, clip.speed) = ((8, 0), 2.0);
        clip.through = Some(crate::graph::NodeId(5));
    });
    let timeline = timeline.apply(&changes).unwrap();
    let was = timeline.clip(ids[0]).unwrap();
    let file = Source::Video(B.into());
    let put = |source: &Source, seconds| {
        let shape = Shape {
            seconds,
            ..Shape::default()
        };
        let changes = replacing(&timeline, ids[0], source, shape);
        let then = timeline.apply(&changes).unwrap();
        then.clip(ids[0]).unwrap().clone()
    };
    let now = put(&file, Some(10.0));
    let mut like = was.clone();
    (like.source, like.from, like.speed) = (file.clone(), 0.0, 1.0);
    assert_eq!(now, like);
    // A second and a half of it is 45 frames, which the transition is not in any more.
    assert_eq!(put(&file, Some(1.5)).length, 45);
    assert_eq!(
        put(&Source::Picture("assets/still.png".into()), None).length,
        60
    );
    // Of a part of it, the part.
    let shape = ten(&file).cut_to(Some((4.0, 5.0)));
    let then = timeline.apply(&replacing(&timeline, ids[0], &file, shape));
    let then = then.unwrap().clip(ids[0]).unwrap().clone();
    assert_eq!((then.from, then.length), (4.0, 30));
    // A sound is not for a picture row, nor a patch a file.
    for source in [
        Source::Sound(B.into()),
        Source::Output(crate::graph::NodeId(1)),
    ] {
        assert_eq!(&put(&source, Some(10.0)), was, "{source:?}");
    }
    // The second is under the first for ten frames, and one of five has no place there.
    let short = Shape {
        seconds: Some(5.0 / 30.0),
        ..Shape::default()
    };
    assert!(replacing(&timeline, ids[1], &file, short).is_empty());
}

#[test]
fn a_video_put_for_another_brings_its_own_sound() {
    let (timeline, ids) = with(&[(60, 60)]);
    // Its own sound begins ten frames before it, and one that is linked is another's.
    let timeline = sounds(&timeline, &[(50, 50, 40), (51, 100, 30)]);
    let other = setting(&timeline, &set(&[51]), |clip| {
        clip.source = Source::Sound("assets/voice.wav".into());
    });
    let timeline = timeline.apply(&other).unwrap();
    let timeline = timeline.apply(&linking(&timeline, &set(&[ids[0].0, 50, 51])));
    let timeline = timeline.unwrap();
    let put = |sound| {
        let shape = Shape {
            seconds: Some(1.0),
            sound,
            ..Shape::default()
        };
        let file = Source::Video(B.into());
        let changes = replacing(&timeline, ids[0], &file, shape);
        timeline.apply(&changes).unwrap()
    };
    let then = put(true);
    let sound = then.clip(ClipId(50)).unwrap();
    assert_eq!(sound.source, Source::Sound(B.into()));
    assert_eq!((sound.start, sound.end(), sound.from), (60, 90, 0.0));
    assert_eq!(then.clip(ClipId(51)), timeline.clip(ClipId(51)));
    // A silent one leaves the sound there was.
    let then = put(false);
    assert_eq!(then.clip(ClipId(50)), timeline.clip(ClipId(50)));
}

#[test]
fn everything_from_a_place_on_is_what_starts_there_or_after() {
    let (timeline, ids) = with(&[(0, 60), (60, 60), (130, 60)]);
    let timeline = sounds(&timeline, &[(50, 55, 60), (51, 116, 10), (52, 10, 10)]);
    let timeline = linked(timeline, &[[ids[1].0, 50]]);
    let on = |at| from_on(&timeline, at);
    assert_eq!(on(60), set(&[ids[1].0, 50, 51, ids[2].0]));
    assert_eq!(on(61), set(&[51, ids[2].0]));
    assert_eq!(on(500), set(&[]));
}

#[test]
fn a_cut_and_the_gap_it_makes_come_to_the_same_as_a_trim() {
    let (timeline, ids) = with(&[(0, 60), (60, 60)]);
    let trimmed = trimming_to(&timeline, &set(&[]), End::Finish, 40);
    let trimmed = timeline.apply(&trimmed).unwrap();
    let halves = timeline
        .apply(&cutting(&timeline, &BTreeSet::from([ids[0]]), 40))
        .unwrap();
    let right = halves.rows.iter().flat_map(|row: &Row| &row.clips);
    let right = right.filter(|c| c.start == 40).map(|c| c.id).collect();
    let taken = halves.apply(&removing(&halves, &right)).unwrap();
    assert_eq!(places(&taken), places(&trimmed));
    let closed = halves.apply(&extracting(&halves, &right)).unwrap();
    let row = first(&trimmed);
    let same = trimmed.apply(&closing(&trimmed, row, 50)).unwrap();
    assert_eq!(places(&closed), places(&same));
}

#[test]
fn one_row_alone_and_the_others_back() {
    let (mut timeline, _) = with(&[(0, 10)]);
    for id in [40, 41] {
        let row = Row::new(RowId(id), RowKind::Picture);
        timeline = timeline.apply(&[Change::AddRow { row, at: 0 }]).unwrap();
    }
    let ids: Vec<RowId> = timeline.rows.iter().map(|r| r.id).collect();
    let off = |timeline: &Timeline| -> Vec<RowId> {
        let rows = timeline.rows.iter().filter(|r| r.off);
        rows.map(|r| r.id).collect()
    };
    let solo = |timeline: &Timeline, id, was: &BTreeMap<RowId, bool>| {
        let changes = soloing(timeline, id, was);
        timeline.apply(&changes).unwrap()
    };
    let was = BTreeMap::from([(ids[0], true), (ids[1], false), (ids[2], false)]);
    let one = solo(&timeline, ids[2], &was);
    assert_eq!(off(&one), ids[..2], "no sound among them");
    assert_eq!(alone(&one, ids[0]), Some(ids[2]));
    assert_eq!(off(&solo(&one, ids[2], &was)), ids[..1]);
    assert_eq!(off(&solo(&one, ids[2], &BTreeMap::new())), []);
    assert_eq!(off(&solo(&one, ids[0], &was)), ids[1..3]);
    assert!(soloing(&timeline, RowId(999), &was).is_empty());
    // The only one of its kind is alone already.
    let sound = timeline.outward(RowKind::Sound)[0].id;
    assert!(soloing(&timeline, sound, &BTreeMap::new()).is_empty());
}

/// Two pictures that end at 100, and music: what is left of it, and how long it fades, by where it
/// was and what fades it had.
#[test]
fn a_sound_ends_with_the_pictures() {
    let (timeline, ids) = with(&[(0, 60), (60, 40)]);
    for (was, fades, now) in [
        // Trimmed, with a second of thirty frames to fade in.
        ((0, 400), (0, 0), Some(((0, 100), (0, 30)))),
        ((0, 400), (12, 90), Some(((0, 100), (12, 30)))),
        ((0, 101), (0, 0), Some(((0, 100), (0, 30)))),
        // What is left is shorter than that, and all of it fades.
        ((80, 200), (15, 0), Some(((80, 100), (0, 20)))),
        // It ends with them or before, or begins after them.
        ((0, 100), (0, 0), None),
        ((20, 30), (0, 0), None),
        ((100, 50), (0, 0), None),
        ((300, 50), (0, 0), None),
    ] {
        let mut timeline = sounds(&timeline, &[(50, was.0, was.1)]);
        let changes = super::super::setting(&timeline, &set(&[50]), |clip| clip.fade = fades);
        timeline = timeline.apply(&changes).unwrap();
        let changes = ending(&timeline, &set(&[50, ids[0].0]));
        assert_eq!(changes.is_empty(), now.is_none(), "{was:?}");
        let Some((place, fades)) = now else { continue };
        let timeline = timeline.apply(&changes).unwrap();
        assert_eq!(heard(&timeline), [place], "{was:?}");
        assert_eq!(timeline.clip(ClipId(50)).unwrap().fade, fades, "{was:?}");
        assert_eq!(places(&timeline), [[(0, 60), (60, 100)]]);
    }
    // Only what is asked for, and only by pictures that are shown.
    let mut timeline = sounds(&timeline, &[(50, 0, 400)]);
    assert!(ending(&timeline, &set(&[ids[1].0])).is_empty());
    timeline.rows[0].off = true;
    assert!(ending(&timeline, &set(&[50])).is_empty());
}
