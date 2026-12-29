// SPDX-License-Identifier: AGPL-3.0-or-later

//! The beat of the sound at the Main Input, as a count anything takes for a Time, and as
//! triggers.
//!
//! The Main Input listens and keeps the count (`crate::audio::beat`), once for every tracker in
//! the graph; this node publishes it. **Cycles** is a cycle a beat, never falling and never
//! wrapped, so it goes wherever a gear's Cycles goes; **Phase** is its fraction, 0 on the beat;
//! **BPM** is the tempo and **Confidence** how sure it is. A Ratio Gear below it is half time
//! or double time. The first beat of a bar is not listened for: a hand presses **One** on it,
//! and **Downbeat** fires there and every *Beats per Bar* after, with Cycles counted from it.
//!
//! The room does not stop with the show, so a paused show holds every reading, and playing on
//! jumps to the room's count. That, a seek, a render's start and a beat found afresh are jumps:
//! the readings are put there, and nothing between fires ([`TickContext::jump`]).
//!
//! Nothing is cabled into it, so its body says what it is waiting for: no sound at the Main
//! Input, silence there, or a beat not found yet.

use crate::graph::PortType::{Action, UniformNumber};
use crate::graph::{Graph, Node, NodeId};
use crate::nodes::gear::{MAX_EDGES_PER_FRAME, Reading, fire};
use crate::nodes::phasor::{self, Step};
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, Gate, InputDef, NodeDef, OutputDef, OutputKind, Region,
    TickContext,
};

pub static DEF: NodeDef = NodeDef {
    slug: "beattracker",
    category: Category::Gear,
    icon: "🫜",
    label: "Beat Tracker",
    tooltip: "Follows the beat of the sound at the Main Input. Cable Cycles into a Time to \
              turn once a beat, or Beat into anything that takes a trigger. Press One on the \
              first beat of a bar and Downbeat fires there every bar. Offset moves the beat \
              earlier, for a slow screen, or later.",
    inputs: &[
        InputDef {
            key: "offset",
            label: "Offset",
            ty: UniformNumber,
            control: Control::num(0.0, -250.0, 250.0, 1.0, "ms"),
        },
        InputDef {
            key: "bar",
            label: "Beats per Bar",
            ty: UniformNumber,
            control: Control::num(4.0, 1.0, 16.0, 1.0, ""),
        },
        InputDef {
            key: "one",
            label: "One",
            ty: Action,
            control: Control::Press,
        },
    ],
    outputs: &[
        OutputDef {
            key: "cycles",
            label: "Cycles",
            ty: UniformNumber,
            kind: OutputKind::Uniform,
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "phase",
            label: "Phase",
            ty: UniformNumber,
            kind: OutputKind::Uniform,
            wraps_at: 1.0,
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "beat",
            label: "Beat",
            ty: Action,
            kind: OutputKind::Action,
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "downbeat",
            label: "Downbeat",
            ty: Action,
            kind: OutputKind::Action,
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "bpm",
            label: "BPM",
            ty: UniformNumber,
            kind: OutputKind::Uniform,
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "confidence",
            label: "Confidence",
            ty: UniformNumber,
            kind: OutputKind::Uniform,
            ..OutputDef::EMPTY
        },
    ],
    regions: &[Region::Beat],
    cpu: Some(CpuDef {
        create: || Box::new(BeatTracker::default()),
        integrates: false,
        live: true,
    }),
    ..NodeDef::EMPTY
};

/// Whether a node is a tracker.
pub fn is_one(node: &Node) -> bool {
    std::ptr::eq(node.def, &raw const DEF)
}

/// Whether a graph has a tracker in it, on a tab open or closed: the Main Input looks for the beat
/// only then, and keeps it while a tab is closed.
pub fn in_graph(graph: &Graph) -> bool {
    graph.iter().any(|(_, node)| is_one(node))
}

/// The part of a beat each gate is held for.
const GATE: f64 = 0.5;

/// The level under which the Main Input is silent, and how long it is before the node says so, in
/// seconds: longer than the gap between two songs' beats.
const SILENT: f32 = 0.001;
const SILENT_FOR: f64 = 2.0;

/// The confidence under which the count goes on by itself.
const SURE: f32 = 0.35;

/// Further than this from where a pause held it, in beats, and the count was put there.
const MOVED: f64 = 0.1;

/// What the node says on its last line.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Says {
    #[default]
    NoSound,
    Silent,
    Finding,
    On,
    Lost,
    Held,
}

impl Says {
    const fn words(self) -> &'static str {
        match self {
            Self::NoSound => "no sound at the Main Input",
            Self::Silent => "the Main Input is silent",
            Self::Finding => "finding the beat…",
            Self::On => "on the beat",
            Self::Lost => "lost it, counting on",
            Self::Held => "held while the show is paused",
        }
    }
}

#[derive(Default)]
struct BeatTracker {
    /// The room's count as of the last tick, `None` while there is no beat.
    count: Option<f64>,
    /// The count with the Offset on it: a whole number is where a beat falls.
    place: f64,
    /// The beat One was pressed on, which Cycles and the bars are counted from.
    one: f64,
    offset: f64,
    bar: f64,
    period: f64,
    confidence: f32,
    epoch: u32,
    held: bool,
    /// When the Main Input was last heard, on the wall's clock.
    heard: Option<f64>,
    hand: Gate,
    beat: Gate,
    downbeat: Gate,
    says: Says,
}

impl BeatTracker {
    fn publish(&self, id: NodeId, ctx: &mut TickContext<'_>) {
        ctx.publish(id, "cycles", self.place - self.one);
        let phase = phasor::fraction(self.place, 1.0);
        ctx.publish(id, "phase", if phase < 1.0 { phase } else { 0.0 });
        let bpm = if self.period > 0.0 {
            60.0 / self.period
        } else {
            0.0
        };
        ctx.publish(id, "bpm", bpm);
        ctx.publish(id, "confidence", f64::from(self.confidence));
    }

    /// Say the count was put where it is, and close what a beat was holding open.
    fn jumped(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        ctx.jump(id, "cycles");
        ctx.jump(id, "phase");
        fire(id, ctx, "beat", &mut self.beat, vec![(0.0, false)]);
        fire(id, ctx, "downbeat", &mut self.downbeat, vec![(0.0, false)]);
    }

    fn starts_a_bar(&self, beat: f64) -> bool {
        (beat - self.one).rem_euclid(self.bar) == 0.0
    }
}

impl CpuNode for BeatTracker {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn debug(&self) -> Option<String> {
        Some(format!("{:.3} beats, {:?}", self.place, self.says))
    }

    fn status(&self) -> Option<String> {
        Some(self.says.words().to_string())
    }

    fn gear(&self) -> Option<Reading> {
        Some(Reading::Beat {
            beats: self.place - self.one,
            bar: self.bar.max(1.0) as u32,
            bpm: (self.period > 0.0).then(|| (60.0 / self.period) as f32),
            confidence: self.confidence,
        })
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let pressed = ctx.last_down(id, "one", &mut self.hand);
        self.bar = ctx.input(id, "bar").round().clamp(1.0, 16.0);
        if !ctx.time.playing {
            self.held = true;
            self.says = Says::Held;
            self.publish(id, ctx);
            return;
        }
        let held = std::mem::take(&mut self.held);
        let feed = ctx.main_input();
        let (beat, hears, rms) = (feed.beat, feed.hears, feed.analysis.rms);
        if !hears {
            self.heard = None;
        } else if rms > SILENT || self.heard.is_none() {
            self.heard = Some(ctx.elapsed);
        }

        if !hears || !beat.found() {
            self.says = match self.heard {
                None => Says::NoSound,
                Some(at) if ctx.elapsed - at > SILENT_FOR => Says::Silent,
                Some(_) => Says::Finding,
            };
            if self.count.take().is_some() {
                self.jumped(id, ctx);
                (self.place, self.one, self.period) = (0.0, 0.0, 0.0);
                self.confidence = 0.0;
            }
            self.publish(id, ctx);
            return;
        }

        self.period = f64::from(beat.period);
        self.confidence = beat.confidence;
        self.says = if beat.confidence < SURE {
            Says::Lost
        } else {
            Says::On
        };
        let jumped = ctx.time.jumped
            || self.epoch != beat.epoch
            || (self.count).is_none_or(|was| {
                // A whole beat back is another count: the file was heard afresh.
                beat.count < was - 1.0 || held && (beat.count - was).abs() > MOVED
            });
        self.epoch = beat.epoch;
        // A block that comes a little late leaves the count where it was.
        let was = self.count.filter(|_| !jumped).unwrap_or(beat.count);
        let count = beat.count.max(was);
        self.count = Some(count);

        // The tempo under an Offset changes a little all the time, and the place never falls for
        // it: only for a hand on the Offset.
        let offset = ctx.input(id, "offset").clamp(-250.0, 250.0) / 1000.0;
        let from = self.place;
        let place = count + offset / self.period;
        let moved = std::mem::replace(&mut self.offset, offset) != offset;
        self.place = if jumped || moved {
            place
        } else {
            place.max(from)
        };
        if jumped {
            self.jumped(id, ctx);
        }

        // The beat nearest a press is the first of a bar, by what was heard and not by the Offset.
        let mut bars = Vec::new();
        let old = self.one;
        let step = Step {
            from,
            to: self.place.max(from),
            jumped,
        };
        if let Some(at) = pressed {
            let f = ctx.fraction(at);
            self.one = (was + (count - was) * f).round();
            if self.one != old {
                ctx.jump(id, "cycles");
            }
            // Its beat gone by already, the press is the downbeat, unless that beat was one.
            let gone = if jumped {
                self.place
            } else {
                step.from + (step.to - step.from) * f
            };
            if self.one <= gone && (self.one - old).rem_euclid(self.bar) != 0.0 {
                bars.push((f, true));
            }
        }

        let mut beats = Vec::new();
        for (n, f) in step.crossings(0.0).take(MAX_EDGES_PER_FRAME) {
            beats.push((f, true));
            if self.starts_a_bar(n) {
                bars.push((f, true));
            }
        }
        for (_, f) in step.crossings(GATE).take(MAX_EDGES_PER_FRAME) {
            beats.push((f, false));
            bars.push((f, false));
        }
        fire(id, ctx, "beat", &mut self.beat, beats);
        fire(id, ctx, "downbeat", &mut self.downbeat, bars);
        self.publish(id, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Analysis;
    use crate::audio::beat::Beat;
    use crate::graph::{ControlValue, PortRef};
    use crate::nodes::cpu::NoAssets;
    use crate::nodes::{Edge, Event, MainInputFeed};
    use crate::transport::Time;
    use std::collections::{HashMap, HashSet};

    /// A frame at 50 a second.
    const DT: f64 = 0.02;

    /// One tracker and what is fed to it, a frame at a time.
    struct Rig {
        graph: Graph,
        id: NodeId,
        /// What is cabled into One.
        button: PortRef,
        node: BeatTracker,
        feed: MainInputFeed<'static>,
        time: Time,
        now: f64,
        numbers: HashMap<PortRef, f64>,
        jumps: HashSet<PortRef>,
        /// One pressed this far into the next frame, in seconds.
        press: Option<f32>,
        /// Every down of Beat and of Downbeat, in seconds from the first frame.
        beats: Vec<f64>,
        downbeats: Vec<f64>,
    }

    impl Rig {
        fn new() -> Self {
            let mut graph = Graph::new();
            let id = crate::nodes::add_to_graph(&mut graph, DEF.slug, emath::Pos2::ZERO).unwrap();
            let def = &crate::nodes::button::DEF;
            let button =
                crate::nodes::add_to_graph(&mut graph, def.slug, emath::Pos2::ZERO).unwrap();
            let button = PortRef::new(button, def.outputs[0].key);
            graph.connect(button, PortRef::new(id, "one")).unwrap();
            Self {
                graph,
                id,
                button,
                node: BeatTracker::default(),
                feed: MainInputFeed::default(),
                time: Time::default(),
                now: 0.0,
                numbers: HashMap::new(),
                jumps: HashSet::new(),
                press: None,
                beats: Vec::new(),
                downbeats: Vec::new(),
            }
        }

        /// One that is hearing a beat at 120 BPM.
        fn on() -> Self {
            let mut rig = Self::new();
            rig.hear(0.1);
            rig.feed.beat = Beat {
                count: 0.0,
                period: 0.5,
                confidence: 0.9,
                epoch: 1,
            };
            rig.frame();
            rig
        }

        fn hear(&mut self, rms: f32) {
            self.feed.hears = true;
            self.feed.analysis = Analysis {
                rms,
                ..Analysis::default()
            };
        }

        fn set(&mut self, key: &'static str, value: f32) {
            let node = self.graph.get_mut(self.id).unwrap();
            node.controls.insert(key, ControlValue::Float(value));
        }

        fn frame(&mut self) {
            self.now += DT;
            self.feed.beat = self.feed.beat.after(DT);
            self.jumps.clear();
            let mut actions: HashMap<PortRef, Vec<Event>> = HashMap::new();
            if let Some(at) = self.press.take() {
                let edge = Edge::Down;
                actions.insert(self.button, vec![Event::at(edge, at)]);
            }
            self.node.tick(
                self.id,
                &mut TickContext::new(
                    &self.graph,
                    &mut self.numbers,
                    &mut HashMap::new(),
                    &mut HashMap::new(),
                    &mut HashMap::new(),
                    &mut HashMap::new(),
                    &mut HashMap::new(),
                    &mut HashMap::new(),
                    &mut actions,
                    &HashMap::new(),
                    &mut self.jumps,
                    &HashSet::new(),
                    &HashMap::new(),
                    &NoAssets,
                    &HashMap::new(),
                    &HashMap::new(),
                    self.feed,
                    crate::pointer::Frame::default(),
                    &mut Vec::new(),
                    &mut Vec::new(),
                    &mut Vec::new(),
                    DT as f32,
                    self.now,
                    self.time,
                ),
            );
            for (port, to) in [("beat", &mut self.beats), ("downbeat", &mut self.downbeats)] {
                let events = actions.get(&PortRef::new(self.id, port));
                to.extend(
                    (events.into_iter().flatten().filter(|e| e.is_down()))
                        .map(|e| self.now - DT + f64::from(e.at)),
                );
            }
        }

        fn frames(&mut self, seconds: f64) {
            for _ in 0..(seconds / DT).round() as usize {
                self.frame();
            }
        }

        fn read(&self, port: &'static str) -> f64 {
            self.numbers[&PortRef::new(self.id, port)]
        }

        fn jumps(&self, port: &'static str) -> bool {
            self.jumps.contains(&PortRef::new(self.id, port))
        }
    }

    fn near(said: &[f64], asked: &[f64]) {
        let same =
            said.len() == asked.len() && said.iter().zip(asked).all(|(a, b)| (a - b).abs() < 1e-3);
        assert!(same, "{said:?}, not {asked:?}");
    }

    #[test]
    fn a_beat_fires_where_it_fell_and_a_downbeat_every_bar() {
        let mut rig = Rig::on();
        assert!(rig.jumps("cycles") && rig.jumps("phase"));
        rig.frames(4.2);
        near(&rig.beats, &[0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0]);
        near(&rig.downbeats, &[2.0, 4.0]);
        assert!((rig.read("cycles") - rig.now * 2.0).abs() < 1e-6);
        assert!((rig.read("phase") - (rig.now * 2.0).fract()).abs() < 1e-6);
        assert_eq!(rig.read("bpm"), 120.0);
        assert!(!rig.jumps("cycles"));
        rig.set("bar", 3.0);
        rig.downbeats.clear();
        rig.frames(3.0);
        near(&rig.downbeats, &[4.5, 6.0]);
    }

    #[test]
    fn one_moves_the_downbeat_and_not_the_beat() {
        let mut rig = Rig::on();
        // A little after the third beat, which has gone: it is a downbeat at the press.
        rig.frames(1.5);
        rig.press = Some(0.01);
        rig.frame();
        assert!(rig.jumps("cycles") && !rig.jumps("phase"));
        near(&rig.downbeats, &[1.53]);
        assert!(rig.read("cycles") < 0.1);
        rig.frames(2.2);
        near(&rig.downbeats, &[1.53, 3.5]);
        near(&rig.beats, &[0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5]);
        // A little before a beat: the downbeat waits for it.
        rig.frames(4.40 - rig.now);
        rig.downbeats.clear();
        rig.press = Some(0.0);
        rig.frames(0.2);
        near(&rig.downbeats, &[4.5]);
        // On a beat that was one already, it is not fired twice.
        rig.press = Some(0.0);
        rig.frames(0.1);
        near(&rig.downbeats, &[4.5]);
        assert_eq!(rig.beats.len(), 9);
    }

    #[test]
    fn an_offset_moves_the_beat_and_the_tempo_under_it_does_not() {
        let mut rig = Rig::on();
        rig.set("offset", 100.0);
        rig.frames(1.2);
        near(&rig.beats, &[0.4, 0.9]);
        // A period that wanders moves the Offset's share of a beat, and the count never falls.
        let mut before = rig.read("cycles");
        for n in 0..100 {
            rig.feed.beat.period = if n % 2 == 0 { 0.45 } else { 0.55 };
            rig.frame();
            assert!(rig.read("cycles") >= before);
            before = rig.read("cycles");
        }
    }

    #[test]
    fn a_jump_fires_nothing_it_passed() {
        let mut rig = Rig::on();
        rig.frames(1.2);
        rig.beats.clear();
        rig.feed.beat.count += 10.0;
        rig.feed.beat.epoch += 1;
        rig.frame();
        assert!(rig.jumps("cycles") && rig.beats.is_empty());
        assert!(rig.read("cycles") > 12.0);
        rig.frames(0.4);
        assert_eq!(rig.beats.len(), 1);
        rig.feed.beat.count -= 8.0;
        rig.frame();
        assert!(rig.jumps("cycles") && rig.beats.len() == 1);
        assert!(rig.read("cycles") < 6.0);
    }

    #[test]
    fn a_paused_show_holds_and_plays_on_with_the_room() {
        let mut rig = Rig::on();
        rig.frames(1.2);
        let held = rig.read("cycles");
        rig.beats.clear();
        rig.time.playing = false;
        rig.frames(3.0);
        assert_eq!((rig.read("cycles"), rig.beats.len()), (held, 0));
        assert_eq!(rig.node.says, Says::Held);
        rig.time.playing = true;
        rig.frame();
        assert!(rig.jumps("cycles") && rig.beats.is_empty());
        assert!((rig.read("cycles") - rig.now * 2.0).abs() < 1e-6);
        // A file stops with the show, and there is nothing to jump over.
        rig.time.playing = false;
        let there = rig.feed.beat;
        rig.frames(1.0);
        rig.time.playing = true;
        rig.feed.beat = there;
        rig.frame();
        assert!(!rig.jumps("cycles"));
    }

    #[test]
    fn it_says_what_it_waits_for() {
        let mut rig = Rig::new();
        rig.frame();
        assert_eq!(rig.node.says, Says::NoSound);
        rig.hear(0.0);
        rig.frame();
        assert_eq!(rig.node.says, Says::Finding);
        rig.frames(2.2);
        assert_eq!(rig.node.says, Says::Silent);
        rig.hear(0.1);
        rig.frame();
        assert_eq!(rig.node.says, Says::Finding);
        assert!(rig.numbers.values().all(|v| *v == 0.0) && rig.numbers.len() == 4);

        let mut rig = Rig::on();
        assert_eq!(rig.node.says, Says::On);
        rig.feed.beat.confidence = 0.1;
        rig.frames(0.6);
        assert_eq!((rig.node.says, rig.beats.len()), (Says::Lost, 1));
        rig.feed.hears = false;
        rig.frame();
        assert_eq!(rig.node.says, Says::NoSound);
        assert_eq!((rig.read("cycles"), rig.read("bpm")), (0.0, 0.0));
        assert!(rig.jumps("cycles"));
    }
}
