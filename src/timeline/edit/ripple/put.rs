// SPDX-License-Identifier: AGPL-3.0-or-later

//! What goes in between clips, with what is after it pushed to make the room.
//!
//! A new clip goes in **at a cut**, and never into a clip: let go of over one it goes to the nearer
//! of its ends, and past the end of the film right after it. What is after the cut goes later by
//! what is lacking and no more, so an empty stretch is filled before anything moves.
//!
//! Where the row cannot be opened there, what is put down looks for another row, as with nothing
//! rippling: a sound does not go in between the sounds of the film's own shots, which would take
//! its pictures apart, nor between two parts of a clip that are linked.

use super::held::{Did, follow};
use super::{along, apart, bare, between, film, next_to, refitted};
use crate::timeline::edit::{self, Change, Lifted, Seated, beside, given, nearest, seated};
use crate::timeline::{Clip, ClipId, Fps, Frames, Row, RowId, RowKind, Shape, Source, Timeline};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// What an edit changes, and the clips it puts down.
type Put = (Vec<Change>, Vec<ClipId>);

/// Where something goes in on a row: before the clip this far along it, from this frame on.
#[derive(Debug, Clone, Copy)]
pub(super) struct Cut {
    pub row: RowId,
    pub before: usize,
    pub at: Frames,
}

/// Whether what `source` is goes down on the film, where `row` is the one it goes to: on it, or on
/// what is to be it.
pub(super) fn is_of_film(timeline: &Timeline, row: &Row, source: &Source) -> bool {
    let seen = source.kind() == RowKind::Picture && !matches!(source, Source::Text(_));
    seen && film(timeline).is_none_or(|film| film.id == row.id)
}

/// The cut on `row` that is for something let go of on `at`. On the film none is past its end.
pub(super) fn cut_on(row: &Row, at: Frames, on_film: bool) -> Cut {
    let clips = &row.clips;
    let under = clips.iter().rposition(|c| c.start < at && at < c.end());
    let (before, at) = match under {
        Some(i) if at - clips[i].start < clips[i].end() - at => (i, clips[i].start),
        Some(i) => (i + 1, clips[i].end()),
        None => (clips.partition_point(|c| c.start < at), at),
    };
    let last = before.checked_sub(1).map_or(0, |i| clips[i].end());
    let past = on_film && before == clips.len();
    Cut {
        row: row.id,
        before,
        at: if past { last } else { at.max(last) },
    }
}

/// How much later what is after a cut has to go for `long` frames to be free there.
pub(super) fn lacking(timeline: &Timeline, cut: Cut, long: Frames) -> Frames {
    let next = timeline
        .row(cut.row)
        .and_then(|row| row.clips.get(cut.before));
    next.map_or(0, |next| (cut.at + long - next.start).max(0))
}

/// The timeline with what is after a cut `by` frames later, or off the film what follows on from
/// there. `None` where that cannot make way.
pub(super) fn opened(timeline: &Timeline, cut: Cut, by: Frames, is_film: bool) -> Option<Timeline> {
    if by <= 0 {
        return Some(timeline.clone());
    }
    let clips = &timeline.row(cut.row)?.clips;
    let (stay, after) = clips.split_at(cut.before);
    let after = match after.first() {
        Some(next) if !is_film => &after[..next_to(after, next.start)],
        _ => after,
    };
    let ids = |clips: &[Clip]| -> BTreeSet<ClipId> { clips.iter().map(|c| c.id).collect() };
    let after = along(timeline, &ids(stay), ids(after), cut.at);
    refitted(timeline, Vec::new(), &after, by, is_film)
}

/// The timeline with `long` frames free at a cut, and everything else where its picture is.
fn with_room(timeline: &Timeline, cut: Cut, long: Frames) -> Option<Timeline> {
    let is_film = film(timeline).is_none_or(|film| film.id == cut.row);
    let by = lacking(timeline, cut, long);
    if !is_film {
        return opened(timeline, cut, by, false);
    }
    let then = opened(&bare(timeline), cut, by, true)?;
    Some(follow(timeline, then, &Did::default()))
}

/// `media` one after another at the cut nearest to `at` on the row `level` out, as
/// [`edit::placing`] puts them down, with the room made for them. The pictures go in
/// together, and sounds that come with them after the last.
pub fn placing(timeline: &Timeline, media: &[(Source, Shape)], at: Frames, level: usize) -> Put {
    let put = placed(&timeline.unlocked(), media, at, level);
    put.unwrap_or_else(|| edit::placing(timeline, media, at, level))
}

fn placed(timeline: &Timeline, media: &[(Source, Shape)], at: Frames, level: usize) -> Option<Put> {
    let seen = |(source, _): &(Source, Shape)| source.kind() == RowKind::Picture;
    let (pictures, sounds): (Vec<_>, Vec<_>) = media.iter().cloned().partition(seen);
    let lead = if pictures.is_empty() {
        &sounds
    } else {
        &pictures
    };
    let (first, _) = lead.first()?;
    let long: Frames = (lead.iter())
        .map(|(source, shape)| given(timeline.fps, source, *shape))
        .sum();
    let level = nearest(timeline, first, level);
    let rows = timeline.outward(first.kind());
    let row = rows.get(level)?;
    let cut = cut_on(row, at, is_of_film(timeline, row, first));
    if timeline.clips().next().is_none() {
        // The first video there gives it its frame and its rate.
        return Some(edit::placing(timeline, media, cut.at, level));
    }
    let many = lead.len();
    let open = with_room(timeline, cut, long)?;
    let media = [pictures, sounds].concat();
    let (changes, ids) = edit::placing(&open, &media, cut.at, level);
    let then = open.apply(&changes).ok()?;
    let there = then.row(cut.row)?.clips.iter();
    let there = there.filter(|c| ids.contains(&c.id)).count();
    (there == many).then(|| (between(timeline, &then), ids))
}

/// `media` that is added and not let go of anywhere: in at the cut the playhead's frame is on, or
/// after the clip of the film it is in. A sound alone is for beside what is there.
pub fn adding(timeline: &Timeline, media: &[(Source, Shape)], from: Frames) -> Put {
    if !media.iter().any(|(s, _)| s.kind() == RowKind::Picture) {
        let at = edit::clear_from(timeline, media, from);
        return edit::placing(timeline, media, at, 0);
    }
    let open = timeline.unlocked();
    let film = film(&open);
    let rows = open.outward(RowKind::Picture);
    let level = film.and_then(|film| rows.iter().position(|row| row.id == film.id));
    let at = film.map_or(from, |film| past(film, from));
    placing(timeline, media, at, level.unwrap_or(0))
}

/// `at`, or the end of the clip of `row` that it is inside of.
fn past(row: &Row, at: Frames) -> Frames {
    let under = row.clips.iter().rfind(|c| c.start < at && at < c.end());
    under.map_or(at, Clip::end)
}

/// The row that says where clips held together go: the innermost with a picture on it that is not
/// words, or of sounds alone the innermost of those. `None` for words.
pub(super) fn lead(clips: &[Seated]) -> Option<(RowKind, usize)> {
    let seen = clips.iter().any(|(kind, ..)| *kind == RowKind::Picture);
    let kind = if seen {
        RowKind::Picture
    } else {
        RowKind::Sound
    };
    let leads = clips
        .iter()
        .filter(|(of, _, c)| *of == kind && !matches!(c.source, Source::Text(_)));
    let level = leads.map(|(_, level, _)| *level).min()?;
    Some((kind, level))
}

/// Clips held together, with the empty stretches between those on the row `lead` closed, and the one
/// before the first of them.
pub(super) fn closed(fps: Fps, clips: &[Seated], lead: (RowKind, usize)) -> Vec<Seated> {
    let seats: Vec<&[Seated]> = clips.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)).collect();
    let mut rows: Vec<Row> = (0..)
        .zip(&seats)
        .map(|(n, seats)| {
            let mut row = Row::new(RowId(n), seats[0].0);
            row.clips = seats.iter().map(|(_, _, clip)| clip.clone()).collect();
            row
        })
        .collect();
    // Pictures are counted from the last of them up.
    let sounds = rows.partition_point(|row| row.kind == RowKind::Picture);
    rows[..sounds].reverse();
    let mut held = Timeline {
        fps,
        rows,
        ..Timeline::default()
    };
    let leads = seats.iter().position(|s| (s[0].0, s[0].1) == lead);
    let row = RowId(leads.unwrap_or(0) as u32);
    if let Some(then) = shut(&held, row) {
        held = then;
    } else {
        // One by one, each as far as there is room.
        let gaps: Vec<Frames> = held.row(row).map_or(Vec::new(), |row| {
            let ends = [0].into_iter().chain(row.clips.iter().map(Clip::end));
            let gaps = ends.zip(&row.clips).filter(|(end, next)| *end < next.start);
            gaps.map(|(end, _)| end).collect()
        });
        for at in gaps.into_iter().rev() {
            if let Ok(then) = held.apply(&super::closing(&held, row, at)) {
                held = then;
            }
        }
    }
    // One that had no room left on its row is on a new one, which is out past all of theirs.
    let past = |kind: RowKind| {
        let levels = seats.iter().filter(|s| s[0].0 == kind).map(|s| s[0].1 + 1);
        levels.max().unwrap_or(0)
    };
    let mut clips = Vec::new();
    for kind in [RowKind::Picture, RowKind::Sound] {
        let mut next = past(kind);
        for row in held.outward(kind) {
            let level = seats.get(row.id.0 as usize).map_or(next, |s| s[0].1);
            next = next.max(level + 1);
            clips.extend(row.clips.iter().map(|clip| (kind, level, clip.clone())));
        }
    }
    clips
}

/// The timeline with every empty stretch of the film, which is `row`, closed at once. `None` where
/// something on another row is in the way of that, or a link goes over one of them.
fn shut(timeline: &Timeline, row: RowId) -> Option<Timeline> {
    film(timeline).filter(|film| film.id == row)?;
    let ground = bare(timeline);
    // How much earlier each clip of it goes, and what is linked to it.
    let (mut each, mut links) = (HashMap::new(), HashMap::new());
    let (mut by, mut end) = (0, 0);
    for clip in &ground.row(row)?.clips {
        by += (clip.start - end).max(0);
        end = end.max(clip.end());
        each.insert(clip.id, by);
        if let Some(link) = clip.link
            && links.insert(link, by).is_some_and(|was| was != by)
        {
            return None;
        }
    }
    let ids = ground.clips().map(|c| c.id).collect();
    let earlier = edit::setting(&ground, &ids, |clip| {
        let with = clip.link.and_then(|link| links.get(&link));
        clip.start -= each.get(&clip.id).or(with).copied().unwrap_or(0);
    });
    let then = ground.apply(&earlier).ok()?;
    apart(&ground, &then, false).then(|| follow(timeline, then, &Did::default()))
}

/// Copies of what was lifted, in at the cut that `at` is on or after the clip it is in, as
/// [`Lifted::pasted`] puts them down, with the room made for them. Pictures that go in on the film
/// come one after another.
pub fn pasting(timeline: &Timeline, lifted: &Lifted, at: Frames) -> Put {
    let pasted = pasted(&timeline.unlocked(), lifted, at);
    pasted.unwrap_or_else(|| lifted.pasted(timeline, at))
}

fn pasted(timeline: &Timeline, lifted: &Lifted, at: Frames) -> Option<Put> {
    let clips = lifted.fresh(timeline);
    let stay = clips.into_iter().map(|clip| (clip, 0)).collect();
    put_in(timeline, stay, |row, _| past(row, at.max(0)))
}

/// Copies of `ids` and what is linked to them, in at the cut nearest to where [`super::moving`]
/// would have those go, and otherwise put down as [`edit::copying`] does it. And which is of which.
pub fn copying(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    grabbed: ClipId,
    by: Frames,
    out: i32,
) -> (Vec<Change>, BTreeMap<ClipId, ClipId>) {
    if by == 0 && out == 0 {
        return (Vec::new(), BTreeMap::new());
    }
    let copies = edit::copies(timeline, ids, grabbed, out);
    let which = copies.iter().map(|(of, seat, _)| (*of, seat.2.id));
    let which = which.collect();
    let clips = copies.into_iter().map(|(_, seat, far)| (seat, far));
    match put_in(&timeline.unlocked(), clips.collect(), |_, first| {
        (first + by).max(0)
    }) {
        Some((changes, _)) => (changes, which),
        None => edit::copying(timeline, ids, grabbed, by, out),
    }
}

/// New clips, each with how many rows further out it goes than it says, in at the cut nearest to
/// where `place` has the first of them on its row, given where it begins.
fn put_in(
    timeline: &Timeline,
    clips: Vec<(Seated, i64)>,
    place: impl Fn(&Row, Frames) -> Frames,
) -> Option<Put> {
    let further: HashMap<ClipId, i64> = clips.iter().map(|(seat, far)| (seat.2.id, *far)).collect();
    let onto = |clip: &Clip, from: usize| (from as i64 + further[&clip.id]).max(0) as usize;
    let mut clips: Vec<Seated> = clips.into_iter().map(|(seat, _)| seat).collect();
    let ids: Vec<ClipId> = clips.iter().map(|(_, _, c)| c.id).collect();
    let (kind, level) = lead(&clips)?;
    let leads = clips.iter().filter(|c| (c.0, c.1) == (kind, level));
    let leads: HashSet<ClipId> = leads.map(|(_, _, clip)| clip.id).collect();
    let first = &clips.iter().find(|c| leads.contains(&c.2.id))?.2;
    let (to, start) = (onto(first, level), first.start);
    let rows = timeline.outward(kind);
    let row = rows.get(nearest(timeline, &first.source, to))?;
    let on_film = is_of_film(timeline, row, &first.source);
    if on_film {
        clips = closed(timeline.fps, &clips, (kind, level));
    }
    let held = || clips.iter().filter(|c| leads.contains(&c.2.id));
    let first = held().map(|(_, _, c)| c.start).min()?;
    let long = held().map(|(_, _, c)| c.end()).max()? - first;
    let cut = cut_on(row, place(row, start), on_film);
    for (_, on, clip) in &mut clips {
        *on = onto(clip, *on);
        clip.start += cut.at - first;
        if clip.start < 0 {
            return None;
        }
    }
    let open = with_room(timeline, cut, long)?;
    let then = set_down(open, clips, (kind, to), Some(cut.row))?;
    Some((between(timeline, &then), ids))
}

/// Put `clips` down at their places, those of `lead` first, and those have to come to `row`.
pub(super) fn set_down(
    mut then: Timeline,
    clips: Vec<Seated>,
    lead: (RowKind, usize),
    row: Option<RowId>,
) -> Option<Timeline> {
    let (leads, rest): (Vec<Seated>, Vec<Seated>) =
        clips.into_iter().partition(|c| (c.0, c.1) == lead);
    let ids: Vec<ClipId> = leads.iter().map(|(_, _, c)| c.id).collect();
    let all = then.clips().count() + leads.len() + rest.len();
    let (seen, heard): (Vec<Seated>, Vec<Seated>) =
        rest.into_iter().partition(|c| c.0 == RowKind::Picture);
    // Pictures stay in front of each other as they were. A sound is as good on any row, so those
    // of one row that has no room do not take the others' off theirs.
    let heard = heard.chunk_by(|a, b| a.1 == b.1).map(<[Seated]>::to_vec);
    for clips in [leads, seen].into_iter().chain(heard) {
        then = then.apply(&seated(&then, clips, beside)).ok()?;
    }
    let there = |id: &ClipId| {
        then.find(*id)
            .is_some_and(|(on, _)| row.is_none_or(|row| on.id == row))
    };
    (then.clips().count() == all && ids.iter().all(there)).then_some(then)
}

/// Copies of `ids` and what is linked to them, in right after the last of them.
pub fn duplicating(timeline: &Timeline, ids: &BTreeSet<ClipId>) -> Put {
    let clips = edit::lifted(timeline, &timeline.with_links(ids));
    let lead = lead(&clips);
    let last = |lead: Option<(RowKind, usize)>| {
        let of = clips
            .iter()
            .filter(|c| lead.is_none_or(|lead| (c.0, c.1) == lead));
        of.map(|(_, _, clip)| clip.end()).max()
    };
    pasting(
        timeline,
        &Lifted::of(timeline, ids),
        last(lead).unwrap_or(0),
    )
}
