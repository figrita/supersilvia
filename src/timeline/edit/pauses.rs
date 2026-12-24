// SPDX-License-Identifier: AGPL-3.0-or-later

//! The pauses of somebody talking, cut out.
//!
//! **What is quiet is judged by the clip itself**: by the room between its words and by how loud its
//! voice is, of the part of its file that it plays. So a noisy room is as good as a silent one, as
//! long as the voice stands out of it, and nobody says how quiet a pause is.
//!
//! **What belongs together is cut together.** A pause is one where every sound that is chosen and on
//! is quiet, and it goes out of all of them and of what is linked to them at once, so a picture
//! stays with its voice and two microphones with each other. Nothing is cut where one clip crosses
//! another, or where it fades.

use super::ripple::{self, bare, film, on_film};
use super::{Change, crosses, extracting, from_there, up_to};
use crate::timeline::wave::{SILENT, Wave};
use crate::timeline::ways::Enter;
use crate::timeline::{Clip, ClipId, Fps, Frames, Row, RowKind, Source, Timeline};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::sync::Arc;

/// Levels to a second of what is heard.
const EACH: f64 = 100.0;

/// The least that is a pause, in levels: shorter than half a second is how people talk.
const LEAST: usize = 50;

/// What stays of a pause after a word, which dies away, and before the next, in seconds.
const AFTER: f64 = 0.15;
const BEFORE: f64 = 0.1;

/// How far over the quietest of a clip its room is at most, in decibels, and how far under the
/// loudest of it a voice still is. Whichever is louder is where a pause is under, and never nearer to
/// the voice than the last.
const ROOM: i8 = 8;
const VOICE: i8 = 30;
const NEAR: i8 = 10;

/// A sound is a word where this many levels of it are loud, with no more than the second between
/// them. Less is a knock or a click, in a pause like any other.
const WORD: usize = 5;
const JOINED: usize = 10;

/// What cutting out the pauses comes to.
#[derive(Debug, Clone, Default)]
pub struct Tight {
    pub changes: Vec<Change>,
    /// How many there were, and how many frames of them went.
    pub pauses: usize,
    pub frames: Frames,
    /// Whether what is after each of them came up, all the way.
    pub closed: bool,
    /// What is left of the clips they were cut out of.
    pub pieces: BTreeSet<ClipId>,
}

/// The pauses of the sounds among `ids` cut out, with what is linked to those, and what is after
/// each on the same rows closed up: with everything that is held to the film, where it is
/// `rippling`.
pub fn unpausing(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    rippling: bool,
    wave: impl Fn(&Source) -> Option<Arc<Wave>>,
) -> Tight {
    let timeline = &*timeline.unlocked();
    let is_sound = |clip: &&Clip| ids.contains(&clip.id) && clip.source.kind() == RowKind::Sound;
    let chosen: Vec<&Clip> = timeline.clips().filter(is_sound).collect();
    let hand = timeline.with_links(&chosen.iter().map(|c| c.id).collect());
    // One that is off is not heard, so it says nothing of where it is quiet: it is cut with the rest.
    let on = timeline.rows.iter().flat_map(Row::clips_on);
    let on: Vec<&Clip> = on.filter(is_sound).collect();
    let sounds = if on.is_empty() { chosen } else { on };
    let pauses = stretches(timeline, &sounds, &hand, wave);
    if pauses.is_empty() {
        return Tight::default();
    }
    let apart = taken_apart(timeline, &hand, &pauses);
    let all = closed_up(&apart, rippling);
    let closed = all.is_some();
    let then = all.or_else(|| {
        // Something is in the way: as far as there is room.
        let close = if rippling {
            ripple::removing
        } else {
            extracting
        };
        apart.cut.apply(&close(&apart.cut, &apart.gone)).ok()
    });
    let Some(then) = then else {
        return Tight::default();
    };
    Tight {
        changes: ripple::between(timeline, &then),
        pauses: pauses.len(),
        frames: pauses.iter().map(|p| p.end - p.start).sum(),
        closed,
        pieces: apart.pieces,
    }
}

/// The frames of the timeline that go: where each of `sounds` that is on is quiet, and everything
/// of `hand` may be cut.
fn stretches(
    timeline: &Timeline,
    sounds: &[&Clip],
    hand: &BTreeSet<ClipId>,
    wave: impl Fn(&Source) -> Option<Arc<Wave>>,
) -> Vec<Range<Frames>> {
    let from = sounds.iter().map(|c| c.start).min().unwrap_or(0);
    let to = sounds.iter().map(|c| c.end()).max().unwrap_or(from);
    let mut goes = vec![false; (to - from) as usize];
    let mut set = |frames: Range<Frames>, to_go: bool| {
        let last = goes.len() as Frames;
        let [a, b] = [frames.start, frames.end].map(|at| (at - from).clamp(0, last) as usize);
        goes[a..b.max(a)].fill(to_go);
    };
    let quiet = sounds.iter().map(|clip| {
        let wave = wave(&clip.source).filter(|_| clip.speed != 0.0);
        let heard = wave.map_or_else(Vec::new, |wave| heard(clip, &wave, timeline.fps));
        in_step(timeline, clip, quiet(&heard, clip, timeline.fps))
    });
    let quiet: Vec<Vec<Range<Frames>>> = quiet.collect();
    for pause in quiet.iter().flatten() {
        set(pause.clone(), true);
    }
    // Not where another of them has something to say.
    for (clip, pauses) in sounds.iter().zip(&quiet) {
        let mut at = clip.start;
        for pause in pauses {
            set(at..pause.start, false);
            at = pause.end;
        }
        set(at..clip.end(), false);
    }
    for row in &timeline.rows {
        for clip in row.clips.iter().filter(|c| hand.contains(&c.id)) {
            set(clip.start..clip.start + clip.fade.0, false);
            set(clip.end() - clip.fade.1..clip.end(), false);
        }
        for pair in row.clips.windows(2) {
            let cross = pair[1].start < pair[0].end();
            if cross && pair.iter().any(|c| hand.contains(&c.id)) {
                // With a frame either side, since neither may be all in the crossing.
                set(pair[1].start - 1..pair[0].end() + 1, false);
            }
        }
    }
    let least = timeline.fps.nearest(0.2).max(1);
    let mut at = from;
    let runs = goes.chunk_by(|a, b| a == b).map(|run| {
        let start = at;
        at += run.len() as Frames;
        (run[0], start..at)
    });
    let runs = runs.filter(|(goes, run)| *goes && run.end - run.start >= least);
    runs.map(|(_, run)| run).collect()
}

/// These pauses of a sound, as far as every recording that is linked to it and on with it is there
/// too: an end that sticks out past its picture stays as it is.
fn in_step(timeline: &Timeline, clip: &Clip, pauses: Vec<Range<Frames>>) -> Vec<Range<Frames>> {
    let with = |c: &&Clip| {
        let linked = clip.link.is_some() && c.link == clip.link;
        let recorded = matches!(c.source, Source::Video(_) | Source::Sound(_));
        linked && recorded && c.start < clip.end() && clip.start < c.end()
    };
    let (mut from, mut to) = (clip.start, clip.end());
    for other in timeline.clips().filter(with) {
        (from, to) = (from.max(other.start), to.min(other.end()));
    }
    let pauses = pauses.into_iter();
    let inside = pauses.map(|p| p.start.max(from)..p.end.min(to));
    inside.filter(|p| p.start < p.end).collect()
}

/// How loud a clip's own recording is along it, [`EACH`] to a second of what is heard.
fn heard(clip: &Clip, wave: &Wave, fps: Fps) -> Vec<i8> {
    let long = (fps.seconds(clip.length) * EACH).floor() as usize;
    let second = |i: usize| clip.second_in(fps.frames(i as f64 / EACH), fps);
    let level = |i| {
        let (a, b) = (second(i), second(i + 1));
        // No more of the levels beside it than it has of them.
        wave.level(a.min(b) + 1e-6, a.max(b) - 1e-6)
    };
    (0..long).map(level).collect()
}

/// The pauses in what is `heard` of a clip, as frames of the timeline, without what stays of each.
/// None in one that is quiet all through.
fn quiet(heard: &[i8], clip: &Clip, fps: Fps) -> Vec<Range<Frames>> {
    let Some(line) = line(heard) else {
        return Vec::new();
    };
    let loud: Vec<usize> = (0..heard.len()).filter(|i| heard[*i] >= line).collect();
    let words = loud.chunk_by(|a, b| b - a <= JOINED);
    let words = words.filter(|word| word.len() >= WORD);
    let words: Vec<(usize, usize)> = words.map(|w| (w[0], w[w.len() - 1] + 1)).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let ends = [0].into_iter().chain(words.iter().map(|w| w.1));
    let starts = words.iter().map(|w| w.0).chain([heard.len()]);
    let pauses = ends.zip(starts).filter(|(a, b)| b - a >= LEAST);
    let at = |i: usize, off: f64| fps.frames(i as f64 / EACH + off);
    let pauses = pauses.map(|(a, b)| {
        let from = match a {
            0 => 0,
            a => at(a, AFTER).ceil() as Frames,
        };
        let to = if b == heard.len() {
            clip.length
        } else {
            at(b, -BEFORE).floor() as Frames
        };
        clip.start + from..clip.start + to
    });
    pauses.filter(|p| p.start < p.end).collect()
}

/// The level a pause stays under. The quietest of what is heard is the room, even where nobody
/// pauses: between two syllables there is nothing else.
fn line(heard: &[i8]) -> Option<i8> {
    // A file may be silent altogether where nothing was recorded, which says nothing of the room.
    let mut heard: Vec<i8> = heard.iter().copied().filter(|l| *l > -90).collect();
    heard.sort_unstable();
    let last = heard.len().checked_sub(1)?;
    let (room, voice) = (heard[last / 50], heard[last - last / 50]);
    let line = (room + ROOM).max(voice.saturating_sub(VOICE));
    Some(line.min(voice.saturating_sub(NEAR)).max(SILENT + 1))
}

/// A timeline with its pauses as clips of their own.
struct Apart<'a> {
    pauses: &'a [Range<Frames>],
    cut: Timeline,
    /// The pauses.
    gone: BTreeSet<ClipId>,
    /// What stays of the clips.
    pieces: BTreeSet<ClipId>,
}

/// `hand` cut at either end of each of `pauses`. The first piece of a clip that stays is that clip.
/// Those of linked clips that begin together are linked, as with a cut by hand.
fn taken_apart<'a>(
    timeline: &Timeline,
    hand: &BTreeSet<ClipId>,
    pauses: &'a [Range<Frames>],
) -> Apart<'a> {
    let mut next = timeline.next();
    let mut fresh = || {
        next += 1;
        next - 1
    };
    let mut cut = timeline.clone();
    let (mut gone, mut pieces) = (BTreeSet::new(), BTreeSet::new());
    // The link of what is after so many of the pauses, or is one of them.
    let mut links: BTreeMap<(u32, usize, bool), u32> = BTreeMap::new();
    for row in &mut cut.rows {
        for clip in std::mem::take(&mut row.clips) {
            if !hand.contains(&clip.id) {
                row.clips.push(clip);
                continue;
            }
            let mut own = Some(clip.id);
            for mut piece in split(clip, pauses, timeline.fps) {
                let past = pauses.partition_point(|p| p.end <= piece.start);
                let goes = pauses.get(past).is_some_and(|p| p.start <= piece.start);
                let id = if goes { None } else { own.take() };
                piece.id = id.unwrap_or_else(|| ClipId(fresh()));
                if goes || past > 0 {
                    let link = piece.link.map(|link| (link, past, goes));
                    piece.link = link.map(|link| *links.entry(link).or_insert_with(&mut fresh));
                }
                let of = if goes { &mut gone } else { &mut pieces };
                of.insert(piece.id);
                row.clips.push(piece);
            }
        }
    }
    cut.used = next - 1;
    Apart {
        pauses,
        cut,
        gone,
        pieces,
    }
}

/// A clip in the pieces that `pauses` cut it into.
fn split(clip: Clip, pauses: &[Range<Frames>], fps: Fps) -> Vec<Clip> {
    let edges = pauses.iter().flat_map(|p| [p.start, p.end]);
    let edges: Vec<Frames> = edges.filter(|at| crosses(&clip, *at)).collect();
    let (mut pieces, mut left) = (Vec::with_capacity(edges.len() + 1), clip);
    for at in edges {
        let mut later = from_there(&left, at, fps);
        later.enter = Enter::default();
        pieces.push(up_to(&left, at));
        left = later;
    }
    pieces.push(left);
    pieces
}

/// The timeline without its pauses, and with everything after each on the rows it was on as much
/// earlier, all of them at once: a talk of two hours has a thousand. What is linked to a clip that
/// moves goes along. `rippling`, what is held to the film goes with its picture, and on another row
/// only what follows on from a pause comes. `None` where something is in the way.
fn closed_up(apart: &Apart, rippling: bool) -> Option<Timeline> {
    let (cut, gone) = (&apart.cut, &apart.gone);
    let on_film = on_film(cut, gone);
    let mut then = if rippling && on_film {
        bare(cut)
    } else {
        cut.clone()
    };
    let by = apart.earlier(&then, rippling && !on_film);
    for row in &mut then.rows {
        row.clips.retain(|clip| !gone.contains(&clip.id));
    }
    let stays = then.clone();
    for row in &mut then.rows {
        for clip in &mut row.clips {
            clip.start -= by.get(&clip.id).unwrap_or(&0);
        }
        row.clips.sort_by_key(|clip| clip.start);
    }
    then.check().ok()?;
    if !super::commands::apart(&stays, &then, false) {
        return None;
    }
    if !rippling {
        return Some(then);
    }
    if on_film {
        return Some(ripple::over(cut, then, gone));
    }
    // A sound may not tear the pictures apart.
    (film(cut) == film(&then)).then_some(then)
}

impl Apart<'_> {
    /// How many frames of the pauses are over by `at`.
    fn before(&self, at: Frames) -> Frames {
        let over = self.pauses.iter().take_while(|p| p.end <= at);
        over.map(|p| p.end - p.start).sum()
    }

    /// How many frames earlier each clip of `timeline` goes. The pieces go by all that is cut out
    /// before them, so what was in step still is, and what is after a pause on its row by that. With
    /// `next` a gap on a row ends that.
    fn earlier(&self, timeline: &Timeline, next: bool) -> HashMap<ClipId, Frames> {
        let mut earlier: HashMap<ClipId, Frames> = HashMap::new();
        for row in &timeline.rows {
            let closes = row.clips.iter().any(|c| self.gone.contains(&c.id));
            let (mut by, mut end) = (0, 0);
            for clip in &row.clips {
                if next && clip.start > end {
                    by = 0;
                }
                end = end.max(clip.end());
                if self.gone.contains(&clip.id) {
                    by += self.before(clip.end()) - self.before(clip.start);
                } else if self.pieces.contains(&clip.id) && !next {
                    by = self.before(clip.start);
                    earlier.insert(clip.id, by);
                } else if closes {
                    earlier.insert(clip.id, by);
                }
            }
        }
        // The least and the most that those of a link go.
        let mut tied: HashMap<u32, (Frames, Frames)> = HashMap::new();
        for clip in timeline.clips() {
            if let (Some(link), Some(by)) = (clip.link, earlier.get(&clip.id)) {
                let (least, most) = tied.entry(link).or_insert((*by, *by));
                (*least, *most) = ((*by).min(*least), (*by).max(*most));
            }
        }
        let first = self.pauses[0].end;
        let cut = |id: &ClipId| self.gone.contains(id) || self.pieces.contains(id);
        for clip in timeline.clips().filter(|c| !cut(&c.id)) {
            let Some((least, most)) = clip.link.and_then(|link| tied.get(&link)) else {
                continue;
            };
            // One before all of it that is linked to another that stays does too.
            if *least > 0 || clip.start >= first {
                earlier.insert(clip.id, *most);
            }
        }
        earlier
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::set;
    use super::*;
    use crate::timeline::words::Words;
    use crate::timeline::{Mark, RowId};

    const TALK: &str = "assets/talk.mp4";
    const MIC: &str = "assets/mic.wav";

    fn places(row: &Row) -> Vec<(Frames, Frames)> {
        row.clips.iter().map(|c| (c.start, c.end())).collect()
    }

    /// Twenty seconds of a room at this many decibels with somebody talking at these, about -20.
    fn wave(said: &[(f64, f64)], room: i8) -> Arc<Wave> {
        let level = |i: usize| {
            let at = (i as f64 + 0.5) / 100.0;
            if said.iter().any(|(a, b)| (*a..*b).contains(&at)) {
                [-20, -24, -30, -22][i % 4]
            } else {
                room + [0, 1, -1, 2][i % 4]
            }
        };
        Arc::new(Wave {
            rate: 100.0,
            levels: (0..2000).map(level).collect(),
            ..Wave::default()
        })
    }

    /// Two pauses under half a second, one of two seconds, and one at either end.
    const SAID: [(f64, f64); 4] = [(1.0, 4.0), (4.4, 7.0), (9.0, 12.0), (12.3, 18.0)];

    fn said(source: &Source) -> Option<Arc<Wave>> {
        source.asset().map(|_| wave(&SAID, -45))
    }

    /// The talk, 1 with its sound 2, and right after it another shot, 3 with its sound 4.
    fn talk() -> Timeline {
        let mut timeline = Timeline::default();
        let rows = [RowKind::Picture, RowKind::Sound].map(|kind| timeline.outward(kind)[0].id);
        let mut changes = Vec::new();
        for (id, start, length) in [(1, 0, 600), (3, 600, 100)] {
            let sources = [Source::Video(TALK.into()), Source::Sound(TALK.into())];
            for ((n, source), row) in (0..).zip(sources).zip(rows) {
                let mut clip = Clip::new(ClipId(100 + id + n), source, start, length);
                clip.link = Some(200 + id);
                changes.push(Change::Put { row, clip });
            }
        }
        timeline = timeline.apply(&changes).unwrap();
        timeline
    }

    fn cut(timeline: &Timeline, ids: &[u32], rippling: bool) -> (Tight, Timeline) {
        let ids = set(&ids.iter().map(|id| id + 100).collect::<Vec<_>>());
        let tight = unpausing(timeline, &ids, rippling, said);
        let then = timeline.apply(&tight.changes).unwrap();
        (tight, then)
    }

    /// The first word is at 1.0 and the pause before it goes up to 0.9, which is frame 27. The next
    /// is from 7.15, in frame 214, to 8.9, which is frame 267. And the last from 18.15, in frame
    /// 544, to the end.
    #[test]
    fn what_is_said_is_left_with_a_breath_around_it() {
        let timeline = talk();
        for rippling in [false, true] {
            let (tight, then) = cut(&timeline, &[2], rippling);
            assert_eq!((tight.pauses, tight.frames), (3, 27 + 52 + 55));
            assert!(tight.closed);
            for row in &then.rows {
                assert_eq!(
                    places(row),
                    [(0, 188), (188, 466), (466, 566)],
                    "{rippling}"
                );
                assert_eq!(row.clips[0].from, 0.9);
                assert_eq!(row.clips[1].from, 8.9);
            }
            let clips = |i: usize| then.rows.iter().map(move |row| &row.clips[i]);
            for i in 0..3 {
                let links: BTreeSet<_> = clips(i).map(|c| c.link).collect();
                assert_eq!(links.len(), 1, "a picture stays with its sound");
            }
            let links = [0, 1].map(|i| then.rows[0].clips[i].link);
            assert_ne!(links[0], links[1]);
            assert_eq!(then.rows[0].clips[0].id, ClipId(101));
            assert_eq!(tight.pieces.len(), 4);
            // What stays of each is no pause.
            let (again, _) = cut(&then, &[2], rippling);
            assert!(again.changes.is_empty() && again.pauses == 0);
        }
    }

    /// With the voice 14 dB over the room it is as good, and with 6 it cannot be told from it.
    #[test]
    fn a_pause_is_as_quiet_as_the_room_is() {
        let timeline = talk();
        let pauses = |said: &[(f64, f64)], room| {
            let of = |_: &Source| Some(wave(said, room));
            unpausing(&timeline, &set(&[102]), false, of).pauses
        };
        assert_eq!(
            [-85, -60, -45, -34, -26].map(|room| pauses(&SAID, room)),
            [3, 3, 3, 3, 0]
        );
        // Nobody says anything, nobody stops, or nothing is recorded.
        assert_eq!(pauses(&[], -45), 0);
        assert_eq!(pauses(&[(0.0, 20.0)], -45), 0);
        assert_eq!(pauses(&[], -120), 0);
        // A click in a pause is part of it, and a short word is not.
        assert_eq!(pauses(&[(0.0, 7.0), (8.0, 8.03), (9.0, 20.0)], -45), 1);
        assert_eq!(pauses(&[(0.0, 7.0), (8.0, 8.1), (9.0, 20.0)], -45), 2);
        // A file that has not been listened to.
        assert!(
            unpausing(&timeline, &set(&[102]), false, |_| None)
                .changes
                .is_empty()
        );
    }

    /// A second microphone, linked to nothing, hears somebody ask something in the long pause.
    #[test]
    fn a_pause_is_one_in_every_sound_that_is_chosen() {
        let mut timeline = talk();
        let mut row = Row::new(RowId(50), RowKind::Sound);
        row.clips = vec![Clip::new(ClipId(110), Source::Sound(MIC.into()), 0, 600)];
        timeline = timeline.apply(&[Change::AddRow { row, at: 9 }]).unwrap();
        let both = |source: &Source| match source.asset() {
            Some(MIC) => Some(wave(&[SAID[0], SAID[1], (7.4, 8.6), SAID[2], SAID[3]], -50)),
            _ => said(source),
        };
        for rippling in [false, true] {
            let tight = unpausing(&timeline, &set(&[102, 110]), rippling, both);
            assert_eq!((tight.pauses, tight.frames), (2, 27 + 55));
            let then = timeline.apply(&tight.changes).unwrap();
            assert_eq!(places(&then.rows[0]), [(0, 518), (518, 618)]);
            assert_eq!(places(&then.rows[2]), [(0, 518)]);
            assert_eq!(then.rows[2].clips[0].from, 0.9);
        }
        // Off, it is not asked, and is still cut where the first is quiet.
        timeline.rows[2].clips[0].off = true;
        let tight = unpausing(&timeline, &set(&[102, 110]), false, both);
        assert_eq!((tight.pauses, tight.frames), (3, 27 + 52 + 55));
        let then = timeline.apply(&tight.changes).unwrap();
        assert_eq!(places(&then.rows[2]), [(0, 188), (188, 466)]);
        // With nothing on that is chosen, what is there is judged.
        let alone = unpausing(&timeline, &set(&[110]), false, both);
        assert_eq!(alone.pauses, 2);
    }

    /// The next shot comes in over the last second of the talk, which fades in over its first half
    /// second.
    #[test]
    fn nothing_is_cut_where_clips_cross_or_fade() {
        let mut timeline = talk();
        for row in &mut timeline.rows {
            row.clips[1].start = 570;
            row.clips[0].fade.0 = 15;
        }
        let (tight, then) = cut(&timeline, &[2], false);
        // 15 to 27, 215 to 267 and 545 to 569.
        assert_eq!((tight.pauses, tight.frames), (3, 12 + 52 + 24));
        for row in &then.rows {
            let there = [(0, 15), (15, 203), (203, 481), (481, 512), (482, 582)];
            assert_eq!(places(row), there);
        }
    }

    /// A line that is all over the pause, a cutaway after it, a song and a mark.
    #[test]
    fn everything_else_keeps_its_picture_with_ripple_on_and_its_place_without() {
        let mut timeline = talk();
        let mut over = Row::new(RowId(50), RowKind::Picture);
        over.clips = vec![
            Clip::new(ClipId(110), Source::Text(Words::new("line")), 220, 30),
            Clip::new(ClipId(111), Source::Picture("a.png".into()), 300, 60),
        ];
        let mut song = Row::new(RowId(51), RowKind::Sound);
        song.clips = vec![Clip::new(ClipId(112), Source::Sound(MIC.into()), 0, 700)];
        let rows = [
            Change::AddRow { row: over, at: 0 },
            Change::AddRow { row: song, at: 9 },
        ];
        timeline = timeline.apply(&rows).unwrap();
        let name = String::new();
        timeline.marks = vec![Mark { at: 280, name }];
        let (tight, then) = cut(&timeline, &[2], false);
        assert!(tight.closed);
        assert_eq!(
            (&then.rows[0], &then.rows[3]),
            (&timeline.rows[0], &timeline.rows[3])
        );
        assert_eq!(then.marks, timeline.marks);
        let (tight, then) = cut(&timeline, &[2], true);
        assert!(tight.closed);
        // 27 and 52 frames went before them.
        assert_eq!(places(&then.rows[0]), [(221, 281)]);
        assert_eq!(then.marks[0].at, 280 - 79);
        assert_eq!(places(&then.rows[3]), [(0, 700)]);
        assert_eq!(places(&then.rows[1]), [(0, 188), (188, 466), (466, 566)]);
    }

    /// A voice over the pictures, with another one 20 frames after it: with Ripple on it closes up
    /// for itself and the other stays on its picture.
    #[test]
    fn a_voice_over_pictures_leaves_them_where_they_are() {
        let mut timeline = talk();
        let mut voice = Row::new(RowId(50), RowKind::Sound);
        voice.clips = vec![
            Clip::new(ClipId(110), Source::Sound(MIC.into()), 0, 600),
            Clip::new(ClipId(111), Source::Sound(MIC.into()), 620, 30),
        ];
        timeline = timeline
            .apply(&[Change::AddRow { row: voice, at: 9 }])
            .unwrap();
        for (rippling, last) in [(true, 620), (false, 620 - 134)] {
            let (tight, then) = cut(&timeline, &[10], rippling);
            assert!(tight.closed);
            assert_eq!(then.rows[..2], timeline.rows[..2]);
            let voice = [(0, 188), (188, 466), (last, last + 30)];
            assert_eq!(places(&then.rows[2]), voice, "{rippling}");
        }
    }

    /// The shot after the talk is linked to a sound that another is right before: the row cannot
    /// close all the way, and nothing is put on another.
    #[test]
    fn it_closes_as_far_as_there_is_room() {
        let mut timeline = talk();
        let mut row = Row::new(RowId(50), RowKind::Sound);
        let mut held = Clip::new(ClipId(111), Source::Sound(MIC.into()), 600, 50);
        held.link = Some(203);
        row.clips = vec![
            Clip::new(ClipId(110), Source::Sound(MIC.into()), 500, 90),
            held,
        ];
        timeline = timeline.apply(&[Change::AddRow { row, at: 9 }]).unwrap();
        let (tight, then) = cut(&timeline, &[2], false);
        assert!(!tight.closed && tight.pauses == 3);
        assert_eq!(places(&then.rows[2]), [(500, 590), (590, 640)]);
        assert_eq!(then.clip(ClipId(103)).unwrap().start, 590);
        assert_eq!(then.clip(ClipId(104)).unwrap().start, 590);
    }

    /// At twice the speed the long pause is a second of what is heard, from 3.65, in frame 109, to
    /// 4.4. Backwards the word that is before it is the one after it in the file.
    #[test]
    fn a_pause_is_as_long_as_it_is_heard() {
        let mut timeline = talk();
        for row in &mut timeline.rows {
            row.clips.truncate(1);
            (row.clips[0].speed, row.clips[0].length) = (2.0, 300);
        }
        let (_, then) = cut(&timeline, &[2], false);
        let long = &then.rows[0].clips;
        // The first is up to 0.4 seconds in.
        assert_eq!(places(&then.rows[0])[0], (0, 110 - 12));
        assert!((long[1].from - 8.8).abs() < 1e-9, "{}", long[1].from);

        for row in &mut timeline.rows {
            let clip = &mut row.clips[0];
            (clip.speed, clip.length, clip.from) = (-1.0, 600, 599.0 / 30.0);
        }
        let (tight, then) = cut(&timeline, &[2], false);
        assert_eq!(tight.pauses, 3);
        let [first, second] = &then.rows[1].clips[..] else {
            panic!("{:?}", places(&then.rows[1]));
        };
        let last = first.second_at(first.end() - 1, then.fps);
        assert!((8.8..8.9).contains(&last), "{last}");
        assert!((7.0..7.15).contains(&second.from), "{}", second.from);
    }
}
