// SPDX-License-Identifier: AGPL-3.0-or-later

//! Edits of the film that take what is after them along, so none leaves a gap or an overlap.
//!
//! **Two things are done to time.** A stretch of it is taken out ([`taken_out`]), or some is put in
//! ([`put_in`]), and everything on every unlocked row begins where that has it by then: the clips,
//! the marks and the keys of the automation rows. How long a clip is, and what it plays, is not
//! changed by that. Those keys are not the timeline's own, so each edit is given them to move
//! ([`Along`]).
//!
//! **Neither is done under a video that is heard** ([`Along::stays`]): the edit is as it is with
//! nothing going along.
//!
//! **The film** is one row ([`film`]), and only an edit of a clip on it, or of one linked to such a
//! clip, does either. An edit of anything else is [`super`]'s own, and so is every move, and every
//! edit that is given no [`Along`].

use super::commands::frozen;
use super::{
    Change, Lifted, Seated, asked, beside, clear_from, crosses, given, meeting, nearest, restating,
    seated, seats, trimmed,
};
use crate::timeline::automation::Automations;
use crate::timeline::curve::Curve;
use crate::timeline::{
    Clip, ClipId, End, FURTHEST, Frames, Mark, Row, RowId, RowKind, Shape, Source, Timeline,
};
use std::collections::{BTreeSet, HashMap};

/// Where `at` is with the frames `from` up to `to` taken out: what was among them is on the cut.
fn taken_out(at: Frames, (from, to): (Frames, Frames)) -> Frames {
    if at < to {
        at.min(from)
    } else {
        at - (to - from)
    }
}

/// Where `at` is with `long` frames put in at `from`.
fn put_in(at: Frames, from: Frames, long: Frames) -> Frames {
    if at < from { at } else { at + long }
}

/// One thing that is done to time.
#[derive(Debug, Clone, Copy)]
enum Time {
    Out((Frames, Frames)),
    In(Frames, Frames),
}

impl Time {
    /// Where a frame is after it.
    fn when(self, at: Frames) -> Frames {
        match self {
            Self::Out(stretch) => taken_out(at, stretch),
            Self::In(from, long) => put_in(at, from, long),
        }
    }

    /// Move the keys of a row. Those in a stretch that goes go with it.
    fn rekey(self, keys: &mut Curve) {
        if let Self::Out(stretch) = self {
            keys.cut(stretch);
        }
        keys.retime(|at| self.when(at));
    }
}

/// What an edit that ripples has beside the timeline.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Along {
    /// The keys of the automation rows, which are where it has moved them after it.
    pub keys: Automations,
    /// The clip that it has moved nothing for.
    pub stays_for: Option<ClipId>,
}

impl Along {
    /// Whether `time` is left as it is, since a video linked to its own sound is on another row all
    /// the way across. That would stay where it is, and what is after it would not: somebody who is
    /// talking on it would go on over the wrong captions.
    ///
    /// None of `hand` is such a clip, and one on a locked row is. It is told of where the film goes
    /// on after that, if only with the rest of a clip in the hand.
    fn stays(&mut self, timeline: &Timeline, hand: &BTreeSet<ClipId>, time: Time) -> bool {
        let Some(film) = film(timeline) else {
            return false;
        };
        let (from, to) = match time {
            Time::Out(stretch) => stretch,
            Time::In(at, _) => (at, at),
        };
        let is_heard = |clip: &Clip| {
            let Source::Video(file) = &clip.source else {
                return false;
            };
            let linked = timeline.linked(clip.id);
            let mut linked = linked.iter().filter_map(|id| timeline.clip(*id));
            linked.any(|c| matches!(&c.source, Source::Sound(sound) if sound == file))
        };
        let rows = timeline.rows.iter().filter(|row| row.id != film.id);
        let mut clips = rows.flat_map(|row| &row.clips);
        let over = clips.find(|clip| {
            // The first and the last frame that go, or those on either side of what goes in.
            let across = clip.holds(from) && clip.holds(to - 1);
            across && !hand.contains(&clip.id) && is_heard(clip)
        });
        let mut after = film.clips.iter().filter(|c| c.end() > to);
        if after.any(|c| c.start <= from || !hand.contains(&c.id)) {
            self.stays_for = over.map(|clip| clip.id).or(self.stays_for);
        }
        over.is_some()
    }
}

impl From<Automations> for Along {
    fn from(keys: Automations) -> Self {
        Self {
            keys,
            stays_for: None,
        }
    }
}

/// The row that ripples: the first one out from the middle with a picture on it that is not words.
/// None does where that is locked, and no other is the film in its place. It is that with nothing
/// seen on it as well ([`Timeline::unlocked`]).
pub fn film(timeline: &Timeline) -> Option<&Row> {
    let mut rows = timeline.outward(RowKind::Picture).into_iter();
    let film = rows.find(|row| {
        let locked = row.locked && row.captions.is_none();
        locked || !row.clips.iter().all(|c| is_words(&c.source))
    });
    film.filter(|row| !row.locked)
}

fn is_words(source: &Source) -> bool {
    matches!(source, Source::Text(_))
}

/// The film, and how far out it is.
fn film_at(timeline: &Timeline) -> Option<(usize, &Row)> {
    let film = film(timeline)?;
    let rows = timeline.outward(RowKind::Picture);
    let level = rows.iter().position(|row| row.id == film.id)?;
    Some((level, film))
}

/// `then`, which is `was` with some clips changed where they begin, with every clip but `stays` and
/// all of `keys` where they are after `time`, one thing after another.
///
/// What is linked to a clip on a row before its own, the film being the first, goes as far as that
/// does and not by that: a sound that begins ahead of its picture stays with it. **No two clips
/// come to cross that did not, or for longer.** One that would is later on its row, or, where it is
/// to stay with another, begins as much later in what it plays.
fn moved(
    was: &Timeline,
    mut then: Timeline,
    stays: Option<ClipId>,
    time: &[Time],
    keys: &mut Automations,
) -> Timeline {
    let when = |at: Frames| time.iter().fold(at, |at, time| time.when(at));
    for (_, keys) in keys {
        for time in time {
            time.rekey(keys);
        }
    }
    let (meeting, fps) = (meeting(was), was.fps);
    let were: HashMap<ClipId, &Clip> = was.clips().map(|c| (c.id, c)).collect();
    let film = film(was).map(|row| row.id);
    let mut rows: Vec<&mut Row> = then.rows.iter_mut().collect();
    rows.sort_by_key(|row| Some(row.id) != film);
    // The clips of each link that go by `time`, as they were, and how far each went.
    let mut leads: HashMap<u32, Vec<(&Clip, Frames)>> = HashMap::new();
    for row in rows {
        let mut went = Vec::new();
        let mut done: Vec<Clip> = Vec::new();
        for mut clip in std::mem::take(&mut row.clips) {
            let was = were[&clip.id];
            let together = |lead: &Clip| lead.end().min(was.end()) - lead.start.max(was.start);
            let lead = was.link.and_then(|link| {
                let of = leads.get(&link)?.iter();
                Some(of.max_by_key(|(lead, _)| together(lead))?.1)
            });
            let start = clip.start;
            clip.start = match lead {
                Some(by) => start + by,
                None if stays == Some(clip.id) => start,
                None => when(start),
            };
            let (least, over) = room(&done, &clip, &meeting);
            let late = least - clip.start;
            if late > 0 && lead.is_some() && clip.length - late > over {
                clip = trimmed(clip, End::Start, late, fps);
            } else {
                clip.start = clip.start.max(least);
            }
            if let (None, Some(link)) = (lead, was.link) {
                went.push((link, (was, clip.start - start)));
            }
            done.push(clip);
        }
        row.clips = done;
        for (link, lead) in went {
            leads.entry(link).or_default().push(lead);
        }
    }
    then.marks = marks(&was.marks, when);
    then
}

/// The first frame a clip may begin on after `done`, which are on its row already, and how many it
/// is over the last of them there: as many as it was, where the two are as long as that.
fn room(
    done: &[Clip],
    clip: &Clip,
    meeting: &HashMap<ClipId, (ClipId, Frames)>,
) -> (Frames, Frames) {
    let Some(last) = done.last() else {
        return (0, 0);
    };
    let over = meeting.get(&clip.id).filter(|(id, _)| *id == last.id);
    let over = over.map_or(0, |(_, over)| *over);
    let over = over.min(last.length - 1).min(clip.length - 1);
    let before = done.iter().nth_back(1).map_or(0, Clip::end);
    ((last.end() - over).max(before), over)
}

/// The marks where `when` has them. A frame has one, and a name is what a hand gave it.
fn marks(was: &[Mark], when: impl Fn(Frames) -> Frames) -> Vec<Mark> {
    let mut marks: Vec<Mark> = Vec::new();
    for mark in was {
        let at = when(mark.at);
        match marks.last_mut().filter(|last| last.at == at) {
            Some(last) if last.name.is_empty() => last.name.clone_from(&mark.name),
            Some(_) => {}
            None => marks.push(Mark {
                at,
                name: mark.name.clone(),
            }),
        }
    }
    marks
}

/// Everything that is different in `then`, which came of `now`: what a moment of a drag has left to
/// change, where the drag moves more than the hand has.
pub fn between(now: &Timeline, then: &Timeline) -> Vec<Change> {
    let (was, is) = (seats(now), seats(then));
    let all = was.keys().chain(is.keys());
    let other = all.filter(|id| was.get(id) != is.get(id)).copied();
    let mut changes = restating(now, then, &other.collect());
    if now.marks != then.marks {
        changes.push(Change::Marks(then.marks.clone()));
    }
    changes
}

/// The clips an edit of `id` is of: itself and what is linked to it. One of the film is alone where
/// some of those are after one another on a row, since time changes in one place.
pub(super) fn group(timeline: &Timeline, id: ClipId) -> BTreeSet<ClipId> {
    let linked = timeline.linked(id);
    let on = |row: &Row| row.clips.iter().filter(|c| linked.contains(&c.id)).count();
    let is_shot = film(timeline).is_some_and(|film| film.clips.iter().any(|c| c.id == id));
    if is_shot && timeline.rows.iter().any(|row| on(row) > 1) {
        BTreeSet::from([id])
    } else {
        linked
    }
}

/// The one clip of the film among `ids`, and where time changes with that end of it: where the clip
/// begins, or ends, or where the next one begins that it crosses into.
fn shot<'a>(
    timeline: &'a Timeline,
    ids: &BTreeSet<ClipId>,
    end: End,
) -> Option<(&'a Clip, Frames)> {
    let clips = &film(timeline)?.clips;
    let mut of = (0..).zip(clips).filter(|(_, c)| ids.contains(&c.id));
    let (at, clip): (usize, _) = of.next()?;
    if of.next().is_some() {
        return None;
    }
    let next = clips.get(at + 1).map_or(Frames::MAX, |next| next.start);
    Some(match end {
        End::Start => (clip, clip.start),
        End::Finish => (clip, clip.end().min(next)),
    })
}

/// How much later clips are while an edit of them alone is worked out, so that their start may go
/// as far back as what they play does.
const AHEAD: Frames = FURTHEST / 2;

/// What `edit` does to a clip and what is linked to it where nothing is in their way, with time
/// taken out or put in at that `end` of it for as much shorter or longer as that has it. The clip
/// begins where it did. `None` where nothing goes `along`: where it is not the film's, or time is left
/// as it is ([`Along::stays`]).
fn resized(
    timeline: &Timeline,
    id: ClipId,
    end: End,
    along: Option<&mut Along>,
    edit: impl Fn(&Timeline) -> Vec<Change>,
) -> Option<Vec<Change>> {
    let along = along?;
    let all = timeline;
    let timeline = &*timeline.unlocked();
    let hand = group(timeline, id);
    let (clip, at) = shot(timeline, &hand, end)?;
    let mut alone = timeline.clone();
    for row in &mut alone.rows {
        row.clips.retain(|c| hand.contains(&c.id));
        row.clips.iter_mut().for_each(|c| c.start += AHEAD);
    }
    let alone = alone.apply(&edit(&alone)).ok()?;
    let now = alone.clip(clip.id)?;
    let (longer, back) = (now.length - clip.length, now.start - clip.start);
    let time = match (longer, end) {
        (0, _) => None,
        (1.., _) => Some(Time::In(at, longer)),
        (_, End::Start) => Some(Time::Out((at, at - longer))),
        (_, End::Finish) => Some(Time::Out((at + longer, at))),
    };
    if time.is_some_and(|time| along.stays(all, &hand, time)) {
        return None;
    }
    let mut then = timeline.clone();
    for row in &mut then.rows {
        row.clips.retain_mut(|clip| {
            let now = alone.clip(clip.id).cloned();
            let stays = now.is_some() || !hand.contains(&clip.id);
            if let Some(mut now) = now {
                now.start -= back;
                *clip = now;
            }
            stays
        });
    }
    let keys = &mut along.keys;
    let then = moved(timeline, then, Some(clip.id), time.as_slice(), keys);
    Some(between(timeline, &then))
}

/// What `edit` does to a clip and what is linked to it, whatever is after it: another speed, or
/// another length.
pub fn resizing(
    timeline: &Timeline,
    id: ClipId,
    along: Option<&mut Along>,
    edit: impl Fn(&Timeline) -> Vec<Change>,
) -> Vec<Change> {
    resized(timeline, id, End::Finish, along, &edit).unwrap_or_else(|| edit(timeline))
}

/// A clip playing another file ([`super::replacing`]).
pub fn replacing(
    timeline: &Timeline,
    id: ClipId,
    (source, shape): (&Source, Shape),
    along: Option<&mut Along>,
) -> Vec<Change> {
    resizing(timeline, id, along, |timeline| {
        super::replacing(timeline, id, source, shape)
    })
}

/// One end of a clip and of what is linked to it at `to` ([`super::trimming`]). **A clip of the film
/// begins where it did**: its start at `to` is what it plays there, from where it began.
pub fn trimming(
    timeline: &Timeline,
    id: ClipId,
    end: End,
    to: Frames,
    along: Option<&mut Along>,
    shape: impl Fn(&Source) -> Shape,
) -> Vec<Change> {
    let trimmed = resized(timeline, id, end, along, |alone| {
        super::trimming(alone, id, end, to + AHEAD, &shape)
    });
    trimmed.unwrap_or_else(|| super::trimming(timeline, id, end, to, shape))
}

/// The clip of the film under `at` that a trim to there is of: where any of `ids` is under it, one
/// of those. Where two cross there it is the one coming in for a start and the one going for an end.
pub fn under(timeline: &Timeline, ids: &BTreeSet<ClipId>, end: End, at: Frames) -> Option<ClipId> {
    let asked = asked(timeline, ids, at);
    let timeline = timeline.unlocked();
    let clips = film(&timeline)?.clips.iter();
    let mut clips = clips.filter(|c| crosses(c, at) && asked(c));
    let clip = match end {
        End::Start => clips.next_back(),
        End::Finish => clips.next(),
    };
    clip.map(|c| c.id)
}

/// Take `ids` and what is linked to them out, and with each clip of the film the time it was on
/// alone, but for that of one whose time stays ([`Along::stays`]).
pub fn removing(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    along: Option<&mut Along>,
) -> Vec<Change> {
    let all = timeline;
    let timeline = &*timeline.unlocked();
    let gone = timeline.with_links(ids);
    let removed = super::removing(timeline, &gone);
    let (Some(along), Some(film)) = (along, film(timeline)) else {
        return removed;
    };
    let Ok(then) = timeline.apply(&removed) else {
        return removed;
    };
    let mut out: Vec<Time> = Vec::new();
    // What is before a clip is on as far as this, and of what goes no more is counted twice.
    let mut end = 0;
    for (i, clip) in film.clips.iter().enumerate() {
        if gone.contains(&clip.id) {
            let next = film.clips[i + 1..].iter().find(|c| !gone.contains(&c.id));
            let to = next.map_or(clip.end(), |next| clip.end().min(next.start));
            let from = clip.start.max(end);
            let time = Time::Out((from, to));
            if from < to && !along.stays(all, &gone, time) {
                out.push(time);
            }
        }
        end = clip.end();
    }
    // The last first, so where each of the others is has not changed by its turn.
    out.reverse();
    let then = moved(timeline, then, None, &out, &mut along.keys);
    between(timeline, &then)
}

/// Close the empty stretch of a row that `at` is in ([`super::closing`]): on the film the time it is
/// goes with it, or none of it does ([`Along::stays`]).
pub fn closing(
    timeline: &Timeline,
    row: RowId,
    at: Frames,
    along: Option<&mut Along>,
) -> Vec<Change> {
    let all = timeline;
    let timeline = &*timeline.unlocked();
    let film = film(timeline).filter(|film| film.id == row);
    let (Some(along), Some(film)) = (along, film) else {
        return super::closing(timeline, row, at);
    };
    let next = film.clips.iter().find(|c| c.end() > at);
    let Some(next) = next.filter(|next| next.start > at) else {
        return Vec::new();
    };
    let before = film.clips.iter().rfind(|c| c.end() <= at);
    let gap = Time::Out((before.map_or(0, Clip::end), next.start));
    if along.stays(all, &BTreeSet::new(), gap) {
        return Vec::new();
    }
    let then = moved(timeline, timeline.clone(), None, &[gap], &mut along.keys);
    between(timeline, &then)
}

/// What an edit changes, and the clips it puts down.
type Put = (Vec<Change>, Vec<ClipId>);

/// The place nearest to `at` where the film has no clip or one ends: nothing goes into a clip.
fn cut(film: &Row, at: Frames) -> Frames {
    let after = film.clips.partition_point(|c| c.start + c.end() <= 2 * at);
    let next = film.clips.get(after).map_or(at, |next| at.min(next.start));
    let before = after.checked_sub(1).map_or(0, |i| film.clips[i].end());
    next.max(before)
}

/// The timeline with the film free from `at`, which is a [`cut`], for `long` frames, and the keys as
/// they are then. As much time is put in as is lacking for that, so an empty stretch is filled first.
/// `None` where time is left as it is ([`Along::stays`]).
fn opened(
    timeline: &Timeline,
    (at, long): (Frames, Frames),
    along: &mut Along,
) -> Option<(Timeline, Automations)> {
    let open = &*timeline.unlocked();
    let next = film(open)?.clips.iter().find(|c| c.end() > at);
    let next = next.filter(|next| next.start < at + long);
    let time = next.map(|next| Time::In(at.min(next.start), at + long - next.start));
    if time.is_some_and(|time| along.stays(timeline, &BTreeSet::new(), time)) {
        return None;
    }
    let mut keys = along.keys.clone();
    let then = moved(open, open.clone(), None, time.as_slice(), &mut keys);
    Some((then, keys))
}

/// `media` one after another as [`super::placing`] puts them down, and where the first picture goes
/// on the film, in at the [`cut`] nearest to `at`.
pub fn placing(
    timeline: &Timeline,
    media: &[(Source, Shape)],
    (at, level): (Frames, usize),
    along: Option<&mut Along>,
) -> Put {
    let placed = along.and_then(|along| placed(timeline, media, (at, level), along));
    placed.unwrap_or_else(|| super::placing(timeline, media, at, level))
}

/// `None` where it does not go on the film, or time is left as it is.
fn placed(
    timeline: &Timeline,
    media: &[(Source, Shape)],
    (at, level): (Frames, usize),
    along: &mut Along,
) -> Option<Put> {
    let open = &*timeline.unlocked();
    let mut sources = media.iter().map(|(source, _)| source);
    let first = sources.find(|source| source.kind() == RowKind::Picture)?;
    let (on, film) = film_at(open)?;
    if is_words(first) || nearest(open, first, level) != on {
        return None;
    }
    let at = cut(film, at);
    let long = media.iter().map(|(s, shape)| given(open.fps, s, *shape));
    let (free, keys) = opened(timeline, (at, long.sum()), along)?;
    let (changes, ids) = super::placing(&free, media, at, level);
    let then = free.apply(&changes).ok()?;
    along.keys = keys;
    Some((between(open, &then), ids))
}

/// `media` that is added and not let go of anywhere, `from` being the playhead's frame: in there, or
/// after the clip of the film that is on it. A sound alone is for beside what is there.
pub fn adding(
    timeline: &Timeline,
    media: &[(Source, Shape)],
    from: Frames,
    along: Option<&mut Along>,
) -> Put {
    let added = along.and_then(|along| {
        let (level, film) = film_at(timeline)?;
        placed(timeline, media, (past(film, from), level), along)
    });
    added.unwrap_or_else(|| {
        let at = clear_from(timeline, media, from);
        super::placing(timeline, media, at, 0)
    })
}

/// `at`, or the end of the clip of the film that it is inside of.
fn past(film: &Row, at: Frames) -> Frames {
    let inside = film.clips.iter().rfind(|c| crosses(c, at));
    inside.map_or(at, Clip::end)
}

/// Copies of what was lifted as [`Lifted::pasted`] puts them down, and where some go on the film, in
/// at `at` or after the clip that is on it there.
pub fn pasting(timeline: &Timeline, lifted: &Lifted, at: Frames, along: Option<&mut Along>) -> Put {
    let pasted = along.and_then(|along| pasted(timeline, lifted, at.max(0), along));
    pasted.unwrap_or_else(|| lifted.pasted(timeline, at))
}

/// `None` where none goes on the film, one has no room, or time is left as it is.
fn pasted(timeline: &Timeline, lifted: &Lifted, at: Frames, along: &mut Along) -> Option<Put> {
    let open = &*timeline.unlocked();
    let (level, film) = film_at(open)?;
    let mut clips = lifted.fresh(open);
    let ids: Vec<ClipId> = clips.iter().map(|(_, _, clip)| clip.id).collect();
    let on_film = |(kind, on, _): &Seated| (*kind, *on) == (RowKind::Picture, level);
    let shots = || clips.iter().filter(|c| on_film(c)).map(|(_, _, clip)| clip);
    if shots().all(|clip| is_words(&clip.source)) {
        return None;
    }
    let (start, end) = (shots().next()?.start, shots().next_back()?.end());
    let first = clips.iter().map(|(_, _, clip)| clip.start).min()?;
    let at = cut(film, past(film, at));
    // A sound that begins ahead of its picture has to be on the timeline too.
    let by = (at - start).max(-first);
    let (mut then, keys) = opened(timeline, (at, end + by - at), along)?;
    for (_, _, clip) in &mut clips {
        clip.start += by;
    }
    // The shots first, so what has no room on its row takes none of them off the film.
    let (shots, rest): (Vec<Seated>, Vec<Seated>) = clips.into_iter().partition(on_film);
    let shots = shots
        .into_iter()
        .map(|(_, _, clip)| Change::Put { row: film.id, clip });
    then = then.apply(&shots.collect::<Vec<_>>()).ok()?;
    then = then.apply(&seated(&then, rest, beside)).ok()?;
    if !ids.iter().all(|id| then.clip(*id).is_some()) {
        return None;
    }
    along.keys = keys;
    Some((between(open, &then), ids))
}

/// Copies of `ids` and what is linked to them, in right after the last of them that is on the film,
/// or after them all.
pub fn duplicating(timeline: &Timeline, ids: &BTreeSet<ClipId>, along: Option<&mut Along>) -> Put {
    let (all, lifted) = (timeline.with_links(ids), Lifted::of(timeline, ids));
    let copies = along.and_then(|along| {
        let mut shots = film(timeline)?.clips.iter();
        let shot = shots.rfind(|c| all.contains(&c.id))?;
        pasted(timeline, &lifted, shot.end(), along)
    });
    copies.unwrap_or_else(|| {
        let ends = timeline.clips().filter(|c| all.contains(&c.id));
        lifted.pasted(timeline, ends.map(Clip::end).max().unwrap_or(0))
    })
}

/// Stop a video on its frame at `at` and go on from there ([`super::freezing`]).
pub fn freezing(
    timeline: &Timeline,
    id: ClipId,
    at: Frames,
    along: Option<&mut Along>,
) -> Option<(Vec<Change>, ClipId)> {
    let open = &*timeline.unlocked();
    let (halves, row, still) = frozen(open, id, at)?;
    let time = Time::In(at, still.length);
    if let Some(along) = along
        && film(&halves).is_some_and(|film| film.id == row)
        && !along.stays(timeline, &open.linked(id), time)
    {
        let then = moved(&halves, halves.clone(), None, &[time], &mut along.keys);
        let name = still.id;
        let then = then.apply(&[Change::Put { row, clip: still }]).ok()?;
        return Some((between(open, &then), name));
    }
    super::freezing(timeline, id, at)
}

/// What an end of a clip being trimmed catches on ([`super::catches`]): nothing that goes along with
/// it as it is drawn out.
pub fn catches(timeline: &Timeline, id: ClipId, end: End, playhead: Frames) -> Vec<Frames> {
    let open = timeline.unlocked();
    let hand = group(&open, id);
    let mut stays = timeline.clone();
    if let Some((_, from)) = shot(&open, &hand, end)
        && !Along::default().stays(timeline, &hand, Time::In(from, 1))
    {
        for row in stays.rows.iter_mut().filter(|row| !row.locked) {
            row.clips.retain(|clip| clip.start < from);
        }
        stays.marks.retain(|mark| mark.at < from);
    }
    super::catches(&stays, &hand, playhead)
}

#[cfg(test)]
mod tests;
