// SPDX-License-Identifier: AGPL-3.0-or-later

use super::super::tests::{Dice, keyed, places_of, set, ten};
use super::*;
use crate::timeline::edit;
use crate::timeline::words::{Style, Words};
use crate::timeline::{Fps, Mark};
use RowKind::{Picture, Sound};

type Places = Vec<(Frames, Frames)>;

const A: &str = "assets/a.mp4";

/// Shots of these lengths, one after another, each a second into its file and with its own sound,
/// linked. The pictures have the odd numbers from 1 on and their sounds the even ones.
fn shots(lengths: &[Frames]) -> Timeline {
    let timeline = Timeline::default();
    let rows = [RowKind::Picture, RowKind::Sound].map(|kind| timeline.outward(kind)[0].id);
    let (mut at, mut changes) = (0, Vec::new());
    for (i, length) in (0..).zip(lengths) {
        let sources = [Source::Video(A.into()), Source::Sound(A.into())];
        for ((n, source), row) in (1..).zip(sources).zip(rows) {
            let mut clip = Clip::new(ClipId(1000 + i * 2 + n), source, at, *length);
            (clip.from, clip.link) = (1.0, Some(5000 + i));
            changes.push(Change::Put { row, clip });
        }
        at += length;
    }
    timeline.apply(&changes).unwrap()
}

/// Where clips of these lengths are, one after another from the start.
fn back_to_back(lengths: &[Frames]) -> Places {
    let mut end = 0;
    let place = |long: &Frames| {
        let start = end;
        end += long;
        (start, end)
    };
    lengths.iter().map(place).collect()
}

/// The picture of the shot of this number, from 0.
fn shot(n: u32) -> ClipId {
    ClipId(1001 + n * 2)
}

/// `timeline` with a row of `source`s at these places, out past the others of its kind.
fn row_of(
    timeline: &Timeline,
    source: &Source,
    look: Option<Style>,
    at: &[(i64, i64)],
) -> Timeline {
    let id = RowId(timeline.next());
    let mut row = Row::new(id, source.kind());
    row.captions = look;
    let clips = (id.0 + 1..).zip(at);
    let clips = clips.map(|(n, (from, to))| Clip::new(ClipId(n), source.clone(), *from, to - from));
    row.clips = clips.collect();
    let at = if row.kind == RowKind::Picture {
        0
    } else {
        usize::MAX
    };
    timeline.apply(&[Change::AddRow { row, at }]).unwrap()
}

fn captioned(timeline: &Timeline, at: &[(i64, i64)]) -> Timeline {
    let words = Source::Text(Words::new("Hello"));
    row_of(timeline, &words, Some(Style::captions()), at)
}

fn marked(timeline: &Timeline, at: &[Frames]) -> Timeline {
    let marks = at.iter().map(|at| Mark {
        at: *at,
        name: String::new(),
    });
    timeline.apply(&[Change::Marks(marks.collect())]).unwrap()
}

/// Where everything is on the row this far out.
fn on(timeline: &Timeline, kind: RowKind, level: usize) -> Places {
    places_of(timeline, kind).swap_remove(level)
}

fn marks(timeline: &Timeline) -> Vec<Frames> {
    timeline.marks.iter().map(|m| m.at).collect()
}

/// The sound of the shot of this number.
fn sound(n: u32) -> ClipId {
    ClipId(shot(n).0 + 1)
}

/// `timeline` with a clip of its own as `set` leaves it.
fn but(timeline: &Timeline, id: ClipId, set: impl Fn(&mut Clip)) -> Timeline {
    let changes = edit::setting(timeline, &BTreeSet::from([id]), set);
    timeline.apply(&changes).unwrap()
}

/// Three shots of 100 frames, each crossing with the next for 20 of them, and their sounds too.
fn crossing() -> Timeline {
    let timeline = shots(&[100, 100, 100]);
    let all = timeline.clips().map(|c| c.id).collect();
    let nearer = edit::setting(&timeline, &all, |clip| clip.start -= clip.start / 5);
    after(&timeline, &nearer)
}

/// Two seconds of a video with its sound.
fn video() -> (Source, Shape) {
    let shape = Shape {
        seconds: Some(2.0),
        sound: true,
        ..Shape::default()
    };
    (Source::Video("assets/new.mp4".into()), shape)
}

fn after(timeline: &Timeline, changes: &[Change]) -> Timeline {
    timeline.apply(changes).unwrap()
}

const LINES: [(Frames, Frames); 4] = [(20, 80), (110, 150), (190, 210), (250, 290)];

/// Three shots with [`LINES`] over them and three marks.
fn said() -> Timeline {
    let timeline = captioned(&shots(&[100, 100, 100]), &LINES);
    marked(&timeline, &[100, 150, 250])
}

#[test]
fn a_stretch_of_time_is_taken_out_and_some_is_put_in() {
    let frames = [0, 99, 100, 101, 129, 130, 131, 500];
    let out = frames.map(|at| taken_out(at, (100, 130)));
    assert_eq!(out, [0, 99, 100, 100, 100, 100, 101, 470]);
    let more = frames.map(|at| put_in(at, 100, 30));
    assert_eq!(more, [0, 99, 130, 131, 159, 160, 161, 530]);
    // None of it changes nothing.
    assert_eq!(frames.map(|at| taken_out(at, (100, 100))), frames);
    assert_eq!(frames.map(|at| put_in(at, 100, 0)), frames);
}

/// Where the keys that are left were, and where each is.
fn went(along: &Along) -> Vec<(Frames, Frames)> {
    let keys = along.keys[0].1.keys().iter();
    keys.map(|key| (key.value as Frames, key.at)).collect()
}

#[test]
fn keys_in_time_that_is_taken_out_go_and_those_after_it_come_up() {
    let timeline = shots(&[100, 100, 100]);
    let without = |shots: &[ClipId], at: &[Frames]| {
        let (gone, mut along) = (shots.iter().copied().collect(), keyed(at));
        assert!(!removing(&timeline, &gone, Some(&mut along)).is_empty());
        went(&along)
    };
    let at = [0, 99, 100, 150, 199, 200, 250];
    let left = [(0, 0), (99, 99), (200, 100), (250, 150)];
    assert_eq!(without(&[shot(1)], &at), left);
    let left = [(150, 50), (199, 99), (350, 150)];
    let two = [50, 150, 199, 250, 350];
    assert_eq!(without(&[shot(0), shot(2)], &two), left);
    // The number is what it came to where all of its keys were there.
    assert_eq!(without(&[shot(1)], &[120, 150]), [(150, 100)]);

    let trimmed = |end, to| {
        let mut along = keyed(&at);
        trimming(&timeline, shot(1), end, to, Some(&mut along), ten);
        went(&along)
    };
    let by_end = [(0, 0), (99, 99), (100, 100), (150, 150), (200, 160)];
    assert_eq!(
        trimmed(End::Finish, 160),
        [&by_end[..], &[(250, 210)]].concat()
    );
    let by_start = [(0, 0), (99, 99), (150, 110), (199, 159), (200, 160)];
    assert_eq!(
        trimmed(End::Start, 140),
        [&by_start[..], &[(250, 210)]].concat()
    );
}

#[test]
fn keys_after_time_that_is_put_in_make_way_for_it() {
    let timeline = shots(&[100, 100, 100]);
    let after = |edit: &dyn Fn(Option<&mut Along>)| {
        let mut along = keyed(&[0, 99, 100, 150, 250]);
        edit(Some(&mut along));
        went(&along)
    };
    // Two seconds at the cut nearest to where it is let go of.
    let placed = after(&|along| {
        placing(&timeline, &[video()], (110, 0), along);
    });
    let sixty = [(0, 0), (99, 99), (100, 160), (150, 210), (250, 310)];
    assert_eq!(placed, sixty);
    let trimmed = after(&|along| {
        trimming(&timeline, shot(1), End::Finish, 230, along, ten);
    });
    let thirty = [(0, 0), (99, 99), (100, 100), (150, 150), (250, 280)];
    assert_eq!(trimmed, thirty);
    // What makes no room moves none of them.
    let past = after(&|along| {
        placing(&timeline, &[video()], (400, 0), along);
    });
    assert_eq!(past, went(&keyed(&[0, 99, 100, 150, 250])));
}

#[test]
fn what_is_after_a_trimmed_end_comes_up_or_makes_way() {
    // Which end of the second shot and where to, how long the film's are then, where the captions
    // are and where the marks.
    type Case = (End, Frames, [i64; 3], [(i64, i64); 4], [i64; 3]);
    let cases: [Case; 4] = [
        // What began over what is cut begins at the cut.
        (
            End::Finish,
            160,
            [100, 60, 100],
            [(20, 80), (110, 150), (160, 180), (210, 250)],
            [100, 150, 210],
        ),
        (
            End::Finish,
            230,
            [100, 130, 100],
            [(20, 80), (110, 150), (190, 210), (280, 320)],
            [100, 150, 280],
        ),
        // It begins where it did, and the rest of it comes up.
        (
            End::Start,
            140,
            [100, 60, 100],
            [(20, 80), (100, 140), (150, 170), (210, 250)],
            [100, 110, 210],
        ),
        (
            End::Start,
            80,
            [100, 120, 100],
            [(20, 80), (130, 170), (210, 230), (270, 310)],
            [120, 170, 270],
        ),
    ];
    let timeline = said();
    for (end, to, film, words, marked) in cases {
        let then = after(
            &timeline,
            &trimming(
                &timeline,
                shot(1),
                end,
                to,
                Some(&mut Along::default()),
                ten,
            ),
        );
        let film = back_to_back(&film);
        assert_eq!(on(&then, Picture, 0), film, "{end:?} {to}");
        assert_eq!(on(&then, Sound, 0), film, "{end:?} {to}");
        assert_eq!(on(&then, Picture, 1), words, "{end:?} {to}");
        assert_eq!(marks(&then), marked, "{end:?} {to}");
        // Of 30 frames a second, the first of which was a second into the file.
        let from = then.clip(shot(1)).unwrap().from;
        let cut = if end == End::Start { to - 100 } else { 0 };
        assert!((from - 1.0 - cut as f64 / 30.0).abs() < 1e-9, "{from}");
        // By its sound it is the same edit.
        let by_sound = after(
            &timeline,
            &trimming(
                &timeline,
                sound(1),
                end,
                to,
                Some(&mut Along::default()),
                ten,
            ),
        );
        assert_eq!(by_sound, then, "{end:?} {to}");
    }
}

#[test]
fn a_trim_goes_as_far_as_there_is_something_to_play() {
    let timeline = shots(&[100, 100, 100]);
    let to = |end, to| {
        let then = after(
            &timeline,
            &trimming(
                &timeline,
                shot(1),
                end,
                to,
                Some(&mut Along::default()),
                ten,
            ),
        );
        on(&then, Picture, 0)[1]
    };
    // A second before it in its file, and ten seconds in all.
    assert_eq!(to(End::Start, -500), (100, 230));
    assert_eq!(to(End::Finish, 9000), (100, 370));
    // A frame of it is left, either way.
    assert_eq!(to(End::Start, 9000), (100, 101));
    assert_eq!(to(End::Finish, 0), (100, 101));
}

#[test]
fn a_cross_fade_is_as_long_after_a_trim_beside_it() {
    let timeline = crossing();
    assert_eq!(on(&timeline, Picture, 0), [(0, 100), (80, 180), (160, 260)]);
    let to = |end, to| {
        let then = after(
            &timeline,
            &trimming(
                &timeline,
                shot(1),
                end,
                to,
                Some(&mut Along::default()),
                ten,
            ),
        );
        assert_eq!(on(&then, Sound, 0), on(&then, Picture, 0));
        on(&then, Picture, 0)
    };
    assert_eq!(to(End::Finish, 150), [(0, 100), (80, 150), (130, 230)]);
    assert_eq!(to(End::Finish, 200), [(0, 100), (80, 200), (180, 280)]);
    assert_eq!(to(End::Start, 110), [(0, 100), (80, 150), (130, 230)]);
    assert_eq!(to(End::Start, 60), [(0, 100), (80, 200), (180, 280)]);
    // A shot of ten frames is over each of the others for nine at the most, and where the two that
    // it is between would cross then they meet.
    assert_eq!(to(End::Finish, 90), [(0, 100), (91, 101), (100, 200)]);
}

/// A sound that begins ahead of its picture goes as far as that does, whatever else is there.
#[test]
fn a_sound_stays_with_its_picture() {
    let mut timeline = shots(&[100, 100, 100]);
    timeline = but(&timeline, sound(0), |clip| clip.length = 80);
    timeline = but(&timeline, sound(1), |clip| {
        *clip = trimmed(clip.clone(), End::Start, -20, Fps::default());
    });
    assert_eq!(on(&timeline, Sound, 0), [(0, 80), (80, 200), (200, 300)]);
    let shorter = trimming(
        &timeline,
        shot(0),
        End::Finish,
        70,
        Some(&mut Along::default()),
        ten,
    );
    let then = after(&timeline, &shorter);
    assert_eq!(on(&then, Picture, 0), back_to_back(&[70, 100, 100]));
    assert_eq!(on(&then, Sound, 0), [(0, 50), (50, 170), (170, 270)]);
    // With no room for what is ahead of the picture it begins later in what it plays.
    let then = after(
        &timeline,
        &removing(
            &timeline,
            &BTreeSet::from([shot(0)]),
            Some(&mut Along::default()),
        ),
    );
    assert_eq!(on(&then, Picture, 0), back_to_back(&[100, 100]));
    assert_eq!(on(&then, Sound, 0), back_to_back(&[100, 100]));
    let froms = [shot(1), sound(1)].map(|id| then.clip(id).unwrap().from);
    assert_eq!(froms, [1.0, 1.0]);
}

/// A title over a shot that is deleted stays, and is at the cut. A song under it all is not touched.
#[test]
fn the_time_a_deleted_shot_was_on_goes_and_nothing_else_does() {
    let song = Source::Sound("assets/song.wav".into());
    let timeline = row_of(&said(), &song, None, &[(10, 280)]);
    let then = after(
        &timeline,
        &removing(
            &timeline,
            &BTreeSet::from([shot(1)]),
            Some(&mut Along::default()),
        ),
    );
    assert_eq!(on(&then, Picture, 0), back_to_back(&[100, 100]));
    assert_eq!(on(&then, Sound, 0), back_to_back(&[100, 100]));
    // Two were over it: one after the other from the cut on, as long as they were.
    let lines = [(20, 80), (100, 140), (140, 160), (160, 200)];
    assert_eq!(on(&then, Picture, 1), lines);
    assert_eq!(on(&then, Sound, 1), [(10, 280)]);
    assert_eq!(marks(&then), [100, 150]);

    // Two at once, and a title that was chosen with them.
    let line = under_at(&timeline, 1, 20);
    let some = BTreeSet::from([shot(0), shot(2), line]);
    let then = after(
        &timeline,
        &removing(&timeline, &some, Some(&mut Along::default())),
    );
    assert_eq!(on(&then, Picture, 0), [(0, 100)]);
    assert_eq!(on(&then, Picture, 1), [(10, 50), (90, 110), (110, 150)]);
    // What another crosses into it with is on without it, so that time stays.
    let timeline = crossing();
    for (gone, left) in [
        (set(&[shot(0).0]), vec![(0, 100), (80, 180)]),
        (set(&[shot(1).0]), vec![(0, 100), (100, 200)]),
        (set(&[shot(1).0, shot(2).0]), vec![(0, 100)]),
        (set(&[shot(0).0, shot(1).0]), vec![(0, 100)]),
    ] {
        let then = after(
            &timeline,
            &removing(&timeline, &gone, Some(&mut Along::default())),
        );
        assert_eq!(on(&then, Picture, 0), left, "{gone:?}");
        assert_eq!(on(&then, Sound, 0), left, "{gone:?}");
    }
}

/// `timeline` with somebody talking on it there, on a row out past the others, and that clip.
fn talking(timeline: &Timeline, at: (Frames, Frames)) -> (Timeline, ClipId) {
    let mut timeline = timeline.clone();
    for source in [Source::Video, Source::Sound] {
        let source = source("assets/talk.mp4".to_owned());
        timeline = row_of(&timeline, &source, None, &[at]);
    }
    let [picture, sound] = [Picture, Sound].map(|kind| {
        let row = timeline.outward(kind).pop().unwrap();
        row.clips[0].id
    });
    let linked = edit::linking(&timeline, &BTreeSet::from([picture, sound]));
    (after(&timeline, &linked), picture)
}

/// **Where somebody is talking on another row all the way across a shot, the time it was on stays**:
/// every line of what is said is where it was, and which clip that is for is told.
#[test]
fn a_shot_that_goes_under_somebody_talking_leaves_a_gap() {
    let gone = BTreeSet::from([shot(1)]);
    let without = |timeline: &Timeline, ids: &BTreeSet<ClipId>| {
        let mut along = keyed(&[50, 150, 250]);
        let then = after(timeline, &removing(timeline, ids, Some(&mut along)));
        (then, along)
    };
    // From before it to after it, and for just as long as it was.
    for at in [(50, 260), (100, 200)] {
        let (timeline, talk) = talking(&said(), at);
        let (then, along) = without(&timeline, &gone);
        assert_eq!(then, after(&timeline, &edit::removing(&timeline, &gone)));
        assert_eq!(on(&then, Picture, 0), [(0, 100), (200, 300)]);
        assert_eq!(on(&then, Picture, 1), LINES);
        assert_eq!(
            (marks(&then), on(&then, Picture, 2)),
            (marks(&timeline), vec![at])
        );
        let stays = Along {
            stays_for: Some(talk),
            ..keyed(&[50, 150, 250])
        };
        assert_eq!(along, stays);

        // Nor does that gap close after.
        let film = film(&then).unwrap().id;
        let mut along = keyed(&[50, 150, 250]);
        assert_eq!(closing(&then, film, 150, Some(&mut along)), []);
        assert_eq!(along, stays);

        // One on a locked row is no less out of step.
        let row = timeline.outward(Picture)[2].id;
        let locked = after(&timeline, &[Change::Lock(row, true)]);
        assert_eq!(without(&locked, &gone).1, stays);
    }
    // Not all the way across, or not somebody talking.
    let two = back_to_back(&[100, 100]);
    let others = [(101, 260), (50, 199)].map(|at| talking(&said(), at).0);
    let (talk, clip) = talking(&said(), (50, 260));
    let mute = after(&talk, &edit::unlinking(&talk, &BTreeSet::from([clip])));
    let logo = Source::Picture("assets/logo.png".into());
    let logo = row_of(&said(), &logo, None, &[(0, 300)]);
    for timeline in [others.to_vec(), vec![mute, logo]].concat() {
        let (then, along) = without(&timeline, &gone);
        assert_eq!(on(&then, Picture, 0), two);
        assert_eq!((along.stays_for, went(&along).len()), (None, 2));
    }
    // It goes with the shot where it is chosen as well.
    let (then, along) = without(&talk, &BTreeSet::from([shot(1), clip]));
    assert_eq!((on(&then, Picture, 0), along.stays_for), (two, None));

    // Each of several by itself, as they would one after another.
    let (then, along) = without(&talk, &BTreeSet::from([shot(0), shot(1)]));
    assert_eq!(on(&then, Picture, 0), [(100, 200)]);
    assert_eq!(
        (on(&then, Picture, 2), along.stays_for),
        (vec![(0, 210)], Some(clip))
    );
    // After the last there is no gap to tell of, and what is said there stays all the same.
    let (timeline, _) = talking(&said(), (190, 400));
    let (then, along) = without(&timeline, &BTreeSet::from([shot(2)]));
    assert_eq!(
        (on(&then, Picture, 1), along.stays_for),
        (LINES.to_vec(), None)
    );
    // There is one before the last where its start is trimmed.
    for (end, is_gap) in [(End::Start, true), (End::Finish, false)] {
        let mut along = Along::default();
        trimming(&timeline, shot(2), end, 250, Some(&mut along), ten);
        assert_eq!(along.stays_for.is_some(), is_gap);
    }
}

/// One edit, rippling or not.
type Way<'a> = &'a dyn Fn(&Timeline, Option<&mut Along>) -> Vec<Change>;

/// Everything else that takes time out there or puts it in is as it is with nothing going along: a
/// shot made shorter or longer, and one put in. With nobody talking each of them ripples.
#[test]
fn whatever_is_done_to_a_shot_under_somebody_talking_moves_nothing_else() {
    let timeline = said();
    let (under, talk) = talking(&timeline, (50, 260));
    let lifted = Lifted::of(&timeline, &BTreeSet::from([shot(2)]));
    let two = BTreeSet::from([shot(0), shot(1)]);
    let trims =
        |end, to| move |on: &_, along: Option<&mut _>| trimming(on, shot(1), end, to, along, ten);
    let paces = |to| {
        move |on: &_, along: Option<&mut _>| {
            resizing(on, shot(1), along, |on| edit::pacing(on, shot(1), to, ten))
        }
    };
    let ways: [(&str, Way<'_>); 12] = [
        ("a later start", &trims(End::Start, 140)),
        ("an earlier start", &trims(End::Start, 90)),
        ("an earlier end", &trims(End::Finish, 160)),
        ("a later end", &trims(End::Finish, 230)),
        ("faster", &paces(2.0)),
        ("slower", &paces(0.5)),
        ("a shorter file", &|on, along| {
            let (source, shape) = video();
            replacing(on, shot(1), (&source, shape), along)
        }),
        ("let go of", &|on, along| {
            placing(on, &[video()], (110, 0), along).0
        }),
        ("added", &|on, along| adding(on, &[video()], 110, along).0),
        ("pasted", &|on, along| pasting(on, &lifted, 110, along).0),
        ("doubled", &|on, along| duplicating(on, &two, along).0),
        ("frozen", &|on, along| {
            freezing(on, shot(1), 130, along).unwrap().0
        }),
    ];
    let keys = [50, 150, 250];
    for (name, way) in ways {
        let mut along = keyed(&keys);
        let rippled = way(&under, Some(&mut along));
        assert!(!rippled.is_empty(), "{name}");
        assert_eq!(rippled, way(&under, None), "{name}");
        let stays = Along {
            stays_for: Some(talk),
            ..keyed(&keys)
        };
        assert_eq!(along, stays, "{name}");
        let then = after(&under, &rippled);
        assert_eq!(marks(&then), marks(&under), "{name}");
        for line in &under.outward(Picture)[1].clips {
            assert_eq!(then.clip(line.id), Some(line), "{name}");
        }

        let mut along = keyed(&keys);
        let rippled = way(&timeline, Some(&mut along));
        assert_ne!(rippled, way(&timeline, None), "{name}");
        assert_eq!(along.stays_for, None, "{name}");
        assert_ne!(along, keyed(&keys), "{name}");
    }

    // Nothing goes along, so an end that is drawn out catches on what is after it.
    let ends = |on: &_| catches(on, shot(1), End::Finish, 0).contains(&300);
    assert_eq!([&timeline, &under].map(ends), [false, true]);
}

/// Time goes in where somebody begins or ends talking, since all of that goes along or none does,
/// and where there is room for a shot none has to.
#[test]
fn a_shot_put_in_beside_somebody_talking_goes_in() {
    for (talk, goes) in [((100, 260), (160, 320)), ((50, 100), (50, 100))] {
        let (timeline, _) = talking(&said(), talk);
        let mut along = keyed(&[50, 150, 250]);
        let (changes, ids) = placing(&timeline, &[video()], (100, 0), Some(&mut along));
        let then = after(&timeline, &changes);
        assert_eq!(on(&then, Picture, 0), back_to_back(&[100, 60, 100, 100]));
        assert_eq!(on(&then, Picture, 2), [goes]);
        assert_eq!(then.clip(ids[0]).unwrap().start, 100);
        assert_eq!(went(&along), [(50, 50), (150, 210), (250, 310)]);
        assert_eq!(along.stays_for, None);
    }

    let (timeline, _) = talking(&said(), (50, 260));
    let gap = after(&timeline, &edit::removing(&timeline, &set(&[shot(1).0])));
    let mut along = keyed(&[50, 150, 250]);
    let (changes, _) = placing(&gap, &[video()], (100, 0), Some(&mut along));
    let then = after(&gap, &changes);
    assert_eq!(on(&then, Picture, 0), [(0, 100), (100, 160), (200, 300)]);
    assert_eq!(along, keyed(&[50, 150, 250]));
}

/// The clip that is on `at` on the row this far out.
fn under_at(timeline: &Timeline, level: usize, at: Frames) -> ClipId {
    let row = timeline.outward(Picture)[level];
    row.clips.iter().find(|c| c.holds(at)).unwrap().id
}

#[test]
fn an_edit_off_the_film_moves_nothing_else() {
    let still = Source::Picture("assets/snow.png".into());
    let timeline = row_of(&said(), &still, None, &[(10, 60), (60, 90)]);
    let row = timeline.outward(Picture)[2].id;
    let mut along = keyed(&[0, 30, 100]);
    for id in [under_at(&timeline, 1, 120), under_at(&timeline, 2, 20)] {
        let one = BTreeSet::from([id]);
        assert_eq!(
            removing(&timeline, &one, Some(&mut along)),
            edit::removing(&timeline, &one)
        );
        let to = timeline.clip(id).unwrap().end() - 10;
        let trimmed = edit::trimming(&timeline, id, End::Finish, to, ten);
        let rippled = trimming(&timeline, id, End::Finish, to, Some(&mut along), ten);
        assert_eq!(rippled, trimmed);
        assert_eq!(under(&timeline, &one, End::Start, to), None);
    }
    let gap = edit::closing(&timeline, row, 5);
    assert!(!gap.is_empty());
    assert_eq!(closing(&timeline, row, 5, Some(&mut along)), gap);
    assert_eq!(along, keyed(&[0, 30, 100]));
    // Nor does one of a sound that is no shot's.
    let song = Source::Sound("assets/song.wav".into());
    let timeline = row_of(&timeline, &song, None, &[(10, 280)]);
    let song = BTreeSet::from([timeline.outward(Sound)[1].clips[0].id]);
    assert_eq!(
        removing(&timeline, &song, Some(&mut Along::default())),
        edit::removing(&timeline, &song)
    );
}

/// Given no [`Along`] an edit of the film leaves what is after it.
#[test]
fn an_edit_that_ripples_nothing_takes_nothing_along() {
    let gone = edit::removing(&said(), &BTreeSet::from([shot(1)]));
    let timeline = &after(&said(), &gone);
    let film = timeline.outward(Picture)[0].id;
    let (id, some) = (shot(0), BTreeSet::from([shot(0)]));
    let ((source, shape), lifted) = (&video(), Lifted::of(timeline, &some));
    let media = [(source.clone(), *shape)];
    for end in [End::Start, End::Finish] {
        let plain = edit::trimming(timeline, id, end, 50, ten);
        assert_eq!(trimming(timeline, id, end, 50, None, ten), plain);
    }
    let plain = edit::replacing(timeline, id, source, *shape);
    assert_eq!(replacing(timeline, id, (source, *shape), None), plain);
    let plain = edit::removing(timeline, &some);
    assert_eq!(removing(timeline, &some, None), plain);
    let plain = edit::closing(timeline, film, 150);
    assert_eq!(closing(timeline, film, 150, None), plain);
    let plain = edit::placing(timeline, &media, 50, 0);
    assert_eq!(placing(timeline, &media, (50, 0), None), plain);
    let plain = edit::placing(timeline, &media, 100, 0);
    assert_eq!(adding(timeline, &media, 50, None), plain);
    assert_eq!(
        pasting(timeline, &lifted, 50, None),
        lifted.pasted(timeline, 50)
    );
    let plain = lifted.pasted(timeline, 100);
    assert_eq!(duplicating(timeline, &some, None), plain);
    let plain = edit::freezing(timeline, id, 50);
    assert_eq!(freezing(timeline, id, 50, None), plain);
}

#[test]
fn a_gap_in_the_film_closes_and_its_marks_with_it() {
    let timeline = said();
    let gone = BTreeSet::from([shot(1)]);
    let timeline = after(&timeline, &edit::removing(&timeline, &gone));
    let film = film(&timeline).unwrap().id;
    let then = after(
        &timeline,
        &closing(&timeline, film, 130, Some(&mut Along::default())),
    );
    assert_eq!(on(&then, Picture, 0), back_to_back(&[100, 100]));
    let lines = [(20, 80), (100, 140), (140, 160), (160, 200)];
    assert_eq!(on(&then, Picture, 1), lines);
    assert_eq!(marks(&then), [100, 150]);
    for no_gap in [50, 250, 400] {
        assert!(
            closing(&timeline, film, no_gap, Some(&mut Along::default())).is_empty(),
            "{no_gap}"
        );
    }
}

#[test]
fn a_clip_of_another_length_has_the_rest_follow() {
    let timeline = said();
    let paced = resizing(
        &timeline,
        shot(1),
        Some(&mut Along::default()),
        |timeline| edit::pacing(timeline, shot(1), 2.0, ten),
    );
    let words = |then: &Timeline| on(then, Picture, 1);
    let then = after(&timeline, &paced);
    assert_eq!(on(&then, Picture, 0), back_to_back(&[100, 50, 100]));
    assert_eq!(on(&then, Sound, 0), back_to_back(&[100, 50, 100]));
    let lines = [(20, 80), (110, 150), (150, 170), (200, 240)];
    assert_eq!(words(&then), lines);

    let (source, shape) = video();
    let then = after(
        &timeline,
        &replacing(
            &timeline,
            shot(1),
            (&source, shape),
            Some(&mut Along::default()),
        ),
    );
    assert_eq!(on(&then, Picture, 0), back_to_back(&[100, 60, 100]));
    assert_eq!(words(&then), [(20, 80), (110, 150), (160, 180), (210, 250)]);
}

#[test]
fn what_is_put_in_goes_to_the_nearest_cut_and_what_is_after_makes_way() {
    let timeline = said();
    // Where it is let go of and where it goes in, and then the captions and the marks.
    let second = [(20, 80), (170, 210), (250, 270), (310, 350)];
    let third = [(20, 80), (110, 150), (190, 210), (310, 350)];
    let cases = [
        (100, 100, second, [160, 210, 310]),
        (149, 100, second, [160, 210, 310]),
        (60, 100, second, [160, 210, 310]),
        (150, 200, third, [100, 150, 310]),
        (290, 300, LINES, [100, 150, 250]),
        // Past the end it is where it is put.
        (400, 400, LINES, [100, 150, 250]),
    ];
    for (at, goes, words, marked) in cases {
        let (changes, ids) = placing(&timeline, &[video()], (at, 0), Some(&mut Along::default()));
        let then = after(&timeline, &changes);
        let clip = then.clip(ids[0]).unwrap();
        assert_eq!((clip.start, clip.length), (goes, 60), "{at}");
        assert_eq!(on(&then, Sound, 0), on(&then, Picture, 0), "{at}");
        assert_eq!(on(&then, Picture, 0).len(), 4, "{at}");
        assert_eq!(on(&then, Picture, 1), words, "{at}");
        assert_eq!(marks(&then), marked, "{at}");
    }
    // Where two cross it is between them, and a gap is filled before anything goes.
    let film = |timeline: &Timeline, at| {
        let (changes, _) = placing(timeline, &[video()], (at, 0), Some(&mut Along::default()));
        on(&after(timeline, &changes), Picture, 0)
    };
    let four = [(0, 100), (100, 160), (160, 260), (240, 340)];
    assert_eq!(film(&crossing(), 95), four);
    let gone = edit::removing(&timeline, &BTreeSet::from([shot(1)]));
    let gapped = after(&timeline, &gone);
    assert_eq!(film(&gapped, 110), [(0, 100), (110, 170), (200, 300)]);
    assert_eq!(film(&gapped, 170), [(0, 100), (170, 230), (230, 330)]);
}

#[test]
fn what_is_added_is_after_the_clip_the_playhead_is_in() {
    let timeline = shots(&[100, 100, 100]);
    for (at, lengths) in [
        (10, [100, 60, 100, 100]),
        (100, [100, 60, 100, 100]),
        (101, [100, 100, 60, 100]),
        (300, [100, 100, 100, 60]),
    ] {
        let (changes, _) = adding(&timeline, &[video()], at, Some(&mut Along::default()));
        let film = on(&after(&timeline, &changes), Picture, 0);
        assert_eq!(film, back_to_back(&lengths), "{at}");
    }
    // A sound alone is where the playhead is.
    let one = [(Source::Sound("assets/new.wav".into()), video().1)];
    let (changes, _) = adding(&timeline, &one, 10, Some(&mut Along::default()));
    let then = after(&timeline, &changes);
    assert_eq!(on(&then, Picture, 0), on(&timeline, Picture, 0));
    assert_eq!(on(&then, Sound, 1), [(10, 70)]);
}

#[test]
fn copies_of_the_film_go_in_with_what_was_over_them() {
    let timeline = said();
    let line = under_at(&timeline, 1, 110);
    let lifted = Lifted::of(&timeline, &BTreeSet::from([shot(1), line]));
    let film = back_to_back(&[100, 100, 100, 100]);
    let then = after(
        &timeline,
        &pasting(&timeline, &lifted, 30, Some(&mut Along::default())).0,
    );
    assert_eq!(on(&then, Picture, 0), film);
    assert_eq!(on(&then, Sound, 0), film);
    let lines = [(20, 80), (110, 150), (210, 250), (290, 310), (350, 390)];
    assert_eq!(on(&then, Picture, 1), lines);
    // Words alone make no room.
    let words = Lifted::of(&timeline, &BTreeSet::from([line]));
    let pasted = pasting(&timeline, &words, 90, Some(&mut Along::default()));
    assert_eq!(pasted, words.pasted(&timeline, 90));

    // Two that were apart are as far apart.
    let two = BTreeSet::from([shot(0), shot(2)]);
    let then = after(
        &timeline,
        &duplicating(&timeline, &two, Some(&mut Along::default())).0,
    );
    let apart = [(0, 100), (100, 200), (200, 300), (300, 400), (500, 600)];
    assert_eq!(on(&then, Picture, 0), apart);

    // One is right after what it is of, whose sound goes on for longer.
    let timeline = but(&shots(&[100, 100]), sound(1), |clip| clip.length = 130);
    let then = after(
        &timeline,
        &duplicating(
            &timeline,
            &BTreeSet::from([shot(1)]),
            Some(&mut Along::default()),
        )
        .0,
    );
    assert_eq!(on(&then, Picture, 0), back_to_back(&[100, 100, 100]));
    // A sound that begins ahead of its picture has room for that at the start.
    let ahead = but(&shots(&[100]), shot(0), |clip| clip.start = 40);
    let lifted = Lifted::of(&ahead, &BTreeSet::from([shot(0)]));
    let then = after(
        &timeline,
        &pasting(&timeline, &lifted, 0, Some(&mut Along::default())).0,
    );
    let four = [(40, 140), (140, 240), (240, 340)];
    assert_eq!(on(&then, Picture, 0), four);
}

#[test]
fn a_frozen_frame_is_time_put_in() {
    let timeline = said();
    let (changes, still) = freezing(&timeline, shot(1), 130, Some(&mut Along::default())).unwrap();
    let then = after(&timeline, &changes);
    let film = back_to_back(&[100, 30, 60, 70, 100]);
    assert_eq!(on(&then, Picture, 0), film);
    assert_eq!(then.clip(still).unwrap().start, 130);
    let heard = [(0, 100), (100, 130), (190, 260), (260, 360)];
    assert_eq!(on(&then, Sound, 0), heard);
    let lines = [(20, 80), (110, 150), (250, 270), (310, 350)];
    assert_eq!(on(&then, Picture, 1), lines);
    assert_eq!(marks(&then), [100, 210, 310]);
}

#[test]
fn at_the_playhead_it_is_the_shot_there() {
    let timeline = crossing();
    let none = BTreeSet::new();
    let at = |end, at| under(&timeline, &none, end, at);
    assert_eq!(at(End::Start, 50), Some(shot(0)));
    // Where two cross: the one coming in for a start, and the one going for an end.
    assert_eq!(at(End::Start, 90), Some(shot(1)));
    assert_eq!(at(End::Finish, 90), Some(shot(0)));
    assert_eq!(at(End::Start, 400), None);
    // A chosen one that is there, and any where that is elsewhere.
    let chosen = |n| under(&timeline, &BTreeSet::from([shot(n)]), End::Start, 90);
    assert_eq!([chosen(0), chosen(2)], [Some(shot(0)), Some(shot(1))]);
}

#[test]
fn an_end_catches_on_nothing_that_goes_along_with_it() {
    let timeline = said();
    let catches = |id, end| catches(&timeline, id, end, 130);
    // The captions that begin before 200, both ends of each, a mark at 100 and one at 150.
    let by_end = [0, 20, 80, 100, 110, 130, 150, 190, 210];
    assert_eq!(catches(shot(1), End::Finish), by_end);
    assert_eq!(catches(shot(1), End::Start), [0, 20, 80, 100, 130]);
}

/// Two marks that come to one frame are one, with the name that a hand gave.
#[test]
fn a_mark_with_a_name_is_kept_before_one_without() {
    let mark = |at, name: &str| Mark {
        at,
        name: name.to_owned(),
    };
    let marks = vec![
        mark(100, ""),
        mark(120, "Chorus"),
        mark(140, ""),
        mark(250, ""),
    ];
    let timeline = after(&shots(&[100, 100, 100]), &[Change::Marks(marks)]);
    let then = after(
        &timeline,
        &removing(
            &timeline,
            &BTreeSet::from([shot(1)]),
            Some(&mut Along::default()),
        ),
    );
    assert_eq!(then.marks, [mark(100, "Chorus"), mark(150, "")]);
}

/// Whether a row has no gap from the timeline's start on, and nothing over anything else.
fn is_whole(places: &Places) -> bool {
    let starts = places.iter().map(|p| p.0);
    let ends = [0].into_iter().chain(places.iter().map(|p| p.1));
    starts.zip(ends).all(|(start, end)| start == end)
}

/// How far a sound is from what its picture has at the same moment, in seconds of the file.
fn out_of_step(timeline: &Timeline, n: ClipId) -> f64 {
    let clip = timeline.clip(n).unwrap();
    let linked = timeline.linked(n).into_iter().filter(|id| *id != n);
    let mut others = linked.filter_map(|id| timeline.clip(id));
    others.next().map_or(0.0, |other| {
        other.second_at(clip.start, timeline.fps) - clip.from
    })
}

/// **A film with no gap and no overlap has none after any rippled edit**, no edit leaves a timeline
/// that is refused, and nothing goes or is another length but what the edit was of. A sound that is
/// as long as its picture stays in step with it.
#[test]
fn whatever_is_done_the_film_is_whole_and_the_rest_is_there() {
    for seed in 0..80 {
        let mut dice = Dice(seed * 6871 + 3);
        let lengths: Vec<Frames> = (0..6).map(|_| 20 + dice.roll(80)).collect();
        let mut places = |many: usize, apart: i64| -> Places {
            let mut at = 0;
            let place = |_| {
                let from = at + dice.roll(apart);
                at = from + 5 + dice.roll(60);
                (from, at)
            };
            (0..many).map(place).collect()
        };
        let (lines, titles, over, voice) =
            (places(12, 20), places(3, 90), places(5, 60), places(6, 40));
        let mut timeline = captioned(&shots(&lengths), &lines);
        for (source, at) in [
            (Source::Text(Words::new("Title")), titles),
            (Source::Picture("assets/snow.png".into()), over),
            (Source::Sound("assets/me.wav".into()), voice),
        ] {
            timeline = row_of(&timeline, &source, None, &at);
        }
        timeline = marked(&timeline, &[30, 90, 170]);
        for step in 0..60 {
            let ids: Vec<ClipId> = timeline.clips().map(|c| c.id).collect();
            let id = ids[dice.roll(ids.len() as i64) as usize];
            let end = [End::Start, End::Finish][dice.roll(2) as usize];
            let at = dice.roll(timeline.end() + 20);
            let on_row = dice.roll(timeline.outward(Picture)[0].end() + 1);
            let kind = dice.roll(9);
            let shots = on(&timeline, Picture, 0).len();
            let changes = match kind {
                0..=2 => trimming(&timeline, id, end, at, Some(&mut Along::default()), ten),
                3 if shots > 2 => removing(
                    &timeline,
                    &BTreeSet::from([id]),
                    Some(&mut Along::default()),
                ),
                4 if timeline.end() < 1500 => {
                    placing(
                        &timeline,
                        &[video()],
                        (on_row, 0),
                        Some(&mut Along::default()),
                    )
                    .0
                }
                5 if timeline.end() < 1500 => {
                    adding(&timeline, &[video()], on_row, Some(&mut Along::default())).0
                }
                6 if timeline.end() < 1500 => {
                    duplicating(
                        &timeline,
                        &BTreeSet::from([id]),
                        Some(&mut Along::default()),
                    )
                    .0
                }
                7 => freezing(&timeline, id, at, Some(&mut Along::default()))
                    .map_or(Vec::new(), |f| f.0),
                8 => resizing(&timeline, id, Some(&mut Along::default()), |timeline| {
                    let speed = [0.5, 0.8, 1.25, 2.0][step % 4];
                    edit::pacing(timeline, id, speed, ten)
                }),
                _ => continue,
            };
            let said = format!("seed {seed} step {step} kind {kind}: {id:?} {end:?} {at}");
            let then = timeline.apply(&changes);
            let then = then.unwrap_or_else(|fault| panic!("{said}: {fault:?}\n{changes:#?}"));
            let (is, from) = (on(&then, Picture, 0), on(&timeline, Picture, 0));
            assert!(is_whole(&is), "{said}\n{is:?}\nfrom {from:?}");
            let hand = timeline.with_links(&BTreeSet::from([id]));
            for was in timeline.clips().filter(|c| !hand.contains(&c.id)) {
                let is = then.clip(was.id);
                let is = is.unwrap_or_else(|| panic!("{said}: {was:?} is gone"));
                assert_eq!(was.length, is.length, "{said}");
            }
            for clip in then.clips().filter(|c| c.source.kind() == Sound) {
                let off = out_of_step(&then, clip.id).abs();
                assert!(off < 0.05, "{said}: {clip:?} by {off}");
            }
            timeline = then;
        }
    }
}
