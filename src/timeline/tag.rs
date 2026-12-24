// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a tag of a timeline is of: a row, or some of its clips. A tag takes that into the
//! patches (`nodes::tag`).

use super::{Clip, ClipId, Row, RowId, RowKind, Timeline};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Of {
    /// Whatever is on this row.
    Row(RowId),
    /// These clips, on whichever rows they are: one, and every clip made from it.
    Clips(BTreeSet<ClipId>),
}

impl Of {
    pub fn clip(id: ClipId) -> Self {
        Self::Clips(BTreeSet::from([id]))
    }

    /// Whether it is of this clip, on this row.
    pub fn holds(&self, row: &Row, clip: &Clip) -> bool {
        match self {
            Self::Row(id) => row.id == *id,
            Self::Clips(ids) => ids.contains(&clip.id),
        }
    }

    /// Whether what it is of is seen or heard. `None` where it is of nothing on this timeline, or
    /// of some of each.
    pub fn kind(&self, timeline: &Timeline) -> Option<RowKind> {
        match self {
            Self::Row(id) => Some(timeline.row(*id)?.kind),
            Self::Clips(ids) => {
                let mut kinds = ids.iter().map(|id| Some(timeline.find(*id)?.0.kind));
                let first = kinds.next()??;
                kinds.all(|kind| kind == Some(first)).then_some(first)
            }
        }
    }

    /// The same without the clips that are gone from this timeline, and `None` where that leaves
    /// nothing.
    #[must_use]
    pub fn left(&self, timeline: &Timeline) -> Option<Self> {
        match self {
            Self::Row(id) => timeline.row(*id).map(|_| self.clone()),
            Self::Clips(ids) => {
                let there = ids.iter().filter(|id| timeline.clip(**id).is_some());
                let there: BTreeSet<ClipId> = there.copied().collect();
                (!there.is_empty()).then_some(Self::Clips(there))
            }
        }
    }

    /// Whether this is what somebody means who asks for a tag of `of`: of the same row, or of a
    /// clip and of what was made from it. A clip is named before any that is made from it.
    pub fn answers(&self, of: &Self) -> bool {
        match (self, of) {
            (Self::Clips(all), Self::Clips(some)) => {
                all.first() == some.first() && some.is_subset(all)
            }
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

    #[test]
    fn it_is_left_without_what_is_gone() {
        let film = film();
        assert_eq!(clips(&[10, 99]).left(&film), Some(clips(&[10])));
        assert_eq!(clips(&[98, 99]).left(&film), None);
        assert_eq!(Of::Row(RowId(99)).left(&film), None);
        let row = Of::Row(film.rows[0].id);
        assert_eq!(row.left(&film), Some(row));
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
