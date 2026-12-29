// SPDX-License-Identifier: AGPL-3.0-or-later

//! The graph of a node that changes colors by a curve ([`Curve`]), with what it reads and what it
//! changes above it, and the eyedropper that puts a handle at a color.
//!
//! Sideways is what is read, and up and down is the change, none along the middle. What lies between
//! the middle and the curve is filled with the colors that come out, each column from the color it
//! stands for to the one it becomes. Behind it, muted, is how much of the picture is at each place:
//! `ui::bands`' histogram.
//!
//! **A handle is the audio analyzer's dot.** The eyedropper or a double-click on the graph puts one
//! on the curve as it is there, so nothing changes until it is pulled. A double-click on it takes it
//! away, and so does Delete while it is the last one pressed.

use crate::command::Command;
use crate::graph::{Graph, NodeId, Point, PortRef, Value};
use crate::nodes::colorcurves::{self, Curve, MOST};
use crate::nodes::colorrange;
use crate::ui::bands::{self, COLUMNS, DROPPER, MARGIN};
use crate::ui::context::NodeCtx;
use crate::ui::node_widget::{self, Keep, Select, SelectState};
use crate::ui::{Effects, OpenControl, canvas, color, number, scope, theme};
use eframe::egui::{
    Align2, Color32, CursorIcon, Key, Mesh, Modifiers, Pos2, Rect, Sense, Shape, Stroke, Ui,
    WidgetType, lerp, pos2, vec2,
};

/// Between the eyedropper, the menus and the word between those.
const GAP: f32 = 6.0;
const VERSUS: f32 = 20.0;

/// How finely the curve is drawn, and the color between the middle and it.
const ACROSS: usize = 2 * COLUMNS;
const UP: usize = 6;

/// Draw the row, on a node that has one.
pub(super) fn row(ui: &mut Ui, cx: &NodeCtx<'_>, fx: &mut Effects, open: &mut Option<OpenControl>) {
    let (Some(curve), Some(band)) = (cx.node.def.curve, cx.block(canvas::Row::Curve)) else {
        return;
    };
    let zoom = cx.zoom();
    // From the labels of the other rows to the end of their controls.
    let inside = Rect::from_x_y_ranges(
        band.min.x + node_widget::LABEL_INSET * zoom..=band.max.x - 8.0 * zoom,
        band.y_range(),
    );
    let (menus, rest) = inside.split_top_bottom_at_y(inside.min.y + canvas::CURVE_MENUS * zoom);
    choices(ui, cx, open, curve, menus);
    let plot = rest.with_max_y(rest.min.y + canvas::CURVE_GRAPH * zoom);
    fx.commands.extend(graph(ui, cx, curve, plot));
}

/// The eyedropper and the two menus.
fn choices(
    ui: &mut Ui,
    cx: &NodeCtx<'_>,
    open: &mut Option<OpenControl>,
    curve: &Curve,
    slot: Rect,
) {
    let (node, theme, zoom) = (cx.node, cx.theme(), cx.zoom());
    let tall = vec2(0.0, number::HEIGHT * zoom - slot.height()) * 0.5;
    let slot = slot.expand2(tall);
    let dropper = slot.with_max_x(slot.min.x + DROPPER * zoom);
    bands::dropper(ui, cx, open, curve.handles, dropper, true);

    let menus = slot.with_min_x(dropper.max.x + GAP * zoom);
    let wide = (menus.width() - VERSUS * zoom) * 0.5;
    let boxes = [
        (curve.read, menus.with_max_x(menus.min.x + wide)),
        (curve.change, menus.with_min_x(menus.max.x - wide)),
    ];
    ui.painter().text(
        menus.center(),
        Align2::CENTER_CENTER,
        "vs",
        node_widget::tiny(zoom),
        theme.text_muted(),
    );
    for (key, rect) in boxes {
        let is_open = matches!(
            *open,
            Some(OpenControl::Select { node, key: k, .. }) if node == cx.id && k == key
        );
        let Some(option) = node.def.option(key) else {
            continue;
        };
        let select = Select {
            value: option.menu(node)[Curve::of(node, key)].1,
            keep: Keep::Start,
            state: if is_open {
                SelectState::Open
            } else {
                SelectState::Idle
            },
            fill: None,
        };
        let clicked =
            node_widget::select_box(ui, rect, cx.control(key), &select, theme, zoom).clicked();
        if clicked {
            *open = (!is_open).then(|| OpenControl::Select {
                node: cx.id,
                key,
                at: cx.world(rect.left_bottom()),
                width: rect.width() / zoom,
            });
        }
    }
}

/// The color a place on the graph stands for: one that shows what the change does to it.
fn stands_for(read: usize, change: usize, at: f32) -> [f32; 3] {
    let mut color = match change {
        0 => [0.06, 0.85, 1.0],
        1 => [0.06, 0.5, 1.0],
        _ => [0.06, 0.85, 0.5],
    };
    color[read] = at;
    color
}

/// The graph, and the edit a hand on it makes.
fn graph(ui: &Ui, cx: &NodeCtx<'_>, curve: &Curve, rect: Rect) -> Option<Command> {
    let (node, theme, zoom) = (cx.node, cx.theme(), cx.zoom());
    let [read, change] = [curve.read, curve.change].map(|key| Curve::of(node, key));
    let handles = curve.handles(node);
    let from = |key| cx.frame.graph.source_of(PortRef::new(cx.id, key));
    let width = (cx.frame.uniforms.arriving(from(curve.width)))
        .map_or_else(|| node.number(curve.width), |v| v as f32);
    let by = |at| colorcurves::curve(read, at, handles, width);
    let ink = |at, by| {
        let [r, g, b] = colorrange::rgb(colorcurves::changed(
            stands_for(read, change, at),
            change,
            by,
        ));
        color::to_color32([r, g, b, 1.0])
    };

    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    painter.rect_filled(rect, theme::RADIUS_SM, theme.well());
    let ground = |i| {
        let at = (i as f32 + 0.5) / COLUMNS as f32;
        (1.0, theme.well().lerp_to_gamma(ink(at, 0.0), 0.3))
    };
    scope::columns(&painter, rect, (0..COLUMNS).map(ground));
    if let Some(thumb) = from(curve.picture).and_then(|from| cx.frame.thumbs.get(&from)) {
        let muted = scope::outside(theme);
        let levels = bands::histogram(thumb, read);
        scope::columns(&painter, rect, levels.into_iter().map(|l| (l, muted)));
    }

    let middle = rect.center().y;
    let reach = rect.height() * 0.5 - MARGIN;
    let on = |at: f32, by: f32| pos2(lerp(rect.x_range(), at), middle - by * reach);
    let along: Vec<(f32, f32)> = (0..=ACROSS)
        .map(|i| i as f32 / ACROSS as f32)
        .map(|at| (at, by(at)))
        .collect();
    painter.add(fill(&along, on, ink));
    let flat = [rect.left_center(), rect.right_center()];
    let dashes = Stroke::new(1.0, theme.text_muted());
    painter.extend(Shape::dashed_line(&flat, dashes, 3.0, 3.0));
    let line: Vec<Pos2> = along.iter().map(|(at, by)| on(*at, *by)).collect();
    let thick = zoom.max(1.0);
    painter.line(line.clone(), Stroke::new(3.5 * thick, theme.well()));
    painter.line(line, Stroke::new(1.5 * thick, theme.text_primary()));
    number::bevel_border(ui.painter(), rect, zoom, theme);

    // The graph is under its handles, so that a press on one is that one's.
    let id = ui.id().with(("curve", cx.id));
    let plot = ui.interact(rect, id, Sense::click_and_drag());
    crate::ui::cursor(&plot, CursorIcon::Crosshair);
    let name = cx.control(curve.handles);
    crate::ui::accessible(&plot, WidgetType::Other, format_args!("{name} graph"));
    let mut next = None;
    if crate::ui::clicked_twice(&plot)
        && let Some(to) = plot.interact_pointer_pos()
    {
        let at = ((to.x - rect.min.x) / rect.width().max(1.0)).clamp(0.0, 1.0);
        next = with(handles, at, by(at));
    }
    let inks = [theme.text_primary(), theme.well(), theme.primary()];
    for (i, handle) in handles.iter().enumerate().take(MOST) {
        let at = rect.shrink(MARGIN).clamp(on(handle.time, handle.value));
        let hold = Rect::from_center_size(at, vec2(18.0, 18.0));
        let name = format_args!(
            "{name} {} at {:.2} by {:+.2}",
            i + 1,
            handle.time,
            handle.value
        );
        let dot = scope::dot(ui, at, hold, id.with(i), inks, name);
        // A quick click is over within one frame.
        if dot.is_pointer_button_down_on() || dot.clicked() {
            dot.request_focus();
        }
        let struck = dot.has_focus()
            && ui.input_mut(|input| {
                input.consume_key(Modifiers::NONE, Key::Delete)
                    || input.consume_key(Modifiers::NONE, Key::Backspace)
            });
        if struck || crate::ui::clicked_twice(&dot) {
            dot.surrender_focus();
            let mut rest = handles.to_vec();
            rest.remove(i);
            next = Some(rest);
        } else if let Some(to) = scope::held(&dot) {
            let mut moved = handles.to_vec();
            moved[i] = Point {
                time: ((to.x - rect.min.x) / rect.width().max(1.0)).clamp(0.0, 1.0),
                value: ((middle - to.y) / reach.max(1.0)).clamp(-1.0, 1.0),
            };
            next = Some(moved);
        }
    }
    next.map(|points| Command::SetValue {
        node: cx.id,
        key: curve.handles,
        value: Value::Points(points),
    })
}

/// What lies between the middle and the curve, every column running from the color it stands for to
/// the one it becomes.
fn fill(
    along: &[(f32, f32)],
    on: impl Fn(f32, f32) -> Pos2,
    ink: impl Fn(f32, f32) -> Color32,
) -> Mesh {
    let mut mesh = Mesh::default();
    for pair in along.windows(2).filter(|p| p.iter().any(|p| p.1 != 0.0)) {
        for up in 0..UP {
            let first = mesh.vertices.len() as u32;
            for (at, by) in pair {
                for up in [up, up + 1] {
                    let by = by * up as f32 / UP as f32;
                    mesh.colored_vertex(on(*at, by), ink(*at, by));
                }
            }
            mesh.add_triangle(first, first + 1, first + 2);
            mesh.add_triangle(first + 1, first + 2, first + 3);
        }
    }
    mesh
}

/// These handles and one more, where there is room for it and none is there already.
fn with(handles: &[Point], at: f32, by: f32) -> Option<Vec<Point>> {
    let there = handles.iter().any(|h| (h.time - at).abs() < 0.01);
    (!there && handles.len() < MOST).then(|| {
        let one = Point {
            time: at,
            value: by,
        };
        handles.iter().copied().chain([one]).collect()
    })
}

/// The edit that puts a handle at a color, where `key` is the handles of the node's curve. None
/// for a gray on a graph of hues, which has none.
pub(super) fn put(graph: &Graph, id: NodeId, key: &str, to: [f32; 3]) -> Option<Command> {
    let node = graph.get(id)?;
    let curve = node.def.curve.filter(|curve| curve.handles == key)?;
    let read = Curve::of(node, curve.read);
    let color = colorrange::hsv(to);
    if read == 0 && color[1] * color[2] <= 0.0 {
        return None;
    }
    let (at, handles) = (color[read], curve.handles(node));
    let by = colorcurves::curve(read, at, handles, node.number(curve.width));
    with(handles, at, by).map(|points| Command::SetValue {
        node: id,
        key: curve.handles,
        value: Value::Points(points),
    })
}
