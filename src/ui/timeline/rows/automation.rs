// SPDX-License-Identifier: AGPL-3.0-or-later

//! The automation rows, between the pictures and the sounds: each one number as a line over the
//! whole of the timeline, with its keys on it.
//!
//! **A row is a node on the timeline's workspace** and what it moves is at the end of its cable,
//! so in its head is the tag that every cable has whose other end is elsewhere.

use super::acts::Acts;
use super::clips::{LINE, along, cut_off, diamond};
use super::hand::{Grab, Hand};
use super::lay::Lay;
use super::menus;
use super::ruler::take;
use crate::graph::PortType::UniformNumber;
use crate::graph::{Graph, NodeId, PortRef};
use crate::nodes::automationrow::VALUE;
use crate::timeline::Frames;
use crate::timeline::automation::Automation;
use crate::ui::number::NumberSpec;
use crate::ui::theme::{self, Theme};
use crate::ui::timeline::View;
use eframe::egui::{
    Align2, CursorIcon, Mesh, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, WidgetInfo,
    WidgetType, pos2, vec2,
};

/// How near a key is taken hold of.
const NEAR: f32 = 6.0;

/// The room for the number in a head, whose name keeps clear of it.
const VALUE_ROOM: f32 = 48.0;

/// The room for how many more patches a row goes into, beside the first one's tag.
const MORE_ROOM: f32 = 26.0;

/// What a hand has hold of on a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Held {
    /// The key on this frame.
    Key(Frames),
    /// The line, which goes up and down at the playhead.
    Line,
}

/// One row on screen.
#[derive(Clone, Copy)]
pub(super) struct Shown<'g> {
    pub id: NodeId,
    pub row: &'g Automation,
    rect: Rect,
}

/// Every row on screen, down it.
pub(super) fn rows<'g>(lay: &Lay, graph: &'g Graph) -> impl Iterator<Item = Shown<'g>> {
    lay.automation().filter_map(|(id, rect)| {
        let row = graph.get(id)?.automation()?;
        Some(Shown { id, row, rect })
    })
}

impl Shown<'_> {
    fn spec(&self) -> NumberSpec {
        NumberSpec {
            log: self.row.log,
            ..crate::ui::panel::spec(0.0, 0.0, self.row.range, false)
        }
    }

    /// The room for the line, clear of the edges by a key's half.
    fn room(&self) -> Rect {
        self.rect.shrink2(vec2(0.0, 6.0))
    }

    /// How high up the screen a value is.
    fn up(&self, value: f32) -> f32 {
        let room = self.room();
        room.max.y - self.spec().fraction_of(value) * room.height()
    }

    /// `value` with the line `by` points higher.
    pub fn raised(&self, value: f32, by: f32) -> f32 {
        let spec = self.spec();
        spec.at_fraction(spec.fraction_of(value) + by / self.room().height())
    }

    pub fn said(&self, value: f32) -> String {
        self.spec().shown(value)
    }

    fn key(&self, lay: &Lay, at: Frames, value: f32) -> Pos2 {
        pos2(lay.x(at as f64), self.up(value))
    }

    /// What is under `at`, on this row.
    fn held(&self, lay: &Lay, at: Pos2) -> Option<Held> {
        let keys = self.row.keys.keys().iter();
        let off = |at: Pos2, to: Pos2| (at - to).abs().max_elem();
        let keys = keys.map(|k| (k.at, off(at, self.key(lay, k.at, k.value))));
        let nearest = keys.min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((key, _)) = nearest.filter(|(_, off)| *off <= NEAR) {
            return Some(Held::Key(key));
        }
        let line = self.up(self.row.at(lay.frame(at.x)));
        ((at.y - line).abs() <= LINE).then_some(Held::Line)
    }
}

/// The row at this place in the lanes.
fn row_at<'g>(lay: &Lay, graph: &'g Graph, at: Pos2) -> Option<Shown<'g>> {
    rows(lay, graph).find(|row| row.rect.y_range().contains(at.y))
}

/// Draw every row, with what the pointer is over or has hold of on one brighter.
pub(super) fn draw(ui: &Ui, lay: &Lay, view: &View<'_>, lanes: &Response, hand: Option<&Hand>) {
    let theme = view.theme;
    let painter = ui.painter().with_clip_rect(lay.lanes);
    let ink = theme.port(UniformNumber);
    let hot = match hand.map(|hand| &hand.grab) {
        Some(Grab::Number { id, held, .. }) => Some((*id, *held)),
        Some(_) => None,
        None => lanes.hover_pos().and_then(|at| {
            let row = row_at(lay, view.graph, at)?;
            Some((row.id, row.held(lay, at)?))
        }),
    };
    for row in rows(lay, view.graph) {
        let hot = hot.filter(|(id, _)| *id == row.id).map(|(_, held)| held);
        let foot = row.rect.max.y - 1.0;
        painter.rect_filled(row.rect, 0.0, theme.bg_sunken());
        painter.hline(
            row.rect.x_range(),
            foot + 0.5,
            Stroke::new(1.0, theme.edge()),
        );
        let keys = row.row.keys.keys();
        let places = keys.iter().map(|key| lay.x(key.at as f64));
        let at = |x: f32| row.up(row.row.at(lay.frame(x)));
        let line = along(lay.lanes.x_range(), places, at);
        let mut under = Mesh::default();
        for (i, at) in line.iter().enumerate() {
            let i = 2 * i as u32;
            under.colored_vertex(*at, ink.gamma_multiply(0.2));
            under.colored_vertex(pos2(at.x, foot), ink.gamma_multiply(0.2));
            if i > 0 {
                under.add_triangle(i - 2, i - 1, i);
                under.add_triangle(i - 1, i, i + 1);
            }
        }
        painter.add(under);
        let wide = if hot == Some(Held::Line) { 2.5 } else { 1.5 };
        painter.add(Shape::line(line, Stroke::new(wide, ink)));
        for key in keys.iter().filter(|key| lay.shows(key.at as f64)) {
            let on = hot == Some(Held::Key(key.at));
            diamond(&painter, row.key(lay, key.at, key.value), on, theme);
        }
    }
}

/// Every row's name, what it is at the playhead, and the patches it goes into.
pub(super) fn heads(ui: &mut Ui, lay: &Lay, acts: &mut Acts<'_, '_>) {
    let (view, theme): (_, &Theme) = (acts.view, acts.view.theme);
    let place = acts.desk.rows.place(view);
    for row in rows(lay, view.graph) {
        let rect = Rect::from_x_y_ranges(lay.heads.x_range(), row.rect.y_range());
        let value = row.said(row.row.at(place));
        let response = ui.interact(rect, ui.id().with(("automation", row.id)), Sense::click());
        response.widget_info(|| {
            let name = format!("Row {} {}, {value}", row.row.name, row.id);
            WidgetInfo::labeled(WidgetType::Button, acts.open(), name)
        });
        let ground = if response.hovered() {
            theme.bg_tertiary()
        } else {
            theme.body()
        };
        let painter = ui.painter();
        painter.rect_filled(rect.with_max_y(rect.max.y - 1.0), 0.0, ground);
        let words = rect.shrink2(vec2(10.0, 0.0));
        let font = theme::ui_font(theme::FONT_BASE - 0.5);
        let (ink, y) = (theme.text_secondary(), rect.min.y + 18.0);
        let wide = words.width() - VALUE_ROOM;
        let name = cut_off(painter, row.row.name.clone(), font.clone(), ink, wide);
        let at = pos2(words.min.x, y - name.size().y * 0.5);
        painter.galley(at, name, ink);
        let (right, ink) = (pos2(words.max.x, y), theme.tag_text(UniformNumber));
        painter.text(right, Align2::RIGHT_CENTER, value, font, ink);
        goes_into(ui, words, y + 21.0, row.id, acts);
        menus::automation_row(&response, row.id, acts);
    }
}

/// The tag of the first node a row goes into, and how many more there are, which says them all.
fn goes_into(ui: &mut Ui, room: Rect, y: f32, row: NodeId, acts: &mut Acts<'_, '_>) {
    let (graph, frame) = (acts.view.graph, acts.view.frame);
    let mut into: Vec<PortRef> = Vec::new();
    let value = PortRef::new(row, VALUE);
    for to in graph.targets_of(value) {
        if into.iter().all(|seen| seen.node != to.node) {
            into.push(to);
        }
    }
    let Some((first, rest)) = into.split_first() else {
        return;
    };
    let left = room.width() - if rest.is_empty() { 0.0 } else { MORE_ROOM };
    let (at, end) = (pos2(room.min.x, y), ([value, *first], UniformNumber, false));
    let fx = &mut acts.out.effects;
    let drawn = crate::ui::far_end(ui, at, frame, end, (1.0, Some(left)), fx);
    if let Some(first) = drawn.filter(|_| !rest.is_empty()) {
        let more = Rect::from_x_y_ranges(first.max.x..=room.max.x, first.y_range());
        let ink = acts.view.theme.tag_text(UniformNumber);
        let font = theme::ui_font(theme::FONT_TINY);
        let (at, said) = (
            more.left_center() + vec2(5.0, 0.0),
            format!("+{}", rest.len()),
        );
        ui.painter().text(at, Align2::LEFT_CENTER, &said, font, ink);
        let rest = rest
            .iter()
            .filter_map(|to| crate::ui::far_name(frame, to.node));
        let rest = rest.collect::<Vec<_>>().join("\n");
        let response = ui.interact(more, ui.id().with(("more", row)), Sense::hover());
        let name = format!("{said}: {rest}");
        crate::ui::accessible(&response, WidgetType::Label, &name);
        response.on_hover_text(rest);
    }
}

/// A press on a row: what it takes hold of. False where there is no row.
pub(super) fn press(ui: &Ui, lay: &Lay, acts: &mut Acts<'_, '_>, at: Pos2, pressed: bool) -> bool {
    let Some(row) = row_at(lay, acts.view.graph, at) else {
        return false;
    };
    let held = row.held(lay, at).filter(|_| acts.open());
    if let Some(held) = held {
        ui.ctx().set_cursor_icon(cursor(held));
        if pressed {
            let from = match held {
                Held::Key(at) => at,
                Held::Line => acts.head(),
            };
            let (id, began) = (row.id, row.row.clone());
            let grab = Grab::Number {
                id,
                began,
                from,
                held,
            };
            take(acts, lay, grab, at);
        }
    }
    true
}

pub(super) fn cursor(held: Held) -> CursorIcon {
    match held {
        Held::Key(_) => CursorIcon::PointingHand,
        Held::Line => CursorIcon::ResizeVertical,
    }
}

/// What a click on a row does that a press does not: its menu, and a key put where it is clicked
/// twice, on the line where that is near. False where there is no row.
pub(super) fn clicks(lanes: &Response, lay: &Lay, acts: &mut Acts<'_, '_>, at: Pos2) -> bool {
    let Some(row) = row_at(lay, acts.view.graph, at) else {
        return false;
    };
    let held = row.held(lay, at);
    if lanes.secondary_clicked() {
        let key = match held {
            Some(Held::Key(key)) => Some(key),
            _ => None,
        };
        acts.desk.rows.menu = Some(menus::Target::Automation(row.id, key));
    }
    if crate::ui::clicked_twice(lanes) && !matches!(held, Some(Held::Key(_))) {
        let (frame, mut now) = (lay.nearest(at.x), row.row.clone());
        let line = now.at(frame as f64);
        let value = match held {
            Some(_) => line,
            None => row.raised(line, row.up(line) - at.y),
        };
        now.keys.put(frame, value);
        acts.automate(row.id, now);
    }
    true
}
