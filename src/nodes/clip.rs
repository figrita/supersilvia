// SPDX-License-Identifier: AGPL-3.0-or-later

//! The clip that is shown through a patch on a timeline, as a picture.
//!
//! A clip whose picture goes through an Output ([`Clip::through`](crate::timeline::Clip::through))
//! is what every Clip node upstream of that Output reads. The Output is drawn from it, and the
//! clip shows what the Output drew, so an Invert between the two is an effect on that clip.
//!
//! **It is the source's own picture**, at its own size and untouched by the clip: where it is put,
//! its crop, its opacity and its fades are done to what the Output drew. Words are the timeline's
//! whole frame with the words in the middle of it, since an Output has one size and words have as
//! many as there are captions.
//!
//! **Nothing publishes this picture.** The output says it is the clip ([`Given::Clip`]), the plan
//! works out which Outputs read one, the timeline's own node keeps the picture
//! (`nodes::timeline`), and the synth says which it is for each Output on every tick.
//!
//! Where several are shown through one Output at once the Output is drawn for each, and what else
//! looks at the patch has the one in front. Off the clip it is the nearest frame of the nearest
//! one, so a patch is not blank while it is being made, and it is transparent in a patch no clip
//! is shown through.

use crate::nodes::{Category, NodeDef, OutputDef};
use crate::timeline::Given;

pub static DEF: NodeDef = NodeDef {
    slug: "clip",
    category: Category::Source,
    icon: "📎",
    label: "Clip",
    tooltip: "The clip that is shown through this patch on a timeline, before the clip's own \
              placing and fades. Put an effect between this and an Output, and that Output \
              changes the clip. Transparent where no clip is shown through it.",
    outputs: &[OutputDef {
        given: Some(Given::Clip),
        ..crate::nodes::FRAME
    }],
    ..NodeDef::EMPTY
};

#[cfg(test)]
mod tests {
    use crate::nodes::REGISTRY;
    use crate::timeline::Given;

    /// What a patch reads is asked of a node by what it is, so there is one node for each thing a
    /// timeline gives, and it is a picture that comes from no CPU half.
    #[test]
    fn one_node_is_each_thing_a_timeline_gives() {
        for (given, slug) in [
            (Given::Beneath, crate::nodes::lens::DEF.slug),
            (Given::Clip, super::DEF.slug),
        ] {
            let gives: Vec<_> = REGISTRY
                .iter()
                .filter(|def| def.outputs.iter().any(|o| o.given == Some(given)))
                .collect();
            assert_eq!(gives.len(), 1, "{given:?}");
            assert_eq!(gives[0].slug, slug);
            assert!(gives[0].cpu.is_none() && gives[0].options.is_empty());
        }
    }
}
