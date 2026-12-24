// SPDX-License-Identifier: AGPL-3.0-or-later

//! Color Adjust: a picture's light and its colors set right, in one node.
//!
//! Ten numbers, each 0 on a new node, and at 0 each of them is the identity to the last bit or
//! two, for a color past white too. They are worked out in one order whatever order they are
//! turned in: the light there is, the tones, the contrast, the color.
//!
//! **Exposure, Temperature and Tint are gains on linear light**, which is what a lens and a lamp
//! do. The transfer curve is a power, so a gain on the light is a gain on the channel as it is
//! stored, and nothing is decoded. **The tones and the contrast work on the channels as they are
//! stored**, which is near to how light a thing looks, so the middle of a slider is the middle to
//! the eye.
//!
//! What every step keeps to, which `tests/gpu_adjust.rs` holds:
//!
//! - **A gray ramp always rises**, whatever the ten are at.
//! - **No hue is bent** but by Temperature and Tint. A curve is not applied to each channel, which
//!   turns orange into yellow. The lightest channel and the darkest go through it, and the one
//!   between them stays as far between them as it was; or all three are scaled by what became of
//!   the lightest.
//! - **What is in 0 to 1 stays there**, with no clip at the top: what a gain lifts over white is
//!   bent under it, so two bright things that differ go on differing.
//! - **It looks at one texel**, and no curve is steep near white. A curve that is draws a ring
//!   round the sun, where one channel is full and the others go on rising.
//!
//! It shares nothing with the nodes that do one of these each. `contrast` and `levels` map every
//! channel by itself and clip it, `saturate` stops at a full saturation, and a patch may want
//! exactly that; five of them in a row is what this one is instead of.
//!
//! All of it is nonlinear in the channels, so the picture goes in through the prelude's
//! `unpremultiply` and comes back through `premultiply` at its own alpha.

use crate::graph::PortType::{VaryingColor, VaryingNumber};
use crate::nodes::{
    Category, Control, FrameOf, Group, InputDef, NodeDef, OptionDef, OptionKind, OutputDef,
    OutputKind,
};

const LIGHT: OptionDef = OptionDef::heading("light", "Light", true, OptionKind::Presentation);
const COLOR: OptionDef = OptionDef::heading("color", "Color", true, OptionKind::Presentation);

const STEPS: &str = "// A value a gain of `most` has lifted, brought under white: straight up to a knee, then bent so
// that `most` is white. What was over white before the gain stays over it.
fn adjust_rolled(v: f32, most: f32, least: f32) -> f32 {
    if (most <= 1.0) { return v; }
    if (v > most) { return 1.0 + v - most; }
    let knee = max(least, 2.5 - 1.5 * most);
    let over = max(v - knee, 0.0);
    let bend = 1.0 / max(1.0 - knee, 1e-6) - 1.0 / max(most - knee, 1e-6);
    return v - over + over / (1.0 + over * bend);
}
// A color whose darkest channel becomes `low` and whose lightest `high`, the third as far between
// them as it was.
fn adjust_between(c: vec3f, low: f32, high: f32) -> vec3f {
    let lo = min(c.r, min(c.g, c.b));
    let hi = max(c.r, max(c.g, c.b));
    return low + (c - lo) * ((high - low) / max(hi - lo, 1e-5));
}
// Exposure in stops, and the balance of the light with a gray as light as it was.
fn adjust_light(c: vec3f, exposure: f32, temperature: f32, tint: f32) -> vec3f {
    let stops = temperature * vec3f(0.30, 0.02, -0.55) + tint * vec3f(0.14, -0.26, 0.14);
    let balance = exp2(stops / 2.2);
    let gain = balance * exp2(exposure / 2.2) / dot(balance, vec3f(0.2126, 0.7152, 0.0722));
    let lit = c * gain;
    let most = max(gain.r, max(gain.g, gain.b));
    return adjust_between(
        lit,
        adjust_rolled(min(lit.r, min(lit.g, lit.b)), most, 0.6),
        adjust_rolled(max(lit.r, max(lit.g, lit.b)), most, 0.6),
    );
}
// The tones, by the lightest channel, each of them the most at its own end of the ramp.
fn adjust_tones(c: vec3f, highlights: f32, shadows: f32, whites: f32, blacks: f32) -> vec3f {
    let was = max(c.r, max(c.g, c.b));
    var t = was * exp2(shadows * 1.2 * pow(1.0 - saturate(was), 3.0));
    if (highlights < 0.0) {
        t += highlights * 0.15 * smoothstep(0.2, 0.9, t);
    } else {
        t = 1.0 - (1.0 - t) * exp2(-highlights * pow(saturate(t), 3.0));
    }
    let top = saturate(t);
    if (whites < 0.0) {
        t += whites * 0.2 * top * top * top;
    } else {
        t = adjust_rolled(t + whites * 0.3 * top * top, 1.0 + whites * 0.3, 0.75);
    }
    // Blacks up is a light over all of the picture, the most where it is dark.
    let foot = blacks * 0.13 * pow(1.0 - saturate(t), 3.0);
    if (foot < 0.0) { t = max(t + foot, min(t, 0.0)); }
    return c * select(1.0, t / max(was, 1e-5), was > 1e-5) + max(foot, 0.0);
}
fn adjust_curve(v: f32, contrast: f32) -> f32 {
    let x = saturate(v);
    let bend = select(0.4 * (x - 0.5), 0.8 * x * (1.0 - x) * (2.0 * x - 1.0), contrast > 0.0);
    return v + contrast * bend;
}
// Contrast about the middle. Up, half of it is in the light alone: all of it in the channels makes
// every color stronger, and skin orange.
fn adjust_contrast(c: vec3f, contrast: f32) -> vec3f {
    let lo = min(c.r, min(c.g, c.b));
    let hi = max(c.r, max(c.g, c.b));
    let high = adjust_curve(hi, contrast);
    let channels = adjust_between(c, adjust_curve(lo, contrast), high);
    let light = c * select(1.0, high / max(hi, 1e-5), hi > 1e-5);
    return mix(channels, light, select(0.0, 0.5, contrast > 0.0));
}
// More color as more dye makes it, the lightest channel held, and less of it toward the gray that
// is as light. A strong color is given the least, so none is ever full.
fn adjust_color(c: vec3f, amount: f32, vibrance: f32) -> vec3f {
    let hi = max(c.r, max(c.g, c.b));
    let apart = hi - min(c.r, min(c.g, c.b));
    let had = apart / max(hi, 1e-5);
    // 1 from red to yellow, where skin is, and 0 from green round to magenta.
    let warm = saturate((c.r - c.b) / max(apart, 1e-5));
    var more = 1.0 + max(vibrance, 0.0) * (1.0 - had) * (1.0 - 0.6 * warm);
    more *= 1.0 + max(amount, 0.0) * (1.0 - had * more);
    let dyed = hi - (hi - c) * more;
    let less = (1.0 + min(amount, 0.0)) * (1.0 + min(vibrance, 0.0) * (0.4 + 0.3 * had));
    let gray = dot(dyed, vec3f(0.2126, 0.7152, 0.0722));
    return gray + (dyed - gray) * less;
}";

/// One of the numbers that go either way from 0.
const fn either(key: &'static str, label: &'static str) -> InputDef {
    InputDef {
        key,
        label,
        ty: VaryingNumber,
        control: Control::num(0.0, -1.0, 1.0, 0.01, ""),
    }
}

pub static DEF: NodeDef = NodeDef {
    slug: "coloradjust",
    category: Category::Color,
    icon: "🎓",
    label: "Color Adjust",
    tooltip: "Sets a picture right: how light it is, its bright and its dark parts, how warm it is \
              and how colorful. Every number is 0 where it changes nothing. Exposure is in stops, \
              each twice the light. For the look in a .cube file, add a Color Look after it.",
    inputs: &[
        InputDef {
            key: "input",
            label: "Input",
            ty: VaryingColor,
            control: Control::None,
        },
        InputDef {
            key: "exposure",
            label: "Exposure",
            ty: VaryingNumber,
            control: Control::num(0.0, -4.0, 4.0, 0.01, ""),
        },
        either("contrast", "Contrast"),
        either("highlights", "Highlights"),
        either("shadows", "Shadows"),
        either("whites", "Whites"),
        either("blacks", "Blacks"),
        either("temperature", "Temperature"),
        either("tint", "Tint"),
        either("saturation", "Saturation"),
        either("vibrance", "Vibrance"),
    ],
    outputs: &[OutputDef {
        key: "output",
        label: "Output",
        ty: VaryingColor,
        kind: OutputKind::Shader,
        frame: Some(FrameOf::Input("input")),
        wgsl: |node, ctx, _func| {
            let input = ctx.input(node, "input", "uv");
            let exposure = ctx.input(node, "exposure", "uv");
            // Past its ends a tone's curve would turn back on itself, so a cable stops at them.
            let mut held = |key| format!("clamp({}, -1.0, 1.0)", ctx.input(node, key, "uv"));
            let [contrast, highlights, shadows, whites, blacks] =
                ["contrast", "highlights", "shadows", "whites", "blacks"].map(&mut held);
            let [temperature, tint, saturation, vibrance] =
                ["temperature", "tint", "saturation", "vibrance"].map(&mut held);
            format!(
                "    let color = unpremultiply({input});
    let exposure = clamp({exposure}, -16.0, 16.0);
    var c = adjust_light(color.rgb, exposure, {temperature}, {tint});
    c = adjust_tones(c, {highlights}, {shadows}, {whites}, {blacks});
    c = adjust_contrast(c, {contrast});
    c = adjust_color(c, {saturation}, {vibrance});
    return premultiply(vec4f(c, color.a));"
            )
        },
        ..OutputDef::EMPTY
    }],
    wgsl_utils: &[STEPS],
    options: &[LIGHT, COLOR],
    row_headings: &[LIGHT.key, COLOR.key],
    groups: &[
        Group {
            heading: LIGHT.key,
            rows: &[
                "exposure",
                "contrast",
                "highlights",
                "shadows",
                "whites",
                "blacks",
            ],
        },
        Group {
            heading: COLOR.key,
            rows: &["temperature", "tint", "saturation", "vibrance"],
        },
    ],
    ..NodeDef::EMPTY
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::decompose;

    /// A gray as light as a color is the gray the Luminosity node reads it as.
    #[test]
    fn the_light_of_a_color_is_the_luminosity_nodes() {
        let luminosity = decompose::find("luminosity").expect("it is in the table");
        let weights = luminosity.wgsl.strip_prefix("dot(color.rgb, ");
        let weights = weights.and_then(|rest| rest.strip_suffix(')')).unwrap();
        assert_eq!(STEPS.matches(weights).count(), 2);
    }
}
