// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the graph says of its sound: from each node a sound ends in, back over the cables, to the
//! numbers, the lists and the actions it is made from.
//!
//! **Any node that works numbers out from numbers is one that works a sound out from sounds**
//! ([`Reads`]): its own function is asked at a sample as it is at a frame. So an Add and a Formula
//! need nothing here.

use super::soundout::{LEFT_OUT, RIGHT, RIGHT_OUT};
use super::{End, MONO, OUTPUT, Role};
use crate::audio::engine::{Feed, In, Io, Out, Outside, Plan, Setup, Several, Unit, unit};
use crate::formula::Scratch;
use crate::graph::{Graph, NOTES, Node, NodeId, PortDef, PortRef, PortType, Value};
use crate::nodes::cpu::number;
use crate::nodes::noterow::GATE;
use crate::nodes::{Assets, Control, EvalFn, NodeDef, Reads};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

/// A patch's sound, and where what is not sound in it is read: the inputs its numbers, its lists
/// and its actions are on, by the places [`Plan`] gave them.
#[derive(Default)]
pub struct Patch {
    pub plan: Plan,
    pub numbers: Vec<PortRef>,
    pub lists: Vec<PortRef>,
    pub presses: Vec<PortRef>,
    /// The outputs whose sound a tick hands over, by their places in the plan.
    pub givens: Vec<Outside>,
}

/// A node a sound ends in.
#[derive(Debug, Clone, PartialEq)]
pub struct Ending {
    pub node: NodeId,
    pub end: End,
    /// The timelines it is a clip of.
    pub on: Vec<NodeId>,
}

impl Ending {
    /// One that is heard by itself: what the node gives.
    pub fn alone(node: NodeId) -> Self {
        Self {
            node,
            end: ALONE,
            on: Vec::new(),
        }
    }
}

/// What ends in a node of this kind: in one that is heard, and in one that records.
fn ending_of(def: &NodeDef) -> Option<End> {
    match def.sound {
        Some(Role::Ends(end)) => Some(end),
        _ => def.speaks,
    }
}

/// Every node `awake` a sound ends in. None is a patch that makes no sound and costs nothing.
pub fn ends(graph: &Graph, awake: impl Fn(NodeId) -> bool) -> Vec<Ending> {
    let timelines = graph.iter().filter(|(id, _)| awake(*id));
    let timelines = timelines.filter_map(|(id, n)| Some((id, n.timeline()?.patches())));
    let timelines: Vec<_> = timelines.collect();
    let ends = graph
        .iter()
        .filter_map(|(id, node)| match ending_of(node.def) {
            Some(mut end) if awake(id) => {
                end.speaks &= node.option(super::soundout::SPEAKERS) != crate::nodes::OFF;
                // A clip of a Tape plays its file, and not what the Tape plays.
                let is_tape = std::ptr::eq(node.def, &raw const super::tape::DEF);
                let on = timelines
                    .iter()
                    .filter(|(_, patches)| patches.contains(&id) && !is_tape);
                Some(Ending {
                    node: id,
                    end,
                    on: on.map(|(timeline, _)| *timeline).collect(),
                })
            }
            _ => None,
        });
    ends.collect()
}

/// Whether anything has what ends here: the speakers, a timeline, a node that listens for itself, one
/// that may record what comes to it, or
/// a cable that a node of the patch gives something else than sound by, as a Tape does its
/// Position. What nothing has is not made, so a tab with its Speakers off costs nothing.
pub fn is_had(graph: &Graph, ending: &Ending) -> bool {
    let node = graph.get(ending.node);
    let listens = node.is_some_and(|n| matches!(n.def.sound, Some(Role::Ends(end)) if !end.speaks));
    let records = node.is_some_and(|node| {
        let sounds = graph.cables_into(ending.node).iter();
        let mut sounds = sounds.filter(|c| takes_all(node.def, c.to.key));
        node.def.speaks.is_some() && sounds.next().is_some()
    });
    if listens || records || ending.end.speaks || !ending.on.is_empty() {
        return true;
    }
    let mut seen = HashSet::new();
    let mut stack = vec![ending.node];
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        for cable in graph.cables_into(id) {
            if graph.carries(cable.from).is_some_and(PortType::is_sound) {
                stack.push(cable.from.node);
            }
        }
    }
    if node.is_some_and(|node| node.def.speaks.is_none()) {
        seen.remove(&ending.node);
    }
    graph.connections().iter().any(|cable| {
        seen.contains(&cable.from.node)
            && !graph.carries(cable.from).is_some_and(PortType::is_sound)
    })
}

/// Whether this input is one that is recorded, which takes every sound in its cable as one.
fn takes_all(def: &NodeDef, key: &str) -> bool {
    let inputs = || def.inputs.iter();
    def.speaks.is_some()
        && inputs().any(|i| i.key == key && i.ty.is_sound() && matches!(i.control, Control::None))
}

/// Whether that takes a step of its own, since the node itself is run once a voice.
fn adds_up(def: &NodeDef, key: &str) -> bool {
    takes_all(def, key) && matches!(def.sound, Some(Role::Makes(_)))
}

/// What ends in a node that is heard by itself: what it gives.
pub const ALONE: End = End {
    left: OUTPUT.key,
    right: None,
    level: None,
    speaks: true,
};

/// What a patch's sound is made of, less what moves in it: two that are the same are the same
/// steps, so a turned knob is no other program.
#[derive(Debug, Default, PartialEq)]
pub struct Shape(Vec<Part>, Vec<Ending>);

#[derive(Debug, PartialEq)]
struct Part {
    id: NodeId,
    slug: &'static str,
    options: BTreeMap<&'static str, String>,
    values: BTreeMap<&'static str, Value>,
    /// Every cable into it and what that carries.
    cables: Vec<(&'static str, PortRef, Option<PortType>)>,
    /// The file each asset it names is, while it is there.
    files: Vec<Option<PathBuf>>,
}

impl Shape {
    /// Whether a node is in it.
    pub fn has(&self, id: NodeId) -> bool {
        self.0.iter().any(|part| part.id == id)
    }

    /// The shape of what comes to `ends`.
    pub fn of(graph: &Graph, ends: &[Ending], files: &dyn Assets) -> Self {
        let mut seen = HashSet::new();
        let mut parts = Vec::new();
        let mut stack: Vec<NodeId> = ends.iter().map(|ending| ending.node).collect();
        while let Some(id) = stack.pop() {
            let Some(node) = graph.get(id).filter(|_| seen.insert(id)) else {
                continue;
            };
            let cables = node.inputs.iter().flat_map(|input| {
                let to = PortRef::new(id, input.key);
                graph
                    .sources_of(to)
                    .map(|from| (input.key, from, graph.carries(from)))
            });
            let cables: Vec<_> = cables.collect();
            let sounds = cables
                .iter()
                .filter(|(_, _, ty)| ty.is_some_and(PortType::is_sound));
            stack.extend(sounds.map(|(_, from, _)| from.node));
            let named = node.def.options.iter().filter(|o| o.is_asset());
            parts.push(Part {
                id,
                slug: node.def.slug,
                options: node.options.clone(),
                values: node.values.clone(),
                files: named
                    .map(|o| node.option(o.key))
                    .map(|name| (!files.is_coming(name)).then(|| files.resolve(name)))
                    .collect(),
                cables,
            });
        }
        Self(parts, ends.to_vec())
    }
}

/// Every node that what is on `input` this frame is worked out from: the nodes behind its cable,
/// over cables that carry on within the frame.
pub fn behind(graph: &Graph, input: PortRef) -> HashSet<NodeId> {
    // What a node says to itself is its own, and may jump.
    if tells(graph, input) {
        return HashSet::from([input.node]);
    }
    let mut found = HashSet::new();
    let mut stack: Vec<NodeId> = graph.sources_of(input).map(|from| from.node).collect();
    while let Some(id) = stack.pop() {
        if found.insert(id) && !graph.get(id).is_some_and(|n| n.def.latches()) {
            stack.extend(graph.cables_into(id).iter().map(|c| c.from.node));
        }
    }
    found
}

/// A number a patch reads from outside: what is cabled into an input or its knob is at, or what a
/// node's tick says to its own sound ([`crate::nodes::NodeDef::tells`]).
pub fn read<S: std::hash::BuildHasher>(
    graph: &Graph,
    uniforms: &HashMap<PortRef, f64, S>,
    to: PortRef,
) -> f64 {
    if tells(graph, to) {
        return uniforms.get(&to).copied().unwrap_or(0.0);
    }
    number(graph, uniforms, to)
}

fn tells(graph: &Graph, to: PortRef) -> bool {
    let node = graph.get(to.node);
    node.is_some_and(|node| node.def.tells == Some(to.key))
}

/// The sound that comes to `ends`.
pub fn patch(graph: &Graph, ends: &[Ending], files: &dyn Assets) -> Patch {
    let mut patch = Patch::default();
    let mut to_make = Vec::new();
    for Ending { node: id, end, on } in ends {
        let Some(node) = graph.get(*id) else { continue };
        let alone = node.def.sounds();
        let mut feed = |key: Option<&'static str>| {
            if alone && let Some(key) = key {
                let own = PortRef::new(*id, key);
                to_make.push(own);
                return Feed::Sound(own);
            }
            let input = key.and_then(|key| node.input(key));
            input.map_or(Feed::Nothing, |input| {
                patch.feed(graph, PortRef::new(*id, input.key), input, &mut to_make)
            })
        };
        let out = Out {
            node: *id,
            on: Vec::new(),
            left: feed(Some(end.left)),
            right: feed(end.right.filter(|key| {
                // An input with nothing cabled into it and no knob is the left again.
                alone || graph.source_of(PortRef::new(*id, key)).is_some()
            })),
            level: feed(end.level),
            speaks: end.speaks,
        };
        let on = on.iter().map(|timeline| {
            let clips = Outside::Clips {
                timeline: *timeline,
                of: *id,
            };
            (*timeline, patch.plan.given(clips))
        });
        let on = on.collect();
        patch.plan.out(Out { on, ..out });
    }
    let mut made = HashSet::new();
    while let Some(port) = to_make.pop() {
        if made.insert(port) {
            patch.make(graph, port, files, &mut to_make);
        }
    }
    patch.givens = patch.plan.givens().to_vec();
    patch
}

impl Patch {
    /// What feeds one input, and in `to_make` the output that does where it is a sound.
    fn feed(
        &mut self,
        graph: &Graph,
        to: PortRef,
        input: &PortDef,
        to_make: &mut Vec<PortRef>,
    ) -> Feed {
        if input.ty.is_event() {
            self.presses.push(to);
            return self.plan.press(to);
        }
        let source = graph.source_of(to);
        let ty = source.and_then(|from| graph.carries(from));
        match ty {
            Some(ty) if ty.is_sound() => {
                let from = source.expect("it has a type");
                let node = graph.get(from.node);
                if node.is_some_and(|n| matches!(n.def.sound, Some(Role::Brings))) {
                    return self.plan.given(Outside::Port(from));
                }
                to_make.push(from);
                Feed::Sound(from)
            }
            Some(ty) if ty.is_list() => {
                self.lists.push(to);
                // Where one number is asked for, each voice has an item of it.
                if input.ty.is_list() {
                    self.plan.list(to, Vec::new())
                } else {
                    self.plan.items(to)
                }
            }
            Some(PortType::UniformNumber) => self.number(to),
            // A knob, which is what a row with nothing in it and no knob is not.
            None if graph
                .get(to.node)
                .is_some_and(|n| n.controls.contains_key(to.key)) =>
            {
                self.number(to)
            }
            _ => Feed::Nothing,
        }
    }

    fn number(&mut self, to: PortRef) -> Feed {
        self.numbers.push(to);
        self.plan.number(to, 0.0)
    }

    /// The step that makes the sound `port` gives.
    fn make(
        &mut self,
        graph: &Graph,
        port: PortRef,
        files: &dyn Assets,
        to_make: &mut Vec<PortRef>,
    ) {
        let Some(node) = graph.shared(port.node) else {
            return;
        };
        if let Some(input) = node.input(port.key).filter(|_| adds_up(node.def, port.key)) {
            let feed = self.feed(graph, port, input, to_make);
            let all = unit(All(In::at(0)));
            return self.plan.step(port, all, vec![feed], false, Several::Adds);
        }
        let Some(out) = node.def.output(port.key) else {
            return;
        };
        let setup = Setup::new(port, node, files);
        let runs = match (node.def.sound.and_then(|role| role.makes()), out.eval) {
            (Some(make), _) => make(&setup),
            (None, None) if port.key == RIGHT_OUT || port.key == LEFT_OUT => {
                unit(Side::of(graph, port, &setup))
            }
            (_, Some(eval)) => unit(Dual {
                id: port.node,
                node: Arc::clone(node),
                eval,
            }),
            _ => return,
        };
        let ins = node.inputs.iter().map(|input| {
            let to = PortRef::new(port.node, input.key);
            if adds_up(node.def, input.key) {
                let is_cabled = graph.source_of(to).is_some();
                to_make.extend(is_cabled.then_some(to));
                return if is_cabled {
                    Feed::Sound(to)
                } else {
                    Feed::Nothing
                };
            }
            self.feed(graph, to, input, to_make)
        });
        let mut ins: Vec<Feed> = ins.collect();
        // The numbers a node keeps with no port come after its inputs, for a node made to sound.
        if node.def.sound.is_some() {
            let hidden = node.def.hidden.iter();
            ins.extend(hidden.map(|input| self.number(PortRef::new(port.node, input.key))));
        }
        // And the notes of one that plays its own after those.
        let plays_itself = node.plays_itself();
        let own = ins.len();
        if plays_itself {
            for key in NOTES {
                let ty = if key == GATE {
                    PortType::Action
                } else {
                    PortType::UniformNumber
                };
                let input = PortDef::new(key, ty);
                ins.push(self.feed(graph, PortRef::new(port.node, key), &input, to_make));
            }
        }
        // And what its tick says to it.
        if let Some(key) = node.def.tells {
            ins.push(self.number(PortRef::new(port.node, key)));
        }
        // The first output of one that records is what does, so it is made, and ahead of the others.
        let first = PortRef::new(port.node, node.def.outputs[0].key);
        if node.def.speaks.is_some() && port != first {
            to_make.push(first);
            ins.push(Feed::Sound(first));
        }
        let gate = node.inputs.iter().position(|input| input.key == GATE);
        let several = match gate {
            _ if matches!(node.def.sound, Some(Role::Adds(_))) => Several::Adds,
            _ if matches!(node.def.sound, Some(Role::Plays(_))) => Several::Plays,
            _ if plays_itself => {
                let gate = NOTES.iter().position(|key| *key == GATE);
                Several::Last(own + gate.unwrap_or(0))
            }
            Some(gate) if node.option(MONO.key) == crate::nodes::ON => Several::Last(gate),
            _ => Several::Each,
        };
        self.plan.step(port, runs, ins, out.delayed, several);
    }
}

/// Every sound that comes in one cable, as one.
struct All(In);

impl Unit for All {
    type State = ();

    fn start(&self) {}

    fn step(&self, (): &mut (), io: &Io<'_>) -> f64 {
        io.get(self.0)
    }
}

/// One side of what a Sound Out plays.
struct Side {
    side: In,
    level: In,
}

impl Side {
    fn of(graph: &Graph, port: PortRef, setup: &Setup<'_>) -> Self {
        // As it is on the speakers: with nothing in Right both sides are the left.
        let right = PortRef::new(port.node, RIGHT);
        let right = port.key == RIGHT_OUT && graph.source_of(right).is_some();
        Self {
            side: setup.input(if right { RIGHT } else { "left" }),
            level: setup.input("level"),
        }
    }
}

impl Unit for Side {
    type State = ();

    fn start(&self) {}

    fn step(&self, (): &mut (), io: &Io<'_>) -> f64 {
        io.get(self.side) * io.get(self.level)
    }
}

/// A node that works a number out from numbers, at every sample.
struct Dual {
    id: NodeId,
    node: Arc<Node>,
    eval: EvalFn,
}

#[derive(Clone)]
struct Before {
    first: bool,
    scratch: Scratch,
}

impl Unit for Dual {
    type State = Before;

    fn start(&self) -> Before {
        Before {
            first: true,
            scratch: Scratch::default(),
        }
    }

    fn step(&self, before: &mut Before, io: &Io<'_>) -> f64 {
        let first = std::mem::replace(&mut before.first, false);
        let at = At {
            node: &self.node,
            io,
            first,
            scratch: RefCell::new(&mut before.scratch),
        };
        (self.eval)(self.id, &at)
    }
}

/// One sample, as the node's function reads it.
struct At<'a> {
    node: &'a Node,
    io: &'a Io<'a>,
    first: bool,
    scratch: RefCell<&'a mut Scratch>,
}

impl Reads for At<'_> {
    fn input(&self, _: NodeId, key: &'static str) -> f64 {
        // By where the name is before by what it says: it is nearly always the same one.
        let ports = &self.node.inputs;
        let there = ports.iter().position(|p| std::ptr::eq(p.key, key));
        let there = there.or_else(|| ports.iter().position(|p| p.key == key));
        there.map_or(0.0, |i| self.io.get(In::at(i)))
    }

    fn option(&self, _: NodeId, key: &str) -> &str {
        self.node.options.get(key).map_or("", String::as_str)
    }

    fn formula(&self, node: NodeId, out: usize, keys: &[&'static str]) -> f64 {
        let Some(formula) = self.node.formula() else {
            return 0.0;
        };
        let input = |k: usize| keys.get(k).map_or(0.0, |key| self.input(node, key));
        let mut scratch = self.scratch.borrow_mut();
        let program = formula.program();
        program.eval_sample(out, &input, self.first, &mut scratch)
    }
}

#[cfg(test)]
mod tests {
    use crate::nodes::action::Edge;
    use crate::nodes::sound::bench::{Bench, peak, power_at};

    /// A chord of an A and an E, each item struck and let go of at samples of its own.
    fn chord() -> Bench {
        let mut b = Bench::new("multiply");
        let (tone, envelope) = (b.add("tone"), b.add("envelope"));
        b.list_of(tone, "pitch", &[440.0, 660.0]);
        b.cable(tone, "sound", b.under, "a");
        b.cable(envelope, "sound", b.under, "b");
        for (item, down, up) in [(0, 1000, 20_000), (1, 9001, 40_000)] {
            b.press_item((envelope, "gate"), (item, 2), down, Edge::Down);
            b.press_item((envelope, "gate"), (item, 2), up, Edge::Up);
        }
        b
    }

    /// An item's event is its own voice's, on its own sample.
    #[test]
    fn an_event_is_of_its_item() {
        let b = chord();
        assert_eq!(b.voices(b.under), 2);
        let sound = b.play(1.2);
        assert_eq!(peak(&sound[..1000]), 0.0);
        assert!(power_at(&sound[2000..9000], 440.0) > 5e-4);
        assert!(power_at(&sound[2000..9000], 660.0) < 1e-6);
        assert!(power_at(&sound[10_000..18_000], 660.0) > 5e-4);
        assert!(power_at(&sound[36_000..40_000], 440.0) < 1e-6);
        assert!(power_at(&sound[36_000..40_000], 660.0) > 5e-4);
    }

    /// The same to the bit however it is cut.
    #[test]
    fn several_voices_are_the_same_however_they_are_cut() {
        let b = chord();
        let whole = b.play(0.3);
        for cut in [1, 63, 64, 800] {
            assert!(b.play_by(0.3, cut).0 == whole, "{cut}");
        }
    }

    /// What goes round is as wide as the widest that is cabled in, and what adds voices up is one.
    #[test]
    fn a_loop_is_as_wide_as_its_widest() {
        let mut b = Bench::new("add");
        let (tone, half) = (b.add("tone"), b.add("multiply"));
        let (last, echo) = (b.add("lastframe"), b.add("echo"));
        b.list_of(tone, "pitch", &[200.0, 300.0, 400.0]);
        b.set_of(half, "b", 0.5);
        b.cable(tone, "sound", b.under, "a");
        b.cable(b.under, "output", last, "input");
        b.cable(last, "output", half, "a");
        b.cable(half, "output", b.under, "b");
        for node in [tone, b.under, last, half] {
            assert_eq!(b.voices(node), 3);
        }
        let sound = b.play(0.5);
        for hz in [200.0, 300.0, 400.0] {
            assert!(power_at(&sound, hz) > 0.002);
        }
        b.cable(half, "output", echo, "input");
        b.cable(echo, "sound", b.under, "b");
        assert_eq!((b.voices(b.under), b.voices(echo)), (3, 1));
    }
}
