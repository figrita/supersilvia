// SPDX-License-Identifier: AGPL-3.0-or-later

//! A place to hear one node in a test: a real graph with it in it, played by the real engine into
//! a buffer. And what to measure the buffer with.

use super::patch::{ends, patch};
use crate::audio::engine::{Change, Engine, Program, SECOND, Said, What};
use crate::audio::samples::Samples;
use crate::graph::{ControlValue, Graph, NodeId, PortRef};
use crate::nodes::action::Edge;
use crate::nodes::cpu::{NoAssets, number};
use std::collections::HashMap;

pub struct Bench {
    pub graph: Graph,
    /// The node that is heard.
    pub under: NodeId,
    lists: HashMap<PortRef, Vec<f64>>,
    presses: Vec<(PortRef, i64, Edge)>,
    files: Vec<Samples>,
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
            files: Vec::new(),
        }
    }

    /// Another node beside it.
    pub fn add(&mut self, slug: &str) -> NodeId {
        add(&mut self.graph, slug)
    }

    fn key(&self, node: NodeId, key: &str) -> &'static str {
        self.graph.get(node).unwrap().input(key).expect(key).key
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
        let to = PortRef::new(self.under, self.key(self.under, input));
        if self.graph.source_of(to).is_none() {
            let list = self.add("list");
            self.cable(list, "list", self.under, input);
        }
        self.lists.insert(to, items.to_vec());
    }

    /// A number the node that is heard keeps with no port.
    pub fn keep(&mut self, key: &'static str, value: f64) {
        let node = self.graph.get_mut(self.under).unwrap();
        let held = node.controls.insert(key, ControlValue::Float(value as f32));
        assert!(held.is_some(), "{key}");
    }

    /// Something that happens on an action of the node that is heard, at a sample.
    pub fn press(&mut self, input: &str, at: i64, edge: Edge) {
        self.press_of(self.under, input, at, edge);
    }

    pub fn press_of(&mut self, node: NodeId, input: &str, at: i64, edge: Edge) {
        let to = PortRef::new(node, self.key(node, input));
        self.presses.push((to, at, edge));
    }

    /// The file every Sound File on it plays.
    pub fn file(&mut self, sound: Samples) {
        self.file_on("file", sound);
    }

    /// The file one of the options of the node that is heard names.
    pub fn file_on(&mut self, option: &str, sound: Samples) {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("bench-{next}.wav");
        sound.pose_as(&name, &NoAssets);
        self.option(option, &name);
        self.files.push(sound);
    }

    /// The first `seconds` of the first thing it gives.
    pub fn play(&self, seconds: f64) -> Vec<f32> {
        self.play_of(self.graph.get(self.under).unwrap().outputs[0].key, seconds)
    }

    /// The first `seconds` of one of the things it gives.
    pub fn play_of(&self, out: &'static str, seconds: f64) -> Vec<f32> {
        let mut graph = self.graph.clone();
        let listen = add(&mut graph, "listen");
        let from = PortRef::new(self.under, out);
        graph.connect(from, PortRef::new(listen, "input")).unwrap();
        let patch = patch(&graph, &ends(&graph, |_| true), &NoAssets);
        let mut changes: Vec<Change> = Vec::new();
        for (i, to) in patch.numbers.iter().enumerate() {
            let what = What::Number(i, number(&graph, &HashMap::new(), *to), 0);
            changes.push(Change { at: 0, what });
        }
        for (i, to) in patch.lists.iter().enumerate() {
            let what = What::List(i, self.lists[to].clone(), 0);
            changes.push(Change { at: 0, what });
        }
        for (to, at, edge) in &self.presses {
            let i = patch.presses.iter().position(|p| p == to).unwrap();
            let what = What::Press(i, *edge);
            changes.push(Change { at: *at, what });
        }
        changes.sort_by_key(|c| c.at);
        let mut engine = Engine::new(0, 0);
        engine.hear(Said {
            from: 0,
            program: Some(Program::new(patch.plan).unwrap()),
            changes,
            playing: true,
        });
        let played = engine.play((seconds * SECOND) as usize);
        assert_eq!(played.broke, []);
        assert!(played.mix.iter().all(|s| *s == [0.0; 2]), "nobody hears it");
        played.each[0].1.iter().map(|s| s[0]).collect()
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
