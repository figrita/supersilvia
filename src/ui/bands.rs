// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rows of a node that keeps colors by three bands ([`Bands`]): a graph for each, and the color
//! they are on, with an eyedropper that puts them on another.
//!
//! **A graph is the audio analyzer's** (`ui::scope`), of a picture's colors: a column for how much of
//! it each hue, saturation or brightness is, those the band keeps in their own color and the rest
//! muted, with one dot over them. Sideways is where the band is, and up and down is its Q, narrow at
//! the top. The whole graph takes hold of the dot. Where a cable says where the band is, the dot
//! goes with it and a hand moves the Q alone.
//!
//! **The columns are counted from the thumbnail** of the port the picture comes from, which the
//! canvas already has for the row it is on, so they cost the GPU nothing and are there only while
//! the node is looked at. A hue counts by how much color there is and a saturation by how much
//! light, so a black sky is neither.

use crate::command::Command;
use crate::graph::{Graph, NodeId, PortRef};
use crate::nodes::colorrange::{self, Bands, Q_MAX, Q_MIN};
use crate::synth::PortThumb;
use crate::ui::context::{CanvasFrame, NodeCtx};
use crate::ui::icon::{self, Icon};
use crate::ui::{Effects, OpenControl, color, node_widget, number, scope, surface, theme};
use eframe::egui::{
    Color32, CursorIcon, Rect, Response, Sense, Ui, Vec2, WidgetType, lerp, pos2, vec2,
};

/// Columns in a graph.
pub(super) const COLUMNS: usize = 68;

/// The eyedropper beside the color, and the clear space between the two.
pub(super) const DROPPER: f32 = 24.0;
const GAP: f32 = 4.0;

/// How far the dot stays from the edges of a graph, so that all of it is on it.
pub(super) const MARGIN: f32 = 6.0;

/// Draw the row of the input `key` where it is one of a node's bands or their color, with its
/// control in `slot`. False where it is a row like any other.
pub(super) fn row(
    ui: &mut Ui,
    cx: &NodeCtx<'_>,
    fx: &mut Effects,
    open: &mut Option<OpenControl>,
    key: &'static str,
    slot: Rect,
) -> bool {
    let Some(bands) = cx.node.def.bands else {
        return false;
    };
    if key == bands.color {
        swatch(ui, cx, open, key, slot);
        return true;
    }
    let Some(of) = bands.graph(key) else {
        return false;
    };
    // A band somewhere else in every pixel is a picture and has no one place for a dot.
    let Some(at) = middles(cx.frame, cx.id, bands) else {
        return false;
    };
    if at[of].is_nan() {
        return false;
    }
    let rect = slot.expand2(vec2(0.0, 8.0 * cx.zoom()));
    fx.commands.extend(graph(ui, cx, bands, of, at, rect));
    true
}

/// Where the three bands are: what comes down a band's own cable, or down the color's, or the
/// number the node has. Not a number where a field comes down its own.
fn middles(frame: &CanvasFrame<'_>, id: NodeId, bands: &Bands) -> Option<[f32; 3]> {
    let node = frame.graph.get(id)?;
    let from = |key| frame.graph.source_of(PortRef::new(id, key));
    let color = frame.uniforms.arriving_color(from(bands.color));
    let color = color.map(|[r, g, b, _]| colorrange::hsv([r, g, b]));
    let mut of = 0;
    Some(bands.graphs.map(|[key, _]| {
        let own = color.map_or_else(|| node.number(key), |color| color[of]);
        of += 1;
        let source = from(key);
        let port = source.and_then(|from| frame.graph.get(from.node)?.output(from.key));
        if port.is_some_and(|port| port.ty.is_varying()) {
            return f32::NAN;
        }
        let at = frame.uniforms.arriving(source).map_or(own, |v| v as f32);
        if of == 1 {
            at.rem_euclid(1.0)
        } else {
            at.clamp(0.0, 1.0)
        }
    }))
}

/// The color a node's bands are on, for its input `key` where that is theirs.
pub(super) fn color(frame: &CanvasFrame<'_>, id: NodeId, key: &str) -> Option<[f32; 4]> {
    let node = frame.graph.get(id)?;
    let bands = node.def.bands.filter(|bands| bands.color == key)?;
    let mut at = middles(frame, id, bands)?;
    for (at, [key, _]) in at.iter_mut().zip(bands.graphs) {
        if at.is_nan() {
            *at = node.number(key);
        }
    }
    let [r, g, b] = colorrange::rgb(at);
    Some([r, g, b, 1.0])
}

/// The edit that puts a node's bands on `to`, where its input `key` is their color.
pub(super) fn put(graph: &Graph, id: NodeId, key: &str, to: [f32; 4]) -> Option<Command> {
    let node = graph.get(id)?;
    let bands = node.def.bands.filter(|bands| bands.color == key)?;
    let [r, g, b, _] = to;
    let values = bands.put(node, [r, g, b]);
    Some(Command::SetControls { node: id, values })
}

/// The color the bands are on, which opens the picker, and the eyedropper.
fn swatch(
    ui: &mut Ui,
    cx: &NodeCtx<'_>,
    open: &mut Option<OpenControl>,
    key: &'static str,
    slot: Rect,
) {
    let (theme, zoom, node) = (cx.theme(), cx.zoom(), cx.id);
    let Some(value) = color(cx.frame, node, key) else {
        return;
    };
    let free = cx.frame.graph.source_of(PortRef::new(node, key)).is_none();
    let name = cx.control(key);

    let button = slot.with_max_x(slot.min.x + DROPPER * zoom);
    dropper(ui, cx, open, key, button, free);
    let rest = slot.with_min_x(button.max.x + GAP * zoom);
    let swatch = color::swatch(ui, rest, name, value, theme, free, false, zoom);
    hand(&swatch, free);
    if swatch.clicked() {
        let at = cx.world(rest.left_bottom());
        node_widget::toggle(open, OpenControl::Color { node, key, at });
    }
}

fn hand(part: &Response, free: bool) {
    if free {
        crate::ui::cursor(part, CursorIcon::PointingHand);
    } else {
        crate::ui::refused(part);
    }
}

/// The button that takes a color off a picture for `key` of the node: [`put`] or
/// `curves::put` says what becomes of it.
pub(super) fn dropper(
    ui: &Ui,
    cx: &NodeCtx<'_>,
    open: &mut Option<OpenControl>,
    key: &'static str,
    rect: Rect,
    free: bool,
) {
    let (theme, zoom, node) = (cx.theme(), cx.zoom(), cx.id);
    let sense = if free { Sense::click() } else { Sense::hover() };
    let button = ui.interact(rect, ui.id().with(("dropper", node)), sense);
    let armed = *open == Some(OpenControl::Eyedropper { node, key });
    let face = match (armed, free && button.hovered()) {
        (true, _) => theme.bg_active(),
        (false, true) => theme.bg_hover(),
        (false, false) => theme.bg_interactive(),
    };
    surface::raised(ui.painter(), rect, theme::RADIUS_SM, face, theme.edge());
    let ink = if free {
        theme.text_primary()
    } else {
        theme.text_disabled()
    };
    let mark = Rect::from_center_size(rect.center(), Vec2::splat(14.0 * zoom));
    icon::paint(ui.painter(), mark, Icon::Eyedropper, ink);
    let said = format_args!("{} from a picture", cx.control(key));
    crate::ui::accessible(&button, WidgetType::Button, said);

    hand(&button, free);
    if button
        .on_hover_text("Take a color from a picture")
        .clicked()
    {
        node_widget::toggle(open, OpenControl::Eyedropper { node, key });
    }
}

/// One band's graph, and the edit a hand on its dot makes. `at` is where the three bands are.
fn graph(
    ui: &Ui,
    cx: &NodeCtx<'_>,
    bands: &Bands,
    of: usize,
    at: [f32; 3],
    rect: Rect,
) -> Option<Command> {
    let (node, theme, zoom) = (cx.node, cx.theme(), cx.zoom());
    let [key, narrow] = bands.graphs[of];
    let from = |key| cx.frame.graph.source_of(PortRef::new(cx.id, key));
    let q = node.number(narrow);
    let softness = (cx.frame.uniforms.arriving(from(bands.softness)))
        .map_or_else(|| node.number(bands.softness), |v| v as f32);

    // Each place on the graph in the color it stands for: of the band's own color, but for a hue,
    // which is shown pure, and never so dark that it is not seen.
    let ink = |value: f32| {
        let [r, g, b] = colorrange::rgb(match of {
            0 => [value, 0.85, 1.0],
            1 => [at[0], value, 1.0],
            _ => [at[0], at[1], lerp(0.25..=1.0, value)],
        });
        color::to_color32([r, g, b, 1.0])
    };
    let places = (0..COLUMNS).map(|i| {
        let value = (i as f32 + 0.5) / COLUMNS as f32;
        let kept = colorrange::share(of, value, at[of], q, softness);
        (ink(value), kept)
    });
    let painter = ui.painter();
    painter.rect_filled(rect, theme::RADIUS_SM, theme.well());
    let ground = |(ink, kept): (Color32, f32)| {
        let light = lerp(0.10..=0.38, kept);
        (1.0, theme.well().lerp_to_gamma(ink, light))
    };
    scope::columns(painter, rect, places.clone().map(ground));
    if let Some(thumb) = from(bands.picture).and_then(|from| cx.frame.thumbs.get(&from)) {
        let muted = scope::outside(theme);
        let levels = histogram(thumb, of).into_iter().zip(places);
        let levels = levels.map(|(level, (ink, kept))| (level, muted.lerp_to_gamma(ink, kept)));
        scope::columns(painter, rect, levels);
    }
    number::bevel_border(painter, rect, zoom, theme);

    let plot = rect.shrink2(vec2(0.0, MARGIN));
    let down = 1.0 - scope::log_axis(q, Q_MIN, Q_MAX);
    let dot = pos2(lerp(plot.x_range(), at[of]), lerp(plot.y_range(), down));
    let dot = rect.shrink(MARGIN).clamp(dot);
    let inks = [theme.text_primary(), theme.well(), theme.primary()];
    let id = ui.id().with(("graph", cx.id, key));
    let name = format_args!("{} {:.2} Q {q:.1}", cx.control(key), at[of]);
    let to = scope::held(&scope::dot(ui, dot, rect, id, inks, name))?;

    let up = 1.0 - (to.y - plot.min.y) / plot.height().max(1.0);
    let q = scope::log_value(up, Q_MIN, Q_MAX);
    let across = ((to.x - plot.min.x) / plot.width().max(1.0)).clamp(0.0, 1.0);
    let mut values = vec![node.fitted(narrow, q)];
    if from(key).or(from(bands.color)).is_none() {
        values.push(node.fitted(key, across));
    }
    Some(Command::SetControls {
        node: cx.id,
        values,
    })
}

/// How much of a picture is at each place on the graph `of` its hues, its saturations or its
/// brightnesses, against the most there is at any: by its root, so what there is little of is seen.
pub(super) fn histogram(thumb: &PortThumb, of: usize) -> [f32; COLUMNS] {
    let mut count = [0.0; COLUMNS];
    for word in thumb.words.iter().filter(|_| !thumb.number) {
        let [r, g, b, a] = word.to_le_bytes().map(f32::from);
        let straight = |c: f32| (c / a.max(1.0)).min(1.0);
        let seen = colorrange::hsv([r, g, b].map(straight));
        let [_, saturation, brightness] = seen;
        let weight = a * [saturation * brightness, brightness, 1.0][of];
        let place = (seen[of] * COLUMNS as f32) as usize;
        count[place.min(COLUMNS - 1)] += weight;
    }
    // A thumbnail is few pixels, so each is a little of the columns beside it as well.
    let beside = |i: usize, by: usize, back: bool| {
        let to = if back {
            (i + COLUMNS - by) % COLUMNS
        } else {
            (i + by) % COLUMNS
        };
        // Hue alone goes round.
        let there = of == 0 || (to < i) == back;
        if there { count[to] } else { count[i] }
    };
    let smooth: [f32; COLUMNS] = std::array::from_fn(|i| {
        let near = beside(i, 1, true) + beside(i, 1, false);
        let far = beside(i, 2, true) + beside(i, 2, false);
        3.0 * count[i] + 2.0 * near + far
    });
    let most = smooth.iter().copied().fold(1e-6, f32::max);
    smooth.map(|n| (n / most).sqrt())
}
