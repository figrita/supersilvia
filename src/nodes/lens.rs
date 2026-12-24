// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is beneath a clip on a timeline, as a picture.
//!
//! An Output with a Lens upstream of it is an adjustment layer: its clip shows what the rows
//! under it add up to, changed by whatever stands between the two. There is no switch for it on
//! the clip. An Invert between them inverts what the clip covers, and the clip's own opacity and
//! blend mode mix that with the picture it came from.
//!
//! **Nothing publishes this picture.** The output says it is what is beneath
//! ([`Given::Beneath`]), the plan works out which Outputs read one, and the compositor draws
//! it just before the Output that reads it (`render::composite`). It is taken through the clip's
//! own placing, so all of it is what the whole clip covers, before its crop, and each pixel of
//! the Output lands where it was taken from.
//!
//! It is this frame's, and transparent where no timeline is drawing the clip: in a patch on no
//! timeline, or while the playhead is elsewhere.

use crate::graph::{Graph, NodeId, PortRef, PortType};
use crate::nodes::{Category, NodeDef, OutputDef, output};
use crate::timeline::Given;
use std::collections::HashSet;

pub static DEF: NodeDef = NodeDef {
    slug: "lens",
    category: Category::Source,
    icon: "👓",
    label: "Lens",
    tooltip: "What is beneath this patch's clip on a timeline: everything on the rows under it, \
              where the clip covers it. Put an effect between this and an Output, and that \
              Output's clip changes what it covers. Transparent where no timeline is showing it.",
    outputs: &[OutputDef {
        label: "Frame",
        given: Some(Given::Beneath),
        // Its rows are bottom first, as an Output's are.
        ..output::FRAME
    }],
    ..NodeDef::EMPTY
};

/// The kinds that leave some of a picture out. What one leaves out of what is beneath a clip is
/// there as it was: a Mask says where the rest of its patch works.
const CUTS: [&str; 10] = [
    "chromakey",
    "colorrange",
    "geissflow",
    "mask",
    "regionabsolute",
    "regionsized",
    "repeater",
    "scatter",
    "stamp",
    "tile",
];

/// Whether an Output is what is beneath its clip, changed, and nothing else: one line of nodes from
/// a Lens, each of which keeps the whole of a picture. Its clip is then shown instead of what is
/// beneath and not over it.
pub fn is_instead(graph: &Graph, output: NodeId) -> bool {
    let (mut seen, mut at) = (HashSet::from([output]), output);
    while let Some(node) = graph.get(at) {
        let takes = node.inputs.iter().filter(|port| port.ty.is_varying());
        let mut cables = takes.filter_map(|port| {
            let from = graph.source_of(PortRef::new(at, port.key))?;
            let source = graph.get(from.node)?;
            let gives = source.output(from.key).is_some_and(|p| p.ty.is_varying());
            gives.then_some((port.ty, from, source.def))
        });
        let (Some((PortType::VaryingColor, from, def)), None) = (cables.next(), cables.next())
        else {
            return false;
        };
        if def.output(from.key).and_then(|port| port.given) == Some(Given::Beneath) {
            return true;
        }
        // Another Output's frame is a picture already drawn, and its own is the last one.
        if def.is_output || CUTS.contains(&def.slug) || !seen.insert(from.node) {
            return false;
        }
        at = from.node;
    }
    false
}
