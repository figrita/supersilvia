// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the editor's chrome is made of: three heights, one light above them.
//!
//! The canvas is the lowest. A bar, a node, a button and a cap are **raised** off what they
//! stand on: a shade lighter at the top than at the foot, a hairline of light along the top
//! edge and a dark outline. A number, a field and a picture are **recessed** into it: a dark
//! ground, shaded under its top edge, with the light caught by the lip below.
//!
//! **All of it is flat triangles.** A shade is one mesh of a rounded rectangle's own corners
//! with a color at each, so it costs what the plain fill it stands for costs and nothing here
//! is blurred.

use crate::ui::theme::{self, Theme};
use eframe::egui::epaint::Mesh;
use eframe::egui::style::WidgetVisuals;
use eframe::egui::{
    Button, Color32, ComboBox, CornerRadius, InnerResponse, IntoAtoms, Painter, Pos2, Rect,
    Response, Shape, Stroke, StrokeKind, Ui, pos2,
};

/// How far a raised surface's top is lifted toward white, and its foot dropped toward black.
const LIFT: f32 = 0.045;
const DROP: f32 = 0.10;

/// How deep the shade under a recess's top edge, or under a bar, reaches.
const SHADE: f32 = 5.0;

/// How many pieces a corner's arc is cut into: smooth at the radii the chrome has.
const ARC: usize = 3;

/// `color` a step into the light.
fn lit(color: Color32, by: f32) -> Color32 {
    color.lerp_to_gamma(Color32::WHITE.gamma_multiply(color.a() as f32 / 255.0), by)
}

/// `color` a step into the dark, at its own opacity.
fn shaded(color: Color32, by: f32) -> Color32 {
    color.lerp_to_gamma(Color32::from_black_alpha(color.a()), by)
}

/// The top and the foot of a surface that is `color` in the middle.
fn faces(color: Color32) -> (Color32, Color32) {
    (lit(color, LIFT), shaded(color, DROP))
}

/// A rounded rectangle going from `top` to `foot`.
pub fn gradient(rect: Rect, radius: CornerRadius, top: Color32, foot: Color32) -> Shape {
    fan(rect, radius, |p| {
        let along = (p.y - rect.min.y) / rect.height();
        top.lerp_to_gamma(foot, along.clamp(0.0, 1.0))
    })
}

/// A rounded rectangle going from `left` to `right`.
pub fn across(rect: Rect, radius: CornerRadius, left: Color32, right: Color32) -> Shape {
    fan(rect, radius, |p| {
        let along = (p.x - rect.min.x) / rect.width();
        left.lerp_to_gamma(right, along.clamp(0.0, 1.0))
    })
}

/// A rounded rectangle in what `ink` says of each point of its outline: one fan over that.
fn fan(rect: Rect, radius: CornerRadius, ink: impl Fn(Pos2) -> Color32) -> Shape {
    if !rect.is_positive() {
        return Shape::Noop;
    }
    let most = rect.width().min(rect.height()) * 0.5;
    let mut mesh = Mesh::default();
    let mut corner = |radius: u8, at: Pos2, inward: [f32; 2], from: f32| {
        let r = f32::from(radius).min(most);
        let center = pos2(at.x + inward[0] * r, at.y + inward[1] * r);
        let steps = if r > 0.0 { ARC } else { 0 };
        for i in 0..=steps {
            let turn = (from + i as f32 / ARC as f32) * std::f32::consts::FRAC_PI_2;
            let p = pos2(center.x + r * turn.cos(), center.y + r * turn.sin());
            mesh.colored_vertex(p, ink(p));
        }
    };
    corner(radius.nw, rect.left_top(), [1.0, 1.0], 2.0);
    corner(radius.ne, rect.right_top(), [-1.0, 1.0], 3.0);
    corner(radius.se, rect.right_bottom(), [-1.0, -1.0], 0.0);
    corner(radius.sw, rect.left_bottom(), [1.0, -1.0], 1.0);
    for i in 1..mesh.vertices.len() as u32 - 1 {
        mesh.add_triangle(0, i, i + 1);
    }
    Shape::mesh(mesh)
}

/// The hairline of light along the inside of a raised surface's top edge, `down` below it.
fn highlight(rect: Rect, radius: CornerRadius, down: f32, fill: Color32) -> Shape {
    let y = rect.min.y + down + 0.5;
    Shape::line_segment(
        [
            pos2(rect.min.x + f32::from(radius.nw).max(down), y),
            pos2(rect.max.x - f32::from(radius.ne).max(down), y),
        ],
        Stroke::new(1.0, lit(fill, 0.10)),
    )
}

/// A raised surface's shapes: its shade, its light and its outline.
fn raised_shapes(rect: Rect, radius: CornerRadius, fill: Color32, edge: Color32) -> Vec<Shape> {
    let (top, foot) = faces(fill);
    vec![
        // Half a point in, so the outline's own soft edge is the surface's.
        gradient(rect.shrink(0.5), radius, top, foot),
        highlight(rect, radius, 1.0, fill),
        Shape::rect_stroke(rect, radius, Stroke::new(1.0, edge), StrokeKind::Inside),
    ]
}

/// A raised surface: a button, a select, a cap.
pub fn raised(
    painter: &Painter,
    rect: Rect,
    radius: impl Into<CornerRadius>,
    fill: Color32,
    edge: Color32,
) {
    painter.extend(raised_shapes(rect, radius.into(), fill, edge));
}

/// A raised surface with no outline of its own: part of something that has one.
pub fn face(painter: &Painter, rect: Rect, radius: impl Into<CornerRadius>, fill: Color32) {
    let radius = radius.into();
    let (top, foot) = faces(fill);
    painter.add(gradient(rect, radius, top, foot));
    painter.add(highlight(rect, radius, 0.0, fill));
}

/// A bar across the top of something: a face, and the dark seam it ends in.
pub fn bar(
    painter: &Painter,
    rect: Rect,
    radius: impl Into<CornerRadius>,
    fill: Color32,
    theme: &Theme,
) {
    face(painter, rect, radius, fill);
    painter.hline(
        rect.x_range(),
        rect.max.y - 0.5,
        Stroke::new(1.0, theme.edge()),
    );
}

/// The shade a recess has under its top edge, over whatever fills it.
pub fn inner_shade(painter: &Painter, rect: Rect, radius: impl Into<CornerRadius>) {
    painter.add(shade(rect, radius.into()));
}

fn shade(rect: Rect, radius: CornerRadius) -> Shape {
    let band = rect.with_max_y(rect.max.y.min(rect.min.y + SHADE));
    gradient(
        band,
        CornerRadius {
            sw: 0,
            se: 0,
            ..radius
        },
        Color32::from_black_alpha(80),
        Color32::TRANSPARENT,
    )
}

/// A recess: a text field, a tick box, a track.
pub fn recessed(
    painter: &Painter,
    rect: Rect,
    radius: impl Into<CornerRadius>,
    fill: Color32,
    edge: Color32,
) {
    painter.extend(recessed_shapes(rect, radius, fill, edge));
}

/// A recess's shapes, for one whose rect is known only after what stands in it is drawn.
pub fn recessed_shapes(
    rect: Rect,
    radius: impl Into<CornerRadius>,
    fill: Color32,
    edge: Color32,
) -> Vec<Shape> {
    let radius = radius.into();
    vec![
        Shape::rect_filled(rect, radius, fill),
        shade(rect, radius),
        Shape::rect_stroke(rect, radius, Stroke::new(1.0, edge), StrokeKind::Inside),
    ]
}

/// The lip under a recess, where the surface it is cut into catches the light again.
pub fn lip(painter: &Painter, rect: Rect, theme: &Theme) {
    let inset = f32::from(theme::RADIUS_SM);
    painter.hline(
        rect.min.x + inset..=rect.max.x - inset,
        rect.max.y + 0.5,
        Stroke::new(1.0, theme.border_subtle()),
    );
}

/// The shade the bars and panels around the canvas throw on it, so it lies under them.
pub fn canvas_shade(painter: &Painter, rect: Rect) {
    const REACH: f32 = 10.0;
    let dark = Color32::from_black_alpha(70);
    let mut mesh = Mesh::default();
    let mut side = |a: Pos2, b: Pos2, c: Pos2, d: Pos2| {
        let first = mesh.vertices.len() as u32;
        mesh.colored_vertex(a, dark);
        mesh.colored_vertex(b, dark);
        mesh.colored_vertex(c, Color32::TRANSPARENT);
        mesh.colored_vertex(d, Color32::TRANSPARENT);
        mesh.add_triangle(first, first + 1, first + 2);
        mesh.add_triangle(first, first + 2, first + 3);
    };
    let inner = Rect::from_min_max(
        pos2(rect.min.x + REACH, rect.min.y + REACH),
        pos2(rect.max.x - REACH, rect.max.y),
    );
    side(
        rect.left_top(),
        rect.right_top(),
        inner.right_top(),
        inner.left_top(),
    );
    side(
        rect.left_top(),
        rect.left_bottom(),
        inner.left_bottom(),
        inner.left_top(),
    );
    side(
        rect.right_top(),
        rect.right_bottom(),
        inner.right_bottom(),
        inner.right_top(),
    );
    painter.add(Shape::mesh(mesh));
}

/// One of egui's own buttons or selects, on a raised surface: `add` draws it with no ground,
/// and the surface goes under it once its rect and the hand on it are known. `response` finds
/// the button's own in what `add` returned.
pub fn on_raised<R>(
    ui: &mut Ui,
    add: impl FnOnce(&mut Ui) -> R,
    response: impl FnOnce(&R) -> &Response,
) -> R {
    on_tinted(ui, 0.0, add, response)
}

/// How far the ground of the one button a panel is for is from any other's to the main color.
const MAIN: f32 = 0.38;

/// That ground, where another button's is `fill`.
pub fn main(fill: Color32, theme: &Theme) -> Color32 {
    fill.lerp_to_gamma(theme.primary(), MAIN)
}

/// [`on_raised`], with the surface this much of the way to the main color.
fn on_tinted<R>(
    ui: &mut Ui,
    tint: f32,
    add: impl FnOnce(&mut Ui) -> R,
    response: impl FnOnce(&R) -> &Response,
) -> R {
    let theme = theme::of(ui.ctx());
    let slot = ui.painter().add(Shape::Noop);
    let before = ui.style().clone();
    let widgets = &mut ui.visuals_mut().widgets;
    for state in [
        &mut widgets.noninteractive,
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        state.weak_bg_fill = Color32::TRANSPARENT;
        state.bg_stroke = Stroke::NONE;
        state.expansion = 0.0;
    }
    let added = add(ui);
    ui.set_style(before);
    let response = response(&added);
    let fill = if !response.enabled() {
        theme.bg_secondary()
    } else if response.is_pointer_button_down_on() {
        theme.bg_active()
    } else if response.hovered() {
        theme.bg_hover()
    } else {
        theme.bg_interactive()
    };
    let fill = if response.enabled() {
        fill.lerp_to_gamma(theme.primary(), tint)
    } else {
        fill
    };
    let edge = if response.has_focus() {
        theme.primary_muted()
    } else {
        theme.edge()
    };
    let radius = CornerRadius::same(theme::RADIUS_SM);
    let shapes = raised_shapes(response.rect, radius, fill, edge);
    ui.painter().set(slot, Shape::Vec(shapes));
    added
}

/// egui's button on a raised surface, for a window and a page. A menu's entries are egui's
/// own, flat on the menu.
pub trait RaisedButton {
    fn raised_button<'a>(&mut self, atoms: impl IntoAtoms<'a>) -> Response;
    fn raised_enabled(&mut self, enabled: bool, button: Button<'_>) -> Response;
    /// The one of several that is usually meant, tinted as far toward the main color as a
    /// number's fill is.
    fn raised_main(&mut self, enabled: bool, button: Button<'_>) -> Response;
}

impl RaisedButton for Ui {
    fn raised_button<'a>(&mut self, atoms: impl IntoAtoms<'a>) -> Response {
        self.raised_enabled(true, Button::new(atoms))
    }

    fn raised_enabled(&mut self, enabled: bool, button: Button<'_>) -> Response {
        on_raised(self, |ui| ui.add_enabled(enabled, button), |r| r)
    }

    fn raised_main(&mut self, enabled: bool, button: Button<'_>) -> Response {
        on_tinted(self, MAIN, |ui| ui.add_enabled(enabled, button), |r| r)
    }
}

/// egui's select on a raised surface, with the small arrow every select in the editor has.
pub trait RaisedSelect {
    fn show_raised<R>(
        self,
        ui: &mut Ui,
        list: impl FnOnce(&mut Ui) -> R,
    ) -> InnerResponse<Option<R>>;
}

impl RaisedSelect for ComboBox {
    fn show_raised<R>(
        self,
        ui: &mut Ui,
        list: impl FnOnce(&mut Ui) -> R,
    ) -> InnerResponse<Option<R>> {
        let ink = theme::of(ui.ctx()).text_muted();
        let arrow = move |ui: &Ui, rect: Rect, _: &WidgetVisuals, _: bool| {
            let c = rect.center();
            let points = vec![
                pos2(c.x - 4.0, c.y - 1.5),
                pos2(c.x + 4.0, c.y - 1.5),
                pos2(c.x, c.y + 3.0),
            ];
            ui.painter()
                .add(Shape::convex_polygon(points, ink, Stroke::NONE));
        };
        on_raised(
            ui,
            |ui| self.icon(arrow).show_ui(ui, list),
            |shown| &shown.response,
        )
    }
}
