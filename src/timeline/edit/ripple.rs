// SPDX-License-Identifier: AGPL-3.0-or-later

//! Edits that take what comes after them along, so none leaves a gap or an overlap.
//!
//! Each is one of [`super`]'s with the rest in the same list of changes. **What it is done to first
//! is the film** ([`film`]), which is the first row out with a picture on it that is not words, and
//! what is linked to its clips. What is after the edit there moves by the rule for closing a gap by
//! hand ([`super::closing`]).
//!
//! **Everything else is held to the film** and goes with the picture it begins over ([`held`]), so
//! nothing loses its place.
//!
//! An edit of a clip that is not the film's moves what is after it on its own row and nothing else,
//! and one of words over the film moves nothing.

use super::commands::{apart, as_far, extracted, pushed, shifted};
use super::{Change, asked, crosses, named, restating, source_left, trimmed};
use crate::timeline::{Clip, ClipId, End, Frames, Row, RowId, RowKind, Shape, Source, Timeline};
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

mod held;
use held::{Did, follow};
mod put;
pub use put::{adding, duplicating, pasting, placing};

/// The row everything else is held to: the first one out with a picture on it that is not words.
fn film(timeline: &Timeline) -> Option<&Row> {
    let words = |clip: &Clip| matches!(clip.source, Source::Text(_));
    let mut rows = timeline.outward(RowKind::Picture).into_iter();
    rows.find(|row| !row.clips.iter().all(words))
}

/// Whether a clip is held to the film and not to its row: words on another row than the film's,
/// linked to nothing.
fn is_held(film: Option<&Row>, row: &Row, clip: &Clip) -> bool {
    let words = matches!(clip.source, Source::Text(_)) && clip.link.is_none();
    words && film.is_some_and(|film| film.id != row.id)
}

fn is_held_id(timeline: &Timeline, id: ClipId) -> bool {
    let found = timeline.find(id);
    found.is_some_and(|(row, clip)| is_held(film(timeline), row, clip))
}

/// Every clip that is held to the film: those on other rows, but for what is linked to one of its
/// own.
fn held(timeline: &Timeline) -> BTreeSet<ClipId> {
    let Some(film) = film(timeline) else {
        return BTreeSet::new();
    };
    let links: BTreeSet<u32> = film.clips.iter().filter_map(|c| c.link).collect();
    let rows = timeline.rows.iter().filter(|row| row.id != film.id);
    let clips = rows.flat_map(|row| &row.clips);
    let clips = clips.filter(|c| c.link.is_none_or(|link| !links.contains(&link)));
    clips.map(|c| c.id).collect()
}

/// The timeline an edit of `hand` is worked out on: one of the film without what is held to it,
/// which is in the way of nothing there. [`follow`] puts that back.
fn ground<'a>(timeline: &'a Timeline, hand: &BTreeSet<ClipId>) -> Cow<'a, Timeline> {
    if !on_film(timeline, hand) {
        return Cow::Borrowed(timeline);
    }
    let held = held(timeline);
    let mut bare = timeline.clone();
    for row in &mut bare.rows {
        row.clips.retain(|c| !held.contains(&c.id));
    }
    Cow::Owned(bare)
}

/// Everything that is different in `then`, which came of `now`: what a moment of a drag has left to
/// change, where the drag moves more than the hand has.
pub fn between(now: &Timeline, then: &Timeline) -> Vec<Change> {
    let seats = |timeline: &'_ Timeline| -> HashMap<ClipId, (RowId, Clip)> {
        let rows = timeline.rows.iter();
        let clips = rows.flat_map(|row| row.clips.iter().map(|c| (c.id, (row.id, c.clone()))));
        clips.collect()
    };
    let (was, is) = (seats(now), seats(then));
    let all = was.keys().chain(is.keys());
    let other = all.filter(|id| was.get(id) != is.get(id)).copied();
    let mut changes = restating(now, then, &other.collect());
    if now.marks != then.marks {
        changes.push(Change::Marks(then.marks.clone()));
    }
    changes
}

/// A clip and what is linked to it, with none after another of them on one row: then it is alone.
pub(super) fn group(timeline: &Timeline, id: ClipId) -> BTreeSet<ClipId> {
    let linked = timeline.linked(id);
    let on = |row: &Row| row.clips.iter().filter(|c| linked.contains(&c.id)).count();
    if timeline.rows.iter().any(|row| on(row) > 1) {
        BTreeSet::from([id])
    } else {
        linked
    }
}

/// What goes along with a change to the length of `hand`: all that is after it on the rows it is
/// on, and what is linked to that ([`along`]).
fn behind(timeline: &Timeline, hand: &BTreeSet<ClipId>, from: Frames) -> BTreeSet<ClipId> {
    let (mut stays, mut after) = (hand.clone(), BTreeSet::new());
    for row in &timeline.rows {
        if let Some(at) = row.clips.iter().rposition(|c| hand.contains(&c.id)) {
            stays.extend(row.clips[..at].iter().map(|c| c.id));
            after.extend(row.clips[at + 1..].iter().map(|c| c.id));
        }
    }
    along(timeline, &stays, after, from)
}

/// `after`, which goes, and what is linked to it. One linked to a clip that `stays` goes only where
/// it begins at `from` or later.
fn along(
    timeline: &Timeline,
    stays: &BTreeSet<ClipId>,
    mut after: BTreeSet<ClipId>,
    from: Frames,
) -> BTreeSet<ClipId> {
    let links = |ids: &BTreeSet<ClipId>| -> BTreeSet<u32> {
        let of = timeline.clips().filter(|c| ids.contains(&c.id));
        of.filter_map(|c| c.link).collect()
    };
    let (goes, tied) = (links(&after), links(stays));
    let along = timeline.clips().filter(|c| {
        let with = c.link.filter(|link| goes.contains(link));
        let free = with.is_some_and(|link| !tied.contains(&link) || c.start >= from);
        free && !stays.contains(&c.id)
    });
    after.extend(along.map(|c| c.id));
    after
}

/// Whether one of `ids` is on the film.
fn on_film(timeline: &Timeline, ids: &BTreeSet<ClipId>) -> bool {
    film(timeline).is_some_and(|film| film.clips.iter().any(|c| ids.contains(&c.id)))
}

/// The timeline with `edit` made, which leaves each clip where it begins, and all that is `after`
/// those `by` frames along with whatever that would run into. `None` where one of them has no room,
/// or where an edit that is not `on_film` would move the film.
fn refitted(
    timeline: &Timeline,
    mut edit: Vec<Change>,
    after: &BTreeSet<ClipId>,
    by: Frames,
    on_film: bool,
) -> Option<Timeline> {
    let after = if by > 0 {
        &pushed(timeline, after, by) - &named(&edit)
    } else {
        after.clone()
    };
    edit.extend(shifted(timeline, &after, by));
    let then = timeline.apply(&edit).ok()?;
    let film = film(timeline).filter(|_| !on_film);
    let stands = film.is_none_or(|film| then.row(film.id).is_some_and(|row| row == film));
    (stands && apart(timeline, &then, false)).then_some(then)
}

/// One end of a clip and of what is linked to it, `by` frames along, and what is after it as much
/// later or earlier. **A clip begins where it did**: with its start cut away the rest of it comes
/// up. It goes as far as there is something to play, and as what is after it has room.
///
/// `None` where it is to be done as [`super::trimming`] does it.
fn trimmed_by(
    timeline: &Timeline,
    id: ClipId,
    end: End,
    by: Frames,
    shape: impl Fn(&Source) -> Shape,
) -> Option<Timeline> {
    let clip = timeline.clip(id)?;
    let hand = group(timeline, id);
    let on = on_film(timeline, &hand);
    let ground = ground(timeline, &hand);
    let after = behind(&ground, &hand, clip.end());
    // A sound may not tear the pictures apart.
    if is_held_id(timeline, id) || (!on && on_film(timeline, &after)) {
        return None;
    }
    let (mut low, mut high) = (Frames::MIN, Frames::MAX);
    for clip in timeline.clips().filter(|c| hand.contains(&c.id)) {
        let left = source_left(clip, end, timeline.fps, shape(&clip.source).seconds);
        let left = left.unwrap_or(Frames::MAX);
        match end {
            End::Start => {
                (low, high) = (low.max(-left), high.min(clip.length - 1));
            }
            End::Finish => (low, high) = (low.max(1 - clip.length), high.min(left)),
        }
    }
    let edited = |by: Frames| {
        let edit = super::setting(&ground, &hand, |clip| {
            let start = clip.start;
            *clip = trimmed(clip.clone(), end, by, timeline);
            clip.start = start;
        });
        let later = match end {
            End::Start => -by,
            End::Finish => by,
        };
        refitted(&ground, edit, &after, later, on)
    };
    let by = as_far(by.clamp(low, high), |by| edited(by).is_some());
    let cut = match end {
        End::Start => by,
        End::Finish => 0,
    };
    let then = edited(by)?;
    Some(if on {
        follow(timeline, then, &Did { hand, cut })
    } else {
        then
    })
}

/// One end of a clip and of what is linked to it, at `to`, and what is after it as much later or
/// earlier. Its start at `to` is what it plays there, from where it began.
pub fn trimming(
    timeline: &Timeline,
    id: ClipId,
    end: End,
    to: Frames,
    shape: impl Fn(&Source) -> Shape,
) -> Vec<Change> {
    let Some(clip) = timeline.clip(id) else {
        return Vec::new();
    };
    let here = match end {
        End::Start => clip.start,
        End::Finish => clip.end(),
    };
    match trimmed_by(timeline, id, end, to - here, &shape) {
        Some(then) => between(timeline, &then),
        None => super::trimming(timeline, id, end, to, shape),
    }
}

/// The clips under `at` with one end of each there, and what is after them closed up: those of
/// `ids`, or the film's where none of those is there, or every one where the film is over by then.
/// Where two cross at `at` it is the one coming in whose start is there and the one going whose end
/// is.
pub fn trimming_to(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    end: End,
    at: Frames,
    shape: impl Fn(&Source) -> Shape,
) -> Vec<Change> {
    let mut then = timeline.clone();
    for id in trims(timeline, ids, end, at) {
        let here = then.clip(id).filter(|clip| crosses(clip, at));
        if here.is_some()
            && let Ok(next) = then.apply(&trimming(&then, id, end, at, &shape))
        {
            then = next;
        }
    }
    between(timeline, &then)
}

/// The clips [`trimming_to`] is for, one of each that are linked.
pub fn trims(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    end: End,
    at: Frames,
) -> BTreeSet<ClipId> {
    let film = film(timeline);
    let some = timeline.with_links(ids);
    let chosen = (timeline.clips()).any(|c| some.contains(&c.id) && crosses(c, at));
    let asked = asked(timeline, ids, at);
    let here = |row: &Row| -> Option<ClipId> {
        let mut clips = row.clips.iter().filter(|c| crosses(c, at) && asked(c));
        let clip = match end {
            End::Start => clips.next_back(),
            End::Finish => clips.next(),
        };
        clip.map(|c| c.id)
    };
    let there = |c: &Clip| (c.start..=c.end()).contains(&at);
    let film = film.filter(|row| !chosen && row.clips.iter().any(there));
    if let Some(film) = film {
        return here(film).into_iter().collect();
    }
    let mut all: BTreeSet<ClipId> = timeline.rows.iter().filter_map(here).collect();
    for id in all.clone() {
        if all.contains(&id) {
            all = &all - &timeline.linked(id);
            all.insert(id);
        }
    }
    all
}

/// Take `ids` and what is linked to them out, and close the gap each leaves on its row as
/// [`super::extracting`] does. Words that are held to the film leave theirs, and where a clip of
/// the film goes everything that is held does.
pub fn removing(timeline: &Timeline, ids: &BTreeSet<ClipId>) -> Vec<Change> {
    let hand = timeline.with_links(ids);
    if on_film(timeline, &hand) {
        let ground = ground(timeline, &hand);
        let ids = &hand - &held(timeline);
        let Some((then, _)) = extracted(&ground, &ids) else {
            return Vec::new();
        };
        let did = Did {
            hand,
            ..Did::default()
        };
        return between(timeline, &follow(timeline, then, &did));
    }
    let (words, clips): (BTreeSet<_>, BTreeSet<_>) =
        hand.iter().partition(|id| is_held_id(timeline, **id));
    let Some((then, _)) = extracted(timeline, &clips) else {
        return Vec::new();
    };
    let then = then.apply(&super::removing(&then, &words)).unwrap_or(then);
    between(timeline, &then)
}

/// Close the empty stretch of a row that `at` is in, as [`super::closing`] does.
pub fn closing(timeline: &Timeline, row: RowId, at: Frames) -> Vec<Change> {
    let film: BTreeSet<ClipId> = match film(timeline) {
        Some(film) if film.id == row => film.clips.iter().map(|c| c.id).collect(),
        _ => return super::closing(timeline, row, at),
    };
    let ground = ground(timeline, &film);
    let Ok(then) = ground.apply(&super::closing(&ground, row, at)) else {
        return Vec::new();
    };
    between(timeline, &follow(timeline, then, &Did::default()))
}

/// What an end of a clip being trimmed catches on: what [`super::catches`] says of all that stays
/// where it is.
pub fn catches(timeline: &Timeline, id: ClipId, end: End, playhead: Frames) -> Vec<Frames> {
    let hand = group(timeline, id);
    let Some(clip) = timeline.clip(id).filter(|_| !is_held_id(timeline, id)) else {
        return super::catches(timeline, &timeline.linked(id), playhead);
    };
    let goes = going(timeline, id, end);
    let mut stays = timeline.clone();
    if on_film(timeline, &hand) {
        let from = goes_from(clip, end);
        stays.marks.retain(|mark| mark.at < from);
    }
    super::catches(&stays, &(&hand | &goes), playhead)
}

/// The first frame of the film that goes along with a trim of `clip`. With its start cut away the
/// rest of it comes up.
fn goes_from(clip: &Clip, end: End) -> Frames {
    match end {
        End::Start => clip.start,
        End::Finish => clip.end(),
    }
}

/// The clips that go along with a trim of `id`.
pub fn going(timeline: &Timeline, id: ClipId, end: End) -> BTreeSet<ClipId> {
    let Some(clip) = timeline.clip(id) else {
        return BTreeSet::new();
    };
    let hand = group(timeline, id);
    let mut goes = behind(&ground(timeline, &hand), &hand, clip.end());
    if on_film(timeline, &hand) {
        let (held, from) = (held(timeline), goes_from(clip, end));
        let along = timeline
            .clips()
            .filter(|c| c.start >= from && held.contains(&c.id));
        goes.extend(along.map(|c| c.id));
    }
    goes
}

#[cfg(test)]
mod tests;
