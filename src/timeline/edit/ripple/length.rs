// SPDX-License-Identifier: AGPL-3.0-or-later

//! Edits that leave a clip longer or shorter where it begins: another speed, another file, a frame
//! that is held. What is after it goes later or earlier by as much.
//!
//! Each is worked out on the clip and what is linked to it alone, where nothing is in the way of
//! any length, and then what is after them makes way ([`resized`]).

use super::held::{Did, follow};
use super::{bare, behind, between, film, ground, group, is_held_id, on_film, refitted};
use crate::timeline::edit::commands::as_far;
use crate::timeline::edit::{self, Change, crosses, motion};
use crate::timeline::{Clip, ClipId, End, Frames, Shape, Source, Timeline};
use std::collections::BTreeSet;

/// A clip as `set` leaves it, as [`edit::keying`] has it, and it and what is linked to it as long as
/// that takes, whatever is after it.
pub fn keying(
    timeline: &Timeline,
    id: ClipId,
    stays: Option<Frames>,
    shape: impl Fn(&Source) -> Shape,
    set: impl Fn(&mut Clip),
) -> Vec<Change> {
    let keyed = resized(timeline, id, |alone| {
        edit::keying(alone, id, stays, &shape, &set)
    });
    keyed.unwrap_or_else(|| edit::keying(timeline, id, stays, shape, set))
}

/// One end of a clip and of what is linked to it at `to`, playing the same part of the source in
/// that time ([`edit::stretching`]). By its start as well it begins where it did.
pub fn stretching(
    timeline: &Timeline,
    id: ClipId,
    end: End,
    to: Frames,
    shape: impl Fn(&Source) -> Shape,
) -> Vec<Change> {
    // As long as that has it, and by its end, which has nothing before it to run into.
    let ends = timeline.clip(id).map_or(to, |clip| match end {
        End::Start => clip.end() + clip.start - to,
        End::Finish => to,
    });
    let stretched = resized(timeline, id, |alone| {
        edit::stretching(alone, id, End::Finish, ends, &shape)
    });
    stretched.unwrap_or_else(|| edit::stretching(timeline, id, end, to, shape))
}

/// A clip playing another file ([`edit::replacing`]). What is after it comes up where that is
/// shorter.
pub fn replacing(timeline: &Timeline, id: ClipId, source: &Source, shape: Shape) -> Vec<Change> {
    let replaced = resized(timeline, id, |alone| {
        edit::replacing(alone, id, source, shape)
    });
    replaced.unwrap_or_else(|| edit::replacing(timeline, id, source, shape))
}

/// Stop a video on its frame at `at` and go on from there ([`edit::freezing`]). What is over it is
/// over the same picture after that.
pub fn freezing(timeline: &Timeline, id: ClipId, at: Frames) -> Option<(Vec<Change>, ClipId)> {
    let (row, clip) = timeline.find(id)?;
    if film(timeline).is_none_or(|film| film.id != row.id) {
        return edit::freezing(timeline, id, at);
    }
    let cut = if crosses(clip, at) {
        edit::cutting(timeline, &BTreeSet::from([id]), at)
    } else {
        Vec::new()
    };
    // The halves are two clips by then, so each knows what is over it.
    let halves = timeline.apply(&cut).ok()?;
    let half = halves.row(row.id)?.clips.iter().find(|c| c.holds(at))?.id;
    let ground = bare(&halves);
    let (changes, still) = edit::freezing(&ground, half, at)?;
    let then = follow(&halves, ground.apply(&changes).ok()?, &Did::default());
    Some((between(timeline, &then), still))
}

/// What `edit` does to a clip and what is linked to it, with what is after them as much later or
/// earlier as that has the clip end. Longer, it is so as far as what is after it has room, as a
/// slower clip is that is held by the next: it stops sooner.
///
/// `None` where it is to be done as with nothing rippling.
fn resized(
    timeline: &Timeline,
    id: ClipId,
    edit: impl Fn(&Timeline) -> Vec<Change>,
) -> Option<Vec<Change>> {
    let hand = group(timeline, id);
    let on = on_film(timeline, &hand);
    let ground = ground(timeline, &hand);
    let after = behind(&ground, &hand, timeline.clip(id)?.end());
    if is_held_id(timeline, id) || (!on && on_film(timeline, &after)) {
        return None;
    }
    let mut alone = timeline.clone();
    for row in &mut alone.rows {
        row.clips.retain(|c| hand.contains(&c.id));
    }
    let then = alone.apply(&edit(&alone)).ok()?;
    // The film's own clip says how much, where a sound of another length is linked to it.
    let film = film(timeline).filter(|_| on);
    let lead = film.and_then(|film| film.clips.iter().find(|c| hand.contains(&c.id)));
    let lead = lead.map_or(id, |clip| clip.id);
    let longer = then.clip(lead)?.length - alone.clip(lead)?.length;
    let edited = |by: Frames| -> Vec<Change> {
        let rows = alone.rows.iter();
        let clips = rows.flat_map(|row| row.clips.iter().map(|was| (row.id, was)));
        let edited = clips.map(|(row, was)| {
            let Some(mut clip) = then.clip(was.id).cloned() else {
                return Change::Take(was.id);
            };
            clip.start = was.start;
            if longer > 0 {
                motion::keeping(&mut clip, timeline.frame, |clip| {
                    clip.length = clip.length.min(was.length + by);
                });
                clip.fit_fades(End::Start);
            }
            Change::Put { row, clip }
        });
        edited.collect()
    };
    let refit = |by: Frames| refitted(&ground, edited(by), &after, by, on);
    let then = refit(as_far(longer, |by| refit(by).is_some()))?;
    let then = if on {
        let did = Did {
            hand,
            ..Did::default()
        };
        follow(timeline, then, &did)
    } else {
        then
    };
    Some(between(timeline, &then))
}
