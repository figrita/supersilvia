// SPDX-License-Identifier: AGPL-3.0-or-later

//! Everything that keeps its place against the film.
//!
//! **Every clip on another row that is not linked to one of the film's is held to the picture it
//! begins over**, and so is every mark. It is read off the film before an edit and after it,
//! whatever the edit was. Clips that are linked go together, by the picture among them.
//!
//! Where the picture is gone, what was held to it begins at the cut that is there now. **Words are
//! about the picture and other clips are not**: a line has what is left of it there, and with
//! nothing left it goes with its picture, while a cutaway or a voice is never taken out and never
//! cut short.
//!
//! None is put on another. A clip that would begin before the one in front of it on its row is over
//! begins right after that, and one with no room at its place is there on another row, as one let
//! go of there would be. Of words one that would run onto what comes next ends there.

use super::{film, held, is_held_id};
use crate::timeline::edit::{Seated, beside, lifted, motion, pace, seated, trimmed, whole};
use crate::timeline::{Clip, ClipId, End, Frames, Mark, Row, Timeline};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// What a hand did to a timeline, as far as its rows do not say it themselves.
#[derive(Debug, Default)]
pub(super) struct Did {
    /// The clips it was done to. None of them is held to anything by it.
    pub hand: BTreeSet<ClipId>,
    /// How many frames of each were cut from its start.
    pub cut: Frames,
    /// Where those that were moved begin, which are put down when all else is where it goes.
    pub went: HashMap<ClipId, Frames>,
}

/// A clip of the film as it was, and where it begins and how long it is by now.
struct Piece {
    start: Frames,
    end: Frames,
    now: Option<(Frames, Frames)>,
    /// The first frame of it that is still played.
    from: Frames,
    /// It as it was and as it is, where it plays the same at another speed.
    sped: Option<Box<(Clip, Clip)>>,
}

impl Piece {
    /// How far into it what was on `at` is, where it plays at another speed.
    fn along(&self, at: Frames) -> Option<f64> {
        let (was, now) = &**self.sped.as_ref()?;
        Some(pace::along(was, now, (at - self.start) as f64))
    }

    /// Where the picture that was on `at` is by now.
    fn at(&self, at: Frames) -> Option<Frames> {
        let (start, length) = self.now?;
        let into = match self.along(at) {
            // Its length is whole frames, and the last of them has what is left of the next.
            Some(into) => match whole(into) {
                past if past == length => past - 1,
                into => into,
            },
            None => at - self.from,
        };
        (0..length).contains(&into).then_some(start + into)
    }
}

/// The film as it was and where it has gone.
struct Film {
    pieces: Vec<Piece>,
    /// How much later its end is.
    later: Frames,
}

impl Film {
    fn new(row: &Row, then: &Timeline, did: &Did) -> Self {
        let now: HashMap<ClipId, &Clip> = then.clips().map(|c| (c.id, c)).collect();
        let pieces = row.clips.iter().map(|clip| {
            let went = did.went.get(&clip.id);
            let went = went.map(|start| (*start, clip.length));
            let now = now.get(&clip.id);
            let cut = if did.hand.contains(&clip.id) {
                did.cut
            } else {
                0
            };
            Piece {
                start: clip.start,
                end: clip.end(),
                now: now.map(|now| (now.start, now.length)).or(went),
                from: clip.start + cut,
                sped: now.and_then(|now| {
                    let ramp = clip.ramp().map(|ramp| ramp.later(-cut));
                    let other = now.speed != clip.speed || now.ramp() != ramp.as_ref();
                    let same = now.source == clip.source && now.speed != 0.0 && clip.speed != 0.0;
                    (same && other).then(|| Box::new((clip.clone(), (*now).clone())))
                }),
            }
        });
        let ends = (row.clips.iter()).filter_map(|c| Some(did.went.get(&c.id)? + c.length));
        let end = then.row(row.id).map_or(0, Row::end);
        let end = ends.chain([end]).max().unwrap_or(0);
        Self {
            pieces: pieces.collect(),
            later: end - row.end(),
        }
    }

    /// Those that were on `at`, the one coming in first.
    fn over(&self, at: Frames) -> impl Iterator<Item = &Piece> {
        let first = self.pieces.partition_point(|p| p.end <= at);
        let on = self.pieces[first..].iter().take(2);
        on.rev().filter(move |p| p.start <= at)
    }

    /// Where what was on `at` is by now, or `None` where its picture is gone.
    fn at(&self, at: Frames) -> Option<Frames> {
        if self.over(at).next().is_some() {
            return self.over(at).find_map(|p| p.at(at));
        }
        // Between two of them it stays as far before the next, and after the last as far after it.
        let next = self.pieces.partition_point(|p| p.end <= at);
        let mut before = self.pieces[..next].iter().rev();
        let end = before.find_map(|p| p.now).map_or(0, |(s, long)| s + long);
        let mut after = self.pieces[next..].iter();
        let to = after.find_map(|p| Some(p.now?.0 - (p.start - at)));
        Some(to.unwrap_or(at + self.later).max(end))
    }

    /// Where a clip that begins on `at` goes, and whether what it begins over is still there: then
    /// that is with it, and otherwise at the cut.
    fn place(&self, at: Frames) -> (Frames, bool) {
        if let Some(to) = self.at(at) {
            return (to, true);
        }
        let ends = self.pieces.partition_point(|p| p.start <= at);
        let here = ends.checked_sub(1).map(|i| &self.pieces[i]);
        let begins = here.and_then(|p| p.now.filter(|_| at < p.from));
        let mut before = self.pieces[..ends].iter().rev();
        let last = || {
            before
                .find_map(|p| p.now)
                .map_or(0, |(start, long)| start + long)
        };
        (begins.map_or_else(last, |(start, _)| start), false)
    }

    /// The first frame of `clip` over something that is still there.
    fn left_of(&self, clip: &Clip) -> Option<Frames> {
        let inside = |at: &Frames| (clip.start..clip.end()).contains(at);
        let first = self.pieces.partition_point(|p| p.end <= clip.start);
        let near = self.pieces[first..].iter();
        let near = near.take_while(|p| p.start < clip.end());
        let edges = near.flat_map(|p| [p.start, p.from, p.end]);
        let edges = edges.chain([clip.start]).filter(inside);
        edges.filter(|at| self.at(*at).is_some()).min()
    }

    /// These words where they are to be, or `None` where they were over nothing that is left.
    fn carry(&self, clip: &Clip, began: &Timeline) -> Option<Clip> {
        let from = self.left_of(clip)?;
        let mut now = clip.clone();
        if from > clip.start {
            now = trimmed(now, End::Start, from - clip.start, began);
        }
        now.start = self.at(from)?;
        let over = self.over(from).find(|p| p.end >= clip.end());
        if let Some(over) = over
            && let Some((start, length)) = over.now
            && let Some(begins) = over.along(from)
        {
            // As long as what is shown under it.
            let to = |frames: Frames| -> Frames {
                let on = over.along(from + frames).unwrap_or(begins);
                (on - begins).round() as Frames
            };
            motion::keeping(&mut now, began.frame, |now| {
                now.length = to(now.length).clamp(1, start + length - now.start);
                now.retime_keys(to);
            });
            now.fit_fades(End::Start);
        }
        Some(now)
    }

    /// A mark's place. The one on the first frame of what is gone is at the cut there.
    fn mark(&self, at: Frames) -> Option<Frames> {
        let cut = || match at {
            0 => Some(0),
            at => self.at(at - 1).map(|before| before + 1),
        };
        self.at(at).or_else(cut)
    }
}

/// `then`, which an edit made of `began` without what is [`held`], with all of that and every mark
/// where its picture has gone.
pub(super) fn follow(began: &Timeline, mut then: Timeline, did: &Did) -> Timeline {
    let Some(row) = film(began) else {
        return then;
    };
    let film = Film::new(row, &then, did);
    let held = &held(began) - &did.hand;
    let (words, loose): (BTreeSet<ClipId>, BTreeSet<ClipId>) =
        held.iter().partition(|id| is_held_id(began, **id));
    let mut left = Vec::new();
    for group in groups(&film, lifted(began, &loose)) {
        left.extend(group.put(began, &mut then));
    }
    for was in &began.rows {
        let words = was.clips.iter().filter(|c| words.contains(&c.id));
        let words: Vec<Clip> = words.filter_map(|c| film.carry(c, began)).collect();
        if let Some(is) = then.rows.iter_mut().find(|is| is.id == was.id)
            && !words.is_empty()
        {
            let stay = std::mem::take(&mut is.clips);
            laid(was, is, words, &stay);
        }
    }
    for clips in left {
        if let Ok(next) = then.apply(&seated(&then, clips, beside)) {
            then = next;
        }
    }
    then.marks = marks(&film, &began.marks);
    then
}

fn marks(film: &Film, began: &[Mark]) -> Vec<Mark> {
    let mut marks: Vec<Mark> = Vec::new();
    for mark in began {
        let Some(at) = film.mark(mark.at) else {
            continue;
        };
        let name = mark.name.clone();
        // One frame has one mark, and a name is what a hand gave it.
        match marks.iter_mut().find(|m| m.at == at) {
            Some(there) if there.name.is_empty() => there.name = name,
            Some(_) => {}
            None => marks.push(Mark { at, name }),
        }
    }
    marks.sort_by_key(|mark| mark.at);
    marks
}

/// Clips that go together: one, or those that are linked.
struct Group {
    clips: Vec<Seated>,
    /// How much later they go, and whether what they are over is still there.
    by: Frames,
    there: bool,
}

/// `loose` clips in the order they are put down: those that are still over something first, and
/// from the start on.
fn groups(film: &Film, loose: Vec<Seated>) -> Vec<Group> {
    let mut linked: BTreeMap<u32, Vec<Seated>> = BTreeMap::new();
    let mut all = Vec::new();
    for seat in loose {
        match seat.2.link {
            Some(link) => linked.entry(link).or_default().push(seat),
            None => all.push(vec![seat]),
        }
    }
    all.extend(linked.into_values());
    let mut groups: Vec<Group> = (all.into_iter())
        .map(|clips| {
            // The innermost picture, which is the first, or the first sound.
            let start = clips[0].2.start;
            let least = clips.iter().map(|(_, _, c)| c.start).min().unwrap_or(0);
            let (to, there) = film.place(start);
            let by = (to - start).max(-least);
            Group { clips, by, there }
        })
        .collect();
    groups.sort_by_key(|group| (!group.there, group.clips[0].2.start + group.by));
    groups
}

impl Group {
    /// Put these on their rows in `then`, or give them back at their places where one has no room
    /// there.
    fn put(self, began: &Timeline, then: &mut Timeline) -> Option<Vec<Seated>> {
        let mut by = self.by;
        let at = |by: Frames| {
            let clips = self.clips.iter().cloned();
            clips.map(move |(kind, level, mut clip)| {
                clip.start += by;
                (kind, level, clip)
            })
        };
        let mut seats = Vec::new();
        for (kind, level, clip) in &self.clips {
            let row = began.outward(*kind)[*level];
            let is = then.rows.iter().position(|is| is.id == row.id)?;
            seats.push((row, is));
            // The one that was before it on its row may still be on where it is to begin.
            let was = row.clips.partition_point(|c| c.start < clip.start);
            let before = was.checked_sub(1).map(|i| &row.clips[i]);
            if let Some(before) = before.filter(|_| self.there)
                && let Some(now) = then.rows[is].clips.iter().rfind(|c| c.id == before.id)
                && now.start <= clip.start + self.by
            {
                by = by.max(now.end() - crossed(before, clip) - clip.start);
            }
        }
        let free = at(by).zip(&seats).all(|((_, _, clip), (row, is))| {
            let there = &then.rows[*is].clips;
            let next = there.partition_point(|c| c.start < clip.start);
            let clear = |a: &Clip, b: &Clip| {
                let over = a.end() - b.start;
                let was = |c: &Clip| row.clips.iter().find(|was| was.id == c.id);
                // Two that crossed may cross as far.
                over <= 0
                    || was(a)
                        .zip(was(b))
                        .is_some_and(|(a, b)| over <= crossed(a, b))
            };
            let before = next.checked_sub(1).map(|i| &there[i]);
            before.is_none_or(|before| clear(before, &clip))
                && there.get(next).is_none_or(|next| clear(&clip, next))
        });
        if !free {
            return Some(at(self.by).collect());
        }
        for ((_, _, clip), (_, is)) in at(by).zip(seats) {
            let there = &mut then.rows[is].clips;
            let next = there.partition_point(|c| c.start < clip.start);
            there.insert(next, clip);
        }
        None
    }
}

/// How many frames the first of two that come one after the other on a row is over the second.
fn crossed(first: &Clip, second: &Clip) -> Frames {
    if first.start < second.start {
        (first.end() - second.start).max(0)
    } else {
        0
    }
}

/// Put `words` on `row` beside what `stay`s on it. Two that crossed on the row as it `was` may cross
/// as far.
fn laid(was: &Row, row: &mut Row, mut words: Vec<Clip>, stay: &[Clip]) {
    words.sort_by_key(|clip| clip.start);
    let before: HashMap<ClipId, (Frames, Frames)> = was
        .clips
        .iter()
        .map(|c| (c.id, (c.start, c.end())))
        .collect();
    let crossed = |a: &Clip, b: &Clip| match (before.get(&a.id), before.get(&b.id)) {
        (Some(a), Some(b)) if a.0 < b.0 => (a.1 - b.0).max(0),
        _ => 0,
    };
    for over in [true, false] {
        let may = |a: &Clip, b: &Clip| if over { crossed(a, b) } else { 0 };
        let mut placed: Vec<Clip> = Vec::with_capacity(words.len() + stay.len());
        for (i, word) in words.iter().enumerate() {
            let mut word = word.clone();
            if let Some(last) = placed.last() {
                word.start = word.start.max(last.end() - may(last, &word));
            }
            for there in stay {
                if there.start <= word.start && word.start < there.end() - may(there, &word) {
                    word.start = there.end();
                }
            }
            // Both are in order, so the first of each that begins later is the one it meets.
            let later = |of: &'_ [Clip]| {
                let next = of.iter().find(|next| next.start > word.start);
                next.map(|next| next.start + may(&word, next))
            };
            let ends = [later(stay), later(&words[i + 1..])];
            let end = ends.into_iter().flatten().min();
            if let Some(end) = end.filter(|end| *end < word.end()) {
                word.length = end - word.start;
                word.fit_fades(End::Start);
            }
            placed.push(word);
        }
        placed.extend(stay.iter().cloned());
        placed.sort_by_key(|clip| clip.start);
        row.clips = placed;
        if row.check().is_ok() {
            return;
        }
    }
}
