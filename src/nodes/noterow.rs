// SPDX-License-Identifier: AGPL-3.0-or-later

//! The node a note row of a timeline is: the notes that sound where the timeline's playhead is, as
//! lists with an item a voice. A cable takes them into the patches.
//!
//! It is on the timeline's own workspace beside the [action rows](super::actionrow), on their terms.

use crate::graph::NodeId;
use crate::graph::PortType::{self, Action, ListNumber};
use crate::nodes::{
    Category, CpuDef, CpuNode, Edge, NodeDef, OutputDef, OutputKind, TickContext, ValueDef,
    ValueKind,
};
use crate::timeline::notes::{Said, Sounding};

/// The key its [`Notes`](crate::timeline::notes::Notes) are held under.
pub const NOTES: &str = "notes";
pub const PITCH: &str = "pitch";
pub const GATE: &str = "gate";
pub const VELOCITY: &str = "velocity";

pub static DEF: NodeDef = NodeDef {
    slug: "noterow",
    category: Category::Control,
    icon: "▦",
    label: "Note Row",
    tooltip: "Plays its notes as a timeline goes over them.",
    outputs: &[
        OutputDef {
            key: PITCH,
            label: "Pitch",
            ty: ListNumber,
            kind: OutputKind::List,
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: GATE,
            label: "Gate",
            ty: Action,
            kind: OutputKind::Action,
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: VELOCITY,
            label: "Velocity",
            ty: ListNumber,
            kind: OutputKind::List,
            ..OutputDef::EMPTY
        },
    ],
    values: &[ValueDef {
        key: NOTES,
        label: "",
        kind: ValueKind::Notes,
    }],
    cpu: Some(CpuDef {
        create: || Box::new(Row::default()),
        live: false,
        integrates: false,
    }),
    offered: || false,
    ..NodeDef::EMPTY
};

/// The port that the one dot of a row of notes is for an input of this type, and what that carries.
/// **Notes are their pitches where a number is asked for, and their gates where a button is.**
pub fn of(to: PortType) -> (&'static str, PortType) {
    if to.is_data() {
        (PITCH, ListNumber)
    } else {
        (GATE, Action)
    }
}

#[derive(Default)]
struct Row {
    sounding: Vec<Sounding>,
}

impl CpuNode for Row {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let mut said = Vec::new();
        let cue = ctx.cue();
        if let Some(row) = ctx.node(id).and_then(|n| n.notes()) {
            for span in &cue.spans {
                row.play(span, &mut self.sounding, |what, at| said.push((what, at)));
            }
        }
        // Stopped, or no row any more: nothing sounds of what does not play.
        if !cue.head.playing {
            let at = cue.ended().unwrap_or(0.0);
            let left = self.sounding.drain(..);
            said.extend(left.map(|on| (Said::Off { key: on.key }, at)));
        }
        for (what, at) in said {
            let edge = match what {
                Said::On { .. } => Edge::Down,
                Said::Off { .. } => Edge::Up,
            };
            ctx.fire_at(id, GATE, edge, at as f32);
        }
    }
}
