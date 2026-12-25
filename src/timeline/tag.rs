// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a tag of a timeline is of: a row, some of its clips, the layers under the patch it goes
//! into, or all of it. A tag takes that into the patches (`nodes::tag`).

use super::{Clip, ClipId, Row, RowId, RowKind, Timeline};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Of {
    /// Whatever is on this row and is not off. The row itself can be.
    Row(RowId),
    /// These clips, on whichever rows they are and off or not: one, and every clip made from it.
    /// Some or all may be gone, and one that is made from those again is another of them.
    Clips(BTreeSet<ClipId>),
    /// What the film has under the clip of the patch it goes into, wherever that clip is now, as it
    /// is seen through the clip's box ([`Laid::through`](super::Laid::through)).
    Under,
    /// The film: every picture that is on, of the rows that are.
    All,
}

/// Whether a film has this clip, on this row, in it: it is on, of a row that is, or it is in one of
/// `tags`, which go into patches.
pub fn seen(tags: &[&Of], row: &Row, clip: &Clip) -> bool {
    !row.off && !clip.off || tags.iter().any(|of| of.holds(row, clip))
}

impl Of {
    pub fn clip(id: ClipId) -> Self {
        Self::Clips(BTreeSet::from([id]))
    }

    /// Whether this clip, on this row, is seen or heard in it. Of the layers under a patch that is
    /// every one the film has, as it is of all: which of them are under it is for the frame to say.
    pub fn holds(&self, row: &Row, clip: &Clip) -> bool {
        match self {
            Self::Row(id) => row.id == *id && !clip.off,
            Self::Clips(ids) => ids.contains(&clip.id),
            Self::Under | Self::All => row.kind == RowKind::Picture && !row.off && !clip.off,
        }
    }

    /// Whether what it is of is seen or heard. `None` where it is of nothing on this timeline, or
    /// of some of each.
    pub fn kind(&self, timeline: &Timeline) -> Option<RowKind> {
        match self {
            Self::Under | Self::All => Some(RowKind::Picture),
            Self::Row(id) => Some(timeline.row(*id)?.kind),
            Self::Clips(ids) => {
                let mut kinds = ids.iter().map(|id| Some(timeline.find(*id)?.0.kind));
                let first = kinds.next()??;
                kinds.all(|kind| kind == Some(first)).then_some(first)
            }
        }
    }

    /// Whether this is a row that the timeline has not.
    pub fn is_gone(&self, timeline: &Timeline) -> bool {
        matches!(self, Self::Row(id) if timeline.row(*id).is_none())
    }

    /// Whether this is what somebody means who asks for a tag of `of`: of the same row, or of a
    /// clip and of what was made from it. A clip is named before any that is made from it. The layers
    /// under one patch are not those under another, so each cable of them has a tag of its own.
    pub fn answers(&self, of: &Self) -> bool {
        match (self, of) {
            (Self::Clips(all), Self::Clips(some)) => {
                all.first() == some.first() && some.is_subset(all)
            }
            (Self::Under, Self::Under) => false,
            _ => self == of,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::Source;
    use crate::timeline::edit::Change;

    fn clips(ids: &[u32]) -> Of {
        Of::Clips(ids.iter().copied().map(ClipId).collect())
    }

    /// What is under a patch is what the film has: nothing that is off, and no sound. It is seen, and
    /// no two are the same.
    #[test]
    fn the_layers_under_a_patch_are_the_films() {
        let mut film = film();
        let held = |film: &Timeline| {
            let rows = film.rows.iter();
            let clips = rows.flat_map(|row| row.clips.iter().map(move |clip| (row, clip)));
            let held = clips.filter(|(row, clip)| Of::Under.holds(row, clip));
            held.map(|(_, clip)| clip.id.0).collect::<Vec<_>>()
        };
        assert_eq!(held(&film), [10, 11]);
        assert_eq!(Of::Under.kind(&film), Some(RowKind::Picture));
        assert!(!Of::Under.answers(&Of::Under));
        let at = film.rows.iter().position(|row| row.clips.len() == 2);
        film.rows[at.unwrap()].clips[0].off = true;
        assert_eq!(held(&film), [11]);
        film.rows[at.unwrap()].off = true;
        assert!(held(&film).is_empty());
    }

    /// Two pictures and a sound.
    fn film() -> Timeline {
        let mut timeline = Timeline::default();
        let row = |kind| {
            timeline
                .rows
                .iter()
                .find(|row| row.kind == kind)
                .unwrap()
                .id
        };
        let (seen, heard) = (row(RowKind::Picture), row(RowKind::Sound));
        let video = Source::Video("a.mp4".into());
        let sound = Source::Sound("a.mp4".into());
        timeline = timeline
            .apply(
                &[
                    (seen, 10, &video, 0),
                    (seen, 11, &video, 50),
                    (heard, 12, &sound, 0),
                ]
                .map(|(row, id, source, at)| Change::Put {
                    row,
                    clip: Clip::new(ClipId(id), source.clone(), at, 50),
                }),
            )
            .unwrap();
        timeline
    }

    #[test]
    fn it_is_seen_or_heard_and_not_both() {
        let film = film();
        assert_eq!(clips(&[10, 11]).kind(&film), Some(RowKind::Picture));
        assert_eq!(clips(&[12]).kind(&film), Some(RowKind::Sound));
        assert_eq!(clips(&[10, 12]).kind(&film), None);
        assert_eq!(clips(&[10, 99]).kind(&film), None);
        assert_eq!(clips(&[]).kind(&film), None);
        for row in &film.rows {
            assert_eq!(Of::Row(row.id).kind(&film), Some(row.kind));
        }
        assert_eq!(Of::Row(RowId(99)).kind(&film), None);
    }

    /// What is off is out of the film: a clip that is stays in a tag of its own, and a row in its.
    #[test]
    fn a_clip_that_is_off_is_in_its_own_tag_and_not_in_its_rows() {
        let mut film = film();
        let at = film.rows.iter().position(|row| row.clips.len() == 2);
        let row = &mut film.rows[at.unwrap()];
        row.off = true;
        row.clips[1].off = true;
        let held = |of: Of| {
            let held = row.clips.iter().filter(|clip| of.holds(row, clip));
            held.map(|clip| clip.id.0).collect::<Vec<_>>()
        };
        assert_eq!(held(Of::Row(row.id)), [10]);
        assert_eq!(held(clips(&[10, 11])), [10, 11]);
        assert_eq!(held(clips(&[11])), [11]);
        assert!(held(Of::Row(RowId(99))).is_empty());
    }

    #[test]
    fn a_row_can_be_gone_and_a_clip_can_come_back() {
        let film = film();
        assert!(Of::Row(RowId(99)).is_gone(&film));
        assert!(!Of::Row(film.rows[0].id).is_gone(&film));
        assert!(!clips(&[99]).is_gone(&film));
    }

    #[test]
    fn a_clip_answers_with_what_was_made_from_it() {
        let cut = clips(&[10, 11]);
        assert!(cut.answers(&clips(&[10])));
        assert!(!cut.answers(&clips(&[11])), "the part has a tag of its own");
        assert!(cut.answers(&cut) && !cut.answers(&clips(&[10, 12])));
        assert!(!cut.answers(&Of::Row(RowId(1))));
        assert!(Of::Row(RowId(1)).answers(&Of::Row(RowId(1))));
        assert!(!Of::Row(RowId(1)).answers(&Of::Row(RowId(2))));
    }
}
