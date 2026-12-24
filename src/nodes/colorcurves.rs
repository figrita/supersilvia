// SPDX-License-Identifier: AGPL-3.0-or-later

//! One of hue, saturation and brightness changed by where a color stands on one of the three: the
//! green of a picture turned to pink, or its shadows made gray.
//!
//! **The curve is flat but for its handles**, and a flat curve changes nothing. A handle has a
//! place along what is read and a change, from -1 to 1. It has all of its say at its own place and
//! none a Width away, falling off as a `smoothstep` does. Where two reach a color it is a mean of
//! them in which the near one counts for as much more as it is nearer, so the curve goes through
//! every handle however close they stand, and at a great Width runs straight from one to the next.
//!
//! **What a change is**: half a turn of hue either way, and a saturation or a brightness from none
//! to twice what it is. A brightness is held at white, or it would lose its color there.
//!
//! **A gray has no hue**, so where hue is read a color counts by its saturation and brightness, as
//! it does for [`super::colorrange`]. A gray and a black stay as they are whatever is done to the
//! colors about them.
//!
//! The handles are the node's own value, saved and undone as a recorded curve is. Its tick sends
//! them to the shader as a list, so moving one builds nothing. [`Curve`] says what of the node is
//! what, and `ui::curves` draws the graph of any node that has one.

use crate::compile::CompileContext;
use crate::graph::PortType::{VaryingColor, VaryingNumber};
use crate::graph::{Node, NodeId, Point, Value};
use crate::nodes::colorrange::HUED_WGSL;
use crate::nodes::cpu::{CpuDef, CpuNode, TickContext};
use crate::nodes::saturate::{HSV2RGB_WGSL, RGB2HSV_WGSL};
use crate::nodes::{
    Category, Control, FrameOf, InputDef, NodeDef, OptionDef, OptionKind, OutputDef, OutputKind,
    ValueDef, ValueKind,
};

/// The most handles a curve has. Every one is worked out at every pixel.
pub const MOST: usize = 24;

/// Which parts of a node are its curve's, for the graph among its inputs.
#[derive(Debug)]
pub struct Curve {
    /// The picture the curve is over.
    pub picture: &'static str,
    /// The options that say what is read and what is changed.
    pub read: &'static str,
    pub change: &'static str,
    /// The value that holds the handles.
    pub handles: &'static str,
    pub width: &'static str,
}

impl Curve {
    pub fn handles<'a>(&self, node: &'a Node) -> &'a [Point] {
        let held = node.values.get(self.handles).and_then(Value::points);
        held.unwrap_or_default()
    }

    /// What one of the two options says: 0 for hue, 1 for saturation and 2 for brightness.
    pub fn of(node: &Node, option: &str) -> usize {
        let chosen = node.options.get(option).zip(node.def.option(option));
        chosen.map_or(0, |(chosen, def)| def.index_of(chosen).clamp(0, 2) as usize)
    }
}

/// How far the curve is from flat at `at` of what is read, of 0, 1 and 2 as in [`Curve::of`]: the
/// shader's `turn`, for the graph.
pub fn curve(read: usize, at: f32, handles: &[Point], width: f32) -> f32 {
    let (mut sum, mut share, mut flat) = (0.0, 0.0, 1.0);
    for handle in handles.iter().take(MOST) {
        let apart = (at - handle.time).abs();
        let apart = if read == 0 {
            apart.min(1.0 - apart)
        } else {
            apart
        };
        let t = (apart / width.max(1e-3)).clamp(0.0, 1.0);
        let near = 1.0 - t * t * (3.0 - 2.0 * t);
        let weight = near / (1.00001 - near);
        sum += weight * handle.value;
        share += weight;
        flat *= 1.0 - near;
    }
    (1.0 - flat) * sum / f32::max(share, 1e-6)
}

/// A hue, a saturation and a brightness with one of them changed by `by`.
pub fn changed(mut color: [f32; 3], change: usize, by: f32) -> [f32; 3] {
    color[change] = match change {
        0 => (color[0] + 0.5 * by).rem_euclid(1.0),
        _ => (color[change] * (1.0 + by)).clamp(0.0, 1.0),
    };
    color
}

fn body(node: NodeId, ctx: &mut CompileContext<'_>) -> String {
    let picture = ctx.input(node, "input", "uv");
    let width = ctx.input(node, "width", "uv");
    let read = ctx.option_uniform(node, "read");
    let change = ctx.option_uniform(node, "change");
    let handles = ctx.own_list(node, HANDLES);
    format!(
        "    let picture = {picture};
    var color = rgb2hsv(unpremultiply(picture).rgb);
    let at = color[{read}];
    let width = max({width}, 1e-3);
    var sum = 0.0;
    var share = 0.0;
    var level = 1.0;
    for (var i = 0.0; i < {handles}_len(); i += 2.0) {{
        let away = abs(at - {handles}_at(i, 0.0));
        let apart = select(away, min(away, 1.0 - away), {read} == 0);
        let near = 1.0 - smoothstep(0.0, width, apart);
        let weight = near / (1.00001 - near);
        sum += weight * {handles}_at(i + 1.0, 0.0);
        share += weight;
        level *= 1.0 - near;
    }}
    let turn = (1.0 - level) * sum / max(share, 1e-6) * select(1.0, hued(color), {read} == 0);
    if (turn == 0.0) {{
        return picture;
    }}
    if ({change} == 0) {{
        color.x += 0.5 * turn;
    }} else if ({change} == 1) {{
        color.y = saturate(color.y * (1.0 + turn));
    }} else {{
        color.z = min(color.z * (1.0 + turn), max(color.z, 1.0));
    }}
    return vec4f(hsv2rgb(color) * picture.a, picture.a);"
    )
}

pub const HANDLES: &str = "handles";

const PARTS: &[(&str, &str)] = &[
    ("hue", "Hue"),
    ("saturation", "Saturation"),
    ("brightness", "Brightness"),
];

/// One of the two choices, which the graph draws over itself.
const fn part(key: &'static str, label: &'static str) -> OptionDef {
    OptionDef {
        key,
        label,
        default: "hue",
        choices: PARTS,
        kind: OptionKind::Uniform,
        in_region: true,
        ..OptionDef::EMPTY
    }
}

pub static DEF: NodeDef = NodeDef {
    slug: "colorcurves",
    category: Category::Color,
    icon: "🐫",
    label: "Color Curves",
    width: Some(224.0),
    tooltip: "Changes some of the colors in a picture and leaves the rest. The first menu is what \
              a color is told by and the second what is changed. Take a color from a picture with \
              the eyedropper, or double-click the graph, for a handle at that color. Drag it up or \
              down to change the color and sideways to another one. Double-click it or press \
              Delete to take it away. Width is how far each handle reaches.",
    inputs: &[
        InputDef {
            key: "input",
            label: "Input",
            ty: VaryingColor,
            control: Control::None,
        },
        InputDef {
            key: "width",
            label: "Width",
            ty: VaryingNumber,
            control: Control::num(0.15, 0.01, 1.0, 0.01, ""),
        },
    ],
    options: &[part("read", "Read"), part("change", "Change")],
    values: &[ValueDef {
        key: HANDLES,
        label: "",
        kind: ValueKind::Points {
            min: -1.0,
            max: 1.0,
        },
    }],
    curve: Some(&Curve {
        picture: "input",
        read: "read",
        change: "change",
        handles: HANDLES,
        width: "width",
    }),
    wgsl_utils: &[RGB2HSV_WGSL, HSV2RGB_WGSL, HUED_WGSL],
    outputs: &[OutputDef {
        key: "output",
        label: "Color",
        ty: VaryingColor,
        kind: OutputKind::Shader,
        frame: Some(FrameOf::Input("input")),
        wgsl: |node, ctx, _func| body(node, ctx),
        ..OutputDef::EMPTY
    }],
    cpu: Some(CpuDef {
        create: || Box::new(Handles),
        integrates: false,
        live: false,
    }),
    ..NodeDef::EMPTY
};

/// What sends the handles to the shader: the place and the change of each, one after the other.
struct Handles;

impl CpuNode for Handles {
    fn reset(&mut self) {}

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let held = ctx.value(id, HANDLES).and_then(Value::points);
        let pairs = held.unwrap_or_default().iter().take(MOST);
        let flat: Vec<f64> = pairs
            .flat_map(|p| [p.time, p.value].map(f64::from))
            .collect();
        ctx.publish_list(id, HANDLES, flat);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn handle(time: f32, value: f32) -> Point {
        Point { time, value }
    }

    /// A curve goes through each of its handles, a hair's width from another too, is flat past
    /// their reach and never beyond the handles it is between.
    #[test]
    fn a_curve_goes_through_its_handles() {
        assert_eq!(curve(0, 0.4, &[], 0.15), 0.0);
        let handles = [handle(0.3, 1.0), handle(0.35, -0.5), handle(0.8, 0.25)];
        for width in [0.05, 0.15, 1.0] {
            for h in handles {
                let at = curve(1, h.time, &handles, width);
                assert!((at - h.value).abs() < 0.02, "{h:?} at {width}: {at}");
            }
            for i in 0..=100 {
                let at = curve(1, i as f32 / 100.0, &handles, width);
                assert!((-0.5..=1.0).contains(&at), "{at} at {i}");
            }
        }
        assert_eq!(curve(1, 0.6, &handles, 0.15), 0.0);
    }

    /// Hue goes round, and the other two do not.
    #[test]
    fn a_handle_at_red_reaches_over_the_end_of_hue() {
        let red = [handle(0.02, 1.0)];
        assert!(curve(0, 0.97, &red, 0.2) > 0.5);
        assert_eq!(curve(1, 0.97, &red, 0.2), 0.0);
    }

    #[test]
    fn a_change_is_half_a_turn_or_none_to_twice() {
        assert_eq!(changed([0.25, 0.5, 0.5], 0, 1.0), [0.75, 0.5, 0.5]);
        assert_eq!(changed([0.25, 0.5, 0.5], 1, -1.0), [0.25, 0.0, 0.5]);
        assert_eq!(changed([0.25, 0.5, 0.4], 2, 1.0), [0.25, 0.5, 0.8]);
    }
}
