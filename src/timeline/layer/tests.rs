// SPDX-License-Identifier: AGPL-3.0-or-later

//! At 30 frames a second a still is 150 frames.

use super::*;
use crate::timeline::words::{Style, Words};

const BACK: RowId = RowId(1);
const FRONT: RowId = RowId(3);
const SAID: RowId = RowId(4);

fn own() -> Source {
    Source::Output(crate::graph::NodeId(7))
}

/// These clips on a row, each from its first frame to its last.
fn row(id: RowId, first: u32, clips: &[(Frames, Frames)]) -> Row {
    let mut row = Row::new(id, RowKind::Picture);
    let at = clips.iter().zip(first..);
    row.clips = at
        .map(|((start, end), id)| {
            let source = Source::Text(Words::new("a"));
            Clip::new(ClipId(id), source, *start, end - start)
        })
        .collect();
    row
}

/// Two rows, front first, and a row of captions over them where there are any.
fn timeline(back: &[(Frames, Frames)], front: &[(Frames, Frames)], said: bool) -> Timeline {
    let mut changes: Vec<Change> = Timeline::default()
        .rows
        .iter()
        .map(|row| Change::RemoveRow(row.id))
        .collect();
    let mut add = |row, at| changes.push(Change::AddRow { row, at });
    if said {
        let mut row = row(SAID, 30, &[(0, 1000)]);
        row.captions = Some(Style::default());
        add(row, 0);
    }
    add(row(FRONT, 20, front), usize::MAX);
    add(row(BACK, 10, back), usize::MAX);
    Timeline::default().apply(&changes).unwrap()
}

/// Which row it went to, front first, how many rows there are then, and its frames.
fn put(
    timeline: &Timeline,
    clicked: Option<RowId>,
    at: Frames,
) -> (usize, usize, (Frames, Frames)) {
    let (changes, id) = covering(timeline, Beneath { clicked, at }, own());
    let then = timeline.apply(&changes).unwrap();
    let place = then
        .rows
        .iter()
        .position(|r| r.clips.iter().any(|c| c.id == id));
    let clip = then.clip(id).unwrap();
    assert_eq!(clip.source, own());
    (place.unwrap(), then.rows.len(), (clip.start, clip.end()))
}

#[test]
fn it_goes_on_the_row_clicked_where_there_is_something_under_it() {
    let t = timeline(&[(0, 300)], &[], false);
    assert_eq!(put(&t, Some(FRONT), 20), (0, 2, (20, 170)));
    // With no room there for five seconds, on a row of its own in front of that one.
    let t = timeline(&[(0, 300)], &[(100, 200)], false);
    assert_eq!(put(&t, Some(FRONT), 20), (0, 3, (20, 170)));
}

#[test]
fn with_nothing_under_the_row_clicked_it_goes_in_front() {
    // The row at the back is empty there, and what is seen is on the one in front.
    let t = timeline(&[(0, 50)], &[(60, 400)], false);
    assert_eq!(put(&t, Some(BACK), 100), (0, 3, (100, 250)));
    let t = timeline(&[(0, 50)], &[], false);
    assert_eq!(put(&t, Some(BACK), 100), (0, 2, (100, 250)));
    assert_eq!(put(&t, None, 100), (0, 2, (100, 250)));
}

#[test]
fn it_is_as_long_as_the_range_there_is() {
    let t = timeline(&[(0, 300)], &[], false);
    let t = t.apply(&[Change::Range(Some((30, 90)))]).unwrap();
    assert_eq!(put(&t, Some(FRONT), 200), (0, 2, (30, 90)));
}

#[test]
fn it_does_not_make_the_film_longer() {
    let t = timeline(&[(0, 90)], &[], false);
    assert_eq!(put(&t, None, 20), (0, 2, (20, 90)));
}

#[test]
fn it_goes_behind_the_captions() {
    let t = timeline(&[(0, 300)], &[], true);
    assert_eq!(put(&t, Some(SAID), 20), (1, 3, (20, 170)));
    let t = timeline(&[(0, 300)], &[(100, 200)], true);
    assert_eq!(put(&t, Some(SAID), 20), (1, 4, (20, 170)));
}

/// A timeline with no picture row at all gets one, over its sounds.
#[test]
fn it_makes_the_first_row() {
    let t = timeline(&[], &[], false);
    let bare = t.apply(&[Change::RemoveRow(FRONT), Change::RemoveRow(BACK)]);
    assert_eq!(put(&bare.unwrap(), None, 0), (0, 1, (0, 150)));
}
