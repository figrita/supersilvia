// SPDX-License-Identifier: AGPL-3.0-or-later

//! The nodes that are about sound: what makes one, what changes one, and where one ends.
//!
//! **A sound is a number, at a rate** ([`crate::graph::Rate::Sound`]). So nothing here adds, scales
//! or bends one: Multiply is a volume and a ring modulator, Add is a mixer, a Formula is a
//! distortion, and a Last Frame holds the last sample. What is here is what those cannot say: a
//! thing with a pitch, a memory longer than a sample, a file, an ear.
//!
//! # Writing one
//!
//! [`hiss`] is the shortest whole one, and says each part as it comes. In short:
//!
//! 1. A file of its own, with a `NodeDef` whose inputs are `SoundNumber` where a sound may be
//!    cabled in, which takes a plain number and a knob too, and whose one output is [`OUTPUT`].
//! 2. A struct of what the node's options say and which inputs it reads, made from a [`Setup`],
//!    with [`Unit::step`]: one sample, from what is on the inputs and what it remembers.
//!    `State` is all it remembers. A block, a thread, an edit and a render are nobody's concern
//!    here, and nor is a chord: a cable may carry several sounds, and the node is then run once for
//!    each, with a `State` for each.
//! 3. `sound: Some(Role::Makes(|s| unit(...)))`, a line in `REGISTRY`, and one in `words.rs`.
//!
//! The functions a step may call are [`crate::audio::engine::wave`]'s and plain arithmetic, so a
//! film is the same on every machine. A step allocates nothing and waits for nothing.
//!
//! [`Setup`]: crate::audio::engine::Setup
//! [`Unit::step`]: crate::audio::engine::Unit::step

#[cfg(test)]
pub mod bench;
pub mod drumsampler;
pub mod echo;
pub mod envelope;
pub mod filter;
pub mod fmsynth;
pub mod hiss;
mod ladder;
mod line;
pub mod listen;
pub mod notes;
pub mod notestogates;
pub mod patch;
pub mod pianoroll;
pub mod pitchsnap;
pub mod polymini;
mod read;
pub mod reverb;
pub mod soundfile;
pub mod soundout;
pub mod tone;
mod voice;

use super::{Control, Group, InputDef, OptionDef, OptionKind, OutputDef, OutputKind};
use crate::audio::engine::MakeUnit;
use crate::graph::PortType::{self, SoundNumber};

/// What a node has to do with a sound.
#[derive(Clone, Copy)]
pub enum Role {
    /// It gives one on its one output, made by this.
    Makes(MakeUnit),
    /// The same, and where several sounds come in one cable it makes one of them all, added up: an
    /// echo of a chord is one echo.
    Adds(MakeUnit),
    /// It gives one that a node's tick has made, which hands it over
    /// ([`CpuNode::sounds`](super::CpuNode::sounds)).
    Brings,
    /// One ends in it.
    Ends(End),
}

/// Where a sound ends: the inputs it comes in by.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct End {
    pub left: &'static str,
    pub right: Option<&'static str>,
    pub level: Option<&'static str>,
    /// It goes to the speakers, rather than to the node alone.
    pub speaks: bool,
}

impl Default for End {
    fn default() -> Self {
        patch::ALONE
    }
}

impl Role {
    /// How the sound it gives is made, where it makes one.
    pub fn makes(&self) -> Option<MakeUnit> {
        match self {
            Self::Makes(make) | Self::Adds(make) => Some(*make),
            Self::Brings | Self::Ends(_) => None,
        }
    }
}

/// An input that takes a sound, with no knob.
pub(crate) const fn input(key: &'static str, label: &'static str) -> InputDef {
    InputDef {
        key,
        label,
        ty: SoundNumber,
        control: Control::None,
    }
}

/// A number a sound may move at every sample.
const fn knob(key: &'static str, label: &'static str, control: Control) -> InputDef {
    InputDef {
        key,
        label,
        ty: SoundNumber,
        control,
    }
}

/// The input of a node that is played: the pitch, gate and velocity of every note, down one cable
/// ([`crate::graph::NOTES`]).
const NOTES: InputDef = InputDef {
    key: "notes",
    label: "Notes",
    ty: PortType::Notes,
    control: Control::None,
};

/// The heading over those three as inputs of their own, for a patch that works each out.
const PLAYED: OptionDef =
    OptionDef::heading("played", "Pitch and Gate", false, OptionKind::Presentation);
const PLAYED_ROWS: &[Group] = &[Group {
    heading: PLAYED.key,
    rows: &crate::graph::NOTES,
}];

/// The choice of one note at a time, on a node with a Gate: the one struck last of those that are
/// held, whatever comes down the cable.
pub const MONO: OptionDef = OptionDef {
    key: "mono",
    label: "Play",
    default: super::OFF,
    choices: &[(super::OFF, "Poly"), (super::ON, "Mono")],
    kind: OptionKind::Runtime,
    in_region: true,
    ..OptionDef::EMPTY
};

/// The sound a node gives.
pub(crate) const OUTPUT: OutputDef = OutputDef {
    key: "sound",
    label: "Sound",
    ty: SoundNumber,
    kind: OutputKind::Sound,
    ..OutputDef::EMPTY
};
