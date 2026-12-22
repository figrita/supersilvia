// SPDX-License-Identifier: AGPL-3.0-or-later

//! A picture combed along a direction field: line integral convolution.
//!
//! From every pixel the node walks a streamline of the field, half of Length forward and half
//! backward, and averages the picture where the walk lands. **The field is read again at every
//! step**, at the point the walk has reached, and normalized there: Length is the distance
//! walked in world units and the field's size does not matter, only its direction. A field that
//! turns, a swirl, bends the streak with it, which a line through the pixel in one direction
//! (`motionblur`) cannot do. Where the field is zero the walk stops, so a pixel nothing points
//! at keeps its own color.
//!
//! **Samples is the number of picture reads in all**, half on each side, so the picture is
//! read Samples times and the field twice that — X and Y at each step — and everything
//! upstream of either runs that often. The loop's bound is an option rather than a knob, as
//! the other multi-tap effects have it, so the cost is on the row. A picture that does not
//! change along the field is returned as it is, since every read finds the same color.
//!
//! The mean is of the picture's own premultiplied colors, which is exact.

use crate::graph::{PortType::VaryingColor, PortType::VaryingNumber};
use crate::nodes::macros::{node, varying};
use crate::nodes::{Category, Control, InputDef, NodeDef, OptionDef, OutputDef, OutputKind};

/// The steps each side of the pixel a Samples choice takes: half of it.
fn steps(samples: &str) -> u32 {
    match samples {
        "8" => 4,
        "32" => 16,
        _ => 8,
    }
}

node! {
    /// The picture averaged along the streamlines of a direction field.
    STREAKS,
    slug: "streaks",
    icon: "☄",
    label: "Streaks",
    category: Effect,
    tooltip: "Smears the picture along a direction field, line integral convolution: from \
              each pixel it walks forward and backward along the field, re-reading X and Y \
              at every step, and averages the picture it meets. Length is the whole streak \
              in world units; only the field's direction counts, not its size. A swirl \
              makes curved streaks. Samples is how many times the picture is read, and \
              the field twice that, so 32 runs everything upstream of the picture thirty-two \
              times and of the field sixty-four.",
    frame: "input",
    inputs: [
        VaryingColor "input" "Input" at "p" = Control::None,
        VaryingNumber "x" "X" at "p" = Control::num(1.0, -1.0, 1.0, 0.01, ""),
        VaryingNumber "y" "Y" at "p" = Control::num(0.0, -1.0, 1.0, 0.01, ""),
        VaryingNumber "length" "Length" = Control::num(0.2, 0.0, 2.0, 0.001, "⬓"),
    ],
    options: [
        "samples" "Samples" = "16" [
            "8" => "8",
            "16" => "16",
            "32" => "32",
        ],
    ],
    outputs: [
        VaryingColor "output" "Output" = varying(|node, ctx| {
            let half = steps(ctx.option(node, "samples"));
            format!(
                "    let stride = max({{length}}, 0.0) * 0.5 / {half}.0;
    var sum = vec4f(0.0);
    for (var side = 0; side < 2; side++) {{
        let heading = select(1.0, -1.0, side == 1);
        var p = uv;
        for (var i = 0; i < {half}; i++) {{
            let field = vec2f({{x}}, {{y}});
            let size = length(field);
            if (size > 0.000001) {{
                p += field / size * (heading * stride);
            }}
            sum += {{input}};
        }}
    }}
    return sum / {total}.0;",
                total = half * 2
            )
        }),
    ],
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Samples names the picture reads, so each choice walks half that many steps a side.
    #[test]
    fn samples_are_split_over_the_two_sides() {
        for (choice, reads) in [("8", 8), ("16", 16), ("32", 32)] {
            assert_eq!(steps(choice) * 2, reads);
        }
        assert_eq!(STREAKS.options[0].default, "16");
    }
}
