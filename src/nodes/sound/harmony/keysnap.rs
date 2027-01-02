// SPDX-License-Identifier: AGPL-3.0-or-later

//! Key Snap: every note moved to the nearest of a scale, and from there by steps of it.
//!
//! A held note follows, so a number that moves at Transpose or Steps climbs the scale and never leaves
//! it, and so does the pitch wheel.

use super::{CHORD, INPUT, KEY, Made, SCALE, Scale};
use crate::graph::NodeId;
use crate::graph::PortType::UniformNumber;
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, Family, InputDef, NodeDef, OptionDef, OptionKind,
    TickContext, noterow,
};

const TRANSPOSE: &str = "transpose";
const BY: &str = "steps";
const OTHERS: &str = "others";
const DROP: &str = "drop";

pub static DEF: NodeDef = NodeDef {
    slug: "keysnap",
    category: Category::Sound,
    family: Some(Family::Notes),
    icon: "🔐",
    label: "Key Snap",
    tooltip: "Moves every note to the nearest one of a key and scale, so nothing you play is out of \
              it. Transpose is in semitones and comes before that. Steps moves along the scale \
              after it: 2 is a third, 7 an octave. Cable a number into either and held notes climb. \
              Drop leaves out what is not in the scale. A list of pitches in Chord is the \
              scale instead: cable in a Chord's, and every note you play is one of its.",
    inputs: &[
        INPUT,
        CHORD,
        InputDef {
            key: TRANSPOSE,
            label: "Transpose",
            ty: UniformNumber,
            control: Control::num(0.0, -36.0, 36.0, 1.0, "st"),
        },
        InputDef {
            key: BY,
            label: "Steps",
            ty: UniformNumber,
            control: Control::num(0.0, -21.0, 21.0, 1.0, ""),
        },
    ],
    options: &[
        KEY,
        SCALE,
        OptionDef {
            key: OTHERS,
            label: "Other Notes",
            default: "move",
            choices: &[("move", "Move"), (DROP, "Drop")],
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
    ],
    outputs: noterow::OUTPUTS,
    cpu: Some(CpuDef {
        create: || Box::new(KeySnap::default()),
        integrates: false,
        live: false,
    }),
    ..NodeDef::EMPTY
};

#[derive(Default)]
struct KeySnap {
    made: Made,
}

impl CpuNode for KeySnap {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let transpose = ctx.input(id, TRANSPOSE);
        let by = ctx.input(id, BY).round() as i64;
        let drops = ctx.option(id, OTHERS) == DROP;
        let scale = Scale::of(id, ctx);
        self.made.pass(id, ctx, |held| {
            let number = held.number + transpose;
            if drops && !scale.has(number) {
                return Vec::new();
            }
            let number = scale.step(scale.nearest(number), by);
            vec![(0, number, held.velocity)]
        });
    }
}
