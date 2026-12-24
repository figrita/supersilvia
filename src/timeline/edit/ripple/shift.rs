// SPDX-License-Identifier: AGPL-3.0-or-later

//! Clips that are moved: the row closes behind them and opens where they land.
//!
//! So two neighbors trade places. The clips go in at a cut as new ones do ([`super::put`]): the one
//! nearest to where the first of them is held, on the row without them, so one is passed once the
//! hand is half over it. What is after both places is where it was.
//!
//! The film closes by as much as was there. On another row only what followed on comes, so one of a
//! few cutaways is moved without the others.

use super::held::{Did, follow};
use super::put::{closed, cut_on, is_of_film, lacking, lead, opened, set_down};
use super::{along, bare, between, next_to, on_film, refitted, words};
use crate::timeline::edit::commands::as_far;
use crate::timeline::edit::{Change, Seated, beside, lifted, moving_where, nearest, raised};
use crate::timeline::{Clip, ClipId, Frames, Row, Source, Timeline};
use std::collections::{BTreeSet, HashMap, HashSet};

/// `ids` and what is linked to them, the first of them `by` frames along and those of `grabbed`'s
/// kind `out` rows away from the middle, with the row they leave closed and the one they land on
/// opened. Words that are held to the film, and clips from several rows of which none is the
/// film's, go where they are let go of, as with nothing rippling, and the row does not open for
/// them. There only words over words may cross. Anything else in the way of one sends it to another
/// row.
pub fn moving(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    grabbed: ClipId,
    by: Frames,
    out: i32,
) -> Vec<Change> {
    if by == 0 && out == 0 {
        return Vec::new();
    }
    match moved(timeline, ids, grabbed, by, out) {
        Some(then) => between(timeline, &then),
        None => {
            let held = words(timeline);
            let clear = |stays: &Clip, new: &Clip| {
                let words = matches!(new.source, Source::Text(_)) && held.contains(&stays.id);
                words || beside(stays, new)
            };
            moving_where(timeline, ids, grabbed, (by, out), clear)
        }
    }
}

/// `None` where they go as with nothing rippling, and the timeline as it is where they have no
/// place.
fn moved(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    grabbed: ClipId,
    by: Frames,
    out: i32,
) -> Option<Timeline> {
    let hand = timeline.with_links(ids);
    let were = lifted(timeline, &hand);
    let (kind, level) = lead(&were)?;
    let home = timeline.outward(kind)[level];
    let from_film = on_film(timeline, &hand);
    if !from_film && !is_one(home, &were) {
        return None;
    }
    // Where each goes: how far out, and then when.
    let (raised, _) = raised(timeline, &hand, grabbed, out);
    let further: HashMap<ClipId, i64> = (were.iter().zip(&raised))
        .map(|((_, was, clip), (_, on, _))| (clip.id, *on as i64 - *was as i64))
        .collect();
    let mut leads = were
        .iter()
        .filter(|(of, on, _)| (*of, *on) == (kind, level));
    let (_, _, first) = leads.next()?;
    let onto = |clip: &Clip, from: usize| (from as i64 + further[&clip.id]).max(0) as usize;
    let to = onto(first, level);
    let rows = timeline.outward(kind);
    let row = rows.get(nearest(timeline, &first.source, to));
    let to_film = row.is_some_and(|row| is_of_film(timeline, row, &first.source));
    let start = first.start + by;

    let mut clips = if to_film {
        closed(timeline.fps, &were, (kind, level))
    } else {
        were.clone()
    };
    for (_, on, clip) in &mut clips {
        *on = onto(clip, *on);
    }
    let on_home: HashSet<ClipId> = home.clips.iter().map(|c| c.id).collect();
    let held = || clips.iter().filter(|(_, _, c)| on_home.contains(&c.id));
    let from = held().map(|(_, _, c)| c.start).min()?;
    let long = held().map(|(_, _, c)| c.end()).max()? - from;

    let film = from_film || to_film;
    let ground = if film {
        bare(timeline)
    } else {
        timeline.clone()
    };
    let there = ground.clips().filter(|c| hand.contains(&c.id));
    let gone: Vec<Change> = there.map(|c| Change::Take(c.id)).collect();
    let rest = ground.apply(&gone).ok()?;
    let rest = match ground.row(home.id) {
        Some(home) => closed_up(rest, home, &hand, from_film),
        None => rest,
    };
    let cut = row.and_then(|row| Some(cut_on(rest.row(row.id)?, start, to_film)));
    let at = cut.map_or(start.max(0), |cut| cut.at);
    for (_, _, clip) in &mut clips {
        clip.start += at - from;
        if clip.start < 0 {
            return Some(timeline.clone());
        }
    }
    let mut then = match cut {
        Some(cut) => {
            // What came up to close the row behind them goes back.
            let next = rest.row(cut.row)?.clips.get(cut.before);
            let was = next.and_then(|next| Some(timeline.clip(next.id)?.start - next.start));
            let by = lacking(&rest, cut, long).max(was.unwrap_or(0));
            opened(&rest, cut, by, to_film)?
        }
        None => rest,
    };
    if film {
        let went = clips.iter().map(|(_, _, c)| (c.id, c.start)).collect();
        let did = Did {
            hand,
            went,
            ..Did::default()
        };
        then = follow(timeline, then, &did);
    }
    set_down(then, clips, (kind, to), cut.map(|cut| cut.row))
}

/// Whether all of these are on `row`, or linked to one of them that is.
fn is_one(row: &Row, clips: &[Seated]) -> bool {
    let ids: HashSet<ClipId> = row.clips.iter().map(|c| c.id).collect();
    let on = |c: &Clip| ids.contains(&c.id);
    let links: BTreeSet<u32> = (clips.iter())
        .filter_map(|(_, _, c)| c.link.filter(|_| on(c)))
        .collect();
    let with = |c: &Clip| c.link.is_some_and(|link| links.contains(&link));
    clips.iter().all(|(_, _, c)| on(c) || with(c))
}

/// `then`, which is the timeline without the clips of `hand`, with what is after each of those on
/// the row `home` earlier by its place there. Off the film only what followed on comes.
pub(super) fn closed_up(
    mut then: Timeline,
    home: &Row,
    hand: &BTreeSet<ClipId>,
    is_film: bool,
) -> Timeline {
    let clips = &home.clips;
    let gone = |clip: &Clip| hand.contains(&clip.id);
    let (mut runs, mut at) = (Vec::new(), 0);
    for run in clips.chunk_by(|a, b| gone(a) == gone(b)) {
        if gone(&run[0]) {
            runs.push(at..at + run.len());
        }
        at += run.len();
    }
    // The last first, so what one moves is past all that are still to be closed.
    for run in runs.into_iter().rev() {
        let end = clips[run.end - 1].end();
        let after = &clips[run.end..];
        let after = if is_film {
            after
        } else {
            &after[..next_to(after, end)]
        };
        let Some(next) = after.first() else {
            continue;
        };
        let before = run.start.checked_sub(1).map_or(0, |i| clips[i].end());
        // A clip linked to one on another row may have come with that already.
        let came = then.clip(next.id).map_or(0, |now| next.start - now.start);
        let by = next.start.min(end) - clips[run.start].start.max(before) - came;
        let ids = |clips: &[Clip]| -> BTreeSet<ClipId> {
            let stay = clips.iter().filter(|c| !gone(c));
            stay.map(|c| c.id).collect()
        };
        let stay = ids(&clips[..run.start]);
        let after = along(&then, &stay, ids(after), next.start - came);
        let earlier = |by: Frames| refitted(&then, Vec::new(), &after, by, is_film);
        let by = as_far(-by.max(0), |by| earlier(by).is_some());
        if let Some(next) = earlier(by) {
            then = next;
        }
    }
    then
}
