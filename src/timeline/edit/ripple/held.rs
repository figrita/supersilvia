// SPDX-License-Identifier: AGPL-3.0-or-later

//! Words and marks that keep their place against the film.
//!
//! It is read off the film before an edit and after it, whatever the edit was: where the picture
//! that a word begins over has gone, the word goes. One that begins over what is no longer there
//! begins at the cut, with what is left of it, and one with nothing left goes with its picture.
//!
//! None is put on another. One that would run onto what comes next on its row ends there, and one
//! with something in its place that is not held begins after that.

use super::{film, is_held};
use crate::timeline::edit::trimmed;
use crate::timeline::{Clip, ClipId, End, Fps, Frames, Mark, Row, RowKind, Timeline};
use std::collections::{BTreeSet, HashMap};

/// What a hand did to a timeline, as far as its rows do not say it themselves.
#[derive(Debug, Default)]
pub(super) struct Did {
    /// The clips it was done to. Words on a row with one of them are that row's own.
    pub hand: BTreeSet<ClipId>,
    /// How many frames of each were cut from its start.
    pub cut: Frames,
}

/// A clip of the film as it was, and where it begins and how long it is by now.
struct Piece {
    start: Frames,
    end: Frames,
    now: Option<(Frames, Frames)>,
    /// The first frame of it that is still played.
    from: Frames,
    /// It plays the same part in another time.
    sped: bool,
}

impl Piece {
    /// Where the picture that was on `at` is by now.
    fn at(&self, at: Frames) -> Option<Frames> {
        let (start, length) = self.now?;
        let into = if self.sped {
            let share = length as f64 / (self.end - self.start) as f64;
            (((at - self.start) as f64 * share).round() as Frames).min(length - 1)
        } else {
            at - self.from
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
            let now = now.get(&clip.id);
            let cut = if did.hand.contains(&clip.id) {
                did.cut
            } else {
                0
            };
            Piece {
                start: clip.start,
                end: clip.end(),
                now: now.map(|now| (now.start, now.length)),
                from: clip.start + cut,
                sped: now.is_some_and(|now| now.speed != clip.speed),
            }
        });
        let end = then.row(row.id).map_or(0, Row::end);
        Self {
            pieces: pieces.collect(),
            later: end - row.end(),
        }
    }

    /// Whether every picture is where it was.
    fn stands(&self) -> bool {
        let stands = |p: &Piece| p.now == Some((p.start, p.end - p.start)) && p.from == p.start;
        self.later == 0 && self.pieces.iter().all(stands)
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
    fn carry(&self, clip: &Clip, fps: Fps) -> Option<Clip> {
        let from = self.left_of(clip)?;
        let mut now = clip.clone();
        if from > clip.start {
            now = trimmed(now, End::Start, from - clip.start, fps);
        }
        now.start = self.at(from)?;
        let last = clip.end() - 1;
        if let Some(sped) = self.over(from).find(|p| p.sped && p.end > last)
            && let Some(last) = sped.at(last)
        {
            now.length = (last + 1 - now.start).max(1);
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

/// `then`, which an edit made of `began`, with every word and every mark that is held to the film
/// where its picture has gone.
pub(super) fn follow(began: &Timeline, mut then: Timeline, did: &Did) -> Timeline {
    let Some(row) = film(began) else {
        return then;
    };
    let film = Film::new(row, &then, did);
    if film.stands() {
        return then;
    }
    for was in &began.rows {
        let held = |c: &Clip| is_held(Some(row), was, c);
        let touched = |c: &Clip| did.hand.contains(&c.id) && !held(c);
        if was.kind == RowKind::Sound || was.id == row.id || was.clips.iter().any(touched) {
            continue;
        }
        if let Some(is) = then.rows.iter_mut().find(|is| is.id == was.id) {
            let (words, stay): (Vec<Clip>, Vec<Clip>) = is.clips.drain(..).partition(|c| held(c));
            let there: BTreeSet<ClipId> = words.iter().map(|c| c.id).collect();
            let words = was.clips.iter().filter(|c| there.contains(&c.id));
            let words = words.filter_map(|c| film.carry(c, began.fps)).collect();
            laid(was, is, words, &stay);
        }
    }
    let mut marks: Vec<Mark> = Vec::new();
    for mark in &began.marks {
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
    then.marks = marks;
    then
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
