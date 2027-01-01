// SPDX-License-Identifier: AGPL-3.0-or-later

//! Notes to Gates: what comes down a cable of notes, taken apart for a patch that is a synth of its
//! own.
//!
//! Its four lists go side by side, an item a voice, as whatever plays the notes gave them. An event
//! goes through at its own moment.
//!
//! **In Mono each list has one item**: the note that was struck last of those that are held. One that is
//! gone back to as a later one is let go of is not struck again.
//!
//! **Nothing hangs.** What it says is down comes up where its cable is taken out, and what rings on
//! keeps its pitch.

use super::MONO;
use crate::graph::NodeId;
use crate::graph::PortType::{ListAction, ListNumber};
use crate::nodes::action::{Edge, Event};
use crate::nodes::noterow::{GATE, PITCH, VELOCITY};
use crate::nodes::voices::MOST;
use crate::nodes::{
    Category, CpuDef, CpuNode, Family, NodeDef, ON, OutputDef, OutputKind, TickContext,
};

const fn list(key: &'static str, label: &'static str) -> OutputDef {
    OutputDef {
        key,
        label,
        ty: ListNumber,
        kind: OutputKind::List,
        ..OutputDef::EMPTY
    }
}

pub static DEF: NodeDef = NodeDef {
    slug: "notestogates",
    category: Category::Sound,
    family: Some(Family::Notes),
    icon: "🧩",
    label: "Notes to Gates",
    tooltip: "Takes notes apart, for a synth you patch yourself. Cable Pitch into a Tone and Gate \
              into an Envelope. Note is the number of the key, where 69 is A at 440 Hz, and Velocity \
              is how hard it was struck, from 0 to 1. Each is a list with an item for every note that \
              can sound at once. Mono plays one note at a time, the last struck.",
    inputs: &[super::NOTES],
    outputs: &[
        list(PITCH, "Pitch (Hz)"),
        list("note", "Note"),
        list(VELOCITY, "Velocity"),
        OutputDef {
            key: GATE,
            label: "Gate",
            ty: ListAction,
            kind: OutputKind::Action,
            ..OutputDef::EMPTY
        },
    ],
    options: &[crate::nodes::OptionDef {
        in_region: false,
        ..MONO
    }],
    cpu: Some(CpuDef {
        create: || Box::new(Gates::default()),
        integrates: false,
        live: false,
    }),
    ..NodeDef::EMPTY
};

#[derive(Default)]
struct Gates {
    pitches: Vec<f64>,
    velocities: Vec<f64>,
    /// When each voice was struck, by `strikes`, and 0 once it is let go of.
    struck: [u64; MOST],
    strikes: u64,
    /// The voice that Mono goes by.
    last: usize,
    is_mono: bool,
    /// What it has said is down, by its own items.
    down: [bool; MOST],
}

impl Gates {
    /// The voice that is held and was struck last.
    fn newest(&self) -> Option<usize> {
        let held = (0..MOST).filter(|i| self.struck[*i] > 0);
        held.max_by_key(|i| self.struck[*i])
    }

    /// Say an item goes down or comes up, where that is news.
    fn say(&mut self, item: usize, edge: Edge, at: f32, out: &mut Vec<Event>) {
        let is_down = edge == Edge::Down;
        if std::mem::replace(&mut self.down[item], is_down) != is_down {
            out.push(Event::at(edge, at).of(item as u8));
        }
    }

    fn hear(&mut self, voice: usize, edge: Edge, at: f32, out: &mut Vec<Event>) {
        if edge == Edge::Down {
            self.strikes += 1;
            self.struck[voice] = self.strikes;
        } else {
            self.struck[voice] = 0;
        }
        if !self.is_mono {
            self.say(voice, edge, at, out);
        } else if edge == Edge::Down {
            self.last = voice;
            self.say(0, Edge::Up, at, out);
            self.say(0, Edge::Down, at, out);
        } else {
            self.settle(at, out);
        }
    }

    /// In Mono, go to the newest note that is held, or let go where there is none.
    fn settle(&mut self, at: f32, out: &mut Vec<Event>) {
        match self.newest() {
            Some(voice) => self.last = voice,
            None => self.say(0, Edge::Up, at, out),
        }
    }

    fn turn(&mut self, is_mono: bool, out: &mut Vec<Event>) {
        if self.is_mono == is_mono {
            return;
        }
        for item in 0..MOST {
            self.say(item, Edge::Up, 0.0, out);
        }
        self.is_mono = is_mono;
        if is_mono {
            if let Some(voice) = self.newest() {
                self.last = voice;
                self.say(0, Edge::Down, 0.0, out);
            }
        } else {
            for voice in (0..MOST)
                .filter(|i| self.struck[*i] > 0)
                .collect::<Vec<_>>()
            {
                self.say(voice, Edge::Down, 0.0, out);
            }
        }
    }
}

/// The number of the key that has a pitch. A key's own is whole, whatever the last bit of its pitch is.
pub(super) fn key(pitch: f64) -> f64 {
    let number = 69.0 + 12.0 * (pitch / 440.0).log2();
    if (number - number.round()).abs() < 1e-9 {
        number.round()
    } else {
        number
    }
}

impl CpuNode for Gates {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let mut out = Vec::new();
        self.turn(ctx.option(id, MONO.key) == ON, &mut out);
        for event in ctx.edges(id, GATE) {
            if let Some(voice) = event.item.map(usize::from).filter(|i| *i < MOST) {
                self.hear(voice, event.edge, event.at, &mut out);
            }
        }
        // With its cable out nothing is down, and nobody said so.
        let gates = ctx.list(id, GATE).into_owned();
        for voice in 0..MOST {
            let is_held = gates.get(voice).is_some_and(|gate| *gate > 0.0);
            if self.struck[voice] > 0 && !is_held {
                self.hear(voice, Edge::Up, 0.0, &mut out);
            }
        }
        for event in out {
            ctx.fire_event(id, GATE, event);
        }
        if !gates.is_empty() {
            self.pitches = ctx.list(id, PITCH).into_owned();
            self.velocities = ctx.list(id, VELOCITY).into_owned();
        }
        let items = if self.is_mono {
            self.last..self.last + 1
        } else {
            0..self.pitches.len()
        };
        let of = |all: &[f64]| all.get(items.clone()).unwrap_or_default().to_vec();
        let (pitches, velocities) = (of(&self.pitches), of(&self.velocities));
        let down = self.down[..pitches.len()].to_vec();
        ctx.publish_list(id, "note", pitches.iter().map(|pitch| key(*pitch)));
        ctx.publish_list(id, PITCH, pitches);
        ctx.publish_list(id, VELOCITY, velocities);
        ctx.publish_events(id, GATE, down);
    }
}
