// SPDX-License-Identifier: AGPL-3.0-or-later

//! Harmonize: more notes with each that is played, so far over or under it.
//!
//! Counted in steps of the scale, a third is major or minor as the key has it, so one finger plays the chords of
//! the key. Counted in semitones each is as far off whatever is played, as an organ's stops are.

use super::{CHORD, INPUT, KEY, Made, SCALE, Scale};
use crate::graph::NodeId;
use crate::graph::PortType::{ListNumber, UniformNumber};
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, Family, InputDef, NodeDef, OptionDef, OptionKind,
    TickContext, noterow,
};

const ADDED: [&str; 3] = ["add1", "add2", "add3"];
const VELOCITY: &str = "added";
const COUNTED: &str = "counted";
const SEMITONES: &str = "semitones";

const fn added(key: &'static str, label: &'static str, first: f32) -> InputDef {
    InputDef {
        key,
        label,
        ty: ListNumber,
        control: Control::num(first, -24.0, 24.0, 1.0, ""),
    }
}

pub static DEF: NodeDef = NodeDef {
    slug: "harmonize",
    category: Category::Sound,
    family: Some(Family::Notes),
    icon: "🍔",
    label: "Harmonize",
    tooltip: "Plays more notes with each note, so one key is a chord. Add 1, 2 and 3 say how far over \
              it each is, or under it below 0, and 0 adds nothing. In Scale Steps every chord is of \
              the key: 2 and 4 are a triad, and 6 makes it a seventh. In Semitones it is the same \
              chord wherever you play. A list adds a note for each of its items. Velocity is how \
              hard the added notes are played, of how hard you played. A list of pitches in Chord is \
              the scale instead: 1 is the next note of that chord over yours, and -1 the next under \
              it, so a tune is harmonized by the chords.",
    inputs: &[
        INPUT,
        CHORD,
        added(ADDED[0], "Add 1", 2.0),
        added(ADDED[1], "Add 2", 4.0),
        added(ADDED[2], "Add 3", 0.0),
        InputDef {
            key: VELOCITY,
            label: "Velocity",
            ty: UniformNumber,
            control: Control::num(0.8, 0.0, 1.0, 0.01, ""),
        },
    ],
    options: &[
        OptionDef {
            key: COUNTED,
            label: "Count In",
            default: "scale",
            choices: &[("scale", "Scale Steps"), (SEMITONES, "Semitones")],
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
        KEY,
        SCALE,
    ],
    outputs: noterow::OUTPUTS,
    cpu: Some(CpuDef {
        create: || Box::new(Harmonize::default()),
        integrates: false,
        live: false,
    }),
    ..NodeDef::EMPTY
};

#[derive(Default)]
struct Harmonize {
    made: Made,
}

impl CpuNode for Harmonize {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let rows = ADDED.map(|key| ctx.list(id, key).into_owned());
        let softer = ctx.input(id, VELOCITY).clamp(0.0, 1.0);
        let scale = Scale::of(id, ctx);
        let plain = ctx.option(id, COUNTED) == SEMITONES;
        self.made.pass(id, ctx, |held| {
            let mut made = vec![(0, held.number, held.velocity)];
            for (which, by) in (1..=u8::MAX).zip(rows.iter().flatten()) {
                let number = if plain {
                    held.number + by
                } else if scale.is_chord {
                    scale.beside(held.number, by.round() as i64)
                } else {
                    scale.step(held.number, by.round() as i64)
                };
                if number != held.number {
                    made.push((which, number, held.velocity * softer));
                }
            }
            made
        });
    }
}
