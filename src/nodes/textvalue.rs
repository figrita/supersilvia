// SPDX-License-Identifier: AGPL-3.0-or-later

//! One box of words, cabled wherever they are wanted: [`super::number`] for text.

use crate::graph::NodeId;
use crate::graph::PortType::Text;
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, InputDef, NodeDef, OutputDef, OutputKind, TickContext,
    ValueDef, ValueKind,
};

pub static DEF: NodeDef = NodeDef {
    slug: "textvalue",
    category: Category::Text,
    icon: "🔤",
    label: "Text Value",
    tooltip: "Words typed in one place and read wherever a cable reaches.",
    width: Some(232.0),
    inputs: &[InputDef {
        key: "words",
        label: "Words",
        ty: Text,
        control: Control::None,
    }],
    outputs: &[OutputDef {
        key: "text",
        label: "Text",
        ty: Text,
        kind: OutputKind::Text,
        ..OutputDef::EMPTY
    }],
    values: &[ValueDef {
        key: "words",
        label: "",
        kind: ValueKind::Text {
            rows: 2,
            placeholder: "the words",
            default: "",
        },
    }],
    cpu: Some(CpuDef {
        create: || Box::new(TextValue),
        integrates: false,
        live: false,
    }),
    ..NodeDef::EMPTY
};

struct TextValue;

impl CpuNode for TextValue {
    fn reset(&mut self) {}

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let words = ctx.text(id, "words").to_string();
        ctx.publish_text(id, "text", &words);
    }
}
