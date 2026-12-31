// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: the nodes that turn one kind of cable into another, and the inputs that take sound alone.

#[path = "common/mod.rs"]
mod common;

use common::{add_on, connect};
use supersilvia::graph::{ControlValue, NodeId, PortRef};
use supersilvia::ui::Uniforms;
use supersilvia::{App, Command};

struct Patch(App);

impl Patch {
    fn new() -> Self {
        Self(App::headless())
    }

    fn add(&mut self, slug: &'static str) -> NodeId {
        let on = self.0.graph().default_workspace();
        add_on(&mut self.0, slug, on)
    }

    fn cable(&mut self, from: NodeId, out: &'static str, to: NodeId, input: &'static str) {
        connect(&mut self.0, (from, out), (to, input));
    }

    fn set(&mut self, node: NodeId, key: &'static str, value: f32) {
        let value = ControlValue::Float(value);
        let set = Command::SetControl { node, key, value };
        self.0.apply(set).unwrap();
    }

    fn range(&mut self, count: f32, from: f32, to: f32) -> NodeId {
        let range = self.add("range");
        self.set(range, "count", count);
        self.set(range, "from", from);
        self.set(range, "to", to);
        range
    }

    fn tick(&mut self) {
        self.0.push_inputs();
        self.0.publish_plan();
        self.0.tick(1.0 / 60.0);
    }

    fn press(&mut self, node: NodeId, key: &'static str, down: bool) {
        self.0.press(PortRef::new(node, key), down);
        self.tick();
    }

    /// A number, to three places.
    fn number(&self, node: NodeId, key: &'static str) -> Option<f64> {
        let number = self.0.uniform(PortRef::new(node, key));
        number.map(|n| (n * 1000.0).round() / 1000.0)
    }

    fn list(&self, node: NodeId, key: &'static str) -> Vec<f64> {
        let list = Uniforms::of(self.0.snapshot()).list(PortRef::new(node, key));
        let list = list.unwrap_or_default().iter();
        list.map(|n| (n * 1000.0).round() / 1000.0).collect()
    }

    fn text(&self, node: NodeId, key: &'static str) -> String {
        let text = Uniforms::of(self.0.snapshot()).text(PortRef::new(node, key));
        text.unwrap_or_default().to_owned()
    }
}

/// Each side of the level is a gate of its own, and a number by itself is of no item.
#[test]
fn a_number_that_crosses_a_level_fires() {
    let mut p = Patch::new();
    let (number, crossing) = (p.add("add"), p.add("crossing"));
    p.cable(number, "output", crossing, "input");
    let mut said = Vec::new();
    for value in [0.2, 0.3, 0.8, 0.9, 0.1] {
        p.set(number, "a", value);
        p.tick();
        let edges = |key| p.0.edges(PortRef::new(crossing, key)).to_vec();
        let (above, below) = (edges("above"), edges("below"));
        assert!(above.iter().chain(&below).all(|event| event.item.is_none()));
        let downs = |edges: &[supersilvia::nodes::Event]| -> Vec<bool> {
            edges.iter().map(|event| event.is_down()).collect()
        };
        said.push((downs(&above), downs(&below)));
    }
    let want = [
        (vec![], vec![true]),
        (vec![], vec![]),
        (vec![true], vec![false]),
        (vec![], vec![]),
        (vec![false], vec![true]),
    ];
    assert_eq!(said, want);
}

/// A list fires for each item, and one that is gone lets go.
#[test]
fn each_item_of_a_list_crosses_by_itself() {
    let mut p = Patch::new();
    let range = p.range(4.0, 0.0, 1.0);
    let crossing = p.add("crossing");
    p.cable(range, "list", crossing, "input");
    p.tick();
    assert_eq!(p.list(crossing, "above"), [0.0, 0.0, 1.0, 1.0]);
    let above = PortRef::new(crossing, "above");
    let items = |p: &Patch| -> Vec<_> {
        let edges = p.0.edges(above).iter();
        edges.map(|e| (e.is_down(), e.item)).collect()
    };
    assert_eq!(items(&p), [(true, Some(2)), (true, Some(3))]);
    p.set(range, "count", 1.0);
    p.tick();
    assert_eq!(items(&p), [(false, Some(2)), (false, Some(3))]);
    assert_eq!(p.list(crossing, "above"), [0.0]);
}

/// A color is numbers in the frame it is made, one or a list of them.
#[test]
fn colors_come_apart_into_numbers() {
    let mut p = Patch::new();
    let hues = p.range(3.0, 0.0, 0.5);
    let hsla = p.add("hsla");
    p.set(hsla, "s", 1.0);
    let (pick, split) = (p.add("pickcolor"), p.add("splitcolors"));
    p.cable(hues, "list", hsla, "h");
    p.cable(hsla, "output", pick, "colors");
    p.cable(hsla, "output", split, "colors");
    p.set(pick, "index", 2.0);
    p.tick();
    assert_eq!(p.list(split, "hue"), [0.0, 0.25, 0.5]);
    assert_eq!(p.list(split, "red"), [1.0, 0.5, 0.0]);
    let color = p.0.uniform_color(PortRef::new(pick, "color"));
    let color = color.map(|c| c.map(|v| (v * 100.0).round()));
    assert_eq!(color, Some([0.0, 100.0, 100.0, 100.0]));
    assert_eq!(p.number(pick, "hue"), Some(0.5));
    assert_eq!(p.number(pick, "luminosity"), Some(0.787));
    p.set(hues, "count", 0.0);
    p.tick();
    assert_eq!(p.number(pick, "hue"), None);
    assert_eq!(p.0.uniform_color(PortRef::new(pick, "color")), None);
}

/// A list goes into words and comes out of them the same.
#[test]
fn a_list_is_written_and_read_back() {
    let mut p = Patch::new();
    let range = p.range(3.0, -1.0, 1.5);
    let (write, read) = (p.add("listtotext"), p.add("readnumbers"));
    p.cable(range, "list", write, "list");
    p.cable(write, "text", read, "words");
    p.tick();
    assert_eq!(p.text(write, "text"), "-1, 0.25, 1.5");
    assert_eq!(p.list(read, "numbers"), [-1.0, 0.25, 1.5]);
    assert_eq!(p.number(read, "number"), Some(-1.0));
}

/// One press plays every pitch there is, and what comes out of the other end is what went in.
#[test]
fn a_button_plays_a_chord() {
    let mut p = Patch::new();
    let pitches = p.range(3.0, 27.5, 55.0);
    let (play, apart) = (p.add("gatestonotes"), p.add("notestogates"));
    let last = p.add("lastnote");
    p.cable(pitches, "list", play, "hz");
    p.cable(play, "notes", apart, "notes");
    p.cable(play, "notes", last, "notes");
    p.tick();
    assert_eq!(p.list(apart, "gate"), [0.0; 3]);
    assert_eq!(p.number(last, "pitch"), None, "nothing has been played");
    p.press(play, "play", true);
    assert_eq!(p.list(apart, "pitch"), [27.5, 41.25, 55.0]);
    assert_eq!(p.list(apart, "velocity"), [0.8; 3]);
    assert_eq!(p.list(apart, "gate"), [1.0; 3]);
    assert_eq!(p.number(last, "pitch"), Some(55.0));
    assert_eq!(p.number(last, "note"), Some(33.0));
    assert_eq!(p.text(last, "name"), "A1");
    p.press(play, "play", false);
    assert_eq!(p.list(apart, "gate"), [0.0; 3]);
    let gate = p.0.edges(PortRef::new(last, "gate"));
    assert!(gate.len() == 1 && !gate[0].is_down(), "{gate:?}");
    assert_eq!(p.number(last, "pitch"), Some(55.0), "it stays");
}

/// A list of gates plays each its own pitch, and nothing hangs with its cable out.
#[test]
fn each_gate_of_a_list_plays_its_own_pitch() {
    let mut p = Patch::new();
    let levels = p.range(3.0, 0.0, 1.0);
    let pitches = p.range(3.0, 30.0, 90.0);
    let (crossing, play) = (p.add("crossing"), p.add("gatestonotes"));
    let apart = p.add("notestogates");
    p.cable(levels, "list", crossing, "input");
    p.cable(crossing, "above", play, "play");
    p.cable(pitches, "list", play, "hz");
    p.cable(play, "notes", apart, "notes");
    p.tick();
    assert_eq!(p.list(apart, "gate"), [0.0, 0.0, 1.0]);
    assert_eq!(p.list(apart, "pitch"), [30.0, 60.0, 90.0]);
    let to = PortRef::new(play, "play");
    p.0.apply(Command::DisconnectPort(to)).unwrap();
    p.tick();
    assert_eq!(p.list(apart, "gate"), [0.0; 3]);
}

/// An input of sounds alone takes no number, and takes math that may be a sound, which it stays in
/// when the sound is taken out of that.
#[test]
fn only_a_sound_goes_where_only_a_sound_does() {
    let mut p = Patch::new();
    let (number, range) = (p.add("counter"), p.range(2.0, 0.0, 1.0));
    let (tone, sum, filter) = (p.add("tone"), p.add("add"), p.add("filter"));
    let into = PortRef::new(filter, "input");
    for from in [PortRef::new(number, "value"), PortRef::new(range, "list")] {
        assert!(p.0.graph().can_connect(from, into).is_err(), "{from:?}");
        assert!(supersilvia::nodes::can_bridge(p.0.graph(), from, into));
        let cutoff = PortRef::new(filter, "cutoff");
        assert!(p.0.graph().can_connect(from, cutoff).is_ok(), "{from:?}");
    }
    p.cable(sum, "output", filter, "input");
    p.cable(tone, "sound", sum, "a");
    let out = PortRef::new(sum, "a");
    p.0.apply(Command::DisconnectPort(out)).unwrap();
    assert_eq!(
        p.0.graph().source_of(into),
        Some(PortRef::new(sum, "output"))
    );
}
