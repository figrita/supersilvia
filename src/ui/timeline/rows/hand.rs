// SPDX-License-Identifier: AGPL-3.0-or-later

//! A hand on the rows: what it has hold of, and what that comes to wherever it goes.
//!
//! **Every moment of a drag is worked out from the timeline it began on**, by the one function in
//! [`edit`] that says what the gesture does, and what is drawn is its answer. The document is
//! sent the difference ([`edit::restating`]) as one live edit after another, which are one step
//! to undo; a drag put back, with `Escape` or by hand, leaves none.

use super::acts::Acts;
use super::automation::{self, Held};
use super::clips::{self, Spot, spot};
use super::lay::Lay;
use super::time;
use crate::graph::NodeId;
use crate::nodes::Control;
use crate::timeline::automation::Automation;
use crate::timeline::edit::{self, Change, Edit};
use crate::timeline::{Clip, ClipId, End, Frames, Knob, RowId, RowKind, Shape, Source, Timeline};
use crate::transport;
use eframe::egui::{CursorIcon, Key, Modifiers, Pos2, Rect, Response, Ui};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// How far the pointer goes before a press is a drag, and how near an edge catches.
const SLOP: f32 = 4.0;
/// The same for a Volume line, which has few points to go in.
const LINE_SLOP: f32 = 2.0;
const REACH: f32 = 8.0;

/// What a click with no drag does to the selection, where the press has not done it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Click {
    Nothing,
    /// Leaves only this one selected.
    Only,
    /// Takes this one out.
    Drop,
}

/// What drawing an end of a clip does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pull {
    /// Trims it, and what is linked to it as much.
    Trim,
    /// Trims that end and nothing else.
    Alone,
    /// Plays the same part faster or slower.
    Stretch,
}

impl Pull {
    fn with(held: Modifiers) -> Self {
        match (held.alt, held.command) {
            (true, true) => Self::Alone,
            (true, false) => Self::Stretch,
            (false, _) => Self::Trim,
        }
    }
}

/// What a hand has hold of.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Grab {
    /// The selection, by this clip, on the row this far out, or copies of it.
    Clips {
        grabbed: ClipId,
        level: usize,
        copy: bool,
        click: Click,
    },
    /// A clip on a locked row, which stays wherever the hand goes.
    Fixed {
        id: ClipId,
        click: Click,
    },
    /// What a clip plays, which slides under it while the clip stays.
    Slip {
        id: ClipId,
        click: Click,
    },
    /// The cut between two clips, by this end of the one of them that was under the hand, with
    /// what is linked to them or without.
    Roll {
        cut: (ClipId, ClipId),
        end: End,
        alone: bool,
    },
    /// One end of a clip.
    End {
        id: ClipId,
        end: End,
        pull: Pull,
    },
    Fade {
        id: ClipId,
        end: End,
    },
    /// A sound's Volume, on this frame where it moves.
    Volume {
        id: ClipId,
        at: Frames,
        click: Click,
    },
    /// Every key of a clip on one frame of it, and where that is by now.
    Key {
        id: ClipId,
        at: Frames,
        to: Frames,
    },
    /// An automation row's key, or its line at the playhead: the row as it was, the frame that
    /// was on, and what is held by now.
    Number {
        id: NodeId,
        began: Automation,
        from: Frames,
        held: Held,
    },
    /// Nothing: a box round what is to be selected, beside these.
    Box {
        kept: BTreeSet<ClipId>,
    },
    /// A row, by its name, and its place down the timeline were it let go of.
    Row {
        id: RowId,
        to: Option<usize>,
    },
    /// The foot of a row, which was this tall.
    Height {
        id: RowId,
        was: f32,
    },
    /// The mark that was on this frame.
    Mark {
        at: Frames,
    },
    Range {
        end: End,
    },
    /// The playhead. It plays on from there where it was playing.
    Scrub {
        resume: bool,
    },
    /// Nothing more until it is let go of: put back with `Escape`.
    Spent,
}

/// A hand on the rows, from the press to the release.
#[derive(Debug, Clone)]
pub(super) struct Hand {
    pub grab: Grab,
    /// The timeline it began on, and what it has made of it.
    began: Arc<Timeline>,
    pub then: Option<Arc<Timeline>>,
    /// Where it was pressed, and what was there: a frame with its part of one, and how far
    /// down from the middle.
    press: Pos2,
    from: f64,
    down: f32,
    /// Where it is.
    pub at: Pos2,
    /// Gone far enough to be a drag.
    pub moved: bool,
    /// An edit has been sent, and is the step on top of the ring.
    sent: bool,
    /// What comes after what it does goes along.
    rippling: bool,
    /// The clips it was put on, and those every edit it sends names: the same, or copies of them.
    on: BTreeSet<ClipId>,
    ids: BTreeSet<ClipId>,
    /// The frame an edge of what it has caught on.
    pub caught: Option<Frames>,
    /// How far it has gone, in words.
    pub said: Option<String>,
}

/// The pointer and what is held with it.
struct Reading {
    at: Option<Pos2>,
    down: bool,
    released: bool,
    escape: bool,
    held: Modifiers,
}

/// The two clips that meet or cross at this end of one of them.
fn cut_at(timeline: &Timeline, id: ClipId, end: End) -> Option<(ClipId, ClipId)> {
    let (row, _) = timeline.find(id)?;
    let mut pairs = row.clips.windows(2);
    let pair = pairs.find(|pair| match end {
        End::Start => pair[1].id == id,
        End::Finish => pair[0].id == id,
    })?;
    (pair[0].end() >= pair[1].start).then_some((pair[0].id, pair[1].id))
}

/// The cut that a hand on this end has hold of with this held, both sides of it.
fn rolls(timeline: &Timeline, id: ClipId, end: End, held: Modifiers) -> Option<(ClipId, ClipId)> {
    cut_at(timeline, id, end).filter(|_| held.command)
}

/// Whether another part of its source could be played where this clip is.
fn slips(timeline: &Timeline, id: ClipId) -> bool {
    timeline.clip(id).is_some_and(|c| c.source.is_timed())
}

/// The cursor over what could be taken hold of with this held.
fn over(timeline: &Timeline, spot: Spot, held: Modifiers) -> CursorIcon {
    match spot {
        Spot::Body(id) if held.command && slips(timeline, id) => CursorIcon::ResizeHorizontal,
        Spot::Body(_) if held.alt => CursorIcon::Copy,
        Spot::Body(_) => CursorIcon::Grab,
        Spot::End(id, end) if rolls(timeline, id, end, held).is_some() => CursorIcon::ResizeColumn,
        Spot::End(..) if Pull::with(held) == Pull::Stretch => CursorIcon::ResizeColumn,
        Spot::End(_, End::Start) => CursorIcon::ResizeWest,
        Spot::End(_, End::Finish) => CursorIcon::ResizeEast,
        Spot::Fade(..) | Spot::Key(..) => CursorIcon::PointingHand,
        Spot::Volume(_) => CursorIcon::ResizeVertical,
    }
}

impl Hand {
    /// A hand that has just pressed on `grab` at `press`.
    pub fn new(grab: Grab, acts: &Acts<'_, '_>, lay: &Lay, press: Pos2) -> Self {
        let began = Arc::clone(acts.view.timeline);
        let ids = match &grab {
            Grab::Clips { .. } => began.with_links(&acts.desk.selected),
            Grab::End {
                id,
                pull: Pull::Alone,
                ..
            } => BTreeSet::from([*id]),
            Grab::End { id, .. } | Grab::Slip { id, .. } => began.linked(*id),
            Grab::Roll {
                cut, alone: true, ..
            } => BTreeSet::from([cut.0, cut.1]),
            Grab::Roll { cut, .. } => &began.linked(cut.0) | &began.linked(cut.1),
            // What is linked to it goes as fast.
            Grab::Key { id, .. } if began.clip(*id).is_some_and(|c| c.ramp().is_some()) => {
                began.linked(*id)
            }
            Grab::Fade { id, .. } | Grab::Key { id, .. } | Grab::Volume { id, .. } => {
                BTreeSet::from([*id])
            }
            _ => BTreeSet::new(),
        };
        let copy = matches!(grab, Grab::Clips { copy: true, .. });
        // A copy leaves what it is of where it is, on a locked row as on any.
        let ids = if copy { ids } else { began.free(ids) };
        // With its picture where it was, nothing after a sound that ends later goes anywhere.
        let alone = matches!(
            grab,
            Grab::End {
                pull: Pull::Alone,
                ..
            } | Grab::Roll { alone: true, .. }
        );
        Self {
            grab,
            began,
            then: None,
            press,
            from: lay.frame(press.x),
            down: press.y - lay.middle,
            at: press,
            moved: false,
            sent: false,
            rippling: acts.desk.rippling() && !alone,
            ids: if copy { BTreeSet::new() } else { ids.clone() },
            on: ids,
            caught: None,
            said: None,
        }
    }

    /// What of the clips it has hold of.
    pub fn spot(&self) -> Option<Spot> {
        match self.grab {
            Grab::Clips { grabbed: id, .. } | Grab::Slip { id, .. } => Some(Spot::Body(id)),
            Grab::Roll { cut, end, .. } => Some(Spot::End(
                match end {
                    End::Start => cut.1,
                    End::Finish => cut.0,
                },
                end,
            )),
            Grab::End { id, end, .. } => Some(Spot::End(id, end)),
            Grab::Fade { id, end } => Some(Spot::Fade(id, end)),
            Grab::Volume { id, .. } => Some(Spot::Volume(id)),
            Grab::Key { id, to, .. } => Some(Spot::Key(id, to)),
            _ => None,
        }
    }

    /// The box round what is being selected.
    pub fn band(&self, lay: &Lay) -> Option<Rect> {
        let corner = Pos2::new(lay.x(self.from), lay.middle + self.down);
        let band = Rect::from_two_pos(corner, self.at);
        (self.moved && matches!(self.grab, Grab::Box { .. })).then_some(band)
    }

    /// Whether the rows may be drawn past their ends while it is there.
    pub fn holds_rows(&self) -> bool {
        matches!(
            self.grab,
            Grab::Clips { .. } | Grab::Box { .. } | Grab::Height { .. }
        )
    }

    /// Whether it is making a row taller or shorter.
    pub fn raises(&self) -> bool {
        matches!(self.grab, Grab::Height { .. } | Grab::Spent)
    }

    fn cursor(&self) -> Option<CursorIcon> {
        Some(match self.grab {
            Grab::Clips { copy: true, .. } => CursorIcon::Copy,
            Grab::Clips { .. } | Grab::Row { .. } if !self.moved => CursorIcon::Grab,
            Grab::Clips { .. } | Grab::Row { .. } => CursorIcon::Grabbing,
            Grab::Slip { id, .. } if !slips(&self.began, id) => CursorIcon::NotAllowed,
            Grab::End {
                pull: Pull::Stretch,
                ..
            }
            | Grab::Roll { .. } => CursorIcon::ResizeColumn,
            Grab::End { .. } => over(&self.began, self.spot()?, Modifiers::NONE),
            Grab::Mark { .. } | Grab::Fade { .. } | Grab::Key { .. } => CursorIcon::PointingHand,
            Grab::Volume { .. } | Grab::Height { .. } => CursorIcon::ResizeVertical,
            Grab::Slip { .. } | Grab::Range { .. } | Grab::Scrub { .. } => {
                CursorIcon::ResizeHorizontal
            }
            Grab::Number { held, .. } => automation::cursor(held),
            Grab::Fixed { .. } | Grab::Box { .. } | Grab::Spent => return None,
        })
    }
}

/// A press on the rows: what it takes hold of, and what it selects.
pub(super) fn press(ui: &Ui, lanes: &Response, lay: &Lay, acts: &mut Acts<'_, '_>) {
    let (pressed, at, held) = ui.input(|i| {
        let at = i.pointer.press_origin().or(i.pointer.latest_pos());
        (i.pointer.primary_pressed(), at, i.modifiers)
    });
    let Some(at) = at.filter(|_| lanes.contains_pointer() && acts.desk.rows.hand.is_none()) else {
        return;
    };
    if automation::press(ui, lay, acts, at, pressed) {
        acts.desk.rows.hot = None;
        return;
    }
    let timeline = acts.view.timeline;
    let spot = spot(lay, timeline, &acts.desk.selected, at).map(|spot| match spot {
        // What is held is about the whole clip, and a file that is gone has no line.
        Spot::Volume(id) if held.any() || gone(acts, id) => Spot::Body(id),
        spot => spot,
    });
    // What is on a locked row can be chosen, and copies taken of it.
    let copies = held.alt && !held.command;
    let fixed = spot.is_some_and(|spot| timeline.is_locked(spot.clip())) && !copies;
    acts.desk.rows.hot = spot.filter(|_| acts.open() && !fixed);
    if let Some(spot) = acts.desk.rows.hot {
        ui.ctx().set_cursor_icon(over(timeline, spot, held));
    }
    if !pressed || !acts.open() {
        return;
    }
    let more = held.shift || held.command;
    let grab = match spot {
        None => Grab::Box {
            kept: if more {
                acts.desk.selected.clone()
            } else {
                BTreeSet::new()
            },
        },
        Some(spot) => {
            let id = spot.clip();
            let click = take(acts, id, more && matches!(spot, Spot::Body(_)));
            match spot {
                Spot::Body(_) if fixed => Grab::Fixed { id, click },
                Spot::Body(_) if held.command => Grab::Slip { id, click },
                Spot::Body(_) => Grab::Clips {
                    grabbed: id,
                    level: lay.lane_at(at.y).map_or(0, |lane| lane.level),
                    copy: held.alt,
                    click,
                },
                Spot::End(id, end) => {
                    let pull = Pull::with(held);
                    let alone = pull == Pull::Alone;
                    let cut = rolls(timeline, id, end, held);
                    cut.map_or(Grab::End { id, end, pull }, |cut| Grab::Roll {
                        cut,
                        end,
                        alone,
                    })
                }
                Spot::Fade(id, end) => Grab::Fade { id, end },
                Spot::Volume(id) => {
                    let clip = timeline.clip(id);
                    let at = clip.map_or(0, |c| acts.head().clamp(c.start, c.end() - 1));
                    Grab::Volume { id, at, click }
                }
                Spot::Key(id, at) => Grab::Key { id, at, to: at },
            }
        }
    };
    acts.desk.rows.hand = Some(Hand::new(grab, acts, lay, at));
}

/// Whether nothing of a clip can be shown or heard.
fn gone(acts: &Acts<'_, '_>, id: ClipId) -> bool {
    let clip = acts.view.timeline.clip(id);
    clip.is_some_and(|c| acts.view.media.state(&c.source).is_lost())
}

/// Select `id` and what it is linked to, as a press on it does, and say what is left for a click.
/// One that is selected already stays, and so does the rest, since the press may be a drag of
/// them all.
pub(super) fn take(acts: &mut Acts<'_, '_>, id: ClipId, more: bool) -> Click {
    let pair = acts.view.timeline.linked(id);
    let selected = &mut acts.desk.selected;
    match (selected.contains(&id), more) {
        (true, true) => Click::Drop,
        (true, false) => Click::Only,
        (false, true) => {
            selected.extend(pair);
            Click::Nothing
        }
        (false, false) => {
            *selected = pair;
            Click::Nothing
        }
    }
}

/// Follow a hand for this pass, and give it back as it is to be drawn.
pub(super) fn follow(ui: &Ui, lay: &Lay, acts: &mut Acts<'_, '_>) -> Option<Hand> {
    let mut hand = acts.desk.rows.hand.take()?;
    let now = ui.input_mut(|i| Reading {
        at: i.pointer.latest_pos(),
        down: i.pointer.primary_down(),
        released: i.pointer.primary_released(),
        escape: i.consume_key(Modifiers::NONE, Key::Escape),
        held: i.modifiers,
    });
    if !now.down && !now.released {
        // Let go of where nobody could see it, as a window losing the pointer does.
        return None;
    }
    if now.escape || !acts.open() {
        hand.put_back(acts);
        hand.grab = Grab::Spent;
        hand.then = None;
    }
    if let Some(at) = now.at {
        hand.at = at;
    }
    let slop = match hand.grab {
        Grab::Volume { .. } | Grab::Number { .. } | Grab::Height { .. } => LINE_SLOP,
        _ => SLOP,
    };
    if !hand.moved && hand.at.distance(hand.press) > slop {
        hand.moved = true;
        hand.settle(lay, acts);
    }
    if hand.moved || matches!(hand.grab, Grab::Scrub { .. }) {
        hand.drag(lay, acts, now.held);
        hand.creep(ui, lay, acts);
    }
    if let Some(cursor) = hand.cursor() {
        ui.ctx().set_cursor_icon(cursor);
    }
    if now.released {
        hand.let_go(acts, now.held);
    } else {
        acts.desk.rows.hand = Some(hand.clone());
    }
    Some(hand)
}

impl Hand {
    /// Know what a press was for by the way it goes: along from a Volume line, it is the clip that
    /// is moved.
    fn settle(&mut self, lay: &Lay, acts: &Acts<'_, '_>) {
        let went = (self.at - self.press).abs();
        if let Grab::Volume { id, click, .. } = self.grab
            && went.x > went.y
        {
            self.grab = Grab::Clips {
                grabbed: id,
                level: lay.lane_at(self.press.y).map_or(0, |lane| lane.level),
                copy: false,
                click,
            };
            self.on = acts.free();
            self.ids.clone_from(&self.on);
        }
    }

    /// Everything where it was before this hand.
    fn put_back(&mut self, acts: &mut Acts<'_, '_>) {
        if std::mem::take(&mut self.sent) {
            acts.out.effects.cancel_timeline = Some(match self.grab {
                Grab::Number { id, .. } => id,
                _ => acts.view.node,
            });
        }
        if matches!(self.grab, Grab::Clips { copy: true, .. }) {
            acts.desk.selected.clone_from(&self.on);
        }
        self.raise(acts, 0.0);
    }

    /// The row it has the foot of, `by` points taller than it was.
    fn raise(&self, acts: &mut Acts<'_, '_>, by: f32) {
        if let Grab::Height { id, was } = self.grab
            && let Some(row) = acts.view.timeline.row(id)
        {
            acts.desk.rows.raise(row, was + by);
        }
    }

    fn drag(&mut self, lay: &Lay, acts: &mut Acts<'_, '_>, held: Modifiers) {
        let by = (lay.frame(self.at.x) - self.from).round() as Frames;
        let catching = acts.desk.catching && !held.shift;
        match self.grab.clone() {
            Grab::Clips {
                grabbed,
                level,
                copy,
                ..
            } => {
                self.move_clips(lay, acts, (grabbed, level, copy), by, catching);
            }
            Grab::End { id, end, pull } => {
                self.move_end(lay, acts, (id, end, pull), by, catching);
            }
            Grab::Slip { id, .. } => self.slip(acts, id, by),
            Grab::Roll { cut, alone, .. } => {
                self.roll(lay, acts, (cut, alone), by, catching);
            }
            Grab::Fade { id, end } => self.move_fade(lay, acts, (id, end), by, catching),
            Grab::Volume { id, at, .. } => self.turn_volume(lay, acts, (id, at), !held.shift),
            Grab::Key { id, at, .. } => self.move_key(lay, acts, (id, at), by, catching),
            Grab::Number {
                id, began, from, ..
            } => self.move_number(lay, acts, (id, began, from), (by, catching)),
            Grab::Box { kept } => {
                if let Some(band) = self.band(lay) {
                    let mut ids = boxed(lay, acts.view.timeline, band);
                    ids.extend(kept);
                    acts.desk.selected = acts.view.timeline.with_links(&ids);
                }
            }
            Grab::Row { id, .. } => {
                let to = place_of(lay, acts.view.timeline, id, self.at.y);
                self.grab = Grab::Row { id, to };
            }
            Grab::Height { .. } => self.raise(acts, self.at.y - self.press.y),
            Grab::Mark { at } => self.move_mark(lay, acts, at, by, catching),
            Grab::Range { end } => self.move_range(lay, acts, end, by, catching),
            Grab::Scrub { .. } => {
                let to = lay.nearest(self.at.x);
                // While it plays it is moved on under the hand, so it is held there.
                if to != acts.head() || acts.view.head.playing {
                    acts.seek(to);
                    acts.desk.rows.reveal = false;
                }
            }
            Grab::Fixed { .. } | Grab::Spent => {}
        }
    }

    /// `by`, put right to the nearest thing an edge of what is held catches on.
    fn catch(
        &self,
        lay: &Lay,
        acts: &Acts<'_, '_>,
        edges: &[Frames],
        by: Frames,
        catching: bool,
    ) -> (Frames, Option<Frames>) {
        if !catching {
            return (by, None);
        }
        let trims = match self.grab {
            Grab::End { id, end, .. } if self.rippling => Some((id, end)),
            _ => None,
        };
        // What goes along with it is no place to stop at.
        let along = trims.map(|(id, end)| edit::ripple::going(&self.began, id, end));
        let held = along
            .as_ref()
            .map_or_else(|| self.ids.clone(), |along| &self.ids | along);
        let mut on = match trims {
            Some((id, end)) => edit::ripple::catches(&self.began, id, end, acts.head()),
            None => edit::catches(&self.began, &held, acts.head()),
        };
        if let Grab::Mark { at } = self.grab {
            // It would catch on where it was.
            on.retain(|c| *c != at || self.began.clips().any(|k| k.start == at || k.end() == at));
        }
        edit::caught(edges, by, &on, lay.reach(REACH))
    }

    /// Send what is left to change to come to `then`, or put it all back where that is how it
    /// began.
    fn send(&mut self, acts: &mut Acts<'_, '_>, name: &'static str, then: Timeline) {
        let now = acts.view.timeline;
        let began = &self.began;
        if then.rows == began.rows && then.marks == began.marks && then.range == began.range {
            self.put_back(acts);
        } else {
            let mut changes = if self.rippling {
                edit::ripple::between(now, &then)
            } else {
                edit::restating(now, &then, &self.ids)
            };
            if then.marks != now.marks && !self.rippling {
                changes.push(Change::Marks(then.marks.clone()));
            }
            if then.range != now.range {
                changes.push(Change::Range(then.range));
            }
            self.sent |= !changes.is_empty();
            let edit = Edit::live(name, changes);
            let edit = if self.rippling {
                edit.by(&self.ids)
            } else {
                edit
            };
            acts.out.edit(acts.view.node, edit);
        }
        self.then = Some(Arc::new(then));
    }

    /// What `changes` make of the timeline it began on. One that is refused changes nothing.
    fn after(&self, changes: &[Change]) -> Timeline {
        let then = self.began.apply(changes);
        then.unwrap_or_else(|_| Timeline::clone(&self.began))
    }

    fn move_clips(
        &mut self,
        lay: &Lay,
        acts: &mut Acts<'_, '_>,
        (grabbed, level, copy): (ClipId, usize, bool),
        by: Frames,
        catching: bool,
    ) {
        let Some(clip) = self.began.clip(grabbed) else {
            return;
        };
        let kind = clip.source.kind();
        // The rows as they were, which what is made and taken away under the drag is not.
        let mut were = lay.clone();
        were.seat(&self.began);
        let rows = self.began.outward(kind);
        let holds = |row: &crate::timeline::Row| row.clips.iter().any(|c| self.on.contains(&c.id));
        let furthest = rows.iter().rposition(|row| holds(row)).unwrap_or(level);
        let most = rows.len() as i32 - furthest as i32;
        let out = (were.level(kind, self.at.y) as i32 - level as i32).min(most);
        let held = || (self.began.clips()).filter(|c| self.on.contains(&c.id));
        let first = held().map(|c| c.start).min().unwrap_or(clip.start);
        let last = held().map(Clip::end).max().unwrap_or(clip.end());
        let edges = [clip.start, clip.end(), first, last];
        let (by, caught) = self.catch(lay, acts, &edges, by, catching);
        let was = clip.start;
        let (began, on) = (&self.began, &self.on);
        let (changes, copies) = match (copy, self.rippling) {
            (true, true) => edit::ripple::copying(began, on, grabbed, by, out),
            (true, false) => edit::copying(began, on, grabbed, by, out),
            (false, true) => {
                let changes = edit::ripple::moving(began, on, grabbed, by, out);
                (changes, BTreeMap::new())
            }
            (false, false) => {
                let changes = edit::moving(began, on, grabbed, by, out);
                (changes, BTreeMap::new())
            }
        };
        if !copies.is_empty() {
            self.ids = copies.values().copied().collect();
        }
        if copy {
            let held = if changes.is_empty() { on } else { &self.ids };
            acts.desk.selected.clone_from(held);
        }
        let then = self.after(&changes);
        let held = copies.get(&grabbed).unwrap_or(&grabbed);
        let is = then.clip(*held).map_or(was, |c| c.start);
        // It goes in at a cut, which is where the hand is or near it, and a line is there.
        let cut = (self.rippling && is != was + by).then_some(is);
        self.caught = cut.or(caught.filter(|at| {
            let clips = then.clips().filter(|c| self.ids.contains(&c.id));
            clips.into_iter().any(|c| c.start == *at || c.end() == *at)
        }));
        let went = is - was;
        self.said = Some(time::change(went, then.fps));
        let name = if copy { "Copy clip" } else { "Move clip" };
        self.send(acts, name, then);
    }

    fn move_end(
        &mut self,
        lay: &Lay,
        acts: &mut Acts<'_, '_>,
        (id, end, pull): (ClipId, End, Pull),
        by: Frames,
        catching: bool,
    ) {
        let place = |timeline: &Timeline| {
            timeline.clip(id).map(|c| match end {
                End::Start => c.start,
                End::Finish => c.end(),
            })
        };
        let Some(was) = place(&self.began) else {
            return;
        };
        let (by, caught) = self.catch(lay, acts, &[was], by, catching);
        let shape = |s: &Source| -> Shape { acts.view.media.shape(s).unwrap_or_default() };
        let (began, to) = (&self.began, was + by);
        let changes = match (pull, self.rippling) {
            (Pull::Stretch, true) => edit::ripple::stretching(began, id, end, to, shape),
            (Pull::Stretch, false) => edit::stretching(began, id, end, to, shape),
            (Pull::Trim, true) => edit::ripple::trimming(began, id, end, to, shape),
            (Pull::Trim, false) => edit::trimming(began, id, end, to, shape),
            (Pull::Alone, _) => edit::trimming_alone(began, id, end, to, shape),
        };
        let then = self.after(&changes);
        let long = then.clip(id).map_or(0, |c| c.length);
        let is = if self.rippling && end == End::Start {
            // It begins where it did: what the hand has moved is how much of it there is.
            was + self.began.clip(id).map_or(0, |c| c.length) - long
        } else {
            place(&then).unwrap_or(was)
        };
        self.caught = caught.filter(|at| *at == is);
        self.said = Some(format!(
            "{}  {}",
            time::change(is - was, then.fps),
            time::stamp(long, then.fps)
        ));
        let name = match pull {
            Pull::Stretch => "Stretch clip",
            Pull::Trim | Pull::Alone => "Trim clip",
        };
        self.send(acts, name, then);
    }

    /// What a clip plays, along with the hand: to the right it begins earlier in its source.
    fn slip(&mut self, acts: &mut Acts<'_, '_>, id: ClipId, by: Frames) {
        let Some(clip) = self.began.clip(id) else {
            return;
        };
        if !clip.source.is_timed() {
            self.said = Some("Nothing to slip".to_owned());
            return;
        }
        // Seconds of the source to a frame. A held one goes through it as if it played.
        let fps = self.began.fps;
        let frame = if clip.ramp().is_some() {
            // As many as there are to one of its own, all in all.
            (clip.second_at(clip.end(), fps) - clip.from) / clip.length as f64
        } else {
            fps.seconds(1) * if clip.speed == 0.0 { 1.0 } else { clip.speed }
        };
        let shape = |s: &Source| -> Shape { acts.view.media.shape(s).unwrap_or_default() };
        let changes = edit::slipping(&self.began, id, -(by as f64) * frame, shape);
        let was = clip.from;
        let then = self.after(&changes);
        let went = then.clip(id).map_or(0.0, |c| (was - c.from) / frame);
        self.said = Some(format!(
            "Slip {}",
            time::change(went.round() as Frames, then.fps)
        ));
        self.send(acts, "Slip clip", then);
    }

    fn roll(
        &mut self,
        lay: &Lay,
        acts: &mut Acts<'_, '_>,
        (cut, alone): ((ClipId, ClipId), bool),
        by: Frames,
        catching: bool,
    ) {
        let place = |timeline: &Timeline| {
            let (left, right) = (timeline.clip(cut.0)?, timeline.clip(cut.1)?);
            Some([left.end(), right.start])
        };
        let Some(was) = place(&self.began) else {
            return;
        };
        let (by, caught) = self.catch(lay, acts, &was, by, catching);
        let shape = |s: &Source| -> Shape { acts.view.media.shape(s).unwrap_or_default() };
        let changes = if alone {
            edit::rolling_alone(&self.began, cut, by, shape)
        } else {
            edit::rolling(&self.began, cut, by, shape)
        };
        let then = self.after(&changes);
        let is = place(&then).unwrap_or(was);
        self.caught = caught.filter(|at| is.contains(at));
        self.said = Some(format!("Roll {}", time::change(is[0] - was[0], then.fps)));
        self.send(acts, "Roll cut", then);
    }

    fn move_fade(
        &mut self,
        lay: &Lay,
        acts: &mut Acts<'_, '_>,
        (id, end): (ClipId, End),
        by: Frames,
        catching: bool,
    ) {
        let Some(clip) = self.began.clip(id) else {
            return;
        };
        // Where the fade ends on the timeline, which is what catches.
        let edge = match end {
            End::Start => clip.start + clip.fade.0,
            End::Finish => clip.end() - clip.fade.1,
        };
        let (by, caught) = self.catch(lay, acts, &[edge], by, catching);
        let frames = match end {
            End::Start => clip.fade.0 + by,
            End::Finish => clip.fade.1 - by,
        };
        let then = self.after(&edit::fading(&self.began, id, end, frames.max(0)));
        let is = then.clip(id).map_or(0, |c| match end {
            End::Start => c.fade.0,
            End::Finish => c.fade.1,
        });
        self.caught = caught.filter(|_| is == frames);
        self.said = Some(format!("Fade {}", time::stamp(is, then.fps)));
        self.send(acts, "Fade clip", then);
    }

    /// A sound's Volume, as its number in the panel turns it.
    fn turn_volume(
        &mut self,
        lay: &Lay,
        acts: &mut Acts<'_, '_>,
        (id, at): (ClipId, Frames),
        catching: bool,
    ) {
        let up = self.press.y - self.at.y;
        let Some(volume) = clips::louder(lay, &self.began, (id, at), up, catching) else {
            return;
        };
        let changes = edit::setting(&self.began, &BTreeSet::from([id]), |clip| {
            clip.turn(Knob::Volume, at, volume);
        });
        if let Control::Number { unit, .. } = Knob::Volume.control() {
            self.said = Some(format!("Volume {volume:.2} {unit}"));
        }
        let then = self.after(&changes);
        self.send(acts, "Change volume", then);
    }

    fn move_key(
        &mut self,
        lay: &Lay,
        acts: &mut Acts<'_, '_>,
        (id, at): (ClipId, Frames),
        by: Frames,
        catching: bool,
    ) {
        let Some(clip) = self.began.clip(id) else {
            return;
        };
        let (start, last) = (clip.start, clip.length - 1);
        let (by, caught) = self.catch(lay, acts, &[start + at], by, catching);
        let to = (at + by).clamp(0, last);
        let shape = |s: &Source| -> Shape { acts.view.media.shape(s).unwrap_or_default() };
        let shift = |clip: &mut Clip| {
            for curve in clip.curves.values_mut() {
                curve.shift_key(at, to);
            }
        };
        let of = edit::Paces {
            ids: &BTreeSet::from([id]),
            head: start + to,
            keys: edit::Keys::Held,
            rippling: self.rippling,
        };
        let then = edit::pacing_all(&self.began, of, shape, |clip, _| shift(clip));
        // One of its speed makes the clip shorter as it goes, and stays where that would end
        // before it.
        if then.clip(id).is_none_or(|c| to >= c.length) {
            return;
        }
        self.caught = caught.filter(|_| to == at + by);
        self.grab = Grab::Key { id, at, to };
        self.said = Some(time::stamp(start + to, then.fps));
        self.send(acts, "Move key", then);
    }

    /// A key of an automation row, both ways, or its line, up and down. With the magnet it stays
    /// where it was, along and up, for a little.
    fn move_number(
        &mut self,
        lay: &Lay,
        acts: &mut Acts<'_, '_>,
        (id, mut row, from): (NodeId, Automation, Frames),
        (by, catching): (Frames, bool),
    ) {
        let Some(shown) = automation::rows(lay, acts.view.graph).find(|r| r.id == id) else {
            return;
        };
        let Grab::Number { began, held, .. } = &mut self.grab else {
            return;
        };
        let (mut to, value) = (from, row.at(from as f64));
        if let Held::Key(at) = held {
            let mut on = edit::catches(&self.began, &BTreeSet::new(), acts.head());
            let own = on.partition_point(|at| *at < from);
            on.insert(own, from);
            let reach = if catching { lay.reach(REACH) } else { 0 };
            let (by, caught) = edit::caught(&[from], by, &on, reach);
            to = (from + by).max(0);
            self.caught = caught.filter(|at| catching && *at == to && to != from);
            row.keys.shift_key(from, to);
            *at = to;
        }
        let up = self.press.y - self.at.y;
        if !catching || up.abs() > SLOP {
            row.keys.put(to, shown.raised(value, up));
        }
        let said = shown.said(row.at(to as f64));
        self.said = Some(format!("{}  {said}", time::stamp(to, self.began.fps)));
        if row == *began {
            self.put_back(acts);
        } else {
            self.sent = true;
            acts.automate(id, row);
        }
    }

    fn move_mark(
        &mut self,
        lay: &Lay,
        acts: &mut Acts<'_, '_>,
        at: Frames,
        by: Frames,
        catching: bool,
    ) {
        let (by, caught) = self.catch(lay, acts, &[at], by, catching);
        let to = (at + by).max(0);
        self.caught = caught.filter(|c| *c == to);
        let mut marks = self.began.marks.clone();
        for mark in marks.iter_mut().filter(|m| m.at == at) {
            mark.at = to;
        }
        let then = self.after(&[Change::Marks(marks)]);
        self.said = Some(time::stamp(to, then.fps));
        self.send(acts, "Move mark", then);
    }

    fn move_range(
        &mut self,
        lay: &Lay,
        acts: &mut Acts<'_, '_>,
        end: End,
        by: Frames,
        catching: bool,
    ) {
        let Some((from, to)) = self.began.range else {
            return;
        };
        let was = match end {
            End::Start => from,
            End::Finish => to,
        };
        let (by, caught) = self.catch(lay, acts, &[was], by, catching);
        let is = match end {
            End::Start => (from + by).clamp(0, to - 1),
            End::Finish => (to + by).max(from + 1),
        };
        self.caught = caught.filter(|c| *c == is);
        let range = match end {
            End::Start => (is, to),
            End::Finish => (from, is),
        };
        let then = self.after(&[Change::Range(Some(range))]);
        self.said = Some(time::stamp(range.1 - range.0, then.fps));
        self.send(acts, "Set range", then);
    }

    /// Scroll toward an edge the hand is held near. Not where the press was as near: a clip taken
    /// there and moved a little is not on its way out.
    fn creep(&self, ui: &Ui, lay: &Lay, acts: &mut Acts<'_, '_>) {
        let still = matches!(
            self.grab,
            Grab::Fixed { .. } | Grab::Row { .. } | Grab::Height { .. } | Grab::Spent
        );
        if still || !self.moved {
            return;
        }
        let mut by = crate::ui::edge_creep(self.at, lay.lanes, crate::ui::frame_dt(ui));
        let toward = |by: f32, at: f32, press: f32| if by * (press - at) > 0.0 { by } else { 0.0 };
        by.x = toward(by.x, self.at.x, self.press.x);
        by.y = toward(by.y, self.at.y, self.press.y);
        if !self.holds_rows() {
            by.y = 0.0;
        }
        if by != eframe::egui::Vec2::ZERO {
            acts.desk.creep(lay, acts.view.timeline, by);
            ui.ctx().request_repaint();
        }
    }

    /// The release: what a click does where it was one, and what is done once at the end.
    fn let_go(&mut self, acts: &mut Acts<'_, '_>, held: Modifiers) {
        match &self.grab {
            Grab::Clips { grabbed, click, .. }
            | Grab::Fixed { id: grabbed, click }
            | Grab::Slip { id: grabbed, click }
            | Grab::Volume {
                id: grabbed, click, ..
            } if !self.moved => {
                let pair = acts.view.timeline.linked(*grabbed);
                match click {
                    Click::Nothing => {}
                    Click::Only => acts.desk.selected = pair,
                    Click::Drop => acts.desk.selected.retain(|id| !pair.contains(id)),
                }
            }
            Grab::Box { .. } if !self.moved && !held.shift && !held.command => {
                acts.desk.selected.clear();
            }
            Grab::Key { id, at, .. } if !self.moved => {
                if let Some(clip) = self.began.clip(*id) {
                    acts.seek(clip.start + at);
                }
            }
            Grab::Number {
                held: Held::Key(at),
                ..
            }
            | Grab::Mark { at }
                if !self.moved =>
            {
                acts.seek(*at);
            }
            Grab::Row { id, to: Some(to) } => acts.move_row(*id, *to),
            Grab::Scrub { resume: true } => {
                acts.out.transport.push(transport::Command::Play);
            }
            _ => {}
        }
    }
}

/// The clips a box touches.
fn boxed(lay: &Lay, timeline: &Timeline, band: Rect) -> BTreeSet<ClipId> {
    let mut ids = BTreeSet::new();
    for lane in &lay.rows {
        let clips = timeline.row(lane.id).map_or(&[][..], |row| &row.clips);
        let touched = clips.iter().filter(|c| lay.clip(lane, c).intersects(band));
        ids.extend(touched.map(|c| c.id));
    }
    ids
}

/// Where down the timeline a row let go of at this height goes, among the rows of its kind.
fn place_of(lay: &Lay, timeline: &Timeline, id: RowId, y: f32) -> Option<usize> {
    let kind = timeline.row(id)?.kind;
    let others = lay.rows.iter().filter(|l| l.kind == kind && l.id != id);
    let above = others.filter(|l| l.rect.center().y < y).count();
    let first = match kind {
        RowKind::Picture => 0,
        RowKind::Sound => (timeline.rows.iter())
            .filter(|r| r.kind == RowKind::Picture)
            .count(),
    };
    Some(first + above)
}
