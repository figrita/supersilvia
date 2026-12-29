// SPDX-License-Identifier: AGPL-3.0-or-later

//! Plot: a list as a line, its first item at the left and its last at the right.
//!
//! **It is as thick as it says everywhere**, up a steep part too: what a fragment is asked is how far
//! it is from the line, and not from the line's height over it. So it looks at every piece of the line
//! that is near enough across to reach it, up to [`PIECES`]. Where there are more, as in a list of a
//! thousand under a thick line, it joins every second item, or every third, and none of that is as wide as
//! the line.

use crate::compile::CompileContext;
use crate::graph::NodeId;
use crate::graph::PortType::{ListNumber, VaryingColor, VaryingNumber};
use crate::nodes::distort::{input, shader_out};
use crate::nodes::percopy::fill_2d;
use crate::nodes::{Category, Control, NodeDef};

/// The most pieces of the line a fragment looks at: the loop's literal bound.
const PIECES: u32 = 48;

pub static DEF: NodeDef = NodeDef {
    slug: "plot",
    category: Category::Generate,
    icon: "🧵",
    label: "Plot",
    tooltip: "A list drawn as a line, from its first item at the left to its last at the right. \
              Low is the number at the bottom of its Height and High the one at the top. A \
              Waveform is −1 to 1, and a Spectrum 0 to 1.",
    inputs: &[
        input("list", "List", ListNumber, Control::None),
        input(
            "foreground",
            "Foreground",
            VaryingColor,
            Control::color("#ffffffff"),
        ),
        input(
            "background",
            "Background",
            VaryingColor,
            Control::color("#000000ff"),
        ),
        input(
            "low",
            "Low",
            VaryingNumber,
            Control::num(-1.0, -10.0, 10.0, 0.01, ""),
        ),
        input(
            "high",
            "High",
            VaryingNumber,
            Control::num(1.0, -10.0, 10.0, 0.01, ""),
        ),
        input(
            "width",
            "Width",
            VaryingNumber,
            Control::num(2.0, 0.0, 4.0, 0.01, "⬓"),
        ),
        input(
            "height",
            "Height",
            VaryingNumber,
            Control::num(1.0, 0.0, 4.0, 0.01, "⬓"),
        ),
        input(
            "thickness",
            "Thickness",
            VaryingNumber,
            Control::num(0.02, 0.0, 0.5, 0.001, "⬓"),
        ),
        input(
            "softness",
            "Softness",
            VaryingNumber,
            Control::num(0.005, 0.0, 0.5, 0.001, ""),
        ),
        input(
            "centerX",
            "Center X",
            VaryingNumber,
            Control::num(0.0, -2.0, 2.0, 0.01, "⬓"),
        ),
        input(
            "centerY",
            "Center Y",
            VaryingNumber,
            Control::num(0.0, -2.0, 2.0, 0.01, "⬓"),
        ),
    ],
    outputs: &[
        shader_out("color", "Color", VaryingColor, |node, ctx, _| {
            let (line, mask) = wgsl(node, ctx);
            let mixed = format!("{line}    return mix({{background}}, {{foreground}}, {mask});");
            fill_2d(node, ctx, &mixed, &[])
        }),
        shader_out("mask", "Mask", VaryingNumber, |node, ctx, _| {
            let (line, mask) = wgsl(node, ctx);
            fill_2d(node, ctx, &format!("{line}    return {mask};"), &[])
        }),
    ],
    ..NodeDef::EMPTY
};

/// What works out how much of the line is at `uv`, and what that is then called.
fn wgsl(node: NodeId, ctx: &mut CompileContext) -> (String, &'static str) {
    // A number is a list of one, which is a level line.
    let (count, item) = match ctx.list_input(node, "list") {
        Some(stem) => (format!("{stem}_len()"), format!("{stem}_at(PLACE, 0.0)")),
        None if ctx.connected(node, "list") => ("1.0".to_owned(), ctx.input(node, "list", "uv")),
        None => return (String::new(), "0.0"),
    };
    let at = |place: &str| item.replace("PLACE", place);
    let line = format!(
        "    let count = {count};
    let wide = max({{width}}, 1.0e-4);
    let last = max(count - 1.0, 1.0);
    let step = wide / last;
    let low = {{low}};
    let range = {{high}} - low;
    let rise = {{height}} / select(range, 1.0e-4, abs(range) < 1.0e-4);
    let foot = {{centerY}} - {{height}} * 0.5 - low * rise;
    let half = max({{thickness}}, 0.0) * 0.5;
    let soft = max({{softness}}, 1.0e-4);
    let left = {{centerX}} - wide * 0.5;
    let near = (uv.x - left) / step;
    let reach = (half + soft) / step;
    let first = clamp(floor(near - reach), 0.0, last - 1.0);
    let to = clamp(floor(near + reach), 0.0, last - 1.0);
    let stride = ceil((to - first + 1.0) / {PIECES}.0);
    var apart = 1.0e9;
    for (var j = 0; j < {PIECES}; j++) {{
        let i = first + f32(j) * stride;
        if (count < 1.0 || i > to) {{ break; }}
        let end = min(i + stride, last);
        let a = vec2f(left + i * step, foot + rise * {a});
        let b = vec2f(left + end * step, foot + rise * {b});
        let along = b - a;
        let t = clamp(dot(uv - a, along) / max(dot(along, along), 1.0e-12), 0.0, 1.0);
        apart = min(apart, length(uv - a - along * t));
    }}
    let mask = 1.0 - smoothstep(half - soft, half + soft, apart);
",
        a = at("i"),
        b = at("end"),
    );
    (line, "mask")
}
