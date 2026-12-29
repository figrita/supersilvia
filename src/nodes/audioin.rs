// SPDX-License-Identifier: AGPL-3.0-or-later

//! A sound input: level, peak, three bands, and an event when any of them crosses a level.
//!
//! The device is opened on the node's first tick, again whenever it goes ([`Steady`]) or another is
//! chosen, and closed when the node goes. **Which channel of it is heard is picked on the audio
//! thread** ([`audio::pick`]), so several nodes on one interface each hear an input of their own, and
//! changing one opens nothing. The analysis
//! happens on the audio thread (`audio/`); this tick only reads the newest result, applies
//! the gain and publishes. Smoothing what comes out is `slew`'s job.
//!
//! **The thresholds are crossed where the samples are.** A block is a few milliseconds and a
//! frame is sixteen, so the audio thread finds a crossing at the sample it happened on and
//! this tick places it inside the frame by how long ago that was. silvia checks its
//! thresholds in an animation frame and cannot do better than the frame that noticed.
//!
//! **Its Sound is what it hears, for the patches that make sounds**: both sides as one, as loud as
//! Gain says. The engine takes it from the device by itself ([`ear`]), so no frame that is late
//! leaves a hole in it. It is on no speaker until a cable or a row of a timeline takes it there.
//!
//! Its outputs are the same bundle `video` publishes, deliberately: a graph built against the
//! microphone plays against a file unchanged.

use crate::audio::ear::{self, Hearing, Whose};
use crate::audio::engine::unit;
use crate::audio::pick::ALL;
use crate::audio::steady::Steady;
use crate::audio::{self, Analysis, Device, bands, device};
use crate::graph::PortType::{Action, UniformNumber};
use crate::graph::{Node, NodeId};
use crate::nodes::sound::Role;
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, Edge, InputDef, NodeDef, OptionDef, OptionKind, OutputDef,
    OutputKind, TickContext,
};
use std::time::Instant;

pub static DEF: NodeDef = NodeDef {
    slug: "audioin",
    category: Category::Source,
    icon: "🎤",
    label: "Audio In",
    tooltip: "A sound input, analyzed: level, peak, three bands, and an event each time a band \
              crosses the level you set. Device is the microphone, what this computer plays, or an \
              input by name, and Channel one input of an interface. Sound is what it hears, for the \
              nodes that work on sounds and for a row of a timeline to record. Waveform and Raw \
              Spectrum are the same as lists, for formulas and for drawing it.",
    inputs: crate::audio_inputs![
        InputDef {
            key: "gain",
            label: "Gain",
            ty: UniformNumber,
            control: Control::num(1.0, 0.0, 20.0, 0.01, "x"),
        },
        // The microphone alone thresholds on its own loudness: a file has a mix, a room has
        // a level.
        InputDef {
            key: "volumeLevel",
            label: "Volume At",
            ty: UniformNumber,
            control: Control::num(1.0, 0.0, 1.0, 0.01, ""),
        },
    ],
    hidden: crate::nodes::audio_ports::TUNING,
    outputs: crate::audio_outputs![
        crate::nodes::sound::OUTPUT,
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
        OptionDef {
            key: "device",
            label: "Device",
            default: device::DEFAULT,
            // The inputs the Main Input's listing found, by name, under these two.
            found: Some(|node| device::menu(&device_of(node))),
            devices: true,
            choices: device::STANDING,
            // Read by `tick`, which opens it.
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "channel",
            label: "Channel",
            default: device::ALL.0,
            // As many as the device has.
            found: Some(|node| device::channel_menu(&device_of(node))),
            choices: &[device::ALL],
            // Read by `tick`, which hands it to the audio thread.
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
        crate::nodes::audio_ports::SHOW_UNIFORMS,
        crate::nodes::audio_ports::SHOW_EVENTS,
        crate::nodes::audio_ports::SHOW_SCOPE,
    ],
    regions: &[crate::nodes::Region::Scope],
    cpu: Some(CpuDef {
        create: || Box::new(AudioIn::new()),
        integrates: false,
        live: true,
    }),
    sound: Some(Role::Makes(|s| {
        unit(Hearing::of(Whose::Node(s.id()), Some(s.input("gain"))))
    })),
    devices: &[
        (crate::nodes::device::Device::Microphone, |node| {
            !device_of(node).is_played()
        }),
        (crate::nodes::device::Device::SystemAudio, |node| {
            device_of(node).is_played()
        }),
    ],
    ..NodeDef::EMPTY
};

/// The device a node is set to.
pub fn device_of(node: &Node) -> Device {
    Device::of_option(node.option("device"))
}

/// The channel an option holds: a number from one, or all of them.
pub fn channel_of(value: &str) -> u16 {
    let number = value.parse::<u32>().ok();
    number.map_or(ALL, |n| u16::try_from(n).unwrap_or(u16::MAX))
}

/// The five published numbers, in output order.
const OUTPUTS: [&str; 5] = ["level", "peak", "bass", "mid", "high"];

/// The action each threshold fires on, indexed the way `audio::Crossing::band` is: the three
/// bands, then volume.
const EVENT_PORTS: [&str; bands::BANDS + 1] = ["bassEvent", "midEvent", "highEvent", "volumeEvent"];

/// The control that sets each threshold, in the same order.
const LEVEL_INPUTS: [&str; bands::BANDS + 1] =
    ["bassLevel", "midLevel", "highLevel", "volumeLevel"];

struct AudioIn {
    /// None before the first tick, which is when the node's options are known.
    input: Option<Steady>,
    device: Device,
    /// What the last tick read, for the overlay.
    last: Analysis,
    /// How many crossings have been delivered, so none is delivered twice.
    seen: u64,
    /// What the tick last asked the audio thread for, so the scope draws the same tuning the
    /// analysis used rather than reading the controls a second time.
    config: [bands::BandConfig; bands::BANDS],
    levels: [f32; bands::BANDS],
    /// The oscilloscope's frames, reused from tick to tick.
    scope: crate::nodes::audio_ports::Waveform,
}

impl AudioIn {
    /// Turn the audio thread's crossings into events placed inside this frame.
    ///
    /// A crossing carries the sample it happened on, and the analysis carries the sample it
    /// ended on and the instant it was published. So how long ago the crossing was is known:
    /// the samples between it and the end of the block, plus however long the block has been
    /// sitting in the triple buffer. `dt` minus that is where in this frame it belongs.
    ///
    /// It is placed by age rather than by a shared clock because there is no shared clock: a
    /// sound card counts in its own samples and the compositor counts in frames. Age is what
    /// both can agree on, and it is right to within the jitter of one callback.
    fn fire(&mut self, id: NodeId, ctx: &mut TickContext<'_>, analysis: &Analysis) {
        let (edges, dropped) = analysis.crossings.since(self.seen);
        let rate = self.capture().map_or(audio::track::RATE, |c| c.sample_rate) as f32;
        let stale = analysis.age().map_or(0.0, |a| a.as_secs_f32());
        for crossing in edges {
            let Some(port) = EVENT_PORTS.get(crossing.band as usize) else {
                continue;
            };
            let behind = analysis.samples.saturating_sub(crossing.at) as f32 / rate.max(1.0);
            let at = (ctx.dt - (stale + behind)).clamp(0.0, ctx.dt);
            let edge = if crossing.down { Edge::Down } else { Edge::Up };
            ctx.fire_at(id, port, edge, at);
        }
        self.seen = analysis.crossings.total;
        if dropped > 0 {
            log::debug!("audioin{id}: {dropped} crossings arrived faster than they were read");
        }
    }

    fn new() -> Self {
        Self {
            input: None,
            device: Device::Default,
            last: Analysis::default(),
            seen: 0,
            config: bands::DEFAULT,
            levels: [1.0; bands::BANDS],
            scope: crate::nodes::audio_ports::Waveform::default(),
        }
    }

    fn capture(&self) -> Option<&audio::Capture> {
        self.input.as_ref()?.capture()
    }

    /// The input the options name, opened, changed over or left as it is.
    fn input(&mut self, id: NodeId, ctx: &TickContext<'_>, now: Instant) -> &mut Steady {
        let device = Device::of_option(ctx.option(id, "device"));
        let channel = channel_of(ctx.option(id, "channel"));
        if self.input.is_none() {
            self.device = device.clone();
        }
        let input = self.input.get_or_insert_with(|| {
            Steady::channel(&device, channel, now).heard_by(ear::of(Whose::Node(id)))
        });
        input.change_channel(channel, now);
        if self.device != device {
            input.change_device(&device, now);
            self.device = device;
        }
        input
    }
}

impl CpuNode for AudioIn {
    fn reset(&mut self) {
        self.last = Analysis::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        // The thresholds reach the audio thread before the analysis is read back, so a level
        // moved this frame is the level the next block is measured against.
        let levels: [f32; bands::BANDS + 1] =
            std::array::from_fn(|i| ctx.input(id, LEVEL_INPUTS[i]) as f32);
        self.config = crate::nodes::audio_ports::config(id, ctx);
        self.levels = std::array::from_fn(|b| levels[b]);
        let monitor = ctx.input(id, "monitor") as f32;
        let (now, config) = (Instant::now(), self.config);
        let input = self.input(id, ctx, now);
        input.set(levels, config);
        input.set_monitor(monitor);

        let analysis = input.latest(now);
        self.last = analysis;
        self.fire(id, ctx, &analysis);
        let gain = ctx.input(id, "gain");
        let raw = [
            analysis.rms,
            analysis.peak,
            analysis.bands[0],
            analysis.bands[1],
            analysis.bands[2],
        ];
        ctx.publish_frame(id, "oscilloscope", self.scope.frame(&analysis.waveform));
        crate::nodes::audio_ports::publish_lists(id, ctx, &analysis, gain);
        for (i, key) in OUTPUTS.iter().enumerate() {
            ctx.publish(id, key, f64::from(raw[i]) * gain);
        }
    }

    fn scope(&self) -> Option<audio::Scope> {
        let capture = self.capture()?;
        Some(audio::Scope::new(
            &self.last,
            self.config,
            self.levels,
            capture.sample_rate as f32,
        ))
    }

    fn error(&self) -> Option<String> {
        let input = self.input.as_ref().and_then(Steady::error);
        input.map(str::to_string).or_else(|| {
            audio::Monitor::shared()
                .error()
                .map(|e| format!("monitor: {e}"))
        })
    }

    fn debug(&self) -> Option<String> {
        let capture = self.capture()?;
        let age = self.last.age().map_or("no audio yet".to_string(), |a| {
            format!("audio age {:.1} ms", a.as_secs_f32() * 1000.0)
        });
        Some(format!(
            "{age} | {} @ {} Hz x{}",
            capture.device, capture.sample_rate, capture.channels
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::steady::bench;
    use crate::graph::PortRef;
    use crate::{App, Command};
    use std::time::Duration;

    const DESK: &str = "node.desk";

    fn add(app: &mut App, channel: &str) -> NodeId {
        let workspace = app.graph().default_workspace();
        app.apply(Command::AddNode {
            slug: "audioin",
            at: emath::Pos2::ZERO,
            workspace,
        })
        .unwrap();
        let node = app.graph().iter().map(|(id, _)| id).max().unwrap();
        set(app, node, "device", DESK);
        set(app, node, "channel", channel);
        node
    }

    fn set(app: &mut App, node: NodeId, key: &'static str, value: &str) {
        let value = value.to_string();
        app.apply(Command::SetOption { node, key, value }).unwrap();
        app.end_gesture();
    }

    /// Tick while the kick is on the first input and the voice on the third, until `done`.
    fn until(app: &mut App, bench: &bench::Bench, what: &str, done: impl Fn(&App) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done(app) {
            assert!(Instant::now() < deadline, "{what}");
            bench.play(&[(93.75, 1.0), (0.0, 0.0), (1500.0, 0.5), (0.0, 0.0)]);
            app.publish_plan();
            app.tick(1.0 / 60.0);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// **Two nodes on one interface hear an input each**, one changed leaves the other as it was, a
    /// channel that is not there is said and is silence, and an undo brings back what was chosen.
    #[test]
    fn nodes_on_one_interface_hear_an_input_each() {
        let bench = bench::install();
        bench.plug_wide(DESK, 4);
        let mut app = App::headless();
        let (kick, voice) = (add(&mut app, "1"), add(&mut app, "3"));
        let read = |app: &App, node, port| {
            let value = app.snapshot().uniforms.get(&PortRef::new(node, port));
            value.copied().unwrap_or_default()
        };
        let near = |a: f64, b: f64| (a - b).abs() < 0.03;
        until(&mut app, &bench, "each its own", |app| {
            near(read(app, kick, "level"), 0.707) && near(read(app, voice, "level"), 0.354)
        });
        assert_eq!(
            bench.asked(),
            [DESK, DESK],
            "and the default input is not opened first"
        );
        until(&mut app, &bench, "the bands too", |app| {
            read(app, kick, "bass") > 0.5 && read(app, voice, "bass") < 0.2
        });

        set(&mut app, voice, "channel", "7");
        until(&mut app, &bench, "said", |app| {
            let fault = app.snapshot().faults.get(&voice).cloned();
            fault.is_some_and(|f| f.contains("no channel 7: node.desk has 4 channels"))
        });
        assert_eq!(read(&app, voice, "level"), 0.0);
        assert!(near(read(&app, kick, "level"), 0.707));
        assert!(app.undo());
        until(&mut app, &bench, "undone", |app| {
            near(read(app, voice, "level"), 0.354) && !app.snapshot().faults.contains_key(&voice)
        });
    }

    #[test]
    fn a_channel_reads_as_its_number() {
        let read = ["all", "", "0", "1", "20", "99999999", "left"].map(channel_of);
        assert_eq!(read, [ALL, ALL, ALL, 1, 20, u16::MAX, ALL]);
    }
}
