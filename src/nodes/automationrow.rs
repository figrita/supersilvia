// SPDX-License-Identifier: AGPL-3.0-or-later

//! The node an automation row of a timeline is: one number, which is where its keys have it at
//! the timeline's playhead. A cable takes it into the patches.
//!
//! It is on the timeline's own workspace, which has no canvas, so the library does not offer it
//! and the timeline draws it as a row.

use crate::graph::NodeId;
use crate::graph::PortType::UniformNumber;
use crate::nodes::{
    Category, CpuDef, CpuNode, NodeDef, OutputDef, OutputKind, TickContext, ValueDef, ValueKind,
};

/// The key its [`Automation`](crate::timeline::automation::Automation) is held under.
pub const KEYS: &str = "keys";
pub const VALUE: &str = "value";

pub static DEF: NodeDef = NodeDef {
    slug: "automationrow",
    category: Category::Control,
    icon: "◆",
    label: "Automation Row",
    tooltip: "A number that moves by keys along a timeline.",
    outputs: &[OutputDef {
        key: VALUE,
        label: "Value",
        ty: UniformNumber,
        kind: OutputKind::Uniform,
        ..OutputDef::EMPTY
    }],
    values: &[ValueDef {
        key: KEYS,
        label: "",
        kind: ValueKind::Automation,
    }],
    cpu: Some(CpuDef {
        create: || Box::new(Row),
        live: false,
        integrates: false,
    }),
    offered: || false,
    ..NodeDef::EMPTY
};

struct Row;

impl CpuNode for Row {
    fn reset(&mut self) {}

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let row = ctx.node(id).and_then(|n| n.automation());
        let value = row.map_or(0.0, |row| row.at(ctx.cue().frame));
        ctx.publish(id, VALUE, value.into());
    }
}
