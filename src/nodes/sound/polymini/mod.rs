// SPDX-License-Identifier: AGPL-3.0-or-later

//! Poly Mini: a whole analog synth of the seventies in one node, a voice of it for every note.
//!
//! Three oscillators and a noise into a mixer, a [`ladder`](super::ladder) driven by it, and an
//! envelope each for the filter and for how loud it is. One node and not a patch: that is thirty
//! nodes which are wired one way.
//!
//! **What is turned while playing has a port**: the notes, Cutoff and Level. Everything a
//! sound is made of is a hidden control or an option its face draws ([`Region::PolyMini`]), so it is
//! saved, undone and bound to MIDI as any.
//!
//! What sounds is [`voice`], and the presets it has are [`presets`].

pub mod presets;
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

pub use super::ladder::loudness;

/// The numbers with no port, by their places in [`NUMBERS`].
pub const TUNE_1: usize = 0;
pub const TUNE_2: usize = 1;
pub const TUNE_3: usize = 2;
pub const MIX_1: usize = 3;
pub const MIX_2: usize = 4;
pub const MIX_3: usize = 5;
pub const NOISE: usize = 6;
pub const DRIVE: usize = 7;
pub const TUNED: usize = 8;
pub const RESONANCE: usize = 9;
pub const CONTOUR: usize = 10;
pub const TRACK: usize = 11;
pub const FILTER_ATTACK: usize = 12;
pub const FILTER_DECAY: usize = 13;
pub const FILTER_SUSTAIN: usize = 14;
pub const LOUD_ATTACK: usize = 15;
pub const LOUD_DECAY: usize = 16;
pub const LOUD_SUSTAIN: usize = 17;
pub const MOVED_BY: usize = 18;
pub const TO_PITCH: usize = 19;
pub const TO_FILTER: usize = 20;
pub const GLIDE: usize = 21;
pub const DRIFT: usize = 22;
pub const HARD_FILTER: usize = 23;
pub const HARD_LOUD: usize = 24;
pub const VOLUME: usize = 25;

const fn st(default: f32) -> Control {
    Control::num(default, -24.0, 24.0, 0.01, "st")
}
const fn part(default: f32) -> Control {
    Control::num(default, 0.0, 1.0, 0.01, "")
}
const fn time(default: f32) -> Control {
    Control::num_log(default, 0.003, 10.0, 0.001, "s")
}

/// As the first of [`presets`] has them, so a new node is that one.
pub const NUMBERS: &[InputDef] = &[
    knob("tune1", "Oscillator 1 Tune", st(0.0)),
    knob("tune2", "Oscillator 2 Tune", st(0.06)),
    knob("tune3", "Oscillator 3 Tune", st(-0.07)),
    knob("mix1", "Oscillator 1 Level", part(0.8)),
    knob("mix2", "Oscillator 2 Level", part(0.7)),
    knob("mix3", "Oscillator 3 Level", part(0.6)),
    knob("noise", "Noise Level", part(0.0)),
    knob("drive", "Drive", part(0.45)),
    knob(
        "tuned",
        "Filter Cutoff",
        Control::num_log(180.0, 20.0, 20_000.0, 1.0, "Hz"),
    ),
    knob(
        "resonance",
        "Resonance",
        Control::num_log(1.6, 0.5, 30.0, 0.01, ""),
    ),
    knob(
        "contour",
        "Contour",
        Control::num(3.2, -8.0, 8.0, 0.1, "oct"),
    ),
    knob("track", "Key Tracking", part(0.35)),
    knob("filterAttack", "Filter Attack", time(0.004)),
    knob("filterDecay", "Filter Decay", time(0.45)),
    knob("filterSustain", "Filter Sustain", part(0.15)),
    knob("loudAttack", "Loudness Attack", time(0.004)),
    knob("loudDecay", "Loudness Decay", time(0.5)),
    knob("loudSustain", "Loudness Sustain", part(0.8)),
    knob("movedBy", "Modulation Mix", part(0.0)),
    knob(
        "toPitch",
        "Modulation to Pitch",
        Control::num(0.0, 0.0, 24.0, 0.01, "st"),
    ),
    knob(
        "toFilter",
        "Modulation to Filter",
        Control::num(0.0, 0.0, 6.0, 0.01, "oct"),
    ),
    knob("glide", "Glide", Control::num(0.0, 0.0, 5.0, 0.01, "s")),
    knob("drift", "Drift", part(0.3)),
    knob("hardFilter", "Velocity to Filter", part(0.4)),
    knob("hardLoud", "Velocity to Loudness", part(0.6)),
    knob("volume", "Volume", Control::num(1.0, 0.0, 2.0, 0.01, "")),
];

/// The options of each oscillator, in order.
pub const RANGES: [&str; 3] = ["range1", "range2", "range3"];
pub const WAVES: [&str; 3] = ["wave1", "wave2", "wave3"];

/// An organ's words for an octave: 8 is as it is played, 16 one under. Lo is under hearing.
pub const FEET: Choices = &[
    ("lo", "Lo"),
    ("32", "32"),
    ("16", "16"),
    ("8", "8"),
    ("4", "4"),
    ("2", "2"),
];
pub const SHAPES: Choices = &[
    ("triangle", "Triangle"),
    ("shark", "Shark"),
    ("saw", "Saw"),
    ("square", "Square"),
    ("wide", "Wide pulse"),
    ("narrow", "Narrow pulse"),
];

const fn choice(
    key: &'static str,
    label: &'static str,
    default: &'static str,
    choices: Choices,
) -> OptionDef {
    OptionDef {
        key,
        label,
        default,
        choices,
        kind: OptionKind::Runtime,
        in_region: true,
        ..OptionDef::EMPTY
    }
}

pub static DEF: NodeDef = NodeDef {
    slug: "polymini",
    category: Category::Sound,
    family: Some(Family::Instruments),
    icon: "🚗",
    label: "Poly Mini",
    tooltip: "An analog synth in one node: three oscillators and a noise, a ladder filter and two \
              envelopes. Cable notes in to play it, from a row of a timeline's piano roll or a \
              Notes node. Mono plays one note at a time, the last struck. The arrows go through its presets, and a click on the \
              name lists them. Drag the filter and the envelopes in their pictures. Cutoff is in \
              octaves over the preset's own, for a knob or a cable.",
    inputs: &[
        super::NOTES,
        moved(
            "pitch",
            "Pitch",
            Control::num_log(110.0, 20.0, 20_000.0, 0.01, "Hz"),
        ),
        InputDef {
            key: "gate",
            label: "Gate",
            ty: Action,
            control: Control::Press,
        },
        knob("velocity", "Velocity", part(0.8)),
        moved(
            "cutoff",
            "Cutoff",
            Control::num(0.0, -4.0, 4.0, 0.01, "oct"),
        ),
        moved("level", "Level", part(0.3)),
    ],
    hidden: NUMBERS,
    row_headings: &[super::PLAYED.key],
    groups: super::PLAYED_ROWS,
    options: &[
        super::PLAYED,
        choice("preset", "Preset", presets::NAMES[0].0, presets::NAMES),
        super::MONO,
        choice(RANGES[0], "Oscillator 1 Range", "16", FEET),
        choice(RANGES[1], "Oscillator 2 Range", "16", FEET),
        choice(RANGES[2], "Oscillator 3 Range", "32", FEET),
        choice(WAVES[0], "Oscillator 1 Wave", "saw", SHAPES),
        choice(WAVES[1], "Oscillator 2 Wave", "saw", SHAPES),
        choice(WAVES[2], "Oscillator 3 Wave", "square", SHAPES),
        choice(
            "keys3",
            "Oscillator 3 Keys",
            "on",
            &[("on", "Keys"), ("off", "Free")],
        ),
        choice(
            "color",
            "Noise",
            "white",
            &[("white", "White"), ("pink", "Pink")],
        ),
        choice(
            "release",
            "Release",
            "off",
            &[("on", "Decay"), ("off", "Off")],
        ),
    ],
    outputs: &[OUTPUT],
    regions: &[Region::PolyMini],
    cpu: Some(CpuDef {
        create: || Box::new(Lights::default()),
        integrates: false,
        live: false,
    }),
    sound: Some(Role::Makes(|s| unit(voice::PolyMini::new(s)))),
    ..NodeDef::EMPTY
};

/// What [`Told::each`] says, by place: the two envelopes, and how far along 20 Hz to 20 kHz the
/// filter is.
pub const LOUD: usize = 0;
pub const FILTER: usize = 1;
pub const PLACE: usize = 2;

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
