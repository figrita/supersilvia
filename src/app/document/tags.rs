// SPDX-License-Identifier: AGPL-3.0-or-later

//! What keeps the tags of a timeline true ([`crate::nodes::tag`]): made with their first cable,
//! joined by the clips an edit makes from theirs, and gone with their last cable or their row. All
//! of it is in the step that did it, so one undo takes it back.

use super::Document;
use super::apply::{Applied, Env, add_node};
use crate::command::CommandError;
use crate::graph::{Graph, NodeId, PortRef, PortType, Value};
use crate::nodes::tag;
use crate::timeline::Timeline;
use crate::timeline::tag::Of;
use emath::Pos2;
use std::collections::BTreeSet;

impl Document {
    /// The graph with a cable to `to` from the tag that is of this, made where there is none.
    pub(super) fn tagged(
        &self,
        timeline: NodeId,
        of: &Of,
        to: PortRef,
        env: &Env<'_>,
    ) -> Result<Graph, CommandError> {
        let node = self.graph.get(timeline);
        let held = node.and_then(|n| Some((n.timeline()?, n.workspaces.first()?)));
        let (held, on) = held.ok_or(CommandError::NoSuchNode(timeline))?;
        let gives = of.gives(held);
        let gives =
            gives.ok_or_else(|| CommandError::Failed("that is not on the timeline".into()))?;
        let input = self.graph.get(to.node).and_then(|n| n.input(to.key));
        let ty = input.map_or(PortType::UniformNumber, |input| input.ty);
        let (def, port) = tag::of(gives, ty);
        let there = self
            .graph
            .tags_of(timeline)
            .find(|(_, held)| held.answers(of));
        let mut graph = Graph::clone(&self.graph);
        let id = if let Some((id, _)) = there {
            id
        } else {
            let id = add_node(&mut graph, def.slug, Pos2::ZERO, *on, env);
            let id = id.ok_or(CommandError::NoSuchNodeKind(def.slug))?;
            let node = graph.get_mut(id).expect("just added");
            node.values.insert(tag::OF, Value::Tag(of.clone()));
            id
        };
        let from = PortRef::new(id, port);
        let new = graph.connect(from, to).map_err(CommandError::Refused)?;
        if new {
            Ok(graph)
        } else {
            Err(CommandError::AlreadyConnected { from, to })
        }
    }

    /// Put every clip that an edit has made from another, which `now` has, in the tags that one is
    /// in.
    pub(super) fn join_tags(&mut self, timeline: NodeId, now: &Timeline) {
        let made = now
            .clips()
            .filter_map(|clip| Some((clip.id, clip.made_from?)));
        let made: Vec<_> = made.collect();
        let mut joined = Vec::new();
        for (id, of) in self.graph.tags_of(timeline) {
            let Of::Clips(clips) = of else {
                continue;
            };
            let new = made.iter().filter(|(_, from)| clips.contains(from));
            let all: BTreeSet<_> = new
                .map(|(id, _)| *id)
                .chain(clips.iter().copied())
                .collect();
            if all.len() > clips.len() {
                joined.push((id, Of::Clips(all)));
            }
        }
        for (id, of) in joined {
            if let Some(node) = self.graph_mut().get_mut(id) {
                node.values.insert(tag::OF, Value::Tag(of));
            }
        }
    }

    /// Take away every tag that has no cable or whose row is gone. One of a clip that was cut stays,
    /// since a paste brings the clip back.
    pub(super) fn settle_tags(&mut self, out: &mut Applied) {
        let mut gone = Vec::new();
        for (id, node) in self.graph.iter() {
            if node
                .def
                .value(tag::OF)
                .is_none_or(|v| v.kind != crate::nodes::ValueKind::Tag)
            {
                continue;
            }
            let ports = node.def.outputs.iter();
            let mut cables = ports.flat_map(|o| self.graph.targets_of(PortRef::new(id, o.key)));
            let of = node.tag().zip(self.graph.timeline_of(id));
            let is_there = of.is_some_and(|(of, (_, timeline))| !of.is_gone(timeline));
            if !is_there || cables.next().is_none() {
                gone.push(id);
            }
        }
        for id in gone {
            self.mark(out, id);
            self.graph_mut().remove_node(id);
            out.removed.push(id);
        }
    }
}
