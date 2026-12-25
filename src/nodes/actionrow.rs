// SPDX-License-Identifier: AGPL-3.0-or-later

//! The node an action row of a timeline is: a button that the timeline's playhead presses as it
//! goes over the row's hits. A cable takes it into the patches.
//!
//! It is on the timeline's own workspace beside the [automation rows](super::automationrow), on
//! their terms.

use crate::graph::NodeId;
use crate::graph::PortType::Action;
use crate::nodes::{
    Category, CpuDef, CpuNode, Edge, NodeDef, OutputDef, OutputKind, TickContext, ValueDef,
    ValueKind,
};

/// The key its [`Hits`](crate::timeline::hits::Hits) are held under.
pub const HITS: &str = "hits";
pub const PRESS: &str = "press";

pub static DEF: NodeDef = NodeDef {
    slug: "actionrow",
    category: Category::Control,
    icon: "▮",
    label: "Action Row",
    tooltip: "Presses as a timeline plays over its hits.",
    outputs: &[OutputDef {
        key: PRESS,
        label: "Press",
        ty: Action,
        kind: OutputKind::Action,
        ..OutputDef::EMPTY
    }],
    values: &[ValueDef {
        key: HITS,
        label: "",
        kind: ValueKind::Hits,
    }],
    cpu: Some(CpuDef {
        create: || Box::new(Row::default()),
        live: false,
        integrates: false,
    }),
    offered: || false,
    ..NodeDef::EMPTY
};

#[derive(Default)]
struct Row {
    /// Where on the timeline the hit held down is let go.
    held: Option<f64>,
}

impl CpuNode for Row {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let mut said = Vec::new();
        let cue = ctx.cue();
        if let Some(row) = ctx.node(id).and_then(|n| n.hits()) {
            for span in &cue.spans {
                row.play(span, &mut self.held, |edge, at| said.push((edge, at)));
            }
        }
        // Stopped, or no row any more: nothing is held by what does not play.
        if !cue.head.playing && self.held.take().is_some() {
            said.push((Edge::Up, cue.ended().unwrap_or(0.0)));
        }
        for (edge, at) in said {
            ctx.fire_at(id, PRESS, edge, at as f32);
        }
    }
}
