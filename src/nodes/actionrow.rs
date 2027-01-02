// SPDX-License-Identifier: AGPL-3.0-or-later

//! The node an event row of a timeline is: what the timeline's playhead goes over, as a press, as the name of
//! the event it is at, and as how far it is from that one to the next. A cable takes each into the
//! patches.
//!
//! So a row of a song's beats is a pad that is struck on each and a ramp that goes up once in each,
//! and a row of its chords is the name of the one that sounds.
//!
//! It is on the timeline's own workspace beside the [automation rows](super::automationrow), on
//! their terms.

use crate::graph::NodeId;
use crate::graph::PortType::{Action, Text, UniformNumber};
use crate::nodes::{
    Category, CpuDef, CpuNode, Edge, NodeDef, OutputDef, OutputKind, TickContext, ValueDef,
    ValueKind,
};

/// The key its [`Hits`](crate::timeline::hits::Hits) are held under.
pub const HITS: &str = "hits";
pub const PRESS: &str = "press";
/// The name of the last event the playhead came to.
pub const NAME: &str = "name";
/// How far it is from that one to the next, 0 to 1.
pub const PROGRESS: &str = "progress";

pub static DEF: NodeDef = NodeDef {
    slug: "actionrow",
    category: Category::Control,
    icon: "▮",
    label: "Event Row",
    tooltip: "Presses as a timeline plays over its events, and says the name of the one it is at \
              and how far it is to the next.",
    outputs: &[
        OutputDef {
            key: PRESS,
            label: "Press",
            ty: Action,
            kind: OutputKind::Action,
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: NAME,
            label: "Name",
            ty: Text,
            kind: OutputKind::Text,
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: PROGRESS,
            label: "Progress",
            ty: UniformNumber,
            kind: OutputKind::Uniform,
            ..OutputDef::EMPTY
        },
    ],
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
    /// Where on the timeline the event held down is let go.
    held: Option<f64>,
    /// How many events had gone by on the last tick.
    gone: f64,
}

impl CpuNode for Row {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let mut said = Vec::new();
        let (mut name, mut cycles) = (String::new(), 0.0);
        let node = ctx.node(id);
        let cue = ctx.cue();
        if let Some(row) = node.and_then(|n| n.hits()) {
            for span in &cue.spans {
                row.play(span, &mut self.held, |edge, at| said.push((edge, at)));
            }
            name = row
                .last(cue.head.at)
                .map_or_else(String::new, |hit| hit.name.clone());
            cycles = row.cycles(cue.head.at);
        }
        // Stopped, or no row any more: nothing is held by what does not play.
        if !cue.head.playing && self.held.take().is_some() {
            said.push((Edge::Up, cue.ended().unwrap_or(0.0)));
        }
        for (edge, at) in said {
            ctx.fire_at(id, PRESS, edge, at as f32);
        }
        ctx.publish_text(id, NAME, &name);
        ctx.publish(id, PROGRESS, cycles.fract());
        // At the next event it is at 0 again, and did not come down through what is between.
        if std::mem::replace(&mut self.gone, cycles.floor()).to_bits() != cycles.floor().to_bits() {
            ctx.jump(id, PROGRESS);
        }
    }
}
