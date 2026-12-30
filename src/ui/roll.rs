// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the two piano rolls share: the rows of notes on a timeline and the Piano Roll node. What a
//! drag does to notes, what a press chooses and how it is all inked are here; where a note is on
//! screen is each one's own.

use super::theme::{self, Theme};
use crate::graph::PortType;
use crate::timeline::End;
use crate::timeline::notes::{self, LEAST, Note, NoteId, Notes, VELOCITY, is_black};
use eframe::egui::{Align2, Color32, Painter, Rangef, Rect, Stroke, StrokeKind, vec2};
use std::collections::BTreeSet;
use std::ops::RangeInclusive;

/// What a click with no drag does to the selection, where the press has not done it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Click {
    Nothing,
    /// Leaves only this one selected.
    Only,
    /// Takes this one out.
    Drop,
}

/// Choose this one as a press on it does, and say what is left for a click. One that is chosen
/// already stays, and so do the rest, since the press may be a drag of them all.
pub(crate) fn choose(chosen: &mut BTreeSet<NoteId>, id: NoteId, more: bool) -> Click {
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

/// What a click on this one with no drag leaves chosen.
pub(crate) fn clicked(chosen: &mut BTreeSet<NoteId>, id: NoteId, click: Click) {
    match click {
        Click::Nothing => {}
        Click::Only => *chosen = BTreeSet::from([id]),
        Click::Drop => {
            chosen.remove(&id);
        }
    }
}

/// What moments that are held are put right to.
pub(crate) struct Catch {
    /// A step of the grid, where that is on.
    pub every: Option<f64>,
    /// The moments there are to catch on where it is not, and how near is near enough.
    pub on: Vec<f64>,
    pub reach: f64,
}

impl Catch {
    /// `at`, put right to what is nearest.
    pub fn near(&self, at: f64) -> f64 {
        let at = at.max(0.0);
        if let Some(every) = self.every {
            return (at / every).round() * every;
        }
        let off = |on: &f64| (on - at).abs();
        let nearest = self.on.iter().copied();
        let nearest = nearest.min_by(|a, b| off(a).total_cmp(&off(b)));
        nearest.filter(|on| off(on) <= self.reach).unwrap_or(at)
    }

    /// Where one begins that a hand puts down at `at`: on the grid, the step that is on.
    fn begins(&self, at: f64) -> f64 {
        match self.every {
            // The start of a step a rounding error short of it is its own.
            Some(every) => (at / every + 1e-6).floor() * every,
            None => self.near(at),
        }
    }

    /// Where one begins and how long it is that a hand puts down by a drag from `from` to `to`, or by a
    /// click, which makes one as long as `clicked` where there is no grid.
    pub fn new_from(&self, from: f64, to: f64, clicked: f64) -> (f64, f64) {
        let (a, b) = (from.min(to), from.max(to));
        let at = self.begins(a);
        let long = match self.every {
            Some(every) => ((b - at) / every - 1e-6).ceil().max(1.0) * every,
            None if b - a <= self.reach * 0.5 => clicked,
            None => self.near(b) - at,
        };
        (at, long)
    }
}

/// The notes with a new one, and which that is.
pub(crate) fn drawn(began: &Notes, (at, long): (f64, f64), key: u8) -> (Notes, BTreeSet<NoteId>) {
    let mut row = began.clone();
    let chosen = row.put(vec![Note {
        id: NoteId::default(),
        at,
        long,
        key,
        velocity: VELOCITY,
    }]);
    (row, chosen)
}

/// Which a drag of this one takes with it: all that were chosen as it began, since copies are what is
/// chosen from then on.
pub(crate) fn together(
    began: &Notes,
    note: &Note,
    was: &BTreeSet<NoteId>,
    now: &BTreeSet<NoteId>,
) -> BTreeSet<NoteId> {
    if was.contains(&note.id) {
        return was.clone();
    }
    let mut ids = &began.all() & now;
    ids.insert(note.id);
    ids
}

/// The notes with those that were chosen as a drag began, or copies of them, taken `along` and so
/// many `keys` up with this one: which are chosen from then on, and this one where it is now.
pub(crate) fn taken(
    began: &Notes,
    note: &Note,
    was: &BTreeSet<NoteId>,
    now: &BTreeSet<NoteId>,
    (along, keys): (f64, i32),
    copy: bool,
) -> (Notes, BTreeSet<NoteId>, Note) {
    let ids = together(began, note, was, now);
    let (row, chosen) = began.moved(&ids, (along, keys), copy);
    let lead = began.chosen(&ids).position(|n| n.id == note.id);
    let there = lead.and_then(|i| chosen.iter().nth(i)).copied();
    let there = if copy { there } else { Some(note.id) };
    let there = there.and_then(|id| row.get(id)).copied().unwrap_or(*note);
    (row, chosen, there)
}

/// The notes with this end of the chosen ones so far on.
pub(crate) fn stretched(
    began: &Notes,
    ids: &BTreeSet<NoteId>,
    end: End,
    by: f64,
    catch: &Catch,
) -> Notes {
    // A step is the least there is on the grid, but for what was shorter.
    let least = catch.every.unwrap_or(LEAST);
    began.changed(ids, |note| {
        let least = least.min(note.long);
        match end {
            End::Finish => note.long = (note.long + by).max(least),
            End::Start => {
                let to = (note.at + by).min(note.end() - least).max(0.0);
                note.long = note.end() - to;
                note.at = to;
            }
        }
    })
}

/// The notes with the chosen ones played this much harder.
pub(crate) fn harder(began: &Notes, ids: &BTreeSet<NoteId>, by: f32) -> Notes {
    began.changed(ids, |note| {
        note.velocity = (note.velocity + by).clamp(0.0, 1.0);
    })
}

/// What a note that sounds is drawn in, and its key.
pub(crate) fn bright(theme: &Theme) -> Color32 {
    theme
        .port(PortType::Notes)
        .lerp_to_gamma(Color32::WHITE, 0.4)
}

/// The color of a note: stronger where it is played harder, and lighter than any while it sounds.
pub(crate) fn ink(theme: &Theme, note: &Note, is_hot: bool, sounds: bool) -> Color32 {
    if sounds {
        return bright(theme);
    }
    let strong = if is_hot { 0.2 } else { 0.0 };
    let strong = (0.35 + 0.65 * note.velocity + strong).min(1.0);
    theme.port(PortType::Notes).gamma_multiply(strong)
}

/// A note among the keys, `z` times as large as on a timeline.
pub(crate) fn block(
    painter: &Painter,
    rect: Rect,
    ink: Color32,
    is_chosen: bool,
    theme: &Theme,
    z: f32,
) {
    painter.rect_filled(rect, 2.0 * z, ink);
    let line = if is_chosen {
        // As a clip that is selected has it.
        Stroke::new(2.0 * z, theme.text_primary())
    } else {
        Stroke::new(z, theme.port(PortType::Notes))
    };
    painter.rect_stroke(rect, 2.0 * z, line, StrokeKind::Inside);
}

/// How hard a note is, from the top of its stem to its foot.
pub(crate) fn stem(painter: &Painter, x: f32, y: Rangef, ink: Color32, z: f32) {
    painter.vline(x, y, Stroke::new(2.0 * z, ink));
    painter.circle_filled(eframe::egui::pos2(x, y.min), 3.5 * z, ink);
}

/// The ground of these keys, each in its `line`: the black ones darker.
pub(crate) fn ground(
    painter: &Painter,
    keys: RangeInclusive<u8>,
    line: impl Fn(u8) -> Rect,
    theme: &Theme,
    z: f32,
) {
    for key in keys {
        let line = line(key);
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
            painter.hline(line.x_range(), line.max.y - 0.5 * z, Stroke::new(z, ink));
        }
    }
}

/// How a key of the keyboard looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lit {
    No,
    /// The pointer is on its line.
    Over,
    Sounds,
}

/// These keys as a keyboard down `rect`, each in its `line`, with every C named.
pub(crate) fn keyboard(
    painter: &Painter,
    rect: Rect,
    keys: RangeInclusive<u8>,
    line: impl Fn(u8) -> Rect,
    lit: impl Fn(u8) -> Lit,
    theme: &Theme,
    z: f32,
) {
    let (white, black) = (theme.text_secondary(), theme.canvas());
    painter.rect_filled(rect, 0.0, white);
    let font = theme::ui_font(theme::FONT_TINY * z);
    for key in keys {
        let line = line(key);
        let lit = match lit(key) {
            Lit::Sounds => Some(bright(theme)),
            Lit::Over => Some(theme.port(PortType::Notes).gamma_multiply(0.75)),
            Lit::No => None,
        };
        if is_black(key) {
            let short = line.with_max_x(line.min.x + rect.width() * 0.6);
            painter.hline(line.x_range(), line.center().y, Stroke::new(z, black));
            painter.rect_filled(short, 0.0, black);
            if let Some(lit) = lit {
                painter.rect_filled(short.shrink(z), 0.0, lit);
            }
            continue;
        }
        if let Some(lit) = lit {
            painter.rect_filled(line, 0.0, lit);
        }
        if matches!(key % 12, 0 | 5) {
            let seam = Stroke::new(z, black);
            painter.hline(line.x_range(), line.max.y - 0.5 * z, seam);
        }
        if key % 12 == 0 {
            let at = line.right_center() - vec2(3.0 * z, 0.0);
            let words = notes::called(key);
            painter.text(at, Align2::RIGHT_CENTER, words, font.clone(), black);
        }
    }
    let edge = Stroke::new(z, theme.edge());
    painter.vline(rect.min.x, rect.y_range(), edge);
}
