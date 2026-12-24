// SPDX-License-Identifier: AGPL-3.0-or-later

//! What keeps the tags of a timeline true ([`crate::nodes::tag`]): made with their first cable,
//! joined by the clips an edit makes from theirs, and gone with their last cable, their row or the
//! last of their clips. All of it is in the step that did it, so one undo takes it back.

use super::Document;
use super::apply::{Applied, Env, add_node};
use crate::command::CommandError;
use crate::graph::{Graph, NodeId, PortRef, Value};
use crate::nodes::tag;
use crate::timeline::tag::Of;
use crate::timeline::{Clip, Timeline};
use emath::Pos2;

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
        let kind = of.kind(held);
        let kind =
            kind.ok_or_else(|| CommandError::Failed("that is not on the timeline".into()))?;
        let (def, port) = tag::of(kind);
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

    /// Put the clips that `now` has and the timeline has not in the tags they belong in: one that
    /// was made from another in each that one is in, and one that an Output has been put on, or
    /// that came with it, in each this Output reads that has a clip it was on.
    pub(super) fn join_tags(&mut self, timeline: NodeId, now: &Timeline) {
        let Some(was) = self.graph.get(timeline).and_then(|n| n.timeline()) else {
            return;
        };
        let mut joined = Vec::new();
        for (id, of) in self.graph.tags_of(timeline) {
            let Of::Clips(clips) = of else {
                continue;
            };
            let made = |clip: &&Clip| clip.made_from.is_some_and(|from| clips.contains(&from));
            let put_on = |clip: &&Clip| {
                clip.through.is_some_and(|output| {
                    let on = |clip: &Clip| clip.through == Some(output);
                    !was.clip(clip.id).is_some_and(on)
                        && clips.iter().any(|id| was.clip(*id).is_some_and(on))
                        && self.graph.tags_into(output).contains(&id)
                })
            };
            let others = now.clips().filter(|clip| !clips.contains(&clip.id));
            let new: Vec<_> = others
                .filter(|clip| made(clip) || put_on(clip))
                .map(|clip| clip.id)
                .collect();
            if !new.is_empty() {
                let all = clips.iter().copied().chain(new).collect();
                joined.push((id, Of::Clips(all)));
            }
        }
        self.retag(joined);
    }

    /// Take away every tag that has no cable or nothing to be of, and have the others be of what
    /// is there.
    pub(super) fn settle_tags(&mut self, out: &mut Applied) {
        let (mut gone, mut fewer) = (Vec::new(), Vec::new());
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
            let left = (node.tag().zip(self.graph.timeline_of(id)))
                .and_then(|(of, (_, timeline))| Some((of, of.left(timeline)?)));
            match left.filter(|_| cables.next().is_some()) {
                None => gone.push(id),
                Some((of, left)) if left != *of => fewer.push((id, left)),
                Some(_) => {}
            }
        }
        self.retag(fewer);
        for id in gone {
            self.mark(out, id);
            self.graph_mut().remove_node(id);
            out.removed.push(id);
        }
    }

    fn retag(&mut self, tags: Vec<(NodeId, Of)>) {
        for (id, of) in tags {
            if let Some(node) = self.graph_mut().get_mut(id) {
                node.values.insert(tag::OF, Value::Tag(of));
            }
        }
    }
}
