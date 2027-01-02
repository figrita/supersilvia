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
//! 1. A file of its own, with a `NodeDef` with a [`knob`] for each number, a [`moved`] for one a sound
//!    may move, an [`input`] for a sound, and [`OUTPUT`], its one output.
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

pub mod amp;
pub mod analogkit;
pub mod autowah;
#[cfg(test)]
pub mod bench;
pub mod bitcrusher;
pub mod chorus;
mod circuit;
pub mod compressor;
pub mod computerbass;
pub mod cozytones;
pub mod dirt;
pub mod drumsampler;
pub mod echo;
pub mod envelope;
pub mod filter;
pub mod flanger;
pub mod fmsynth;
pub mod fourtrack;
pub mod gatestonotes;
pub mod graphiceq;
pub mod harmony;
pub mod hiss;
mod ladder;
pub mod lastnote;
pub mod limiter;
mod line;
pub mod listen;
pub mod notes;
pub mod notestogates;
pub mod organ;
pub mod patch;
pub mod phaser;
pub mod pianoroll;
mod pitch;
pub mod pitchshifter;
pub mod pitchsnap;
pub mod polymini;
mod read;
pub mod reverb;
pub mod rotary;
pub mod slicer;
pub mod soundout;
mod spring;
pub mod tape;
pub mod tone;
pub mod tremolo;
pub mod tuner;
pub mod vocoder;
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
    /// One sound too, and it hears each note that comes to it by itself: a whole instrument with one
    /// speaker, where what one note does is heard in the others.
    Plays(MakeUnit),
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
            Self::Makes(make) | Self::Adds(make) | Self::Plays(make) => Some(*make),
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

/// A number, which every knob is but the few a sound does something worth hearing to: [`moved`]. It
/// takes a list too, an item for each voice ([`super::NodeDef::port_defs`]), and gets where it goes
/// in a line, so it never clicks.
const fn knob(key: &'static str, label: &'static str, control: Control) -> InputDef {
    InputDef {
        key,
        label,
        ty: PortType::UniformNumber,
        control,
    }
}

/// A number a sound may move at every sample: how loud, how high, how bright or how fast a sound is,
/// for an envelope, a vibrato or a sweep. `a_sound_moves_only_what_is_worth_moving` lists them.
const fn moved(key: &'static str, label: &'static str, control: Control) -> InputDef {
    InputDef {
        ty: SoundNumber,
        ..knob(key, label, control)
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

#[cfg(test)]
mod tests {
    use crate::graph::PortType::SoundNumber;
    use crate::nodes::Control;

    /// **A sound moves only what is worth moving.** Every knob that takes a sound, in the whole
    /// registry: how loud, high, bright or fast a sound is, and how late an echo is. A stage of an
    /// envelope, a mix or a place in a file is a number.
    #[test]
    fn a_sound_moves_only_what_is_worth_moving() {
        let bare = |i: &super::InputDef| matches!(i.control, Control::None);
        let mut found: Vec<String> = Vec::new();
        for def in crate::nodes::REGISTRY {
            let inputs = def.inputs.iter().chain(def.hidden);
            let moved = inputs.filter(|i| i.ty == SoundNumber && !bare(i));
            found.extend(moved.map(|i| format!("{}.{}", def.slug, i.key)));
        }
        found.sort();
        let want = [
            "analogkit.level",
            "analogkit.pitch",
            "autowah.cutoff",
            "computerbass.cutoff",
            "computerbass.level",
            "cozytones.level",
            "cozytones.pitch",
            "drumsampler.cutoff",
            "drumsampler.level",
            "drumsampler.pitch",
            "echo.time",
            "filter.cutoff",
            "flanger.delay",
            "fmsynth.brightness",
            "fmsynth.level",
            "fmsynth.pitch",
            "fourtrack.level",
            "fourtrack.level1",
            "fourtrack.level2",
            "fourtrack.level3",
            "fourtrack.level4",
            "hiss.level",
            "organ.level",
            "organ.pitch",
            "phaser.center",
            "pitchshifter.shift",
            "polymini.cutoff",
            "polymini.level",
            "polymini.pitch",
            "soundout.level",
            "tape.level",
            "tape.pitch",
            "tape.speed",
            "tone.level",
            "tone.pitch",
        ];
        assert_eq!(found, want);
        // Every other triangle is a sound itself going in, with no knob to it.
        let mut whole: Vec<String> = Vec::new();
        for def in crate::nodes::REGISTRY {
            let inputs = def.inputs.iter();
            let sounds = inputs.filter(|i| i.ty == SoundNumber && bare(i));
            whole.extend(sounds.map(|i| format!("{}.{}", def.slug, i.key)));
        }
        whole.sort();
        let want = [
            "amp.input",
            "autowah.input",
            "bitcrusher.input",
            "chorus.input",
            "compressor.input",
            "compressor.sidechain",
            "dirt.input",
            "echo.input",
            "filter.input",
            "flanger.input",
            "fourtrack.track1",
            "fourtrack.track2",
            "fourtrack.track3",
            "fourtrack.track4",
            "graphiceq.input",
            "limiter.input",
            "listen.input",
            "phaser.input",
            "pitchshifter.input",
            "pitchsnap.input",
            "reverb.input",
            "rotary.input",
            "rowinput.left",
            "rowinput.right",
            "slicer.input",
            "soundout.left",
            "soundout.right",
            "tape.input",
            "tone.phase",
            "tremolo.input",
            "tuner.input",
            "vocoder.synth",
            "vocoder.voice",
        ];
        assert_eq!(whole, want);
    }

    /// A number of a node made to sound takes a number and a list, an item to each voice, and refuses
    /// a sound: a cable of one is offered a Listen.
    #[test]
    fn a_number_takes_a_list_and_no_sound() {
        use crate::graph::{Graph, PortRef};
        let mut graph = Graph::new();
        let mut add =
            |slug| crate::nodes::add_to_graph(&mut graph, slug, emath::Pos2::ZERO).unwrap();
        let (list, tone, drums) = (add("list"), add("tone"), add("drumsampler"));
        let decay = PortRef::new(drums, "decay");
        let sound = graph.connect(PortRef::new(tone, "sound"), decay);
        assert!(sound.is_err(), "{sound:?}");
        graph.connect(PortRef::new(list, "list"), decay).unwrap();
        let level = PortRef::new(drums, "level");
        graph.connect(PortRef::new(tone, "sound"), level).unwrap();
    }
}
