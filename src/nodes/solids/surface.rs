// SPDX-License-Identifier: AGPL-3.0-or-later

//! Surface modifiers: what a solid's skin is — rounder, hollow, a color, rippled, a picture.
//!
//! **Texture** puts a picture on a whole solid; one shape's own is its Color. A solid has a point
//! and no `uv`, so the node makes one, by projecting the point onto the plane of the side it is
//! on, round a cylinder or onto a sphere, and asks its picture input at that `uv`, at the
//! picture's own scale: a picture goes on past its frame, so nothing is fitted. The input is any `VaryingColor`: an Output's `frame` from a
//! video workspace, a camera, a clip, or a whole video chain, which is then computed where the
//! ray lands. It is sampled in the whole of the solid only, so a march pays for it once a
//! pixel. Where it is wired decides whether it sticks: right after a primitive it sees that
//! primitive's own point and moves with it; after a transform it sees the transform's input
//! space, and near the render it is a projector the solid moves through.

use super::{
    SDF, SIDES, TAP_POINTS, color, every_side, fill, num, num_log, out, solid, tap_normal, turn,
};
use crate::graph::PortType::VaryingColor;
use crate::nodes::{Category, Control, Family, InputDef, NodeDef, OptionDef};

pub static ROUND: NodeDef = NodeDef {
    slug: "inflate",
    category: Category::Solid,
    family: Some(Family::Surface),
    icon: "◍",
    label: "Round",
    tooltip: "Grows a solid outward by Radius, rounding every edge and corner by as much. Put it \
              before a Stretch, a Twist or a Displace, after which it grows more in places.",
    inputs: &[
        solid("input", "Solid"),
        num("radius", "Radius", 0.1, 0.0, 2.0, 0.01, "⬓"),
    ],
    outputs: &[out(|node, ctx, _| {
        let inner = ctx.input(node, "input", "p");
        fill(
            node,
            ctx,
            &format!("    let r = {inner};\n    return vec4f(r.x - {{radius}}, r.yzw);"),
        )
    })],
    bounds: Some(|n, ctx| {
        let b = ctx.solid_bounds(n, "input")?;
        let s = ctx.solid_slack(n, "input", "{radius}")?;
        ctx.uniform_fill(n, &format!("sd_bounds_grow({b}, {{radius}} * {s})"))
    }),
    wgsl_utils: &[SDF],
    ..NodeDef::EMPTY
};

pub static SHELL: NodeDef = NodeDef {
    slug: "shell",
    category: Category::Solid,
    family: Some(Family::Surface),
    icon: "🥚",
    label: "Shell",
    tooltip: "Hollows a solid into a skin Thickness thick, thicker in places after a Stretch, a \
              Twist or a Displace. Cut it open with Subtract to see in.",
    inputs: &[
        solid("input", "Solid"),
        num("thickness", "Thickness", 0.1, 0.005, 2.0, 0.005, "⬓"),
    ],
    outputs: &[out(|node, ctx, _| {
        let inner = ctx.input(node, "input", "p");
        fill(
            node,
            ctx,
            &format!(
                "    let r = {inner};\n    return vec4f(abs(r.x) - {{thickness}} * 0.5, r.yzw);"
            ),
        )
    })],
    bounds: Some(|n, ctx| {
        let b = ctx.solid_bounds(n, "input")?;
        let s = ctx.solid_slack(n, "input", "{thickness} * 0.5")?;
        ctx.uniform_fill(
            n,
            &format!("sd_bounds_grow({b}, {{thickness}} * 0.5 * {s})"),
        )
    }),
    wgsl_utils: &[SDF],
    ..NodeDef::EMPTY
};

pub static PAINT: NodeDef = NodeDef {
    slug: "paint",
    category: Category::Solid,
    family: Some(Family::Surface),
    icon: "🪣",
    label: "Paint",
    tooltip: "Gives a whole solid one color. Emit makes it shine by itself, in the dark and in \
              shadow too, and whiter the stronger it is. A gear or a sound in it makes it pulse. It \
              lights nothing round it: a Bloom after the render spreads its light.",
    inputs: &[
        solid("input", "Solid"),
        color("color", "Color", "#e8e2d6ff"),
        num("emit", "Emit", 0.0, 0.0, 4.0, 0.001, ""),
    ],
    outputs: &[out(|node, ctx, _| {
        let inner = ctx.input(node, "input", "p");
        if !ctx.solid_color() {
            return format!("    return {inner};");
        }
        fill(
            node,
            ctx,
            // What a color has over 1 is light given off (`Render 3D`), in the color's own hue.
            &format!(
                "    let r = {inner};
    let c = {{color}}.rgb;
    let most = max(max(c.r, c.g), max(c.b, 1.0e-4));
    return vec4f(r.x, c * (1.0 + max({{emit}}, 0.0) / most));"
            ),
        )
    })],
    bounds: Some(|n, ctx| ctx.solid_bounds(n, "input")),
    wgsl_utils: &[SDF],
    ..NodeDef::EMPTY
};

pub static DISPLACE: NodeDef = NodeDef {
    slug: "displace",
    category: Category::Solid,
    family: Some(Family::Heavy),
    icon: "🚚",
    label: "Displace",
    tooltip: "Ripples a solid's surface in and out by Amount. The ripple is in space, not on the \
              solid, so a flat face lying where it is still stays flat: Frequency moves it. Cable a gear's Cycles into Phase to \
              set it moving. The more it ripples, the slower the march creeps up on it.",
    inputs: &[
        solid("input", "Solid"),
        num("amount", "Amount", 0.08, 0.0, 1.0, 0.001, "⬓"),
        num("frequency", "Frequency", 5.0, 0.1, 30.0, 0.01, "/⬓"),
        turn("phase", "Phase", 0.0, 0.0, 1.0, 0.001),
    ],
    outputs: &[out(|node, ctx, _| {
        let inner = ctx.input(node, "input", "p");
        fill(
            node,
            ctx,
            &format!(
                "    let r = {inner};
    let f = {{frequency}};
    let a = {{amount}};
    // The surface moves by Amount at most, so far off that is all there is to take away, and the
    // ripple is not asked. Near, its slope never passes one.
    let far = r.x - abs(a);
    if (far > 2.0 * abs(a)) {{ return vec4f(far, r.yzw); }}
    let t = {{phase}} * 6.2831853;
    let n = sin(f * p.x + t) * sin(f * p.y + t * 2.0) * sin(f * p.z - t);
    return vec4f(max((r.x + a * n) / (1.0 + abs(a) * f), far), r.yzw);"
            ),
        )
    })],
    bounds: Some(|n, ctx| {
        let b = ctx.solid_bounds(n, "input")?;
        let s = ctx.solid_slack(n, "input", "abs({amount})")?;
        ctx.uniform_fill(n, &format!("sd_bounds_grow({b}, abs({{amount}}) * {s})"))
    }),
    slack: Some(|n, ctx| ctx.uniform_fill(n, "1.0 + abs({amount}) * {frequency}")),
    wgsl_utils: &[SDF],
    ..NodeDef::EMPTY
};

pub static TEXTURE: NodeDef = NodeDef {
    slug: "surfacetexture",
    category: Category::Solid,
    family: Some(Family::Surface),
    icon: "🧶",
    label: "Texture",
    tooltip: "Puts a picture on everything built so far, at the picture's own size: on All Sides, \
              on one side alone, Around the up axis, or on a Sphere. Scale is how big it is on \
              the surface. For one shape alone, plug the picture into its Color.",
    inputs: &[
        solid("input", "Solid"),
        InputDef {
            key: "picture",
            label: "Picture",
            ty: VaryingColor,
            control: Control::None,
        },
        num_log("scale", "Scale", 1.0, 0.05, 20.0, 0.01, "⬓"),
        num("offsetX", "Offset X", 0.0, -10.0, 10.0, 0.01, "⬓"),
        num("offsetY", "Offset Y", 0.0, -10.0, 10.0, 0.01, "⬓"),
        num("mix", "Mix", 1.0, 0.0, 1.0, 0.01, ""),
    ],
    options: &[OptionDef {
        key: "projection",
        label: "Projection",
        default: "all",
        choices: &[
            ("all", "All Sides"),
            ("front", "Front"),
            ("back", "Back"),
            ("left", "Left"),
            ("right", "Right"),
            ("top", "Top"),
            ("bottom", "Bottom"),
            ("around", "Around"),
            ("sphere", "Sphere"),
        ],
        ..OptionDef::EMPTY
    }],
    outputs: &[out(|node, ctx, _| {
        let inner = ctx.input(node, "input", "p");
        if !ctx.solid_color() {
            return format!("    return {inner};");
        }
        let projection = ctx.option(node, "projection").to_string();
        let read = |ctx: &mut crate::compile::CompileContext, uv: &str| {
            ctx.input(node, "picture", &format!("({uv}) / s + o"))
        };
        // Round an axis or a center the picture goes everywhere, and no normal is wanted.
        let wrapped = match projection.as_str() {
            "around" => Some("vec2f(atan2(p.x, p.z) / PI * (16.0 / 9.0) * s, p.y)"),
            "sphere" => Some(
                "vec2f(atan2(p.x, p.z) / PI * (16.0 / 9.0), asin(clamp(normalize(p).y, -1.0, 1.0)) / (PI * 0.5))",
            ),
            _ => None,
        };
        let painted = if let Some(uv) = wrapped {
            format!("    let c = {};\n    let on = 1.0;\n", read(ctx, uv))
        } else {
            let taps =
                TAP_POINTS.map(|at| format!("{}.x", ctx.solid_input(node, "input", at, false)));
            let normal = tap_normal(&taps);
            // One side alone is where the surface faces it, fading out as it turns away.
            let side = match projection.as_str() {
                "front" => Some(("z", "n.z")),
                "back" => Some(("z", "-n.z")),
                "left" => Some(("x", "-n.x")),
                "right" => Some(("x", "n.x")),
                "top" => Some(("y", "n.y")),
                "bottom" => Some(("y", "-n.y")),
                _ => None,
            };
            let sides = if let Some((axis, facing)) = side {
                format!(
                    "    let on = smoothstep(0.1, 0.3, {facing});
    var c = vec4f(0.0);
    if (on > 0.0) {{ c = {}; }}
",
                    read(ctx, &format!("sd_side_{axis}(q, n.{axis})"))
                )
            } else {
                let sides = every_side(|uv| read(ctx, uv));
                format!("{sides}    let on = 1.0;\n")
            };
            format!("{normal}    let q = p;\n{sides}")
        };
        fill(
            node,
            ctx,
            &format!(
                "    let r = {inner};
    let s = max({{scale}}, 1.0e-4);
    let o = vec2f({{offsetX}}, {{offsetY}});
{painted}    let ink = unpremultiply(c);
    return vec4f(r.x, mix(r.yzw, ink.rgb, ink.a * on * {{mix}}));"
            ),
        )
    })],
    bounds: Some(|n, ctx| ctx.solid_bounds(n, "input")),
    wgsl_utils: &[SDF, SIDES],
    ..NodeDef::EMPTY
};
