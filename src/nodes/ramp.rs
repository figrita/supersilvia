// SPDX-License-Identifier: AGPL-3.0-or-later

//! A number walked through a list of colors.
//!
//! `cosinegradient`'s other half: where that node makes its colors from three waves, this one
//! takes them from a color list — an HSLA over a Range, a handful of colors built by hand —
//! and the number says where along the list the pixel is. **0 is the first color and 1 the
//! last**, the rest evenly between; under **Cycle** the list is a ring, the last color glides
//! back to the first, and 1 is the first color again, so a hue wheel closes and a phase from a
//! gear walks it round forever.
//!
//! **Interpolation** is how a pixel between two colors is made: *Smooth* eases each stretch at
//! both ends (a smoothstep per pair, so the colors are plateaus the number slides through),
//! *Linear* is a straight lerp, and *Steps* holds each color for its equal share of 0 to 1. The
//! lerp is of premultiplied colors, which is exact, so a transparent stop fades rather than
//! going gray.
//!
//! **A list is read in the uniform block** whole ([`CompileContext::list_input`]), at most
//! [`COLOR_LIST_CAP`](crate::compile::uniform::COLOR_LIST_CAP) colors. With nothing cabled into
//! Colors the node walks [`DEFAULT`], five colors from violet through magenta and orange to
//! cream, so a new Ramp shows a picture; a single color cabled in is a list of one.

use crate::compile::CompileContext;
use crate::graph::NodeId;
use crate::graph::PortType::{ListColor, VaryingColor, VaryingNumber};
use crate::nodes::{Category, Control, InputDef, NodeDef, OptionDef, OutputDef, OutputKind};

/// The colors an uncabled Colors walks: opaque, as `[r, g, b]`.
pub const DEFAULT: [[f32; 3]; 5] = [
    [0.07, 0.04, 0.26],
    [0.55, 0.10, 0.52],
    [0.96, 0.36, 0.25],
    [1.00, 0.78, 0.30],
    [1.00, 0.95, 0.80],
];

/// What the shader reads the colors through: the statements that come first, the count as an
/// `f32` expression, and the expression for the color at `INDEX`, an `f32` whole number.
fn read(ctx: &mut CompileContext, node: NodeId) -> (String, String, String) {
    if let Some(stem) = ctx.list_input(node, "colors") {
        return (
            String::new(),
            format!("{stem}_len()"),
            format!("{stem}_at(INDEX, vec4f(0.0))"),
        );
    }
    if ctx.connected(node, "colors") {
        let one = ctx.input(node, "colors", "uv");
        return (String::new(), "1.0".to_string(), one);
    }
    let stops = DEFAULT
        .iter()
        .map(|[r, g, b]| format!("vec4f({r:?}, {g:?}, {b:?}, 1.0)"))
        .collect::<Vec<_>>()
        .join(", ");
    (
        format!(
            "    var stops = array<vec4f, {}>({stops});\n",
            DEFAULT.len()
        ),
        format!("{}.0", DEFAULT.len()),
        "stops[u32(INDEX)]".to_string(),
    )
}

pub static DEF: NodeDef = NodeDef {
    slug: "ramp",
    category: Category::Color,
    icon: "🎢",
    label: "Ramp",
    tooltip: "Walks a number through a list of colors: 0 is the first, 1 the last, the rest \
              evenly between. Smooth eases each stretch, Linear is a straight blend, Steps \
              holds each color for its share. Cycle makes the list a ring, so 1 is the \
              first color again and a phase walks it round forever. With nothing cabled \
              into Colors it walks a built-in five.",
    inputs: &[
        InputDef {
            key: "t",
            label: "Input",
            ty: VaryingNumber,
            control: Control::num(0.0, 0.0, 1.0, 0.01, ""),
        },
        InputDef {
            key: "colors",
            label: "Colors",
            ty: ListColor,
            control: Control::None,
        },
    ],
    outputs: &[OutputDef {
        key: "output",
        label: "Output",
        ty: VaryingColor,
        kind: OutputKind::Shader,
        wgsl: |node, ctx, _func| {
            let t = ctx.input(node, "t", "uv");
            let (setup, count, color_at) = read(ctx, node);
            let at = |index: &str| color_at.replace("INDEX", index);
            let cycle = ctx.option(node, "ends") == "cycle";
            let mode = ctx.option(node, "interpolation").to_string();

            let place = match (cycle, mode == "steps") {
                (false, false) => {
                    "    let pos = clamp(t, 0.0, 1.0) * (n - 1.0);
    let a = min(floor(pos), n - 1.0);
    let b = min(a + 1.0, n - 1.0);
    let f = pos - a;"
                }
                (false, true) => {
                    "    let a = min(floor(clamp(t, 0.0, 1.0) * n), n - 1.0);
    let b = a;
    let f = 0.0;"
                }
                (true, false) => {
                    "    let pos = (t - floor(t)) * n;
    let a = min(floor(pos), n - 1.0);
    let b = select(a + 1.0, 0.0, a + 1.0 >= n);
    let f = pos - a;"
                }
                (true, true) => {
                    "    let a = min(floor((t - floor(t)) * n), n - 1.0);
    let b = a;
    let f = 0.0;"
                }
            };
            let weight = match mode.as_str() {
                "linear" => "f",
                _ => "f * f * (3.0 - 2.0 * f)",
            };
            let (color_a, color_b) = (at("a"), at("b"));
            format!(
                "{setup}    let t = {t};
    let n = max({count}, 1.0);
{place}
    return mix({color_a}, {color_b}, {weight});"
            )
        },
        ..OutputDef::EMPTY
    }],
    options: &[
        OptionDef {
            key: "interpolation",
            label: "Interpolation",
            default: "smooth",
            choices: &[
                ("smooth", "Smooth"),
                ("linear", "Linear"),
                ("steps", "Steps"),
            ],
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "ends",
            label: "Ends",
            default: "clamp",
            choices: &[("clamp", "Clamp"), ("cycle", "Cycle")],
            ..OptionDef::EMPTY
        },
    ],
    ..NodeDef::EMPTY
};
