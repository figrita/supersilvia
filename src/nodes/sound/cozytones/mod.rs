// SPDX-License-Identifier: AGPL-3.0-or-later

//! Cozy Tones: the small home keyboard of 1981, with its twenty tones, its four settings of each and
//! its age.
//!
//! **A tone is two waves of sixteen steps** and how one gives way to the other, which is all the chip
//! in it knew ([`chip`]). The tones are [`tones`], measured and not sampled: every note is worked out.
//!
//! **What it plays through is a part of it** ([`circuit`]): a battery that sags, a speaker that has
//! come loose, and a board whose wires hear one another. At 0 each is not there.
//!
//! It is one instrument and not a voice for each note, so what one note does to the battery is heard in
//! the others ([`Role::Plays`]).

mod chip;
mod circuit;
pub mod tones;
mod voice;

use super::{OUTPUT, Role, knob, moved};
use crate::audio::engine::{Told, unit};
use crate::graph::NodeId;
use crate::graph::PortType::Action;
use crate::nodes::cpu::Levels;
use crate::nodes::{
    Category, Choices, Control, CpuDef, CpuNode, Family, InputDef, NodeDef, OptionDef, OptionKind,
    Region, TickContext,
};

pub use voice::drawn;

/// The numbers with no port, by their places in [`NUMBERS`].
pub const TOUCH: usize = 0;
pub const BATTERY: usize = 1;
pub const SPEAKER: usize = 2;
pub const NOISE: usize = 3;
pub const RATE: usize = 4;
pub const DEPTH: usize = 5;

const fn part(default: f32) -> Control {
    Control::num(default, 0.0, 1.0, 0.01, "")
}

pub const NUMBERS: &[InputDef] = &[
    knob("touch", "Touch", part(0.0)),
    knob("battery", "Low Battery", part(0.0)),
    knob("speaker", "Bad Speaker", part(0.0)),
    knob("crosstalk", "Crosstalk", part(0.0)),
    // What a tick of the vibrato's clock adds to its counter, and how many bits its number is moved up.
    knob("rate", "Rate", Control::num(4.0, 1.0, 32.0, 1.0, "")),
    knob("depth", "Depth", Control::num(0.0, 0.0, 6.0, 1.0, "")),
];

/// The two waves of a tone, A and B, as they are over the four turns that they repeat after.
pub fn waves(tone: usize, setting: usize) -> [[f64; 2]; 64] {
    let tone = &tones::TONES[tone];
    let turns = tone.mods[setting].turns.unwrap_or(tone.turns);
    chip::Waves::new(&tone.waves, tone.trick, turns).at
}

const fn choice(key: &'static str, label: &'static str, choices: Choices) -> OptionDef {
    OptionDef {
        key,
        label,
        default: choices[0].0,
        choices,
        kind: OptionKind::Runtime,
        in_region: true,
        ..OptionDef::EMPTY
    }
}

pub static DEF: NodeDef = NodeDef {
    slug: "cozytones",
    category: Category::Sound,
    family: Some(Family::Instruments),
    icon: "🛋",
    label: "Cozy Tones",
    tooltip: "A small home keyboard of 1981: twenty tones, each two waves that give way to one \
              another, with four settings of each and a vibrato. Cable notes in to play it, from a \
              row of a timeline's piano roll or a Notes node. Low Battery makes a loud note give \
              way and swell back, Bad Speaker tears it, and Crosstalk lets the rest of the board in. \
              Rate and Depth are the vibrato's: 4 and 0 are the keyboard's own, each Depth is twice \
              the one before, and a high Rate skips steps. \
              Several notes come out as one sound.",
    inputs: &[
        super::NOTES,
        moved(
            "pitch",
            "Pitch",
            Control::num_log(220.0, 20.0, 20_000.0, 0.01, "Hz"),
        ),
        InputDef {
            key: "gate",
            label: "Gate",
            ty: Action,
            control: Control::Press,
        },
        knob("velocity", "Velocity", part(0.8)),
        moved("level", "Level", part(0.3)),
    ],
    hidden: NUMBERS,
    row_headings: &[super::PLAYED.key],
    groups: super::PLAYED_ROWS,
    options: &[
        super::PLAYED,
        choice("tone", "Tone", tones::NAMES),
        super::MONO,
        choice("mod", "Mod", tones::MODS),
        choice(
            "vibrato",
            "Vibrato",
            &[
                ("off", "Off"),
                ("narrow", "Narrow"),
                ("wide", "Wide"),
                ("delayed", "Late"),
            ],
        ),
        choice(
            "release",
            "Release",
            &[
                ("off", "Off"),
                ("sustain", "Sustain"),
                ("reverb", "Reverb"),
                ("both", "Both"),
            ],
        ),
    ],
    outputs: &[OUTPUT],
    regions: &[Region::CozyTones],
    cpu: Some(CpuDef {
        create: || Box::new(Lights::default()),
        integrates: false,
        live: false,
    }),
    sound: Some(Role::Plays(|s| unit(voice::CozyTones::new(s)))),
    ..NodeDef::EMPTY
};

/// What [`Told::each`] says, by place: how loud each wave is in the loudest note, and how much is in
/// the battery.
pub const A: usize = 0;
pub const B: usize = 1;
pub const VOLTS: usize = 2;

/// The half that knows how loud it is.
#[derive(Default)]
struct Lights(Option<Told>);

impl CpuNode for Lights {
    fn reset(&mut self) {
        self.0 = None;
    }

    fn reset_in_place(&self) -> bool {
        true
    }

    fn tick(&mut self, _: NodeId, ctx: &mut TickContext<'_>) {
        self.0 = ctx.told();
    }

    fn levels(&self) -> Option<Levels> {
        self.0?.each
    }
}

#[cfg(test)]
mod tests;
