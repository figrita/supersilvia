// SPDX-License-Identifier: AGPL-3.0-or-later

//! How the clips selected give way to the ones they meet, which the panel and a clip's menu both
//! set.

use super::View;
use crate::timeline::edit::{Change, crossing, meeting, setting};
use crate::timeline::ways::Enter;
use crate::timeline::{Clip, ClipId, Fps, Frames, Shape, Source, Timeline};
use std::collections::{BTreeSet, HashMap};

/// The step that is one way and then another.
pub(super) const STEP: &str = "Change transition";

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

    /// What a clip that meets another comes in by: `None` is a cut.
    pub(super) fn way(&self, clip: &Clip) -> Option<Enter> {
        let crosses = self.over(clip).is_some_and(|over| over > 0);
        crosses.then_some(clip.enter)
    }
}

/// Every one there is, by what a menu calls it.
pub(super) fn ways() -> impl Iterator<Item = (&'static str, Option<Enter>)> {
    let all = Enter::all().map(|enter| (enter.label(), Some(enter)));
    std::iter::once(("Cut", None)).chain(all)
}

/// The changes that have every one of `ids` come in this way, for as long as it does already.
pub(super) fn entering(view: &View<'_>, ids: &BTreeSet<ClipId>, way: Option<Enter>) -> Vec<Change> {
    let long = |now: Frames| match (way, now) {
        (None, _) => 0,
        (Some(_), 0) => half(view.timeline.fps),
        (Some(_), now) => now,
    };
    let how = |clip: &mut Clip| clip.enter = way.unwrap_or(clip.enter);
    crossed(view, view.timeline, ids, how, long)
}

/// The changes that leave each clip as `how` has it and crossing with the one it meets for `long`
/// frames, given how many it did in `began`.
pub(super) fn crossed(
    view: &View<'_>,
    began: &Timeline,
    ids: &BTreeSet<ClipId>,
    how: impl FnMut(&mut Clip),
    long: impl Fn(Frames) -> Frames,
) -> Vec<Change> {
    let shape = |s: &Source| -> Shape { view.media.shape(s).unwrap_or_default() };
    let set = began.apply(&setting(began, ids, how));
    let set = set.as_ref().unwrap_or(began);
    crossing(view.timeline, set, ids, long, shape)
}
