// SPDX-License-Identifier: AGPL-3.0-or-later

//! Mask: a picture shown through a shape.
//!
//! The shape is a signed distance to its outline, the feather a ramp across it, and what is left
//! is the picture times that ramp. The picture is premultiplied, so the ramp scales the whole
//! color, and one that was half transparent is that much less of what it was.
//!
//! **The distance is a true one**, measured after the shape has its width and its height, so the
//! feather is as wide on a flat oval's end as along its side and as wide in a star's notch as at
//! its point. The oval's is the one that is stepped to: three steps are within a half of a pixel of
//! a 720-high frame whatever the oval ([`SHAPES`]).
//!
//! **An edge is never harder than a pixel of a 720-high frame** ([`REFERENCE_HEIGHT`]), which is
//! what a feather of 0 is. No node reads how many pixels it is drawn into, so a mask cuts the same
//! edge in a window, in a texture and in an export.
//!
//! **A shape as thin as its feather fades** as it goes on to nothing, so one closed to a width or a
//! height of 0 leaves nothing, where the ramp alone would leave a half of the picture along a line.
//!
//! A star and a heart are regular at a Width and a Height that are equal: a star's points are on
//! the oval of that size, and turn about its middle, and a heart is as wide as the Width.

use crate::compile::CompileContext;
use crate::graph::NodeId;
use crate::graph::PortType::{VaryingColor, VaryingNumber};
use crate::nodes::{
    Category, Control, FrameOf, InputDef, NodeDef, OptionDef, OptionKind, OutputDef, OutputKind,
    REFERENCE_HEIGHT,
};

/// One function for each shape, named by its choice: how far a point is outside the outline of the
/// shape that is `semi` to each side of its middle, less than 0 inside it.
const SHAPES: &str = "// The point of an oval of these half sizes that is the nearest to p: each step takes the circle that
// bends as the oval does where the last one came to.
fn mask_oval(p: vec2f, semi: vec2f) -> vec2f {
    let q = abs(p);
    let bend = vec2f(semi.x * semi.x - semi.y * semi.y, semi.y * semi.y - semi.x * semi.x) / semi;
    var t = vec2f(0.70710678);
    for (var i = 0; i < 3; i++) {
        let center = bend * t * t * t;
        let to = q - center;
        let apart = length(to);
        // In the very middle of a circle every point of it is as near.
        if (apart < 1e-6) { break; }
        let next = saturate((to * length(semi * t - center) / apart + center) / semi);
        t = next / max(length(next), 1e-9);
    }
    return semi * t * select(vec2f(-1.0), vec2f(1.0), p >= vec2f(0.0));
}
fn mask_line(p: vec2f, semi: vec2f, corner: f32) -> f32 {
    return -p.y;
}
fn mask_band(p: vec2f, semi: vec2f, corner: f32) -> f32 {
    return abs(p.y) - semi.y;
}
fn mask_circle(p: vec2f, semi: vec2f, corner: f32) -> f32 {
    let away = distance(p, mask_oval(p, semi));
    return select(away, -away, length(p / semi) < 1.0);
}
fn mask_rectangle(p: vec2f, semi: vec2f, corner: f32) -> f32 {
    let bend = saturate(corner) * min(semi.x, semi.y);
    let q = abs(p) - semi + bend;
    return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - bend;
}
// Two straight sides from the tip, and half an oval on each up to the notch.
fn mask_heart(p: vec2f, semi: vec2f, corner: f32) -> f32 {
    let size = semi / 0.60355339;
    let q = vec2f(abs(p.x), p.y + 0.55177670 * size.y);
    let side = 0.5 * size;
    let straight = q - side * saturate(dot(q, side) / dot(side, side));
    let notch = q - vec2f(0.0, size.y);
    var least = min(dot(straight, straight), dot(notch, notch));
    let lobe = vec2f(0.25, 0.75) * size;
    let on = lobe + mask_oval(q - lobe, 0.35355339 * size);
    if (on.x / size.x + on.y / size.y > 1.0) {
        least = min(least, dot(q - on, q - on));
    }
    let unit = q / size;
    let inside = select(length(unit - vec2f(0.25, 0.75)) < 0.35355339, unit.x < unit.y, unit.x + unit.y < 1.0);
    return select(sqrt(least), -sqrt(least), inside);
}
// Five points, the notches as deep as the lines from point to point make them.
fn mask_star(p: vec2f, semi: vec2f, corner: f32) -> f32 {
    var corners = array<vec2f, 6>(
        vec2f(0.0, 1.0),
        vec2f(0.22451399, 0.30901699),
        vec2f(0.95105652, 0.30901699),
        vec2f(0.36327126, -0.11803399),
        vec2f(0.58778525, -0.80901699),
        vec2f(0.0, -0.38196601));
    let q = vec2f(abs(p.x), p.y);
    var least = 1e9;
    var way = 1.0;
    for (var i = 0; i < 5; i++) {
        let a = corners[i] * semi;
        let along = corners[i + 1] * semi - a;
        let begun = q - a;
        let off = begun - along * saturate(dot(begun, along) / dot(along, along));
        least = min(least, dot(off, off));
        // Every side a line to the right of the point crosses takes it in or out.
        if ((begun.y < 0.0) != (begun.y < along.y) && begun.x < along.x * begun.y / along.y) {
            way = -way;
        }
    }
    return way * sqrt(least);
}";

const SHAPE: OptionDef = OptionDef {
    key: "shape",
    label: "Shape",
    default: "circle",
    choices: &[
        ("line", "Line"),
        ("band", "Band"),
        ("circle", "Circle"),
        ("rectangle", "Rectangle"),
        ("heart", "Heart"),
        ("star", "Star"),
    ],
    ..OptionDef::EMPTY
};

const INVERT: OptionDef = OptionDef::check("invert", "Invert", false, OptionKind::Uniform);

/// Two thirds of the frame's height: a circle of a third of it, all of which is in the frame.
const ACROSS: f32 = 1.33;

const fn number(key: &'static str, label: &'static str, control: Control) -> InputDef {
    InputDef {
        key,
        label,
        ty: VaryingNumber,
        control,
    }
}

/// How much of the picture is left, as `mask`.
fn coverage(node: NodeId, ctx: &mut CompileContext<'_>) -> String {
    let mut read = |key| ctx.input(node, key, "uv");
    let [x, y, width, height] = ["centerX", "centerY", "width", "height"].map(&mut read);
    let [rotation, round, feather] = ["rotation", "round", "feather"].map(&mut read);
    let shape = ctx.option(node, SHAPE.key);
    // A line has no size to be thin in, and a band is as long as any frame.
    let thin = match shape {
        "line" => "1.0",
        "band" => "semi.y * 2.0 / wide",
        _ => "min(semi.x, semi.y) * 2.0 / wide",
    };
    let shape = format!("mask_{shape}(p, semi, {round})");
    // The tick's place among its choices, On first.
    let invert = ctx.option_uniform(node, INVERT.key);
    format!(
        "    let turned = ({rotation}) * 2.0 * PI;
    let cs = cos(turned);
    let sn = sin(turned);
    let off = uv - vec2f({x}, {y});
    let p = vec2f(off.x * cs - off.y * sn, off.x * sn + off.y * cs);
    let semi = max(vec2f({width}, {height}) * 0.5, vec2f(1e-4));
    let wide = max({feather}, 0.0) + 2.0 / {REFERENCE_HEIGHT:?};
    let inside = smoothstep(0.0, 1.0, 0.5 - {shape} / wide) * saturate({thin});
    let mask = select(inside, 1.0 - inside, {invert} == 0);
"
    )
}

pub static DEF: NodeDef = NodeDef {
    slug: "mask",
    category: Category::Color,
    icon: "👤",
    label: "Mask",
    tooltip: "Shows a picture through a shape. A Line keeps one side of the picture and a Band a \
              strip of it. The other shapes are as wide and as high as they are set to. Feather is \
              how soft the edge is, Round is for a Rectangle's corners, and Invert keeps what is \
              outside the shape.",
    inputs: &[
        InputDef {
            key: "input",
            label: "Input",
            ty: VaryingColor,
            control: Control::None,
        },
        number(
            "centerX",
            "Center X",
            Control::num(0.0, -2.0, 2.0, 0.01, "⬓"),
        ),
        number(
            "centerY",
            "Center Y",
            Control::num(0.0, -2.0, 2.0, 0.01, "⬓"),
        ),
        number("width", "Width", Control::num(ACROSS, 0.0, 4.0, 0.01, "⬓")),
        number(
            "height",
            "Height",
            Control::num(ACROSS, 0.0, 4.0, 0.01, "⬓"),
        ),
        number("rotation", "Rotation", Control::turn(0.0, -2.0, 2.0, 0.001)),
        number("round", "Round", Control::num(0.0, 0.0, 1.0, 0.01, "")),
        number(
            "feather",
            "Feather",
            Control::num(0.06, 0.0, 2.0, 0.01, "⬓"),
        ),
    ],
    outputs: &[
        OutputDef {
            key: "color",
            label: "Color",
            ty: VaryingColor,
            kind: OutputKind::Shader,
            frame: Some(FrameOf::Input("input")),
            wgsl: |node, ctx, _func| {
                let mask = coverage(node, ctx);
                let input = ctx.input(node, "input", "uv");
                format!("{mask}    return {input} * mask;")
            },
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "mask",
            label: "Mask",
            ty: VaryingNumber,
            kind: OutputKind::Shader,
            frame: Some(FrameOf::Input("input")),
            range: Some("[0, 1]"),
            wgsl: |node, ctx, _func| format!("{}    return mask;", coverage(node, ctx)),
            ..OutputDef::EMPTY
        },
    ],
    wgsl_utils: &[SHAPES],
    options: &[SHAPE, INVERT],
    ..NodeDef::EMPTY
};
