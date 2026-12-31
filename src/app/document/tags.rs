// SPDX-License-Identifier: AGPL-3.0-or-later

//! What keeps the tags of a timeline true ([`crate::nodes::tag`]): made with their first cable,
//! joined by the clips an edit makes from theirs, and gone with their last cable or their row. All
//! of it is in the step that did it, so one undo takes it back.

use super::Document;
use super::apply::{Applied, Env, add_node};
use crate::command::{CommandError, RowSource};
use crate::graph::{Graph, NodeId, PortRef, PortType, Value};
use crate::nodes::{rowinput, tag};
use crate::timeline::tag::Of;
use crate::timeline::{RowId, RowKind, Timeline};
use crate::ui::layout::{HORIZONTAL_MARGIN, VERTICAL_MARGIN};
use emath::Pos2;
use std::collections::BTreeSet;
use std::sync::Arc;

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

    /// Have what goes into a row of a timeline come from there and from nowhere else.
    pub(super) fn row_input(
        &mut self,
        timeline: NodeId,
        row: RowId,
        from: &RowSource,
        env: &Env<'_>,
    ) -> Result<(), CommandError> {
        let node = self.graph.get(timeline);
        let held = node.and_then(|n| Some((n.timeline()?, *n.workspaces.first()?)));
        let (held, on) = held.ok_or(CommandError::NoSuchNode(timeline))?;
        let is_heard = held.row(row).is_some_and(|row| row.kind == RowKind::Sound);
        if !is_heard {
            return Err(CommandError::Failed("only a sound row records".into()));
        }
        let was = self.graph.input_of(timeline, row);
        if *from == RowSource::Nothing {
            if let Some(was) = was {
                self.graph_mut().remove_node(was);
            }
            return Ok(());
        }
        let graph = self.graph_mut();
        let to = if let Some(id) = was {
            for key in [rowinput::LEFT, rowinput::RIGHT] {
                graph.disconnect(PortRef::new(id, key));
            }
            id
        } else {
            let slug = rowinput::DEF.slug;
            let id = add_node(graph, slug, Pos2::ZERO, on, env);
            let id = id.ok_or(CommandError::NoSuchNodeKind(slug))?;
            let node = graph.get_mut(id).expect("just added");
            node.values.insert(rowinput::ROW, Value::Tag(Of::Row(row)));
            id
        };
        let left = PortRef::new(to, rowinput::LEFT);
        let port = match from {
            RowSource::Nothing => return Ok(()),
            RowSource::Row(timeline, row) => {
                self.graph = Arc::new(self.tagged(*timeline, &Of::Row(*row), left, env)?);
                return Ok(());
            }
            RowSource::Port(port) => *port,
            RowSource::New { slug, name, layout } => {
                let node = self.on_new((*slug, name.clone(), *layout), env)?;
                PortRef::new(node, crate::nodes::sound::OUTPUT.key)
            }
        };
        let inputs = [left, PortRef::new(to, rowinput::RIGHT)];
        for (from, to) in rowinput::sides(&self.graph, port).into_iter().zip(inputs) {
            if let Some(from) = from {
                let graph = self.graph_mut();
                graph.connect(from, to).map_err(CommandError::Refused)?;
            }
        }
        Ok(())
    }

    /// A node of this kind on a new sound workspace of this name.
    pub(super) fn on_new(
        &mut self,
        (slug, name, layout): (&'static str, String, crate::graph::LayoutMode),
        env: &Env<'_>,
    ) -> Result<NodeId, CommandError> {
        let graph = self.graph_mut();
        let on = graph.add_workspace(name, crate::graph::WorkspaceKind::Sound);
        graph.set_layout(on, layout);
        let corner = Pos2::new(HORIZONTAL_MARGIN, VERTICAL_MARGIN);
        add_node(graph, slug, corner, on, env).ok_or(CommandError::NoSuchNodeKind(slug))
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

    /// Take away every tag that has no cable or whose row is gone, and every row's input. One of a clip that was cut stays,
    /// since a paste brings the clip back.
    pub(super) fn settle_tags(&mut self, out: &mut Applied) {
        let mut gone = Vec::new();
        for (id, node) in self.graph.iter() {
            if node
                .def
                .values
                .iter()
                .all(|v| v.kind != crate::nodes::ValueKind::Tag)
            {
                continue;
            }
            let on = self.graph.timeline_of(id).map(|(_, timeline)| timeline);
            let is_there = match (node.records(), node.tag(), on) {
                (Some(row), _, Some(on)) => on.row(row).is_some(),
                (_, Some(of), Some(on)) => !of.is_gone(on),
                _ => false,
            };
            let ports = node.def.outputs.iter();
            let mut out = ports.flat_map(|o| self.graph.targets_of(PortRef::new(id, o.key)));
            let has_cable = out.next().is_some() || !self.graph.cables_into(id).is_empty();
            if !is_there || !has_cable {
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
