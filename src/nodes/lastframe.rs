// SPDX-License-Identifier: AGPL-3.0-or-later

//! The number that was on its input one frame ago: the memory a patch closes a number loop
//! through.
//!
//! One value in and one value out, the same for everything that reads it. A list in is last
//! frame's list out, still one list.
//!
//! **Exactly one frame, whatever the tick order.** A node that ticked in its place among the
//! others would be late by one frame to what comes after it and by none, or by two, to what
//! comes before, and in a loop that is decided by which node was made first. So the synth ticks
//! this one ahead of every other and hands it its input when they have all ticked
//! ([`NodeDef::latches`]): every reader sees the end of the last frame, another Last Frame
//! included, which makes two in a row two frames.
//!
//! **A frame is a tick the show plays.** While it is paused the synth goes on ticking the frame
//! it stopped on, so the output stands and the input is taken again each time: a knob turned
//! meanwhile is what the next frame reads, and nothing goes round a loop. A closed tab holds it
//! the same way.
//!
//! **With a sound in, it is the last sample**, and none of the above is this file's: the sound is
//! made elsewhere ([`crate::audio::engine`]), where a loop goes round once a sample.
//!
//! **It starts from nothing**: 0, or a list with no items, when it is made, on a reset, on a
//! seek and on a render's first frame, and where its cable turns from a number into a list or
//! back. An answer there is not — a loop that grew past what an `f64` holds — is published as 0
//! by the node that worked it out, so such a loop starts again from 0 rather than carrying a NaN
//! round for good.

use crate::graph::NodeId;
use crate::graph::PortType::UniformNumber;
use crate::nodes::cpu::Inputs;
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, InputDef, NodeDef, OutputDef, OutputKind, TickContext,
};

pub static DEF: NodeDef = NodeDef {
    slug: "lastframe",
    category: Category::Control,
    icon: "⏮",
    label: "Last Frame",
    tooltip: "The number that was on Input one frame ago, starting at 0. A cable may go round \
              through it: an Add whose Output comes back into its A through a Last Frame counts \
              up by B every frame. Such a loop runs at another speed at another frame rate; for \
              a steady speed use a Clock or a gear. A list gives last frame's list. For a \
              picture one frame ago, take an Output's Frame Out. A sound gives its last sample.",
    inputs: &[InputDef {
        key: "input",
        label: "Input",
        ty: UniformNumber,
        control: Control::num(0.0, -100.0, 100.0, 0.01, ""),
    }],
    // In a loop of sound a frame is a sample: what comes in goes out, and is read one later, which
    // `delayed` says.
    sound: Some(crate::nodes::sound::Role::Makes(|s| {
        crate::audio::engine::unit(LastSample(s.input("input")))
    })),
    outputs: &[OutputDef {
        key: "output",
        label: "Output",
        ty: UniformNumber,
        kind: OutputKind::Uniform,
        delayed: true,
        gathers: true,
        ..OutputDef::EMPTY
    }],
    cpu: Some(CpuDef {
        create: || Box::new(LastFrame::default()),
        integrates: true,
        live: false,
    }),
    ..NodeDef::EMPTY
};

/// What was on the input at the end of one frame.
#[derive(Debug, Clone, PartialEq)]
enum Held {
    Number(f64),
    List(Vec<f64>),
}

impl Default for Held {
    fn default() -> Self {
        Self::Number(0.0)
    }
}

struct LastSample(crate::audio::engine::In);

impl crate::audio::engine::Unit for LastSample {
    type State = ();

    fn start(&self) {}

    fn step(&self, (): &mut (), io: &crate::audio::engine::Io<'_>) -> f64 {
        io.get(self.0)
    }
}

#[derive(Default)]
struct LastFrame {
    /// What this frame publishes.
    out: Held,
    /// What was on the input at the end of this frame, for the next.
    next: Held,
}

impl CpuNode for LastFrame {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn debug(&self) -> Option<String> {
        Some(match &self.out {
            Held::Number(v) => format!("{v:.3}"),
            Held::List(items) => format!("×{}", items.len()),
        })
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        if ctx.time.sought {
            self.reset();
        } else if ctx.time.playing {
            // `latch` writes over what this leaves in `next`.
            std::mem::swap(&mut self.out, &mut self.next);
        }
        if ctx.node(id).is_some_and(gives_a_sound) {
            ctx.withdraw(id, "output");
            ctx.withdraw_list(id, "output");
        } else if ctx.node(id).is_some_and(gives_a_list) {
            let items: &[f64] = match &self.out {
                Held::List(items) => items,
                Held::Number(_) => &[],
            };
            ctx.publish_list(id, "output", items.iter().copied());
            ctx.withdraw(id, "output");
        } else {
            let value = match self.out {
                Held::Number(v) => v,
                Held::List(_) => 0.0,
            };
            ctx.publish(id, "output", value);
            ctx.withdraw_list(id, "output");
        }
    }

    fn latch(&mut self, id: NodeId, inputs: &Inputs<'_>) {
        if inputs.node(id).is_some_and(gives_a_list) {
            let items = inputs.list(id, "input");
            if let Held::List(next) = &mut self.next {
                next.clear();
                next.extend_from_slice(&items);
            } else {
                self.next = Held::List(items.into_owned());
            }
        } else {
            self.next = Held::Number(inputs.number(id, "input"));
        }
    }
}

/// Whether a sound is cabled in, which the graph says on the output.
fn gives_a_sound(node: &crate::graph::Node) -> bool {
    node.output("output").is_some_and(|p| p.ty.is_sound())
}

/// Whether a list is cabled in, which the graph says on the output.
fn gives_a_list(node: &crate::graph::Node) -> bool {
    node.output("output").is_some_and(|p| p.ty.is_list())
}
