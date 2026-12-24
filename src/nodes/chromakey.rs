// SPDX-License-Identifier: AGPL-3.0-or-later

//! A color keyed out of a picture, and the key published beside the composite.
//!
//! **A soft edge is a share of the person and a share of the screen.** Motion, hair and the lens
//! make pixels that are both, `a·person + (1 − a)·screen`. The node works out `a`, takes the
//! screen's share out, and lays what is left over the background at `a`. Cut at one hard line
//! instead, such an edge loses its thin half and carries the screen's color in the other.
//!
//! **The screen's color is read near by.** A screen is darker in its corners and duller in a
//! shadow, and the wrong green taken out leaves a dark or a green rim. The picture is read at
//! the fragment and at eight places around it, a tenth of the frame's height away, and each
//! reading counts by how close it is to the Key Color. Their mean is the screen's color here.
//! Where none of them is the screen, inside a person, it is the Key Color.
//!
//! **A reading around the fragment that is alone is not taken at its word.** Inside a person one
//! may land on their own soft edge and be half a screen, and so weak a green makes a dark green
//! pocket a part of the screen, in a line down it. The Key Color outweighs such a one, and counts for
//! nothing where another agrees with it or the fragment is the screen itself, as in the gap between
//! an arm and a side. The price is a soft edge before a screen much duller than the Key Color, which
//! holds its cover a little longer. The screen's own color as the Key Color has none of that.
//!
//! **A distance is a share of the screen color's own strength.** Both colors go to YCbCr, and
//! the length between their Cb/Cr pairs is divided by the length of the screen's own pair, so 0
//! is the screen and 1 is as far from it as gray is. A pure green, a camera's green and a dull
//! green are then the same distance from a person, and one Threshold and Softness fit all three.
//! A fifth of the luminance difference is added as it is. The part of the difference that points
//! on past the screen in its own hue is left out, since more light makes its chroma longer and
//! leaves its direction alone. A gray Key Color has no chroma to measure by, so the strength is
//! held to 0.1 at the least, and the hue is as short as the key is gray.
//!
//! **A green or a blue screen is also measured by its lead**, which is how far its channel is
//! above a limit made of the other two: halfway between their mean and the larger of them. The
//! lead mixes as the light does, so half a person before a screen has half the screen's lead,
//! whatever the person's color is. A fragment is as far from the screen as the larger of the two
//! measures says, so a lime or a teal shirt, which has a lead of its own, is kept by its hue.
//!
//! Threshold is the distance from which on a color is kept whole. Softness is how much of the
//! way there the edge takes, as a straight line, because the share is one. Its width is floored,
//! because a cable can drive it to zero.
//!
//! **Spill Suppression works on all that is kept.** The light a screen throws on a person lies
//! on skin and cloth the key keeps in full, so it does not ask the key. What lead is left is
//! light of the screen's color, and as much of the Key Color is taken off as makes the lead: what is
//! read near by may be a weak green, which would take the light out with the spill. A limit of the
//! mean alone turns yellow to orange, and of the larger channel alone leaves a green rim on skin. A
//! red or a gray key has no lead and takes nothing.
//!
//! It is `Category::Effect`, not `Color`, by the test in [nodes.md]: it reads the picture
//! somewhere other than under the fragment.
//!
//! `mask` is the key, 1 where the picture is kept and 0 where the background shows through,
//! which is what a `mask` means here: it drives Mix, Layer Blend or anything else that takes
//! coverage, so the node does not have to be the one that stacks. The Background is clear until
//! one is chosen or cabled, so what is under the picture shows through the hole.
//!
//! [nodes.md]: ../../../docs/nodes.md
//!
//! **The key reads the picture's own color, and what it keeps goes over the background.** A
//! picture is premultiplied, so its color is unpremultiplied before it is measured. A reading
//! around the fragment counts by its alpha, so nothing beside a picture is no screen. What is
//! kept is premultiplied by the key already, since the screen's share is taken out of a sum; it
//! is scaled by the picture's alpha and laid over the background by Porter–Duff over,
//! `kept + bg·(1 − kept.a)`.

use crate::graph::PortType::{VaryingColor, VaryingNumber};
use crate::nodes::macros::node;
use crate::nodes::{Category, Control, InputDef, NodeDef, OutputDef, OutputKind};

/// Luminance, Cb and Cr of a color.
const YCC_WGSL: &str = "fn screen_ycc(c: vec3f) -> vec3f {
    let y = dot(c, vec3f(0.299, 0.587, 0.114));
    return vec3f(y, 0.564 * (c.b - y), 0.713 * (c.r - y));
}";

/// How far a color is from a screen's, where 1 is about as far as gray is. 0.1 is the weakest
/// screen it is measured by.
const APART_WGSL: &str = "fn screen_apart(c: vec3f, screen: vec3f) -> f32 {
    let own = screen_ycc(screen);
    let apart = screen_ycc(c) - own;
    let strength = max(length(own.yz), 0.1);
    let hue = own.yz / strength;
    let past = max(dot(apart.yz, hue), 0.0);
    return length(apart.yz - hue * past) / strength + abs(apart.x) * 0.2;
}";

/// How far a color's green, or its blue, is above the limit the other two set.
const LEAD_WGSL: &str = "fn screen_lead(c: vec3f, blue: bool) -> f32 {
    let s = select(c.grb, c.brg, blue);
    return s.x - max(s.y, s.z) * 0.5 - (s.y + s.z) * 0.25;
}";

node! {
    /// Everything near a key color replaced by a background, with the key published beside it.
    DEF,
    slug: "chromakey",
    icon: "🔑",
    label: "Chroma Key",
    category: Effect,
    tooltip: "Cuts a green or a blue screen, or any other color, out of the picture. Pick the \
              screen's color as Key Color. Threshold is how far from it a color has to be to \
              stay whole, Softness is how much of the way there the edge fades over, and Spill \
              Suppression takes the screen's light off what stays. Background fills the hole. \
              Its mask is 1 where the picture stays. It is nine samples of everything upstream.",
    width: 216.0,
    frame: "input",
    inputs: [
        VaryingColor "input" "Input" at "uv + offset" = Control::None,
        VaryingColor "keyColor" "Key Color" = Control::color("#38b048ff"),
        VaryingNumber "threshold" "Threshold" = Control::num(0.75, 0.0, 1.0, 0.01, ""),
        VaryingNumber "softness" "Softness" = Control::num(0.9, 0.0, 1.0, 0.01, ""),
        VaryingNumber "spill" "Spill Suppression" = Control::num(1.0, 0.0, 1.0, 0.01, ""),
        VaryingColor "background" "Background" = Control::color("#00000000"),
    ],
    wgsl_utils: [YCC_WGSL, APART_WGSL, LEAD_WGSL],
    // The last reading is the fragment's own, and no two of the others cross an upright or a level
    // edge at once. The Key Color weighs eight times a reading around it that is alone, and next to
    // nothing where the rest add a third to the heaviest. `pure` is 0 for a key that is neither
    // green nor blue.
    wgsl_common: "    let key = unpremultiply({keyColor}).rgb;
    let reach = max({threshold}, 1e-4);
    var picture = vec4f(0.0);
    var around = vec4f(0.0);
    var most = 0.0;
    for (var i = 0; i < 9; i++) {
        let turn = (f32(i) + 0.25) * 0.7853982;
        let offset = select(vec2f(0.0), vec2f(cos(turn), sin(turn)) * 0.2, i < 8);
        picture = {input};
        let near = max(1.0 - screen_apart(unpremultiply(picture).rgb, key) / reach, 0.0);
        let weight = near * near * near * near;
        around += picture * weight;
        most = select(most, max(most, picture.a * weight), i < 8);
    }
    around += vec4f(key, 1.0) * max(32.0 * most - 24.0 * around.a, 1e-3);
    let foreground = unpremultiply(picture).rgb;
    let screen = around.rgb / around.a;
    let blue = key.b > key.g;
    let other = max(key.r, min(key.g, key.b));
    let pure = clamp(10.0 * (max(key.g, key.b) - other), 0.0, 1.0);
    let screenLead = max(screen_lead(screen, blue), 0.05);
    let byLead = pure * (1.0 - screen_lead(foreground, blue) / screenLead);
    let away = max(byLead, 0.8 * screen_apart(foreground, screen));
    let fade = max(reach * clamp({softness}, 0.0, 1.0), 1e-4);
    let mask = clamp((away - reach) / fade + 1.0, 0.0, 1.0);
",
    outputs: [
        VaryingColor "color" "Color" = "    let bg = {background};
    let person = max(foreground - screen * (1.0 - mask), vec3f(0.0));
    let spilled = pure * max(screen_lead(person, blue), 0.0) / max(screen_lead(key, blue), 0.05);
    let cleaned = max(person - key * (spilled * clamp({spill}, 0.0, 1.0)), vec3f(0.0));
    let whole = mask * max(foreground, vec3f(1.0));
    let kept = vec4f(min(cleaned, whole), mask) * picture.a;
    return kept + bg * (1.0 - kept.a);",
        VaryingNumber "mask" "Mask" in "[0, 1]" = "    return mask;",
    ],
}
