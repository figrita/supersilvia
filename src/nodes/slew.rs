// SPDX-License-Identifier: AGPL-3.0-or-later

//! A uniform number that follows its input at a bounded rate. The smallest CPU node there
//! is, and the reference for one: a `UniformNumber` input, a `UniformNumber` output, and a
//! `tick` that integrates `dt`.
//!
//! Two shapes, because both are worth having and a rate limit can only make one of them. A
//! **rate limit** leaves at a constant speed and arrives with a corner, which is what holds a
//! fast signal to a speed. An **ease** is the exponential approach silvia buried inside its
//! Smooth Counter — `1 - exp(-rate · dt)` of the gap each frame — which is quick at first and
//! slows as it lands. Rise and Fall are the two knobs in both, read as a speed in one and as
//! an approach rate in the other, so a fall can still be slower than a rise either way.
//!
//! **A list in is a list out**, each item following its own by its place, and with a sound in it
//! follows at every sample. So a glide from note to note is a Slew on the note, before a Formula's
//! `hz`: an even speed there is even musical steps, which one on Hz is not.

use crate::audio::engine::{In, Io, SECOND, Unit, unit, wave};
use crate::graph::PortType::{self, UniformNumber};
use crate::nodes::list::{self, stretch};
use crate::nodes::sound::Role;
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, InputDef, NodeDef, OptionDef, OptionKind, OutputDef,
    OutputKind, TickContext,
};

pub static DEF: NodeDef = NodeDef {
    slug: "slew",
    category: Category::Control,
    icon: "🛝",
    label: "Slew",
    tooltip: "Follows its input: at a rate it cannot exceed, or easing toward it so it slows as it \
              arrives. A list is followed item by item, and a sound at every sample. For a glide \
              between notes put it on the note, before a Formula that says hz(a).",
    inputs: &[
        InputDef {
            key: "input",
            label: "Input",
            ty: UniformNumber,
            control: Control::num(0.0, -100.0, 100.0, 0.01, ""),
        },
        InputDef {
            key: "rise",
            label: "Rise",
            ty: UniformNumber,
            control: Control::num(10.0, 0.01, 1000.0, 0.01, "/s"),
        },
        InputDef {
            key: "fall",
            label: "Fall",
            ty: UniformNumber,
            control: Control::num(10.0, 0.01, 1000.0, 0.01, "/s"),
        },
    ],
    outputs: &[OutputDef {
        key: "output",
        label: "Output",
        ty: UniformNumber,
        kind: OutputKind::Uniform,
        gathers: true,
        ..OutputDef::EMPTY
    }],
    options: &[OptionDef {
        key: "shape",
        label: "Shape",
        default: "rate",
        choices: &[("rate", "Rate Limit"), ("ease", "Ease")],
        // Read by `tick`. The output is a uniform number, so this node emits no WGSL for an
        // option to change.
        kind: OptionKind::Runtime,
        ..OptionDef::EMPTY
    }],
    sound: Some(Role::Makes(|s| {
        unit(Follows {
            ins: [s.input("input"), s.input("rise"), s.input("fall")],
            shape: Shape::of(s.option("shape")),
        })
    })),
    cpu: Some(CpuDef {
        create: || Box::new(Slew::default()),
        integrates: true,
        live: false,
    }),
    ..NodeDef::EMPTY
};

#[derive(Clone, Copy)]
enum Shape {
    Rate,
    Ease,
}

impl Shape {
    fn of(option: &str) -> Self {
        match option {
            "ease" => Self::Ease,
            _ => Self::Rate,
        }
    }

    /// Where `now` is `dt` seconds on. Whichever direction it is going in, over the whole of it: a
    /// control cannot move inside a frame, so the direction cannot change inside one either.
    fn next(self, now: f64, [target, rise, fall]: [f64; 3], dt: f64) -> f64 {
        let rate = if target > now { rise } else { fall };
        match self {
            // silvia's `_advanceSmoothing`: a fixed fraction of the gap a second, so the
            // value slows as it arrives and the ease takes the same wall time at any frame
            // rate. A negative rate would run the approach backwards, away from the target,
            // so a cable driving one below zero is held at a stop.
            Self::Ease => now + (target - now) * (1.0 - wave::exp(-rate.max(0.0) * dt)),
            Self::Rate => {
                let step = rate * dt;
                if (target - now).abs() <= step {
                    target
                } else if target > now {
                    now + step
                } else {
                    now - step
                }
            }
        }
    }
}

/// It at every sample of a sound. It starts where its input is.
struct Follows {
    ins: [In; 3],
    shape: Shape,
}

impl Unit for Follows {
    type State = Option<f64>;

    fn start(&self) -> Option<f64> {
        None
    }

    fn step(&self, at: &mut Option<f64>, io: &Io<'_>) -> f64 {
        let to = self.ins.map(|input| io.get(input));
        let next = self.shape.next(at.unwrap_or(to[0]), to, 1.0 / SECOND);
        *at = Some(next);
        next
    }
}

/// Where each item is, one where the input is a number. An item that was not there a frame ago
/// snaps to the input rather than ramping up from zero.
#[derive(Default)]
struct Slew(Vec<f64>);

impl CpuNode for Slew {
    fn reset(&mut self) {
        self.0.clear();
    }

    fn debug(&self) -> Option<String> {
        match self.0.as_slice() {
            [one] => Some(format!("{one:.3}")),
            many => Some(format!("×{}", many.len())),
        }
    }

    fn tick(&mut self, id: crate::graph::NodeId, ctx: &mut TickContext<'_>) {
        let gives = ctx.node(id).and_then(|n| n.output("output")).map(|p| p.ty);
        if gives.is_some_and(PortType::is_sound) {
            self.0.clear();
            ctx.withdraw(id, "output");
            ctx.withdraw_list(id, "output");
            return;
        }
        let shape = Shape::of(ctx.option(id, "shape"));
        let dt = f64::from(ctx.dt);
        if gives.is_some_and(PortType::is_list) {
            let ins = ["input", "rise", "fall"].map(|key| ctx.list(id, key).into_owned());
            let none = ins.iter().any(Vec::is_empty);
            let long = ins.iter().map(Vec::len).max().unwrap_or(0);
            let long = if none { 0 } else { long.min(list::CAP) };
            let was = std::mem::take(&mut self.0);
            self.0.extend((0..long).map(|i| {
                let to = [0, 1, 2].map(|k: usize| ins[k][stretch(ins[k].len(), i, long)]);
                shape.next(was.get(i).copied().unwrap_or(to[0]), to, dt)
            }));
            ctx.publish_list(id, "output", self.0.iter().copied());
            ctx.withdraw(id, "output");
            return;
        }
        let to = ["input", "rise", "fall"].map(|key| ctx.input(id, key));
        let next = shape.next(self.0.first().copied().unwrap_or(to[0]), to, dt);
        self.0.clear();
        self.0.push(next);
        ctx.publish(id, "output", next);
        ctx.withdraw_list(id, "output");
    }
}
