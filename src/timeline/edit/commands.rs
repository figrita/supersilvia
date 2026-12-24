// SPDX-License-Identifier: AGPL-3.0-or-later

//! The edits a hand asks for by name: closing a gap, trimming to the playhead, rolling a cut,
//! freezing a frame, one file for another.
//!
//! **Nothing here happens by itself.** A move leaves a gap and a cut leaves everything where it
//! was; what moves the rest of a row is asked for each time, or by the switch that has every edit
//! do so ([`super::ripple`]). What is linked to a clip that moves goes with it, so a sound stays
//! with its picture, and the most that may move is what every one of them has room for.

use super::{
    Change, asked, crosses, motion, named, removing, restating, setting, source_left, trimmed,
    whole,
};
use crate::timeline::ways::{Enter, Way};
use crate::timeline::{
    Clip, ClipId, End, Frames, Knob, Row, RowId, RowKind, Shape, Source, Timeline,
};
use std::collections::{BTreeMap, BTreeSet};

/// As much of `by` as `fits`: none of it always does, and nothing does past where it stops.
pub(super) fn as_far(by: Frames, fits: impl Fn(Frames) -> bool) -> Frames {
    if fits(by) {
        return by;
    }
    let (mut can, mut cannot) = (0, by);
    while (cannot - can).abs() > 1 {
        let half = can + (cannot - can) / 2;
        if fits(half) {
            can = half;
        } else {
            cannot = half;
        }
    }
    can
}

/// `ids` and nothing linked to them, `by` frames along on the rows they are on.
pub(super) fn shifted(timeline: &Timeline, ids: &BTreeSet<ClipId>, by: Frames) -> Vec<Change> {
    setting(timeline, ids, |clip| clip.start += by)
}

/// Whether the same clips are in the same order on every row and no two are further over each other
/// than they were. Two that cross already may be, with `further`.
pub(super) fn apart(was: &Timeline, is: &Timeline, further: bool) -> bool {
    let mut rows = was.rows.iter().zip(&is.rows);
    rows.all(|(was, is)| {
        let mut pairs = was.clips.windows(2).zip(is.clips.windows(2));
        pairs.all(|(was, is)| {
            let over = |pair: &[Clip]| (pair[0].end() - pair[1].start).max(0);
            let same = was[0].id == is[0].id && was[1].id == is[1].id;
            same && (over(is) <= over(was) || (further && over(was) > 0))
        })
    })
}

/// As much of `by` as `ids` can go along together before one of them would meet a clip that is not
/// one of them. Two that cross already cross no further, or, with `further`, as far as a row lets
/// them.
fn along(timeline: &Timeline, ids: &BTreeSet<ClipId>, by: Frames, further: bool) -> Frames {
    as_far(by, |by| {
        let then = timeline.apply(&shifted(timeline, ids, by));
        then.is_ok_and(|then| apart(timeline, &then, further))
    })
}

/// Everything on a row after `before`, or all of it, back to meet that clip or the timeline's
/// start: as far as there is room for all of it and for what is linked to it.
fn close_after(timeline: &Timeline, row: RowId, before: Option<ClipId>) -> Vec<Change> {
    let clips = timeline.row(row).map_or(&[][..], |row| &row.clips);
    let next = before.and_then(|id| clips.iter().position(|c| c.id == id));
    let (stay, after) = clips.split_at(next.map_or(0, |at| at + 1));
    let Some(first) = after.first() else {
        return Vec::new();
    };
    let ids = timeline.with_links(&after.iter().map(|c| c.id).collect());
    // One linked to a clip before the gap would take it along, and the gap with it.
    if stay.iter().any(|c| ids.contains(&c.id)) {
        return Vec::new();
    }
    let by = stay.last().map_or(0, Clip::end) - first.start;
    shifted(timeline, &ids, along(timeline, &ids, by.min(0), false))
}

/// Close the empty stretch of a row that `at` is in: what is after it on that row, and what is
/// linked to that, goes back to meet what is before it. Where a clip on another row is in the way
/// of one of them, as far as there is room. Nothing where `at` is on a clip or after the last.
pub fn closing(timeline: &Timeline, row: RowId, at: Frames) -> Vec<Change> {
    let timeline = &*timeline.unlocked();
    let clips = timeline.row(row).map_or(&[][..], |row| &row.clips);
    if clips.iter().any(|c| c.holds(at)) {
        return Vec::new();
    }
    let before = clips.iter().rfind(|c| c.end() <= at);
    close_after(timeline, row, before.map(|c| c.id))
}

/// Take `ids` and what is linked to them out, and close the gap each leaves on its row, as
/// [`closing`] does.
pub fn extracting(timeline: &Timeline, ids: &BTreeSet<ClipId>) -> Vec<Change> {
    let timeline = &*timeline.unlocked();
    let extracted = extracted(timeline, ids);
    extracted.map_or_else(Vec::new, |(then, ids)| restating(timeline, &then, &ids))
}

/// The timeline that leaves, and the clips it changes.
pub(super) fn extracted(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
) -> Option<(Timeline, BTreeSet<ClipId>)> {
    let gone = timeline.with_links(ids);
    let mut then = timeline.apply(&removing(timeline, ids)).ok()?;
    let mut gaps: Vec<(Frames, RowId, Option<ClipId>)> = Vec::new();
    for row in &timeline.rows {
        let mut before = None;
        for clip in &row.clips {
            if gone.contains(&clip.id) {
                gaps.push((clip.start, row.id, before));
            } else {
                before = Some(clip.id);
            }
        }
    }
    // The last first, so what one moves is past all that are still to be closed.
    gaps.sort_by_key(|(at, _, _)| -at);
    let mut ids = gone;
    for (_, row, before) in gaps {
        let changes = close_after(&then, row, before);
        ids.extend(named(&changes));
        if let Ok(closed) = then.apply(&changes) {
            then = closed;
        }
    }
    Some((then, ids))
}

/// The clips under `at` with one end of each there: `ids` and what is linked to them, or every one
/// under it where none of those is, as [`super::cutting`] chooses. Where two cross at `at` the one
/// coming in has its start there and the one going has its end.
pub fn trimming_to(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    end: End,
    at: Frames,
) -> Vec<Change> {
    let asked = asked(timeline, ids, at);
    let timeline = &*timeline.unlocked();
    let mut changes = Vec::new();
    for row in &timeline.rows {
        for (i, clip) in row.clips.iter().enumerate() {
            if !crosses(clip, at) || !asked(clip) {
                continue;
            }
            // The row holds no clip that starts or ends with another.
            let (free, by) = match end {
                End::Start => {
                    let next = row.clips.get(i + 1);
                    (next.is_none_or(|n| n.start > at), at - clip.start)
                }
                End::Finish => {
                    let before = i.checked_sub(1).map(|i| &row.clips[i]);
                    (before.is_none_or(|b| b.end() < at), at - clip.end())
                }
            };
            if free {
                changes.push(Change::Put {
                    row: row.id,
                    clip: trimmed(clip.clone(), end, by, timeline),
                });
            }
        }
    }
    changes
}

/// The sounds among `ids` that go on past the last picture that is on, each ending with
/// it, fading out over its last second. None of one that begins after it.
pub fn ending(timeline: &Timeline, ids: &BTreeSet<ClipId>) -> Vec<Change> {
    let pictures = timeline.outward(RowKind::Picture);
    let on = pictures.iter().flat_map(|row| row.clips_on());
    let Some(at) = on.map(Clip::end).max() else {
        return Vec::new();
    };
    let on_after = |id: &ClipId| {
        let clip = timeline.clip(*id);
        clip.is_some_and(|c| c.source.kind() == RowKind::Sound && crosses(c, at))
    };
    let ids: BTreeSet<ClipId> = ids.iter().copied().filter(on_after).collect();
    // With none of those it would be every clip that is there.
    if ids.is_empty() {
        return Vec::new();
    }
    let mut changes = trimming_to(timeline, &ids, End::Finish, at);
    for change in &mut changes {
        if let Change::Put { clip, .. } = change {
            clip.fade.1 = timeline.fps.nearest(1.0);
            clip.fit_fades(End::Finish);
        }
    }
    changes
}

/// `ids` and what is linked to them, `by` frames along on their own rows. They stop where one
/// meets a clip that stays, and a transition one of them is in gets longer or shorter.
pub fn nudging(timeline: &Timeline, ids: &BTreeSet<ClipId>, by: Frames) -> Vec<Change> {
    let timeline = &*timeline.unlocked();
    let ids = timeline.with_links(ids);
    shifted(timeline, &ids, along(timeline, &ids, by, true))
}

/// The cut between two clips that meet or cross, `by` frames along: the end of `left` and the
/// start of `right`, each with what is linked to it. It stops where the source of one of them has
/// no more to play, and where a clip would be gone.
pub fn rolling(
    timeline: &Timeline,
    (left, right): (ClipId, ClipId),
    by: Frames,
    shape: impl Fn(&Source) -> Shape,
) -> Vec<Change> {
    let sides = (timeline.linked(left), timeline.linked(right));
    if sides.0.contains(&right) {
        return rolling_alone(timeline, (left, right), by, shape);
    }
    rolling_all(timeline, &sides, by, shape)
}

/// The same with what is linked to either left as it is: the sound of a picture is on before it or
/// after it, up to a cut of its own.
pub fn rolling_alone(
    timeline: &Timeline,
    (left, right): (ClipId, ClipId),
    by: Frames,
    shape: impl Fn(&Source) -> Shape,
) -> Vec<Change> {
    let sides = (BTreeSet::from([left]), BTreeSet::from([right]));
    rolling_all(timeline, &sides, by, shape)
}

fn rolling_all(
    timeline: &Timeline,
    (lefts, rights): &(BTreeSet<ClipId>, BTreeSet<ClipId>),
    by: Frames,
    shape: impl Fn(&Source) -> Shape,
) -> Vec<Change> {
    let timeline = &*timeline.unlocked();
    let end = |clip: &Clip| {
        let of = [(lefts, End::Finish), (rights, End::Start)];
        let of = of.into_iter().find(|(ids, _)| ids.contains(&clip.id));
        of.map(|(_, end)| end)
    };
    let (mut low, mut high) = (Frames::MIN, Frames::MAX);
    for (clip, end) in timeline.clips().filter_map(|c| Some((c, end(c)?))) {
        let left = source_left(clip, end, timeline.fps, shape(&clip.source).seconds);
        match (left, end) {
            (None, _) => {}
            (Some(left), End::Start) => low = low.max(-left),
            (Some(left), End::Finish) => high = high.min(left),
        }
    }
    let rolled = |by: Frames| {
        let mut changes = Vec::new();
        for row in &timeline.rows {
            for (clip, end) in row.clips.iter().filter_map(|c| Some((c, end(c)?))) {
                changes.push(Change::Put {
                    row: row.id,
                    clip: trimmed(clip.clone(), end, by, timeline),
                });
            }
        }
        changes
    };
    let by = as_far(by.clamp(low, high), |by| {
        timeline.apply(&rolled(by)).is_ok()
    });
    if by == 0 { Vec::new() } else { rolled(by) }
}

/// `ids` and what is linked to them, and every clip that has to go for those to go `by` frames
/// later and meet nothing.
pub(super) fn pushed(timeline: &Timeline, ids: &BTreeSet<ClipId>, by: Frames) -> BTreeSet<ClipId> {
    let mut ids = timeline.with_links(ids);
    loop {
        let pairs = timeline.rows.iter().flat_map(|row| row.clips.windows(2));
        let hit = pairs.filter(|pair| {
            let into = pair[0].end() + by > pair[1].start;
            into && ids.contains(&pair[0].id) && !ids.contains(&pair[1].id)
        });
        let hit: Vec<ClipId> = hit.map(|pair| pair[1].id).collect();
        if hit.is_empty() {
            return ids;
        }
        ids.extend(hit);
        ids = timeline.with_links(&ids);
    }
}

/// How long a frozen frame is, in seconds.
pub const FROZEN: f64 = 2.0;

/// Stop a video on the frame it shows at `at`, for [`FROZEN`], and go on from there: it is cut,
/// the frame is between the halves as a clip of its own, and what is after it on the row goes
/// later by as much, with what is linked to it and what that would run into. The clip that is the
/// frame is named with the changes. `None` where there is no video at `at` or it is crossing.
pub fn freezing(timeline: &Timeline, id: ClipId, at: Frames) -> Option<(Vec<Change>, ClipId)> {
    let timeline = &*timeline.unlocked();
    let (row, clip) = timeline.find(id)?;
    let here = row.clips.iter().filter(|c| c.holds(at)).count();
    let plays = matches!(clip.source, Source::Video(_)) && clip.speed != 0.0;
    if !plays || !clip.holds(at) || here > 1 {
        return None;
    }
    let mut still = clip.clone();
    still.start = at;
    still.length = timeline.fps.nearest(FROZEN).max(1);
    still.from = clip.second_at(at, timeline.fps).max(0.0);
    (still.link, still.enter) = (None, Enter::default());
    (still.comes, still.goes) = (Way::default(), Way::default());
    for knob in clip.curves.keys() {
        still.set(*knob, clip.knob(*knob, at));
    }
    (still.speed, still.tape, still.fade) = (0.0, false, (0, 0));

    let cut = if crosses(clip, at) {
        super::cutting(timeline, &BTreeSet::from([id]), at)
    } else {
        Vec::new()
    };
    let halves = timeline.apply(&cut).ok()?;
    let clips = &halves.row(row.id)?.clips;
    let after = clips.iter().filter(|c| c.start >= at).map(|c| c.id);
    let after = pushed(&halves, &after.collect(), still.length);
    // One linked to a clip before it would be pushed onto it.
    if clips.iter().any(|c| c.start < at && after.contains(&c.id)) {
        return None;
    }
    still.id = ClipId(halves.next());
    let name = still.id;
    let mut later = shifted(&halves, &after, still.length);
    later.push(Change::Put {
        row: row.id,
        clip: still,
    });
    let then = halves.apply(&later).ok()?;
    let mut ids = named(&cut);
    ids.extend(named(&later));
    Some((restating(timeline, &then, &ids), name))
}

/// A clip playing another file from its beginning, or that of the part of it that is used, where the
/// clip is and as long as it was, or as long as that is. What is set on it stays: its numbers and
/// their keys, its fades and transitions, its patch. The sound linked to a video that is the video's
/// own is the new one's, where that has any. Nothing where the row does not take the file.
pub fn replacing(timeline: &Timeline, id: ClipId, source: &Source, shape: Shape) -> Vec<Change> {
    let timeline = &*timeline.unlocked();
    let Some((row, clip)) = timeline.find(id) else {
        return Vec::new();
    };
    let Some(file) = source.asset().filter(|_| row.takes(source)) else {
        return Vec::new();
    };
    let long = shape.seconds.filter(|_| source.is_timed());
    let long = long.map_or(Frames::MAX, |s| {
        whole(timeline.fps.frames(s - shape.from)).max(1)
    });
    let (was, fps) = (clip.start, timeline.fps);
    // `into` the file, which is where the picture of it is by then.
    let played = |clip: &Clip, source: Source, into: Frames| {
        let mut clip = clip.clone();
        (clip.source, clip.from) = (source, shape.from + fps.seconds(into));
        (clip.speed, clip.tape) = (1.0, false);
        clip.curves.remove(&Knob::Speed);
        motion::keeping(&mut clip, timeline.frame, |clip| {
            clip.length = clip.length.min(long - into);
        });
        clip.fit_fades(End::Start);
        clip
    };
    let mut changes = vec![Change::Put {
        row: row.id,
        clip: played(clip, source.clone(), 0),
    }];
    let own = match (&clip.source, source) {
        (Source::Video(was), Source::Video(_)) if shape.sound => Some(Source::Sound(was.clone())),
        _ => None,
    };
    let linked = timeline.linked(id);
    for row in &timeline.rows {
        let sounds = row.clips.iter().filter(|c| linked.contains(&c.id));
        for sound in sounds.filter(|c| own.as_ref() == Some(&c.source)) {
            let late = (was - sound.start).max(0);
            let sound = trimmed(sound.clone(), End::Start, late, timeline);
            let into = sound.start - was;
            let sound = played(&sound, Source::Sound(file.to_owned()), into);
            changes.push(if sound.length > 0 {
                let row = row.id;
                Change::Put { row, clip: sound }
            } else {
                Change::Take(sound.id)
            });
        }
    }
    // One that is too short for the transition it is in has no place there.
    match timeline.apply(&changes) {
        Ok(then) if then.rows != timeline.rows => changes,
        _ => Vec::new(),
    }
}

/// `ids` and what is linked to them off, neither seen nor heard, or on where all of those are off.
pub fn turning_off(timeline: &Timeline, ids: &BTreeSet<ClipId>) -> Vec<Change> {
    let ids = timeline.with_links(ids);
    let off = !are_off(timeline, &ids);
    setting(timeline, &ids, |clip| clip.off = off)
}

/// Whether all of `ids` are off, but for those on a locked row.
pub fn are_off(timeline: &Timeline, ids: &BTreeSet<ClipId>) -> bool {
    let rows = timeline.rows.iter().filter(|row| !row.locked);
    let mut clips = rows.flat_map(|row| &row.clips);
    clips.all(|clip| clip.off || !ids.contains(&clip.id))
}

/// Every clip that starts at `at` or after it, on every row, and what is linked to one.
pub fn from_on(timeline: &Timeline, at: Frames) -> BTreeSet<ClipId> {
    let after = timeline.clips().filter(|c| c.start >= at);
    timeline.with_links(&after.map(|c| c.id).collect())
}

#[cfg(test)]
mod tests;

/// The one row of `id`'s kind that is on, where the others are off.
pub fn alone(timeline: &Timeline, id: RowId) -> Option<RowId> {
    let kind = timeline.row(id)?.kind;
    let mut on = timeline.rows.iter().filter(|r| r.kind == kind && !r.off);
    on.next().map(|row| row.id).filter(|_| on.next().is_none())
}

/// This row on and every other of its kind off. Where that is how it is already, each as `was`
/// says it was off before, and those it does not name on.
pub fn soloing(timeline: &Timeline, id: RowId, was: &BTreeMap<RowId, bool>) -> Vec<Change> {
    let Some(kind) = timeline.row(id).map(|row| row.kind) else {
        return Vec::new();
    };
    let back = alone(timeline, id) == Some(id);
    let off = |row: &Row| {
        if back {
            was.get(&row.id).copied().unwrap_or(false)
        } else {
            row.id != id
        }
    };
    let rows = timeline.rows.iter().filter(|row| row.kind == kind);
    rows.filter(|row| off(row) != row.off)
        .map(|row| Change::SetRow {
            id: row.id,
            name: row.name.clone(),
            off: off(row),
        })
        .collect()
}
