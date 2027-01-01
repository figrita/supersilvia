// SPDX-License-Identifier: AGPL-3.0-or-later

//! FM Synth: six sines that bend one another, wired thirty-two ways, as a Yamaha DX7's are.
//!
//! One node and not a patch: the same out of Tones is six Tones, six Envelopes and a dozen Formulas,
//! and another algorithm is all its cables again. The *FM electric piano* example is that patch.
//!
//! **Its numbers are a DX7's own**, 0 to 99 for the most part, so a sound made for one is written down
//! here as it is there. An operator's numbers, the LFO's and the pitch envelope's have no port: each is
//! a hidden control, so it is saved, undone and bound to MIDI as any, and is drawn for the operator
//! that is picked ([`Region::Fm`]).
//!
//! **It is one voice, and a list plays it as many times**: notes cabled in are its Pitch, Velocity and Gate,
//! which each take a cable of their own too, under a heading.
//!
//! What it sounds like is [`voice`], the ways of wiring are [`algorithms`], and what it can be set to
//! at one press is [`presets`].

pub mod algorithms;
pub mod presets;
pub mod voice;

use super::{OUTPUT, Role, knob, moved};
use crate::audio::engine::{Told, unit};
use crate::graph::NodeId;
use crate::graph::PortType::Action;
use crate::nodes::cpu::Levels;
use crate::nodes::{
    Category, Choices, Control, CpuDef, CpuNode, Family, InputDef, NodeDef, OptionDef, OptionKind,
    Region, TickContext,
};
use presets::PRESETS;

pub const OPERATORS: usize = 6;

/// An operator's own numbers, by their places in [`Keys::numbers`].
pub const RATE: usize = 0;
pub const LEVEL_AT: usize = 4;
pub const BREAK: usize = 8;
pub const LEFT: usize = 9;
pub const RIGHT: usize = 10;
pub const RATE_KEY: usize = 11;
pub const TREMOLO: usize = 12;
pub const VELOCITY: usize = 13;
pub const LEVEL: usize = 14;
pub const COARSE: usize = 15;
pub const FINE: usize = 16;
pub const DETUNE: usize = 17;
pub const NUMBERS: usize = 18;

/// The whole voice's numbers, by their places in [`WHOLE`].
pub const ALGORITHM: usize = 0;
pub const FEEDBACK: usize = 1;
pub const TRANSPOSE: usize = 2;
pub const LFO_SPEED: usize = 3;
pub const LFO_DELAY: usize = 4;
pub const LFO_PITCH: usize = 5;
pub const LFO_LEVEL: usize = 6;
pub const VIBRATO: usize = 7;
pub const PITCH_RATE: usize = 8;
pub const PITCH_LEVEL: usize = 12;
pub const WHOLES: usize = 16;

/// The names of one operator's options and numbers.
pub struct Keys {
    pub on: &'static str,
    pub mode: &'static str,
    pub left: &'static str,
    pub right: &'static str,
    pub numbers: [&'static str; NUMBERS],
}

pub const WHOLE: [&str; WHOLES] = [
    "algorithm",
    "feedback",
    "transpose",
    "lfoSpeed",
    "lfoDelay",
    "lfoPitch",
    "lfoLevel",
    "vibrato",
    "pitchRate1",
    "pitchRate2",
    "pitchRate3",
    "pitchRate4",
    "pitchLevel1",
    "pitchLevel2",
    "pitchLevel3",
    "pitchLevel4",
];

pub const PRESET: &str = "preset";
pub const WAVE: &str = "lfoWave";
pub const LFO_SYNC: &str = "lfoSync";
pub const KEY_SYNC: &str = "keySync";

pub const ONS: Choices = &[("off", "Off"), ("on", "On")];
pub const MODES: Choices = &[("ratio", "Ratio"), ("fixed", "Hz")];
/// In a DX7's own order, which [`voice`] reads them by.
pub const CURVES: Choices = &[
    ("-lin", "-Lin"),
    ("-exp", "-Exp"),
    ("+exp", "+Exp"),
    ("+lin", "+Lin"),
];
pub const WAVES: Choices = &[
    ("triangle", "Triangle"),
    ("down", "Saw down"),
    ("up", "Saw up"),
    ("square", "Square"),
    ("sine", "Sine"),
    ("random", "Random"),
];

const fn choice(key: &'static str, label: &'static str, choices: Choices, at: usize) -> OptionDef {
    OptionDef {
        key,
        label,
        default: choices[at].0,
        choices,
        kind: OptionKind::Runtime,
        in_region: true,
        ..OptionDef::EMPTY
    }
}

/// A whole number of a voice, from `low` to `high`.
const fn whole(
    key: &'static str,
    label: &'static str,
    start: i16,
    low: f32,
    high: f32,
    unit: &'static str,
) -> InputDef {
    knob(key, label, Control::num(start as f32, low, high, 1.0, unit))
}

/// What a new node's operator starts with: the first preset's.
const fn first(op: usize, number: usize) -> i16 {
    PRESETS[0].patch.operators[op].numbers[number]
}

const fn first_whole(number: usize) -> i16 {
    PRESETS[0].patch.whole[number]
}

macro_rules! operators {
    ($($n:literal $i:literal)*) => {
        /// Every operator's names.
        pub static KEYS: [Keys; OPERATORS] = [$(Keys {
            on: concat!("op", $n, "On"),
            mode: concat!("op", $n, "Mode"),
            left: concat!("op", $n, "LeftCurve"),
            right: concat!("op", $n, "RightCurve"),
            numbers: [
                concat!("op", $n, "Rate1"),
                concat!("op", $n, "Rate2"),
                concat!("op", $n, "Rate3"),
                concat!("op", $n, "Rate4"),
                concat!("op", $n, "Level1"),
                concat!("op", $n, "Level2"),
                concat!("op", $n, "Level3"),
                concat!("op", $n, "Level4"),
                concat!("op", $n, "Break"),
                concat!("op", $n, "Left"),
                concat!("op", $n, "Right"),
                concat!("op", $n, "RateKey"),
                concat!("op", $n, "Tremolo"),
                concat!("op", $n, "Velocity"),
                concat!("op", $n, "Level"),
                concat!("op", $n, "Coarse"),
                concat!("op", $n, "Fine"),
                concat!("op", $n, "Detune"),
            ],
        }),*];

        const OWN: &[InputDef] = &[
            $(
                whole(concat!("op", $n, "Rate1"), "Rate 1", first($i, 0), 0.0, 99.0, ""),
                whole(concat!("op", $n, "Rate2"), "Rate 2", first($i, 1), 0.0, 99.0, ""),
                whole(concat!("op", $n, "Rate3"), "Rate 3", first($i, 2), 0.0, 99.0, ""),
                whole(concat!("op", $n, "Rate4"), "Rate 4", first($i, 3), 0.0, 99.0, ""),
                whole(concat!("op", $n, "Level1"), "Level 1", first($i, 4), 0.0, 99.0, ""),
                whole(concat!("op", $n, "Level2"), "Level 2", first($i, 5), 0.0, 99.0, ""),
                whole(concat!("op", $n, "Level3"), "Level 3", first($i, 6), 0.0, 99.0, ""),
                whole(concat!("op", $n, "Level4"), "Level 4", first($i, 7), 0.0, 99.0, ""),
                whole(concat!("op", $n, "Break"), "Break", first($i, BREAK), 0.0, 99.0, ""),
                whole(concat!("op", $n, "Left"), "Left", first($i, LEFT), 0.0, 99.0, ""),
                whole(concat!("op", $n, "Right"), "Right", first($i, RIGHT), 0.0, 99.0, ""),
                whole(concat!("op", $n, "RateKey"), "Rate Key", first($i, RATE_KEY), 0.0, 7.0, ""),
                whole(concat!("op", $n, "Tremolo"), "Tremolo", first($i, TREMOLO), 0.0, 3.0, ""),
                whole(concat!("op", $n, "Velocity"), "Velocity", first($i, VELOCITY), 0.0, 7.0, ""),
                whole(concat!("op", $n, "Level"), "Level", first($i, LEVEL), 0.0, 99.0, ""),
                whole(concat!("op", $n, "Coarse"), "Coarse", first($i, COARSE), 0.0, 31.0, ""),
                whole(concat!("op", $n, "Fine"), "Fine", first($i, FINE), 0.0, 99.0, ""),
                whole(concat!("op", $n, "Detune"), "Detune", first($i, DETUNE), -7.0, 7.0, ""),
            )*
            whole("algorithm", "Algorithm", first_whole(ALGORITHM), 1.0, 32.0, ""),
            whole("feedback", "Feedback", first_whole(FEEDBACK), 0.0, 7.0, ""),
            whole("transpose", "Transpose", first_whole(TRANSPOSE), -24.0, 24.0, "st"),
            whole("lfoSpeed", "LFO Speed", first_whole(LFO_SPEED), 0.0, 99.0, ""),
            whole("lfoDelay", "LFO Delay", first_whole(LFO_DELAY), 0.0, 99.0, ""),
            whole("lfoPitch", "LFO to Pitch", first_whole(LFO_PITCH), 0.0, 99.0, ""),
            whole("lfoLevel", "LFO to Level", first_whole(LFO_LEVEL), 0.0, 99.0, ""),
            whole("vibrato", "Vibrato", first_whole(VIBRATO), 0.0, 7.0, ""),
            whole("pitchRate1", "Pitch Rate 1", first_whole(8), 0.0, 99.0, ""),
            whole("pitchRate2", "Pitch Rate 2", first_whole(9), 0.0, 99.0, ""),
            whole("pitchRate3", "Pitch Rate 3", first_whole(10), 0.0, 99.0, ""),
            whole("pitchRate4", "Pitch Rate 4", first_whole(11), 0.0, 99.0, ""),
            whole("pitchLevel1", "Pitch Level 1", first_whole(12), 0.0, 99.0, ""),
            whole("pitchLevel2", "Pitch Level 2", first_whole(13), 0.0, 99.0, ""),
            whole("pitchLevel3", "Pitch Level 3", first_whole(14), 0.0, 99.0, ""),
            whole("pitchLevel4", "Pitch Level 4", first_whole(15), 0.0, 99.0, ""),
        ];

        const OPTIONS: &[OptionDef] = &[
            super::PLAYED,
            choice(PRESET, "Preset", presets::CHOICES, 0),
            super::MONO,
            choice(WAVE, "LFO Wave", WAVES, PRESETS[0].patch.wave as usize),
            choice(LFO_SYNC, "LFO Sync", ONS, PRESETS[0].patch.lfo_sync as usize),
            choice(KEY_SYNC, "Key Sync", ONS, PRESETS[0].patch.key_sync as usize),
            $(
                choice(concat!("op", $n, "On"), concat!("Operator ", $n), ONS, 1),
                choice(
                    concat!("op", $n, "Mode"),
                    "Mode",
                    MODES,
                    PRESETS[0].patch.operators[$i].is_fixed as usize,
                ),
                choice(
                    concat!("op", $n, "LeftCurve"),
                    "Left Curve",
                    CURVES,
                    PRESETS[0].patch.operators[$i].curves[0] as usize,
                ),
                choice(
                    concat!("op", $n, "RightCurve"),
                    "Right Curve",
                    CURVES,
                    PRESETS[0].patch.operators[$i].curves[1] as usize,
                ),
            )*
        ];
    };
}
operators!(1 0 2 1 3 2 4 3 5 4 6 5);

pub static DEF: NodeDef = NodeDef {
    slug: "fmsynth",
    category: Category::Sound,
    family: Some(Family::Instruments),
    icon: "🔔",
    label: "FM Synth",
    tooltip: "Six sine waves that bend one another: electric pianos, bells, basses, brass. Cable \
              notes in to play it, from a row of a timeline's piano roll or a Notes node. \
              Mono plays one note at a time, the last struck. The \
              arrows go through its presets, and a click on the name lists them. Click an operator \
              to set it. Brightness is how far they bend one another: 0 is pure sines.",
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
        knob(
            "velocity",
            "Velocity",
            Control::num(0.8, 0.0, 1.0, 0.01, ""),
        ),
        moved(
            "brightness",
            "Brightness",
            Control::num(1.0, 0.0, 2.0, 0.01, "x"),
        ),
        moved("level", "Level", Control::num(0.3, 0.0, 1.0, 0.01, "")),
    ],
    hidden: OWN,
    options: OPTIONS,
    outputs: &[OUTPUT],
    regions: &[Region::Fm],
    row_headings: &[super::PLAYED.key],
    groups: super::PLAYED_ROWS,
    cpu: Some(CpuDef {
        create: || Box::new(Lights::default()),
        integrates: false,
        live: false,
    }),
    sound: Some(Role::Makes(|s| unit(voice::FmSynth::new(s)))),
    ..NodeDef::EMPTY
};

/// The half that knows how loud each operator is, for its face.
#[derive(Default)]
struct Lights {
    told: Option<Told>,
}

impl CpuNode for Lights {
    fn reset(&mut self) {
        self.told = None;
    }

    fn reset_in_place(&self) -> bool {
        true
    }

    fn tick(&mut self, _: NodeId, ctx: &mut TickContext<'_>) {
        self.told = ctx.told();
    }

    fn levels(&self) -> Option<Levels> {
        self.told?.each
    }
}

#[cfg(test)]
mod tests;
