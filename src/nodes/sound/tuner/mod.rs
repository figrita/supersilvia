// SPDX-License-Identifier: AGPL-3.0-or-later

//! Tuner: which note a string or a voice is on and how far off, and that note for a synth to play.
//!
//! What finds it is [`ear`]. **It listens on the tick**, to every sample of the frame before as a
//! [Listen](super::listen) does, and says each note at the moment it was known inside that frame. So a
//! note is a frame later than the ear has it, and as even as the playing was, however the frames fall.
//!
//! **One note at a time is one voice.** What rings on of the last note is cut off by the next, as it is on
//! the string.

pub mod ear;

use super::{End, Role, input};
use crate::graph::NodeId;
use crate::graph::PortType::UniformNumber;
use crate::nodes::action::{Edge, Event};
use crate::nodes::gear::Reading;
use crate::nodes::noterow::{self, GATE, PITCH, VELOCITY};
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, Family, InputDef, NodeDef, OptionDef, OptionKind,
    OutputDef, OutputKind, Region, TickContext,
};
use ear::{Ear, Said, Set, Why, key_of, pitch_of};

/// Not [`PITCH`], which is one of the lists that go with its notes and have no port.
const HERTZ: &str = "hertz";

const FOLLOW: &str = "follow";

const fn number(key: &'static str, label: &'static str) -> OutputDef {
    OutputDef {
        key,
        label,
        ty: UniformNumber,
        kind: OutputKind::Uniform,
        ..OutputDef::EMPTY
    }
}

pub static DEF: NodeDef = NodeDef {
    slug: "tuner",
    category: Category::Sound,
    family: Some(Family::Notes),
    icon: "🐝",
    label: "Tuner",
    tooltip: "Says which note a guitar, a bass or a voice is on, and how many cents it is off. Cable \
              Notes into a synth and the synth plays along. Nearest gives the notes of the keyboard, \
              and Follow bends them as you do. Raise Gate if it hears notes while nobody plays. One \
              note at a time: two strings at once have no one pitch.",
    inputs: &[
        input("input", "Sound In"),
        InputDef {
            key: "reference",
            label: "A4",
            ty: UniformNumber,
            control: Control::num(440.0, 415.0, 466.0, 0.1, "Hz"),
        },
        InputDef {
            key: "threshold",
            label: "Gate",
            ty: UniformNumber,
            control: Control::num(-45.0, -80.0, 0.0, 0.1, "dB"),
        },
    ],
    outputs: &[
        noterow::OUTPUT,
        number(HERTZ, "Pitch (Hz)"),
        number("cents", "Cents"),
    ],
    options: &[OptionDef {
        key: "mode",
        label: "Notes",
        default: "nearest",
        choices: &[("nearest", "Nearest"), (FOLLOW, "Follow")],
        kind: OptionKind::Runtime,
        ..OptionDef::EMPTY
    }],
    regions: &[Region::Tuner],
    cpu: Some(CpuDef {
        create: || Box::new(Tuner::default()),
        integrates: true,
        live: false,
    }),
    sound: Some(Role::Ends(End {
        left: "input",
        right: None,
        level: None,
        speaks: false,
    })),
    ..NodeDef::EMPTY
};

/// How long the needle takes to get most of its way, in seconds: so long that it can be read, and not so
/// long that a peg feels slow.
const NEEDLE: f32 = 0.06;

#[derive(Default)]
struct Tuner {
    ear: Ear,
    /// The note nearest to what is heard, or was last, by its key, and how far off it was.
    key: Option<i32>,
    cents: f64,
    hertz: f64,
    /// The note that is played: its pitch in Hz, and how hard.
    pitch: f64,
    velocity: f64,
    is_down: bool,
}

impl Tuner {
    fn lets_go(&mut self, id: NodeId, ctx: &mut TickContext<'_>, at: f32) {
        if std::mem::take(&mut self.is_down) {
            ctx.fire_event(id, GATE, Event::at(Edge::Up, at).of(0));
        }
    }
}

impl CpuNode for Tuner {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let set = Set {
            reference: ctx.input(id, "reference").clamp(200.0, 900.0),
            gate: ctx.input(id, "threshold"),
        };
        let follows = ctx
            .node(id)
            .is_some_and(|node| node.option("mode") == FOLLOW);
        let heard = ctx.heard();
        for (i, sound) in heard.iter().enumerate() {
            let Some(what) = self.ear.hears(sound[0], &set) else {
                continue;
            };
            let at = ((i + 1) as f64 / crate::audio::engine::SECOND) as f32;
            let at = at.min(ctx.dt);
            match what {
                // It is bent there already.
                Said::On(Why::Bent, _) if follows => {}
                Said::On(_, velocity) => {
                    self.lets_go(id, ctx, at);
                    self.velocity = velocity;
                    self.is_down = true;
                    ctx.fire_event(id, GATE, Event::at(Edge::Down, at).of(0));
                }
                Said::Off => self.lets_go(id, ctx, at),
            }
        }
        if heard.is_empty() && ctx.source(id, "input").is_none() && self.ear.reading().is_some() {
            // Its cable was taken out while a note sounded.
            self.ear = Ear::default();
            self.lets_go(id, ctx, 0.0);
        }
        if let Some(reading) = self.ear.reading() {
            // What is shown is the nearest note, and how far off that one the pitch is. The note that is given is
            // held to a little longer.
            let at = key_of(reading.pitch, set.reference);
            let (key, off) = (at.round() as i32, 100.0 * (at - at.round()));
            let share = if self.key == Some(key) {
                f64::from((ctx.dt / NEEDLE).min(1.0))
            } else {
                1.0
            };
            self.key = Some(key);
            self.cents += (off - self.cents) * share;
            self.hertz = reading.pitch;
            self.pitch = if follows {
                reading.pitch
            } else {
                pitch_of(f64::from(reading.key), set.reference)
            };
        }
        ctx.publish_events(id, GATE, vec![self.is_down]);
        ctx.publish_list(id, PITCH, vec![self.pitch]);
        ctx.publish_list(id, VELOCITY, vec![self.velocity]);
        ctx.publish(id, HERTZ, self.hertz);
        ctx.publish(id, "cents", self.cents);
    }

    fn gear(&self) -> Option<Reading> {
        Some(Reading::Note {
            key: self.key?,
            cents: self.cents as f32,
            hertz: self.hertz as f32,
            sounds: self.ear.reading().is_some(),
        })
    }
}
