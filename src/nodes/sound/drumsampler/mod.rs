// SPDX-License-Identifier: AGPL-3.0-or-later

//! Drum Sampler: sixteen pads, each a sound from the project with an envelope, a filter, a drive and
//! a level of its own, played by an action a pad.
//!
//! One node and not a patch: a pad is a Tape, two Envelopes, a Filter, a Formula and a
//! Multiply, and sixteen of those is a hundred nodes that all say the same.
//!
//! **What belongs to one pad has no port.** Each of a pad's numbers is a hidden control, so it is
//! saved, undone and bound to MIDI as any, and is drawn once, for the pad that is picked
//! ([`Region::Pads`]). **What a cable moves is the kit's**: Level, Pitch, Cutoff and Decay are over
//! every pad's own, and a list there gives item 3 to pad 3 and leaves the pads past its end alone.
//!
//! **A pad is in the mix, or on an output of its own.** Out sends it to Left and Right, or to A, B or
//! C and nowhere else, so a reverb on the snare is a cable. Those three are one side, so Pan is not in
//! them.
//!
//! What plays them is [`voice`].

pub mod kit;
mod voice;

use super::{Role, knob, moved};
use crate::audio::engine::{EACH, Told, unit};
use crate::audio::samples::{CUT, Samples};
use crate::graph::PortType::{Action, SoundNumber};
use crate::graph::{Node, NodeId};
use crate::nodes::action::{Edge, Gate};
use crate::nodes::cpu::{Pad, Sample};
use crate::nodes::{
    Accepts, Category, Control, CpuDef, CpuNode, Family, Group, InputDef, NodeDef, OptionDef,
    OptionKind, OutputDef, OutputKind, Region, TickContext,
};
use std::path::PathBuf;
use std::sync::Arc;

/// How many pads there are, and how many are seen before the rest are unfolded.
pub const PADS: usize = 16;
pub const FIRST: usize = 8;
const _: () = assert!(PADS == EACH);

/// A pad's own numbers, by their places in [`Keys::numbers`].
pub const START: usize = 0;
pub const END: usize = 1;
pub const PITCH: usize = 2;
pub const BEND: usize = 3;
pub const BEND_TIME: usize = 4;
pub const DRIVE: usize = 5;
pub const LEVEL: usize = 6;
pub const PAN: usize = 7;
pub const ATTACK: usize = 8;
pub const DECAY: usize = 9;
pub const SUSTAIN: usize = 10;
pub const RELEASE: usize = 11;
pub const CUTOFF: usize = 12;
pub const RESONANCE: usize = 13;
pub const SWEEP: usize = 14;
pub const SWEEP_TIME: usize = 15;
pub const NUMBERS: usize = 16;

/// The names of one pad's input, options and numbers.
pub struct Keys {
    pub play: &'static str,
    pub file: &'static str,
    pub mode: &'static str,
    pub filter: &'static str,
    pub choke: &'static str,
    pub out: &'static str,
    pub numbers: [&'static str; NUMBERS],
}

/// The heading over the second eight pads.
pub const MORE: OptionDef =
    OptionDef::heading("more", "Pads 9 to 16", false, OptionKind::Presentation);

pub const MODES: crate::nodes::Choices = &[("once", "One Shot"), ("gate", "Gate")];
pub const FILTERS: crate::nodes::Choices = &[
    ("off", "Off"),
    ("lowpass", "Low"),
    ("highpass", "High"),
    ("bandpass", "Band"),
];
pub const CHOKES: crate::nodes::Choices = &[
    ("off", "Off"),
    ("1", "1"),
    ("2", "2"),
    ("3", "3"),
    ("4", "4"),
];
pub const OUTS: crate::nodes::Choices = &[("mix", "Mix"), ("a", "A"), ("b", "B"), ("c", "C")];

const fn pad(key: &'static str, label: &'static str) -> InputDef {
    InputDef {
        key,
        label,
        ty: Action,
        // Its button is its pad.
        control: Control::None,
    }
}

const fn choice(
    key: &'static str,
    label: &'static str,
    choices: crate::nodes::Choices,
) -> OptionDef {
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

const fn sound(key: &'static str, label: &'static str) -> OutputDef {
    OutputDef {
        key,
        label,
        ty: SoundNumber,
        kind: OutputKind::Sound,
        ..OutputDef::EMPTY
    }
}

macro_rules! pads {
    ($($n:literal)*) => {
        /// Every pad's names.
        pub static KEYS: [Keys; PADS] = [$(Keys {
            play: concat!("pad", $n),
            file: concat!("pad", $n, "File"),
            mode: concat!("pad", $n, "Mode"),
            filter: concat!("pad", $n, "Filter"),
            choke: concat!("pad", $n, "Choke"),
            out: concat!("pad", $n, "Out"),
            numbers: [
                concat!("pad", $n, "Start"),
                concat!("pad", $n, "End"),
                concat!("pad", $n, "Pitch"),
                concat!("pad", $n, "Bend"),
                concat!("pad", $n, "BendTime"),
                concat!("pad", $n, "Drive"),
                concat!("pad", $n, "Level"),
                concat!("pad", $n, "Pan"),
                concat!("pad", $n, "Attack"),
                concat!("pad", $n, "Decay"),
                concat!("pad", $n, "Sustain"),
                concat!("pad", $n, "Release"),
                concat!("pad", $n, "Cutoff"),
                concat!("pad", $n, "Resonance"),
                concat!("pad", $n, "Sweep"),
                concat!("pad", $n, "SweepTime"),
            ],
        }),*];

        const OWN: &[InputDef] = &[$(
            knob(concat!("pad", $n, "Start"), "Start", Control::num(0.0, 0.0, 1.0, 0.001, "")),
            knob(concat!("pad", $n, "End"), "End", Control::num(1.0, 0.0, 1.0, 0.001, "")),
            knob(concat!("pad", $n, "Pitch"), "Pitch", Control::num(0.0, -24.0, 24.0, 1.0, "st")),
            knob(concat!("pad", $n, "Bend"), "Bend", Control::num(0.0, -48.0, 48.0, 1.0, "st")),
            knob(concat!("pad", $n, "BendTime"), "Bend Time", Control::num_log(0.08, 0.005, 2.0, 0.001, "s")),
            knob(concat!("pad", $n, "Drive"), "Drive", Control::num(0.0, 0.0, 1.0, 0.01, "")),
            knob(concat!("pad", $n, "Level"), "Level", Control::num(1.0, 0.0, 2.0, 0.01, "")),
            knob(concat!("pad", $n, "Pan"), "Pan", Control::num(0.0, -1.0, 1.0, 0.01, "")),
            knob(concat!("pad", $n, "Attack"), "Attack", Control::num(0.0, 0.0, 1.0, 0.001, "s")),
            knob(concat!("pad", $n, "Decay"), "Decay", Control::num_log(0.5, 0.01, 10.0, 0.001, "s")),
            knob(concat!("pad", $n, "Sustain"), "Sustain", Control::num(1.0, 0.0, 1.0, 0.01, "")),
            knob(concat!("pad", $n, "Release"), "Release", Control::num_log(0.05, 0.003, 5.0, 0.001, "s")),
            knob(concat!("pad", $n, "Cutoff"), "Cutoff", Control::num_log(1000.0, 20.0, 20_000.0, 1.0, "Hz")),
            knob(concat!("pad", $n, "Resonance"), "Resonance", Control::num_log(0.707, 0.5, 20.0, 0.01, "")),
            knob(concat!("pad", $n, "Sweep"), "Sweep", Control::num(0.0, -8.0, 8.0, 0.1, "oct")),
            knob(concat!("pad", $n, "SweepTime"), "Sweep Time", Control::num_log(0.2, 0.005, 5.0, 0.001, "s")),
        )*];

        const OPTIONS: &[OptionDef] = &[
            MORE,
            $(
                OptionDef {
                    key: concat!("pad", $n, "File"),
                    label: concat!("Pad ", $n),
                    kind: OptionKind::Asset,
                    accepts: Accepts::AUDIO,
                    in_region: true,
                    ..OptionDef::EMPTY
                },
                choice(concat!("pad", $n, "Mode"), "Mode", MODES),
                choice(concat!("pad", $n, "Filter"), "Filter", FILTERS),
                choice(concat!("pad", $n, "Choke"), "Choke", CHOKES),
                choice(concat!("pad", $n, "Out"), "Out", OUTS),
            )*
        ];
    };
}
pads!(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16);

pub static DEF: NodeDef = NodeDef {
    slug: "drumsampler",
    category: Category::Sound,
    family: Some(Family::Instruments),
    icon: "🪘",
    label: "Drum Sampler",
    tooltip: "A drum machine's pads. Drop a sound on one, and it plays when its input fires, or a \
              hand presses it. Click a pad to set it below: its part of the file, its pitch, its \
              envelope, its filter. Pads with the same Choke cut one another short. Out takes a \
              pad out of the mix to an output of its own. Level, Pitch, Cutoff and Decay are for \
              all pads, and a list there gives each pad its own.",
    inputs: &[
        pad("pad1", "Pad 1"),
        pad("pad2", "Pad 2"),
        pad("pad3", "Pad 3"),
        pad("pad4", "Pad 4"),
        pad("pad5", "Pad 5"),
        pad("pad6", "Pad 6"),
        pad("pad7", "Pad 7"),
        pad("pad8", "Pad 8"),
        pad("pad9", "Pad 9"),
        pad("pad10", "Pad 10"),
        pad("pad11", "Pad 11"),
        pad("pad12", "Pad 12"),
        pad("pad13", "Pad 13"),
        pad("pad14", "Pad 14"),
        pad("pad15", "Pad 15"),
        pad("pad16", "Pad 16"),
        moved("level", "Level", Control::num(0.5, 0.0, 1.0, 0.01, "")),
        moved("pitch", "Pitch", Control::num(0.0, -24.0, 24.0, 1.0, "st")),
        moved("cutoff", "Cutoff", Control::num(0.0, -8.0, 8.0, 0.1, "oct")),
        knob(
            "decay",
            "Decay",
            Control::num_log(1.0, 0.05, 4.0, 0.01, "x"),
        ),
    ],
    hidden: OWN,
    options: OPTIONS,
    row_headings: &[MORE.key],
    row_name: Some(|node, key| {
        let keys = KEYS.iter().find(|keys| keys.play == key)?;
        sound_on(node, keys)
    }),
    groups: &[Group {
        heading: MORE.key,
        rows: &[
            "pad9", "pad10", "pad11", "pad12", "pad13", "pad14", "pad15", "pad16",
        ],
    }],
    outputs: &[
        sound("left", "Left"),
        sound("right", "Right"),
        sound("a", "A"),
        sound("b", "B"),
        sound("c", "C"),
    ],
    regions: &[Region::Pads],
    cpu: Some(CpuDef {
        create: || Box::new(Kit::default()),
        integrates: true,
        live: false,
    }),
    sound: Some(Role::Adds(|s| unit(voice::DrumSampler::new(s)))),
    ..NodeDef::EMPTY
};

/// The sound on a pad, as it is written there: its file without the folder or the ending.
pub fn sound_on<'a>(node: &'a Node, keys: &Keys) -> Option<&'a str> {
    let file = std::path::Path::new(node.option(keys.file));
    file.file_stem()?.to_str()
}

/// How many pads of a node are seen: the second eight are unfolded with their inputs.
pub fn seen(node: &Node) -> usize {
    if node.option(MORE.key) == crate::nodes::ON {
        PADS
    } else {
        FIRST
    }
}

/// The outputs a pad is heard on: the left, and the right where it has one.
pub fn heard_on(node: &Node, pad: usize) -> (&'static str, Option<&'static str>) {
    match node.option(KEYS[pad].out) {
        "a" => ("a", None),
        "b" => ("b", None),
        "c" => ("c", None),
        _ => ("left", Some("right")),
    }
}

/// How long a pad is lit after a hit, in seconds.
const LIT: f64 = 0.25;

/// The half that knows of the files, and of when each pad was hit.
#[derive(Default)]
struct Kit {
    pads: [Held; PADS],
    told: Option<Told>,
    now: f64,
}

#[derive(Default)]
struct Held {
    wanted: Option<PathBuf>,
    samples: Option<Samples>,
    hand: Gate,
    hit: Option<f64>,
}

impl CpuNode for Kit {
    fn reset(&mut self) {
        self.told = None;
        for pad in &mut self.pads {
            pad.hit = None;
        }
    }

    fn reset_in_place(&self) -> bool {
        true
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        self.told = ctx.told();
        self.now = ctx.elapsed;
        for (pad, keys) in self.pads.iter_mut().zip(&KEYS) {
            let file = ctx.path(id, keys.file);
            if pad.wanted != file {
                pad.samples = ctx.samples(id, keys.file);
                pad.wanted = file;
            }
            if ctx.downs(id, keys.play, &mut pad.hand) > 0 {
                pad.hit = Some(self.now);
            }
        }
    }

    fn error(&self) -> Option<String> {
        self.pads.iter().enumerate().find_map(|(i, pad)| {
            let why = pad.samples.as_ref()?.landed()?.err()?;
            Some(format!("Pad {}: {why}", i + 1))
        })
    }

    fn status(&self) -> Option<String> {
        if self.waiting() {
            return Some("reading".to_owned());
        }
        self.pads.iter().enumerate().find_map(|(i, pad)| {
            let is_cut = pad.samples.as_ref()?.is_cut();
            is_cut.then(|| format!("Pad {}: {CUT}", i + 1))
        })
    }

    fn waiting(&self) -> bool {
        let mut samples = self.pads.iter().filter_map(|pad| pad.samples.as_ref());
        samples.any(|samples| samples.landed().is_none())
    }

    fn preparing(&self) -> bool {
        self.waiting()
    }

    fn pads(&self) -> Option<Vec<Pad>> {
        let each = self.told.and_then(|told| told.each);
        let pads = self.pads.iter().enumerate().map(|(i, pad)| Pad {
            sample: pad.samples.as_ref().map(|samples| Sample {
                wave: samples.landed().map(|landed| match landed {
                    Err(why) => Err(why.to_string()),
                    Ok(_) => Ok(samples.wave().map(Arc::clone).unwrap_or_default()),
                }),
                part: None,
                records: false,
            }),
            lit: pad.hit.map_or(0.0, |hit| {
                (1.0 - (self.now - hit) / LIT).clamp(0.0, 1.0) as f32
            }),
            place: each.map(|each| each[i]).filter(|at| *at >= 0.0),
        });
        Some(pads.collect())
    }
}

/// An action goes down.
fn is_down(edge: Option<Edge>) -> bool {
    edge == Some(Edge::Down)
}

#[cfg(test)]
mod tests;
