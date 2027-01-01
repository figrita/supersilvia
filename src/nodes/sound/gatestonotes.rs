// SPDX-License-Identifier: AGPL-3.0-or-later

//! Gates to Notes: notes out of numbers and buttons, the way back from
//! [Notes to Gates](super::notestogates).
//!
//! An item is a voice: the third gate plays the third pitch at the third velocity. A shorter list goes
//! round again, so one velocity is every note's. A gate that is of no item plays every pitch there is,
//! which is how one button plays a chord. A pitch that moves bends its note.

use crate::graph::NodeId;
use crate::graph::PortType::{Action, ListNumber};
use crate::nodes::action::{Edge, Event, Holds};
use crate::nodes::noterow::{self, GATE, PITCH, VELOCITY};
use crate::nodes::voices::MOST;
use crate::nodes::{Category, Control, CpuDef, CpuNode, Family, InputDef, NodeDef, TickContext};

/// Its inputs are not named as the three lists it gives are, which have no port and go by those names.
const HZ: &str = "hz";
const PLAY: &str = "play";
const FORCE: &str = "force";

pub static DEF: NodeDef = NodeDef {
    slug: "gatestonotes",
    category: Category::Sound,
    family: Some(Family::Notes),
    icon: "🪗",
    label: "Gates to Notes",
    tooltip: "Makes notes for a synth out of a Gate and a Pitch in Hz. A list of pitches is a chord, \
              and one press plays all of it. A list of gates, as a keyboard's are, plays each its own \
              pitch. Velocity is how hard, from 0 to 1.",
    inputs: &[
        InputDef {
            key: PLAY,
            label: "Gate",
            ty: Action,
            control: Control::Press,
        },
        InputDef {
            key: HZ,
            label: "Pitch (Hz)",
            ty: ListNumber,
            control: Control::num_log(220.0, 20.0, 20_000.0, 0.01, "Hz"),
        },
        InputDef {
            key: FORCE,
            label: "Velocity",
            ty: ListNumber,
            control: Control::num(0.8, 0.0, 1.0, 0.01, ""),
        },
    ],
    outputs: noterow::OUTPUTS,
    cpu: Some(CpuDef {
        create: || Box::new(Gates::default()),
        integrates: false,
        live: false,
    }),
    ..NodeDef::EMPTY
};

#[derive(Default)]
struct Gates {
    holds: Holds,
    down: [bool; MOST],
}

impl Gates {
    /// Whether what holds the button holds this voice.
    fn is_held(&self, voice: usize) -> bool {
        let mut items = self.holds.items();
        items.any(|item| item.is_none_or(|item| usize::from(item) == voice))
    }

    /// Bring every voice to what is held, and strike again those that are struck.
    fn settle(&mut self, many: usize, struck: Option<Event>, at: f32, out: &mut Vec<Event>) {
        for voice in 0..MOST {
            let is_held = voice < many && self.is_held(voice);
            let hits = struck.is_some_and(|event| {
                event.is_down() && event.item.is_none_or(|item| usize::from(item) == voice)
            });
            let was = std::mem::replace(&mut self.down[voice], is_held);
            if was && (!is_held || hits) {
                out.push(Event::at(Edge::Up, at).of(voice as u8));
            }
            if is_held && (!was || hits) {
                out.push(Event::at(Edge::Down, at).of(voice as u8));
            }
        }
    }
}

impl CpuNode for Gates {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let (pitches, forces) = (ctx.list(id, HZ), ctx.list(id, FORCE));
        let edges = ctx.edges_from(id, PLAY);
        // As many voices as there are pitches, and as a gate asks for where that is more.
        let asked = edges.iter().filter_map(|(_, event)| event.item);
        let asked = asked.chain(self.holds.items().flatten()).max();
        let asked = asked.map_or(0, |item| usize::from(item) + 1);
        let many = match pitches.len() {
            0 => 0,
            pitches => pitches.max(asked).min(MOST),
        };
        let round = |list: &[f64]| -> Vec<f64> {
            let items = list.iter().copied().cycle();
            items.take(if list.is_empty() { 0 } else { many }).collect()
        };
        let (pitches, forces) = (round(&pitches), round(&forces));

        let mut out = Vec::new();
        for (from, event) in edges {
            self.holds.hear(from, event);
            self.settle(many, Some(event), event.at, &mut out);
        }
        // The hand on its button is one more thing that holds it, and what is unplugged holds nothing.
        let hand = crate::graph::PortRef::new(id, PLAY);
        let edge = if ctx.pressed(id, PLAY) {
            Edge::Down
        } else {
            Edge::Up
        };
        self.holds.hear(hand, Event::now(edge));
        ctx.drop_gone(id, PLAY, &mut self.holds);
        self.settle(many, None, 0.0, &mut out);

        for event in out {
            ctx.fire_event(id, GATE, event);
        }
        ctx.publish_events(id, GATE, self.down[..many].to_vec());
        ctx.publish_list(id, PITCH, pitches);
        ctx.publish_list(id, VELOCITY, forces);
    }
}
