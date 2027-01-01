// SPDX-License-Identifier: AGPL-3.0-or-later

//! Computer Bass: the bass line machine of 1981 in one node, its synth and the sixteen steps it plays.
//!
//! One oscillator, a saw or the [square](waves) made of it, into a [diode ladder](diode), with an
//! envelope for the filter and one for how loud it is, and an accent that pushes on both. What each part
//! is taken from, and what is by ear, is said where it is: [`voice`], [`waves`], [`diode`].
//!
//! **It plays itself.** Its [line](line) is a value of the node, drawn on its face, and its tick gives
//! the notes of it at Notes as a Piano Roll does. Where nothing is cabled into its own Notes, that is
//! what the synth hears ([`Node::plays_itself`]); a cable there is instead of the line, which then
//! rests.
//!
//! **Roll writes a line and nothing rolls at playback**: the new one is steps like those a hand put
//! down, saved and undone, so a render is the same every time. It is a button of the face and no
//! action input, for what a cable did would be an edit nobody made.
//!
//! **What is turned while playing has a port**: Cutoff and Level, by a sound too. Every knob the
//! machine had is a hidden control its face draws ([`Region::ComputerBass`]), and Drive with them.

pub mod diode;
pub mod line;
pub mod presets;
mod voice;
mod waves;

use super::{NOTES, OUTPUT, Role, knob, moved, pitchsnap};
use crate::audio::engine::{Told, unit};
use crate::graph::{Node, NodeId, PortRef, Value};
use crate::nodes::cpu::Levels;
use crate::nodes::noterow::{self, By};
use crate::nodes::sequencer::{Clock, STEPS_A_BAR};
use crate::nodes::voices::Voices;
use crate::nodes::{
    Category, Choices, Control, CpuDef, CpuNode, Family, InputDef, NodeDef, OptionDef, OptionKind,
    OutputDef, Region, TickContext, Timing, ValueDef, ValueKind, timing,
};
use line::{Line, Player, STEPS, Wants};

pub use voice::fed_back;

/// The numbers with no port, by their places in [`NUMBERS`].
pub const TUNE: usize = 0;
pub const CUTOFF: usize = 1;
pub const RESONANCE: usize = 2;
pub const ENV_MOD: usize = 3;
pub const DECAY: usize = 4;
pub const ACCENT: usize = 5;
pub const DRIVE: usize = 6;
pub const VOLUME: usize = 7;
/// How many steps the line has, and what the dice are to keep to.
pub const LENGTH: usize = 8;
pub const MANY: usize = 9;
pub const ACCENTS: usize = 10;
pub const SLIDES: usize = 11;
pub const OCTAVES: usize = 12;

const fn part(default: f32) -> Control {
    Control::num(default, 0.0, 1.0, 0.01, "")
}

/// As the first of [`presets`] has them, so a new node is that one.
pub const NUMBERS: &[InputDef] = &[
    knob("tune", "Tuning", Control::num(0.0, -12.0, 12.0, 0.01, "st")),
    knob(
        "tuned",
        "Filter Cutoff",
        Control::num_log(420.0, 100.0, 5000.0, 1.0, "Hz"),
    ),
    knob("resonance", "Resonance", part(0.82)),
    knob("envMod", "Env Mod", part(0.5)),
    knob(
        "decay",
        "Decay",
        Control::num_log(0.4, 0.2, 2.0, 0.001, "s"),
    ),
    knob("accent", "Accent", part(0.7)),
    knob("drive", "Drive", part(0.15)),
    knob("volume", "Volume", Control::num(1.0, 0.0, 2.0, 0.01, "")),
    knob(
        "steps",
        "Steps",
        Control::num(STEPS as f32, 1.0, STEPS as f32, 1.0, ""),
    ),
    knob("rollNotes", "Notes", part(0.75)),
    knob("rollAccents", "Accents", part(0.3)),
    knob("rollSlides", "Slides", part(0.3)),
    knob("rollOctaves", "Octaves", part(0.25)),
];

/// What the line is kept under.
pub const LINE: &str = "line";

pub const WAVES: Choices = &[("saw", "Saw"), ("square", "Square")];
/// [`pitchsnap::SCALES`], in words that fit a segment.
pub const SCALES: Choices = &[
    ("chromatic", "Chromatic"),
    ("major", "Major"),
    ("minor", "Minor"),
    ("harmonic", "Harmonic"),
    ("pentatonic", "Pentatonic"),
    ("minorpentatonic", "Minor Pent"),
    ("blues", "Blues"),
];

const fn choice(
    key: &'static str,
    label: &'static str,
    default: &'static str,
    choices: Choices,
    kind: OptionKind,
) -> OptionDef {
    OptionDef {
        key,
        label,
        default,
        choices,
        kind,
        in_region: true,
        ..OptionDef::EMPTY
    }
}

pub static DEF: NodeDef = NodeDef {
    slug: "computerbass",
    category: Category::Sound,
    family: Some(Family::Instruments),
    icon: "🍋",
    label: "Computer Bass",
    tooltip: "A squelchy acid bass and the sixteen steps it plays. Roll writes a new line, in the \
              scale and with as many notes, accents, slides and jumps as you say, and every step \
              can be drawn by hand. Cutoff is in octaves over the knob on the face, for a cable. \
              Speed 1 is 120 beats a minute, or cable a Master Gear a bar long into Time. Cable \
              Notes in to play it yourself: hard notes are accents, and notes that overlap slide.",
    inputs: timing::inputs![
        TIMING;
        NOTES,
        moved(
            "cutoff",
            "Cutoff",
            Control::num(0.0, -4.0, 4.0, 0.01, "oct"),
        ),
        moved("level", "Level", part(0.3)),
    ],
    hidden: NUMBERS,
    timing: Some(TIMING),
    options: timing::options![
        choice(
            "preset",
            "Preset",
            presets::NAMES[0].0,
            presets::NAMES,
            OptionKind::Runtime,
        ),
        choice("waveform", "Waveform", "saw", WAVES, OptionKind::Runtime),
        choice(
            "root",
            "Root",
            "c",
            pitchsnap::KEYS,
            OptionKind::Presentation,
        ),
        choice("scale", "Scale", "minor", SCALES, OptionKind::Presentation),
    ],
    row_headings: timing::ROW_HEADINGS,
    outputs: &[OUTPUT, NOTES_OUT],
    values: &[ValueDef {
        key: LINE,
        label: "Line",
        kind: ValueKind::Cells {
            lanes: line::ROWS as u8,
            steps: STEPS as u8,
        },
    }],
    regions: &[Region::ComputerBass],
    cpu: Some(CpuDef {
        create: || Box::new(Bass::default()),
        integrates: true,
        live: false,
    }),
    sound: Some(Role::Makes(|s| unit(voice::ComputerBass::new(s)))),
    ..NodeDef::EMPTY
};

/// The line, for another synth. Its key is not the input's, as no two ports of a node share one.
const NOTES_OUT: OutputDef = OutputDef {
    key: "played",
    ..noterow::OUTPUT
};

const TIMING: Timing = Timing::repeating(0.5, bars);

/// How many bars the line comes back in.
#[expect(clippy::unnecessary_wraps, reason = "Timing::repeating asks for one")]
fn bars(node: &Node) -> Option<f64> {
    let line = Line::read(node.values.get(LINE));
    Some(line.round(long(node)).repeats() as f64 / STEPS_A_BAR as f64)
}

/// How many steps a node's line has.
pub fn long(node: &Node) -> usize {
    let long = node.number(NUMBERS[LENGTH].key);
    (long.round() as usize).clamp(1, STEPS)
}

/// What a roll of the dice makes of what a node says.
pub fn rolled(node: &Node, seed: u64) -> Value {
    let at = |all: Choices, key: &str| {
        let is = all.iter().position(|(value, _)| *value == node.option(key));
        is.unwrap_or(0)
    };
    let number = |i: usize| f64::from(node.number(NUMBERS[i].key));
    let is = node.option("scale");
    let scale = pitchsnap::SCALES.iter().find(|(name, _)| *name == is);
    let wants = Wants {
        root: at(pitchsnap::KEYS, "root") as u8,
        scale: scale.unwrap_or(&pitchsnap::SCALES[0]).1,
        notes: number(MANY),
        accents: number(ACCENTS),
        slides: number(SLIDES),
        octaves: number(OCTAVES),
        long: long(node),
    };
    Line::rolled(seed, &wants).written()
}

/// What [`Told::each`] says, by place: how loud it is, how far along 20 Hz to 20 kHz the filter is, and
/// how much accents have piled up.
pub const LOUD: usize = 0;
pub const PLACE: usize = 1;
pub const SWEPT: usize = 2;

/// The half that plays the line, and knows how loud it is.
#[derive(Default)]
struct Bass {
    clock: Clock,
    player: Player,
    voices: Voices<By>,
    told: Option<Told>,
    long: usize,
}

impl CpuNode for Bass {
    fn reset(&mut self) {
        *self = Self::default();
    }

    /// The step it is on.
    fn playhead(&self) -> Option<f32> {
        let long = self.long.max(1) as i64;
        Some(self.player.place()?.rem_euclid(long) as f32)
    }

    fn levels(&self) -> Option<Levels> {
        self.told?.each
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        self.told = ctx.told();
        let mut told = line::Told::new();
        let is_played = ctx.source(id, NOTES.key).is_some();
        match ctx.node(id) {
            Some(node) if !is_played => {
                let line = Line::read(node.values.get(LINE));
                self.long = long(node);
                let went = self.clock.read(id, ctx, STEPS_A_BAR as f64);
                let tick = (f64::from(ctx.dt), Clock::is_driven(id, ctx));
                self.player.go(line.round(self.long), went, tick, &mut told);
            }
            _ => {
                self.player.let_go(0.0, &mut told);
                (self.clock, self.player) = (Clock::default(), Player::default());
            }
        }
        noterow::publish(id, ctx, &mut self.voices, told, Vec::new());
    }
}

/// Whether a node's synth hears the notes cabled into it, rather than its own line.
pub fn is_played(graph: &crate::graph::Graph, id: NodeId) -> bool {
    graph.source_of(PortRef::new(id, NOTES.key)).is_some()
}

#[cfg(test)]
mod tests;
