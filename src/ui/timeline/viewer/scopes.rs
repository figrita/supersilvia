// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the levels of the picture are, on a plate in the empty strip beside it, or over its foot
//! where the strip is too narrow. The picture is where it is without them.
//!
//! The plate, the names and the lines are drawn here. What is counted is drawn over the lines by
//! [`crate::render::scopes`], in the slot [`Levels`] holds for it.

use super::MARGIN;
use crate::render::scopes::{self, Scope};
use crate::ui::icon::{self, Icon};
use crate::ui::theme::{self, Theme};
use crate::ui::timeline::Levels;
use eframe::egui::{
    Align2, Color32, Painter, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
    WidgetType, pos2, vec2,
};
use std::f32::consts::TAU;

/// How the scopes are looked at.
#[derive(Debug, Clone, Default)]
pub(super) struct Scopes {
    pub(super) on: bool,
    /// The one that has the plate to itself.
    alone: Option<Scope>,
}

const ALL: [Scope; 4] = [
    Scope::Waveform,
    Scope::Parade,
    Scope::Vectorscope,
    Scope::Histogram,
];

/// How large the button is.
const SIDE: f32 = 16.0;

/// The space round each scope, and the height of the line its name is on.
const GAP: f32 = 8.0;
const NAME: f32 = 14.0;

/// The narrowest strip the plate is put in.
const LEAST: f32 = 170.0;

/// Where skin of every shade lies on the vectorscope, in turns from its right against the clock.
const SKIN: f32 = 123.0 / 360.0;

/// The name of one, and what it is read by.
fn says(scope: Scope) -> (&'static str, &'static str) {
    match scope {
        Scope::Waveform => (
            "Waveform",
            "How light the picture is from its left to its right: black at the foot, white at the top.",
        ),
        Scope::Parade => (
            "Parade",
            "The same of its red, its green and its blue. The three are level where a gray has no tint.",
        ),
        Scope::Vectorscope => (
            "Vectorscope",
            "Which colors there are: gray in the middle, and the farther out the stronger. Skin lies along the line.",
        ),
        Scope::Histogram => (
            "Histogram",
            "How much there is of each level: black at the left, white at the right.",
        ),
    }
}

/// The button that shows them, with its right end at `right` and its middle at `y`.
pub(super) fn switch(ui: &Ui, on: &mut bool, (right, y): (f32, f32), theme: &Theme) {
    let rect = Rect::from_center_size(pos2(right - SIDE * 0.5, y), Vec2::splat(SIDE));
    let response = ui.interact(rect, ui.id().with("scopes"), Sense::click());
    crate::ui::pointing(&response);
    if response.clicked() {
        *on = !*on;
    }
    response.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, *on, "Scopes"));
    let ink = match (*on, response.hovered()) {
        (true, _) => theme.accent(),
        (false, true) => theme.text_primary(),
        (false, false) => theme.text_muted(),
    };
    icon::paint(ui.painter(), rect, Icon::Scopes, ink);
    let does = if *on { "Hide" } else { "Show" };
    response.on_hover_text(format!("{does} what the picture's levels are"));
}

/// Draw the plate for a picture at `on`, which could have had all of `room`.
pub(super) fn show(ui: &Ui, scopes: &mut Scopes, on: Rect, room: Rect) -> Levels {
    let (plate, over) = place(on, room, scopes.alone);
    let id = ui.id().with("scopes plate");
    // What is under it is out of reach of the hand.
    let ground = ui.interact(plate, id, Sense::click_and_drag());
    crate::ui::accessible(&ground, WidgetType::Other, "levels of the picture");
    let painter = ui.painter();
    // A picture's own black, seen through where there is a picture under it.
    let fill = Color32::from_black_alpha(if over { 205 } else { 255 });
    painter.rect_filled(plate, 3.0, fill);

    let mut places = Vec::new();
    let was = scopes.alone;
    for (scope, cell) in cells(plate.shrink(GAP), over, was) {
        let (name, reads) = says(scope);
        let response = ui.interact(cell, id.with(name), Sense::click());
        crate::ui::pointing(&response);
        let alone = was == Some(scope);
        response.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, alone, name));
        if response.clicked() {
            scopes.alone = (!alone).then_some(scope);
        }
        let light = if response.hovered() { 230 } else { 150 };
        painter.text(
            cell.min,
            Align2::LEFT_TOP,
            name,
            theme::ui_font(theme::FONT_TINY),
            Color32::from_white_alpha(light),
        );
        let mut at = cell.with_min_y(cell.min.y + NAME);
        if scope == Scope::Vectorscope {
            let round = at.width().min(at.height());
            at = Rect::from_center_size(at.center(), Vec2::splat(round));
        }
        lines(painter, scope, at);
        places.push((scope, at));
        let click = if alone { "all four" } else { "it alone" };
        response.on_hover_text(format!("{reads}\nClick to see {click}."));
    }
    let slot = painter.add(Shape::Noop);
    Levels {
        rect: plate,
        slot,
        places,
    }
}

/// Where the plate is, and whether it is over the picture.
fn place(on: Rect, room: Rect, alone: Option<Scope>) -> (Rect, bool) {
    let beside = room.with_min_x(on.max.x + MARGIN);
    if beside.width() >= LEAST {
        let wide = beside.width().min(room.height() * 1.25);
        let high = match alone {
            // No taller than it is wide.
            Some(_) => room.height().min(wide + NAME),
            None => room.height(),
        };
        return (Rect::from_min_size(beside.min, vec2(wide, high)), false);
    }
    let foot = |wide: f32, high: f32| {
        let end = pos2(on.max.x, room.max.y);
        Rect::from_min_max(end - vec2(wide, high.min(room.height())), end)
    };
    let plate = if let Some(scope) = alone {
        let high = (room.height() * 0.45).clamp(110.0, 260.0);
        let shape = if scope == Scope::Vectorscope {
            1.0
        } else {
            1.6
        };
        foot(((high - NAME) * shape).min(on.width()), high)
    } else {
        foot(on.width(), (room.height() * 0.3).clamp(90.0, 170.0))
    };
    (plate, true)
}

/// Where each scope that is shown is in `inside`, its name with it: side by side `over` a picture,
/// and beside one, under each other or two by two.
fn cells(inside: Rect, over: bool, alone: Option<Scope>) -> Vec<(Scope, Rect)> {
    if let Some(scope) = alone {
        return vec![(scope, inside)];
    }
    let size = inside.size();
    if !over && size.x > size.y * 0.65 {
        let one = (size - Vec2::splat(GAP * 1.5)) * 0.5;
        let cell = |(i, scope): (usize, Scope)| {
            let from = vec2((i % 2) as f32, (i / 2) as f32) * (one + Vec2::splat(GAP * 1.5));
            (scope, Rect::from_min_size(inside.min + from, one))
        };
        return ALL.into_iter().enumerate().map(cell).collect();
    }
    // The round one has the room it needs, and the others share the rest.
    let round = |scope| scope == Scope::Vectorscope;
    let mut at = inside.min;
    let cell = |scope: Scope| {
        let gap = if over { GAP * 1.5 } else { GAP };
        let one = if over {
            let own = (size.y - NAME).min(size.x * 0.25);
            let rest = (size.x - gap * 3.0 - own) / 3.0;
            vec2(if round(scope) { own } else { rest }, size.y)
        } else {
            let all = size.y - gap * 3.0;
            let own = (size.x + NAME).min(all * 0.4);
            vec2(size.x, if round(scope) { own } else { (all - own) / 3.0 })
        };
        let cell = Rect::from_min_size(at, one);
        if over {
            at.x += one.x + gap;
        } else {
            at.y += one.y + gap;
        }
        (scope, cell)
    };
    ALL.into_iter().map(cell).collect()
}

/// The lines one is read by.
fn lines(painter: &Painter, scope: Scope, at: Rect) {
    let faint = Stroke::new(1.0, Color32::from_white_alpha(28));
    let firm = Stroke::new(1.0, Color32::from_white_alpha(64));
    let quarters = [0.0, 0.25, 0.5, 0.75, 1.0];
    let ends = |part: f32| if part.fract() == 0.0 { firm } else { faint };
    match scope {
        Scope::Waveform | Scope::Parade => {
            for part in quarters {
                painter.hline(at.x_range(), at.max.y - at.height() * part, ends(part));
            }
        }
        Scope::Histogram => {
            for part in quarters {
                painter.vline(at.min.x + at.width() * part, at.y_range(), ends(part));
            }
            painter.hline(at.x_range(), at.max.y, faint);
        }
        Scope::Vectorscope => {
            let half = at.width() * 0.5;
            let seen = |[x, y]: [f32; 2]| at.center() + vec2(x, -y) * half;
            painter.circle_stroke(at.center(), half, firm);
            painter.hline(at.x_range(), at.center().y, faint);
            painter.vline(at.center().x, at.y_range(), faint);
            let (sin, cos) = (SKIN * TAU).sin_cos();
            let skin = Stroke::new(1.0, Color32::from_rgb(171, 126, 96));
            painter.line_segment([at.center(), seen([cos, sin])], skin);
            // Where the colors of a test picture's bars are, three quarters as strong as can be.
            for color in 1..7 {
                let color = [1, 2, 4].map(|bit| color & bit != 0);
                let there = seen(scopes::place(color.map(|on| if on { 0.75 } else { 0.0 })));
                let [r, g, b] = color.map(|on| if on { 235 } else { 90 });
                let ink = Stroke::new(1.0, Color32::from_rgb(r, g, b));
                let bar = Rect::from_center_size(there, Vec2::splat((half * 0.12).max(4.0)));
                painter.rect_stroke(bar, 0.0, ink, StrokeKind::Middle);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture of this shape in a room of this size, as the viewer lays it.
    fn laid(room: Vec2, aspect: f32) -> (Rect, Rect) {
        let room = Rect::from_min_size(pos2(12.0, 12.0), room);
        (super::super::letterbox(room, aspect), room)
    }

    #[test]
    fn the_plate_is_beside_the_picture_where_there_is_room_and_over_its_foot_where_not() {
        let (on, room) = laid(vec2(1540.0, 538.0), 16.0 / 9.0);
        let (plate, over) = place(on, room, None);
        assert!(!over && !plate.intersects(on) && room.contains_rect(plate));
        let (on, room) = laid(vec2(1025.0, 370.0), 16.0 / 9.0);
        assert!(!place(on, room, None).1);
        let (on, room) = laid(vec2(980.0, 370.0), 9.0 / 16.0);
        let (plate, over) = place(on, room, None);
        assert!(!over && !plate.intersects(on) && room.contains_rect(plate));
        let (on, room) = laid(vec2(860.0, 370.0), 16.0 / 9.0);
        for alone in [None, Some(Scope::Vectorscope), Some(Scope::Histogram)] {
            let (plate, over) = place(on, room, alone);
            assert!(over && room.contains_rect(plate), "{alone:?} {plate}");
            assert!(plate.height() < room.height() * 0.5, "{alone:?} {plate}");
        }
        // One that is as wide as the room leaves its free room at the foot, which goes first.
        let (on, room) = laid(vec2(860.0, 500.0), 2.4);
        let (plate, _) = place(on, room, None);
        assert!(plate.max.y > on.max.y && plate.max.y == room.max.y);
    }

    #[test]
    fn the_scopes_are_apart_and_inside_the_plate() {
        for size in [vec2(170.0, 540.0), vec2(290.0, 540.0), vec2(400.0, 370.0)] {
            let inside = Rect::from_min_size(pos2(3.0, 5.0), size);
            for (over, alone) in [(false, None), (true, None), (false, Some(Scope::Parade))] {
                let cells = cells(inside, over, alone);
                assert_eq!(cells.len(), if alone.is_some() { 1 } else { 4 });
                for (i, (scope, cell)) in cells.iter().enumerate() {
                    assert!(inside.expand(0.01).contains_rect(*cell), "{scope:?} {cell}");
                    let apart = |(_, other): &(Scope, Rect)| !other.intersects(*cell);
                    assert!(cells[..i].iter().all(apart), "{scope:?} {cell}");
                }
            }
        }
    }
}
