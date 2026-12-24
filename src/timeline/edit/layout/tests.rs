// SPDX-License-Identifier: AGPL-3.0-or-later

use super::super::tests::set;
use super::*;
use crate::timeline::curve::{Curve, Ease, Key};
use crate::timeline::{Row, RowId, Source};

const WIDE: (u32, u32) = (1920, 1080);
const TALL: (u32, u32) = (1080, 1920);

/// Clips each on a row of its own, or on the one before it, by their row, their start and their
/// length, the first row in front. They are called 1, 2, 3 and on.
fn on(frame: (u32, u32), clips: &[(u32, Frames, Frames)]) -> Timeline {
    let empty = Timeline::default();
    let row = |id: u32| Row {
        id: RowId(100 + id),
        ..empty.outward(RowKind::Picture)[0].clone()
    };
    let most = clips.iter().map(|(row, ..)| *row).max().unwrap();
    let rows = (0..=most).map(|id| Change::AddRow {
        row: row(id),
        at: id as usize,
    });
    let puts = clips.iter().enumerate().map(|(i, (row, start, length))| {
        let source = Source::Picture(format!("assets/{i}.png"));
        Change::Put {
            row: RowId(100 + row),
            clip: Clip::new(ClipId(i as u32 + 1), source, *start, *length),
        }
    });
    let changes: Vec<Change> = rows.chain(puts).collect();
    Timeline { frame, ..empty }.apply(&changes).unwrap()
}

fn one(frame: (u32, u32), to: impl FnMut(&mut Clip)) -> Timeline {
    let timeline = on(frame, &[(0, 0, 100)]);
    let changes = setting(&timeline, &set(&[1]), to);
    timeline.apply(&changes).unwrap()
}

/// The pictures of `ids`, all of one size, laid out by the name of a layout.
fn laid(timeline: &Timeline, ids: &[u32], name: &str, size: (u32, u32)) -> Timeline {
    let ids = set(ids);
    let all = layouts(sharing(timeline, &ids), timeline.frame);
    let layout = all.iter().find(|layout| layout.name == name).unwrap();
    let changes = laying(timeline, &ids, layout, 0, |_| size);
    timeline.apply(&changes).unwrap()
}

fn says(timeline: &Timeline, ids: &[u32], size: (u32, u32)) -> Option<(&'static str, u32)> {
    let ids = set(ids);
    let all = layouts(sharing(timeline, &ids), timeline.frame);
    let (i, gap) = layout_of(timeline, &ids, &all, |_| size)?;
    Some((all[i].name, gap))
}

/// [`KNOBS`]' numbers, to four places.
fn numbers(timeline: &Timeline, id: u32) -> [f64; 7] {
    let clip = timeline.clip(ClipId(id)).unwrap();
    KNOBS.map(|knob| (f64::from(clip.knob_at(knob, 0.0)) * 1e4).round() / 1e4)
}

#[test]
fn a_cell_is_the_seven_numbers() {
    // A wide picture across a tall frame is 607.5 tall, and the half is 960: 1.5802 times. It is
    // then 1706.67 wide, of which 1080 are seen, 0.6328, and half of the rest goes from each side.
    let half = laid(&one(TALL, |_| {}), &[1], "Top half", WIDE);
    let cut = 0.1836;
    assert_eq!(numbers(&half, 1), [0.0, 0.5, 1.5802, cut, cut, 0.0, 0.0]);
    let half = laid(&half, &[1], "Bottom half", WIDE);
    assert_eq!(numbers(&half, 1), [0.0, -0.5, 1.5802, cut, cut, 0.0, 0.0]);

    // In a wide frame it is as tall as the frame in the first third, which sees a third of it. The
    // middle of that is 640 pixels left of the frame's, and 540 pixels are 1.
    let third = laid(&one(WIDE, |_| {}), &[1], "Left third", WIDE);
    let cut = 0.3333;
    assert_eq!(numbers(&third, 1), [-1.1852, 0.0, 1.0, cut, cut, 0.0, 0.0]);

    // A third of the frame, 43 pixels in: its middle is 1920 - 43 - 320 = 1557 across and
    // 1080 - 43 - 180 = 857 down, which is 597 to the right of the middle and 317 under it.
    let small = laid(&one(WIDE, |_| {}), &[1], "Small bottom right", WIDE);
    let whole = [1.1056, -0.587, 0.3333, 0.0, 0.0, 0.0, 0.0];
    assert_eq!(numbers(&small, 1), whole);

    // And all of it back as a new clip has it.
    let back = laid(&small, &[1], "Full", WIDE);
    assert!(back.clip(ClipId(1)).unwrap().knobs.is_empty());
}

/// **A cell is covered to its sides and not past them**, to a thousandth of a pixel, which is what
/// the frame is drawn to. Each corner of the cell is turned back onto the picture's own square, and
/// what is there is what the cuts leave.
#[test]
fn a_picture_covers_its_cell_and_no_more() {
    let mut asked = 0;
    // The third has thirds that are not whole pixels.
    for frame in [WIDE, TALL, (1280, 720), (1000, 1000)] {
        for size in [WIDE, TALL, (640, 480), (999, 1001)] {
            for fit in Fit::ALL {
                for (mirror, turn, left) in [
                    (false, 0.0, 0.0),
                    (true, 0.0, 0.4),
                    (false, 0.25, 0.4),
                    (true, -0.25, 0.3),
                    (false, 0.5, 0.2),
                ] {
                    let timeline = one(frame, |clip| {
                        (clip.fit, clip.mirror) = (fit, mirror);
                        clip.set(Knob::Turn, turn);
                        clip.set(Knob::Left, left);
                        clip.set(Knob::Top, left * 0.5);
                    });
                    for layout in &layouts(1, frame)[1..] {
                        for gap in [0, 10] {
                            let changes = laying(&timeline, &set(&[1]), layout, gap, |_| size);
                            let now = timeline.apply(&changes).unwrap();
                            let clip = now.clip(ClipId(1)).unwrap();
                            let cell = layout.cells[0];
                            covers(clip, cell.sides(frame, gap), frame, size);
                            let gap = if cell.parts() { gap } else { 0 };
                            let has = says(&now, &[1], size);
                            assert_eq!(has, Some((layout.name, gap)), "{frame:?} {size:?}");
                            asked += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(asked, 4 * 4 * 4 * 5 * 15 * 2);
}

fn covers(clip: &Clip, sides: [f64; 4], frame: (u32, u32), size: (u32, u32)) {
    let number = |knob| f64::from(clip.knob_at(knob, 0.0));
    let (w, h) = (f64::from(frame.0), f64::from(frame.1));
    let (wide, high) = (f64::from(size.0), f64::from(size.1));
    let times = match clip.fit {
        Fit::Fill => (w / wide).max(h / high),
        Fit::Own => 1.0,
        Fit::Inside => (w / wide).min(h / high),
        Fit::Blurred => panic!("what is behind it would be over the others"),
    } * number(Knob::Scale);
    let [left, right, top, bottom] = sides;
    let turn = number(Knob::Turn) * TAU;
    let (sin, cos) = (turn.sin(), turn.cos());
    let mut over = [f64::INFINITY, f64::NEG_INFINITY].map(|v| [v; 2]);
    for [x, y] in [[left, top], [right, bottom]] {
        // Pixels from the picture's middle, down being more.
        let x = x - f64::midpoint(w, number(Knob::X) * h);
        let y = y - (1.0 - number(Knob::Y)) * h * 0.5;
        let (x, y) = (x * cos - y * sin, x * sin + y * cos);
        let x = if clip.mirror { -x } else { x };
        let at = [x + wide * times * 0.5, y + high * times * 0.5];
        for i in 0..2 {
            over[0][i] = over[0][i].min(at[i]);
            over[1][i] = over[1][i].max(at[i]);
        }
    }
    let cut = [
        (over[0][0], number(Knob::Left) * wide * times),
        (over[0][1], number(Knob::Top) * high * times),
        (over[1][0], (1.0 - number(Knob::Right)) * wide * times),
        (over[1][1], (1.0 - number(Knob::Bottom)) * high * times),
    ];
    for (cell, seen) in cut {
        assert!((cell - seen).abs() < 1e-3, "{cell} is not {seen}: {clip:?}");
    }
}

#[test]
fn what_is_in_the_middle_of_a_picture_stays_there() {
    // With 0.4 cut from the left, what is seen is about 0.7 of the way across. Half of the picture
    // about that is from 0.45 to 0.95.
    let frame = one(WIDE, |clip| clip.set(Knob::Left, 0.4));
    let left = laid(&frame, &[1], "Left half", WIDE);
    // 0.2 of 1920 to the left of the cell's own middle, which is 480 left of the frame's.
    let cuts = [0.45, 0.05, 0.0, 0.0];
    assert_eq!(numbers(&left, 1)[3..], cuts);
    assert_eq!(numbers(&left, 1)[..3], [-1.6, 0.0, 1.0]);
    // And in the other half after that.
    let right = laid(&left, &[1], "Right half", WIDE);
    assert_eq!(numbers(&right, 1)[3..], cuts);
    assert_eq!(numbers(&right, 1)[..3], [0.1778, 0.0, 1.0]);
}

#[test]
fn a_picture_in_a_cell_stands_still_and_upright() {
    let still = one(WIDE, |clip| {
        clip.fit = Fit::Blurred;
        clip.set(Knob::Turn, 0.23);
        clip.set(Knob::Round, 0.5);
    });
    let zoom = setting(&still, &set(&[1]), |clip| {
        let key = |at, value| Key {
            at,
            value,
            ease: Ease::Smooth,
        };
        let keys = Curve::try_from(vec![key(0, 1.0), key(40, 1.2)]).unwrap();
        clip.curves.insert(Knob::Scale, keys);
    });
    let moving = still.apply(&zoom).unwrap();
    assert_eq!(says(&moving, &[1], WIDE), None);
    let half = laid(&moving, &[1], "Left half", WIDE);
    let clip = half.clip(ClipId(1)).unwrap();
    assert!(clip.curves.is_empty());
    assert_eq!(clip.knob_at(Knob::Turn, 0.0), 0.25);
    assert_eq!(
        clip.knob_at(Knob::Round, 0.0),
        0.5,
        "how it looks is its own"
    );
    assert_eq!(clip.fit, Fit::Inside);

    // One nudged by a hand is in none.
    let nudge = setting(&half, &set(&[1]), |clip| clip.turn(Knob::X, 0, 0.3));
    assert_eq!(says(&half.apply(&nudge).unwrap(), &[1], WIDE), None);
}

#[test]
fn as_many_cells_as_rows_that_are_on_together() {
    let count = |clips: &[(u32, Frames, Frames)]| {
        let timeline = on(WIDE, clips);
        let ids: Vec<u32> = (1..=clips.len() as u32).collect();
        sharing(&timeline, &set(&ids))
    };
    assert_eq!(count(&[(0, 0, 50)]), 1);
    // One after the other on a row, and on two rows that are never on together.
    assert_eq!(count(&[(0, 0, 50), (0, 50, 50)]), 1);
    assert_eq!(count(&[(0, 0, 50), (1, 50, 50)]), 1);
    // By a frame.
    assert_eq!(count(&[(0, 0, 51), (1, 50, 50)]), 2);
    // Three of which no more than two are.
    assert_eq!(count(&[(0, 0, 50), (1, 25, 50), (2, 60, 50)]), 1);
    assert_eq!(count(&[(0, 0, 50), (1, 25, 50), (2, 40, 50)]), 3);
    let five = [0, 1, 2, 3, 4].map(|row| (row, 0, 50));
    assert_eq!(count(&five[..4]), 4);
    assert_eq!(count(&five), 1);
}

#[test]
fn clips_are_dealt_out_a_row_at_a_time_from_the_front() {
    // Two on the front row, and one behind both that begins later.
    let timeline = on(TALL, &[(1, 30, 100), (0, 0, 60), (0, 60, 60)]);
    let ids = [1, 2, 3];
    assert_eq!(says(&timeline, &ids, WIDE), Some(("Full", 0)));
    let two = laid(&timeline, &ids, "Top and bottom", WIDE);
    let y = |id| numbers(&two, id)[1];
    assert_eq!([y(1), y(2), y(3)], [-0.5, 0.5, 0.5]);
    assert_eq!(says(&two, &ids, WIDE), Some(("Top and bottom", 0)));
    assert_eq!(says(&two, &[1], WIDE), Some(("Bottom half", 0)));
    let starts = two.clips().map(|c| (c.id.0, c.start, c.length));
    let mut starts: Vec<_> = starts.collect();
    starts.sort_unstable();
    assert_eq!(starts, [(1, 30, 100), (2, 0, 60), (3, 60, 60)]);

    // The way that suits the frame comes first.
    let names = |count, frame| -> Vec<&str> {
        let all = layouts(count, frame).into_iter();
        all.map(|layout| layout.name).collect()
    };
    assert_eq!(names(2, TALL), ["Full", "Top and bottom", "Side by side"]);
    assert_eq!(names(2, WIDE), ["Full", "Side by side", "Top and bottom"]);
    assert_eq!(names(3, TALL), ["Full", "Three down", "One large"]);
    assert_eq!(names(3, WIDE), ["Full", "Three across", "One large"]);
    assert_eq!(names(4, TALL), ["Full", "Grid"]);
}

#[test]
fn a_gap_is_between_cells_and_not_round_them() {
    let third = |i| part((i, 3), (0, 1)).sides(WIDE, 20);
    assert_eq!(third(0), [0.0, 630.0, 0.0, 1080.0]);
    assert_eq!(third(1), [650.0, 1270.0, 0.0, 1080.0]);
    assert_eq!(third(2), [1290.0, 1920.0, 0.0, 1080.0]);

    let ids = [1, 2, 3];
    let timeline = on(WIDE, &[(0, 0, 50), (1, 0, 50), (2, 0, 50)]);
    let large = laid(&timeline, &ids, "One large", TALL);
    let changes = gapping(&large, &set(&ids), 12, |_| TALL);
    let apart = large.apply(&changes).unwrap();
    assert_eq!(says(&apart, &ids, TALL), Some(("One large", 12)));
    let clip = apart.clip(ClipId(2)).unwrap();
    covers(clip, [966.0, 1920.0, 0.0, 534.0], WIDE, TALL);
    // Back to none is where it was.
    let changes = gapping(&apart, &set(&ids), 0, |_| TALL);
    let back = apart.apply(&changes).unwrap();
    assert_eq!(says(&back, &ids, TALL), Some(("One large", 0)));
    assert_eq!(
        [1, 2, 3].map(|id| numbers(&back, id)),
        [1, 2, 3].map(|id| numbers(&large, id))
    );
}

/// A picture that is a cell's own shape and size is in it as a new clip is, and is still counted.
#[test]
fn a_new_clip_can_be_in_its_cell_already() {
    let timeline = on(WIDE, &[(0, 0, 50), (1, 0, 50), (2, 0, 50)]);
    let across = laid(&timeline, &[1, 2, 3], "Three across", (640, 1080));
    assert!(across.clip(ClipId(2)).unwrap().knobs.is_empty());
    let has = says(&across, &[1, 2, 3], (640, 1080));
    assert_eq!(has, Some(("Three across", 0)));
    let changes = gapping(&across, &set(&[1, 2, 3]), 8, |_| (640, 1080));
    let apart = across.apply(&changes).unwrap();
    let has = says(&apart, &[1, 2, 3], (640, 1080));
    assert_eq!(has, Some(("Three across", 8)));
}
