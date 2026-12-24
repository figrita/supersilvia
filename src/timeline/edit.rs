// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a hand does to a timeline.
//!
//! An [`Edit`] names every clip it changes, whole, and lands all together or not at all
//! ([`Timeline::apply`]). What a gesture comes to is worked out here, from the timeline and the
//! gesture alone: a drag draws what it would do from the same function that says what it did, so
//! the two cannot differ. An edit that takes what is after it along ([`ripple`]) carries that in the
//! same list.
//!
//! **A gesture asks and the row decides.** A clip goes as far as it may: a trim stops where its
//! source runs out or a third clip begins, and a clip put where a row has no room for it goes to
//! the next row out that has, which is made where there is none.

use super::{
    Clip, ClipId, End, Fault, Fps, Frames, Knob, Mark, Row, RowId, RowKind, SPEEDS, Shape, Source,
    Timeline, fitted_speed, ways::Enter, ways::Way, words::Style,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

mod beat;
pub use beat::beating;
mod pauses;
pub use pauses::{Tight, unpausing};
mod pace;
pub use pace::{Keys, Paces, keying, pacing_all};
mod ramp;
pub use ramp::{Ramp, ramp_of, ramping};
mod commands;
use commands::pushed;
pub use commands::{
    FROZEN, alone, are_off, closing, ending, extracting, freezing, from_on, nudging, replacing,
    rolling, rolling_alone, soloing, trimming_to, turning_off,
};
mod crossing;
pub use crossing::{crossing, meeting};
mod dress;
pub use dress::dressing;
mod lasting;
pub use lasting::lasting;
mod layout;
pub use layout::{Cell, Layout, gapping, laying, layout_of, layouts, sharing};
mod level;
pub use level::{dipping, dips, leveling};
mod motion;
pub mod ripple;
pub use motion::{Motion, animating, motion_of};
mod voice;
pub use voice::voicing;

/// One thing an [`Edit`] changes.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// This clip, on this row: a new one, or the one of its name as it is now.
    Put {
        row: RowId,
        clip: Clip,
    },
    Take(ClipId),
    /// A row, at this place down the timeline.
    AddRow {
        row: Row,
        at: usize,
    },
    /// A row and the clips on it.
    RemoveRow(RowId),
    /// All of a row but its clips.
    SetRow {
        id: RowId,
        name: String,
        off: bool,
    },
    /// Whether nothing on a row changes.
    Lock(RowId, bool),
    /// The look of a row of captions, or none for a row that is not one.
    Captions(RowId, Option<Style>),
    MoveRow {
        id: RowId,
        to: usize,
    },
    Frame(u32, u32),
    /// Another rate, with every clip where it was in seconds.
    Fps(Fps),
    Marks(Vec<Mark>),
    Looping(bool),
    Range(Option<(Frames, Frames)>),
}

/// Changes that are one thing to a hand, and one step to undo.
#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    /// What it is called in the Edit menu, after *Undo*: `Move clip`.
    pub name: &'static str,
    pub changes: Vec<Change>,
    /// One of the many a drag sends while it goes on: the ones of one name on the same clips
    /// are one step.
    pub live: bool,
    /// The clips the hand has, where it moves others as well: they are what makes it one drag.
    held: Option<BTreeSet<ClipId>>,
}

impl Edit {
    pub fn new(name: &'static str, changes: Vec<Change>) -> Self {
        Self {
            name,
            changes,
            live: false,
            held: None,
        }
    }

    pub fn live(name: &'static str, changes: Vec<Change>) -> Self {
        Self {
            live: true,
            ..Self::new(name, changes)
        }
    }

    /// The same, sent by a hand that has `ids` and moves whatever else has to go along.
    #[must_use]
    pub fn by(mut self, ids: &BTreeSet<ClipId>) -> Self {
        self.held = Some(ids.clone());
        self
    }

    /// The clips it names.
    pub fn clips(&self) -> BTreeSet<ClipId> {
        named(&self.changes)
    }

    /// Whether it goes on with the drag that `last` was of, and so is one step with it.
    pub fn goes_on(&self, last: &Self) -> bool {
        let of = |edit: &Self| edit.held.clone().unwrap_or_else(|| edit.clips());
        self.live && last.live && self.name == last.name && of(self) == of(last)
    }
}

fn named(changes: &[Change]) -> BTreeSet<ClipId> {
    let clip = |change: &Change| match change {
        Change::Put { clip, .. } => Some(clip.id),
        Change::Take(id) => Some(*id),
        _ => None,
    };
    changes.iter().filter_map(clip).collect()
}

impl Timeline {
    /// This timeline with every change made, in order, or why it cannot be. Only the whole has
    /// to be one a timeline may be, so two clips may trade places.
    pub fn apply(&self, changes: &[Change]) -> Result<Self, Fault> {
        self.may_change(changes)?;
        let mut out = self.clone();
        let mut left = changes;
        while !left.is_empty() {
            let clips = out.lift(left)?;
            for change in &left[..clips.max(1)] {
                out.change(change)?;
            }
            left = &left[clips.max(1)..];
        }
        out.order();
        out.check()?;
        Ok(out)
    }

    /// Whether none of these is of what is on a locked row, or puts a clip there.
    fn may_change(&self, changes: &[Change]) -> Result<(), Fault> {
        let locked = || self.rows.iter().filter(|row| row.locked);
        if locked().next().is_none() {
            return Ok(());
        }
        let rows: HashSet<RowId> = locked().map(|row| row.id).collect();
        let on = locked().flat_map(|row| row.clips.iter().map(|clip| (clip.id, row.id)));
        let on: HashMap<ClipId, RowId> = on.collect();
        let row = |id: &RowId| rows.get(id).copied();
        let of = |change: &Change| match change {
            Change::Put { row: to, clip } => row(to).or_else(|| on.get(&clip.id).copied()),
            Change::Take(id) => on.get(id).copied(),
            Change::RemoveRow(id) | Change::Captions(id, _) => row(id),
            _ => None,
        };
        let refused = changes.iter().find_map(of);
        refused.map_or(Ok(()), |row| Err(Fault::Locked(row)))
    }

    /// Take every clip off its row that the changes from here on put down or take out, up to the
    /// first that is of something else or of one of them again, and say how many those are. All at
    /// once: an edit may name every clip there is. The rows are left out of order.
    fn lift(&mut self, changes: &[Change]) -> Result<usize, Fault> {
        let mut ids: HashSet<ClipId> = HashSet::new();
        let fresh = changes.iter().map_while(|change| match change {
            Change::Put { clip, .. } => ids.insert(clip.id).then_some(None),
            Change::Take(id) => ids.insert(*id).then_some(Some(*id)),
            _ => None,
        });
        let taken: Vec<Option<ClipId>> = fresh.collect();
        if taken.is_empty() {
            return Ok(0);
        }
        let mut there = HashSet::new();
        for row in &mut self.rows {
            row.clips.retain(|clip| {
                let stays = !ids.contains(&clip.id);
                if !stays {
                    there.insert(clip.id);
                }
                stays
            });
        }
        let missing = taken.iter().flatten().find(|id| !there.contains(id));
        missing.map_or(Ok(taken.len()), |id| Err(Fault::NoSuchClip(*id)))
    }

    /// One change, of whose clip [`Self::lift`] has left nothing.
    fn change(&mut self, change: &Change) -> Result<(), Fault> {
        match change {
            Change::Put { row, clip } => {
                self.used = self.used.max(clip.id.0).max(clip.link.unwrap_or(0));
                let row = self.row_mut(*row)?;
                let mut clip = clip.clone();
                clip.settle();
                row.clips.push(clip);
            }
            Change::Take(_) => {}
            Change::AddRow { row, at } => {
                let clips = row.clips.iter();
                let named = clips.map(|c| c.id.0.max(c.link.unwrap_or(0)));
                self.used = named.chain([self.used, row.id.0]).max().unwrap_or(0);
                let mut row = row.clone();
                row.settle();
                self.rows.insert((*at).min(self.rows.len()), row);
            }
            Change::RemoveRow(id) => {
                self.row_mut(*id)?;
                self.rows.retain(|row| row.id != *id);
            }
            Change::SetRow { id, name, off } => {
                let row = self.row_mut(*id)?;
                row.name.clone_from(name);
                row.off = *off;
            }
            Change::Lock(id, locked) => self.row_mut(*id)?.locked = *locked,
            Change::Captions(id, style) => {
                let row = self.row_mut(*id)?;
                row.captions.clone_from(style);
                row.captions.iter_mut().for_each(Style::settle);
            }
            Change::MoveRow { id, to } => {
                let from = self.rows.iter().position(|row| row.id == *id);
                let row = self.rows.remove(from.ok_or(Fault::NoSuchRow(*id))?);
                self.rows.insert((*to).min(self.rows.len()), row);
            }
            Change::Frame(w, h) => self.frame = (*w, *h),
            Change::Fps(fps) => {
                self.order();
                self.retime(*fps);
            }
            Change::Marks(marks) => {
                self.marks.clone_from(marks);
                self.settle();
            }
            Change::Looping(on) => self.looping = *on,
            Change::Range(range) => {
                self.range = *range;
                self.settle();
            }
        }
        Ok(())
    }

    fn row_mut(&mut self, id: RowId) -> Result<&mut Row, Fault> {
        let row = self.rows.iter_mut().find(|row| row.id == id);
        row.ok_or(Fault::NoSuchRow(id))
    }

    /// Every row in order again: once for all that an edit put down and took, since an edit may
    /// name every line of a film.
    fn order(&mut self) {
        for row in &mut self.rows {
            row.clips.sort_by_key(|clip| clip.start);
        }
    }

    /// Every place in `fps` that was one at the rate before, to the nearest frame. Clips that
    /// met still meet, and one too short to keep is moved on by the frame it needs.
    fn retime(&mut self, fps: Fps) {
        let from = std::mem::replace(&mut self.fps, fps);
        let to = |at: Frames| fps.nearest(from.seconds(at));
        let frame = self.frame;
        for row in &mut self.rows {
            // The two clips before: where one begins and both end.
            let (mut start, mut end, mut before) = (-1, 0, 0);
            for clip in &mut row.clips {
                let last = to(clip.end());
                motion::keeping(clip, frame, |clip| {
                    clip.retime_keys(to);
                    clip.start = to(clip.start).max(start + 1).max(before);
                    clip.length = last.max(clip.start + 1).max(end + 1) - clip.start;
                });
                clip.fade = (to(clip.fade.0), to(clip.fade.1));
                clip.fit_fades(End::Start);
                (start, before, end) = (clip.start, end, clip.end());
            }
        }
        for mark in &mut self.marks {
            mark.at = to(mark.at);
        }
        self.range = self
            .range
            .map(|(a, b)| (to(a), to(b)))
            .filter(|(a, b)| a < b);
    }
}

/// Which row, counted from the middle, and the clip.
type Seated = (RowKind, usize, Clip);

/// Every clip of `ids`, with how far out its row is.
fn lifted(timeline: &Timeline, ids: &BTreeSet<ClipId>) -> Vec<Seated> {
    [RowKind::Picture, RowKind::Sound]
        .into_iter()
        .flat_map(|kind| {
            let rows = timeline.outward(kind).into_iter().enumerate();
            rows.flat_map(move |(level, row)| row.clips.iter().map(move |c| (kind, level, c)))
        })
        .filter(|(_, _, clip)| ids.contains(&clip.id))
        .map(|(kind, level, clip)| (kind, level, clip.clone()))
        .collect()
}

/// Clips by how far out they are to be.
type Levels = BTreeMap<usize, Vec<Clip>>;

/// The rows clips of one sort go down on: the ones there are, from the middle out, and where one
/// is made when none of those has the room.
struct Tier<'a> {
    kind: RowKind,
    rows: Vec<&'a Row>,
    /// Where a new one is down the timeline, and its look where these are rows of captions.
    new: usize,
    look: Option<&'a Style>,
    /// The clips by where among `rows` they are to be. Past the last is on a new one.
    clips: Levels,
}

impl<'a> Tier<'a> {
    fn sounds(timeline: &'a Timeline, clips: Levels) -> Self {
        Self {
            kind: RowKind::Sound,
            rows: timeline.outward(RowKind::Sound),
            new: usize::MAX,
            look: None,
            clips,
        }
    }

    /// The rows of captions, for words that are to be on some of them.
    fn lines(timeline: &'a Timeline, clips: Levels) -> Self {
        let all = timeline.outward(RowKind::Picture);
        let levels: Vec<usize> = (0..all.len())
            .filter(|level| all[*level].captions.is_some())
            .collect();
        let on = |level: usize| levels.partition_point(|l| *l < level);
        let front = levels.last().map_or(0, |level| level + 1);
        let top = clips.keys().last().and_then(|level| all.get(*level));
        Self {
            kind: RowKind::Picture,
            rows: levels.iter().map(|level| all[*level]).collect(),
            new: all.len() - front,
            look: top.and_then(|row| row.captions.as_ref()),
            clips: (clips.into_iter().map(|(level, c)| (on(level), c))).collect(),
        }
    }

    /// The rows of pictures as far as the captions in front of where `clips` are to be. What is
    /// let go of over captions, or past the last row, is behind the captions there.
    fn pictures(timeline: &'a Timeline, clips: Levels) -> Self {
        let all = timeline.outward(RowKind::Picture);
        let free = |level: &usize| all[*level].captions.is_none();
        let top = clips.keys().last().map_or(0, |level| level + 1);
        let under = (0..top.min(all.len())).rfind(free);
        let under = under.or_else(|| (0..all.len()).find(free));
        // As far as the captions, or behind them all where nothing else is there.
        let wall = under.map_or(0, |under| {
            let captions = (under..all.len()).find(|level| !free(level));
            captions.unwrap_or(all.len())
        });
        let rows: Vec<&Row> = (0..wall).filter(free).map(|level| all[level]).collect();
        let on = |level: usize| {
            let inside = (0..level.min(all.len())).filter(free).count();
            match all.get(level) {
                Some(row) if row.captions.is_some() => inside.saturating_sub(1),
                Some(_) => inside,
                None => rows.len() + level - all.len(),
            }
        };
        // Those that were on rows of their own stay so, the inner ones giving way.
        let mut placed: Vec<(i64, Vec<Clip>)> = Vec::new();
        for (level, clips) in clips.into_iter().rev() {
            let most = placed.last().map_or(i64::MAX, |(out, _)| out - 1);
            placed.push(((on(level) as i64).min(most), clips));
        }
        let short = placed.last().map_or(0, |(at, _)| (-at).max(0));
        let clips = placed.into_iter();
        Self {
            kind: RowKind::Picture,
            new: all.len() - wall,
            look: None,
            clips: clips.map(|(at, c)| ((at + short) as usize, c)).collect(),
            rows,
        }
    }

    /// Whether `clips` fit on the row `level` out, beside what stays there: all but `lifted`, each
    /// `beside` each of them.
    fn fits(
        &self,
        level: usize,
        clips: &[Clip],
        lifted: &BTreeSet<ClipId>,
        beside: impl Fn(&Clip, &Clip) -> bool,
    ) -> bool {
        if self.rows.get(level).is_some_and(|row| row.locked) {
            return false;
        }
        let mut row = Row::new(RowId(0), self.kind);
        let stay = self.rows.get(level).map_or(&[][..], |r| &r.clips[..]);
        let stay = stay.iter().filter(|c| !lifted.contains(&c.id));
        let mut each = (stay.clone()).flat_map(|c| clips.iter().map(move |new| (c, new)));
        if !each.all(|(stays, new)| beside(stays, new)) {
            return false;
        }
        row.clips = stay.chain(clips).cloned().collect();
        row.clips.sort_by_key(|c| c.start);
        row.check().is_ok()
    }
}

/// A line of captions as it is on `row`, for where it is no longer among them.
fn keep_look(row: &Row, clip: &mut Clip) {
    if let (Some(look), Source::Text(words)) = (&row.captions, &mut clip.source) {
        words.style.clone_from(look);
    }
}

/// The changes that put `clips` down, each on its row or, where any of its sort has no room, all
/// of that sort one further out until they have. Rows that are not there yet are made.
///
/// **Pictures stay behind the captions in front of them**, and a new row of them is made there.
/// Words put on captions are captions: with no room there, on another row of them.
fn seat(timeline: &Timeline, clips: Vec<Seated>) -> Vec<Change> {
    seated(timeline, clips, |_, _| true)
}

/// The same, on rows of which no clip that stays is in the way of one of `clips`: `beside` says so
/// of the two.
fn seated(
    timeline: &Timeline,
    clips: Vec<Seated>,
    beside: impl Fn(&Clip, &Clip) -> bool,
) -> Vec<Change> {
    let lifted: BTreeSet<ClipId> = clips.iter().map(|(_, _, c)| c.id).collect();
    let named = clips
        .iter()
        .map(|(_, _, c)| c.id.0.max(c.link.unwrap_or(0)));
    let mut next = named.chain([timeline.next() - 1]).max().unwrap_or(0) + 1;
    let all = timeline.outward(RowKind::Picture);
    // Words from among pictures are captions where they are put, but not beside lines that are.
    let some = lifted.iter().any(|id| is_line(timeline, *id));
    let line = |level: usize, clip: &Clip| {
        let onto = all.get(level).is_some_and(|row| row.captions.is_some());
        let words = matches!(clip.source, Source::Text(_));
        onto && words && (!some || is_line(timeline, clip.id))
    };
    let (mut sounds, mut lines, mut pictures) = (Levels::new(), Levels::new(), Levels::new());
    for (kind, level, mut clip) in clips {
        let to = if kind == RowKind::Sound {
            &mut sounds
        } else if line(level, &clip) {
            &mut lines
        } else {
            if let Some((row, _)) = timeline.find(clip.id) {
                keep_look(row, &mut clip);
            }
            &mut pictures
        };
        to.entry(level).or_default().push(clip);
    }
    let mut tiers = vec![
        Tier::sounds(timeline, sounds),
        Tier::lines(timeline, lines),
        Tier::pictures(timeline, pictures),
    ];
    // The furthest down first, so what one makes leaves where the next does as it was.
    tiers.sort_by_key(|tier| std::cmp::Reverse(tier.new));

    let mut changes = Vec::new();
    for tier in tiers {
        let Some(top) = tier.clips.keys().last() else {
            continue;
        };
        let fit = |out: &usize| {
            let mut levels = tier.clips.iter();
            levels.all(|(level, clips)| tier.fits(level + out, clips, &lifted, &beside))
        };
        // Past the last row nothing that stays is in the way. Clips held together can be in each
        // other's, as a sound that has become shorter than the one it crossed, and go nowhere.
        let Some(out) = (0..=tier.rows.len()).find(fit) else {
            return Vec::new();
        };
        let mut rows: Vec<RowId> = tier.rows.iter().map(|row| row.id).collect();
        while rows.len() <= top + out {
            let mut row = Row::new(RowId(next), tier.kind);
            row.captions = tier.look.cloned();
            rows.push(row.id);
            next += 1;
            changes.push(Change::AddRow { row, at: tier.new });
        }
        for (level, clips) in tier.clips {
            let row = rows[level + out];
            changes.extend(clips.into_iter().map(|clip| Change::Put { row, clip }));
        }
    }
    changes
}

/// Where a new clip let go of on `at` begins: at the end of the clip that is under it there, on the
/// row it goes to, or on `at` where it is inside none.
pub fn after(timeline: &Timeline, source: &Source, level: usize, at: Frames) -> Frames {
    let rows = timeline.outward(source.kind());
    let row = rows.get(nearest(timeline, source, level));
    let mut under = row.into_iter().flat_map(|row| &row.clips);
    let inside = under.rfind(|c| c.start < at && at < c.end());
    inside.map_or(at, Clip::end)
}

/// Where `media` goes that is added and not let go of anywhere, `from` being the playhead's frame:
/// one after another on the first row that takes them, at the first moment from there on with room
/// for them all. So clips added one by one are one film. A sound alone is for beside what is
/// there, and begins on `from`.
pub fn clear_from(timeline: &Timeline, media: &[(Source, Shape)], from: Frames) -> Frames {
    let seen = || (media.iter()).filter(|(source, _)| source.kind() == RowKind::Picture);
    let Some((first, _)) = seen().next() else {
        return from;
    };
    let long = seen().map(|(source, shape)| given(timeline.fps, source, *shape));
    let long: Frames = long.sum();
    let rows = timeline.outward(RowKind::Picture);
    let row = rows.get(nearest(timeline, first, 0));
    let mut at = from;
    for clip in row.into_iter().flat_map(|row| &row.clips) {
        if at < clip.end() && clip.start < at + long {
            at = clip.end();
        }
    }
    at
}

/// The changes that put new clips down from `at`. **None of them crosses one that is there**: a
/// transition is asked for, or made by a hand on a clip's edge. Let go of over a clip they begin
/// [after](after()) it, where they fit before the next, and otherwise on `at` on the first row
/// further out with the room.
fn landing(timeline: &Timeline, clips: Vec<Seated>, at: Frames) -> Vec<Change> {
    // The pictures say where, and the sounds with them follow.
    let pictures = clips.iter().any(|(kind, ..)| *kind == RowKind::Picture);
    let kind = if pictures {
        RowKind::Picture
    } else {
        RowKind::Sound
    };
    let lead = || clips.iter().filter(|(of, ..)| *of == kind);
    let late = lead().map(|(_, level, clip)| after(timeline, &clip.source, *level, at) - at);
    let late = late.max().unwrap_or(0);
    if late > 0 {
        let mut later = clips.clone();
        for (_, _, clip) in &mut later {
            clip.start += late;
        }
        let changes = seated(timeline, later, beside);
        let rows = timeline.outward(kind);
        let stays = |(_, level, clip): &Seated| {
            let row = rows.get(nearest(timeline, &clip.source, *level));
            let on = |change: &Change, row: RowId| matches!(change, Change::Put { row: to, clip: c } if *to == row && c.id == clip.id);
            row.is_none_or(|row| changes.iter().any(|change| on(change, row.id)))
        };
        if lead().all(stays) {
            return changes;
        }
    }
    seated(timeline, clips, beside)
}

/// Whether a clip that stays and a new one do not cross.
fn beside(stays: &Clip, new: &Clip) -> bool {
    stays.end() <= new.start || new.end() <= stays.start
}

/// The row nearest the one `level` out that takes `source`, inward before outward: where one let
/// go of there goes, as long as there is room.
pub fn nearest(timeline: &Timeline, source: &Source, level: usize) -> usize {
    let rows = timeline.outward(source.kind());
    let takes = |level: &usize| rows.get(*level).is_none_or(|row| row.takes(source));
    let mut near = (0..=rows.len()).flat_map(|far| [level.checked_sub(far), Some(level + far)]);
    near.find_map(|level| level.filter(takes)).unwrap_or(level)
}

/// Whether a clip is on a row of captions.
fn is_line(timeline: &Timeline, id: ClipId) -> bool {
    let found = timeline.find(id);
    found.is_some_and(|(row, _)| row.captions.is_some())
}

/// `ids` and what is linked to them, `by` frames along, and the ones of `grabbed`'s kind `out` rows
/// away from the middle. Lines of captions leave their row only where nothing else that is seen
/// goes with them.
pub fn moving(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    grabbed: ClipId,
    by: Frames,
    out: i32,
) -> Vec<Change> {
    moving_where(timeline, ids, grabbed, (by, out), |_, _| true)
}

/// The same, on rows of which no clip that stays is in the way of one of them: `beside` says so of
/// the two.
fn moving_where(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    grabbed: ClipId,
    (by, out): (Frames, i32),
    beside: impl Fn(&Clip, &Clip) -> bool,
) -> Vec<Change> {
    let timeline = &*timeline.unlocked();
    let (mut clips, out) = raised(timeline, &timeline.with_links(ids), grabbed, out);
    let first = clips.iter().map(|(_, _, c)| c.start).min().unwrap_or(0);
    let by = by.max(-first);
    if by == 0 && out == 0 {
        return Vec::new();
    }
    for (_, _, clip) in &mut clips {
        clip.start += by;
    }
    seated(timeline, clips, beside)
}

/// `ids` with the rows that [`moving`] has them go to, and how far out that is by now.
fn raised(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    grabbed: ClipId,
    out: i32,
) -> (Vec<Seated>, i64) {
    let kind = timeline.clip(grabbed).map(|c| c.source.kind());
    let mut clips = lifted(timeline, ids);
    let line = |clip: &Clip| is_line(timeline, clip.id);
    let mut seen = (clips.iter()).filter(|(kind, _, _)| *kind == RowKind::Picture);
    let lines = seen.all(|(_, _, c)| line(c));
    let goes: Vec<bool> = (clips.iter())
        .map(|(k, _, c)| Some(*k) == kind && (lines || !line(c)))
        .collect();
    let near = clips.iter().zip(&goes).filter(|(_, goes)| **goes);
    let near = near.map(|((_, level, _), _)| *level).min().unwrap_or(0);
    let out = i64::from(out).max(-(near as i64));
    for ((_, level, _), _) in clips.iter_mut().zip(goes).filter(|(_, goes)| *goes) {
        *level = (*level as i64 + out) as usize;
    }
    (clips, out)
}

/// A copy of each of `ids` and of what is linked to them: which it is of, the copy where that is,
/// and how many rows further out it goes where [`moving`] has them go `out`.
fn copies(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    grabbed: ClipId,
    out: i32,
) -> Vec<(ClipId, Seated, i64)> {
    let ids = timeline.with_links(ids);
    let (raised, _) = raised(timeline, &ids, grabbed, out);
    let fresh = Lifted::of(timeline, &ids).fresh(timeline);
    let each = raised.into_iter().zip(fresh);
    let each = each.map(|((_, to, of), seat)| {
        let further = to as i64 - seat.1 as i64;
        (of.id, seat, further)
    });
    each.collect()
}

/// Copies of `ids` and what is linked to them, as far away as [`moving`] would have those go and
/// put down there as new clips are ([`landing`]), and which copy is of which.
pub fn copying(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    grabbed: ClipId,
    by: Frames,
    out: i32,
) -> (Vec<Change>, BTreeMap<ClipId, ClipId>) {
    let copies = copies(timeline, ids, grabbed, out);
    let first = copies.iter().map(|(_, seat, _)| seat.2.start).min();
    let first = first.unwrap_or(0);
    let by = by.max(-first);
    if by == 0 && out == 0 {
        return (Vec::new(), BTreeMap::new());
    }
    let mut which = BTreeMap::new();
    let mut clips = Vec::new();
    for (of, (kind, level, mut clip), further) in copies {
        which.insert(of, clip.id);
        clip.start += by;
        clips.push((kind, (level as i64 + further).max(0) as usize, clip));
    }
    (landing(timeline, clips, first + by), which)
}

/// How far one end of a clip may go either way, in frames: what its row has room for, and its
/// own other end.
fn room(timeline: &Timeline, id: ClipId, end: End) -> (Frames, Frames) {
    let Some((row, clip)) = timeline.find(id) else {
        return (0, 0);
    };
    let at = row.clips.iter().position(|c| c.id == id).unwrap_or(0);
    let before = |n: usize| at.checked_sub(n).and_then(|i| row.clips.get(i));
    let after = |n: usize| row.clips.get(at + n);
    let (low, high) = match end {
        End::Start => (
            before(1)
                .map_or(0, |c| c.start + 1)
                .max(before(2).map_or(0, Clip::end)),
            after(1)
                .map_or(Frames::MAX, |c| c.start - 1)
                .min(clip.end() - 1),
        ),
        End::Finish => (
            before(1).map_or(0, |c| c.end() + 1).max(clip.start + 1),
            after(1)
                .map_or(Frames::MAX, |c| c.end() - 1)
                .min(after(2).map_or(Frames::MAX, |c| c.start)),
        ),
    };
    let here = match end {
        End::Start => clip.start,
        End::Finish => clip.end(),
    };
    ((low - here).min(0), high.saturating_sub(here).max(0))
}

/// The whole frames in `frames`, one that is all there but for a rounding error among them.
fn whole(frames: f64) -> Frames {
    (frames + 1e-6).floor() as Frames
}

/// The same of a clip's own. What its keys come to is a little less exact.
fn whole_of(clip: &Clip, frames: f64) -> Frames {
    whole(frames + if clip.ramp().is_some() { 1e-3 } else { 0.0 })
}

/// How long a clip could be, from where in its source it begins to where its source has nothing
/// more to play, `seconds` being how long the source is. `None` for one that has no end.
pub fn longest(clip: &Clip, fps: Fps, seconds: Option<f64>) -> Option<Frames> {
    if !clip.source.is_timed() {
        return None;
    }
    let most = if clip.speed > 0.0 {
        whole_of(clip, clip.into_at(seconds?, fps)?)
    } else {
        // Its last frame is the source's first, which going back to takes no time of its own.
        whole_of(clip, clip.into_at(0.0, fps)?) + 1
    };
    Some(most.max(1))
}

/// How far one end of a clip may go outward before its source has nothing to play there.
/// `None` for a clip with no end to what it plays.
fn source_left(clip: &Clip, end: End, fps: Fps, seconds: Option<f64>) -> Option<Frames> {
    let left = match end {
        End::Finish => longest(clip, fps, seconds)? - clip.length,
        End::Start if !clip.source.is_timed() => return None,
        End::Start if clip.speed > 0.0 => whole_of(clip, -clip.into_at(0.0, fps)?),
        End::Start => whole_of(clip, -clip.into_at(seconds?, fps)?) - 1,
    };
    Some(left.max(0))
}

/// `clip` with one of its ends `by` frames along: what it plays there is what its source has there.
/// Its keys are where they were on `timeline`, but a motion's are over all of it.
fn trimmed(mut clip: Clip, end: End, by: Frames, timeline: &Timeline) -> Clip {
    motion::keeping(&mut clip, timeline.frame, |clip| match end {
        End::Start => {
            clip.from = clip.second_at(clip.start + by, timeline.fps);
            clip.start += by;
            clip.length -= by;
            clip.retime_keys(|at| at - by);
        }
        End::Finish => clip.length += by,
    });
    clip.fit_fades(End::Start);
    clip
}

/// One end of a clip and of what is linked to it, at `to`: what it plays there is what the
/// source has there. `shape` says how long a source is, where it is known.
pub fn trimming(
    timeline: &Timeline,
    id: ClipId,
    end: End,
    to: Frames,
    shape: impl Fn(&Source) -> Shape,
) -> Vec<Change> {
    trimming_all(timeline, &timeline.linked(id), (id, end), to, shape)
}

/// The same with what is linked to it left as it is: a sound that is on before its picture or
/// after it.
pub fn trimming_alone(
    timeline: &Timeline,
    id: ClipId,
    end: End,
    to: Frames,
    shape: impl Fn(&Source) -> Shape,
) -> Vec<Change> {
    trimming_all(timeline, &BTreeSet::from([id]), (id, end), to, shape)
}

fn trimming_all(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    (id, end): (ClipId, End),
    to: Frames,
    shape: impl Fn(&Source) -> Shape,
) -> Vec<Change> {
    let timeline = &*timeline.unlocked();
    let Some(clip) = timeline.clip(id) else {
        return Vec::new();
    };
    let here = match end {
        End::Start => clip.start,
        End::Finish => clip.end(),
    };
    let clips = lifted(timeline, ids);
    let (mut low, mut high) = (Frames::MIN, Frames::MAX);
    for (_, _, clip) in &clips {
        let (l, h) = room(timeline, clip.id, end);
        (low, high) = (low.max(l), high.min(h));
        let left = source_left(clip, end, timeline.fps, shape(&clip.source).seconds);
        if let Some(left) = left {
            match end {
                End::Start => low = low.max(-left),
                End::Finish => high = high.min(left),
            }
        }
    }
    let by = (to - here).clamp(low, high);
    if by == 0 {
        return Vec::new();
    }
    let trimmed = clips
        .into_iter()
        .map(|(kind, level, clip)| (kind, level, trimmed(clip, end, by, timeline)));
    seat(timeline, trimmed.collect())
}

/// How many of a clip's own frames play none of its source: backwards, its last is the first of the
/// part it plays.
fn ends(clip: &Clip) -> Frames {
    Frames::from(clip.speed < 0.0)
}

/// How few and how many frames a clip may be and play the part of its source that it does, at no
/// moment faster than the fastest or slower than the slowest. `None` for one that plays none.
fn lengths(clip: &Clip) -> Option<(Frames, Frames)> {
    if !clip.source.is_timed() || clip.speed == 0.0 {
        return None;
    }
    let (mut slowest, mut fastest) = (clip.speed.abs(), clip.speed.abs());
    if let Some(ramp) = clip.ramp() {
        let speeds = ramp.keys().iter().map(|key| f64::from(key.value));
        slowest = speeds.clone().fold(f64::MAX, f64::min);
        fastest = speeds.fold(0.0, f64::max);
    }
    let frames = ((clip.length - ends(clip)) as f64).max(1.0);
    let least = (-whole(-frames * fastest / SPEEDS.1)).max(1);
    let most = whole(frames * slowest / SPEEDS.0);
    Some((least + ends(clip), most + ends(clip)))
}

/// One end of a clip and of what is linked to it, at `to`, playing the same part of the source
/// faster or slower to fill it, as far as a clip can. A speed that moves does it over the new length,
/// as much faster or slower everywhere.
pub fn stretching(
    timeline: &Timeline,
    id: ClipId,
    end: End,
    to: Frames,
    shape: impl Fn(&Source) -> Shape,
) -> Vec<Change> {
    let timeline = &*timeline.unlocked();
    let Some(clip) = timeline.clip(id) else {
        return Vec::new();
    };
    let here = match end {
        End::Start => clip.start,
        End::Finish => clip.end(),
    };
    let clips = lifted(timeline, &timeline.linked(id));
    let (mut low, mut high) = (Frames::MIN, Frames::MAX);
    for (_, _, clip) in &clips {
        let (l, h) = room(timeline, clip.id, end);
        (low, high) = (low.max(l), high.min(h));
        // Past its fastest or its slowest it would play another part.
        if let Some((least, most)) = lengths(clip) {
            let (least, most) = (least - clip.length, most - clip.length);
            let (l, h) = match end {
                End::Start => (-most, -least),
                End::Finish => (least, most),
            };
            (low, high) = (low.max(l.min(0)), high.min(h.max(0)));
        }
    }
    let mut by = (to - here).clamp(low, high);
    while by != 0 {
        let all = clips.iter().map(|(kind, level, clip)| {
            let longer = match end {
                End::Start => -by,
                End::Finish => by,
            };
            let length = clip.length + longer;
            let moves = motion::moves(clip, timeline.frame);
            let mut clip = as_long(clip, length, timeline.fps, shape(&clip.source).seconds)?;
            if moves {
                motion::spread(&mut clip);
            }
            if end == End::Start {
                clip.start += by;
            }
            Some((*kind, *level, clip))
        });
        if let Some(all) = all.collect() {
            return seat(timeline, all);
        }
        // Its keys are on whole frames, so a few of the shortest may not come out right.
        by -= by.signum();
    }
    Vec::new()
}

/// The same part of its source over `length` frames, as far as that has `seconds`, or `None` where
/// some of it would have to go faster or slower than a clip plays.
fn as_long(clip: &Clip, length: Frames, fps: Fps, seconds: Option<f64>) -> Option<Clip> {
    let frames = |length: Frames| ((length - ends(clip)) as f64).max(1.0);
    let (was, is) = (frames(clip.length), frames(length));
    let times = length as f64 / clip.length as f64;
    let share = |f: Frames| (f as f64 * times).round() as Frames;
    let plays = |speed: f64| (fitted_speed(speed) - speed).abs() < 1e-9;
    // A frame that takes much of the source may begin in it and end past it.
    let left = if clip.speed < 0.0 {
        Some(clip.from)
    } else {
        seconds.map(|seconds| seconds - clip.from)
    };
    let left = left.map_or(f64::MAX, |left| left / fps.seconds(1) / clip.speed.abs());
    let part = clip.gone(was).min(left);
    let mut now = clip.clone();
    now.retime_keys(share);
    if let Some(ramp) = now.curves.get_mut(&Knob::Speed) {
        let more = part / ramp.sum(is);
        let mut keys = ramp.keys().iter();
        if !keys.all(|key| plays(f64::from(key.value) * more)) {
            return None;
        }
        ramp.fit(|value| (f64::from(value) * more) as f32);
    } else if clip.source.is_timed() && clip.speed != 0.0 {
        now.speed = clip.speed * part / is;
        if !plays(now.speed) {
            return None;
        }
    }
    now.fade = (share(clip.fade.0), share(clip.fade.1));
    now.length = length;
    now.fit_fades(End::Start);
    Some(now)
}

/// A clip and what is linked to it where they are, playing `by` seconds further on in their
/// source.
pub fn slipping(
    timeline: &Timeline,
    id: ClipId,
    by: f64,
    shape: impl Fn(&Source) -> Shape,
) -> Vec<Change> {
    let timeline = &*timeline.unlocked();
    let clips = lifted(timeline, &timeline.linked(id));
    let (mut low, mut high) = (f64::MIN, f64::MAX);
    for (_, _, clip) in &clips {
        if !clip.source.is_timed() {
            return Vec::new();
        }
        let last = clip.second_at(clip.end() - 1, timeline.fps);
        low = low.max(-clip.from.min(last)).min(0.0);
        let frame = timeline.fps.seconds(1);
        let left = shape(&clip.source)
            .seconds
            .map_or(0.0, |s| s - clip.from.max(last) - frame);
        high = high.min(left).max(0.0);
    }
    let by = by.clamp(low, high);
    if by == 0.0 {
        return Vec::new();
    }
    let slipped = clips.into_iter().map(|(kind, level, mut clip)| {
        clip.from += by;
        (kind, level, clip)
    });
    seat(timeline, slipped.collect())
}

/// Whether `at` is inside a clip and on neither of its edges.
fn crosses(clip: &Clip, at: Frames) -> bool {
    clip.start < at && at < clip.end()
}

/// Which clips a command at `at` is for: `ids` and what is linked to them, or every one where none
/// of those is there.
fn asked(timeline: &Timeline, ids: &BTreeSet<ClipId>, at: Frames) -> impl Fn(&Clip) -> bool {
    let ids = timeline.with_links(ids);
    let some = (timeline.clips()).any(|c| ids.contains(&c.id) && crosses(c, at));
    move |clip| !some || ids.contains(&clip.id)
}

/// What a cut leaves of a clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    /// What is before it.
    Before,
    /// What is after it.
    After,
    /// Both, as two clips.
    Both,
}

/// Cut what is on `at` in two: `ids` and what is linked to them, or every clip on every row where
/// none of `ids` is there. Two clips crossing over at `at` meet there instead.
///
/// Of a clip in two, the part before is the clip it was and the one after is a new one, linked to
/// what is new beside it. It is the other way round where what it is linked to is left with its
/// part after: a sound that only meets another, under two pictures that cross.
pub fn cutting(timeline: &Timeline, ids: &BTreeSet<ClipId>, at: Frames) -> Vec<Change> {
    let asked = asked(timeline, ids, at);
    let timeline = &*timeline.unlocked();
    let mut parts: Vec<(RowId, &Clip, Left)> = Vec::new();
    for row in &timeline.rows {
        let mut skip = None;
        for (i, clip) in row.clips.iter().enumerate() {
            if skip == Some(clip.id) {
                continue;
            }
            let over = row
                .clips
                .get(i + 1)
                .filter(|next| next.start < clip.end() && (next.start..=clip.end()).contains(&at));
            if let Some(next) = over {
                // Where one fade ends on the frame the next begins, all three meet there already.
                let met = row.clips.get(i + 2).is_some_and(|third| third.start == at);
                if !met && (asked(clip) || asked(next)) {
                    if clip.end() > at {
                        parts.push((row.id, clip, Left::Before));
                    }
                    if next.start < at {
                        parts.push((row.id, next, Left::After));
                    }
                }
                skip = Some(next.id);
            } else if crosses(clip, at) && asked(clip) {
                parts.push((row.id, clip, Left::Both));
            }
        }
    }
    let after = parts.iter().filter(|(_, _, left)| *left == Left::After);
    let after: BTreeSet<u32> = after.filter_map(|(_, clip, _)| clip.link).collect();

    let mut next = timeline.next();
    let mut fresh = || {
        next += 1;
        next - 1
    };
    let mut links: BTreeMap<u32, u32> = BTreeMap::new();
    let mut changes = Vec::new();
    for (row, clip, left) in parts {
        let put = |clip: Clip| Change::Put { row, clip };
        match left {
            Left::Before => changes.push(put(up_to(clip, at))),
            Left::After => changes.push(put(from_there(clip, at, timeline.fps))),
            Left::Both => {
                let (before, mut later) = (up_to(clip, at), from_there(clip, at, timeline.fps));
                later.enter = Enter::default();
                let stays = clip.link.is_some_and(|link| after.contains(&link));
                let (own, mut other) = if stays {
                    (later, before)
                } else {
                    (before, later)
                };
                other.id = ClipId(fresh());
                other.link = clip
                    .link
                    .map(|link| *links.entry(link).or_insert_with(&mut fresh));
                changes.extend([put(own), put(other)]);
            }
        }
    }
    changes
}

/// A clip up to `at`, which is inside it.
fn up_to(clip: &Clip, at: Frames) -> Clip {
    let mut before = clip.clone();
    before.length = at - clip.start;
    (before.fade.1, before.goes) = (0, Way::default());
    before.fit_fades(End::Start);
    before
}

/// A clip from `at` on, which is inside it.
fn from_there(clip: &Clip, at: Frames, fps: Fps) -> Clip {
    let mut after = clip.clone();
    after.from = clip.second_at(at, fps);
    after.length = clip.end() - at;
    after.start = at;
    after.retime_keys(|key| key - (at - clip.start));
    (after.fade.0, after.comes) = (0, Way::default());
    after.fit_fades(End::Finish);
    after
}

/// Take `ids` and what is linked to them out, and leave the gap.
pub fn removing(timeline: &Timeline, ids: &BTreeSet<ClipId>) -> Vec<Change> {
    let ids = timeline.unlocked().with_links(ids);
    ids.into_iter().map(Change::Take).collect()
}

/// How long a still, or a patch, or a file whose length is not known yet is on a timeline before
/// a hand says otherwise, in seconds.
pub const STILL: f64 = 5.0;

/// How long a new clip of this is.
fn given(fps: Fps, source: &Source, shape: Shape) -> Frames {
    let seconds = shape.seconds.filter(|_| source.is_timed());
    let seconds = seconds.map_or(STILL, |seconds| seconds - shape.from);
    whole(fps.frames(seconds))
}

/// What an edit that puts this many files down is called.
pub fn adding(files: usize) -> &'static str {
    if files == 1 { "Add clip" } else { "Add clips" }
}

/// `media` one after another from `at`, the first on the row `level` out from the middle, and the
/// clips it makes, none of which crosses one that is there. A video brings its sound, linked. The
/// first video on a timeline nobody has set gives it its frame, where it can be one, and its rate,
/// and is at the moment `at` was before it did.
pub fn placing(
    timeline: &Timeline,
    media: &[(Source, Shape)],
    at: Frames,
    level: usize,
) -> (Vec<Change>, Vec<ClipId>) {
    let mut changes = Vec::new();
    let mut at = at.max(0);
    let mut timeline = timeline.clone();
    let new = Timeline::default();
    let is_empty = timeline
        .rows
        .iter()
        .all(|row| row.clips.is_empty() && !row.locked);
    if is_empty && (timeline.frame, timeline.fps) == (new.frame, new.fps) {
        let video = media.iter().find(|(s, _)| matches!(s, Source::Video(_)));
        let size = video.and_then(|(_, shape)| shape.size);
        // Even sides, which is what a video file can have.
        let frame = size.map(|(w, h)| Change::Frame(w & !1, h & !1));
        let fps = video.and_then(|(_, shape)| Fps::near(shape.fps?));
        for change in frame.into_iter().chain(fps.map(Change::Fps)) {
            if let Ok(set) = timeline.apply(std::slice::from_ref(&change)) {
                at = set.fps.nearest(timeline.fps.seconds(at));
                timeline = set;
                changes.push(change);
            }
        }
    }
    let mut placed = Vec::new();
    let mut levels = BTreeMap::new();
    for (source, shape) in media {
        let level = *levels
            .entry(source.kind() == RowKind::Sound)
            .or_insert(level);
        let next = timeline.next();
        let length = given(timeline.fps, source, *shape);
        let mut clip = Clip::new(ClipId(next), source.clone(), at, length);
        clip.from = shape.from;
        let mut clips = Vec::new();
        let id = clip.id;
        placed.push(id);
        if let Source::Video(file) = source
            && shape.sound
        {
            let sound = Source::Sound(file.clone());
            let mut sound = Clip::new(ClipId(next + 1), sound, clip.start, clip.length);
            sound.from = shape.from;
            sound.link = Some(next + 2);
            clip.link = sound.link;
            placed.push(sound.id);
            clips.push((RowKind::Sound, 0, sound));
        }
        clips.push((source.kind(), level, clip));
        let these = landing(&timeline, clips, at);
        if let Ok(with) = timeline.apply(&these) {
            timeline = with;
        }
        // The next goes on after it, and on the row it came to.
        at = timeline.clip(id).map_or(at, Clip::end);
        let rows = timeline.outward(source.kind());
        let on = rows
            .iter()
            .position(|row| row.clips.iter().any(|c| c.id == id));
        levels.extend(on.map(|on| (source.kind() == RowKind::Sound, on)));
        changes.extend(these);
    }
    (changes, placed)
}

/// Clips lifted off a timeline to be put down again, at the seconds they were on one of any rate.
#[derive(Debug, Clone, PartialEq)]
pub struct Lifted {
    /// A row's together, in order.
    clips: Vec<Seated>,
    fps: Fps,
}

impl Lifted {
    /// Copies of `ids` and what is linked to them.
    pub fn of(timeline: &Timeline, ids: &BTreeSet<ClipId>) -> Self {
        let mut clips = lifted(timeline, &timeline.with_links(ids));
        for (_, _, clip) in &mut clips {
            if let Some((row, _)) = timeline.find(clip.id) {
                keep_look(row, clip);
            }
        }
        let fps = timeline.fps;
        Self { clips, fps }
    }

    pub fn is_empty(&self) -> bool {
        self.clips.is_empty()
    }

    /// Change each and keep those of which this is so. No place on a row is changed here.
    pub fn keep(&mut self, mut keep: impl FnMut(&mut Clip) -> bool) {
        self.clips.retain_mut(|(_, _, clip)| keep(clip));
    }

    /// The clips with their places in frames of this rate.
    fn at_rate(&self, fps: Fps) -> Vec<Seated> {
        let rows = self.clips.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1));
        let rows = rows.map(|seated| {
            let mut row = Row::new(RowId(0), seated[0].0);
            row.clips = seated.iter().map(|(_, _, clip)| clip.clone()).collect();
            row
        });
        let mut timeline = Timeline {
            fps: self.fps,
            rows: rows.collect(),
            ..Timeline::default()
        };
        if fps != self.fps {
            timeline.retime(fps);
        }
        let clips = timeline.rows.into_iter().flat_map(|row| row.clips);
        let seats = self.clips.iter().map(|(kind, level, _)| (*kind, *level));
        let seated = seats.zip(clips);
        seated.map(|((kind, at), clip)| (kind, at, clip)).collect()
    }

    /// Copies of them in frames of `timeline`'s rate, with names and links that are new to it.
    fn fresh(&self, timeline: &Timeline) -> Vec<Seated> {
        let mut next = timeline.next();
        let mut links: BTreeMap<u32, u32> = BTreeMap::new();
        let mut fresh = || {
            next += 1;
            next - 1
        };
        let mut clips = self.at_rate(timeline.fps);
        for (_, _, clip) in &mut clips {
            clip.id = ClipId(fresh());
            let link = clip.link;
            clip.link = link.map(|link| *links.entry(link).or_insert_with(&mut fresh));
        }
        clips
    }

    /// Put copies down with the first at `at`, as new clips are, and say which they are.
    pub fn pasted(&self, timeline: &Timeline, at: Frames) -> (Vec<Change>, Vec<ClipId>) {
        let mut clips = self.fresh(timeline);
        let first = clips.iter().map(|(_, _, c)| c.start).min().unwrap_or(0);
        for (_, _, clip) in &mut clips {
            clip.start += at.max(0) - first;
        }
        let ids = clips.iter().map(|(_, _, c)| c.id).collect();
        (landing(timeline, clips, at.max(0)), ids)
    }
}

/// The frame after the last clip of `ids` that `changes` put down. `None` where they put none.
pub fn end_of(changes: &[Change], ids: &BTreeSet<ClipId>) -> Option<Frames> {
    let ends = changes.iter().filter_map(|change| match change {
        Change::Put { clip, .. } if ids.contains(&clip.id) => Some(clip.end()),
        _ => None,
    });
    ends.max()
}

/// `ids` and nothing linked to them, each as `set` leaves it, where it is. Where that changes any,
/// every one is named, so all of a drag is one step though one of them stands still in it.
pub fn setting(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    mut set: impl FnMut(&mut Clip),
) -> Vec<Change> {
    let (mut changes, mut any) = (Vec::new(), false);
    for row in timeline.rows.iter().filter(|row| !row.locked) {
        for clip in row.clips.iter().filter(|c| ids.contains(&c.id)) {
            let mut now = clip.clone();
            set(&mut now);
            any |= now != *clip;
            changes.push(Change::Put {
                row: row.id,
                clip: now,
            });
        }
    }
    if any { changes } else { Vec::new() }
}

/// One clip's fade at one end, `frames` long.
pub fn fading(timeline: &Timeline, id: ClipId, end: End, frames: Frames) -> Vec<Change> {
    setting(timeline, &BTreeSet::from([id]), |clip| {
        match end {
            End::Start => clip.fade.0 = frames,
            End::Finish => clip.fade.1 = frames,
        }
        clip.fit_fades(end);
    })
}

/// `ids` as one, that move and trim together.
pub fn linking(timeline: &Timeline, ids: &BTreeSet<ClipId>) -> Vec<Change> {
    let link = timeline.next();
    setting(timeline, ids, |clip| clip.link = Some(link))
}

/// `ids` and what is linked to them each on its own.
pub fn unlinking(timeline: &Timeline, ids: &BTreeSet<ClipId>) -> Vec<Change> {
    let ids = timeline.with_links(ids);
    setting(timeline, &ids, |clip| clip.link = None)
}

/// The changes that leave `now` with the rows of `then` and with `ids` as they are there. A drag
/// works out each of its moments from the timeline it began on, and this is what the moment
/// before has left to change. Every one of `ids` is named, so all of a drag is one step to undo.
pub fn restating(now: &Timeline, then: &Timeline, ids: &BTreeSet<ClipId>) -> Vec<Change> {
    let has = |timeline: &Timeline, row: &Row| {
        let there = timeline.row(row.id);
        there.is_some_and(|r| r.kind == row.kind)
    };
    let seats = |timeline: &'_ Timeline| -> HashMap<ClipId, (RowId, Clip)> {
        let rows = timeline.rows.iter().filter(|row| !row.locked);
        let clips = rows.flat_map(|row| row.clips.iter().map(move |clip| (row, clip)));
        let of = clips.filter(|(_, clip)| ids.contains(&clip.id));
        of.map(|(row, clip)| (clip.id, (row.id, clip.clone())))
            .collect()
    };
    let (was, mut is) = (seats(now), seats(then));
    let mut changes = Vec::new();
    let gone = now.rows.iter().filter(|row| !has(then, row));
    changes.extend(gone.map(|row| Change::RemoveRow(row.id)));
    for (at, row) in then.rows.iter().enumerate().filter(|(_, r)| !has(now, r)) {
        let row = Row {
            clips: Vec::new(),
            ..row.clone()
        };
        changes.push(Change::AddRow { row, at });
    }
    if changes.is_empty() && was == is {
        return changes;
    }
    for id in ids {
        match is.remove(id) {
            Some((row, clip)) => changes.push(Change::Put { row, clip }),
            None if was.contains_key(id) => changes.push(Change::Take(*id)),
            None => {}
        }
    }
    changes
}

/// Every frame an edge catches on, in order: the timeline's start, `playhead`, the marks, and
/// both ends of every clip but `except`.
pub fn catches(timeline: &Timeline, except: &BTreeSet<ClipId>, playhead: Frames) -> Vec<Frames> {
    let clips = timeline.clips().filter(|c| !except.contains(&c.id));
    let ends = clips.flat_map(|c| [c.start, c.end()]);
    let marks = timeline.marks.iter().map(|m| m.at);
    let mut at: Vec<Frames> = ends.chain(marks).chain([0, playhead]).collect();
    at.sort_unstable();
    at.dedup();
    at
}

/// `by`, put right so that one of `edges` lands on one of `catches`, where any would come within
/// `reach` of one; and the frame it caught on.
pub fn caught(
    edges: &[Frames],
    by: Frames,
    catches: &[Frames],
    reach: Frames,
) -> (Frames, Option<Frames>) {
    let near = |edge: Frames| {
        let at = catches.partition_point(|c| *c < edge);
        let around = [at.checked_sub(1), Some(at)];
        around
            .into_iter()
            .flatten()
            .filter_map(|i| catches.get(i))
            .map(move |c| (c - edge, *c))
            .collect::<Vec<_>>()
    };
    let best = edges
        .iter()
        .flat_map(|edge| near(edge + by))
        .filter(|(off, _)| off.abs() <= reach)
        .min_by_key(|(off, _)| off.abs());
    match best {
        Some((off, at)) => (by + off, Some(at)),
        None => (by, None),
    }
}

#[cfg(test)]
mod tests;
