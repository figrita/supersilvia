// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a tag of a timeline is of: a row, what a row of captions says, some of its clips, the layers
//! under a row, or all of it. A tag takes that into the patches (`nodes::tag`), and is the same whatever
//! it goes into.

use super::{Clip, ClipId, Row, RowId, RowKind, Timeline};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Of {
    /// Whatever is on this row and is not off. The row itself can be.
    Row(RowId),
    /// What this row of captions says, as text: the line of it that is there. The row can be off.
    Words(RowId),
    /// These clips, on whichever rows they are and off or not: one, and every clip made from it.
    /// Some or all may be gone, and one that is made from those again is another of them.
    Clips(BTreeSet<ClipId>),
    /// The film as it is beneath this row: every picture that is on, of the rows under it that are.
    Under(RowId),
    /// The film: every picture that is on, of the rows that are.
    All,
}

/// What a tag takes into the patches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gives {
    /// Clips that are seen, as a picture.
    Picture,
    /// How loud ones that are heard are.
    Loudness,
    /// What captions say.
    Words,
}

impl From<RowKind> for Gives {
    fn from(kind: RowKind) -> Self {
        match kind {
            RowKind::Picture => Self::Picture,
            RowKind::Sound => Self::Loudness,
        }
    }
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

    /// The rows it is of or can have clips on: for the layers under a row, those of pictures behind it.
    pub fn rows<'t>(&self, timeline: &'t Timeline) -> &'t [Row] {
        let rows = &timeline.rows;
        let Self::Under(id) = self else {
            return rows;
        };
        // The frontmost is first.
        let at = rows.iter().position(|row| row.id == *id);
        at.map_or(&[], |at| &rows[at + 1..])
    }

    /// Whether one of those is a row of pictures.
    pub fn has_pictures(&self, timeline: &Timeline) -> bool {
        let mut rows = self.rows(timeline).iter();
        rows.any(|row| row.kind == RowKind::Picture)
    }

    /// Whether this clip, on this one of [`Self::rows`], is seen or heard in it.
    pub fn holds(&self, row: &Row, clip: &Clip) -> bool {
        match self {
            Self::Row(id) | Self::Words(id) => row.id == *id && !clip.off,
            Self::Clips(ids) => ids.contains(&clip.id),
            Self::Under(_) | Self::All => row.kind == RowKind::Picture && !row.off && !clip.off,
        }
    }

    /// What it takes into the patches. `None` where it is of nothing on this timeline, or of clips
    /// that are seen and ones that are heard.
    pub fn gives(&self, timeline: &Timeline) -> Option<Gives> {
        match self {
            Self::All => Some(Gives::Picture),
            // Sounds are not over each other.
            Self::Under(id) => {
                let row = timeline.row(*id)?;
                (row.kind == RowKind::Picture).then_some(Gives::Picture)
            }
            Self::Row(id) => Some(timeline.row(*id)?.kind.into()),
            Self::Words(id) => {
                let row = timeline.row(*id)?;
                row.captions.is_some().then_some(Gives::Words)
            }
            Self::Clips(ids) => {
                let mut kinds = ids.iter().map(|id| Some(timeline.find(*id)?.0.kind));
                let first = kinds.next()??;
                let alike = kinds.all(|kind| kind == Some(first));
                alike.then_some(first.into())
            }
        }
    }

    /// Whether this names a row that the timeline has not.
    pub fn is_gone(&self, timeline: &Timeline) -> bool {
        let id = match self {
            Self::Row(id) | Self::Words(id) | Self::Under(id) => id,
            Self::Clips(_) | Self::All => return false,
        };
        timeline.row(*id).is_none()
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

    /// What is under a row is what the film has on the rows behind it: nothing that is off, no sound, and
    /// nothing of the row itself.
    #[test]
    fn the_layers_under_a_row_are_the_films() {
        let mut film = film();
        let top = [20, 21].map(|id| Change::AddRow {
            row: Row::new(RowId(id), RowKind::Picture),
            at: 0,
        });
        film = film.apply(&top).unwrap();
        let clip = Clip::new(ClipId(30), Source::Picture("top.png".into()), 0, 30);
        let row = RowId(20);
        film = film.apply(&[Change::Put { row, clip }]).unwrap();
        let held = |film: &Timeline, of: &Of| {
            let rows = of.rows(film).iter();
            let clips = rows.flat_map(|row| row.clips.iter().map(move |c| (row, c)));
            let held = clips.filter(|(row, clip)| of.holds(row, clip));
            held.map(|(_, clip)| clip.id.0).collect::<Vec<_>>()
        };
        let [low, high] = [20, 21].map(|id| Of::Under(RowId(id)));
        assert_eq!(held(&film, &low), [10, 11]);
        assert_eq!(held(&film, &high), [30, 10, 11]);
        assert_eq!(held(&film, &Of::All), [30, 10, 11]);
        assert_eq!(low.gives(&film), Some(Gives::Picture));
        assert!(low.answers(&low) && !low.answers(&high));
        let gone = Of::Under(RowId(99));
        assert!(
            gone.is_gone(&film) && gone.gives(&film).is_none() && held(&film, &gone).is_empty()
        );
        let sound = film.rows.iter().find(|row| row.kind == RowKind::Sound);
        assert_eq!(Of::Under(sound.unwrap().id).gives(&film), None);
        let at = film.rows.iter().position(|row| row.clips.len() == 2);
        film.rows[at.unwrap()].clips[0].off = true;
        assert_eq!(held(&film, &low), [11]);
        film.rows[at.unwrap()].off = true;
        assert!(held(&film, &low).is_empty());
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
        assert_eq!(clips(&[10, 11]).gives(&film), Some(Gives::Picture));
        assert_eq!(clips(&[12]).gives(&film), Some(Gives::Loudness));
        assert_eq!(clips(&[10, 12]).gives(&film), None);
        assert_eq!(clips(&[10, 99]).gives(&film), None);
        assert_eq!(clips(&[]).gives(&film), None);
        for row in &film.rows {
            assert_eq!(Of::Row(row.id).gives(&film), Some(row.kind.into()));
            assert_eq!(Of::Words(row.id).gives(&film), None, "no captions");
        }
        assert_eq!(Of::Row(RowId(99)).gives(&film), None);
    }

    /// The words of a row of captions are another tag than its picture is, and of no other row.
    #[test]
    fn captions_are_a_picture_and_words() {
        let mut film = film();
        let mut row = Row::new(RowId(20), RowKind::Picture);
        row.captions = Some(crate::timeline::words::Style::captions());
        film = film.apply(&[Change::AddRow { row, at: 0 }]).unwrap();
        let (seen, said) = (Of::Row(RowId(20)), Of::Words(RowId(20)));
        assert_eq!(seen.gives(&film), Some(Gives::Picture));
        assert_eq!(said.gives(&film), Some(Gives::Words));
        assert!(!said.answers(&seen) && !seen.answers(&said) && said.answers(&said));
        assert!(!said.is_gone(&film));
        let without = film.apply(&[Change::RemoveRow(RowId(20))]).unwrap();
        assert!(said.is_gone(&without) && said.gives(&without).is_none());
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
