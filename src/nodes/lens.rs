// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is beneath a clip on a timeline, as a picture.
//!
//! An Output with a Lens upstream of it is an adjustment layer: its clip shows what the rows
//! under it add up to, changed by whatever stands between the two. There is no switch for it on
//! the clip. An Invert between them inverts what the clip covers, and the clip's own opacity and
//! blend mode mix that with the picture it came from.
//!
//! **Nothing publishes this picture.** The output says it is what is beneath
//! ([`OutputDef::beneath`]), the plan works out which Outputs read one, and the compositor draws
//! it just before the Output that reads it (`render::composite`). It is taken through the clip's
//! own placing, so all of it is what the whole clip covers, before its crop, and each pixel of
//! the Output lands where it was taken from.
//!
//! It is this frame's, and transparent where no timeline is drawing the clip: in a patch on no
//! timeline, or while the playhead is elsewhere.

use crate::nodes::{Category, NodeDef, OutputDef, output};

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
        beneath: true,
        // Its rows are bottom first, as an Output's are.
        ..output::FRAME
    }],
    ..NodeDef::EMPTY
};

#[cfg(test)]
mod tests {
    use crate::nodes::REGISTRY;

    /// What a patch reads is asked of a node by what it is, so one node is what is beneath a
    /// clip, and it is a picture that comes from no CPU half.
    #[test]
    fn one_node_is_what_is_beneath_a_clip() {
        let lenses: Vec<_> = REGISTRY
            .iter()
            .filter(|def| def.outputs.iter().any(|o| o.beneath))
            .collect();
        assert_eq!(lenses.len(), 1);
        assert_eq!(lenses[0].slug, super::DEF.slug);
        assert!(lenses[0].cpu.is_none() && lenses[0].options.is_empty());
    }
}
