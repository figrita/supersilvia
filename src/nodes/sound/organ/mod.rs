// SPDX-License-Identifier: AGPL-3.0-or-later

//! Drawbar Organ: three kinds of organ behind one set of nine drawbars.
//!
//! **A drawbar is how loud one overtone of every key is.** What an overtone is made of is the Type: a turning
//! wheel that is nearly a sine, or an oscillator that is divided down octave by octave ([`pitches`]).
//!
//! **Nothing starts when a key goes down.** Every pitch runs all the time and a key only lets it through, so
//! one that two notes share is in phase in both ([`voice`]). It is one instrument and not a voice for each
//! note ([`Role::Plays`]).
//!
//! # Where the numbers come from
//!
//! - **Published**: how the wheels are geared, the 91 of them and where the top ones come from, and how far over a key
//!   each drawbar is. How long the percussion lasts is as the open organ setBfree has it, 1 and 4 seconds to a
//!   thousandth, and so is that Soft is half as loud.
//! - **From memory**: 3 dB a step; that the lowest and the highest octave fold back, and where; the coils and
//!   capacitors of the vibrato's line, how quickly its scanner turns and which taps it has at each setting.
//! - **By ear**: what the two electronic ones are made of and their vibratos; how long a contact takes, how far
//!   apart nine of them are, which wheels leak into which and how much; how much a chord gives way.

pub mod pitches;
pub mod presets;
mod scanner;
mod voice;

use super::{OUTPUT, Role, knob, moved};
use crate::audio::engine::unit;
use crate::graph::PortType::Action;
use crate::nodes::{
    Category, Choices, Control, Family, Group, InputDef, NodeDef, OptionDef, OptionKind, Region,
};

pub const BARS: usize = 9;

/// The drawbars by their keys, from the lowest.
pub const KEYS: [&str; BARS] = [
    "bar16", "bar5", "bar8", "bar4", "bar2q", "bar2", "bar1t", "bar1q", "bar1",
];
/// And as they are written, as the length of an organ's pipe in feet.
pub const NAMES: [&str; BARS] = ["16", "5 1/3", "8", "4", "2 2/3", "2", "1 3/5", "1 1/3", "1"];

/// How far out a drawbar goes.
pub const MOST: f32 = 8.0;

const fn bar(place: usize, label: &'static str) -> InputDef {
    // A new one has the three that the most is played with.
    let default = if place < 3 { MOST } else { 0.0 };
    knob(
        KEYS[place],
        label,
        Control::num(default, 0.0, MOST, 1.0, ""),
    )
}

const ROWS: OptionDef = OptionDef::heading("drawbars", "Drawbars", false, OptionKind::Presentation);

/// The quick vibrato's rate, which has no port.
pub const NUMBERS: &[InputDef] = &[knob("rate", "Rate", Control::num(6.0, 3.0, 9.0, 0.1, "Hz"))];

pub const TYPES: Choices = &[
    ("tonewheel", "Tonewheel"),
    ("transistor", "Transistor"),
    ("combo", "Combo"),
];
pub const TONEWHEEL: usize = 0;
pub const COMBO: usize = 2;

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
    slug: "organ",
    category: Category::Sound,
    family: Some(Family::Instruments),
    icon: "🗝",
    label: "Drawbar Organ",
    tooltip: "Three organs with the same nine drawbars, each how loud one overtone is: pull it down for \
              more. Tonewheel is the one of church and jazz, Transistor and Combo are two of the sixties. \
              Tone is soft to bright on those, and clean to worn on the Tonewheel. Percussion sounds again \
              only once every key has been let go of. Cable Notes in to play it. How hard a key is struck \
              does not matter. Open Drawbars to cable something into one. \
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
        bar(0, "16'"),
        bar(1, "5 1/3'"),
        bar(2, "8'"),
        bar(3, "4'"),
        bar(4, "2 2/3'"),
        bar(5, "2'"),
        bar(6, "1 3/5'"),
        bar(7, "1 1/3'"),
        bar(8, "1'"),
        knob("tone", "Tone", Control::num(0.3, 0.0, 1.0, 0.01, "")),
        moved("level", "Level", Control::num(0.3, 0.0, 1.0, 0.01, "")),
    ],
    hidden: NUMBERS,
    row_headings: &[super::PLAYED.key, ROWS.key],
    groups: &[
        Group {
            heading: super::PLAYED.key,
            rows: &["pitch", "gate"],
        },
        Group {
            heading: ROWS.key,
            rows: &KEYS,
        },
    ],
    options: &[
        super::PLAYED,
        ROWS,
        choice("type", "Type", TYPES),
        choice("scanner", "Vibrato", scanner::SETTINGS),
        choice("vibrato", "Vibrato", &[("off", "Off"), ("on", "On")]),
        choice(
            "percussion",
            "Percussion",
            &[("off", "Off"), ("second", "2nd"), ("third", "3rd")],
        ),
        choice(
            "strength",
            "Percussion Level",
            &[("normal", "Normal"), ("soft", "Soft")],
        ),
        choice(
            "decay",
            "Percussion Decay",
            &[("fast", "Fast"), ("slow", "Slow")],
        ),
    ],
    outputs: &[OUTPUT],
    regions: &[Region::Organ],
    sound: Some(Role::Plays(|s| unit(voice::Organ::new(s)))),
    ..NodeDef::EMPTY
};

#[cfg(test)]
mod tests;
