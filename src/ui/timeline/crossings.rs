// SPDX-License-Identifier: AGPL-3.0-or-later

//! The cross-fades of the clips selected with the ones they meet, which the panel, a key and a
//! clip's menu all set.

use super::View;
use crate::timeline::edit::{Change, crossing, meeting};
use crate::timeline::{Clip, ClipId, Fps, Frames, Row, RowKind, Source, Timeline};
use std::collections::{BTreeSet, HashMap};

/// How long a crossing is where there was a cut.
pub(super) fn half(fps: Fps) -> Frames {
    fps.nearest(0.5)
}

/// The clips that meet the one before them, and for how many frames.
pub(super) struct Meeting(HashMap<ClipId, Frames>);

impl Meeting {
    pub(super) fn on(timeline: &Timeline) -> Self {
        let mut all = meeting(timeline);
        // One line of captions is there and then the next is, unless the two were laid over each
        // other.
        for row in timeline.rows.iter().filter(|row| row.captions.is_some()) {
            for clip in &row.clips {
                if all.get(&clip.id).is_some_and(|(_, over)| *over == 0) {
                    all.remove(&clip.id);
                }
            }
        }
        Self(all.into_iter().map(|(id, (_, over))| (id, over)).collect())
    }

    /// How many frames `clip` crosses with the one before it: none where the two only meet, and
    /// `None` where they do not.
    pub(super) fn over(&self, clip: &Clip) -> Option<Frames> {
        self.0.get(&clip.id).copied()
    }

    /// Those of `selected` that begin at a cut: the pictures, or the sounds where no picture is.
    pub(super) fn of(&self, timeline: &Timeline, selected: &BTreeSet<ClipId>) -> BTreeSet<ClipId> {
        let chosen = || timeline.clips().filter(|c| selected.contains(&c.id));
        let seen = |c: &&Clip| c.source.kind() == RowKind::Picture;
        let picture = chosen().any(|c| seen(&c));
        let cuts = chosen().filter(|c| seen(c) == picture && self.over(c).is_some());
        cuts.map(|c| c.id).collect()
    }

    /// Whether every one of `ids` crosses with the clip it meets.
    pub(super) fn all_cross(&self, timeline: &Timeline, ids: &BTreeSet<ClipId>) -> bool {
        let mut clips = timeline.clips().filter(|c| ids.contains(&c.id));
        clips.all(|c| self.over(c).is_some_and(|over| over > 0))
    }

    /// The clips a key for a cross-fade is for, by the cut each begins at: those of `selected`,
    /// and where none of them meets another, the cut of the film that is nearest to `at`.
    pub(super) fn meant(
        &self,
        view: &View<'_>,
        selected: &BTreeSet<ClipId>,
        at: Frames,
    ) -> BTreeSet<ClipId> {
        let some = self.of(view.timeline, selected);
        if !some.is_empty() {
            return some;
        }
        let tags = view.tags();
        let film = film(view.timeline).into_iter();
        let film = film.flat_map(|row| row.filmed(&tags));
        let away = |c: &Clip| Some((c.start + self.over(c)? / 2 - at).abs());
        let nearest = film.filter(|c| self.over(c).is_some());
        let nearest = nearest.min_by_key(|c| away(c));
        nearest.map(|c| c.id).into_iter().collect()
    }
}

/// The row the film is on: the first one out from the middle with a picture on it that is not words,
/// or that is locked and is not captions. There is none where it is locked, and no other row is the
/// film in its place.
fn film(timeline: &Timeline) -> Option<&Row> {
    let mut rows = timeline.outward(RowKind::Picture).into_iter();
    let words = |clip: &Clip| matches!(clip.source, Source::Text(_));
    let film = rows.find(|row| {
        let locked = row.locked && row.captions.is_none();
        locked || !row.clips.iter().all(words)
    });
    film.filter(|row| !row.locked)
}

/// The changes that leave each clip crossing with the one it meets for `long` frames, given how
/// many it did in `began`.
pub(super) fn crossed(
    view: &View<'_>,
    began: &Timeline,
    ids: &BTreeSet<ClipId>,
    long: impl Fn(Frames) -> Frames,
) -> Vec<Change> {
    crossing(view.timeline, began, ids, long, |s| view.shape(s))
}
