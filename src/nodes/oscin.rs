// SPDX-License-Identifier: AGPL-3.0-or-later

//! OSC In: the messages another program sends to one address, as numbers, words and an event.
//!
//! The socket is [`crate::osc`]'s, shared by every one of these and open only while there is
//! one. Where it listens is a preference, and the address is this node's.
//!
//! **What arrived last stands.** A message with no number leaves the number, and one with no
//! words leaves the words, so a title and its fader can share an address. **Test** says what is
//! in its box as though it had arrived, for a patch to be made with nothing sending.

use crate::graph::PortType::{Action, ListNumber, Text, UniformNumber};
use crate::graph::{NodeId, Value};
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, Edge, Gate, InputDef, NodeDef, OptionDef, OptionKind,
    OutputDef, OutputKind, TickContext, ValueDef, ValueKind,
};
use crate::osc::{Ear, Listening, Message};
use std::time::Instant;

pub static DEF: NodeDef = NodeDef {
    slug: "oscin",
    category: Category::Source,
    icon: "📡",
    label: "OSC In",
    tooltip: "Numbers, words and events another program sends over OSC. Give it the Address, or \
              press Learn and move something in the other program. The port to send to is at its \
              foot. Test does what is typed over it, with nothing sent.",
    width: Some(232.0),
    inputs: &[
        InputDef {
            key: "address",
            label: "Address",
            ty: Text,
            control: Control::None,
        },
        InputDef {
            key: "learn",
            label: "Learn",
            ty: Action,
            control: Control::Press,
        },
        InputDef {
            key: "message",
            label: "Test Message",
            ty: Text,
            control: Control::None,
        },
        InputDef {
            key: "test",
            label: "Test",
            ty: Action,
            control: Control::Press,
        },
    ],
    outputs: &[
        OutputDef {
            key: "value",
            label: "Value",
            ty: UniformNumber,
            kind: OutputKind::Uniform,
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "list",
            label: "Values",
            ty: ListNumber,
            kind: OutputKind::List,
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "text",
            label: "Text",
            ty: Text,
            kind: OutputKind::Text,
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "event",
            label: "Event",
            ty: Action,
            kind: OutputKind::Action,
            ..OutputDef::EMPTY
        },
    ],
    options: &[OptionDef {
        key: "fires",
        label: "Event",
        default: "message",
        choices: &[("message", "On every message"), ("held", "Held until 0")],
        kind: OptionKind::Runtime,
        ..OptionDef::EMPTY
    }],
    values: &[
        ValueDef {
            key: "address",
            label: "",
            kind: ValueKind::Text {
                rows: 1,
                placeholder: "/address",
                default: "",
            },
        },
        ValueDef {
            key: "message",
            label: "",
            kind: ValueKind::Text {
                rows: 1,
                placeholder: "0.5 or words, to test with",
                default: "",
            },
        },
    ],
    regions: &[crate::nodes::Region::Status],
    cpu: Some(CpuDef {
        create: || Box::new(OscIn::default()),
        integrates: false,
        live: true,
    }),
    ..NodeDef::EMPTY
};

#[derive(Default)]
struct OscIn {
    ear: Option<Ear>,
    learn: Gate,
    test: Gate,
    numbers: Vec<f64>,
    words: String,
    /// Event is down and has not come up.
    held: bool,
    address: String,
}

/// An address as it is sent: with the slash it starts with, which a person may leave out.
fn address_of(typed: &str) -> String {
    let typed = typed.trim();
    if typed.is_empty() || typed.starts_with('/') {
        typed.to_string()
    } else {
        format!("/{typed}")
    }
}

impl OscIn {
    fn say(&mut self, id: NodeId, message: Message, at: f32, ctx: &mut TickContext<'_>) {
        let zero = message.numbers.first() == Some(&0.0);
        if !message.numbers.is_empty() {
            self.numbers = message.numbers;
        }
        if let Some(words) = message.words {
            self.words = words;
        }
        // Down again is a new press, so a pad that only ever says 1 plays every time.
        if self.held {
            ctx.fire_at(id, "event", Edge::Up, at);
            self.held = false;
        }
        if zero {
            return;
        }
        ctx.fire_at(id, "event", Edge::Down, at);
        if ctx.option(id, "fires") == "held" {
            self.held = true;
        } else {
            ctx.fire_at(id, "event", Edge::Up, at);
        }
    }
}

impl CpuNode for OscIn {
    fn reset(&mut self) {
        *self = Self {
            ear: self.ear.take(),
            ..Self::default()
        };
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let ear = self.ear.get_or_insert_with(crate::osc::listen);
        let mut address = address_of(ctx.text(id, "address"));
        // With a cable in it the address is the cable's to say.
        if ctx.downs(id, "learn", &mut self.learn) > 0 && !ctx.connected(id, "address") {
            ear.learn(!ear.learning());
        }
        if let Some(learned) = ear.learned() {
            ctx.write_value(id, "address", Value::Text(learned.clone()));
            address = learned;
        }
        ear.at(&address);
        let arrived = ear.take();
        if self.address != address {
            self.address.clone_from(&address);
            if std::mem::take(&mut self.held) {
                ctx.fire(id, "event", Edge::Up);
            }
        }

        // Where in this frame each arrived, from how long ago: `gamepad`'s own reckoning.
        let now = Instant::now();
        for (message, when) in arrived {
            let age = now.saturating_duration_since(when).as_secs_f32();
            let at = (ctx.dt - age).clamp(0.0, ctx.dt);
            self.say(id, message, at, ctx);
        }
        if ctx.downs(id, "test", &mut self.test) > 0 {
            let message = Message::typed(&address, ctx.text(id, "message"));
            self.say(id, message, ctx.dt, ctx);
        }

        ctx.publish(id, "value", self.numbers.first().copied().unwrap_or(0.0));
        ctx.publish_list(id, "list", self.numbers.iter().copied());
        ctx.publish_text(id, "text", &self.words);
    }

    fn error(&self) -> Option<String> {
        match self.ear.as_ref()?.listening() {
            Listening::Failed(why) => Some(why),
            _ => None,
        }
    }

    fn status(&self) -> Option<String> {
        let ear = self.ear.as_ref()?;
        Some(match ear.listening() {
            Listening::Failed(why) => why,
            _ if ear.learning() => "move something in the other program…".to_string(),
            Listening::Off => "not listening".to_string(),
            Listening::On(at) => match ear.heard() {
                Some(heard) => format!("{} · {heard}", at.port),
                None => format!("listening on port {}", at.port),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::address_of;

    #[test]
    fn an_address_starts_with_its_slash() {
        assert_eq!(address_of(" fader/1 "), "/fader/1");
        assert_eq!(address_of("/fader"), "/fader");
        assert_eq!(address_of("  "), "");
    }
}
