// SPDX-License-Identifier: AGPL-3.0-or-later

//! The node a timeline is: an Output whose picture is laid together from clips instead of drawn
//! from a cable.
//!
//! It is an Output in every other way, down to the options, so a deck, a window, a render, a
//! recording and a send ask nothing new of it. It stands alone on a workspace of its own kind
//! ([`WorkspaceKind::Timeline`](crate::graph::WorkspaceKind)), which has no canvas, so the
//! library does not offer it and nothing draws it as a node.
//!
//! What it plays is its one value, a [`Timeline`]. Its CPU half finds the frame under the
//! playhead, publishes the picture of every file on it, and hands the synth the
//! [`Layers`] the renderer lays together.

use crate::graph::NodeId;
use crate::nodes::output::{
    FRAME, OFFLINE, RECORD, RECORD_FPS, RECORD_RATE, SEND, SHOW_A, SHOW_B, SNAP, VIDEO, WARM_UP,
    output_options,
};
use crate::nodes::{Category, CpuDef, CpuNode, NodeDef, TickContext, ValueDef, ValueKind};
use crate::timeline::Layers;
use std::sync::Arc;

/// The key its [`Timeline`] is held under.
pub const CLIPS: &str = "clips";

/// The choice of a render's and a recording's Sound that is the timeline's own.
pub const SOUND: &str = "timeline";

/// What a file of a timeline may listen to.
const SOUNDS: &[(&str, &str)] = &[
    (SOUND, "The timeline"),
    ("heard", "What you hear"),
    ("none", "None"),
];

pub static DEF: NodeDef = NodeDef {
    slug: "timeline",
    category: Category::Output,
    icon: "🎬",
    label: "Timeline",
    tooltip: "Clips on rows, cut together into one picture and one sound.",
    inputs: &[SHOW_A, SHOW_B, SNAP],
    hidden: &[WARM_UP, RECORD_RATE],
    outputs: &[FRAME],
    options: output_options!(SOUNDS, VIDEO, []),
    values: &[ValueDef {
        key: CLIPS,
        label: "",
        kind: ValueKind::Timeline,
    }],
    is_output: true,
    row_headings: &[OFFLINE, RECORD, SEND],
    unbindable: &["warmup", RECORD_FPS],
    regions: &[crate::nodes::Region::Render],
    cpu: Some(CpuDef {
        create: || Box::new(Player::default()),
        live: false,
        integrates: false,
    }),
    offered: || false,
    ..NodeDef::EMPTY
};

/// Plays one timeline.
#[derive(Default)]
struct Player {
    layers: Arc<Layers>,
}

impl CpuNode for Player {
    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let Some(timeline) = ctx.node(id).and_then(|n| n.timeline()) else {
            return;
        };
        let frame = timeline.fps.frame(ctx.head().at);
        let layers = Layers {
            layers: timeline.layers(frame, |clip| {
                clip.source.output().map(crate::timeline::Picture::Output)
            }),
            warming: Vec::new(),
        };
        if *self.layers != layers {
            self.layers = Arc::new(layers);
        }
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn layers(&self) -> Option<&Arc<Layers>> {
        Some(&self.layers)
    }
}
