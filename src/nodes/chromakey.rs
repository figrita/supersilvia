// SPDX-License-Identifier: AGPL-3.0-or-later

//! A color keyed out of a picture, and the key published beside the composite.
//!
//! **The distance is measured against the Key Color's own strength.** The fragment and the key
//! color both go to YCbCr, and the length between their Cb/Cr pairs is divided by the length of
//! the key's own pair, so 0 is the Key Color and 1 is as far from it as gray is. A pure green, a
//! camera's green and a dull green are then the same distance from a person, and one Threshold
//! and Softness fit all three. A fifth of the luminance difference is added as it is.
//!
//! **A color past the key in the key's own hue is the key.** More light on a screen makes its
//! chroma longer and leaves its direction alone, so the part of the difference that points on
//! past the key is left out. A key picked in a dark corner of a screen takes the bright middle
//! of it too, and the default Key Color, a camera's green, takes a pure green.
//!
//! A gray Key Color has no chroma to measure by and no hue to be past in. The strength is held
//! to 0.1 at the least, and the hue is divided by the held strength, so it is as short as
//! the key is gray and the part left out goes to nothing with it.
//!
//! One `smoothstep` about Threshold turns that distance into the key, and Softness is how wide
//! the step is. The softness is floored, because a cable can drive it to zero, where a
//! `smoothstep` of equal edges is undefined.
//!
//! **Spill Suppression works on all that is kept.** The light a screen throws on a person lies
//! on skin and cloth the key keeps in full, so the pull does not ask the key. It takes the
//! screen's channel down toward a limit made of the other two: halfway between their mean and
//! the larger of them. The mean alone turns yellow to orange, and the larger alone leaves a
//! green rim on skin. It pulls only for a Key Color that is green or blue, by how far that
//! channel leads the other two, and a red or a gray key pulls nothing.
//!
//! It is `Category::Color`, not `Effect`, by the test in [nodes.md]: its answer is a function
//! of the texel under the fragment — two of them, the picture's and the background's — and
//! nothing else. `mix` and `layerblend` are the two neighbors it belongs beside.
//!
//! `mask` is the key, 1 where the picture is kept and 0 where the background shows through,
//! which is what a `mask` means here: it drives Mix, Layer Blend or anything else that takes
//! coverage, so the node does not have to be the one that stacks. The Background is clear until
//! one is chosen or cabled, so what is under the picture shows through the hole.
//!
//! [nodes.md]: ../../../docs/nodes.md
//!
//! **The key reads the picture's own color, and what it keeps goes over the background.** A
//! picture is premultiplied, so its color is unpremultiplied before the distance and the spill
//! pull, which are nonlinear in it; the kept picture, its alpha times the key, is premultiplied
//! again and laid over the background by Porter–Duff over, `kept + bg·(1 − kept.a)`. Over a
//! transparent picture the background shows through wherever the picture does not cover, as it
//! does around a keyed color.

use crate::graph::PortType::{VaryingColor, VaryingNumber};
use crate::nodes::macros::node;
use crate::nodes::{Category, Control, InputDef, NodeDef, OutputDef, OutputKind};

node! {
    /// Everything near a key color replaced by a background, with the key published beside it.
    DEF,
    slug: "chromakey",
    icon: "🔑",
    label: "Chroma Key",
    category: Color,
    tooltip: "Cuts a green or a blue screen, or any other color, out of the picture. Pick the \
              screen's color as Key Color. Threshold is how far from it a color may be and \
              still go, Softness feathers the edge, and Spill Suppression takes the screen's \
              light off what stays. Background fills the hole. Its mask is 1 where the \
              picture stays.",
    width: 216.0,
    frame: "input",
    inputs: [
        VaryingColor "input" "Input" = Control::None,
        VaryingColor "keyColor" "Key Color" = Control::color("#38b048ff"),
        VaryingNumber "threshold" "Threshold" = Control::num(0.7, 0.0, 1.0, 0.01, ""),
        VaryingNumber "softness" "Softness" = Control::num(0.1, 0.0, 1.0, 0.01, ""),
        VaryingNumber "spill" "Spill Suppression" = Control::num(0.75, 0.0, 1.0, 0.01, ""),
        VaryingColor "background" "Background" = Control::color("#00000000"),
    ],
    // `distance` is a WGSL builtin, so the quantity carries the node's own name. 0.1 is the
    // weakest key the distance is measured by.
    wgsl_common: "    let picture = {input};
    let foreground = unpremultiply(picture);
    let key = unpremultiply({keyColor});
    let thresh = {threshold};
    let soft = max({softness}, 1e-4);
    let keyY = dot(key.rgb, vec3f(0.299, 0.587, 0.114));
    let keyChroma = vec2f(0.564 * (key.b - keyY), 0.713 * (key.r - keyY));
    let strength = max(length(keyChroma), 0.1);
    let hue = keyChroma / strength;
    let fgY = dot(foreground.rgb, vec3f(0.299, 0.587, 0.114));
    let fgChroma = vec2f(0.564 * (foreground.b - fgY), 0.713 * (foreground.r - fgY));
    let apart = fgChroma - keyChroma;
    let past = max(dot(apart, hue), 0.0);
    let keyDistance = length(apart - hue * past) / strength + abs(fgY - keyY) * 0.2;
    let mask = smoothstep(thresh - soft, thresh + soft, keyDistance);
",
    outputs: [
        VaryingColor "color" "Color" = "    let bg = {background};
    var despilled = foreground.rgb;
    let greenLead = key.g - max(key.r, key.b);
    let blueLead = key.b - max(key.r, key.g);
    let pull = clamp({spill}, 0.0, 1.0) * clamp(10.0 * max(greenLead, blueLead), 0.0, 1.0);
    if (greenLead > blueLead) {
        let limit = max(foreground.r, foreground.b) * 0.5 + (foreground.r + foreground.b) * 0.25;
        despilled.g -= pull * max(foreground.g - limit, 0.0);
    } else {
        let limit = max(foreground.r, foreground.g) * 0.5 + (foreground.r + foreground.g) * 0.25;
        despilled.b -= pull * max(foreground.b - limit, 0.0);
    }
    let kept = premultiply(vec4f(despilled, picture.a * mask));
    return kept + bg * (1.0 - kept.a);",
        VaryingNumber "mask" "Mask" in "[0, 1]" = "    return mask;",
    ],
}
