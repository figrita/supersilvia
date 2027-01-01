// SPDX-License-Identifier: AGPL-3.0-or-later

//! Listen: a sound as numbers a frame can use.
//!
//! What Audio In is to a microphone this is to a sound cable: the same outputs, the same tuning and
//! the same analyzer behind them, so a patch that moves to one moves to the other. It is the one
//! way from a sound to anything else, which is why a cable from a sound into a number, a list or an
//! action is offered one ([`crate::nodes::bridge`]).
//!
//! **It is a frame behind.** A frame's sound is made once its numbers are known, so what this says
//! of it is said on the next. That is also what lets a sound move the picture that moves the sound:
//! a cable may go round through it.

use super::{End, Role, input};
use crate::audio::track::{Listener, RATE};
use crate::audio::{self, Analysis, bands};
use crate::graph::NodeId;
use crate::graph::PortType::{Action, UniformNumber};
use crate::nodes::audio_ports::{self, EVENTS, LEVELS};
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, Edge, Family, InputDef, NodeDef, OutputDef, OutputKind,
    TickContext,
};

pub static DEF: NodeDef = NodeDef {
    slug: "listen",
    category: Category::Sound,
    family: Some(Family::Tapes),
    icon: "👂",
    label: "Listen",
    tooltip: "A sound as numbers for a picture: level, peak, three bands, the wave and the \
              spectrum as lists, and an event each time a band crosses the level you set. The same \
              outputs as Audio In. Several notes are heard as one sound.",
    inputs: &[
        input("input", "Sound In"),
        InputDef {
            key: "gain",
            label: "Gain",
            ty: UniformNumber,
            control: Control::num(1.0, 0.0, 20.0, 0.01, "x"),
        },
        InputDef {
            key: "volumeLevel",
            label: "Volume At",
            ty: UniformNumber,
            // Where Audio In's stands at the top and says nothing until it is set, this one hears a
            // sound that starts: there is no room round a cable to be heard by mistake.
            control: Control::num(0.1, 0.0, 1.0, 0.01, ""),
        },
    ],
    hidden: audio_ports::TUNING,
    outputs: crate::audio_outputs![
        OutputDef {
            key: "level",
            label: "Level",
            ty: UniformNumber,
            kind: OutputKind::Uniform,
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "peak",
            label: "Peak",
            ty: UniformNumber,
            kind: OutputKind::Uniform,
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "volumeEvent",
            label: "Volume Event",
            ty: Action,
            kind: OutputKind::Action,
            ..OutputDef::EMPTY
        },
    ],
    options: &[
        audio_ports::SHOW_UNIFORMS,
        audio_ports::SHOW_EVENTS,
        audio_ports::SHOW_SCOPE,
    ],
    regions: &[crate::nodes::Region::Scope],
    cpu: Some(CpuDef {
        create: || Box::new(Listen::default()),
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

struct Listen {
    listener: Listener,
    last: Analysis,
    config: [bands::BandConfig; bands::BANDS],
    levels: [f32; bands::BANDS + 1],
    sound: Vec<f32>,
    scope: audio_ports::Waveform,
}

impl Default for Listen {
    fn default() -> Self {
        Self {
            listener: Listener::default(),
            last: Analysis::default(),
            config: bands::DEFAULT,
            levels: [1.0; bands::BANDS + 1],
            sound: Vec::new(),
            scope: audio_ports::Waveform::default(),
        }
    }
}

impl CpuNode for Listen {
    fn reset(&mut self) {
        self.listener = Listener::default();
        self.last = Analysis::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        self.levels = std::array::from_fn(|i| ctx.input(id, LEVELS[i]) as f32);
        self.config = audio_ports::config(id, ctx);
        self.listener.analyzer.thresholds = self.levels;
        self.listener.analyzer.config = self.config;
        self.sound.clear();
        self.sound.extend(ctx.heard().iter().map(|s| s[0]));
        if !self.sound.is_empty() {
            let read = self.listener.follow(&self.sound);
            self.last = read.analysis;
            for crossing in read.crossings {
                if let Some(port) = EVENTS.get(crossing.band as usize) {
                    let edge = if crossing.down { Edge::Down } else { Edge::Up };
                    ctx.fire_at(id, port, edge, crossing.at.clamp(0.0, ctx.dt));
                }
            }
        }
        let gain = ctx.input(id, "gain");
        ctx.publish_frame(id, "oscilloscope", self.scope.frame(&self.last.waveform));
        audio_ports::publish_lists(id, ctx, &self.last, gain);
        let [bass, mid, high] = self.last.bands;
        let numbers = [
            ("level", self.last.rms),
            ("peak", self.last.peak),
            ("bass", bass),
            ("mid", mid),
            ("high", high),
        ];
        for (key, value) in numbers {
            ctx.publish(id, key, f64::from(value) * gain);
        }
    }

    fn scope(&self) -> Option<audio::Scope> {
        let [bass, mid, high, _] = self.levels;
        Some(audio::Scope::new(
            &self.last,
            self.config,
            [bass, mid, high],
            RATE as f32,
        ))
    }
}
