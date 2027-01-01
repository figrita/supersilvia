// SPDX-License-Identifier: AGPL-3.0-or-later

//! Mirror Notes: what goes up goes down, round the middle of a key.
//!
//! The middle is between the minor third and the major, so the key note and its fifth change places and every major chord
//! is a minor one. It is Ernst Levy's *negative harmony*: G7 to C comes out as D half diminished to C
//! minor, which leads home as strongly the other way round.

use super::{INPUT, KEY, Made, key};
use crate::graph::NodeId;
use crate::graph::PortType::UniformNumber;
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, Family, InputDef, NodeDef, OptionDef, OptionKind,
    TickContext, noterow,
};

const CENTER: &str = "center";
const WHERE: &str = "where";
const FLIP: &str = "flip";

pub static DEF: NodeDef = NodeDef {
    slug: "mirrornotes",
    category: Category::Sound,
    family: Some(Family::Notes),
    icon: "🤸",
    label: "Mirror Notes",
    tooltip: "Turns harmony upside down. Major chords come out minor and minor ones major, and a tune \
              that goes up goes down. It mirrors around the middle of the key, which is called \
              negative harmony, and Center moves the mirror by semitones. Near mirrors \
              each octave by itself, so chords stay where you play them. Flip puts low notes high and high \
              notes low.",
    inputs: &[
        INPUT,
        InputDef {
            key: CENTER,
            label: "Center",
            ty: UniformNumber,
            control: Control::num(0.0, -12.0, 12.0, 0.5, "st"),
        },
    ],
    options: &[
        KEY,
        OptionDef {
            key: WHERE,
            label: "Octave",
            default: "near",
            choices: &[("near", "Near"), (FLIP, "Flip")],
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
    ],
    outputs: noterow::OUTPUTS,
    cpu: Some(CpuDef {
        create: || Box::new(MirrorNotes::default()),
        integrates: false,
        live: false,
    }),
    ..NodeDef::EMPTY
};

/// The middle of a key, by how far it is over C: half way from the minor third to the major, in the octave of
/// middle C or, for the higher keys, the one under it.
pub(super) fn middle(key: f64) -> f64 {
    let low = if key > 6.0 { 48.0 } else { 60.0 };
    low + key + 3.5
}

/// A note on the other side of `center`. Where it is to be `near`, of the center in the octave nearest to it, which
/// is the same note in another octave: a chord that is close together stays so, wherever it is played.
pub(super) fn mirrored(number: f64, center: f64, near: bool) -> f64 {
    let center = if near {
        center + 12.0 * ((number - center) / 12.0).round()
    } else {
        center
    };
    2.0 * center - number
}

#[derive(Default)]
struct MirrorNotes {
    made: Made,
}

impl CpuNode for MirrorNotes {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let center = middle(key(id, ctx)) + ctx.input(id, CENTER);
        let near = ctx.option(id, WHERE) != FLIP;
        self.made.pass(id, ctx, |held| {
            vec![(0, mirrored(held.number, center, near), held.velocity)]
        });
    }
}
