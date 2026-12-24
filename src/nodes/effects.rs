// SPDX-License-Identifier: AGPL-3.0-or-later

//! The effects on a timeline's clip: the nodes between the clip and the Output of the patch it is
//! shown through.
//!
//! **An effect is a node and nothing else.** No clip has a list of them, so what a panel shows is
//! read from the patch each time it changes ([`Chain::of`]), and a patch wired by hand is told as
//! it is wired. What can be one is asked of the graph as a cable asks it ([`kinds`]): what would
//! carry the clip's picture on to the Output.

use crate::graph::{Graph, Node, NodeId, PortRef, PortType};
use crate::nodes::attach::{carriers, is_tint};
use crate::nodes::library;
use crate::timeline::{Clip, Given, Timeline};
use emath::Pos2;
use std::collections::{HashMap, HashSet};

/// The kinds a list of effects starts with, before the rest by name: what most clips are given.
pub const FIRST: [&str; 2] = ["lut", "coloradjust"];

/// The kinds that leave some of a picture out. What one leaves out of what is beneath a clip is
/// there as it was: a Mask says where the rest of its patch works.
const CUTS: [&str; 9] = [
    "chromakey",
    "geissflow",
    "mask",
    "regionabsolute",
    "regionsized",
    "repeater",
    "scatter",
    "stamp",
    "tile",
];

/// Every kind that can be an effect on a clip, in registry order: those that could go into the
/// cable from a clip to an Output, less what only ends a patch.
pub fn kinds() -> Vec<&'static str> {
    let mut graph = Graph::new();
    let on = graph.default_workspace();
    let [from, to] = library::PATCHED.nodes else {
        return Vec::new();
    };
    let mut add = |slug| crate::nodes::add_to_graph_on(&mut graph, slug, Pos2::ZERO, on);
    let (Some(clip), Some(output)) = (add(from), add(to)) else {
        return Vec::new();
    };
    let ends = given(&graph, clip, Given::Clip).zip(end(&graph, output));
    let Some((from, to)) = ends.filter(|(from, to)| graph.connect(*from, *to).is_ok()) else {
        return Vec::new();
    };
    let ends = |slug: &str| crate::nodes::find(slug).is_none_or(|d| d.is_output);
    let all = carriers(&graph, from, to, on).into_iter();
    all.map(|c| c.slug).filter(|slug| !ends(slug)).collect()
}

/// Where an Output takes its picture.
pub fn end(graph: &Graph, output: NodeId) -> Option<PortRef> {
    let node = graph.get(output).filter(|n| n.def.is_output)?;
    let takes = node.inputs.iter().find(|p| p.ty == PortType::VaryingColor);
    takes.map(|p| PortRef::new(output, p.key))
}

/// The port of this node that gives what a timeline does, where it is one that does.
pub fn given(graph: &Graph, node: NodeId, what: Given) -> Option<PortRef> {
    let outputs = graph.get(node)?.def.outputs.iter();
    let gives = outputs.clone().find(|o| o.given == Some(what));
    gives.map(|o| PortRef::new(node, o.key))
}

/// The cable a node's picture comes in by: into an input it works on, or else into one it only
/// paints with.
pub fn picture_of(graph: &Graph, node: NodeId) -> Option<PortRef> {
    let held = graph.get(node)?;
    let cabled = held.inputs.iter().filter(|p| {
        p.ty == PortType::VaryingColor && graph.source_of(PortRef::new(node, p.key)).is_some()
    });
    let port = cabled.min_by_key(|p| is_tint(held.def, p.key))?;
    graph.source_of(PortRef::new(node, port.key))
}

/// What the effects of this Output's patch are called, in picture order, where a timeline gives it
/// its picture and they are one line of them. None for any other patch.
pub fn labels(graph: &Graph, output: NodeId) -> Vec<&'static str> {
    let chain = Chain::of(graph, output);
    let nodes = chain.effects.iter().filter_map(|id| graph.get(*id));
    nodes.map(|n| n.def.label).filter(|_| chain.plain).collect()
}

/// Whether a timeline gives this node its picture, as it does the first of a clip's patch.
pub fn is_given(node: &Node) -> bool {
    node.def.outputs.iter().any(|o| o.given.is_some())
}

/// What stands between an Output and the pictures it is made of.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Chain {
    /// Every node on the way that takes a picture, upstream first. One whose numbers alone go on
    /// from there is not on the way.
    pub effects: Vec<NodeId>,
    /// They are one line from what the timeline gives to the Output, with nothing else in it, so
    /// their names say all there is to it.
    pub plain: bool,
    /// The Output is made of what is beneath its clip.
    pub beneath: bool,
}

impl Chain {
    pub fn of(graph: &Graph, output: NodeId) -> Self {
        let mut walk = Walk {
            graph,
            seen: HashSet::from([output]),
            chain: Self {
                plain: true,
                ..Self::default()
            },
            given: 0,
        };
        walk.up(output);
        let (mut chain, given) = (walk.chain, walk.given);
        chain.plain &= given == 1;
        chain.beneath = reads(graph, output, Given::Beneath);
        chain
    }

    /// Whether a clip of this patch is what is beneath it, changed, and nothing else: one line of
    /// effects that each keep the whole picture. It is then shown instead of that and not over it.
    pub fn is_instead(&self, graph: &Graph) -> bool {
        let cuts = |id: &NodeId| graph.get(*id).is_none_or(|n| CUTS.contains(&n.def.slug));
        self.beneath && self.plain && !self.effects.iter().any(cuts)
    }
}

/// The chain of every patch a timeline's clips are shown through or are, by its Output.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Chains(HashMap<NodeId, Chain>);

impl Chains {
    pub fn of(graph: &Graph, timeline: &Timeline) -> Self {
        let there = |id: &NodeId| graph.get(*id).is_some_and(|n| n.def.is_output);
        let outputs = timeline.outputs().into_iter().filter(there);
        Self(outputs.map(|id| (id, Chain::of(graph, id))).collect())
    }

    /// The patch of this Output, where a clip here has it and it is there.
    pub fn get(&self, output: NodeId) -> Option<&Chain> {
        self.0.get(&output)
    }

    /// The patch a clip's effects are in, by its Output: the one it is shown through, or its own
    /// where that is made of what is beneath it. None for a clip with no patch yet, and for one
    /// that is a patch of another picture.
    pub fn home(&self, clip: &Clip) -> Option<NodeId> {
        let through = clip.through.filter(|id| self.0.contains_key(id));
        through.or_else(|| {
            let own = clip.source.output()?;
            self.get(own).filter(|chain| chain.beneath).map(|_| own)
        })
    }

    /// Whether an effect can be put on this clip, in the patch it has or in a new one.
    pub fn takes(&self, clip: &Clip) -> bool {
        self.home(clip).is_some() || clip.source.is_patchable()
    }
}

/// Whether an Output is made of this, over any cable: its picture, or a number measured from it.
fn reads(graph: &Graph, output: NodeId, what: Given) -> bool {
    let (mut seen, mut stack) = (HashSet::from([output]), vec![output]);
    while let Some(id) = stack.pop() {
        for cable in graph.cables_into(id) {
            let from = cable.from.node;
            if given(graph, from, what) == Some(cable.from) {
                return true;
            }
            let ends = graph.get(from).is_none_or(|n| n.def.is_output);
            if !ends && seen.insert(from) {
                stack.push(from);
            }
        }
    }
    false
}

/// The walk of a [`Chain`]: against the cables that carry something for every pixel, depth first,
/// each node once.
struct Walk<'a> {
    graph: &'a Graph,
    seen: HashSet<NodeId>,
    chain: Chain,
    /// How many of what the timeline gives it came to.
    given: usize,
}

impl Walk<'_> {
    fn up(&mut self, node: NodeId) {
        let Some(held) = self.graph.get(node) else {
            return;
        };
        let mut pictures = 0;
        for port in held.inputs.iter().filter(|p| p.ty.is_varying()) {
            let Some(from) = self.graph.source_of(PortRef::new(node, port.key)) else {
                continue;
            };
            let Some(source) = self.graph.get(from.node) else {
                continue;
            };
            if source.output(from.key).is_none_or(|p| !p.ty.is_varying()) {
                continue;
            }
            pictures += 1;
            if source
                .def
                .output(from.key)
                .is_some_and(|o| o.given.is_some())
            {
                self.given += 1;
                continue;
            }
            // Another Output's frame is a picture already drawn, and its own frame the last one.
            if source.def.is_output || !self.seen.insert(from.node) {
                self.chain.plain = false;
                continue;
            }
            self.up(from.node);
            let takes = source.inputs.iter().any(|p| {
                let port = PortRef::new(from.node, p.key);
                let cabled = self.graph.source_of(port).is_some();
                p.ty == PortType::VaryingColor && (cabled || !is_tint(source.def, p.key))
            });
            if takes {
                self.chain.effects.push(from.node);
            } else {
                self.chain.plain = false;
            }
        }
        self.chain.plain &= pictures == 1;
    }
}

#[cfg(test)]
mod tests;
