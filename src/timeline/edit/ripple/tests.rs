// SPDX-License-Identifier: AGPL-3.0-or-later

use super::super::linking;
use super::super::tests::{Dice, even, places, set, ten};
use super::*;
use crate::timeline::curve::Ease;
use crate::timeline::edit::{self, Keys, Lifted, Paces, pacing_all};
use crate::timeline::words::{Style, Words};
use crate::timeline::{Fps, Knob, Mark};
use RowKind::{Picture, Sound};
use std::collections::BTreeMap;

type Places = Vec<(Frames, Frames)>;

const A: &str = "assets/a.mp4";

fn keying(
    timeline: &Timeline,
    id: ClipId,
    stays: Option<Frames>,
    shape: impl Fn(&Source) -> Shape,
    set: impl Fn(&mut Clip),
) -> Vec<Change> {
    resizing(timeline, id, |timeline| {
        edit::keying(timeline, id, stays, &shape, &set)
    })
}

fn speeding(
    timeline: &Timeline,
    id: ClipId,
    speed: f64,
    shape: impl Fn(&Source) -> Shape,
) -> Vec<Change> {
    keying(timeline, id, None, shape, even(speed))
}

/// Shots of these lengths, one after another, each a second into its file and with its own sound,
/// linked. The pictures have the odd numbers from 1 on and their sounds the even ones.
fn shots(lengths: &[Frames]) -> Timeline {
    let mut timeline = Timeline::default();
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
    timeline = timeline.apply(&changes).unwrap();
    timeline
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
    let name = String::new();
    let marks = at.iter().map(|at| Mark {
        at: *at,
        name: name.clone(),
    });
    timeline.apply(&[Change::Marks(marks.collect())]).unwrap()
}

/// Where everything is on the row this far out.
fn on(timeline: &Timeline, kind: RowKind, level: usize) -> Places {
    let row = timeline.outward(kind)[level];
    row.clips.iter().map(|c| (c.start, c.end())).collect()
}

fn marks(timeline: &Timeline) -> Vec<Frames> {
    timeline.marks.iter().map(|m| m.at).collect()
}

/// The clip over `at` on the row this far out.
fn under(timeline: &Timeline, kind: RowKind, level: usize, at: Frames) -> ClipId {
    let row = timeline.outward(kind)[level];
    row.clips.iter().find(|c| c.holds(at)).unwrap().id
}

#[test]
fn what_is_after_an_edge_goes_with_it_and_words_stay_on_their_pictures() {
    // Which end of the second shot and where to, and then the film, the captions and the marks.
    type Case = (End, Frames, [i64; 3], [(i64, i64); 4], [i64; 3]);
    let timeline = shots(&[100, 100, 100]);
    let lines = [(20, 80), (110, 150), (190, 210), (250, 290)];
    let timeline = marked(&captioned(&timeline, &lines), &[100, 150, 250]);
    let cases: [Case; 4] = [
        // A line that began over what is cut begins at the cut, with what is left of it.
        (
            End::Finish,
            160,
            [100, 60, 100],
            [(20, 80), (110, 150), (160, 170), (210, 250)],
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
            [(20, 80), (100, 110), (150, 170), (210, 250)],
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
    for (end, to, film, words, marked) in cases {
        let changes = trimming(&timeline, shot(1), end, to, ten);
        let then = timeline.apply(&changes).unwrap();
        let film = back_to_back(&film);
        assert_eq!(on(&then, Picture, 0), film, "{end:?} {to}");
        assert_eq!(
            on(&then, Sound, 0),
            film,
            "{end:?} {to}: the sounds with them"
        );
        assert_eq!(on(&then, Picture, 1), words, "{end:?} {to}");
        assert_eq!(marks(&then), marked, "{end:?} {to}");
        // Every clip but the one trimmed plays what it played.
        for n in [0, 2] {
            let (was, is) = (timeline.clip(shot(n)).unwrap(), then.clip(shot(n)).unwrap());
            assert_eq!((was.from, was.length), (is.from, is.length));
        }
        let from = then.clip(shot(1)).unwrap().from;
        let cut = if end == End::Start { to - 100 } else { 0 };
        assert!(
            (from - 1.0 - cut as f64 / 30.0).abs() < 1e-9,
            "{end:?} {to}: {from}"
        );
    }
}

#[test]
fn words_with_nothing_left_under_them_go_and_two_that_meet_never_cross() {
    // Lines with no room between them, and the second one is all over what goes.
    let lines = [(80, 120), (120, 160), (160, 200), (200, 240)];
    let timeline = captioned(&shots(&[100, 100, 100]), &lines);
    let changes = trimming(&timeline, shot(1), End::Start, 170, ten);
    let then = timeline.apply(&changes).unwrap();
    // The first one is over a picture that is still there, and ends where the next has come to.
    assert_eq!(on(&then, Picture, 1), [(80, 100), (100, 130), (130, 170)]);
}

#[test]
fn a_trim_goes_as_far_as_there_is_something_to_play_and_room() {
    let timeline = shots(&[100, 100, 100]);
    let to = |timeline: &Timeline, end, to| {
        let changes = trimming(timeline, shot(1), end, to, ten);
        on(&timeline.apply(&changes).unwrap(), Picture, 0)[1]
    };
    // A second before it in its file, and ten seconds in all.
    assert_eq!(to(&timeline, End::Start, -500), (100, 230));
    assert_eq!(to(&timeline, End::Finish, 9000), (100, 370));
    // A frame of it is left, either way.
    assert_eq!(to(&timeline, End::Start, 9000), (100, 101));
    assert_eq!(to(&timeline, End::Finish, 0), (100, 101));

    // The sound of the first goes on under the second, and 30 frames before the third's.
    let sound = |n: u32| timeline.clip(ClipId(shot(n).0 + 1)).unwrap().clone();
    let (mut long, row) = (sound(0), timeline.outward(Sound)[0].id);
    long.length = 170;
    let changes = [Change::Take(sound(1).id), Change::Put { row, clip: long }];
    let timeline = timeline.apply(&changes).unwrap();
    assert_eq!(to(&timeline, End::Finish, 110), (100, 170));
    // Later, there is nothing in its way.
    assert_eq!(to(&timeline, End::Finish, 250), (100, 250));
}

/// A row of cutaways over the film and a voice and a song under it, linked to nothing.
fn dressed(timeline: &Timeline, over: &[(i64, i64)], voice: &[(i64, i64)]) -> Timeline {
    let still = Source::Picture("assets/snow.png".into());
    let timeline = row_of(timeline, &still, None, over);
    let timeline = row_of(
        &timeline,
        &Source::Sound("assets/me.wav".into()),
        None,
        voice,
    );
    let song = Source::Sound("assets/song.wav".into());
    row_of(&timeline, &song, None, &[(0, 250)])
}

#[test]
fn what_is_loose_goes_with_the_picture_it_begins_over() {
    let shots = shots(&[100, 100, 100]);
    let timeline = dressed(&shots, &[(20, 60), (240, 290)], &[(90, 110), (220, 260)]);
    let places = |then: &Timeline| {
        assert_eq!(on(then, Sound, 2), [(0, 250)], "the song is as it was");
        assert_eq!(then.rows.len(), timeline.rows.len());
        (on(then, Picture, 1), on(then, Sound, 1))
    };
    let after = |changes: Vec<Change>| timeline.apply(&changes).unwrap();
    let went = |by: i64| {
        let (over, voice) = ((240 + by, 290 + by), (220 + by, 260 + by));
        (vec![(20, 60), over], vec![(90, 110), voice])
    };
    let one = BTreeSet::from([shot(1)]);
    assert_eq!(places(&after(removing(&timeline, &one))), went(-100));
    for (end, to, by) in [
        (End::Finish, 150, -50),
        (End::Finish, 240, 40),
        (End::Start, 130, -30),
    ] {
        let trim = trimming(&timeline, shot(1), end, to, ten);
        assert_eq!(places(&after(trim)), went(by), "{end:?} {to}");
    }
    let [video, _] = two();
    let put = placing(&timeline, &[video], 200, 0).0;
    assert_eq!(places(&after(put)), went(60));
    // One that is on another row than the film's leaves the others there over their pictures.
    let voice = under(&timeline, Sound, 1, 100);
    let then = after(trimming(&timeline, voice, End::Finish, 105, ten));
    assert_eq!(places(&then), (went(0).0, vec![(90, 105), (220, 260)]));
    assert_eq!(on(&then, Picture, 0), on(&timeline, Picture, 0));
}

/// On another row than the film's only what follows on goes along: pieces of one voice close up, and
/// what is past a gap is about another picture.
#[test]
fn off_the_film_an_edit_goes_as_far_as_the_first_gap() {
    let voice = [(10, 60), (60, 90), (90, 140), (180, 220), (220, 240)];
    let timeline = dressed(&shots(&[100, 100, 100]), &[], &voice);
    let part = |n: usize| timeline.outward(Sound)[1].clips[n].id;
    let after = |changes: Vec<Change>| {
        let then = timeline.apply(&changes).unwrap();
        for (kind, level) in [(Picture, 0), (Sound, 0), (Sound, 2)] {
            assert_eq!(on(&then, kind, level), on(&timeline, kind, level));
        }
        on(&then, Sound, 1)
    };
    let out = |n| after(removing(&timeline, &BTreeSet::from([part(n)])));
    let rest = [(180, 220), (220, 240)];
    assert_eq!(out(1), [&[(10, 60), (60, 110)], &rest[..]].concat());
    // The first of them leaves its place to the next, and the last leaves a gap.
    assert_eq!(out(0), [&[(10, 40), (40, 90)], &rest[..]].concat());
    assert_eq!(out(2), [&[(10, 60), (60, 90)], &rest[..]].concat());
    assert_eq!(out(3), [&voice[..3], &[(180, 200)]].concat());

    let trim = |n, end, to| after(trimming(&timeline, part(n), end, to, ten));
    let with = |mid: &[(i64, i64)]| [mid, &rest[..]].concat();
    assert_eq!(
        trim(0, End::Finish, 40),
        with(&[(10, 40), (40, 70), (70, 120)])
    );
    assert_eq!(
        trim(1, End::Start, 70),
        with(&[(10, 60), (60, 80), (80, 130)])
    );
    // It comes as far as the next that stays.
    assert_eq!(
        trim(0, End::Finish, 200),
        with(&[(10, 100), (100, 130), (130, 180)])
    );

    // Something put in between two of them has what follows make room, where there is some.
    let [_, (sound, shape)] = two();
    let short = Shape {
        seconds: Some(1.0),
        ..shape
    };
    let put_in = |shape, at| {
        let (then, clip) = put(
            &timeline,
            placing(&timeline, &[(sound.clone(), shape)], at, 1),
        );
        (
            on(&then, Sound, 1),
            clip.start,
            then.rows.len() - timeline.rows.len(),
        )
    };
    let mid = with(&[(10, 60), (60, 90), (90, 120), (120, 170)]);
    assert_eq!(put_in(short, 95), (mid, 90, 0));
    assert_eq!(put_in(shape, 95), (voice.to_vec(), 95, 1), "on another row");
}

#[test]
fn a_shot_that_is_moved_trades_places_with_those_it_passes() {
    let timeline = shots(&[100, 60, 80, 100]);
    let lines = [(10, 50), (110, 150), (170, 230), (250, 300)];
    let timeline = marked(&captioned(&timeline, &lines), &[100, 170, 240]);
    let one = BTreeSet::from([shot(1)]);
    let by = |by| {
        let changes = moving(&timeline, &one, shot(1), by, 0);
        let then = timeline.apply(&changes).unwrap();
        assert_eq!(on(&then, Sound, 0), on(&then, Picture, 0), "{by}");
        assert_eq!(then.rows.len(), timeline.rows.len(), "{by}");
        let at = then.clip(shot(1)).unwrap().start;
        (
            at,
            on(&then, Picture, 0),
            on(&then, Picture, 1),
            marks(&then),
        )
    };
    let was = |at| {
        let film = back_to_back(&[100, 60, 80, 100]);
        (at, film, lines.to_vec(), vec![100, 170, 240])
    };
    let later = (
        180,
        back_to_back(&[100, 80, 60, 100]),
        vec![(10, 50), (110, 170), (190, 230), (250, 300)],
        vec![110, 180, 240],
    );
    let sooner = (
        0,
        back_to_back(&[60, 100, 80, 100]),
        vec![(10, 50), (70, 110), (170, 230), (250, 300)],
        vec![0, 170, 240],
    );
    let last = (
        280,
        back_to_back(&[100, 80, 100, 60]),
        vec![(10, 50), (110, 170), (190, 240), (290, 330)],
        vec![110, 180, 280],
    );
    // One is passed when the hand has gone half its length.
    for (go, is) in [
        (0, was(100)),
        (39, was(100)),
        (41, later.clone()),
        (100, later),
        (-49, was(100)),
        (-51, sooner.clone()),
        (-500, sooner),
        (900, last),
    ] {
        assert_eq!(by(go), is, "{go}");
    }
}

#[test]
fn what_is_over_a_shot_goes_where_it_is_moved_to() {
    let shots = shots(&[100, 100, 100]);
    let timeline = dressed(&shots, &[(20, 60), (120, 180)], &[(130, 170), (210, 250)]);
    let then = |ids: &[ClipId], grabbed, by, out| {
        let ids = ids.iter().copied().collect();
        let changes = moving(&timeline, &ids, grabbed, by, out);
        timeline.apply(&changes).unwrap()
    };
    let is = then(&[shot(1)], shot(1), -100, 0);
    assert_eq!(on(&is, Picture, 0), back_to_back(&[100, 100, 100]));
    assert_eq!(is.clip(shot(1)).unwrap().start, 0);
    assert_eq!(on(&is, Picture, 1), [(20, 80), (120, 160)]);
    assert_eq!(on(&is, Sound, 1), [(30, 70), (210, 250)]);
    // The song began over the first, which begins later.
    assert_eq!(on(&is, Sound, 2), [(100, 350)]);

    // Two that are apart are one after the other where they land.
    let is = then(&[shot(0), shot(2)], shot(2), 100, 0);
    let order = [1, 0, 2].map(|n| is.clip(shot(n)).unwrap().start);
    assert_eq!(order, [0, 100, 200]);

    // Off the film it is where the hand has it, and the film closes.
    let is = then(&[shot(1)], shot(1), 130, 2);
    assert_eq!(on(&is, Picture, 0), back_to_back(&[100, 100]));
    assert_eq!(on(&is, Picture, 2), [(230, 330)]);
    assert_eq!(
        on(&is, Picture, 1),
        [(20, 60), (250, 310)],
        "with its cutaway"
    );

    // And a cutaway that is put on the film goes in there.
    let cutaway = under(&timeline, Picture, 1, 130);
    let is = then(&[cutaway], cutaway, -10, -1);
    assert_eq!(on(&is, Picture, 0), back_to_back(&[100, 60, 100, 100]));
    assert_eq!(on(&is, Picture, 1), [(20, 60)]);
    assert_eq!(on(&is, Sound, 1), [(190, 230), (270, 310)]);
}

/// On another row what met a clip closes up behind it and makes room where it lands, and what is
/// past a gap stays.
#[test]
fn off_the_film_a_clip_is_moved_among_those_it_met() {
    let voice = [(10, 60), (60, 90), (90, 140), (200, 220)];
    let timeline = dressed(&shots(&[100, 100, 100]), &[], &voice);
    let first = timeline.outward(Sound)[1].clips[0].id;
    let by = |by| {
        let changes = moving(&timeline, &BTreeSet::from([first]), first, by, 0);
        let then = timeline.apply(&changes).unwrap();
        assert_eq!(on(&then, Picture, 0), on(&timeline, Picture, 0));
        (then.clip(first).unwrap().start, on(&then, Sound, 1))
    };
    assert_eq!(by(5), (10, voice.to_vec()));
    let swapped = vec![(10, 40), (40, 90), (90, 140), (200, 220)];
    assert_eq!(by(20), (40, swapped));
    let out = vec![(10, 40), (40, 90), (145, 195), (200, 220)];
    assert_eq!(by(135), (145, out), "in a stretch with room for it");
    let out = vec![(10, 40), (40, 90), (200, 220), (230, 280)];
    assert_eq!(by(220), (230, out));
}

#[test]
fn another_speed_moves_what_is_after_and_what_is_over_it_stays_on_its_picture() {
    let timeline = shots(&[100, 60, 100]);
    let timeline = dressed(&timeline, &[(120, 180)], &[(130, 140), (170, 200)]);
    let lines = [(20, 80), (110, 150), (170, 190)];
    let timeline = marked(&captioned(&timeline, &lines), &[100, 130, 160]);
    let at = |then: &Timeline| {
        assert_eq!(on(then, Sound, 0), on(then, Picture, 0));
        assert_eq!(then.rows.len(), timeline.rows.len());
        let rows = [(Picture, 0), (Picture, 1), (Sound, 1), (Picture, 2)];
        (rows.map(|(kind, level)| on(then, kind, level)), marks(then))
    };
    let fast = [
        back_to_back(&[100, 30, 100]),
        vec![(110, 170)],
        vec![(115, 125), (140, 170)],
        vec![(20, 80), (105, 125), (140, 160)],
    ];
    // Backwards as well: what is over it keeps its share of the way.
    for speed in [2.0, -2.0] {
        let changes = speeding(&timeline, shot(1), speed, ten);
        let is = at(&timeline.apply(&changes).unwrap());
        assert_eq!(is, (fast.clone(), vec![100, 115, 130]), "{speed}");
    }
    let changes = speeding(&timeline, shot(1), 0.5, ten);
    let slow = [
        back_to_back(&[100, 120, 100]),
        vec![(140, 200)],
        vec![(160, 170), (230, 260)],
        vec![(20, 80), (120, 200), (230, 250)],
    ];
    let slow = (slow, vec![100, 160, 220]);
    assert_eq!(at(&timeline.apply(&changes).unwrap()), slow);

    // Stretched by a hand it is the same, by either end.
    for (end, to) in [(End::Finish, 220), (End::Start, 40)] {
        let changes = stretching(&timeline, shot(1), end, to, ten);
        let then = timeline.apply(&changes).unwrap();
        assert_eq!(at(&then), slow, "{end:?}");
        assert!((then.clip(shot(1)).unwrap().speed - 0.5).abs() < 1e-9);
    }
}

/// The second shot is 30 frames at 1 and then 30 at 2, which are 15.
#[test]
fn a_ramp_moves_what_is_after_and_what_is_over_it_stays_on_its_picture() {
    let timeline = shots(&[100, 60, 100]);
    let timeline = dressed(&timeline, &[(120, 180)], &[(150, 170), (170, 200)]);
    let lines = [(20, 80), (110, 150), (170, 190)];
    let timeline = marked(&captioned(&timeline, &lines), &[100, 130, 150]);
    let changes = keying(&timeline, shot(1), None, ten, |clip| {
        clip.key(Knob::Speed, 100);
        clip.turn(Knob::Speed, 130, 2.0);
        let ramp = clip.curves.get_mut(&Knob::Speed).unwrap();
        ramp.ease(0, Ease::Hold);
    });
    let then = timeline.apply(&changes).unwrap();
    assert_eq!(on(&then, Picture, 0), back_to_back(&[100, 45, 100]));
    assert_eq!(on(&then, Sound, 0), on(&then, Picture, 0));
    // Twenty frames into it is where it was, and fifty are ten after the thirtieth.
    assert_eq!(on(&then, Picture, 1), [(120, 180)]);
    assert_eq!(on(&then, Sound, 1), [(140, 160), (160, 190)]);
    assert_eq!(on(&then, Picture, 2), [(20, 80), (110, 140), (155, 175)]);
    assert_eq!(marks(&then), [100, 130, 140]);

    // Its key dragged ten frames on is there, and ten more of it are at 1.
    let changes = keying(&then, shot(1), Some(40), ten, |clip| {
        let ramp = clip.curves.get_mut(&Knob::Speed).unwrap();
        ramp.shift_key(30, 40);
    });
    let then = then.apply(&changes).unwrap();
    assert_eq!(on(&then, Picture, 0), back_to_back(&[100, 50, 100]));
    assert_eq!(on(&then, Picture, 2), [(20, 80), (110, 145), (160, 180)]);
    // Taken away, all is where it was.
    let changes = speeding(&then, shot(1), 1.0, ten);
    let then = then.apply(&changes).unwrap();
    assert_eq!(on(&then, Picture, 0), on(&timeline, Picture, 0));
    assert_eq!(marks(&then), marks(&timeline));
}

/// Two shots changed at once: the first is longer by then, and the second has its key on the
/// picture the playhead was on.
#[test]
fn a_shot_that_has_gone_along_has_its_key_where_the_playhead_was() {
    let timeline = shots(&[100, 60, 100]);
    let ids = BTreeSet::from([shot(0), shot(1)]);
    let of = Paces {
        ids: &ids,
        head: 120,
        keys: Keys::Held,
        rippling: true,
    };
    let then = pacing_all(&timeline, of, ten, |clip, into| {
        clip.key(Knob::Speed, clip.start);
        clip.turn(Knob::Speed, clip.start, 0.5);
        clip.key(Knob::Speed, clip.start + into);
    });
    assert_eq!(on(&then, Picture, 0), back_to_back(&[200, 120, 100]));
    let keys = |id| {
        let keys = then.clip(id).unwrap().ramp().unwrap().keys().iter();
        keys.map(|key| (key.at, key.value)).collect::<Vec<_>>()
    };
    assert_eq!(keys(shot(0)), [(0, 0.5), (99, 0.5)]);
    assert_eq!(keys(shot(1)), [(0, 0.5), (20, 0.5)]);
}

/// A sound that goes on under the next shot goes on under it as long as it did.
#[test]
fn a_slower_shot_leaves_its_longer_sound_where_the_next_has_room() {
    let timeline = shots(&[100, 100, 100]);
    let sound = |n: u32| ClipId(shot(n).0 + 1);
    let row = timeline.outward(Sound)[0].id;
    let mut long = timeline.clip(sound(0)).unwrap().clone();
    long.length = 130;
    let changes = [Change::Take(sound(1)), Change::Put { row, clip: long }];
    let timeline = timeline.apply(&changes).unwrap();
    let changes = speeding(&timeline, shot(0), 0.5, ten);
    let then = timeline.apply(&changes).unwrap();
    assert_eq!(on(&then, Picture, 0), back_to_back(&[200, 100, 100]));
    assert_eq!(on(&then, Sound, 0), [(0, 230), (300, 400)]);
}

#[test]
fn off_the_film_a_slower_piece_pushes_what_follows_on() {
    let voice = [(10, 40), (40, 70), (140, 160)];
    let timeline = dressed(&shots(&[100, 100]), &[], &voice);
    let first = timeline.outward(Sound)[1].clips[0].id;
    let at = |speed| {
        let changes = speeding(&timeline, first, speed, ten);
        let then = timeline.apply(&changes).unwrap();
        assert_eq!(on(&then, Picture, 0), on(&timeline, Picture, 0));
        on(&then, Sound, 1)
    };
    assert_eq!(at(0.5), [(10, 70), (70, 100), (140, 160)]);
    assert_eq!(at(2.0), [(10, 25), (25, 55), (140, 160)]);
    // As far as there is room before what stays.
    assert_eq!(at(0.2), [(10, 110), (110, 140), (140, 160)]);
}

#[test]
fn a_shorter_file_in_a_clip_s_place_leaves_no_gap() {
    let timeline = shots(&[100, 100, 100]);
    let [(video, shape), _] = two();
    let then = timeline.apply(&replacing(&timeline, shot(1), &video, shape));
    let then = then.unwrap();
    assert_eq!(on(&then, Picture, 0), back_to_back(&[100, 60, 100]));
    assert_eq!(on(&then, Sound, 0), on(&then, Picture, 0));
}

#[test]
fn a_frozen_frame_has_what_is_over_the_rest_stay_on_it() {
    let shots = shots(&[100, 100]);
    let timeline = dressed(&shots, &[(20, 40), (70, 90)], &[(110, 150)]);
    let timeline = marked(&captioned(&timeline, &[(30, 60), (80, 95)]), &[100]);
    let (changes, still) = freezing(&timeline, shot(0), 50).unwrap();
    let then = timeline.apply(&changes).unwrap();
    assert_eq!(on(&then, Picture, 0), back_to_back(&[50, 60, 50, 100]));
    assert_eq!(then.clip(still).unwrap().start, 50);
    assert_eq!(on(&then, Picture, 1), [(20, 40), (130, 150)]);
    assert_eq!(on(&then, Sound, 1), [(170, 210)]);
    assert_eq!(on(&then, Picture, 2), [(30, 60), (140, 155)]);
    assert_eq!(marks(&then), [160]);
}

/// What began over a picture that is gone is at the cut, all of it.
#[test]
fn what_is_loose_is_never_taken_out_and_never_cut_short() {
    let shots = shots(&[100, 100, 100]);
    let timeline = dressed(&shots, &[(120, 180)], &[(150, 230)]);
    let one = BTreeSet::from([shot(1)]);
    let then = timeline.apply(&removing(&timeline, &one)).unwrap();
    assert_eq!(on(&then, Picture, 1), [(100, 160)]);
    assert_eq!(on(&then, Sound, 1), [(100, 180)]);
    for (end, to, over, voice) in [
        (End::Finish, 160, 120, 150),
        (End::Finish, 140, 120, 140),
        (End::Finish, 110, 110, 110),
        (End::Start, 130, 100, 120),
        (End::Start, 170, 100, 100),
    ] {
        let trim = trimming(&timeline, shot(1), end, to, ten);
        let then = timeline.apply(&trim).unwrap();
        assert_eq!(on(&then, Picture, 1), [(over, over + 60)], "{end:?} {to}");
        assert_eq!(on(&then, Sound, 1), [(voice, voice + 80)], "{end:?} {to}");
    }
    // All of the film, and they are at its start.
    let all = [0, 1, 2].map(shot).into();
    let then = timeline.apply(&removing(&timeline, &all)).unwrap();
    assert_eq!(on(&then, Picture, 1), [(0, 60)]);
    assert_eq!(on(&then, Sound, 1), [(0, 80)]);
}

#[test]
fn what_is_loose_makes_way_for_its_neighbors() {
    let shots = shots(&[100, 100, 100]);
    let cut = |timeline: &Timeline, to| {
        let trim = trimming(timeline, shot(1), End::Finish, to, ten);
        timeline.apply(&trim).unwrap()
    };
    // Each is over its picture, or right after the one before it where that is still on.
    let voices = [(150, 190), (190, 230), (230, 260)];
    let timeline = dressed(&shots, &[], &voices);
    let then = cut(&timeline, 195);
    assert_eq!(on(&then, Sound, 1), [(150, 190), (190, 230), (230, 260)]);
    let then = cut(&timeline, 260);
    assert_eq!(on(&then, Sound, 1), [(150, 190), (190, 230), (290, 320)]);

    // One whose picture is gone does not push one whose picture is there: it is on another row,
    // and the cutaway of the next shot is where it was over it.
    let timeline = dressed(&shots, &[(120, 180), (210, 240)], &[]);
    let one = BTreeSet::from([shot(1)]);
    let then = timeline.apply(&removing(&timeline, &one)).unwrap();
    assert_eq!(on(&then, Picture, 1), [(110, 140)]);
    assert_eq!(on(&then, Picture, 2), [(100, 160)]);

    // Nor does one hold a shot's own sound where it is.
    let row = shots.outward(Sound)[0].id;
    let mut changes = edit::removing(&shots, &BTreeSet::from([shot(0)]));
    let still = Source::Picture("assets/still.png".into());
    let first = Clip::new(ClipId(shots.next()), still, 0, 100);
    let voice = Source::Sound("assets/me.wav".into());
    let voice = Clip::new(ClipId(shots.next() + 1), voice, 20, 70);
    changes.push(Change::Put {
        row: shots.outward(Picture)[0].id,
        clip: first,
    });
    changes.push(Change::Put { row, clip: voice });
    let timeline = shots.apply(&changes).unwrap();
    let first = under(&timeline, Picture, 0, 0);
    let trim = trimming(&timeline, first, End::Finish, 50, ten);
    let then = timeline.apply(&trim).unwrap();
    let film = back_to_back(&[50, 100, 100]);
    assert_eq!(on(&then, Picture, 0), film);
    assert_eq!(on(&then, Sound, 0), film[1..]);
    assert_eq!(on(&then, Sound, 1), [(20, 90)]);
}

/// Loose clips that are linked to each other go together, by the picture among them.
#[test]
fn a_loose_pair_stays_one() {
    let timeline = dressed(&shots(&[100, 100, 100]), &[(210, 260)], &[(190, 280)]);
    let pair = [
        under(&timeline, Picture, 1, 210),
        under(&timeline, Sound, 1, 200),
    ];
    let timeline = timeline.apply(&linking(&timeline, &pair.into())).unwrap();
    let one = BTreeSet::from([shot(1)]);
    let then = timeline.apply(&removing(&timeline, &one)).unwrap();
    assert_eq!(on(&then, Picture, 1), [(110, 160)]);
    assert_eq!(on(&then, Sound, 1), [(90, 180)]);
}

#[test]
fn a_transition_is_as_long_as_it_was_after_a_trim_beside_it() {
    let (timeline, ids) = super::super::tests::with(&[(0, 100), (80, 100), (160, 100)]);
    let trim = |end, to| {
        let changes = trimming(&timeline, ids[1], end, to, ten);
        places(&timeline.apply(&changes).unwrap()).remove(0)
    };
    assert_eq!(trim(End::Finish, 150), [(0, 100), (80, 150), (130, 230)]);
    assert_eq!(trim(End::Start, 110), [(0, 100), (80, 150), (130, 230)]);
    // The one before it ends a frame before it does, at the least.
    assert_eq!(trim(End::Finish, 0), [(0, 100), (80, 120), (100, 200)]);
}

/// A row of sounds that are nobody's goes with itself, and no picture, word or mark with it.
#[test]
fn a_song_moves_the_songs_after_it_and_nothing_else() {
    let songs = [(0, 100), (100, 250), (250, 300)];
    let timeline = captioned(&shots(&[100, 100, 100]), &[(110, 150), (250, 290)]);
    let timeline = marked(
        &row_of(&timeline, &Source::Sound(A.into()), None, &songs),
        &[200],
    );
    let song = under(&timeline, Sound, 1, 150);
    let changes = trimming(&timeline, song, End::Finish, 200, ten);
    let then = timeline.apply(&changes).unwrap();
    assert_eq!(on(&then, Sound, 1), [(0, 100), (100, 200), (200, 250)]);
    let then = then
        .apply(&removing(&then, &BTreeSet::from([song])))
        .unwrap();
    assert_eq!(on(&then, Sound, 1), [(0, 100), (100, 150)]);
    for (kind, level) in [(Picture, 0), (Picture, 1), (Sound, 0)] {
        assert_eq!(on(&then, kind, level), on(&timeline, kind, level));
    }
    assert_eq!(marks(&then), [200]);
}

/// A sound that is nobody's before one that is a picture's cannot push the picture away from the
/// one before it.
#[test]
fn a_sound_does_not_tear_the_film() {
    let timeline = shots(&[100, 100]);
    // In place of the first shot's own.
    let own = ClipId(shot(0).0 + 1);
    let row = timeline.find(own).unwrap().0.id;
    let mut clip = Clip::new(ClipId(timeline.next()), Source::Sound(A.into()), 0, 60);
    clip.from = 1.0;
    let id = clip.id;
    let changes = [Change::Take(own), Change::Put { row, clip }];
    let timeline = timeline.apply(&changes).unwrap();
    let then = timeline
        .apply(&trimming(&timeline, id, End::Finish, 90, ten))
        .unwrap();
    assert_eq!(on(&then, Sound, 0), [(0, 90), (100, 200)]);
    assert_eq!(on(&then, Picture, 0), [(0, 100), (100, 200)]);
}

#[test]
fn an_edit_of_words_moves_nothing_else() {
    let timeline = captioned(&shots(&[100, 100]), &[(20, 60), (60, 100), (130, 150)]);
    let line = under(&timeline, Picture, 1, 30);
    let trim = timeline
        .apply(&trimming(&timeline, line, End::Finish, 40, ten))
        .unwrap();
    assert_eq!(on(&trim, Picture, 1), [(20, 40), (60, 100), (130, 150)]);
    let gone = timeline
        .apply(&removing(&timeline, &BTreeSet::from([line])))
        .unwrap();
    assert_eq!(on(&gone, Picture, 1), [(60, 100), (130, 150)]);
    assert_eq!(on(&gone, Picture, 0), on(&timeline, Picture, 0));

    // On the film's own row they are a shot like any other.
    let row = timeline.outward(Picture)[0].id;
    let words = Source::Text(Words::new("The end"));
    let card = Clip::new(ClipId(timeline.next()), words, 200, 50);
    let after = Clip::new(
        ClipId(timeline.next() + 1),
        Source::Video(A.into()),
        250,
        50,
    );
    let id = card.id;
    let put = [card, after].map(|clip| Change::Put { row, clip });
    let timeline = timeline.apply(&put).unwrap();
    let gone = timeline
        .apply(&removing(&timeline, &BTreeSet::from([id])))
        .unwrap();
    assert_eq!(on(&gone, Picture, 0), [(0, 100), (100, 200), (200, 250)]);
}

#[test]
fn what_is_taken_out_leaves_no_gap_and_takes_the_words_on_it() {
    let lines = [(20, 80), (110, 150), (190, 210), (250, 290)];
    let timeline = marked(
        &captioned(&shots(&[100, 100, 100]), &lines),
        &[100, 150, 250],
    );
    let out = |ids: &[u32]| {
        let ids = ids.iter().map(|n| shot(*n)).collect();
        timeline.apply(&removing(&timeline, &ids)).unwrap()
    };
    let middle = out(&[1]);
    assert_eq!(on(&middle, Picture, 0), [(0, 100), (100, 200)]);
    assert_eq!(on(&middle, Sound, 0), [(0, 100), (100, 200)]);
    assert_eq!(on(&middle, Picture, 1), [(20, 80), (100, 110), (150, 190)]);
    assert_eq!(marks(&middle), [100, 150]);
    // The first line is over the first shot, and the third half over the last.
    let ends = out(&[0, 2]);
    assert_eq!(on(&ends, Picture, 0), [(0, 100)]);
    assert_eq!(on(&ends, Picture, 1), [(10, 50), (90, 110)]);
    assert_eq!(marks(&ends), [0, 50]);
    // As `Shift` and `Delete` do it, where there are no words.
    let plain = shots(&[100, 100, 100]);
    let one = BTreeSet::from([shot(1)]);
    let with = plain.apply(&removing(&plain, &one)).unwrap();
    assert_eq!(
        with,
        plain
            .apply(&super::super::extracting(&plain, &one))
            .unwrap()
    );
}

#[test]
fn a_row_that_is_off_goes_along_too() {
    let mut timeline = captioned(&shots(&[100, 100, 100]), &[(210, 250)]);
    for row in timeline.rows.clone() {
        let (id, name) = (row.id, row.name);
        let off = Change::SetRow {
            id,
            name,
            off: true,
        };
        timeline = timeline.apply(&[off]).unwrap();
    }
    let changes = trimming(&timeline, shot(0), End::Finish, 60, ten);
    let then = timeline.apply(&changes).unwrap();
    assert_eq!(on(&then, Picture, 0), [(0, 60), (60, 160), (160, 260)]);
    assert_eq!(on(&then, Sound, 0), on(&then, Picture, 0));
    assert_eq!(on(&then, Picture, 1), [(170, 210)]);
}

#[test]
fn at_the_playhead_it_is_the_film_and_not_what_lies_along_it() {
    let songs = [(0, 300)];
    let timeline = captioned(&shots(&[100, 100, 100]), &[(210, 250)]);
    let timeline = row_of(&timeline, &Source::Sound(A.into()), None, &songs);
    let trim = |ids: &BTreeSet<ClipId>, end, at| {
        let changes = trimming_to(&timeline, ids, end, at, ten);
        timeline.apply(&changes).unwrap()
    };
    for (end, long) in [(End::Start, 60), (End::Finish, 40)] {
        let then = trim(&set(&[]), end, 140);
        let film = [(0, 100), (100, 100 + long), (100 + long, 200 + long)];
        assert_eq!(on(&then, Picture, 0), film);
        assert_eq!(on(&then, Sound, 0), film);
        assert_eq!(on(&then, Picture, 1), [(110 + long, 150 + long)]);
        assert_eq!(on(&then, Sound, 1), songs, "{end:?}: the song is as it was");
    }
    // Unless it is what is chosen.
    let song = under(&timeline, Sound, 1, 10);
    let then = trim(&BTreeSet::from([song]), End::Finish, 140);
    assert_eq!(on(&then, Sound, 1), [(0, 140)]);
    assert_eq!(on(&then, Picture, 0), on(&timeline, Picture, 0));
    // At an edge there is nothing to trim.
    assert!(trimming_to(&timeline, &set(&[]), End::Start, 100, ten).is_empty());
}

/// A clip that is linked to one before the edge does not hold what is after it where it is.
#[test]
fn a_link_across_the_edge_holds_nothing_back() {
    let timeline = shots(&[100, 100, 100]);
    let all: BTreeSet<ClipId> = [shot(0), shot(2)].into();
    let timeline = timeline.apply(&linking(&timeline, &all)).unwrap();
    let changes = trimming(&timeline, shot(1), End::Finish, 150, ten);
    let then = timeline.apply(&changes).unwrap();
    assert_eq!(on(&then, Picture, 0), [(0, 100), (100, 150), (150, 250)]);
}

#[test]
fn a_title_finds_its_place_beside_a_picture_on_its_row() {
    // On one row a logo that is nobody's, and titles on both sides of it.
    let timeline = shots(&[100, 100, 100]);
    let logo = Source::Picture("assets/logo.png".into());
    let timeline = row_of(&timeline, &logo, None, &[(180, 220)]);
    let row = timeline.outward(Picture)[1].id;
    let words = Source::Text(Words::new("Hello"));
    let places = [(110, 170), (230, 260), (260, 290)];
    let put = (timeline.next()..).zip(places).map(|(id, (from, to))| {
        let clip = Clip::new(ClipId(id), words.clone(), from, to - from);
        Change::Put { row, clip }
    });
    let timeline = timeline.apply(&put.collect::<Vec<_>>()).unwrap();
    let to = |end, to| {
        let changes = trimming(&timeline, shot(1), end, to, ten);
        on(&timeline.apply(&changes).unwrap(), Picture, 1)
    };
    // The logo comes to the cut, and the first title ends there. The next would be at 180, where
    // it still is.
    assert_eq!(
        to(End::Finish, 150),
        [(110, 150), (150, 190), (190, 210), (210, 240)]
    );
    // Later, all of them have room.
    assert_eq!(
        to(End::Finish, 230),
        [(110, 170), (180, 220), (260, 290), (290, 320)]
    );
}

/// Two seconds of a video with its sound, and of a sound.
fn two() -> [(Source, Shape); 2] {
    let shape = |sound| Shape {
        seconds: Some(2.0),
        sound,
        ..Shape::default()
    };
    let new = "assets/new.mp4";
    [
        (Source::Video(new.into()), shape(true)),
        (Source::Sound(new.into()), shape(false)),
    ]
}

/// What a put comes to: the timeline, and where the clip it names first is.
fn put(timeline: &Timeline, (changes, ids): (Vec<Change>, Vec<ClipId>)) -> (Timeline, Clip) {
    let then = timeline.apply(&changes).unwrap();
    let clip = then.clip(ids[0]).unwrap().clone();
    (then, clip)
}

#[test]
fn what_is_put_between_clips_goes_in_at_the_nearest_cut_and_pushes_what_is_after() {
    let timeline = shots(&[100, 100, 100]);
    let lines = [(20, 80), (110, 150), (190, 210), (250, 290)];
    let timeline = marked(&captioned(&timeline, &lines), &[100, 250]);
    let [video, _] = two();
    // Where it is let go of and where it goes in, and then the captions and the marks.
    let after_the_first = [(20, 80), (170, 210), (250, 270), (310, 350)];
    let cases = [
        (100, 100, after_the_first, [160, 310]),
        (149, 100, after_the_first, [160, 310]),
        (60, 100, after_the_first, [160, 310]),
        (
            150,
            200,
            [(20, 80), (110, 150), (190, 210), (310, 350)],
            [100, 310],
        ),
        (
            40,
            0,
            [(80, 140), (170, 210), (250, 270), (310, 350)],
            [160, 310],
        ),
        // Past the end of the film it is right after it, and nothing has to move.
        (290, 300, lines, [100, 250]),
        (900, 300, lines, [100, 250]),
    ];
    for (at, goes, words, marked) in cases {
        let one = std::slice::from_ref(&video);
        let (then, clip) = put(&timeline, placing(&timeline, one, at, 0));
        assert_eq!((clip.start, clip.length), (goes, 60), "{at}");
        let film = back_to_back(&match goes {
            0 => [60, 100, 100, 100],
            100 => [100, 60, 100, 100],
            200 => [100, 100, 60, 100],
            _ => [100, 100, 100, 60],
        });
        assert_eq!(on(&then, Picture, 0), film, "{at}");
        assert_eq!(on(&then, Sound, 0), film, "{at}");
        assert_eq!(on(&then, Picture, 1), words, "{at}");
        assert_eq!(marks(&then), marked, "{at}");
        assert_eq!(then.rows.len(), timeline.rows.len(), "{at}");
    }
}

#[test]
fn an_empty_stretch_is_filled_before_anything_moves() {
    let timeline = shots(&[100, 100, 100]);
    let gapped = timeline.apply(&edit::removing(&timeline, &set(&[1003])));
    let gapped = gapped.unwrap();
    let [video, _] = two();
    let film = |at| {
        let one = std::slice::from_ref(&video);
        on(&put(&gapped, placing(&gapped, one, at, 0)).0, Picture, 0)
    };
    assert_eq!(film(110), [(0, 100), (110, 170), (200, 300)]);
    assert_eq!(
        film(170),
        [(0, 100), (170, 230), (230, 330)],
        "30 are lacking"
    );
}

#[test]
fn several_go_in_together_and_the_first_there_is_at_the_start() {
    let timeline = shots(&[100, 100]);
    let [video, sound] = two();
    let media = [sound.clone(), video.clone(), video.clone()];
    let (then, _) = put(&timeline, placing(&timeline, &media, 100, 0));
    assert_eq!(on(&then, Picture, 0), back_to_back(&[100, 60, 60, 100]));
    // The sound is after them on a row with room for it.
    assert_eq!(on(&then, Sound, 0), on(&then, Picture, 0));
    assert_eq!(on(&then, Sound, 1), [(220, 280)]);

    // The first of all gives the timeline its rate, and there is no gap before it.
    let none = Timeline::default();
    let film = (
        video.0,
        Shape {
            fps: Some(25.0),
            ..video.1
        },
    );
    let (then, clip) = put(&none, placing(&none, &[film], 90, 0));
    assert_eq!(
        (then.fps, clip.start, clip.length),
        (Fps::near(25.0).unwrap(), 0, 50)
    );
    let (_, clip) = put(&none, placing(&none, &[sound], 90, 0));
    assert_eq!(clip.start, 90, "a sound is where it is put");
}

/// Off the film only its own row moves, and what cannot go in between looks for another row.
#[test]
fn off_the_film_a_row_is_opened_unless_that_would_tear_the_film() {
    let timeline = shots(&[100, 100, 100]);
    let logo = Source::Picture("assets/logo.png".into());
    let timeline = row_of(&timeline, &logo, None, &[(10, 60), (60, 90)]);
    let song = Source::Sound(A.into());
    let timeline = row_of(&timeline, &song, None, &[(0, 150), (150, 250)]);
    let [video, sound] = two();
    let film = on(&timeline, Picture, 0);

    let (then, clip) = put(&timeline, placing(&timeline, &[video], 60, 1));
    assert_eq!(on(&then, Picture, 1), [(10, 60), (60, 120), (120, 150)]);
    assert_eq!((on(&then, Picture, 0), clip.start), (film.clone(), 60));
    let sound = [sound];
    let (then, _) = put(&timeline, placing(&timeline, &sound, 150, 1));
    assert_eq!(on(&then, Sound, 1), [(0, 150), (150, 210), (210, 310)]);
    assert_eq!(on(&then, Picture, 0), film);
    // On the row with the film's own sounds.
    let (then, clip) = put(&timeline, placing(&timeline, &sound, 100, 0));
    assert_eq!(
        (on(&then, Picture, 0), on(&then, Sound, 0)),
        (film.clone(), film)
    );
    assert_eq!(
        (then.rows.len(), clip.start),
        (timeline.rows.len() + 1, 100)
    );
}

/// Clips that cross are pushed off each other: the new one is between them.
#[test]
fn what_goes_in_where_two_cross_is_between_them() {
    let timeline = shots(&[100, 100, 100]);
    let changes = edit::trimming(&timeline, shot(0), End::Finish, 120, ten);
    let timeline = timeline.apply(&changes).unwrap();
    assert_eq!(on(&timeline, Picture, 0)[..2], [(0, 120), (100, 200)]);
    let [video, _] = two();
    for at in [100, 110, 115] {
        let one = std::slice::from_ref(&video);
        let (then, clip) = put(&timeline, placing(&timeline, one, at, 0));
        assert_eq!(on(&then, Picture, 0), back_to_back(&[120, 60, 100, 100]));
        assert_eq!(clip.start, 120, "{at}");
    }
}

#[test]
fn what_is_added_is_at_the_cut_the_playhead_is_on_or_after_the_clip_it_is_in() {
    let timeline = shots(&[100, 100]);
    let media = two();
    for (from, goes) in [
        (0, 0),
        (1, 100),
        (99, 100),
        (100, 100),
        (130, 200),
        (400, 200),
    ] {
        let (then, clip) = put(&timeline, adding(&timeline, &media[..1], from));
        assert_eq!(clip.start, goes, "{from}");
        assert!(is_whole(&on(&then, Picture, 0)), "{from}");
    }
    // A sound alone is for beside what is there, and moves nothing.
    let sound = &media[1..];
    let plain = edit::placing(&timeline, sound, 130, 0);
    assert_eq!(adding(&timeline, sound, 130), plain);
}

#[test]
fn copies_go_in_one_after_another_and_their_words_with_them() {
    let timeline = shots(&[100, 50, 80, 100]);
    let timeline = captioned(&timeline, &[(10, 60), (160, 190), (240, 260)]);
    let line = under(&timeline, Picture, 1, 170);
    let copied = Lifted::of(&timeline, &BTreeSet::from([shot(0), shot(2), line]));
    let (then, _) = put(&timeline, pasting(&timeline, &copied, 120));
    let film = back_to_back(&[100, 50, 100, 80, 80, 100]);
    assert_eq!(on(&then, Picture, 0), film);
    assert_eq!(on(&then, Sound, 0), film);
    // The copy of the line is said over the copy of its shot.
    let said = [(10, 60), (260, 290), (340, 370), (420, 440)];
    assert_eq!(on(&then, Picture, 1), said);
    assert_eq!(then.rows.len(), timeline.rows.len());

    // Where nothing of the film is copied they are where the playhead is.
    let copied = Lifted::of(&timeline, &BTreeSet::from([line]));
    let (then, clip) = put(&timeline, pasting(&timeline, &copied, 300));
    assert_eq!(
        (clip.start, on(&then, Picture, 0)),
        (300, on(&timeline, Picture, 0))
    );
}

#[test]
fn a_duplicate_is_right_after_the_last_of_them() {
    let timeline = captioned(&shots(&[100, 50, 80]), &[(110, 230)]);
    let line = under(&timeline, Picture, 1, 120);
    let ids = BTreeSet::from([shot(0), shot(1), line]);
    let (then, clip) = put(&timeline, duplicating(&timeline, &ids));
    let film = back_to_back(&[100, 50, 100, 50, 80]);
    assert_eq!(on(&then, Picture, 0), film);
    assert_eq!(on(&then, Sound, 0), film);
    assert_eq!(clip.start, 150);
}

/// The changes name what is not where it was, and nothing else.
#[test]
fn an_edit_names_what_it_moves() {
    let timeline = captioned(&shots(&[100, 100, 100]), &[(20, 80), (250, 290)]);
    let changes = trimming(&timeline, shot(1), End::Finish, 150, ten);
    let line = under(&timeline, Picture, 1, 260);
    let pairs = [shot(1), shot(2)].map(|id| [id, ClipId(id.0 + 1)]);
    let moved: BTreeSet<ClipId> = pairs.into_iter().flatten().chain([line]).collect();
    assert_eq!(named(&changes), moved);
}

/// Whether a row has no gap from the timeline's start on, and nothing over anything else.
fn is_whole(places: &Places) -> bool {
    let starts = places.iter().map(|p| p.0);
    let ends = [0].into_iter().chain(places.iter().map(|p| p.1));
    starts.zip(ends).all(|(start, end)| start == end)
}

/// **A film with no gap and no overlap has none after any rippled edit**, nor have its own sounds,
/// whatever is on the other rows and whatever came before. Nothing on those comes to be over
/// anything, and only words are cut short or go.
#[test]
fn whatever_is_done_no_row_gets_a_gap_or_an_overlap() {
    for seed in 0..80 {
        let mut dice = Dice(seed * 6871 + 3);
        let lengths: Vec<Frames> = (0..6).map(|_| 20 + dice.roll(80)).collect();
        let mut timeline = shots(&lengths);
        let mut at = 0;
        let lines: Places = (0..12)
            .map(|_| {
                let from = at + dice.roll(20);
                at = from + 5 + dice.roll(40);
                (from, at)
            })
            .collect();
        timeline = captioned(&timeline, &lines);
        timeline = row_of(
            &timeline,
            &Source::Text(Words::new("Title")),
            None,
            &[(50, 120), (200, 260)],
        );
        timeline = dressed(
            &timeline,
            &[(20, 60), (110, 180), (190, 260)],
            &[(0, 90), (90, 200), (200, 290)],
        );
        timeline = marked(&timeline, &[30, 90, 170]);
        for step in 0..60 {
            let ids: Vec<ClipId> = timeline.clips().map(|c| c.id).collect();
            if ids.is_empty() {
                break;
            }
            let id = ids[dice.roll(ids.len() as i64) as usize];
            let end = if dice.roll(2) == 0 {
                End::Start
            } else {
                End::Finish
            };
            let at = dice.roll(timeline.end() + 20);
            let one = BTreeSet::from([id]);
            // Shots, which are a picture and its sound, and the words over them.
            let some = (timeline.clips())
                .filter(|c| (c.link.is_some() || is_held_id(&timeline, c.id)) && dice.roll(8) == 0);
            let some: BTreeSet<ClipId> = some.map(|c| c.id).collect();
            let kind = dice.roll(17);
            let changes = match kind {
                // A hand may put words over words, as it may with the switch off.
                0..=4 if is_held_id(&timeline, id) => continue,
                0..=4 => trimming(&timeline, id, end, at, ten),
                5 | 6 => trimming_to(
                    &timeline,
                    &if step % 2 == 0 { one } else { set(&[]) },
                    end,
                    at,
                    ten,
                ),
                9..=12 if timeline.end() > 1500 => Vec::new(),
                7 | 8 if on(&timeline, Picture, 0).len() > 2 => removing(&timeline, &one),
                7 | 8 => Vec::new(),
                9 => placing(&timeline, &two()[..1], at, 0).0,
                10 => adding(&timeline, &two()[..1], at).0,
                11 => pasting(&timeline, &Lifted::of(&timeline, &some), at).0,
                12 => duplicating(&timeline, &some).0,
                13 if !is_held_id(&timeline, id) => {
                    let by = at - timeline.clip(id).unwrap().start;
                    let shots = on_film(&timeline, &some);
                    moving(&timeline, if shots { &some } else { &one }, id, by, 0)
                }
                14 if at % 3 == 0 => keying(&timeline, id, None, ten, |clip| {
                    clip.key(Knob::Speed, clip.start);
                    let on = at.clamp(clip.start, clip.end() - 1);
                    clip.turn(Knob::Speed, on, [0.4, 2.5][step % 2]);
                }),
                14 => speeding(&timeline, id, [0.5, 0.8, 1.25, 2.0][step % 4], ten),
                15 if !is_held_id(&timeline, id) => stretching(&timeline, id, end, at, ten),
                // Past the end of a row that is not the film a hand says where, with a gap or not.
                _ => {
                    let end = timeline.outward(Sound).get(1).map_or(0, |row| row.end());
                    placing(&timeline, &two()[1..], at.min(end), 1).0
                }
            };
            let said = format!("seed {seed} step {step} kind {kind}: {id:?} {end:?} {at}");
            let then = timeline.apply(&changes);
            let then = then.unwrap_or_else(|fault| panic!("{said}: {fault:?}\n{changes:#?}"));
            for kind in [Picture, Sound] {
                let (was, is) = (on(&timeline, kind, 0), on(&then, kind, 0));
                assert!(is_whole(&is), "{said}, {kind:?}\n{is:?}\nfrom {was:?}");
            }
            for row in &then.rows {
                let mut pairs = row.clips.windows(2);
                let clear = pairs.all(|pair| pair[0].end() <= pair[1].start);
                assert!(clear, "{said}: {:?}", row.clips);
            }
            // What is nobody's and no words is there still, all of it.
            let mut hand = trims(&timeline, &set(&[]), end, at);
            hand.insert(id);
            for id in &held(&timeline) - &timeline.with_links(&hand) {
                if !is_held_id(&timeline, id) {
                    let (was, is) = (timeline.clip(id).unwrap(), then.clip(id));
                    let is = is.unwrap_or_else(|| panic!("{said}: {was:?} is gone"));
                    assert_eq!((was.from, was.length), (is.from, is.length), "{said}");
                }
            }
            timeline = then;
        }
    }
}

/// Where a row cannot make room for a clip that is moved there, it is on another one, beside what
/// is there: a voice among the shots' own sounds, or two clips held from two rows.
#[test]
fn a_clip_with_no_room_where_it_is_moved_to_is_on_another_row() {
    let voice = [(10, 60), (110, 160)];
    let timeline = dressed(&shots(&[100, 100, 100]), &[(20, 60), (150, 180)], &voice);
    let [voices, cutaways] = [Sound, Picture].map(|kind| timeline.outward(kind)[1].id);
    let first = |row: RowId| timeline.row(row).unwrap().clips[0].id;
    let then = |ids: &[ClipId], by, out| {
        let ids: BTreeSet<ClipId> = ids.iter().copied().collect();
        let changes = moving(&timeline, &ids, *ids.first().unwrap(), by, out);
        timeline.apply(&changes).unwrap()
    };
    let clear = |is: &Timeline, id: ClipId, at: Frames| {
        let (row, clip) = is.find(id).unwrap();
        assert_eq!(clip.start, at);
        let mut pairs = row.clips.windows(2);
        assert!(pairs.all(|pair| pair[0].end() <= pair[1].start), "{row:#?}");
        assert_eq!(on(is, Picture, 0), on(&timeline, Picture, 0));
        assert_eq!(on(is, Sound, 0), on(&timeline, Sound, 0));
    };
    clear(&then(&[first(voices)], 60, -1), first(voices), 70);
    let both = then(&[first(voices), first(cutaways)], 80, 0);
    clear(&both, first(voices), 90);
    clear(&both, first(cutaways), 100);
}

/// A copy goes in at the cut nearest to it with what is after that pushed, and what it is of stays
/// on its picture. With no row to make room it is on one of its own.
#[test]
fn a_copy_goes_in_at_a_cut_and_what_it_is_of_stays() {
    let timeline = captioned(&shots(&[100, 60, 80]), &[(10, 40), (170, 200)]);
    let copy = |by, out| {
        let (changes, copies) = copying(&timeline, &BTreeSet::from([shot(0)]), shot(0), by, out);
        let then = timeline.apply(&changes).unwrap();
        (then, copies.get(&shot(0)).copied())
    };
    let (then, id) = copy(105, 0);
    assert_eq!(on(&then, Picture, 0), back_to_back(&[100, 100, 60, 80]));
    assert_eq!(on(&then, Sound, 0), on(&then, Picture, 0));
    assert_eq!(on(&then, Picture, 1), [(10, 40), (270, 300)]);
    let made = then.clip(id.unwrap()).unwrap();
    assert_eq!((made.start, made.from), (100, 1.0));
    assert_ne!(made.link, timeline.clip(shot(0)).unwrap().link);
    // Half over the second of them it is past that.
    let (then, id) = copy(135, 0);
    assert_eq!(on(&then, Picture, 0), back_to_back(&[100, 60, 100, 80]));
    assert_eq!(then.clip(id.unwrap()).unwrap().start, 160);
    // A row out it is where the hand has it.
    let (then, id) = copy(30, 2);
    assert_eq!(on(&then, Picture, 0), on(&timeline, Picture, 0));
    assert_eq!(then.clip(id.unwrap()).unwrap().start, 30);
    assert_eq!(copy(0, 0), (timeline.clone(), None));
}

/// Every two clips of a row that are on together, and for how long.
fn overlaps(timeline: &Timeline) -> HashMap<(ClipId, ClipId), Frames> {
    let rows = timeline.rows.iter();
    let pairs = rows.flat_map(|row| row.clips.windows(2));
    let over = pairs.filter(|pair| pair[0].end() > pair[1].start);
    over.map(|pair| ((pair[0].id, pair[1].id), pair[0].end() - pair[1].start))
        .collect()
}

/// **No clip that is moved comes to be over another**, whichever it is, how many there are and
/// whatever row they are let go of on, but words over words where they are about the film.
#[test]
fn nothing_that_is_moved_lands_on_anything() {
    for seed in 0..150 {
        let mut dice = Dice(seed * 7919 + 11);
        let lengths: Vec<Frames> = (0..5).map(|_| 30 + dice.roll(80)).collect();
        let mut places = |many: usize, apart: i64| -> Places {
            let mut at = 0;
            let place = |_| {
                let from = at + dice.roll(apart) * dice.roll(2);
                at = from + 10 + dice.roll(80);
                (from, at)
            };
            (0..many).map(place).collect()
        };
        let (over, voice, titles) = (places(5, 60), places(6, 60), places(4, 60));
        let mut timeline = dressed(&shots(&lengths), &over, &voice);
        timeline = row_of(&timeline, &Source::Text(Words::new("Title")), None, &titles);
        for step in 0..20 {
            let ids: Vec<ClipId> = timeline.clips().map(|c| c.id).collect();
            let one = |dice: &mut Dice| ids[dice.roll(ids.len() as i64) as usize];
            let grabbed = one(&mut dice);
            let mut hand = BTreeSet::from([grabbed]);
            hand.extend((0..dice.roll(4)).map(|_| one(&mut dice)));
            let (by, out) = (dice.roll(400) - 200, dice.roll(5) as i32 - 2);
            let copy = step % 5 == 4;
            let said = format!("seed {seed} step {step}: {hand:?} of {grabbed:?} {by} {out}");
            let (changes, copies) = if copy {
                copying(&timeline, &hand, grabbed, by, out)
            } else {
                (moving(&timeline, &hand, grabbed, by, out), BTreeMap::new())
            };
            let then = timeline.apply(&changes);
            let then = then.unwrap_or_else(|fault| panic!("{said}: {fault:?}"));
            let more = then.clips().count() - timeline.clips().count();
            assert_eq!(more, copies.len(), "{said}");
            let all = copies.iter().all(|(of, id)| {
                let (of, is) = (timeline.clip(*of).unwrap(), then.clip(*id).unwrap());
                (&of.source, of.from, of.length) == (&is.source, is.from, is.length)
            });
            // One that can go no further back is none.
            let none = changes.is_empty() || !copy;
            assert!(all && (none || copies.len() >= hand.len()), "{said}");
            let (was, words) = (overlaps(&timeline), words(&then));
            for (pair, over) in overlaps(&then) {
                if words.contains(&pair.0) && words.contains(&pair.1) {
                    continue;
                }
                let had = was.get(&pair).copied().unwrap_or(0);
                assert!(over <= had, "{said}: {pair:?} by {over}\n{timeline:#?}");
            }
            timeline = then;
        }
    }
}
