// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Piano Roll's face: how it plays, its notes on the keys they are on, how hard each of them is
//! played, and how much of it is in sight.
//!
//! **A hand does here what it does on an open row of notes of a timeline**, by the same code
//! ([`crate::ui::roll`]): a press where there is nothing puts a note down, a note is taken along and to
//! other keys by its middle and stretched by its ends, and `Ctrl` from an empty place is a box to
//! choose by. A right-click takes a note out, and on an empty place is a menu. `Delete` takes out what
//! is chosen, and what is copied goes to any other roll.
//!
//! What is in sight and what is chosen are the editor's: they are no step of undo and are not saved.
//! The wheel is the canvas's here as everywhere. Octave goes up and down the keys, the strip at
//! the foot goes along, and a drag past an edge takes what is in sight with it.

use super::synth::{self, CONTROL};
use super::{RegionDef, RegionEvent, RegionUi};
use crate::graph::{PortRef, Value};
use crate::nodes::cpu::Touch;
use crate::nodes::noterow::{GATE, PITCH};
use crate::nodes::sound::pianoroll::{self as node, GRID, LENGTH, MODE, SNIPPET};
use crate::timeline::End;
use crate::timeline::grid::BAR;
use crate::timeline::notes::{self, Note, NoteId, Notes, OCTAVE, TOP};
use crate::ui::menu::keys as shared;
use crate::ui::roll::{self, Catch, Click, Lit, choose};
use crate::ui::theme;
use crate::ui::timeline::Verb;
use eframe::egui::{
    Align2, CursorIcon, Event, EventFilter, Id, Key, Modifiers, Popup, Pos2, Rect, Response, Sense,
    SetOpenCommand, Stroke, StrokeKind, WidgetType, pos2, vec2,
};
use std::collections::BTreeSet;
use std::ops::RangeInclusive;

pub const ROLL: RegionDef = RegionDef {
    size: |_, _| STRIP + STRIP_HIGH + SIDE,
    show,
    claims_pointer: true,
    width: Some(WIDE + 2.0 * SIDE),
    takes: None,
};

const SIDE: f32 = 8.0;
const GAP: f32 = 6.0;
const WIDE: f32 = KEYBOARD + 400.0;

const HEAD: f32 = 4.0;
/// The keys, under the controls: how wide the keyboard is, how tall a key and how many there are.
const KEYBOARD: f32 = 46.0;
const NOTES_TOP: f32 = HEAD + CONTROL + 8.0;
const KEY: f32 = 8.0;
const KEYS: f32 = 26.0;
/// How hard the notes are.
const FOOT: f32 = NOTES_TOP + KEYS * KEY;
const FOOT_HIGH: f32 = 38.0;
/// What of its length is in sight.
const STRIP: f32 = FOOT + FOOT_HIGH + 5.0;
const STRIP_HIGH: f32 = 11.0;

/// The most beats that are in sight at once.
const SEEN: f64 = 16.0;

/// How long a note is that a click makes with no grid, in beats.
const CLICKED: f64 = 0.25;

/// How far a key takes one with no grid, in beats.
const NUDGE: f64 = 1.0 / 32.0;

/// The most of a note's end that a hand holds it by, how far past it one still does, and the
/// narrowest it is drawn.
const END: f32 = 6.0;
const PAST: f32 = 3.0;
const THIN: f32 = 3.0;

/// How near a hand takes hold of how hard a note is, and how far along it goes before a note leaves
/// its moment.
const NEAR: f32 = 6.0;
const ALONG: f32 = 4.0;

/// What a hand has hold of.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Held {
    /// One that it is putting down on this key.
    New(u8),
    Note {
        id: NoteId,
        copy: bool,
        click: Click,
    },
    End(NoteId, End),
    Velocity(NoteId),
    Box,
    Nothing,
}

/// A drag, and what the notes were as it began.
#[derive(Debug, Clone)]
struct Drag {
    held: Held,
    began: Notes,
    was: BTreeSet<NoteId>,
    /// Where it was pressed: on screen, and in beats and keys.
    press: Pos2,
    from: (f64, f32),
    /// It has gone further than a click does.
    moved: bool,
}

/// What of the notes is in sight, and what is chosen of them.
#[derive(Debug, Clone, Default)]
struct Look {
    /// How far up the upper edge is, in keys.
    top: f32,
    /// The beat the left edge is on.
    left: f64,
    chosen: BTreeSet<NoteId>,
    /// The keyboard is the notes', from a press on them on.
    typed: bool,
    /// The face was pressed on the last pass.
    pressed: bool,
    drag: Option<Drag>,
    /// The beat that the menu was opened at.
    menu: f64,
}

/// What a pass makes of the notes.
enum Made {
    Nothing,
    /// A part of a drag, or of a key that is held.
    Going(Notes),
    /// A step of undo of its own.
    Step(Notes),
    /// The drag is back where it began.
    Back(Notes),
}

impl Look {
    /// The first look at these: they are in the middle.
    fn new(notes: &Notes) -> Self {
        let keys = || notes.notes().iter().map(|note| f32::from(note.key));
        let middle = match (keys().reduce(f32::min), keys().reduce(f32::max)) {
            (Some(low), Some(high)) => f32::midpoint(low, high + 1.0),
            _ => 60.0,
        };
        Self {
            top: (middle + KEYS * 0.5).ceil(),
            ..Self::default()
        }
    }

    /// Bring the chosen ones in sight, where none of them is.
    fn seek(&mut self, notes: &Notes) {
        let of = || notes.chosen(&self.chosen);
        let up = self.top - KEYS..self.top;
        let along = self.left..self.left + SEEN;
        if of().any(|n| up.contains(&f32::from(n.key)) && along.contains(&n.at)) {
            return;
        }
        if let Some(first) = of().next().copied() {
            self.top = (f32::from(first.key) + KEYS * 0.5).ceil();
            self.left = first.at;
        }
    }

    fn settle(&mut self, long: f64) {
        self.top = self.top.clamp(KEYS, f32::from(TOP) + 1.0);
        self.left = self.left.clamp(0.0, (long - SEEN).max(0.0));
    }
}

/// Where the notes are on screen.
struct Lay {
    keys: Rect,
    foot: Rect,
    z: f32,
    top: f32,
    left: f64,
    /// How many beats there are, and how wide one is.
    long: f64,
    beat: f32,
}

impl Lay {
    fn new(keys: Rect, foot: Rect, z: f32, look: &Look, long: f64) -> Self {
        Self {
            keys,
            foot,
            z,
            top: look.top,
            left: look.left,
            long,
            beat: keys.width() / long.min(SEEN) as f32,
        }
    }

    fn x(&self, at: f64) -> f32 {
        self.keys.min.x + (at - self.left) as f32 * self.beat
    }

    fn at(&self, x: f32) -> f64 {
        self.left + f64::from((x - self.keys.min.x) / self.beat)
    }

    /// How far up the keys this height is, in keys.
    fn up(&self, y: f32) -> f32 {
        self.top - (y - self.keys.min.y) / (KEY * self.z)
    }

    fn y(&self, up: f32) -> f32 {
        self.keys.min.y + (self.top - up) * KEY * self.z
    }

    fn key(&self, y: f32) -> u8 {
        self.up(y).floor().clamp(0.0, f32::from(TOP)) as u8
    }

    /// The keys in sight.
    fn seen(&self) -> RangeInclusive<u8> {
        self.key(self.keys.max.y - 0.01)..=self.key(self.keys.min.y + 0.01)
    }

    /// Where a key is in a column.
    fn line(&self, column: Rect, key: u8) -> Rect {
        let y = self.y(f32::from(key) + 1.0);
        Rect::from_x_y_ranges(column.x_range(), y..=y + KEY * self.z)
    }

    fn block(&self, note: &Note) -> Rect {
        let (from, to) = (self.x(note.at), self.x(note.end().min(self.long)));
        // Clear of one that begins as it ends.
        let to = (to - self.z).max(from + THIN * self.z);
        let line = self.line(self.keys, note.key);
        Rect::from_x_y_ranges(from..=to, line.y_range()).shrink2(vec2(0.0, 0.5 * self.z))
    }

    /// The room for how hard the notes are.
    fn velocities(&self) -> Rect {
        self.foot.shrink2(vec2(0.0, 5.0 * self.z))
    }

    /// The top of how hard a note is, clear of the left edge.
    fn stem(&self, note: &Note) -> Pos2 {
        let room = self.velocities();
        let y = room.max.y - note.velocity * room.height();
        pos2(self.x(note.at) + 4.0 * self.z, y)
    }

    /// Those notes that are in what plays.
    fn notes<'n>(&self, notes: &'n Notes) -> impl Iterator<Item = &'n Note> {
        let long = self.long;
        notes.notes().iter().filter(move |note| note.at < long)
    }

    /// How far `along` these go with none of them past the end, where it would be out of sight.
    fn within(&self, notes: &Notes, ids: &BTreeSet<NoteId>, along: f64, step: Option<f64>) -> f64 {
        let last = notes.chosen(ids).map(|note| note.at).fold(0.0, f64::max);
        along.min((self.long - step.unwrap_or(notes::LEAST) - last).max(0.0))
    }

    /// The note under `at` among the keys, and the end it would be held by.
    fn note(&self, notes: &Notes, at: Pos2) -> Option<(NoteId, Option<End>)> {
        let key = self.key(at.y);
        let mut past = None;
        for note in self.notes(notes).filter(|note| note.key == key) {
            let block = self.block(note);
            let end = (END * self.z).min(block.width() / 3.0);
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
            if (block.max.x..block.max.x + PAST * self.z).contains(&at.x) {
                past = Some((note.id, Some(End::Finish)));
            }
        }
        past
    }

    /// The note whose stem is under `at`: one that is chosen before one that is not, since those of a
    /// chord are at one place, and then the one whose top is nearest.
    fn stem_at(&self, notes: &Notes, at: Pos2, chosen: &BTreeSet<NoteId>) -> Option<NoteId> {
        let stems = self.notes(notes).map(|note| (note.id, self.stem(note)));
        let near = stems.filter(|(_, top)| (top.x - at.x).abs() <= NEAR * self.z);
        let nearest = near.min_by(|(a, x), (b, y)| {
            let off = |top: &Pos2| (top.y - at.y).abs();
            let first = chosen.contains(b).cmp(&chosen.contains(a));
            first.then(off(x).total_cmp(&off(y)))
        });
        nearest.map(|(id, _)| id)
    }

    /// What is under `at`, with this held.
    fn held(&self, notes: &Notes, at: Pos2, chosen: &BTreeSet<NoteId>, with: Modifiers) -> Held {
        if self.foot.contains(at) {
            return (self.stem_at(notes, at, chosen)).map_or(Held::Nothing, Held::Velocity);
        }
        if !self.keys.contains(at) {
            return Held::Nothing;
        }
        match self.note(notes, at) {
            Some((id, Some(end))) if !with.alt && !with.command => Held::End(id, end),
            Some((id, _)) => Held::Note {
                id,
                copy: with.alt,
                click: Click::Nothing,
            },
            None if with.command => Held::Box,
            None => Held::New(self.key(at.y)),
        }
    }
}

fn cursor(held: Held) -> Option<CursorIcon> {
    Some(match held {
        Held::New(_) | Held::Box => CursorIcon::Crosshair,
        Held::Note { copy: true, .. } => CursorIcon::Copy,
        Held::Note { .. } => CursorIcon::Grab,
        Held::End(_, End::Start) => CursorIcon::ResizeWest,
        Held::End(_, End::Finish) => CursorIcon::ResizeEast,
        Held::Velocity(_) => CursorIcon::ResizeVertical,
        Held::Nothing => return None,
    })
}

fn show(r: &mut RegionUi<'_>) -> Vec<RegionEvent> {
    let nothing = Notes::new(String::new());
    let node = r.node;
    let now = node.values.get(SNIPPET).and_then(Value::notes);
    let now = now.unwrap_or(&nothing);
    let long = node::beats(f64::from(r.number_now(LENGTH)));
    let memory = Id::new(("piano roll", r.id));
    let look = r.ui.data(|d| d.get_temp::<Look>(memory));
    let mut look = look.unwrap_or_else(|| Look::new(now));
    if !look.chosen.is_empty() {
        // Not one that is out of sight past the end.
        let there = now.notes().iter().filter(|note| note.at < long);
        let there: BTreeSet<NoteId> = there.map(|note| note.id).collect();
        look.chosen.retain(|id| there.contains(id));
    }

    let mut out = controls(r, &mut look);
    look.settle(long);
    let notes = place(r, KEYBOARD, NOTES_TOP, WIDE - KEYBOARD, KEYS * KEY);
    let foot = place(r, KEYBOARD, FOOT, WIDE - KEYBOARD, FOOT_HIGH);
    let lay = Lay::new(notes, foot, r.zoom, &look, long);
    let made = hand(r, &lay, now, &mut look, &mut out);
    let (edited, is_back, is_step) = match made {
        Made::Nothing => (None, false, false),
        Made::Going(notes) => (Some(notes), false, false),
        Made::Step(notes) => (Some(notes), false, true),
        Made::Back(notes) => (Some(notes), true, false),
    };
    look.settle(long);
    // What is drawn is what the hand has made of it on this pass.
    let lay = Lay::new(notes, foot, r.zoom, &look, long);
    let shown = edited.as_ref().unwrap_or(now);
    let sounds = sounding(r);
    draw(r, &lay, shown, &look, &sounds);
    out.extend(keyboard(r, &lay, shown, &look, &sounds));
    strip(r, &lay, shown, &mut look);
    if is_back {
        out.push(RegionEvent::PutBack);
    } else if let Some(notes) = edited.filter(|notes| notes != now) {
        if is_step {
            out.push(RegionEvent::Alone);
        }
        out.push(RegionEvent::Value {
            key: SNIPPET,
            value: Value::Notes(notes),
        });
    }
    r.ui.data_mut(|d| d.insert_temp(memory, look));
    out
}

/// A part of the face.
fn place(r: &RegionUi<'_>, left: f32, top: f32, wide: f32, high: f32) -> Rect {
    let min = r.rect.min + vec2(SIDE + left, top) * r.zoom;
    Rect::from_min_size(min, vec2(wide, high) * r.zoom)
}

/// The line over the notes.
fn controls(r: &mut RegionUi<'_>, look: &mut Look) -> Vec<RegionEvent> {
    const MODE_WIDE: f32 = 122.0;
    const OCTAVE_WIDE: f32 = 46.0;
    const GRID_WIDE: f32 = WIDE - MODE_WIDE - OCTAVE_WIDE - 2.0 * GAP;
    let mut left = 0.0;
    let mut cell = |r: &RegionUi<'_>, wide: f32| {
        let cell = place(r, left, HEAD, wide, CONTROL);
        left += wide + GAP;
        cell
    };
    let mode = cell(r, MODE_WIDE);
    let grid = cell(r, GRID_WIDE);
    let octave = cell(r, OCTAVE_WIDE);
    let mut out = Vec::new();
    out.extend(synth::switch(r, mode, MODE, "Mode"));
    out.extend(synth::switch(r, grid, GRID, "Grid"));
    let slot = synth::under(r, octave, "Octave");
    let (down, up) = slot.split_left_right_at_fraction(0.5);
    let half = r.zoom;
    for (rect, by, words, part) in [
        (
            down.with_max_x(down.max.x - half),
            -OCTAVE,
            "−",
            "octaveDown",
        ),
        (up.with_min_x(up.min.x + half), OCTAVE, "+", "octaveUp"),
    ] {
        if super::button(r, rect, words, part) {
            look.top += by as f32;
        }
    }
    out
}

/// The keys that sound, by what the node gives.
fn sounding(r: &RegionUi<'_>) -> BTreeSet<u8> {
    let Some(arriving) = r.live.arriving else {
        return BTreeSet::new();
    };
    let list = |key| {
        arriving
            .uniforms
            .list(PortRef::new(r.id, key))
            .unwrap_or(&[])
    };
    let voices = list(GATE).iter().zip(list(PITCH));
    let down = voices.filter(|(gate, _)| **gate > 0.5);
    down.map(|(_, pitch)| (69.0 + 12.0 * (pitch / 440.0).log2()).round() as u8)
        .collect()
}

/// What the pointer and the keys make of the notes on this pass.
fn hand(
    r: &RegionUi<'_>,
    lay: &Lay,
    now: &Notes,
    look: &mut Look,
    out: &mut Vec<RegionEvent>,
) -> Made {
    let Some(grab) = &r.grab else {
        return Made::Nothing;
    };
    let (is_let_go, with) = r.ui.input_mut(|i| {
        // One let go of while this was not on screen, as on another tab, is over.
        let over = !i.pointer.primary_down() && !i.pointer.primary_released();
        let escapes = look.drag.is_some() && i.consume_key(Modifiers::NONE, Key::Escape);
        (
            escapes.then_some(true).or(over.then_some(false)),
            i.modifiers,
        )
    });
    if let Some(is_back) = is_let_go
        && let Some(drag) = look.drag.take()
        && is_back
    {
        look.chosen = drag.was;
        grab.request_focus();
        return Made::Back(drag.began);
    }
    typed(r, grab, look);
    if grab.has_focus()
        && look.drag.is_none()
        && let Some(verb) = asked(r)
        && let Some(notes) = clipboard(r, lay, now, look, verb, out)
    {
        return Made::Step(notes);
    }
    if let Some(notes) = keys(r, lay, grab, now, look) {
        return notes;
    }
    let menu = menu(r, lay, grab, now, look);
    if let Some(notes) = menu.or_else(|| struck_out(lay, grab, now, look)) {
        return Made::Step(notes);
    }
    let began = look.drag.as_ref().map(|drag| drag.began.clone());
    let edited = pointer(r, lay, grab, now, look, with);
    match edited {
        Some(notes) if began.as_ref() == Some(&notes) && notes != *now => Made::Back(notes),
        Some(notes) => Made::Going(notes),
        None => Made::Nothing,
    }
}

/// What the clipboard's keys ask for, which come as events. The first of a pass is done.
fn asked(r: &RegionUi<'_>) -> Option<Verb> {
    let mut asked = None;
    r.ui.input_mut(|i| {
        i.events.retain(|event| {
            let verb = match event {
                Event::Copy => Verb::Copy,
                Event::Cut => Verb::Cut,
                Event::Paste(_) => Verb::Paste,
                _ => return true,
            };
            asked.get_or_insert(verb);
            false
        });
    });
    asked
}

fn clipboard(
    r: &RegionUi<'_>,
    lay: &Lay,
    now: &Notes,
    look: &mut Look,
    verb: Verb,
    out: &mut Vec<RegionEvent>,
) -> Option<Notes> {
    if verb == Verb::Paste {
        // After what is chosen, which is then what was pasted, so the next goes after that.
        let end = now.chosen(&look.chosen).map(Note::end).reduce(f64::max);
        let from = end.unwrap_or(look.left);
        let from = grid_step(r).map_or(from, |step| (from / step - 1e-6).ceil() * step);
        return pasted(r, lay, now, look, from);
    }
    let held: Vec<Note> = now.chosen(&look.chosen).copied().collect();
    if held.is_empty() {
        return None;
    }
    r.ui.ctx().copy_text(notes::words(&held));
    out.push(RegionEvent::CopyNotes(held));
    (verb == Verb::Cut).then(|| {
        let mut row = now.clone();
        row.take(&std::mem::take(&mut look.chosen));
        row
    })
}

/// The notes with what was copied put down from this beat on, but for what of it would be past the end.
/// None where that is all of it.
fn pasted(r: &RegionUi<'_>, lay: &Lay, now: &Notes, look: &mut Look, from: f64) -> Option<Notes> {
    let copied = r.live.copied_notes;
    let first = copied.iter().map(|n| n.at).fold(f64::INFINITY, f64::min);
    let there = copied.iter().map(|note| Note {
        id: NoteId::default(),
        at: from + note.at - first,
        ..*note
    });
    let there: Vec<Note> = there.filter(|note| note.at < lay.long - 1e-6).collect();
    if there.is_empty() {
        return None;
    }
    let mut row = now.clone();
    look.chosen = row.put(there);
    look.seek(&row);
    Some(row)
}

/// The menu that a right-click opens where there is no note.
fn menu(
    r: &RegionUi<'_>,
    lay: &Lay,
    grab: &Response,
    now: &Notes,
    look: &mut Look,
) -> Option<Notes> {
    let at = grab.interact_pointer_pos();
    let at = at.filter(|at| lay.keys.contains(*at) && lay.note(now, *at).is_none());
    let at = at.filter(|_| grab.secondary_clicked());
    if let Some(at) = at {
        let beat = lay.at(at.x);
        look.menu = grid_step(r).map_or(beat, |step| (beat / step + 1e-6).floor() * step);
    }
    let shown = Popup::context_menu(grab)
        .open_memory(at.map(|_| SetOpenCommand::Bool(true)))
        .show(|ui| {
            ui.set_min_width(170.0);
            let mut entry = |label, key, enabled| {
                let key = crate::ui::menu::said(ui.ctx(), key);
                crate::ui::menu::row(ui, label, Some(key), enabled).clicked()
            };
            let some = !r.live.copied_notes.is_empty();
            if entry("Paste notes", &shared::PASTE, some) {
                Some(Verb::Paste)
            } else if entry(
                "Select all notes",
                &shared::SELECT_ALL,
                !now.notes().is_empty(),
            ) {
                Some(Verb::SelectAll)
            } else {
                None
            }
        });
    let verb = shown.and_then(|shown| shown.inner)?;
    // The press on the menu took the keyboard away.
    grab.request_focus();
    look.typed = true;
    if verb == Verb::Paste {
        return pasted(r, lay, now, look, look.menu);
    }
    look.chosen = lay.notes(now).map(|note| note.id).collect();
    None
}

/// The notes without the one that was right-clicked.
fn struck_out(lay: &Lay, grab: &Response, now: &Notes, look: &mut Look) -> Option<Notes> {
    let at = grab.interact_pointer_pos()?;
    if !grab.secondary_clicked() || !lay.keys.contains(at) {
        return None;
    }
    let (id, _) = lay.note(now, at)?;
    let mut row = now.clone();
    row.take(&BTreeSet::from([id]));
    look.chosen.remove(&id);
    Some(row)
}

/// Keep the keyboard over a press on the rest of the face, and choose nothing once it has gone
/// elsewhere: the keys are the canvas's then, and `Delete` is the node's.
fn typed(r: &RegionUi<'_>, grab: &Response, look: &mut Look) {
    let is_pressed = r.ui.input(|i| i.pointer.any_pressed());
    let is_pressed = is_pressed && r.ui.rect_contains_pointer(r.rect);
    // egui takes the keyboard away for a press on another widget, after this on the same pass.
    let was_pressed = std::mem::replace(&mut look.pressed, is_pressed);
    if look.typed && !grab.has_focus() {
        let is_free = r.ui.memory(|m| m.focused().is_none());
        if (is_pressed || was_pressed) && is_free {
            grab.request_focus();
        } else {
            look.chosen.clear();
        }
    }
    look.typed = grab.has_focus();
    if look.typed {
        let arrows = EventFilter {
            horizontal_arrows: true,
            vertical_arrows: true,
            ..EventFilter::default()
        };
        r.ui.memory_mut(|m| m.set_focus_lock_filter(grab.id, arrows));
    }
}

/// What the pointer does to the notes.
fn pointer(
    r: &RegionUi<'_>,
    lay: &Lay,
    grab: &Response,
    now: &Notes,
    look: &mut Look,
    with: Modifiers,
) -> Option<Notes> {
    if look.drag.is_none()
        && let Some(at) = grab.hover_pos()
        && let Some(icon) = cursor(lay.held(now, at, &look.chosen, with))
    {
        r.ui.ctx().set_cursor_icon(icon);
    }
    let is_down = grab.is_pointer_button_down_on() && r.ui.input(|i| i.pointer.primary_down());
    let at = grab.interact_pointer_pos();
    let at = at.or_else(|| r.ui.input(|i| i.pointer.latest_pos()))?;
    // A quick click is over within one pass.
    if look.drag.is_none() && (is_down || grab.clicked()) {
        let press = r.ui.input(|i| i.pointer.press_origin()).unwrap_or(at);
        if !lay.keys.contains(press) && !lay.foot.contains(press) {
            return None;
        }
        grab.request_focus();
        look.typed = true;
        look.drag = Some(press_on(lay, now, look, press, with));
    }
    let mut drag = look.drag.take()?;
    drag.moved |= (at - drag.press).length() > ALONG;
    if let Some(icon) = cursor(drag.held) {
        r.ui.ctx().set_cursor_icon(icon);
    }
    let edited = if drag.moved || matches!(drag.held, Held::New(_)) {
        dragged(r, lay, look, &drag, at)
    } else {
        None
    };
    if is_down {
        if drag.moved && !matches!(drag.held, Held::Velocity(_)) {
            creep(r, lay, look, at);
        }
        look.drag = Some(drag);
    } else if !drag.moved
        && let Held::Note { id, click, .. } = drag.held
    {
        roll::clicked(&mut look.chosen, id, click);
    }
    edited
}

/// What a press takes hold of and chooses.
fn press_on(lay: &Lay, now: &Notes, look: &mut Look, at: Pos2, with: Modifiers) -> Drag {
    let was = look.chosen.clone();
    let more = with.shift || with.command;
    let mut held = lay.held(now, at, &look.chosen, with);
    match &mut held {
        Held::Note { id, click, .. } => *click = choose(&mut look.chosen, *id, more),
        Held::End(id, _) | Held::Velocity(id) => {
            choose(&mut look.chosen, *id, false);
        }
        Held::Box | Held::Nothing if !more => look.chosen.clear(),
        Held::New(_) | Held::Box | Held::Nothing => {}
    }
    Drag {
        held,
        began: now.clone(),
        was,
        press: at,
        from: (lay.at(at.x), lay.up(at.y)),
        moved: false,
    }
}

/// The keyboard while the notes were the last thing pressed.
fn keys(
    r: &RegionUi<'_>,
    lay: &Lay,
    grab: &Response,
    now: &Notes,
    look: &mut Look,
) -> Option<Made> {
    if !grab.has_focus() || look.drag.is_some() {
        return None;
    }
    let (struck, all) = r.ui.input_mut(|i| {
        // Both are the face's while it has the keys, so one press too many leaves the node.
        let delete = i.consume_key(Modifiers::NONE, Key::Delete);
        let back = i.consume_key(Modifiers::NONE, Key::Backspace);
        (delete || back, i.consume_key(Modifiers::COMMAND, Key::A))
    });
    if all {
        look.chosen = lay.notes(now).map(|note| note.id).collect();
    }
    if look.chosen.is_empty() {
        return None;
    }
    if struck {
        let mut row = now.clone();
        row.take(&std::mem::take(&mut look.chosen));
        return Some(Made::Step(row));
    }
    let (along, keys) = nudges(r);
    if (along, keys) == (0.0, 0) {
        return None;
    }
    let along = lay.within(now, &look.chosen, along, grid_step(r));
    let (row, _) = now.moved(&look.chosen, (along, keys), false);
    Some(Made::Going(row))
}

/// How far the keys take what is chosen, in beats and in keys: those that take the notes of a timeline's
/// row, with `Shift` for an octave and for a bar.
fn nudges(r: &RegionUi<'_>) -> (f64, i32) {
    let step = grid_step(r).unwrap_or(NUDGE);
    r.ui.input_mut(|i| {
        // The key alone matches it with Shift held as well.
        let is_far = i.modifiers.shift;
        let mut many = |with: Modifiers, key| i.count_and_consume_key(with, key) as i32;
        let keys = many(Modifiers::NONE, Key::ArrowUp) - many(Modifiers::NONE, Key::ArrowDown);
        let on = many(Modifiers::ALT, Key::ArrowRight) + many(Modifiers::NONE, Key::Period);
        let back = many(Modifiers::ALT, Key::ArrowLeft) + many(Modifiers::NONE, Key::Comma);
        let (octave, step) = if is_far {
            (OCTAVE, f64::from(BAR))
        } else {
            (1, step)
        };
        (f64::from(on - back) * step, keys * octave)
    })
}

/// How long a step of the grid is, in beats, where it is on.
fn grid_step(r: &RegionUi<'_>) -> Option<f64> {
    let step = node::grid(r.node).to_beat();
    step.map(|step| 1.0 / f64::from(step))
}

/// What a drag that is at `at` makes of the notes. None where it changes none.
fn dragged(r: &RegionUi<'_>, lay: &Lay, look: &mut Look, drag: &Drag, at: Pos2) -> Option<Notes> {
    let began = &drag.began;
    // A click with Shift is for one more, and stays on the grid.
    let is_free = drag.moved && r.ui.input(|i| i.modifiers.shift);
    let catch = Catch {
        every: grid_step(r).filter(|_| !is_free),
        on: Vec::new(),
        reach: f64::from(ALONG * lay.z / lay.beat),
    };
    let (from, to) = (drag.from.0, lay.at(at.x));
    match drag.held {
        Held::New(key) => {
            let within = |at: f64| at.clamp(0.0, lay.long - 1e-3);
            let (at, long) = catch.new_from(within(from), within(to), CLICKED);
            let long = long.min(lay.long - at);
            let (row, chosen) = roll::drawn(began, (at, long), key);
            look.chosen = chosen;
            Some(row)
        }
        Held::Note { id, copy, .. } => {
            let note = began.get(id)?;
            let still = (at.x - drag.press.x).abs() < ALONG;
            let along = if still {
                0.0
            } else {
                catch.near(note.at + to - from) - note.at
            };
            let ids = roll::together(began, note, &drag.was, &look.chosen);
            let along = lay.within(began, &ids, along, catch.every);
            let keys = (lay.up(at.y) - drag.from.1).round() as i32;
            let now = &look.chosen;
            let (row, chosen, _) = roll::taken(began, note, &drag.was, now, (along, keys), copy);
            look.chosen = chosen;
            Some(row)
        }
        Held::End(id, end) => {
            let note = began.get(id)?;
            let edge = match end {
                End::Start => note.at,
                End::Finish => note.end(),
            };
            let by = catch.near((edge + to - from).min(lay.long)) - edge;
            Some(roll::stretched(began, &look.chosen, end, by, &catch))
        }
        Held::Velocity(_) => {
            let by = (drag.press.y - at.y) / lay.velocities().height();
            Some(roll::harder(began, &look.chosen, by))
        }
        Held::Box => {
            let band = band(lay, drag, at);
            let inside = lay.notes(began).filter(|n| lay.block(n).intersects(band));
            let ids = inside.map(|note| note.id);
            look.chosen = ids.chain(drag.was.iter().copied()).collect();
            None
        }
        Held::Nothing => None,
    }
}

/// The box a hand chooses by.
fn band(lay: &Lay, drag: &Drag, at: Pos2) -> Rect {
    let corner = pos2(lay.x(drag.from.0), lay.y(drag.from.1));
    Rect::from_two_pos(corner, at).intersect(lay.keys)
}

/// Go on past an edge while a hand is past it.
fn creep(r: &RegionUi<'_>, lay: &Lay, look: &mut Look, at: Pos2) {
    let past = |at: f32, from: f32, to: f32| (at - to).max(0.0) - (from - at).max(0.0);
    let dt = crate::ui::frame_dt(r.ui);
    let down = past(at.y, lay.keys.min.y, lay.keys.max.y) / (KEY * lay.z);
    let along = past(at.x, lay.keys.min.x, lay.keys.max.x) / (KEY * lay.z);
    if down != 0.0 || along != 0.0 {
        look.top -= down.clamp(-3.0, 3.0) * 12.0 * dt;
        look.left += f64::from(along.clamp(-3.0, 3.0) * 4.0 * dt);
        r.ui.ctx().request_repaint();
    }
}

/// The lines of the beats and of the grid.
fn lines(r: &RegionUi<'_>, lay: &Lay, rect: Rect) {
    /// The least there is between two lines.
    const APART: f32 = 5.0;
    let step = node::grid(r.node).to_beat().unwrap_or(1);
    let painter =
        r.ui.painter()
            .with_clip_rect(rect.intersect(r.ui.clip_rect()));
    let hair = 1.0 / painter.pixels_per_point();
    let ink = r.theme.border_normal();
    let last = (lay.long * f64::from(step)).ceil() as u32;
    for i in 0..=last {
        let strong = if i % (step * BAR) == 0 {
            1.6
        } else if i % step == 0 {
            0.7
        } else if lay.beat / step as f32 >= APART * lay.z {
            0.35
        } else {
            continue;
        };
        let x = lay.x(f64::from(i) / f64::from(step));
        let line = Stroke::new(hair, ink.gamma_multiply(strong));
        painter.vline(x, rect.y_range(), line);
    }
}

fn draw(r: &RegionUi<'_>, lay: &Lay, notes: &Notes, look: &Look, sounds: &BTreeSet<u8>) {
    let (z, theme) = (lay.z, r.theme);
    let clip = r.ui.clip_rect();
    let whole = r.ui.painter();
    whole.rect_filled(lay.keys, 0.0, theme.bg_sunken());
    whole.rect_filled(lay.foot, 0.0, theme.bg_sunken());
    let keys = whole.with_clip_rect(lay.keys.intersect(clip));
    roll::ground(&keys, lay.seen(), |key| lay.line(lay.keys, key), theme, z);
    lines(r, lay, lay.keys);
    lines(r, lay, lay.foot);
    let over = r.grab.as_ref().and_then(Response::hover_pos);
    let hot = match &look.drag {
        Some(drag) => match drag.held {
            Held::Note { id, .. } | Held::End(id, _) | Held::Velocity(id) => Some(id),
            _ => None,
        },
        None => over.and_then(
            |at| match lay.held(notes, at, &look.chosen, Modifiers::NONE) {
                Held::Note { id, .. } | Held::End(id, _) | Held::Velocity(id) => Some(id),
                _ => None,
            },
        ),
    };
    let head = r.live.playhead.map(f64::from);
    let ink = |note: &Note| {
        let is_on = head.is_some_and(|at| note.holds(at)) && sounds.contains(&note.key);
        roll::ink(theme, note, hot == Some(note.id), is_on)
    };
    for note in lay.notes(notes) {
        let is_chosen = look.chosen.contains(&note.id);
        roll::block(&keys, lay.block(note), ink(note), is_chosen, theme, z);
    }
    if notes.notes().is_empty() {
        let (font, ink) = (
            theme::ui_font((theme::FONT_BASE - 0.5) * z),
            theme.text_muted(),
        );
        let words = "Click to put a note down".to_owned();
        let words = keys.layout_no_wrap(words, font, ink);
        let at = Rect::from_center_size(lay.keys.center(), words.size());
        keys.rect_filled(at.expand2(vec2(6.0, 2.0) * z), 0.0, theme.bg_sunken());
        keys.galley(at.min, words, ink);
    }
    let foot = whole.with_clip_rect(lay.foot.intersect(clip));
    let room = lay.velocities();
    // What is chosen over the rest of its chord.
    let is_over = |n: &&Note| look.chosen.contains(&n.id) || hot == Some(n.id);
    let (over, under): (Vec<_>, Vec<_>) = lay.notes(notes).partition(is_over);
    for note in under.into_iter().chain(over) {
        let top = lay.stem(note);
        let ink = if look.chosen.contains(&note.id) {
            theme.text_primary()
        } else {
            ink(note)
        };
        roll::stem(&foot, top.x, (top.y..=room.max.y).into(), ink, z);
    }
    if let Some(at) = head {
        let line = Stroke::new(z, theme.text_primary());
        keys.vline(lay.x(at), lay.keys.y_range(), line);
        foot.vline(lay.x(at), lay.foot.y_range(), line);
    }
    if let Some(drag) = look
        .drag
        .as_ref()
        .filter(|d| d.moved && d.held == Held::Box)
        && let Some(at) = r.ui.input(|i| i.pointer.latest_pos())
    {
        let ink = theme.primary();
        let line = Stroke::new(z, ink);
        let fill = ink.gamma_multiply(0.12);
        keys.rect(band(lay, drag, at), 0.0, fill, line, StrokeKind::Inside);
    }
    let edge = Stroke::new(z, theme.border_normal());
    whole.hline(lay.foot.x_range(), lay.foot.min.y, edge);
    let frame = lay.keys.union(lay.foot);
    whole.rect_stroke(
        frame,
        0.0,
        Stroke::new(z, theme.edge()),
        StrokeKind::Outside,
    );
}

/// The keys at the left, and what is heard while one is down: the one under the pointer, or that of
/// the note in the hand while nothing plays.
fn keyboard(
    r: &mut RegionUi<'_>,
    lay: &Lay,
    notes: &Notes,
    look: &Look,
    sounds: &BTreeSet<u8>,
) -> Option<RegionEvent> {
    let rect = place(r, 0.0, NOTES_TOP, KEYBOARD, KEYS * KEY);
    let name = r.name("keys");
    let id = r.ui.id().with(("piano roll keys", &name));
    let response = r.ui.interact(rect, id, Sense::click_and_drag());
    crate::ui::accessible(&response, WidgetType::Other, &name);
    let at = r.ui.input(|i| i.pointer.latest_pos());
    let pressed = at.filter(|_| response.is_pointer_button_down_on());
    let down = pressed.map(|at| lay.key(at.y)).or_else(|| {
        let drag = look.drag.as_ref().filter(|_| r.live.playhead.is_none())?;
        match drag.held {
            Held::New(key) => Some(key),
            Held::Note { id, copy, .. } => {
                let copied = look.chosen.first().filter(|_| copy);
                notes.get(*copied.unwrap_or(&id)).map(|note| note.key)
            }
            _ => None,
        }
    });
    let over = at.filter(|at| lay.keys.contains(*at) && r.ui.rect_contains_pointer(lay.keys));
    let over = over.map(|at| lay.key(at.y));
    let lit = |key: u8| {
        if down == Some(key) || sounds.contains(&key) {
            Lit::Sounds
        } else if over == Some(key) {
            Lit::Over
        } else {
            Lit::No
        }
    };
    let painter =
        r.ui.painter()
            .with_clip_rect(rect.intersect(r.ui.clip_rect()));
    let line = |key| lay.line(rect, key);
    roll::keyboard(&painter, rect, lay.seen(), line, lit, r.theme, lay.z);
    let foot = place(r, 0.0, FOOT, KEYBOARD - 4.0, FOOT_HIGH);
    let muted = r.theme.text_muted();
    r.caption(foot.right_center(), Align2::RIGHT_CENTER, "Velocity", muted);
    down.map(|key| {
        r.ui.ctx().request_repaint();
        RegionEvent::Touch(Touch::Key(key))
    })
}

/// All of its length small, with what is in sight of it, which a hand takes along, and how fast it
/// plays.
fn strip(r: &mut RegionUi<'_>, lay: &Lay, notes: &Notes, look: &mut Look) {
    let tempo = node::tempo(r.node, |key| r.source(key).is_some());
    let words = tempo.map_or_else(|| "by cable".to_owned(), |to| format!("{to:.0} BPM"));
    let left = place(r, 0.0, STRIP, KEYBOARD - 4.0, STRIP_HIGH);
    let muted = r.theme.text_muted();
    r.caption(left.right_center(), Align2::RIGHT_CENTER, &words, muted);

    let rect = place(r, KEYBOARD, STRIP, WIDE - KEYBOARD, STRIP_HIGH);
    let name = r.name("along");
    let id = r.ui.id().with(("piano roll along", &name));
    let response = r.ui.interact(rect, id, Sense::click_and_drag());
    crate::ui::accessible(&response, WidgetType::Slider, &name);
    let beat = rect.width() / lay.long as f32;
    let seen = lay.long.min(SEEN);
    if lay.long > SEEN {
        crate::ui::cursor(&response, CursorIcon::ResizeHorizontal);
        if let Some(at) = response.interact_pointer_pos() {
            look.left = f64::from((at.x - rect.min.x) / beat) - seen * 0.5;
            look.settle(lay.long);
        }
    }
    let painter =
        r.ui.painter()
            .with_clip_rect(rect.intersect(r.ui.clip_rect()));
    painter.rect_filled(rect, 0.0, r.theme.bg_sunken());
    let x = |at: f64| rect.min.x + at as f32 * beat;
    let shown = Rect::from_x_y_ranges(x(look.left)..=x(look.left + seen), rect.y_range());
    painter.rect_filled(shown, 0.0, r.theme.bg_hover());
    let ink = |note: &Note| roll::ink(r.theme, note, false, false);
    let room = rect.shrink2(vec2(0.0, 1.5 * lay.z));
    let keys = || notes.notes().iter().map(|note| f32::from(note.key));
    let low = keys().fold(f32::MAX, f32::min);
    let many = (keys().fold(f32::MIN, f32::max) - low + 1.0).max(8.0);
    for note in lay.notes(notes) {
        let y = room.max.y - (f32::from(note.key) - low + 0.5) / many * room.height();
        let line = Stroke::new(1.25 * lay.z, ink(note));
        painter.hline(x(note.at)..=x(note.end().min(lay.long)), y, line);
    }
    if let Some(at) = r.live.playhead {
        let line = Stroke::new(lay.z, r.theme.text_primary());
        painter.vline(x(f64::from(at)), rect.y_range(), line);
    }
}
