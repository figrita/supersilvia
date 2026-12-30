// SPDX-License-Identifier: AGPL-3.0-or-later

//! The note rows, among the automation: each a piano roll, which opens and closes.
//!
//! **Closed it is one row with its notes drawn small. Open, that stays where it is** and the keys
//! fold out under it: a keyboard at the left of them and how hard each note is played along their
//! foot. How tall that is changes by a hand and by nothing else.
//!
//! **A press where there is nothing puts a note down**, as long as the drag goes on. A note is taken
//! along and to other keys by its middle and is made longer or shorter by its ends, with all that are
//! chosen beside it. `Ctrl` from an empty place is a box to choose by. They begin and end on the
//! [grid](crate::timeline::grid) on the terms the [hits](super::actions) do.
//!
//! What is chosen is of one row, and nothing on the rows of clips is chosen beside it.

use super::actions::{self, Catch};
use super::acts::Acts;
use super::dots::Out;
use super::hand::{Click, Grab, Hand};
use super::heads::{EDGE, called};
use super::lay::Lay;
use super::ruler::{pressed, take};
use super::verbs::Verb;
use super::{Rows, menus};
use crate::command::Command;
use crate::graph::PortType;
use crate::graph::{ControlRange, Graph, NodeId};
use crate::nodes::cpu::Touch;
use crate::timeline::grid::BAR;
use crate::timeline::notes::{
    self, CLICKED, LEAST, MOST_VOICES, Note, NoteId, Notes, TOP, VELOCITY, VOICES, is_black,
};
use crate::timeline::{End, Fps, Frames};
use crate::ui::icon::{self, Icon};
use crate::ui::number::{self, NumberAction};
use crate::ui::theme::{self, Theme};
use crate::ui::timeline::side::plain;
use crate::ui::timeline::{Clipboard, View};
use eframe::egui::{
    Align2, Color32, Context, CursorIcon, Modifiers, Painter, Pos2, Rect, Response, Sense, Stroke,
    StrokeKind, Ui, WidgetInfo, WidgetType, pos2, vec2,
};
use std::collections::{BTreeSet, HashMap};

/// How tall one is closed, and that part of one that is open.
pub(super) const CLOSED: f32 = 42.0;

/// How tall the part with how hard the notes are is.
pub(super) const FOOT: f32 = 44.0;

/// How tall a key is, and how many are in sight until a hand says otherwise, at the least and at the
/// most.
const KEY: f32 = 10.0;
const KEYS: f32 = 20.0;
const LEAST_KEYS: f32 = 8.0;
const MOST_KEYS: f32 = 64.0;

/// How wide the keyboard is, and the room for the fold beside a name.
const KEYBOARD: f32 = 44.0;
const FOLD: f32 = 16.0;

/// The key in the middle of a row with no notes: the C over the A of 440.
const MIDDLE: f32 = 60.0;

/// The most of a note's end that a hand holds it by, how far past it one still does, and the
/// narrowest it is drawn.
const END: f32 = 6.0;
const PAST: f32 = 3.0;
const THIN: f32 = 3.0;

/// How near a hand takes hold of how hard a note is.
const NEAR: f32 = 6.0;

/// How far along a hand goes before a note leaves its moment, so one can be taken to another key.
const ALONG: f32 = 4.0;

/// How one that has been opened is looked at.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Look {
    open: bool,
    /// How many keys are in sight.
    keys: f32,
    /// How far up the upper edge of them is, in keys.
    top: f32,
}

impl Look {
    /// With no key in sight that there is none of.
    fn settle(&mut self) {
        self.keys = self.keys.clamp(LEAST_KEYS, MOST_KEYS);
        self.top = self.top.clamp(self.keys, f32::from(TOP) + 1.0);
    }

    fn center(&mut self, on: f32) {
        self.top = on + self.keys * 0.5;
        self.settle();
    }
}

/// What the rows of notes hold between passes.
#[derive(Debug, Clone, Default)]
pub(super) struct Rolls {
    looks: HashMap<NodeId, Look>,
    /// The row that was last taken hold of, and what is chosen on it.
    row: Option<NodeId>,
    chosen: BTreeSet<NoteId>,
    /// A row has been asked for, which is open once it is there: those that were.
    asked: Option<BTreeSet<NodeId>>,
    /// Where the keys were drawn, which the wheel goes up and down.
    keys: Vec<(NodeId, Rect)>,
    /// The row whose number of voices has its menu open.
    voices: Option<NodeId>,
}

impl Rolls {
    /// Keep up with the rows there are.
    pub fn follow(&mut self, graph: &Graph, timeline: NodeId) {
        let there = |id: &NodeId| graph.get(*id).and_then(|n| n.notes());
        self.looks.retain(|id, _| there(id).is_some());
        let row = self.row.as_ref().and_then(there);
        self.chosen
            .retain(|id| row.is_some_and(|row| row.get(*id).is_some()));
        if row.is_none() {
            self.row = None;
        }
        if let Some(were) = &self.asked {
            let new = graph.notes_of(timeline).find(|(id, _)| !were.contains(id));
            if let Some((id, row)) = new {
                self.asked = None;
                self.fold(id, row);
            }
        }
    }

    /// How tall this row is.
    pub fn tall(&self, id: NodeId) -> f32 {
        let look = self.looks.get(&id).filter(|look| look.open);
        look.map_or(CLOSED, |look| CLOSED + look.keys * KEY + FOOT)
    }

    pub fn is_open(&self, id: NodeId) -> bool {
        self.looks.get(&id).is_some_and(|look| look.open)
    }

    /// Open this row or close it, and have it in hand. The first time its notes are in the middle.
    fn fold(&mut self, id: NodeId, row: &Notes) {
        if self.row != Some(id) {
            self.leave();
            self.row = Some(id);
        }
        if let Some(look) = self.looks.get_mut(&id) {
            look.open = !look.open;
            return;
        }
        let mut look = Look {
            open: true,
            keys: KEYS,
            top: 0.0,
        };
        look.center(span(row).map_or(MIDDLE, |(low, high)| f32::midpoint(low, high)));
        self.looks.insert(id, look);
    }

    /// Make the keys of an open row as tall as this, counted in points.
    pub fn raise(&mut self, id: NodeId, tall: f32) {
        if let Some(look) = self.looks.get_mut(&id) {
            look.keys = (tall / KEY).round();
            look.settle();
        }
    }

    /// Nothing on a row of notes is chosen any more, nor is any of them what the keys are for.
    pub fn leave(&mut self) {
        self.row = None;
        self.chosen.clear();
    }

    /// How many notes are chosen. None where no row of them is in hand.
    pub fn many(&self) -> Option<usize> {
        self.row.map(|_| self.chosen.len())
    }

    /// Go up and down the keys that the pointer is over with the wheel, which goes nowhere else then.
    pub fn wheel(&mut self, ui: &Ui) {
        let mut keys = self.keys.iter();
        let under = keys.find(|(_, rect)| ui.rect_contains_pointer(*rect));
        let look = under.and_then(|(id, _)| self.looks.get_mut(id));
        if let Some(look) = look {
            let by = ui.input_mut(|i| {
                let still = (i.zoom_delta() - 1.0).abs() < 1e-4;
                if still {
                    std::mem::take(&mut i.smooth_scroll_delta.y)
                } else {
                    0.0
                }
            });
            look.top += by / KEY;
            look.settle();
        }
    }
}

/// The lowest key there is a note on, and where the highest ends.
fn span(row: &Notes) -> Option<(f32, f32)> {
    let keys = || row.notes().iter().map(|note| f32::from(note.key));
    let low = keys().reduce(f32::min)?;
    Some((low, keys().fold(low, f32::max) + 1.0))
}

/// What a hand has hold of on a row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Held {
    /// One that it is putting down on this key, from this second.
    New(f64, u8),
    /// This one and all that are chosen, or copies of them.
    Note {
        id: NoteId,
        copy: bool,
        click: Click,
    },
    End(NoteId, End),
    /// How hard they are played.
    Velocity(NoteId),
    /// A box round what is to be chosen, from this far up the keys.
    Box(f32),
    /// The keys that are in sight.
    Look,
}

/// One row on screen.
#[derive(Clone, Copy)]
pub(super) struct Shown<'g> {
    pub id: NodeId,
    pub row: &'g Notes,
    pub rect: Rect,
    look: Option<Look>,
}

/// Every row on screen, down it.
fn rows<'g>(lay: &Lay, graph: &'g Graph, rolls: &Rolls) -> Vec<Shown<'g>> {
    let nodes = lay.nodes().filter_map(|(id, rect)| {
        let row = graph.get(id)?.notes()?;
        let look = rolls.looks.get(&id).copied().filter(|look| look.open);
        Some(Shown {
            id,
            row,
            rect,
            look,
        })
    });
    nodes.collect()
}

/// The parts of an open row at `rect`: what it is closed, the keys, and how hard the notes are.
pub(super) fn parts(rect: Rect) -> [Rect; 3] {
    let (head, rest) = rect.split_top_bottom_at_y(rect.min.y + CLOSED);
    let (keys, foot) = rest.split_top_bottom_at_y(rest.max.y - FOOT);
    [head, keys, foot]
}

impl Shown<'_> {
    /// How far up the keys this height is, in keys.
    fn key_at(&self, y: f32) -> f32 {
        let top = self.look.map_or(0.0, |look| look.top);
        top - (y - parts(self.rect)[1].min.y) / KEY
    }

    /// Where the upper edge of what is this far up is.
    fn up(&self, key: f32) -> f32 {
        let top = self.look.map_or(0.0, |look| look.top);
        parts(self.rect)[1].min.y + (top - key) * KEY
    }

    /// The key at this height.
    fn key(&self, y: f32) -> u8 {
        self.key_at(y).floor().clamp(0.0, f32::from(TOP)) as u8
    }

    /// Where a key is, from one side of `x` to the other.
    fn line(&self, x: eframe::egui::Rangef, key: u8) -> Rect {
        let y = self.up(f32::from(key) + 1.0);
        Rect::from_x_y_ranges(x, y..=y + KEY)
    }

    /// Where a note is drawn among the keys.
    fn block(&self, lay: &Lay, fps: Fps, note: &Note) -> Rect {
        let x = |at: f64| lay.x(fps.frames(at));
        let (from, to) = (x(note.at), x(note.end()));
        // Clear of one that begins as it ends.
        let to = (to - 1.0).max(from + THIN);
        let line = self.line((from..=to).into(), note.key);
        line.shrink2(vec2(0.0, 0.5))
    }

    /// Where the top of how hard a note is is.
    fn stem(&self, lay: &Lay, fps: Fps, note: &Note) -> Pos2 {
        let room = velocities(self.rect);
        let y = room.max.y - note.velocity * room.height();
        pos2(lay.x(fps.frames(note.at)), y)
    }

    /// The note under `at` among the keys, and the end it would be held by.
    fn note(&self, lay: &Lay, fps: Fps, at: Pos2) -> Option<(NoteId, Option<End>)> {
        let key = self.key(at.y);
        let same = self.row.notes().iter().filter(|note| note.key == key);
        let mut past = None;
        for note in same {
            let block = self.block(lay, fps, note);
            let end = END.min(block.width() / 3.0);
            if block.x_range().contains(at.x) {
                let held = if at.x < block.min.x + end {
                    Some(End::Start)
                } else if at.x > block.max.x - end {
                    Some(End::Finish)
                } else {
                    None
                };
                return Some((note.id, held));
            }
            if (block.max.x..block.max.x + PAST).contains(&at.x) {
                past = Some((note.id, Some(End::Finish)));
            }
        }
        past
    }

    /// The note whose stem is under `at`: one that is chosen before one that is not, since those of a
    /// chord are at one place, and then the one whose top is nearest.
    fn stem_at(&self, lay: &Lay, fps: Fps, at: Pos2, chosen: &BTreeSet<NoteId>) -> Option<NoteId> {
        let notes = self.row.notes().iter();
        let stems = notes.map(|note| (note.id, self.stem(lay, fps, note)));
        let near = stems.filter(|(_, top)| (top.x - at.x).abs() <= NEAR);
        let nearest = near.min_by(|(a, x), (b, y)| {
            let off = |top: &Pos2| (top.y - at.y).abs();
            let first = chosen.contains(b).cmp(&chosen.contains(a));
            first.then(off(x).total_cmp(&off(y)))
        });
        nearest.map(|(id, _)| id)
    }

    /// What is under `at`, on this row, with this held.
    fn held(
        &self,
        lay: &Lay,
        fps: Fps,
        at: Pos2,
        chosen: &BTreeSet<NoteId>,
        with: Modifiers,
    ) -> Option<Held> {
        self.look?;
        let [head, keys, _] = parts(self.rect);
        if head.y_range().contains(at.y) {
            return Some(Held::Look);
        }
        if !keys.y_range().contains(at.y) {
            let id = self.stem_at(lay, fps, at, chosen)?;
            return Some(Held::Velocity(id));
        }
        Some(match self.note(lay, fps, at) {
            Some((id, Some(end))) if !with.alt && !with.command => Held::End(id, end),
            Some((id, _)) => Held::Note {
                id,
                copy: with.alt,
                click: Click::Nothing,
            },
            None if with.command => Held::Box(self.key_at(at.y)),
            None => {
                let from = fps.second(lay.frame(at.x)).max(0.0);
                Held::New(from, self.key(at.y))
            }
        })
    }
}

/// The room for how hard the notes are, clear of the edges by a knob's half.
fn velocities(row: Rect) -> Rect {
    parts(row)[2].shrink2(vec2(0.0, 5.0))
}

fn row_at<'g>(lay: &Lay, graph: &'g Graph, rolls: &Rolls, at: Pos2) -> Option<Shown<'g>> {
    let mut rows = rows(lay, graph, rolls).into_iter();
    rows.find(|row| row.rect.y_range().contains(at.y))
}

/// Draw every row, with what the pointer is over or has hold of brighter, and what sounds as it plays.
pub(super) fn draw(
    ui: &Ui,
    lay: &Lay,
    view: &View<'_>,
    rolls: &mut Rolls,
    lanes: &Response,
    hand: Option<&Hand>,
) {
    let fps = view.timeline.fps;
    let painter = ui.painter().with_clip_rect(lay.lanes);
    let hot = match hand.map(|hand| &hand.grab) {
        Some(Grab::Notes { id, held, .. }) => Some((*id, *held)),
        Some(_) => None,
        None => lanes.hover_pos().and_then(|at| {
            let row = row_at(lay, view.graph, rolls, at)?;
            let held = row.held(lay, fps, at, &rolls.chosen, Modifiers::NONE)?;
            Some((row.id, held))
        }),
    };
    rolls.keys.clear();
    for row in rows(lay, view.graph, rolls) {
        let hot = hot.filter(|(id, _)| *id == row.id).map(|(_, held)| held);
        let is_hot = match hot {
            Some(Held::Note { id, .. } | Held::End(id, _) | Held::Velocity(id)) => Some(id),
            _ => None,
        };
        let none = BTreeSet::new();
        let of = Drawn {
            row,
            lay,
            view,
            chosen: if rolls.row == Some(row.id) {
                &rolls.chosen
            } else {
                &none
            },
            hot: is_hot,
        };
        painter.rect_filled(row.rect, 0.0, view.theme.bg_sunken());
        of.small(&painter);
        if row.look.is_some() {
            let keys = parts(row.rect)[1].intersect(lay.lanes);
            if keys.is_positive() {
                rolls.keys.push((row.id, keys.with_min_x(lay.heads.min.x)));
            }
            of.keys(&painter);
            of.velocities(&painter);
            if let Some((hand, Held::Box(from))) = hand.zip(hot)
                && hand.moved
            {
                let corner = pos2(hand.pressed_at(lay), row.up(from));
                let band = Rect::from_two_pos(corner, hand.at).intersect(keys);
                let ink = view.theme.primary();
                let line = Stroke::new(1.0, ink);
                painter.rect(
                    band,
                    0.0,
                    ink.gamma_multiply(0.12),
                    line,
                    StrokeKind::Inside,
                );
            }
        }
        let edge = Stroke::new(1.0, view.theme.edge());
        painter.hline(row.rect.x_range(), row.rect.max.y - 0.5, edge);
    }
}

/// What a note that sounds is drawn in, and its key.
fn bright(theme: &Theme) -> Color32 {
    theme
        .port(PortType::Notes)
        .lerp_to_gamma(Color32::WHITE, 0.4)
}

/// One row as it is drawn.
struct Drawn<'a> {
    row: Shown<'a>,
    lay: &'a Lay,
    view: &'a View<'a>,
    chosen: &'a BTreeSet<NoteId>,
    hot: Option<NoteId>,
}

impl Drawn<'_> {
    /// Those of its notes that are in sight along the timeline.
    fn notes(&self) -> impl Iterator<Item = &Note> {
        let fps = self.view.timeline.fps;
        let from = fps.second(self.lay.frame(self.lay.lanes.min.x));
        let to = fps.second(self.lay.frame(self.lay.lanes.max.x));
        let notes = self.row.row.notes().iter();
        notes.filter(move |note| note.end() >= from && note.at <= to)
    }

    /// The color of a note: stronger where it is played harder, and lighter than any while it sounds.
    fn ink(&self, note: &Note) -> Color32 {
        let (theme, head) = (self.view.theme, self.view.head);
        if head.playing && note.holds(head.at) {
            return bright(theme);
        }
        let strong = if self.hot == Some(note.id) { 0.2 } else { 0.0 };
        let strong = (0.35 + 0.65 * note.velocity + strong).min(1.0);
        theme.port(PortType::Notes).gamma_multiply(strong)
    }

    /// All of them small, over the keys they are on, with which of those are in sight.
    fn small(&self, painter: &Painter) {
        let (row, theme) = (&self.row, self.view.theme);
        let rect = row.rect.with_max_y(row.rect.min.y + CLOSED);
        let Some((low, high)) = span(row.row) else {
            if row.look.is_none() {
                let (font, ink) = (theme::ui_font(theme::FONT_BASE - 0.5), theme.text_muted());
                let words = "Click twice to open it and put notes down";
                painter.text(rect.center(), Align2::CENTER_CENTER, words, font, ink);
            }
            return;
        };
        let more = ((12.0 - (high - low)) * 0.5).max(0.0);
        let (low, high) = (low - more, high + more);
        let room = rect.shrink2(vec2(0.0, 5.0));
        let tall = room.height() / (high - low);
        let y = |key: f32| room.min.y + (high - key) * tall;
        if let Some(look) = row.look {
            let seen = y(look.top)..=y(look.top - look.keys);
            let seen = Rect::from_x_y_ranges(rect.x_range(), seen).intersect(rect);
            painter.rect_filled(seen, 0.0, theme.bg_tertiary().gamma_multiply(0.5));
        }
        let fps = self.view.timeline.fps;
        for note in self.notes() {
            let block = row.block(self.lay, fps, note);
            let from = y(f32::from(note.key) + 1.0);
            let block = Rect::from_x_y_ranges(block.x_range(), from..=from + tall.max(2.0));
            painter.rect_filled(block, 0.0, self.ink(note));
        }
    }

    fn keys(&self, painter: &Painter) {
        let (row, theme) = (&self.row, self.view.theme);
        let keys = parts(row.rect)[1];
        let painter = &painter.with_clip_rect(keys.intersect(painter.clip_rect()));
        let last = row.key(keys.max.y);
        for key in last..=row.key(keys.min.y) {
            let line = row.line(keys.x_range(), key);
            if is_black(key) {
                painter.rect_filled(line, 0.0, theme.canvas());
            }
            // Between two octaves, and between the two white keys that have no black one between.
            if matches!(key % 12, 0 | 5) {
                let ink = if key % 12 == 0 {
                    theme.border_normal()
                } else {
                    theme.edge()
                };
                painter.hline(line.x_range(), line.max.y - 0.5, Stroke::new(1.0, ink));
            }
        }
        actions::lines(painter, self.lay, self.view, keys);
        let edge = Stroke::new(1.0, theme.border_normal());
        painter.hline(keys.x_range(), keys.min.y + 0.5, edge);
        let fps = self.view.timeline.fps;
        for note in self.notes() {
            let block = row.block(self.lay, fps, note);
            painter.rect_filled(block, 2.0, self.ink(note));
            if self.chosen.contains(&note.id) {
                // As a clip that is selected has it.
                let line = Stroke::new(2.0, theme.text_primary());
                painter.rect_stroke(block, 2.0, line, StrokeKind::Inside);
            } else {
                let line = Stroke::new(1.0, theme.port(PortType::Notes));
                painter.rect_stroke(block, 2.0, line, StrokeKind::Inside);
            }
        }
        if row.row.notes().is_empty() {
            let (font, ink) = (theme::ui_font(theme::FONT_BASE - 0.5), theme.text_muted());
            let words = "Click to put a note down".to_owned();
            let words = painter.layout_no_wrap(words, font, ink);
            let at = Rect::from_center_size(keys.center(), words.size());
            // Clear of the lines of the grid.
            painter.rect_filled(at.expand2(vec2(6.0, 2.0)), 0.0, theme.bg_sunken());
            painter.galley(at.min, words, ink);
        }
    }

    fn velocities(&self, painter: &Painter) {
        let (row, theme) = (&self.row, self.view.theme);
        let foot = parts(row.rect)[2];
        actions::lines(painter, self.lay, self.view, foot);
        let edge = Stroke::new(1.0, theme.border_normal());
        painter.hline(foot.x_range(), foot.min.y + 0.5, edge);
        let (fps, room) = (self.view.timeline.fps, velocities(row.rect));
        // What is chosen over the rest of its chord.
        let (over, under): (Vec<_>, Vec<_>) =
            (self.notes()).partition(|n| self.chosen.contains(&n.id) || self.hot == Some(n.id));
        for (note, is_over) in
            (under.iter().map(|n| (*n, false))).chain(over.iter().map(|n| (*n, true)))
        {
            let top = row.stem(self.lay, fps, note);
            let ink = if self.chosen.contains(&note.id) {
                theme.text_primary()
            } else if is_over {
                bright(theme)
            } else {
                self.ink(note)
            };
            painter.vline(top.x, top.y..=room.max.y, Stroke::new(2.0, ink));
            painter.circle_filled(top, 3.5, ink);
        }
    }
}

/// Every row's name and the patches it goes into, and the keyboard of each that is open.
pub(super) fn heads(ui: &mut Ui, lay: &Lay, acts: &mut Acts<'_, '_>, hand: Option<&Hand>) {
    let view = acts.view;
    let theme = view.theme;
    for row in rows(lay, view.graph, &acts.desk.rows.rolls) {
        let whole = Rect::from_x_y_ranges(lay.heads.x_range(), row.rect.y_range());
        if !whole.intersects(lay.heads) {
            continue;
        }
        let rect = whole.with_max_y(whole.min.y + CLOSED);
        let response = ui.interact(rect, ui.id().with(("notes", row.id)), Sense::click());
        response.widget_info(|| {
            let name = format!("Row {}", called(&row.row.name, row.id));
            WidgetInfo::labeled(WidgetType::Button, acts.open(), name)
        });
        ui.painter()
            .rect_filled(whole.with_max_y(whole.max.y - 1.0), 0.0, theme.body());
        if response.hovered() {
            let ground = rect.with_max_y(rect.max.y - 1.0);
            ui.painter().rect_filled(ground, 0.0, theme.bg_tertiary());
        }
        let mut outs = Out::of_row(view.graph, row.id).into_iter();
        let words = rect.shrink2(vec2(6.0, 0.0));
        let words = words.with_min_x(words.min.x + FOLD);
        let out = outs.next().filter(Out::is_tagged);
        let y = rect.center().y - if out.is_some() { 10.0 } else { 0.0 };
        if let Some(out) = out {
            out.tag(ui, words.x_range(), y + 20.0, acts);
        }
        actions::name(ui, acts, (row.id, &row.row.name), (words, y), &response);
        menus::node_row(&response, row.id, acts);
        fold(ui, acts, &row, pos2(rect.min.x + 4.0 + FOLD * 0.5, y));
        if row.look.is_some() {
            keyboard(ui, lay, acts, &row, hand);
            voices(ui, acts, &row, whole);
            let foot = parts(whole)[2];
            let font = theme::ui_font(theme::FONT_BASE - 1.0);
            let out = outs.next().filter(Out::is_tagged);
            let y = foot.center().y - if out.is_some() { 10.0 } else { 0.0 };
            let at = pos2(words.min.x, y);
            ui.painter().text(
                at,
                Align2::LEFT_CENTER,
                "Velocity",
                font,
                theme.text_muted(),
            );
            if let Some(out) = out {
                out.tag(ui, words.x_range(), y + 20.0, acts);
            }
            edge(ui, lay, acts, &row);
        }
    }
}

/// The mark that opens a row and closes it.
fn fold(ui: &Ui, acts: &mut Acts<'_, '_>, row: &Shown<'_>, at: Pos2) {
    let (icon, does) = match row.look {
        Some(_) => (Icon::TriangleDown, "Close"),
        None => (Icon::TriangleRight, "Open"),
    };
    let rect = Rect::from_center_size(at, vec2(FOLD, FOLD + 4.0));
    let id = ui.id().with(("notes fold", row.id));
    let response = ui.interact(rect, id, Sense::click());
    let name = format!("{does} {}", called(&row.row.name, row.id));
    crate::ui::accessible(&response, WidgetType::Button, name);
    crate::ui::pointing(&response);
    let theme = acts.view.theme;
    let ink = if response.hovered() {
        theme.text_primary()
    } else {
        theme.text_muted()
    };
    icon::paint(
        ui.painter(),
        Rect::from_center_size(at, vec2(11.0, 11.0)),
        icon,
        ink,
    );
    if response.clicked() {
        open(&mut acts.desk.rows, row);
    }
}

fn open(rows: &mut Rows, row: &Shown<'_>) {
    rows.rolls.fold(row.id, row.row);
    if rows.rolls.is_open(row.id) {
        // All of it in sight.
        rows.sought = Some(row.id);
    }
}

/// The keys, lit where they sound. One that is pressed plays what the row goes into, and so does a
/// note in the hand while the timeline stands still.
fn keyboard(ui: &Ui, lay: &Lay, acts: &mut Acts<'_, '_>, row: &Shown<'_>, hand: Option<&Hand>) {
    let (view, theme) = (acts.view, acts.view.theme);
    let keys = parts(row.rect)[1];
    let x = lay.heads.max.x - KEYBOARD..=lay.heads.max.x - 1.0;
    let rect = Rect::from_x_y_ranges(x, keys.y_range());
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let id = ui.id().with(("notes keys", row.id));
    let response = ui.interact(rect.intersect(lay.heads), id, Sense::click_and_drag());
    let name = format!("Keys of {}", called(&row.row.name, row.id));
    crate::ui::accessible(&response, WidgetType::Other, name);
    let over = ui.input(|i| i.pointer.latest_pos());
    let pressed = over.filter(|_| response.is_pointer_button_down_on());
    let pressed = pressed.map(|at| row.key(at.y));
    let down = pressed.or_else(|| {
        let hand = hand.filter(|_| !view.head.playing)?;
        match &hand.grab {
            Grab::Notes { id, held, .. } if *id == row.id => match held {
                Held::New(_, key) => Some(*key),
                Held::Note { id, copy, .. } => {
                    let copied = acts.desk.rows.rolls.chosen.first().filter(|_| *copy);
                    row.row.get(*copied.unwrap_or(id)).map(|note| note.key)
                }
                _ => None,
            },
            _ => None,
        }
    });
    if let Some(key) = down {
        acts.out.effects.touches.push((row.id, Touch::Key(key)));
        ui.ctx().request_repaint();
    }
    let over = hand.map(|hand| hand.at).or(over);
    let over = over.filter(|at| lay.lanes.contains(*at) && keys.y_range().contains(at.y));
    let over = over.map(|at| row.key(at.y));
    let sounds = |key: u8| {
        if down == Some(key) {
            return true;
        }
        let mut notes = row.row.notes().iter();
        view.head.playing && notes.any(|note| note.key == key && note.holds(view.head.at))
    };
    let (white, black) = (theme.text_secondary(), theme.canvas());
    painter.rect_filled(rect, 0.0, white);
    let font = theme::ui_font(theme::FONT_TINY);
    for key in row.key(keys.max.y)..=row.key(keys.min.y) {
        let line = row.line(rect.x_range(), key);
        let lit = if sounds(key) {
            Some(bright(theme))
        } else if over == Some(key) {
            Some(theme.port(PortType::Notes).gamma_multiply(0.75))
        } else {
            None
        };
        if is_black(key) {
            let short = line.with_max_x(line.min.x + KEYBOARD * 0.6);
            let middle = Stroke::new(1.0, black);
            painter.hline(line.x_range(), line.center().y, middle);
            painter.rect_filled(short, 0.0, black);
            if let Some(lit) = lit {
                painter.rect_filled(short.shrink(1.0), 0.0, lit);
            }
            continue;
        }
        if let Some(lit) = lit {
            painter.rect_filled(line, 0.0, lit);
        }
        if matches!(key % 12, 0 | 5) {
            painter.hline(line.x_range(), line.max.y - 0.5, Stroke::new(1.0, black));
        }
        if key % 12 == 0 {
            let at = line.right_center() - vec2(3.0, 0.0);
            painter.text(
                at,
                Align2::RIGHT_CENTER,
                notes::called(key),
                font.clone(),
                black,
            );
        }
    }
    painter.vline(rect.min.x, rect.y_range(), Stroke::new(1.0, theme.edge()));
}

/// How many of its notes sound at once, beside the keyboard.
fn voices(ui: &mut Ui, acts: &mut Acts<'_, '_>, row: &Shown<'_>, whole: Rect) {
    let (view, theme) = (acts.view, acts.view.theme);
    let keys = parts(whole)[1];
    let left = keys
        .with_max_x(keys.max.x - KEYBOARD)
        .shrink2(vec2(6.0, 8.0));
    let font = theme::ui_font(theme::FONT_BASE - 1.0);
    let at = left.left_top();
    ui.painter()
        .text(at, Align2::LEFT_TOP, "Voices", font, theme.text_muted());
    let rect = Rect::from_min_size(at + vec2(0.0, 18.0), vec2(left.width(), number::HEIGHT));
    let range = ControlRange {
        min: 1.0,
        max: f32::from(MOST_VOICES),
        step: 1.0,
    };
    let (is, default) = (f32::from(row.row.voices()), f32::from(VOICES));
    let label = "Notes that sound at once";
    let spec = plain(label, (is, false), default, range);
    let name = format!("voices of {}", called(&row.row.name, row.id));
    let (lock, free) = (view.lock_cursor, acts.open());
    let action = number::scrub(ui, rect, &*name, &spec, theme, free, lock, 1.0);
    let mut to = match action {
        Some(NumberAction::Set(to)) => Some(to),
        Some(NumberAction::ResetAll) => Some(default),
        Some(NumberAction::Cancel(_)) => {
            acts.out.effects.cancel_timeline = Some(row.id);
            None
        }
        Some(NumberAction::OpenRange) => {
            acts.desk.rows.rolls.voices = Some(row.id);
            None
        }
        _ => None,
    };
    if acts.desk.rows.rolls.voices == Some(row.id) {
        let shown = number::default_menu(ui, rect.left_bottom(), theme);
        if shown.inner || shown.clicked_away {
            acts.desk.rows.rolls.voices = None;
        }
        to = shown.inner.then_some(default).or(to);
    }
    if let Some(to) = to.filter(|to| *to != is) {
        let mut now = row.row.clone();
        now.set_voices(to.round() as u8);
        let live = !number::typed_this_pass(ui.ctx());
        acts.play_notes(row.id, now, "Change voices", live);
    }
}

/// The line under an open row, which makes it taller or shorter. A double-click puts it back.
fn edge(ui: &Ui, lay: &Lay, acts: &mut Acts<'_, '_>, row: &Shown<'_>) {
    let y = row.rect.max.y;
    let strip = Rect::from_x_y_ranges(lay.heads.x_range(), y - EDGE..=y + EDGE);
    let id = ui.id().with(("notes edge", row.id));
    let response = ui.interact(strip, id, Sense::click_and_drag());
    let name = format!("Height of {}", called(&row.row.name, row.id));
    crate::ui::accessible(&response, WidgetType::Slider, name);
    crate::ui::cursor(&response, CursorIcon::ResizeVertical);
    let hand = acts.desk.rows.hand.as_ref();
    let held = hand.is_some_and(|h| matches!(h.grab, Grab::Tall { id, .. } if id == row.id));
    if held || (response.hovered() && hand.is_none()) {
        let line = Stroke::new(2.0, acts.view.theme.border_strong());
        ui.painter().hline(strip.x_range(), y - 0.5, line);
    }
    if crate::ui::clicked_twice(&response) {
        acts.desk.rows.rolls.raise(row.id, KEYS * KEY);
        acts.desk.rows.hand = None;
    } else if let Some(at) = pressed(ui, &response, acts) {
        let was = parts(row.rect)[1].height();
        take(acts, lay, Grab::Tall { id: row.id, was }, at);
    }
}

/// A press on a row: what it takes hold of, chooses or puts down. False where there is no row.
pub(super) fn press(ui: &Ui, lay: &Lay, acts: &mut Acts<'_, '_>, at: Pos2, pressed: bool) -> bool {
    let Some(row) = row_at(lay, acts.view.graph, &acts.desk.rows.rolls, at) else {
        return false;
    };
    if !acts.open() {
        return true;
    }
    let with = ui.input(|i| i.modifiers);
    let fps = acts.view.timeline.fps;
    let rolls = &mut acts.desk.rows.rolls;
    let empty = BTreeSet::new();
    let chosen = if rolls.row == Some(row.id) {
        &rolls.chosen
    } else {
        &empty
    };
    let held = row.held(lay, fps, at, chosen, with);
    if let Some(held) = held {
        ui.ctx().set_cursor_icon(cursor(held));
    }
    if !pressed {
        return true;
    }
    if rolls.row != Some(row.id) {
        rolls.leave();
        rolls.row = Some(row.id);
    }
    let was = rolls.chosen.clone();
    let more = with.shift || with.command;
    let Some(mut held) = held else {
        rolls.chosen.clear();
        acts.desk.selected.clear();
        return true;
    };
    match &mut held {
        Held::Note { id, click, .. } => {
            *click = choose(&mut rolls.chosen, *id, more);
        }
        Held::End(id, _) | Held::Velocity(id) => {
            choose(&mut rolls.chosen, *id, false);
        }
        Held::Box(_) if !more => rolls.chosen.clear(),
        Held::New(..) | Held::Box(_) | Held::Look => {}
    }
    acts.desk.selected.clear();
    let grab = Grab::Notes {
        id: row.id,
        began: row.row.clone(),
        held,
        was,
    };
    take(acts, lay, grab, at);
    true
}

/// Choose this one as a press on it does, and say what is left for a click. One that is chosen
/// already stays, and so do the rest, since the press may be a drag of them all.
fn choose(chosen: &mut BTreeSet<NoteId>, id: NoteId, more: bool) -> Click {
    match (chosen.contains(&id), more) {
        (true, true) => Click::Drop,
        (true, false) => Click::Only,
        (false, more) => {
            if !more {
                chosen.clear();
            }
            chosen.insert(id);
            Click::Nothing
        }
    }
}

/// What a click with no drag leaves chosen.
pub(super) fn clicked(rolls: &mut Rolls, held: Held) {
    if let Held::Note { id, click, .. } = held {
        match click {
            Click::Nothing => {}
            Click::Only => rolls.chosen = BTreeSet::from([id]),
            Click::Drop => {
                rolls.chosen.remove(&id);
            }
        }
    }
}

/// What was chosen before a drag that is put back.
pub(super) fn put_back(rolls: &mut Rolls, row: NodeId, was: &BTreeSet<NoteId>) {
    if rolls.row == Some(row) {
        rolls.chosen.clone_from(was);
    }
}

pub(super) fn cursor(held: Held) -> CursorIcon {
    match held {
        Held::New(..) | Held::Box(_) => CursorIcon::Crosshair,
        Held::Note { copy: true, .. } => CursorIcon::Copy,
        Held::Note { .. } => CursorIcon::Grab,
        Held::End(_, End::Start) => CursorIcon::ResizeWest,
        Held::End(_, End::Finish) => CursorIcon::ResizeEast,
        Held::Velocity(_) | Held::Look => CursorIcon::ResizeVertical,
    }
}

/// A drag on a row: where it was pressed and where it is, in seconds and on screen.
pub(super) struct Drag {
    pub seconds: (f64, f64),
    pub at: (Pos2, Pos2),
    pub catching: bool,
}

/// What a drag makes of a row, what that step is called, and how far it has gone, in words. None
/// where it changes no note.
pub(super) fn dragged(
    ui: &Ui,
    lay: &Lay,
    acts: &mut Acts<'_, '_>,
    (id, began, held): (NodeId, &Notes, Held),
    was: &BTreeSet<NoteId>,
    drag: &Drag,
) -> Option<(Notes, &'static str, String)> {
    let shown = rows(lay, acts.view.graph, &acts.desk.rows.rolls);
    let shown = shown.into_iter().find(|row| row.id == id)?;
    let (from, to) = drag.seconds;
    let (press, at) = drag.at;
    let fps = acts.view.timeline.fps;
    let catch = Catch::of(lay, acts, id, drag.catching);
    let rolls = &mut acts.desk.rows.rolls;
    if matches!(held, Held::New(..) | Held::Note { .. } | Held::Box(_))
        && let Some(look) = rolls.looks.get_mut(&id)
    {
        creep(ui, look, parts(shown.rect)[1], at.y);
    }
    let stamp = |at: f64| super::time::stamp(fps.frame(at), fps);
    match held {
        Held::Look => {
            let (low, high) = span(began)?;
            let more = ((12.0 - (high - low)) * 0.5).max(0.0);
            let room = parts(shown.rect)[0].shrink2(vec2(0.0, 5.0));
            let part = (at.y - room.min.y) / room.height();
            if let Some(look) = rolls.looks.get_mut(&id) {
                look.center(high + more - part * (high - low + 2.0 * more));
            }
            None
        }
        Held::Box(up) => {
            let x = |second: f64| lay.x(fps.frames(second));
            let keys = (up, shown.key_at(at.y));
            let (low, high) = (keys.0.min(keys.1), keys.0.max(keys.1));
            let (left, right) = (x(from).min(at.x), x(from).max(at.x));
            let notes = began.notes().iter().filter(|note| {
                let block = shown.block(lay, fps, note);
                let key = f32::from(note.key);
                key < high && key + 1.0 > low && block.min.x < right && block.max.x > left
            });
            rolls.chosen = notes
                .map(|note| note.id)
                .chain(was.iter().copied())
                .collect();
            None
        }
        Held::New(begins, key) => {
            let (at, long) = catch.new_from(begins, to, CLICKED);
            let mut row = began.clone();
            let id = NoteId::default();
            rolls.chosen = row.put(vec![Note {
                id,
                at,
                long,
                key,
                velocity: VELOCITY,
            }]);
            let said = format!("{}  {long:.2} s", notes::called(key));
            Some((row, "Draw note", said))
        }
        Held::Note { id: note, copy, .. } => {
            let note = *began.get(note)?;
            let still = (at.x - press.x).abs() < ALONG;
            let along = if still {
                0.0
            } else {
                catch.near(note.at + to - from) - note.at
            };
            // Of all that were chosen as it began: copies are what is chosen since.
            let mut ids = was.clone();
            if !ids.contains(&note.id) {
                ids.clone_from(&rolls.chosen);
                ids.retain(|id| began.get(*id).is_some());
                ids.insert(note.id);
            }
            let keys = (shown.key_at(at.y) - shown.key_at(press.y)).round() as i32;
            let (row, chosen) = began.moved(&ids, (along, keys), copy);
            let lead = began.chosen(&ids).position(|n| n.id == note.id);
            let there = lead.and_then(|i| chosen.iter().nth(i)).copied();
            let there = if copy { there } else { Some(note.id) };
            let there = there.and_then(|id| row.get(id)).copied().unwrap_or(note);
            rolls.chosen = chosen;
            let said = format!("{}  {}", notes::called(there.key), stamp(there.at));
            Some((row, if copy { "Copy notes" } else { "Move notes" }, said))
        }
        Held::End(note, end) => {
            let note = *began.get(note)?;
            let ids = rolls.chosen.clone();
            let edge = match end {
                End::Start => note.at,
                End::Finish => note.end(),
            };
            let by = catch.near(edge + to - from) - edge;
            // A step is the least there is on the grid, but for what was shorter.
            let least = catch.every().unwrap_or(LEAST);
            let row = began.changed(&ids, |note| {
                let least = least.min(note.long);
                match end {
                    End::Finish => note.long = (note.long + by).max(least),
                    End::Start => {
                        let to = (note.at + by).min(note.end() - least).max(0.0);
                        note.long = note.end() - to;
                        note.at = to;
                    }
                }
            });
            let long = row.get(note.id).map_or(note.long, |note| note.long);
            let said = format!("{}  {long:.2} s", notes::called(note.key));
            Some((row, "Change note length", said))
        }
        Held::Velocity(note) => {
            let by = (press.y - at.y) / velocities(shown.rect).height();
            let row = began.changed(&rolls.chosen, |note| {
                note.velocity = (note.velocity + by).clamp(0.0, 1.0);
            });
            let is = row.get(note)?.velocity;
            Some((row, "Change velocity", format!("Velocity {is:.2}")))
        }
    }
}

/// Go up or down the keys while a hand is past them.
fn creep(ui: &Ui, look: &mut Look, keys: Rect, y: f32) {
    let past = (keys.min.y - y).max(0.0) - (y - keys.max.y).max(0.0);
    if past != 0.0 {
        look.top += (past / KEY).clamp(-3.0, 3.0) * 12.0 * crate::ui::frame_dt(ui);
        look.settle();
        ui.ctx().request_repaint();
    }
}

/// What a click on a row does that a press does not: its menu, and what is closed opened. False where
/// there is no row.
pub(super) fn clicks(lanes: &Response, lay: &Lay, acts: &mut Acts<'_, '_>, at: Pos2) -> bool {
    let Some(row) = row_at(lay, acts.view.graph, &acts.desk.rows.rolls, at) else {
        return false;
    };
    let head = row.rect.min.y + CLOSED;
    if lanes.secondary_clicked() {
        let fps = acts.view.timeline.fps;
        let keys = row.look.is_some() && at.y > head && at.y < parts(row.rect)[2].min.y;
        let note = row.note(lay, fps, at).filter(|_| keys);
        let rolls = &mut acts.desk.rows.rolls;
        if rolls.row != Some(row.id) {
            rolls.leave();
            rolls.row = Some(row.id);
        }
        if let Some((note, _)) = note {
            choose(&mut rolls.chosen, note, false);
        }
        acts.desk.selected.clear();
        acts.desk.rows.menu = Some(menus::Target::Notes(row.id, note.is_some()));
    } else if crate::ui::clicked_twice(lanes) && at.y < head {
        open(&mut acts.desk.rows, &row);
    }
    true
}

/// What a menu's entry asks for of what is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ask {
    /// This many keys up.
    Up(i32),
    /// This many steps along, ten for a bar.
    Along(Frames),
}

impl Acts<'_, '_> {
    /// A row of notes as it is from now on, and what was done to it.
    pub fn play_notes(&mut self, row: NodeId, notes: Notes, name: &'static str, live: bool) {
        if self.open() {
            let edit = Command::EditNotes {
                row,
                notes,
                name,
                live,
            };
            self.out.effects.commands.push(edit);
        }
    }

    /// The row of notes in hand.
    fn roll(&self) -> Option<(NodeId, &Notes)> {
        let id = self.desk.rows.rolls.row?;
        Some((id, self.view.graph.get(id)?.notes()?))
    }

    /// Whether any note is chosen, so the keys that change what is chosen are for those.
    pub fn plays_notes(&self) -> bool {
        !self.desk.rows.rolls.chosen.is_empty()
    }

    /// A row of notes under the lanes there are, open.
    pub fn add_note_row(&mut self) {
        if !self.open() {
            return;
        }
        let timeline = self.view.node;
        let rows = || self.view.graph.notes_of(timeline);
        let names = (1..).map(|nth| format!("Notes {nth}"));
        let mut free = names.filter(|name| rows().all(|(_, row)| row.name != *name));
        let row = Notes::new(free.next().unwrap_or_default());
        self.desk.rows.rolls.asked = Some(rows().map(|(id, _)| id).collect());
        self.out.effects.commands.push(Command::AddNoteRows {
            timeline,
            rows: vec![row],
            changes: Vec::new(),
        });
    }

    /// Do this to what is chosen. Pressed again and again it is one step to undo.
    pub fn nudge_notes(&mut self, ask: Ask) {
        let Some((id, row)) = self.roll() else {
            return;
        };
        let by = match ask {
            Ask::Up(keys) => (0.0, keys),
            Ask::Along(steps) => {
                let timeline = self.view.timeline;
                let step = timeline.grid.every();
                let bar = timeline.grid.beat() * f64::from(BAR);
                let long = match steps.abs() {
                    10 => bar,
                    _ => step.unwrap_or_else(|| timeline.fps.seconds(1)),
                };
                (long * steps.signum() as f64, 0)
            }
        };
        let (now, _) = row.moved(&self.desk.rows.rolls.chosen, by, false);
        self.play_notes(id, now, "Nudge notes", true);
    }

    pub fn leave_notes(&mut self) {
        self.desk.rows.rolls.chosen.clear();
    }

    /// Do for the notes what this does for clips. False where it is not theirs.
    pub fn verb_on_notes(&mut self, ctx: &Context, verb: Verb) -> bool {
        if let (Verb::Paste, Clipboard::Notes(notes)) = (verb, &self.view.clipboard) {
            let at = self.view.timeline.fps.seconds(self.head());
            self.put_notes(notes, self.on_step(at), "Paste notes");
            return true;
        }
        let Some((id, row)) = self.roll() else {
            return false;
        };
        let chosen = &self.desk.rows.rolls.chosen;
        if verb == Verb::SelectAll {
            self.desk.rows.rolls.chosen = row.all();
            return true;
        }
        if chosen.is_empty() || verb == Verb::Paste {
            return false;
        }
        let held: Vec<Note> = row.chosen(chosen).copied().collect();
        let mut left = row.clone();
        left.take(chosen);
        if matches!(verb, Verb::Copy | Verb::Cut) {
            let names: Vec<String> = held.iter().map(|note| notes::called(note.key)).collect();
            ctx.copy_text(names.join(" "));
            self.out.copied_notes = Some(held.clone());
        }
        match verb {
            Verb::Cut => self.play_notes(id, left, "Cut notes", false),
            Verb::Delete => self.play_notes(id, left, "Delete notes", false),
            Verb::Duplicate => {
                let end = held.iter().map(Note::end).fold(0.0, f64::max);
                let long = end - held[0].at;
                let long = match self.view.timeline.grid.every() {
                    Some(every) => (long / every - 1e-6).ceil() * every,
                    None => long,
                };
                self.put_notes(&held, held[0].at + long, "Duplicate notes");
            }
            _ => {}
        }
        true
    }

    /// The step of the grid that this is on but for less than a frame, or itself.
    fn on_step(&self, at: f64) -> f64 {
        let timeline = self.view.timeline;
        let step = timeline.grid.every().map(|e| (at / e).round() * e);
        let near = |to: &f64| (to - at).abs() < timeline.fps.seconds(1);
        step.filter(near).unwrap_or(at)
    }

    /// Copies of these from `at` on: on the row in hand, or the first there is. The playhead goes after
    /// what is pasted, so the next goes there.
    fn put_notes(&mut self, notes: &[Note], at: f64, name: &'static str) {
        let first = self.view.graph.notes_of(self.view.node).next();
        let Some((id, row)) = self.roll().or(first).filter(|_| self.open()) else {
            self.out.said = Some("There is no row of notes to paste them on.".to_owned());
            return;
        };
        let begins = notes.iter().map(|n| n.at).fold(f64::INFINITY, f64::min);
        let copies = notes.iter().map(|note| Note {
            id: NoteId::default(),
            at: at + note.at - begins,
            ..*note
        });
        let copies: Vec<Note> = copies.collect();
        let end = copies.iter().map(Note::end).fold(at, f64::max);
        let mut row = row.clone();
        let chosen = row.put(copies);
        self.play_notes(id, row, name, false);
        self.desk.selected.clear();
        let rolls = &mut self.desk.rows.rolls;
        (rolls.row, rolls.chosen) = (Some(id), chosen);
        if name == "Paste notes" {
            let fps = self.view.timeline.fps;
            self.seek(fps.frames(self.on_step(end)).round() as Frames);
        }
    }
}
