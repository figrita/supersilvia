// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where a node can go on a cable: the kinds a loose cable could land on, and the ports a
//! node dropped on a cable would carry it through.
//!
//! Three gestures ask. A cable let go over empty canvas with `Ctrl` held opens the node browser
//! filtered to [`takers`], and the kind chosen lands wired (`Command::AddConnected`). A node dragged
//! across a cable lights it where [`splice_ports`] answers, and the drop puts the node into
//! it (`Command::Splice`). *Insert a node…* on a cable's menu opens the browser filtered to
//! [`carriers`], and the kind chosen lands in the cable (`Command::AddSpliced`). See docs/ui.md,
//! "Cables". A timeline asks for its [`effects`], which are the same for a patch it has yet to make.
//!
//! All are answered by the graph's own rule rather than a second one: the question is put
//! to `Graph::can_connect` on a copy that holds the node, so a dual node's effective types,
//! a pin and a loop are judged exactly as the cable itself would be. The copy shares every
//! node it does not write, so asking costs a node per kind and nothing per node already
//! there.

use crate::graph::{Graph, NodeId, PortRef, WorkspaceId};
use crate::nodes::sim::InletReads;
use crate::nodes::{Category, Control, NodeDef, REGISTRY, is_time_row, library};
use emath::Pos2;

/// One kind a loose cable could land on, and the port on it the cable would take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Taker {
    pub slug: &'static str,
    /// The new node's input where `end` is an output, and its output where `end` is an input.
    pub key: &'static str,
}

/// Every kind this machine offers that a cable from `end` could land on, in registry order,
/// each with the first of its ports that takes it.
///
/// A fresh node of each kind is put on a copy of `graph` and asked [`Graph::can_connect`]:
/// a fresh node has no cables, so what can refuse it is the cable's own type against the
/// port's, and an action against data. **The time rows come last**, because a number let go
/// in the open means a parameter more often than a clock, and a node that moves with time
/// may list them first.
pub fn takers(graph: &Graph, end: PortRef, workspace: WorkspaceId) -> Vec<Taker> {
    let Some(node) = graph.get(end.node) else {
        return Vec::new();
    };
    let from_output = node.output(end.key).is_some();
    of_every_kind(graph, workspace, |scratch, id, def| {
        let fresh = scratch.get(id)?;
        let ports = if from_output {
            &fresh.inputs
        } else {
            &fresh.outputs
        };
        let folded = |key: &str| def.timing.is_some() && is_time_row(key);
        let takes = |key: &'static str| {
            let made = PortRef::new(id, key);
            let checked = if from_output {
                scratch.can_connect(end, made)
            } else {
                scratch.can_connect(made, end)
            };
            checked.is_ok()
        };
        let key = ports
            .iter()
            .map(|p| p.key)
            .filter(|k| !folded(k))
            .chain(ports.iter().map(|p| p.key).filter(|k| folded(k)))
            .find(|k| takes(k))?;
        Some(Taker {
            slug: def.slug,
            key,
        })
    })
}

/// One kind that could go into a cable, and the ports on it that would carry the cable on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Carrier {
    pub slug: &'static str,
    pub input: &'static str,
    pub output: &'static str,
}

/// Every kind this machine offers that could go into the cable `from` → `to`, in registry
/// order: a fresh node of each is asked [`splice_ports`], so the kinds offered are the ones a
/// node dropped on the cable would light it for.
pub fn carriers(graph: &Graph, from: PortRef, to: PortRef, workspace: WorkspaceId) -> Vec<Carrier> {
    of_every_kind(graph, workspace, |scratch, id, def| {
        let (input, output) = splice_ports(scratch, id, from, to)?;
        Some(Carrier {
            slug: def.slug,
            input,
            output,
        })
    })
}

/// Every kind that can be an effect on what is beneath a timeline's clip, in registry order: those
/// that could go into the cable of [`library::OVER`], less what only ends a patch.
pub fn effects() -> Vec<&'static str> {
    let mut graph = Graph::new();
    let on = graph.default_workspace();
    let (&[from, to], &[(gives, takes)]) = (library::OVER.nodes, library::OVER.cables) else {
        return Vec::new();
    };
    let mut add = |slug| crate::nodes::add_to_graph_on(&mut graph, slug, Pos2::ZERO, on);
    let Some((from, to)) = add(from).zip(add(to)) else {
        return Vec::new();
    };
    let (from, to) = (PortRef::new(from, gives), PortRef::new(to, takes));
    if graph.connect(from, to).is_err() {
        return Vec::new();
    }
    let all = carriers(&graph, from, to, on).into_iter().map(|c| c.slug);
    let ends = |slug: &str| crate::nodes::find(slug).is_none_or(|def| def.is_output);
    all.filter(|slug| !ends(slug)).collect()
}

/// What `ask` answers for a fresh node of every kind this machine offers, in registry order,
/// each put on a copy of `graph`.
fn of_every_kind<T>(
    graph: &Graph,
    workspace: WorkspaceId,
    ask: impl Fn(&Graph, NodeId, &'static NodeDef) -> Option<T>,
) -> Vec<T> {
    let mut scratch = graph.clone();
    REGISTRY
        .iter()
        .filter(|d| (d.offered)())
        .filter_map(|def| {
            let id = crate::nodes::add_to_graph_on(&mut scratch, def.slug, Pos2::ZERO, workspace)?;
            ask(&scratch, id, def)
        })
        .collect()
}

/// The input and the output that would carry the cable `from` → `to` through `node`, or
/// `None` where nothing would: the node is already cabled, is one of the two ends, or no
/// pairing of its ports passes once the old cable is gone.
///
/// Only a node with no cables of its own is offered, so a splice never quietly rewires
/// something that was already patched. Each pairing is tried on a copy with the old cable
/// taken out and both new ones landed, in declaration order with the time rows last, for the
/// reason [`takers`] gives — so the answer is the graph's, a dual node's flip included.
///
/// **A picture is not carried through a tint** ([`is_tint`]): it would go into a Slime Mold's
/// Trail Color and come out as the mold, which is losing the picture and not working on it.
pub fn splice_ports(
    graph: &Graph,
    node: NodeId,
    from: PortRef,
    to: PortRef,
) -> Option<(&'static str, &'static str)> {
    if node == from.node || node == to.node {
        return None;
    }
    let n = graph.get(node)?;
    if graph
        .connections()
        .iter()
        .any(|c| c.from.node == node || c.to.node == node)
    {
        return None;
    }
    let folded = |key: &str| n.def.timing.is_some() && is_time_row(key);
    let carries = |key: &&'static str| !is_tint(n.def, key);
    let ordered = |ports: &[crate::graph::PortDef]| -> Vec<&'static str> {
        ports
            .iter()
            .map(|p| p.key)
            .filter(|k| !folded(k))
            .chain(ports.iter().map(|p| p.key).filter(|k| folded(k)))
            .collect()
    };
    let (inputs, outputs) = (ordered(&n.inputs), ordered(&n.outputs));
    let mut cut = graph.clone();
    if !cut.disconnect_edge(from, to) {
        return None;
    }
    for input in inputs.iter().filter(|k| carries(k)) {
        // The first half alone, before a copy is spent on the second.
        if cut.can_connect(from, PortRef::new(node, input)).is_err() {
            continue;
        }
        for output in &outputs {
            let mut trial = cut.clone();
            let landed = trial
                .connect(from, PortRef::new(node, input))
                .and_then(|_| trial.connect(PortRef::new(node, output), to));
            if landed.is_ok() {
                return Some((input, output));
            }
        }
    }
    None
}

/// Whether an input is a swatch a node paints with, rather than a picture it works on.
///
/// A swatch with no cable is a color of its own, so a node has its picture without one. The
/// Color category's swatches are the exception: a Layer Blend's layers, a Mux's inputs and a
/// Palette's color are what the node is for. So is one a simulation's inlet reads, a Fluid's
/// Dye and Motion's picture.
fn is_tint(def: &NodeDef, key: &str) -> bool {
    let read_whole = def
        .inlets
        .iter()
        .any(|i| matches!(i.reads, InletReads::Color(read) if read == key));
    def.category != Category::Color
        && !read_whole
        && def
            .input(key)
            .is_some_and(|input| matches!(input.control, Control::Color { .. }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::add_to_graph;

    fn wired() -> (Graph, NodeId, NodeId) {
        let mut g = Graph::new();
        let cb = add_to_graph(&mut g, "checkerboard", Pos2::ZERO).unwrap();
        let out = add_to_graph(&mut g, "output", Pos2::ZERO).unwrap();
        g.connect(PortRef::new(cb, "output"), PortRef::new(out, "input"))
            .unwrap();
        (g, cb, out)
    }

    /// What takes a picture and gives one is an effect, and what only makes, measures, paints with or
    /// ends one is not.
    #[test]
    fn what_carries_a_picture_can_be_an_effect() {
        let kinds = effects();
        for slug in ["blur", "vignette", "invert", "chromakey", "tile", "palette"] {
            assert!(kinds.contains(&slug), "{slug}");
        }
        for slug in ["output", "clip", "lens", "circle", "mastergear", "timeline"] {
            assert!(!kinds.contains(&slug), "{slug}");
        }
    }

    /// A picture let go in the open is offered what takes a picture and nothing that does
    /// not: an Output, by its input, and no Master Gear.
    #[test]
    fn a_picture_is_offered_what_takes_a_picture() {
        let (g, cb, _) = wired();
        let found = takers(&g, PortRef::new(cb, "output"), g.default_workspace());
        assert!(
            found.contains(&Taker {
                slug: "output",
                key: "input"
            }),
            "{found:?}"
        );
        assert!(!found.iter().any(|t| t.slug == "mastergear"), "{found:?}");
        assert!(!found.is_empty() && found.len() < REGISTRY.len());
    }

    /// From an input the question turns round: a kind is offered by an output that feeds it.
    #[test]
    fn an_input_is_offered_what_can_feed_it() {
        let (g, _, out) = wired();
        let found = takers(&g, PortRef::new(out, "input"), g.default_workspace());
        let checker = found.iter().find(|t| t.slug == "checkerboard");
        assert_eq!(checker.map(|t| t.key), Some("output"), "{found:?}");
        assert!(!found.iter().any(|t| t.slug == "mastergear"), "{found:?}");
    }

    /// A cable is offered the kinds that carry it on, by the ports a node dropped on it would
    /// use, and neither a kind that only paints with a picture nor one with no picture at all.
    #[test]
    fn a_cable_is_offered_what_carries_it() {
        let (g, cb, out) = wired();
        let (from, to) = (PortRef::new(cb, "output"), PortRef::new(out, "input"));
        let found = carriers(&g, from, to, g.default_workspace());
        assert!(
            found.contains(&Carrier {
                slug: "invert",
                input: "input",
                output: "output"
            }),
            "{found:?}"
        );
        for slug in ["mastergear", "circle"] {
            assert!(!found.iter().any(|c| c.slug == slug), "{slug}: {found:?}");
        }
    }

    /// The asking leaves the graph it was asked of as it was.
    #[test]
    fn asking_adds_nothing() {
        let (g, cb, _) = wired();
        let before = g.len();
        let _ = takers(&g, PortRef::new(cb, "output"), g.default_workspace());
        assert_eq!(g.len(), before);
    }

    /// A node whose only picture inputs are tints is not put into a cable, and one that works
    /// on the picture is, through the input it works on.
    #[test]
    fn a_picture_is_not_spliced_through_a_tint() {
        let (mut g, cb, out) = wired();
        let (from, to) = (PortRef::new(cb, "output"), PortRef::new(out, "input"));
        for slug in ["slimemold", "circle", "perlin", "text", "dither"] {
            let node = add_to_graph(&mut g, slug, Pos2::ZERO).unwrap();
            assert_eq!(splice_ports(&g, node, from, to), None, "{slug}");
        }
        for (slug, input) in [
            ("layerblend", "background"),
            ("palette", "input"),
            ("tile", "input"),
            ("camcordercrt", "input"),
            ("fluid", "dyeIn"),
        ] {
            let node = add_to_graph(&mut g, slug, Pos2::ZERO).unwrap();
            let ports = splice_ports(&g, node, from, to);
            assert_eq!(ports.map(|p| p.0), Some(input), "{slug}");
        }
    }

    /// A free node that carries the picture splices in; one already cabled does not.
    #[test]
    fn only_a_free_node_splices() {
        let (mut g, cb, out) = wired();
        let (from, to) = (PortRef::new(cb, "output"), PortRef::new(out, "input"));
        let free = add_to_graph(&mut g, "invert", Pos2::ZERO).unwrap();
        assert!(splice_ports(&g, free, from, to).is_some());
        let gear = add_to_graph(&mut g, "mastergear", Pos2::ZERO).unwrap();
        assert_eq!(
            splice_ports(&g, gear, from, to),
            None,
            "a gear carries no picture"
        );
        assert_eq!(
            splice_ports(&g, cb, from, to),
            None,
            "an end is not a middle"
        );
        let other = add_to_graph(&mut g, "checkerboard", Pos2::ZERO).unwrap();
        g.connect(PortRef::new(other, "output"), PortRef::new(free, "input"))
            .unwrap();
        assert_eq!(splice_ports(&g, free, from, to), None, "already patched");
    }
}
