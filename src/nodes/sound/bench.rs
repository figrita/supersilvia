// SPDX-License-Identifier: AGPL-3.0-or-later

//! A place to hear one node in a test: a real graph with it in it, played by the real engine into
//! a buffer. And what to measure the buffer with.

use super::patch::{ends, patch};
use crate::audio::engine::{Change, Engine, Program, SECOND, Said, What};
use crate::audio::reel::{Reel, Reeled, Reels};
use crate::audio::samples::Samples;
use crate::graph::{ControlValue, Graph, NodeId, PortRef};
use crate::nodes::Assets;
use crate::nodes::action::Edge;
use crate::nodes::cpu::{NoAssets, number};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

/// No files, and reels with room on them, which a tick would make.
#[derive(Default)]
struct Reeling {
    reels: Reels,
    held: Mutex<Vec<Arc<Reel>>>,
    late: i64,
}

impl Assets for Reeling {
    fn resolve(&self, reference: &str) -> PathBuf {
        NoAssets.resolve(reference)
    }

    fn cache_dir(&self) -> PathBuf {
        NoAssets.cache_dir()
    }

    fn reel(&self, node: NodeId, nth: usize) -> Reeled {
        let reeled = self.reels.of(node, nth);
        reeled.reel.make_room((0..4).map(|s| s * 48_000));
        reeled.reel.late.store(self.late, Ordering::Relaxed);
        self.held.lock().unwrap().push(Arc::clone(&reeled.reel));
        reeled
    }
}

pub struct Bench {
    pub graph: Graph,
    /// The node that is heard.
    pub under: NodeId,
    lists: HashMap<PortRef, Vec<f64>>,
    presses: Vec<(PortRef, i64, Option<u8>, Edge)>,
    turns: Vec<(PortRef, i64, f64, usize)>,
    /// How many items an action has.
    items: HashMap<PortRef, usize>,
    files: Vec<Samples>,
    /// How many samples late what it records comes in. Each time it is played it has reels of its own.
    pub late: i64,
}

impl Bench {
    pub fn new(slug: &str) -> Self {
        let mut graph = Graph::new();
        let under = add(&mut graph, slug);
        Self {
            graph,
            under,
            lists: HashMap::new(),
            presses: Vec::new(),
            turns: Vec::new(),
            items: HashMap::new(),
            files: Vec::new(),
            late: 0,
        }
    }

    /// Another node beside it.
    pub fn add(&mut self, slug: &str) -> NodeId {
        add(&mut self.graph, slug)
    }

    fn key(&self, node: NodeId, key: &str) -> &'static str {
        let node = self.graph.get(node).unwrap();
        // The notes of one that plays its own have no port.
        let own = crate::graph::NOTES.into_iter().find(|own| *own == key);
        let own = own.filter(|_| node.plays_itself());
        node.input(key).map(|port| port.key).or(own).expect(key)
    }

    pub fn set(&mut self, key: &str, value: f64) {
        self.set_of(self.under, key, value);
    }

    pub fn set_of(&mut self, node: NodeId, key: &str, value: f64) {
        let key = self.key(node, key);
        let node = self.graph.get_mut(node).unwrap();
        node.controls.insert(key, ControlValue::Float(value as f32));
    }

    pub fn option(&mut self, key: &str, value: &str) {
        self.option_of(self.under, key, value);
    }

    pub fn option_of(&mut self, node: NodeId, key: &str, value: &str) {
        let node = self.graph.get_mut(node).unwrap();
        let key = node.def.option(key).expect(key).key;
        node.options.insert(key, value.to_string());
    }

    pub fn formula(&mut self, node: NodeId, text: &str) {
        self.graph.write_formula(node, "formula", text).unwrap();
        let written = self.graph.get(node).unwrap().formula().unwrap();
        assert!(written.fault().is_none(), "{text}");
    }

    pub fn cable(&mut self, from: NodeId, out: &str, to: NodeId, input: &str) {
        let out = self.graph.get(from).unwrap().output(out).expect(out).key;
        let input = self.key(to, input);
        let (from, to) = (PortRef::new(from, out), PortRef::new(to, input));
        self.graph.connect(from, to).unwrap();
    }

    /// Cable silence into `input`, so that `node` is worked out at every sample.
    pub fn sounds(&mut self, node: NodeId, input: &str) {
        let quiet = self.add("hiss");
        self.set_of(quiet, "level", 0.0);
        self.cable(quiet, "sound", node, input);
    }

    /// A sound that stands at `value`, into an input of the node that is heard.
    pub fn input_number(&mut self, input: &str, value: f64) {
        let steady = self.add("formula");
        self.formula(steady, &format!("a + {value}"));
        self.sounds(steady, "a");
        self.cable(steady, "output", self.under, input);
    }

    /// What is cabled into an input.
    pub fn source_of(&self, node: NodeId, input: &str) -> (NodeId, &'static str) {
        let from = self
            .graph
            .source_of(PortRef::new(node, self.key(node, input)));
        let from = from.unwrap();
        (from.node, from.key)
    }

    /// A list on an input of the node that is heard.
    pub fn list(&mut self, input: &str, items: &[f64]) {
        self.list_of(self.under, input, items);
    }

    pub fn list_of(&mut self, node: NodeId, input: &str, items: &[f64]) {
        let to = PortRef::new(node, self.key(node, input));
        if self.graph.source_of(to).is_none() {
            let list = self.add("list");
            self.cable(list, "list", node, input);
        }
        self.lists.insert(to, items.to_vec());
    }

    /// A number the node that is heard keeps with no port.
    pub fn keep(&mut self, key: &'static str, value: f64) {
        let node = self.graph.get_mut(self.under).unwrap();
        let held = node.controls.insert(key, ControlValue::Float(value as f32));
        assert!(held.is_some(), "{key}");
    }

    /// A number of the node that is heard is another from a sample on.
    pub fn turn(&mut self, key: &'static str, at: i64, value: f64) {
        self.turns
            .push((PortRef::new(self.under, key), at, value, 0));
    }

    /// The same, in a line over so many samples.
    pub fn glide(&mut self, key: &'static str, at: i64, value: f64, over: usize) {
        self.turns
            .push((PortRef::new(self.under, key), at, value, over));
    }

    /// Something that happens on an action of the node that is heard, at a sample.
    pub fn press(&mut self, input: &str, at: i64, edge: Edge) {
        self.press_of(self.under, input, at, edge);
    }

    pub fn press_of(&mut self, node: NodeId, input: &str, at: i64, edge: Edge) {
        let to = PortRef::new(node, self.key(node, input));
        self.presses.push((to, at, None, edge));
    }

    /// Something that happens on one item of an action that has so many, at a sample.
    pub fn press_item(
        &mut self,
        (node, input): (NodeId, &str),
        (item, many): (u8, usize),
        at: i64,
        edge: Edge,
    ) {
        let to = PortRef::new(node, self.key(node, input));
        self.items.insert(to, many);
        self.presses.push((to, at, Some(item), edge));
    }

    /// The file the Tape that is heard plays.
    pub fn file(&mut self, sound: Samples) {
        self.file_of(self.under, sound);
    }

    pub fn file_of(&mut self, node: NodeId, sound: Samples) {
        self.file_at(node, "file", sound);
    }

    /// The file one of the options of the node that is heard names.
    pub fn file_on(&mut self, option: &str, sound: Samples) {
        self.file_at(self.under, option, sound);
    }

    fn file_at(&mut self, node: NodeId, option: &str, sound: Samples) {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("bench-{next}.wav");
        sound.stand_for(&name, &NoAssets);
        self.option_of(node, option, &name);
        self.files.push(sound);
    }

    /// The first `seconds` of the first thing it gives.
    pub fn play(&self, seconds: f64) -> Vec<f32> {
        self.play_by(seconds, usize::MAX).0
    }

    /// The first `seconds` of one of the things it gives.
    pub fn play_of(&self, out: &'static str, seconds: f64) -> Vec<f32> {
        self.play_out(out, seconds, usize::MAX).0
    }

    /// How many voices the sound that leaves `node` has.
    pub fn voices(&self, node: NodeId) -> usize {
        let mut voices = self.play_by(0.0, 1).1.into_iter();
        voices.find(|(port, _)| port.node == node).unwrap().1
    }

    /// The same asked for `cut` samples at a time, and how many voices each sound has.
    pub fn play_by(&self, seconds: f64, cut: usize) -> (Vec<f32>, Vec<(PortRef, usize)>) {
        let out = self.graph.get(self.under).unwrap().outputs[0].key;
        self.play_out(out, seconds, cut)
    }

    fn play_out(
        &self,
        out: &'static str,
        seconds: f64,
        cut: usize,
    ) -> (Vec<f32>, Vec<(PortRef, usize)>) {
        let mut graph = self.graph.clone();
        let listen = add(&mut graph, "listen");
        let from = PortRef::new(self.under, out);
        graph.connect(from, PortRef::new(listen, "input")).unwrap();
        // What the Listen hears, and not what a node is heard as by itself.
        let mut ends = ends(&graph, |_| true);
        ends.retain(|ending| ending.node == listen);
        let reeling = Reeling {
            late: self.late,
            ..Reeling::default()
        };
        let patch = patch(&graph, &ends, &reeling);
        let mut changes: Vec<Change> = Vec::new();
        for (i, to) in patch.numbers.iter().enumerate() {
            let what = What::Number(i, number(&graph, &HashMap::new(), *to), 0);
            changes.push(Change { at: 0, what });
        }
        for (i, to) in patch.lists.iter().enumerate() {
            let what = What::List(i, self.lists[to].clone(), 0);
            changes.push(Change { at: 0, what });
        }
        for (to, at, item, edge) in &self.presses {
            // Each output that is made hears it by itself.
            let all = || (0..patch.presses.len()).filter(|i| patch.presses[*i] == *to);
            assert!(all().next().is_some(), "nothing hears {to:?}");
            for i in all() {
                let what = What::Press(i, *item, *edge);
                changes.push(Change { at: *at, what });
            }
        }
        for (to, at, value, over) in &self.turns {
            let all = || (0..patch.numbers.len()).filter(|i| patch.numbers[*i] == *to);
            assert!(all().next().is_some(), "nothing reads {to:?}");
            for i in all() {
                let what = What::Number(i, *value, *over);
                changes.push(Change { at: *at, what });
            }
        }
        changes.sort_by_key(|c| c.at);
        let widths = patch.plan.widths(
            |i| self.lists[&patch.lists[i]].len(),
            |i| self.items.get(&patch.presses[i]).copied().unwrap_or(1),
        );
        let program = Program::new(&patch.plan, &widths).unwrap();
        let voices = program.voices().collect();
        let mut engine = Engine::new(0, 0);
        engine.hear(Said {
            from: 0,
            program: Some(program),
            changes,
            playing: true,
        });
        let (mut all, mut left) = (Vec::new(), (seconds * SECOND) as usize);
        while left > 0 {
            let played = engine.play(left.min(cut));
            left -= left.min(cut);
            assert_eq!(played.broke, []);
            assert!(played.mix.iter().all(|s| *s == [0.0; 2]), "nobody hears it");
            all.extend(played.each[0].1.iter().map(|s| s[0]));
        }
        (all, voices)
    }
}

fn add(graph: &mut Graph, slug: &str) -> NodeId {
    crate::nodes::add_to_graph(graph, slug, emath::Pos2::ZERO).expect(slug)
}

/// How loud a stretch is: the root of its mean square.
pub fn level(sound: &[f32]) -> f64 {
    let sum: f64 = sound.iter().map(|v| f64::from(*v).powi(2)).sum();
    (sum / sound.len() as f64).sqrt()
}

pub fn peak(sound: &[f32]) -> f32 {
    sound.iter().map(|v| v.abs()).fold(0.0, f32::max)
}

/// How much of a stretch is at `hz`, through a window that keeps what is beside it out.
pub fn power_at(sound: &[f32], hz: f64) -> f64 {
    let n = sound.len() as f64;
    let (mut re, mut im) = (0.0, 0.0);
    for (i, v) in sound.iter().enumerate() {
        let window = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n).cos();
        let turn = std::f64::consts::TAU * hz * i as f64 / SECOND;
        re += f64::from(*v) * window * turn.cos();
        im += f64::from(*v) * window * turn.sin();
    }
    (re * re + im * im) / (n * n)
}
