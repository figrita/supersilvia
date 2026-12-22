// SPDX-License-Identifier: AGPL-3.0-or-later

//! One line out of several, by number: lyrics, a set list, the slides of a talk.
//!
//! The lines are one text, not a list of texts, so a program that sends its words down one cable
//! can send them all. The number is read as Get's Index is: 0 is the first line and one past the
//! last wraps round to it.

use crate::graph::NodeId;
use crate::graph::PortType::{Text, UniformNumber};
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, InputDef, NodeDef, OutputDef, OutputKind, TickContext,
    ValueDef, ValueKind, list,
};

/// How far the Index knob reaches; a cable reaches any line there is.
const KNOB: f32 = 99.0;

pub static DEF: NodeDef = NodeDef {
    slug: "pickline",
    category: Category::Text,
    icon: "👉",
    label: "Pick Line",
    tooltip: "One line of the text in the box. Index 0 is the first, and one past the last \
              wraps round to the first: count with a Counter to step through lyrics or a set \
              list. A blank line says nothing.",
    width: Some(232.0),
    inputs: &[
        InputDef {
            key: "lines",
            label: "Lines",
            ty: Text,
            control: Control::None,
        },
        InputDef {
            key: "index",
            label: "Index",
            ty: UniformNumber,
            control: Control::num(0.0, 0.0, KNOB, 1.0, ""),
        },
    ],
    outputs: &[OutputDef {
        key: "text",
        label: "Text",
        ty: Text,
        kind: OutputKind::Text,
        ..OutputDef::EMPTY
    }],
    values: &[ValueDef {
        key: "lines",
        label: "",
        kind: ValueKind::Text {
            rows: 6,
            placeholder: "one\nto\na line",
            default: "",
        },
    }],
    cpu: Some(CpuDef {
        create: || Box::new(PickLine),
        integrates: false,
        live: false,
    }),
    ..NodeDef::EMPTY
};

struct PickLine;

impl CpuNode for PickLine {
    fn reset(&mut self) {}

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let line = pick(ctx.text(id, "lines"), ctx.input(id, "index")).to_string();
        ctx.publish_text(id, "text", &line);
    }
}

/// The line of `lines` at `index`, and nothing out of no lines.
fn pick(lines: &str, index: f64) -> &str {
    list::at(lines.lines().count(), index)
        .and_then(|at| lines.lines().nth(at))
        .unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::pick;

    #[test]
    fn an_index_picks_its_line_and_wraps_round() {
        let song = "first\nsecond\n\nfourth\n";
        for (index, want) in [
            (0.0, "first"),
            (1.4, "second"),
            (2.0, ""),
            (3.0, "fourth"),
            (4.0, "first"),
            (-1.0, "fourth"),
            (f64::NAN, "first"),
        ] {
            assert_eq!(pick(song, index), want, "{index}");
        }
        assert_eq!(pick("", 3.0), "");
        assert_eq!(pick("a\r\nb", 0.0), "a");
    }
}
