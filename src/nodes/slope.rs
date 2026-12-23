// SPDX-License-Identifier: AGPL-3.0-or-later

//! A number field's rise per unit of distance, along each axis.
//!
//! Two reads of the input a side, by central differences: the field a little to the right and
//! a little to the left give X, a little above and below give Y. **Distance is in world
//! units**, the reach to either side, so the answer is the same field in an Output of any size
//! and a step of the same reach whatever the resolution. A step is explicit — the input is
//! asked at `uv + offset`, as `heighttonormal` asks its neighbors — because no node takes a
//! screen derivative ([nodes.md](../../docs/nodes.md#wgsl)).
//!
//! The two outputs are unbounded numbers: a field that climbs by 1 over 1 unit of X reads 1,
//! and a cliff reads as steep as the step is short. Cabled into Offset's X and Y they push a
//! picture down the hill of a height, which is a refraction.

use crate::graph::PortType::VaryingNumber;
use crate::nodes::macros::node;
use crate::nodes::{Category, Control, InputDef, NodeDef, OutputDef, OutputKind};

node! {
    /// The gradient of a number field, as two fields.
    SLOPE,
    slug: "slope",
    icon: "⛷",
    label: "Slope",
    category: Convert,
    tooltip: "How steeply a number field rises, as two fields: X is its rise per unit of \
              distance going right, Y going up. Each is a central difference over Distance, \
              two reads of the input apiece. A short Distance follows fine detail and a \
              long one smooths it. Into Offset's X and Y it refracts a picture through a \
              height.",
    inputs: [
        VaryingNumber "input" "Input" at "uv + offset" = Control::num(0.0, -1.0, 1.0, 0.01, ""),
        VaryingNumber "distance" "Distance" = Control::num_log(0.01, 0.001, 0.5, 0.001, "⬓"),
    ],
    outputs: [
        VaryingNumber "x" "X" = "    let d = max({distance}, 0.00001);
    var offset = vec2f(d, 0.0);
    let hi = {input};
    offset = vec2f(-d, 0.0);
    let lo = {input};
    return (hi - lo) / (2.0 * d);",
        VaryingNumber "y" "Y" = "    let d = max({distance}, 0.00001);
    var offset = vec2f(0.0, d);
    let hi = {input};
    offset = vec2f(0.0, -d);
    let lo = {input};
    return (hi - lo) / (2.0 * d);",
    ],
}
