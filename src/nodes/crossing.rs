// SPDX-License-Identifier: AGPL-3.0-or-later

//! Crossing: an event as a number crosses a level.
//!
//! The way from a number to whatever takes an action, as an ADSR is the way back. Each way out is a
//! gate: down for as long as the number is on that side. A list is looked at item by item, and each
//! event says which it is of. A number by itself is of no item, so it is heard by every one.

use crate::graph::NodeId;
use crate::graph::PortType::{ListAction, ListNumber, UniformNumber};
use crate::nodes::action::{Event, Gate};
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, InputDef, NodeDef, OutputDef, OutputKind, TickContext,
};

/// The most items it looks at, which is as many as an event can say it is of.
const MOST: usize = 256;

const fn way(key: &'static str, label: &'static str) -> OutputDef {
    OutputDef {
        key,
        label,
        ty: ListAction,
        kind: OutputKind::Action,
        ..OutputDef::EMPTY
    }
}

const ABOVE: &str = "above";
const BELOW: &str = "below";

pub static DEF: NodeDef = NodeDef {
    slug: "crossing",
    category: Category::Control,
    icon: "🪤",
    label: "Crossing",
    tooltip: "Fires as a number crosses a Level: Above as it goes over, and Below as it comes back. \
              Each is held for as long as the number stays on that side. A list fires for each of its \
              items.",
    inputs: &[
        InputDef {
            key: "input",
            label: "Input",
            ty: ListNumber,
            control: Control::None,
        },
        InputDef {
            key: "level",
            label: "Level",
            ty: UniformNumber,
            control: Control::num(0.5, -1000.0, 1000.0, 0.01, ""),
        },
    ],
    outputs: &[way(ABOVE, "Above"), way(BELOW, "Below")],
    cpu: Some(CpuDef {
        create: || Box::new(Crossing::default()),
        integrates: false,
        live: false,
    }),
    ..NodeDef::EMPTY
};

#[derive(Default)]
struct Crossing {
    /// Whether each item is above, and whether it is below: neither while there is no such item.
    items: Vec<[Gate; 2]>,
}

impl CpuNode for Crossing {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let level = ctx.input(id, "level");
        let items = ctx.list(id, "input").into_owned();
        let is_list = ctx.source(id, "input").is_some_and(|from| {
            let output = ctx.node(from.node).and_then(|n| n.output(from.key));
            output.is_some_and(|port| port.ty.is_list())
        });
        let many = items.len().min(MOST);
        self.items
            .resize(self.items.len().max(many), <[Gate; 2]>::default());
        for (nth, gates) in self.items.iter_mut().enumerate() {
            let above = items.get(nth).map(|item| *item > level);
            for (gate, (port, side)) in gates.iter_mut().zip([(ABOVE, true), (BELOW, false)]) {
                if let Some(edge) = gate.set(above == Some(side)) {
                    let event = Event::now(edge);
                    let event = if is_list { event.of(nth as u8) } else { event };
                    ctx.fire_event(id, port, event);
                }
            }
        }
        // What is gone has been let go of by now.
        self.items.truncate(many);
        for (way, port) in [ABOVE, BELOW].into_iter().enumerate() {
            let down: Vec<bool> = self
                .items
                .iter()
                .map(|gates| gates[way].is_down())
                .collect();
            ctx.publish_events(id, port, down);
        }
    }
}
