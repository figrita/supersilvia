// SPDX-License-Identifier: AGPL-3.0-or-later

use super::super::linking;
use super::super::tests::{Dice, places, set, ten};
use super::*;
use crate::timeline::Mark;
use crate::timeline::words::{Style, Words};
use RowKind::{Picture, Sound};

type Places = Vec<(Frames, Frames)>;

const A: &str = "assets/a.mp4";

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

    // The third shot's sound is on a row of its own, after one that is nobody's: 30 frames of room.
    let row = RowId(timeline.next());
    let mut other = Row::new(row, Sound);
    other.clips = vec![Clip::new(
        ClipId(row.0 + 1),
        Source::Sound(A.into()),
        0,
        170,
    )];
    let sound = timeline.clip(ClipId(shot(2).0 + 1)).unwrap().clone();
    let changes = [
        Change::AddRow { row: other, at: 9 },
        Change::Put { row, clip: sound },
    ];
    let timeline = timeline.apply(&changes).unwrap();
    assert_eq!(to(&timeline, End::Finish, 110), (100, 170));
    // Later, there is nothing in its way.
    assert_eq!(to(&timeline, End::Finish, 250), (100, 250));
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
fn a_title_finds_its_place_beside_what_stays() {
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
    // They would be at 180 and 210, and the logo is there up to 220.
    assert_eq!(
        to(End::Finish, 150),
        [(110, 170), (180, 220), (220, 250), (250, 280)][..].to_vec()
    );
    // Later, all of them have room.
    assert_eq!(
        to(End::Finish, 230),
        [(110, 170), (180, 220), (260, 290), (290, 320)]
    );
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

/// **A film with no gap and no overlap has none after any rippled edit**, nor have its sounds or
/// the songs under it, whatever is on the other rows and whatever came before.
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
        timeline = row_of(
            &timeline,
            &Source::Sound(A.into()),
            None,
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
            let kind = dice.roll(9);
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
                _ if timeline.clips().count() > 4 => removing(&timeline, &one),
                _ => Vec::new(),
            };
            let said = format!("seed {seed} step {step} kind {kind}: {id:?} {end:?} {at}");
            let then = timeline.apply(&changes);
            let then = then.unwrap_or_else(|fault| panic!("{said}: {fault:?}\n{changes:#?}"));
            for (kind, level) in [(Picture, 0), (Sound, 0), (Sound, 1)] {
                let there = on(&then, kind, level);
                assert!(
                    is_whole(&there),
                    "{said}\n{there:?}\nfrom {:?}",
                    on(&timeline, kind, level)
                );
            }
            for level in [1, 2] {
                let words = on(&then, Picture, level);
                let clear = words.windows(2).all(|pair| pair[0].1 <= pair[1].0);
                assert!(clear, "{said}: {words:?}");
            }
            timeline = then;
        }
    }
}
