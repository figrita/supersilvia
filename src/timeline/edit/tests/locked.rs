// SPDX-License-Identifier: AGPL-3.0-or-later

//! Rows that are locked: nothing on one is changed or goes along, whatever is done beside it.

use super::*;
use crate::timeline::layer::{Beneath, covering};
use crate::timeline::wave::Wave;
use crate::timeline::words::{Caption, Style, captioning, framing, saying};
use std::sync::Arc;

/// Four shots with their own sounds, titles and a cutaway over them, captions, and a voice and a
/// song under them.
fn film() -> Timeline {
    let media = [(); 4].map(|()| video(3.0, true));
    let mut timeline = Timeline::default();
    timeline = timeline.apply(&placing(&timeline, &media, 0, 0).0).unwrap();
    let put = |timeline: &Timeline, source: Source, at: Frames, long: f64, level: usize| {
        let shape = Shape {
            seconds: Some(long),
            ..Shape::default()
        };
        let media = [(source, shape)];
        let changes = placing(timeline, &media, at, level).0;
        timeline.apply(&changes).unwrap()
    };
    for (at, long) in [(20, 1.0), (50, 1.5), (200, 2.0)] {
        timeline = put(&timeline, Source::Video("assets/b.mp4".into()), at, long, 1);
        timeline = put(
            &timeline,
            Source::Sound("assets/voice.wav".into()),
            at,
            long,
            1,
        );
    }
    timeline = put(&timeline, Source::Text(Words::new("Title")), 100, 1.0, 2);
    timeline = put(
        &timeline,
        Source::Sound("assets/song.wav".into()),
        0,
        9.0,
        2,
    );
    let lines = [(0.5, 1.5), (3.0, 5.0), (6.0, 7.0)].map(|(from, to)| Caption {
        from,
        to,
        text: "line".into(),
    });
    timeline.apply(&captioning(&timeline, &lines).0).unwrap()
}

/// Somebody who says half a second and is quiet for a whole one, again and again.
fn talk() -> Arc<Wave> {
    let of = |at: usize| if at % 150 < 50 { (60, -20) } else { (1, -45) };
    Arc::new(Wave {
        rate: 100.0,
        peaks: (0..1500).map(|at| (-of(at).0, of(at).0)).collect(),
        levels: (0..1500).map(|at| of(at).1).collect(),
        ..Wave::default()
    })
}

fn locking(timeline: &Timeline, id: RowId) -> Timeline {
    timeline.apply(&[Change::Lock(id, true)]).unwrap()
}

/// Everything there is that a hand can do to a timeline at `at`, or to these clips of it.
fn everything(
    timeline: &Timeline,
    (ids, id, end): (&BTreeSet<ClipId>, ClipId, End),
    (at, by, out): (Frames, Frames, i32),
) -> Vec<(&'static str, Vec<Change>)> {
    let row = timeline.find(id).map_or(RowId(1), |(row, _)| row.id);
    let next = timeline.find(id).and_then(|(row, clip)| {
        let mut later = row.clips.iter().filter(|c| c.start > clip.start);
        Some(later.next()?.id)
    });
    let cut = (id, next.unwrap_or(id));
    let level = out.unsigned_abs() as usize;
    let lifted = Lifted::of(timeline, ids);
    let new = [video(1.0, true)];
    let (still, shape) = (Source::Picture("assets/still.png".into()), Shape::default());
    let beats: Vec<Frames> = (0..40).map(|beat| beat * 15).collect();
    let of = |rippling| Paces {
        ids,
        head: at,
        keys: Keys::Follow,
        rippling,
    };
    let paced = |rippling| pacing_all(timeline, of(rippling), ten, |clip, _| clip.speed = 1.5);
    let ramped = |rippling| ramping(timeline, of(rippling), Ramp::SlowMiddle, ten);
    let long = |rippling| lasting(timeline, ids, |_| by.abs() + 1, rippling, ten).0;
    let all = |then: &Timeline| ripple::between(timeline, then);
    let first = |frozen: Option<(Vec<Change>, ClipId)>| frozen.map_or(Vec::new(), |f| f.0);
    let said = saying(timeline, row, at, "more").filter(|_| {
        let row = timeline.row(row);
        row.is_some_and(|row| row.captions.is_some())
    });
    let over = Beneath {
        clicked: Some(row),
        at,
    };
    let voice = Source::Sound("assets/me.wav".into());
    let heard = |_: &Source| Some(talk());
    let tight = |rippling| unpausing(timeline, ids, rippling, heard).changes;
    vec![
        ("place", placing(timeline, &new, at, level).0),
        ("move", moving(timeline, ids, id, by, out)),
        ("copy", copying(timeline, ids, id, by, out).0),
        ("trim", trimming(timeline, id, end, at, ten)),
        ("trim alone", trimming_alone(timeline, id, end, at, ten)),
        ("stretch", stretching(timeline, id, end, at, ten)),
        ("slip", slipping(timeline, id, 0.3, ten)),
        ("cut", cutting(timeline, ids, at)),
        ("cut all", cutting(timeline, &BTreeSet::new(), at)),
        ("take", removing(timeline, ids)),
        ("paste", lifted.pasted(timeline, at).0),
        ("fade", fading(timeline, id, end, 9)),
        ("link", linking(timeline, ids)),
        ("unlink", unlinking(timeline, ids)),
        ("close", closing(timeline, row, at)),
        ("extract", extracting(timeline, ids)),
        ("freeze", first(freezing(timeline, id, at))),
        ("nudge", nudging(timeline, ids, by)),
        ("replace", replacing(timeline, id, &still, shape)),
        ("roll", rolling(timeline, cut, by, ten)),
        ("roll alone", rolling_alone(timeline, cut, by, ten)),
        ("trim to", trimming_to(timeline, ids, end, at)),
        ("off", turning_off(timeline, ids)),
        ("end", ending(timeline, ids)),
        ("cross", crossing(timeline, timeline, ids, |_| 12, ten)),
        ("beat", beating(timeline, ids, &beats, 2, ten)),
        ("dress", dressing(timeline, ids, &lifted)),
        ("voice", voicing(timeline, voice, (at, 40), 0.0).0),
        ("cover", covering(timeline, over, still.clone()).0),
        ("say", said.map(|(change, _)| change).into_iter().collect()),
        ("frame", framing(timeline, (1080, 1920))),
        ("level", leveling(timeline, ids, heard)),
        ("dip", dipping(timeline, ids, heard)),
        ("pauses", tight(false)),
        ("ripple pauses", tight(true)),
        ("speed", all(&paced(false))),
        ("ramp", all(&ramped(false))),
        ("last", all(&long(false))),
        ("ripple speed", all(&paced(true))),
        ("ripple ramp", all(&ramped(true))),
        ("ripple last", all(&long(true))),
        ("ripple place", ripple::placing(timeline, &new, at, level).0),
        ("ripple add", ripple::adding(timeline, &new, at).0),
        ("ripple move", ripple::moving(timeline, ids, id, by, out)),
        ("ripple copy", ripple::copying(timeline, ids, id, by, out).0),
        ("ripple trim", ripple::trimming(timeline, id, end, at, ten)),
        (
            "ripple stretch",
            ripple::stretching(timeline, id, end, at, ten),
        ),
        ("ripple take", ripple::removing(timeline, ids)),
        ("ripple paste", ripple::pasting(timeline, &lifted, at).0),
        ("ripple duplicate", ripple::duplicating(timeline, ids).0),
        ("ripple close", ripple::closing(timeline, row, at)),
        ("ripple freeze", first(ripple::freezing(timeline, id, at))),
        (
            "ripple replace",
            ripple::replacing(timeline, id, &still, shape),
        ),
        (
            "ripple trim to",
            ripple::trimming_to(timeline, ids, end, at, ten),
        ),
        (
            "ripple trim all to",
            ripple::trimming_to(timeline, &BTreeSet::new(), end, at, ten),
        ),
    ]
}

/// **Nothing on a locked row changes, whatever is done**: it holds what it held, in every edit
/// there is, of clips on it, linked to one of them or beside it. And no edit is refused for it.
#[test]
fn whatever_is_done_what_is_on_a_locked_row_stays() {
    let whole = film();
    let rows: Vec<RowId> = whole.rows.iter().map(|row| row.id).collect();
    let mut done: BTreeMap<&str, usize> = BTreeMap::new();
    for seed in 0..40 {
        let mut dice = Dice(seed * 6271 + 5);
        let mut timeline = whole.clone();
        for row in &rows {
            if dice.roll(3) == 0 {
                timeline = locking(&timeline, *row);
            }
        }
        for step in 0..12 {
            let ids: Vec<ClipId> = timeline.clips().map(|c| c.id).collect();
            let one = |dice: &mut Dice| ids[dice.roll(ids.len() as i64) as usize];
            let id = one(&mut dice);
            let mut some = BTreeSet::from([id]);
            some.extend((0..dice.roll(3)).map(|_| one(&mut dice)));
            let end = [End::Start, End::Finish][dice.roll(2) as usize];
            let at = dice.roll(timeline.end() + 20);
            let (by, out) = (dice.roll(200) - 100, dice.roll(5) as i32 - 2);
            let mut thens = Vec::new();
            for (name, changes) in everything(&timeline, (&some, id, end), (at, by, out)) {
                let said = format!("seed {seed} step {step}, {name}: {some:?} {id:?} {at} {by}");
                let then = timeline.apply(&changes);
                let then = then.unwrap_or_else(|fault| panic!("{said}: {fault:?}\n{changes:#?}"));
                for row in timeline.rows.iter().filter(|row| row.locked) {
                    assert_eq!(then.row(row.id), Some(row), "{said}");
                }
                if then != timeline {
                    *done.entry(name).or_default() += 1;
                    thens.push(then);
                }
            }
            let next = dice.roll(thens.len() as i64) as usize;
            timeline = thens.swap_remove(next);
            if timeline.clips().count() > 60 {
                break;
            }
        }
    }
    // Each of them did something beside one.
    let all = everything(&whole, (&set(&[]), ClipId(0), End::Start), (0, 0, 0));
    for (name, _) in all {
        assert!(done.contains_key(name), "{name} did nothing: {done:?}");
    }
}

/// A picture goes where a hand puts it while its sound stays on its locked row, and a new clip goes
/// past one.
#[test]
fn a_clip_goes_without_what_is_linked_to_it_on_a_locked_row() {
    let timeline = film();
    let sounds_row = timeline.outward(RowKind::Sound)[0].id;
    let shots = timeline.outward(RowKind::Picture)[0].clips.clone();
    let last = shots[3].id;
    let locked = locking(&timeline, sounds_row);
    let was = sounds(&locked)[0].clone();
    let moved = moving(&locked, &BTreeSet::from([last]), last, 100, 0);
    let then = locked.apply(&moved).unwrap();
    assert_eq!(then.clip(last).unwrap().start, shots[3].start + 100);
    assert_eq!(sounds(&then)[0], was);
    let taken = locked.apply(&removing(&locked, &BTreeSet::from([last])));
    assert_eq!(sounds(&taken.unwrap())[0], was);

    // On the first row out that is open and has the room.
    let film = timeline.outward(RowKind::Picture)[0].id;
    let locked = locking(&timeline, film);
    let end = places(&locked)[0].last().unwrap().1;
    for at in [0, end + 50] {
        let (changes, ids) = placing(&locked, &[video(1.0, false)], at, 0);
        let then = locked.apply(&changes).unwrap();
        let level = then.outward(RowKind::Picture).iter().position(|row| {
            let mut clips = row.clips.iter();
            clips.any(|c| c.id == ids[0])
        });
        assert_eq!(level, Some(if at == 0 { 2 } else { 1 }), "{at}");
    }
}

/// With the film locked another row is not the film in its place: an edit there takes along what
/// follows on from it, and nothing past a gap.
#[test]
fn with_the_film_locked_nothing_else_is_the_film() {
    let timeline = film();
    let row = timeline.outward(RowKind::Picture)[0].id;
    let locked = locking(&timeline, row);
    let cutaway = locked.outward(RowKind::Picture)[1].clips[0].id;
    let before = places(&locked)[1].clone();
    let changes = ripple::removing(&locked, &BTreeSet::from([cutaway]));
    let then = locked.apply(&changes).unwrap();
    // It ended where the second began, which comes up, and the third is past a gap.
    let (first, second) = (before[0], before[1]);
    let came = first.1 - first.0;
    let came = if first.1 == second.0 { came } else { 0 };
    let want = [(second.0 - came, second.1 - came), before[2]];
    assert_eq!(places(&then)[1], want);
}

/// A cut of a chosen clip that is locked is not a cut of all the others.
#[test]
fn a_locked_clip_that_is_chosen_is_what_a_key_is_for() {
    let timeline = film();
    let row = timeline.outward(RowKind::Picture)[0];
    let (row, chosen) = (row.id, BTreeSet::from([row.clips[0].id]));
    let song = timeline.outward(RowKind::Sound)[2].id;
    let locked = [row, timeline.outward(RowKind::Sound)[0].id, song];
    let locked = locked.iter().fold(timeline, |t, row| locking(&t, *row));
    assert!(cutting(&locked, &chosen, 30).is_empty());
    assert!(trimming_to(&locked, &chosen, End::Start, 30).is_empty());
    assert!(ripple::trimming_to(&locked, &chosen, End::Start, 30, ten).is_empty());
    assert!(!cutting(&locked, &BTreeSet::new(), 30).is_empty());
}

/// The timeline takes no change to a locked row, comes back from its file with it, and is as it was
/// once it is open again.
#[test]
fn a_locked_row_takes_no_change() {
    let timeline = film();
    let row = timeline.outward(RowKind::Picture)[0].clone();
    let locked = locking(&timeline, row.id);
    let clip = row.clips[0].clone();
    let other = timeline.outward(RowKind::Picture)[1].id;
    let refused = [
        Change::Put {
            row: row.id,
            clip: clip.clone(),
        },
        Change::Put {
            row: other,
            clip: clip.clone(),
        },
        Change::Take(clip.id),
        Change::RemoveRow(row.id),
        Change::Captions(row.id, Some(Style::captions())),
    ];
    for change in refused {
        let then = locked.apply(std::slice::from_ref(&change));
        assert_eq!(then, Err(Fault::Locked(row.id)), "{change:?}");
    }
    let named = Change::SetRow {
        id: row.id,
        name: "Film".into(),
        off: true,
    };
    let named = locked.apply(&[named]).unwrap();
    assert!(named.row(row.id).unwrap().off);
    let text = serde_json::to_string(&named).unwrap();
    assert_eq!(serde_json::from_str::<Timeline>(&text).unwrap(), named);
    let open = locked.apply(&[Change::Lock(row.id, false)]).unwrap();
    assert_eq!(open, timeline);
}
