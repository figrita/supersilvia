// SPDX-License-Identifier: AGPL-3.0-or-later

//! The colors of a picture that are inside a band of hue, a band of saturation and a band of
//! brightness, and nothing of the rest.
//!
//! **A band is a middle and a Q**, as one of an audio analyzer's is: the higher the Q, the nearer
//! a color has to be. At a Q of 1 a band reaches from any middle to either end of its graph, so it
//! takes in everything and the other two decide. Past its reach a band fades over Softness, which
//! is a share of that reach: a narrow band stays narrow however soft it is.
//!
//! **Hue goes round**, so a band at red has both ends of the graph in it. A gray has no hue and is
//! as far from every hue as one can be, and a color that is nearly one is nearly as far: what noise
//! there is in a black sky is no color to keep.
//!
//! **The Color has no value of its own.** Its swatch is the color the three middles make, a color
//! picked is written to the three, and one cabled in is where every band is that has no cable of
//! its own. So the rows are one thing said twice and cannot differ.
//!
//! What is kept is the premultiplied picture times the mask: a pixel half kept is half as opaque.
//! Nothing outside `nodes/` knows this node by name. [`Bands`] says which of its numbers are bands,
//! and `ui::bands` draws the rows of any node that has them.

use crate::compile::CompileContext;
use crate::graph::PortType::{UniformColor, VaryingColor, VaryingNumber};
use crate::graph::{ControlValue, Node, NodeId};
use crate::nodes::saturate::RGB2HSV_WGSL;
use crate::nodes::{
    Category, Control, FrameOf, InputDef, NodeDef, OptionDef, OptionKind, OutputDef, OutputKind,
    decompose,
};

/// The ends of a Q. At the least, a band takes in everything.
pub const Q_MIN: f32 = 1.0;
pub const Q_MAX: f32 = 16.0;

/// The three numbers a node keeps colors by, for the graphs its rows are.
#[derive(Debug)]
pub struct Bands {
    /// The picture the graphs are of.
    pub picture: &'static str,
    /// The color input whose swatch is where the three middles are.
    pub color: &'static str,
    /// The middle and the Q of the band of hue, of saturation and of brightness.
    pub graphs: [[&'static str; 2]; 3],
    pub softness: &'static str,
}

impl Bands {
    /// Which of the three graphs the number `key` is the middle of.
    pub fn graph(&self, key: &str) -> Option<usize> {
        self.graphs.iter().position(|[middle, _]| *middle == key)
    }

    /// What puts the three middles on `color`. A gray leaves the hue where it is and black the
    /// saturation too, since they have none.
    pub fn put(&self, node: &Node, color: [f32; 3]) -> Vec<(&'static str, ControlValue)> {
        let to = hsv(color);
        let none = [to[1] <= 0.0 || to[2] <= 0.0, to[2] <= 0.0, false];
        let each = self.graphs.iter().zip(to).zip(none);
        each.map(|(([middle, _], to), none)| {
            node.fitted(middle, if none { node.number(middle) } else { to })
        })
        .collect()
    }
}

/// How much of `value` the band about `middle` keeps, on the graph `of` the three: the shader's
/// `share`, for the graph.
pub fn share(of: usize, value: f32, middle: f32, q: f32, softness: f32) -> f32 {
    let (apart, far) = if of == 0 {
        let round = value - middle + 0.5;
        ((round - round.floor() - 0.5).abs(), 0.5)
    } else {
        ((value - middle).abs(), 1.0)
    };
    let reach = far / q.max(Q_MIN);
    let past = (apart - reach) / (reach * softness.max(1e-3));
    let t = past.clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// Hue, saturation and brightness of a color, each 0 to 1.
pub fn hsv([r, g, b]: [f32; 3]) -> [f32; 3] {
    let [hue, ..] = decompose::hsl([r, g, b, 1.0]);
    let most = r.max(g).max(b);
    let saturation = (most - r.min(g).min(b)) / most.max(1e-6);
    [hue, saturation, most].map(|v| v.clamp(0.0, 1.0))
}

/// The color of a hue, a saturation and a brightness: [`hsv`] undone.
pub fn rgb([hue, saturation, brightness]: [f32; 3]) -> [f32; 3] {
    [1.0, 2.0 / 3.0, 1.0 / 3.0].map(|turn: f32| {
        let pure = ((hue + turn).rem_euclid(1.0) * 6.0 - 3.0).abs() - 1.0;
        brightness * (1.0 + (pure.clamp(0.0, 1.0) - 1.0) * saturation)
    })
}

/// How much of a hue a color has, 0 for a gray and for black, from its hue, saturation and
/// brightness.
pub const HUED_WGSL: &str = "fn hued(c: vec3f) -> f32 {
    return saturate(c.y * c.z * 10.0);
}";

const INSIDE: &str = "inside";

/// `picture`, and `mask`: how much of it is kept.
fn kept(node: NodeId, ctx: &mut CompileContext<'_>) -> String {
    let picture = ctx.input(node, "input", "uv");
    let cabled = ctx.connected(node, "keyColor");
    let color = if cabled {
        let color = ctx.input(node, "keyColor", "uv");
        format!("    let color = rgb2hsv(unpremultiply({color}).rgb);\n")
    } else {
        String::new()
    };
    let mut middle = |key, of| {
        if cabled && !ctx.connected(node, key) {
            format!("color.{of}")
        } else {
            ctx.input(node, key, "uv")
        }
    };
    let [hue, saturation, brightness] = [
        middle("hue", "x"),
        middle("saturation", "y"),
        middle("brightness", "z"),
    ];
    let [of_hue, of_saturation, of_brightness] =
        ["hueQ", "saturationQ", "brightnessQ"].map(|key| ctx.input(node, key, "uv"));
    let softness = ctx.input(node, "softness", "uv");
    let keep = ctx.option_uniform(node, "keep");
    format!(
        "    let picture = {picture};
    let seen = rgb2hsv(unpremultiply(picture).rgb);
{color}    let round = abs(fract(seen.x - ({hue}) + 0.5) - 0.5);
    let along = abs(saturate(seen.yz) - saturate(vec2f({saturation}, {brightness})));
    let apart = vec3f(mix(0.5, round, hued(seen)), along);
    let reach = vec3f(0.5, 1.0, 1.0) / max(vec3f({of_hue}, {of_saturation}, {of_brightness}), vec3f(1.0));
    let share = 1.0 - smoothstep(reach, reach * (1.0 + max({softness}, 1e-3)), apart);
    let inside = min(share.x, min(share.y, share.z));
    let mask = select(inside, 1.0 - inside, {keep} == 1);
"
    )
}

const fn number(key: &'static str, label: &'static str, control: Control) -> InputDef {
    InputDef {
        key,
        label,
        ty: VaryingNumber,
        control,
    }
}

const fn q(key: &'static str, label: &'static str, default: f32) -> InputDef {
    number(
        key,
        label,
        Control::num_log(default, Q_MIN, Q_MAX, 0.01, ""),
    )
}

pub static DEF: NodeDef = NodeDef {
    slug: "colorrange",
    category: Category::Color,
    icon: "🍒",
    label: "Color Range",
    width: Some(224.0),
    tooltip: "Keeps some of the colors in a picture and makes the rest clear. Take a color from a \
              picture with the eyedropper, or drag the dot in a graph: sideways to the hue, the \
              saturation or the brightness to keep, up for only what is close to it and down for \
              more. At the bottom a graph takes in everything. Softness fades the edges, and Keep \
              turns it round.",
    inputs: &[
        InputDef {
            key: "input",
            label: "Input",
            ty: VaryingColor,
            control: Control::None,
        },
        InputDef {
            key: "keyColor",
            label: "Color",
            ty: UniformColor,
            control: Control::None,
        },
        number("hue", "Hue", Control::turn(0.06, 0.0, 1.0, 0.001)),
        number(
            "saturation",
            "Saturation",
            Control::num(0.85, 0.0, 1.0, 0.001, ""),
        ),
        number(
            "brightness",
            "Brightness",
            Control::num(0.85, 0.0, 1.0, 0.001, ""),
        ),
        number(
            "softness",
            "Softness",
            Control::num(0.5, 0.0, 1.0, 0.01, ""),
        ),
    ],
    // Strong reds, oranges and yellows that are not dark: fire, a sunset, and not a face.
    hidden: &[
        q("hueQ", "Hue Q", 5.0),
        q("saturationQ", "Saturation Q", 3.5),
        q("brightnessQ", "Brightness Q", 2.0),
    ],
    bands: Some(&Bands {
        picture: "input",
        color: "keyColor",
        graphs: [
            ["hue", "hueQ"],
            ["saturation", "saturationQ"],
            ["brightness", "brightnessQ"],
        ],
        softness: "softness",
    }),
    options: &[OptionDef {
        key: "keep",
        label: "Keep",
        default: INSIDE,
        choices: &[(INSIDE, "Inside"), ("outside", "Outside")],
        kind: OptionKind::Uniform,
        switch: true,
        ..OptionDef::EMPTY
    }],
    wgsl_utils: &[RGB2HSV_WGSL, HUED_WGSL],
    outputs: &[
        OutputDef {
            key: "color",
            label: "Color",
            ty: VaryingColor,
            kind: OutputKind::Shader,
            frame: Some(FrameOf::Input("input")),
            wgsl: |node, ctx, _func| kept(node, ctx) + "    return picture * mask;",
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "mask",
            label: "Mask",
            ty: VaryingNumber,
            kind: OutputKind::Shader,
            range: Some("[0, 1]"),
            frame: Some(FrameOf::Input("input")),
            wgsl: |node, ctx, _func| kept(node, ctx) + "    return mask;",
            ..OutputDef::EMPTY
        },
    ],
    ..NodeDef::EMPTY
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_color_comes_back_from_its_hue_saturation_and_brightness() {
        for color in [[1.0, 0.4, 0.05], [0.2, 0.9, 0.5], [0.1, 0.1, 0.8], [0.3; 3]] {
            let back = rgb(hsv(color));
            let near = color.iter().zip(back).all(|(a, b)| (a - b).abs() < 1e-5);
            assert!(near, "{color:?} came back as {back:?}");
        }
        assert_eq!(hsv([0.5, 0.25, 0.25]), [0.0, 0.5, 0.5]);
    }

    /// At the least Q nothing is out of any band, wherever its middle is.
    #[test]
    fn the_least_q_keeps_everything() {
        for of in 0..3 {
            for middle in [0.0, 0.3, 1.0] {
                for value in [0.0, 0.25, 0.5, 0.8, 1.0] {
                    let kept = share(of, value, middle, Q_MIN, 0.5);
                    assert!(kept > 0.999, "{of}: {value} of {middle} is {kept}");
                }
            }
        }
    }

    /// A hue of 0.95 is a tenth from one of 0.05. A saturation of 0.95 is nine tenths from it.
    #[test]
    fn hue_goes_round_and_the_others_do_not() {
        assert_eq!(share(0, 0.95, 0.05, 4.0, 0.0), 1.0);
        assert_eq!(share(0, 0.55, 0.05, 4.0, 0.0), 0.0);
        assert_eq!(share(1, 0.95, 0.05, 4.0, 0.0), 0.0);
    }

    /// A band of 0.25 to each side with a softness of a half fades over the next 0.125, and is a
    /// half in the middle of that.
    #[test]
    fn past_its_reach_a_band_fades_over_its_softness() {
        let at = |value| share(1, value, 0.0, 4.0, 0.5);
        assert_eq!(at(0.25), 1.0);
        assert!((at(0.3125) - 0.5).abs() < 1e-5);
        assert_eq!(at(0.375), 0.0);
    }
}
