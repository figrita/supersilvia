// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a sound row of a timeline records: the node at the end of the cables that go into the row,
//! from a patch or from the tag of another row.
//!
//! It is on the timeline's own workspace beside the [tags](super::tag), and is there while it has a
//! cable and its row is there (`app::document`). It sleeps until the row is armed. The sound that
//! comes to it is what is written down (`synth::takes`), and is heard where nothing else lets the
//! same sound be heard (`synth::heard`).

use super::sound::{End, Role, input, soundout};
use crate::audio::ear::Whose;
use crate::graph::{Graph, Node, NodeId, PortRef};
use crate::nodes::{
    Category, CpuDef, CpuNode, NodeDef, OptionDef, OptionKind, TickContext, ValueDef, ValueKind,
};
use crate::timeline::wave::Loud;

/// The key the row it goes to is held under, as an [`Of::Row`](crate::timeline::tag::Of::Row).
pub const ROW: &str = "row";
pub const LEFT: &str = "left";
pub const RIGHT: &str = "right";
/// Whether a microphone, or whatever else comes in from outside, is let through to the speakers.
pub const HEAR: &str = "hear";

pub static DEF: NodeDef = NodeDef {
    slug: "rowinput",
    category: Category::Sound,
    icon: "●",
    label: "Row Input",
    tooltip: "What a sound row of a timeline records.",
    inputs: &[input(LEFT, "Left"), input(RIGHT, "Right")],
    options: &[OptionDef {
        key: HEAR,
        label: "Hear the microphone",
        default: crate::nodes::OFF,
        choices: crate::nodes::CHECK_CHOICES,
        kind: OptionKind::Runtime,
        checkbox: true,
        ..OptionDef::EMPTY
    }],
    values: &[ValueDef {
        key: ROW,
        label: "",
        kind: ValueKind::Tag,
    }],
    cpu: Some(CpuDef {
        create: || Box::new(Meter::default()),
        integrates: false,
        live: false,
    }),
    // It is heard only while its row is armed, which is no part of a project.
    sound: Some(Role::Ends(End {
        left: LEFT,
        right: Some(RIGHT),
        level: None,
        speaks: false,
    })),
    offered: || false,
    ..NodeDef::EMPTY
};

/// How loud what comes to it is.
#[derive(Default)]
struct Meter {
    loud: Loud,
}

impl CpuNode for Meter {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, _: NodeId, ctx: &mut TickContext<'_>) {
        let heard = ctx.heard();
        self.loud
            .hear(heard, heard.len() as f64 / crate::audio::engine::SECOND);
    }

    fn loud(&self) -> Option<Loud> {
        Some(self.loud)
    }
}

/// The outputs that go to a row's Left and Right where this one is chosen for it: a Sound Out's two
/// sides where it has two, and otherwise the one.
pub fn sides(graph: &Graph, from: PortRef) -> [Option<PortRef>; 2] {
    let two = graph.get(from.node).is_some_and(|node| {
        let ends = matches!(node.def.sound, Some(Role::Ends(_)));
        let right = PortRef::new(from.node, soundout::RIGHT);
        ends && graph.source_of(right).is_some()
    });
    let right = two.then_some(PortRef::new(from.node, soundout::RIGHT_OUT));
    match right {
        Some(right) => [
            Some(PortRef::new(from.node, soundout::LEFT_OUT)),
            Some(right),
        ],
        None => [Some(from), None],
    }
}

/// The nodes that take a sound in from outside, which a row offers to make.
pub static OUTSIDE: [&NodeDef; 2] = [&super::audioin::DEF, &super::maininput::DEF];

/// How a node that takes a sound in from outside lets it be heard by itself.
pub enum Own {
    /// By the Main Input's own Monitor.
    Main,
    /// By this number of the node's.
    Monitor(&'static str),
}

/// That of this node, where it is one.
pub fn own(node: &Node) -> Option<Own> {
    if std::ptr::eq(node.def, &raw const super::maininput::DEF) {
        return Some(Own::Main);
    }
    let is_in = std::ptr::eq(node.def, &raw const super::audioin::DEF);
    is_in.then_some(Own::Monitor("monitor"))
}

/// The inputs from outside that are heard in what comes to this node, over cables that carry sound.
pub fn ears(graph: &Graph, node: NodeId) -> Vec<Whose> {
    let mut seen = std::collections::HashSet::new();
    let mut stack = vec![node];
    let mut found = Vec::new();
    while let Some(id) = stack.pop() {
        let Some(node) = graph.get(id).filter(|_| seen.insert(id)) else {
            continue;
        };
        found.extend(own(node).map(|own| match own {
            Own::Main => Whose::Main,
            Own::Monitor(_) => Whose::Node(id),
        }));
        for cable in graph.cables_into(id) {
            let ty = graph
                .get(cable.from.node)
                .and_then(|n| n.output(cable.from.key));
            if ty.is_some_and(|out| out.ty.is_sound()) {
                stack.push(cable.from.node);
            }
        }
    }
    found
}
