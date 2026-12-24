// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where a clip goes that changes what is beneath it.

use super::edit::{Change, STILL};
use super::{Clip, ClipId, Frames, Row, RowId, RowKind, Source, Timeline};

/// What a clip is to change: all there is beneath a row, from a frame on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Beneath {
    /// The row clicked, where one was.
    pub clicked: Option<RowId>,
    pub at: Frames,
}

/// `source` over what is beneath the row `clicked`, from `at` for as long as a still is, or for
/// the range there is. It ends where the last clip does at the latest, so a film is no longer for
/// having something done to it.
///
/// It goes on that row where there is something under it to change, and on the front one
/// otherwise, which nothing is in front of. Where the row has no room it goes on a new one just
/// in front. It is behind any captions that were clicked: an effect on the pictures leaves the
/// words over them to be read. A row that is locked has no room.
pub fn covering(
    timeline: &Timeline,
    Beneath { clicked, at }: Beneath,
    source: Source,
) -> (Vec<Change>, ClipId) {
    let at = at.max(0);
    let still = timeline.fps.frames(STILL).floor() as Frames;
    let mut end = at + still.max(1);
    if timeline.end() > at {
        end = end.min(timeline.end());
    }
    let (start, end) = timeline.range.unwrap_or((at, end));
    let id = ClipId(timeline.next());
    let clip = Clip::new(id, source, start, end - start);

    let there = |row: &&Row| row.clips.iter().any(|c| c.start < end && start < c.end());
    let rows = timeline.outward(RowKind::Picture);
    let level = clicked.and_then(|id| rows.iter().position(|row| row.id == id));
    let own = |row: &&&Row| row.captions.is_none();
    let level = level
        .map(|level| {
            rows[..=level]
                .iter()
                .rposition(|row| own(&row))
                .unwrap_or(0)
        })
        .filter(|level| rows[..*level].iter().any(&there))
        .or_else(|| rows.iter().rposition(|row| own(&row)));
    let behind = level.and_then(|level| rows.get(level));
    if let Some(row) = behind.filter(|row| own(row) && !row.locked && !there(row)) {
        return (vec![Change::Put { row: row.id, clip }], id);
    }
    // Pictures are listed front first, so one in front of a row takes its place.
    let at = behind.and_then(|behind| timeline.rows.iter().position(|row| row.id == behind.id));
    let row = Row::new(RowId(id.0 + 1), RowKind::Picture);
    let row_id = row.id;
    let at = at.unwrap_or(rows.len());
    let put = Change::Put { row: row_id, clip };
    (vec![Change::AddRow { row, at }, put], id)
}

#[cfg(test)]
mod tests;
