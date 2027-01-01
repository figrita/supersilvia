// SPDX-License-Identifier: AGPL-3.0-or-later

//! Last Note: the note that was struck last of those that are held, as plain numbers.
//!
//! [Notes to Gates](super::notestogates) gives lists, an item a voice, for a synth. This gives one
//! number of each, for whatever takes one number: a hue that follows a tune, a size that follows how
//! hard it is played. The note stays as it was once it is let go of, and Gate says when that is.

use super::notestogates::key;
use crate::graph::NodeId;
use crate::graph::PortType::{Action, Text, UniformNumber};
use crate::nodes::action::Edge;
use crate::nodes::noterow::{GATE, PITCH, VELOCITY};
use crate::nodes::voices::MOST;
use crate::nodes::{
    Category, CpuDef, CpuNode, Family, NodeDef, OutputDef, OutputKind, TickContext,
};
use crate::timeline::notes::called;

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
    slug: "lastnote",
    category: Category::Sound,
    family: Some(Family::Notes),
    icon: "🎷",
    label: "Last Note",
    tooltip: "The note struck last of those that are held, as numbers for anything that takes one: \
              its Pitch in Hz, its Note, which is the number of its key, its Velocity from 0 to 1 and \
              its Name. They stay once it is let go of, and Gate is down while any note is.",
    inputs: &[super::NOTES],
    outputs: &[
        number(PITCH, "Pitch (Hz)"),
        number("note", "Note"),
        number(VELOCITY, "Velocity"),
        OutputDef {
            key: GATE,
            label: "Gate",
            ty: Action,
            kind: OutputKind::Action,
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "name",
            label: "Name",
            ty: Text,
            kind: OutputKind::Text,
            ..OutputDef::EMPTY
        },
    ],
    cpu: Some(CpuDef {
        create: || Box::new(LastNote::default()),
        integrates: false,
        live: false,
    }),
    ..NodeDef::EMPTY
};

#[derive(Default)]
struct LastNote {
    /// When each voice was struck, by `strikes`, and 0 once it is let go of.
    struck: [u64; MOST],
    strikes: u64,
    /// The voice it goes by, once there has been a note.
    last: Option<usize>,
    pitch: f64,
    velocity: f64,
    is_down: bool,
}

impl LastNote {
    fn newest(&self) -> Option<usize> {
        let held = (0..MOST).filter(|i| self.struck[*i] > 0);
        held.max_by_key(|i| self.struck[*i])
    }

    /// Say that a note is down, or that none is, where that is news.
    fn say(&mut self, id: NodeId, ctx: &mut TickContext<'_>, edge: Edge, at: f32) {
        let is_down = edge == Edge::Down;
        if std::mem::replace(&mut self.is_down, is_down) != is_down {
            ctx.fire_at(id, GATE, edge, at);
        }
    }

    /// Go to the newest that is held, or let go where there is none.
    fn settle(&mut self, id: NodeId, ctx: &mut TickContext<'_>, at: f32) {
        match self.newest() {
            Some(voice) => self.last = Some(voice),
            None => self.say(id, ctx, Edge::Up, at),
        }
    }
}

impl CpuNode for LastNote {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        for event in ctx.edges(id, GATE) {
            let Some(voice) = event.item.map(usize::from).filter(|i| *i < MOST) else {
                continue;
            };
            if event.edge == Edge::Down {
                self.strikes += 1;
                self.struck[voice] = self.strikes;
                self.last = Some(voice);
                self.say(id, ctx, Edge::Up, event.at);
                self.say(id, ctx, Edge::Down, event.at);
            } else {
                self.struck[voice] = 0;
                self.settle(id, ctx, event.at);
            }
        }
        // With its cable out nothing is down, and nobody said so.
        let gates = ctx.list(id, GATE).into_owned();
        for voice in 0..MOST {
            let is_held = gates.get(voice).is_some_and(|gate| *gate > 0.0);
            if self.struck[voice] > 0 && !is_held {
                self.struck[voice] = 0;
                self.settle(id, ctx, 0.0);
            }
        }
        // Before the first note there is none to tell of.
        let Some(last) = self.last else {
            return;
        };
        // A voice that is taken by nothing keeps its pitch, and a bend moves it.
        if let Some(pitch) = ctx.list(id, PITCH).get(last) {
            self.pitch = *pitch;
        }
        if let Some(velocity) = ctx.list(id, VELOCITY).get(last) {
            self.velocity = *velocity;
        }
        let number = key(self.pitch);
        ctx.publish(id, PITCH, self.pitch);
        ctx.publish(id, "note", number);
        ctx.publish(id, VELOCITY, self.velocity);
        let name = called(number.round().clamp(0.0, 127.0) as u8);
        ctx.publish_text(id, "name", &name);
    }
}
