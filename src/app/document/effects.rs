// SPDX-License-Identifier: AGPL-3.0-or-later

//! An effect on a clip of a timeline, put into the clip's patch and taken out of it again.
//!
//! Every node of these patches is clear of the next, since nobody may be looking when they are
//! put there: an effect goes beside what comes into it, and whatever that would cover moves over
//! to the right of it. What it would not cover is where it was, however it got there.

use super::Document;
use super::apply::{Applied, Env, add_node, splice};
use crate::command::{CommandError, Patched, Patching};
use crate::graph::{NodeId, PortRef, WorkspaceId, WorkspaceKind};
use crate::nodes::{attach, effects, library};
use crate::timeline::{Given, Source, layer};
use crate::ui::canvas::{Layouts, NODE_WIDTH, OUTPUT_NODE_WIDTH};
use crate::ui::layout::HORIZONTAL_MARGIN;
use emath::{Pos2, Rect, vec2};
use std::collections::BTreeMap;
use std::sync::Arc;

/// A canvas just wide enough for a patch of a clip and one effect: the clip, room for a node, and
/// the Output.
pub(super) const WIDTH: f32 = 2.0 * NODE_WIDTH + OUTPUT_NODE_WIDTH + 4.0 * HORIZONTAL_MARGIN;

/// The effect to put on.
#[derive(Debug, Clone, Copy)]
pub(super) struct What<'a> {
    pub slug: &'static str,
    /// The file it has from the start.
    pub file: Option<&'a str>,
}

impl Document {
    /// Have a node play a file, or look as it says.
    pub(super) fn give_file(&mut self, id: NodeId, file: &str) {
        if let Some(node) = self.graph_mut().get_mut(id) {
            for option in node.def.options.iter().filter(|o| o.is_asset()) {
                crate::nodes::set_option(node, option.key, file.to_owned());
            }
        }
    }

    /// An effect of this kind in each of the patches there are and of those to be made. All of it
    /// or nothing.
    pub(super) fn add_effect(
        &mut self,
        out: &mut Applied,
        what: (What<'_>, NodeId),
        whose: (&[NodeId], &[Patching]),
        env: &Env<'_>,
    ) -> Result<(), CommandError> {
        let before = Arc::clone(&self.graph);
        let done = self.put_effects(out, what, whose, env);
        if done.is_err() {
            self.graph = before;
        }
        done
    }

    fn put_effects(
        &mut self,
        out: &mut Applied,
        (what, timeline): (What<'_>, NodeId),
        (into, made): (&[NodeId], &[Patching]),
        env: &Env<'_>,
    ) -> Result<(), CommandError> {
        if into.is_empty() && made.is_empty() {
            return Err(CommandError::Failed("no clip here can have one".into()));
        }
        for patch in made {
            let output = self.make_patch(out, timeline, patch, env)?;
            self.put_effect(out, what, output, env)?;
        }
        for output in into {
            self.put_effect(out, what, *output, env)?;
        }
        Ok(())
    }

    /// A workspace with the ends of a patch on it, and the timeline shown through them.
    fn make_patch(
        &mut self,
        out: &mut Applied,
        timeline: NodeId,
        patch: &Patching,
        env: &Env<'_>,
    ) -> Result<NodeId, CommandError> {
        if let Patched::Clips(clips) = &patch.of {
            for clip in clips {
                self.patchable(timeline, *clip)?;
            }
        }
        let starter = match patch.of {
            Patched::Clips(_) => library::PATCHED,
            Patched::Beneath { .. } => library::OVER,
        };
        let graph = self.graph_mut();
        let on = graph.add_workspace(patch.name.clone(), WorkspaceKind::Video);
        graph.set_layout(on, patch.layout);
        let placed = self.seed_workspace(out, on, starter, WIDTH, env);
        let output = placed.last().copied();
        let output = output.ok_or_else(|| CommandError::Failed("no patch was made".into()))?;
        match &patch.of {
            Patched::Clips(clips) => self.patch_clips(timeline, clips, output, patch.size),
            Patched::Beneath { clicked, at } => {
                if let Some(node) = self.graph_mut().get_mut(output) {
                    crate::nodes::output::resize(node, patch.size);
                }
                let held = self.graph.get(timeline).and_then(|n| n.timeline());
                let held = held.ok_or(CommandError::NoSuchNode(timeline))?;
                let (changes, _) = layer::covering(held, *clicked, *at, Source::Output(output));
                self.edit_timeline(timeline, &changes)?;
            }
        }
        Ok(output)
    }

    /// A node of this kind just before this Output, with everything else clear of it.
    fn put_effect(
        &mut self,
        out: &mut Applied,
        What { slug, file }: What<'_>,
        output: NodeId,
        env: &Env<'_>,
    ) -> Result<(), CommandError> {
        let gone = || CommandError::NoSuchNode(output);
        let to = effects::end(&self.graph, output).ok_or_else(gone)?;
        let mut on = self.graph.get(output).ok_or_else(gone)?.workspaces.iter();
        let on = *on.next().ok_or_else(gone)?;
        let from = match self.graph.source_of(to) {
            Some(from) => from,
            None => self.join(on, to, env)?,
        };
        let id = add_node(self.graph_mut(), slug, Pos2::ZERO, on, env)
            .ok_or(CommandError::NoSuchNodeKind(slug))?;
        let ports = attach::splice_ports(&self.graph, id, from, to).ok_or_else(|| {
            let label = crate::nodes::label_of(slug);
            CommandError::Failed(format!("{label} does not take a picture and give one back"))
        })?;
        splice(self.graph_mut(), id, (from, to), ports)?;
        self.beside(on, id, (from.node, output));
        if let Some(file) = file {
            self.give_file(id, file);
        }
        self.mark(out, output);
        Ok(())
    }

    /// The clip's picture, into an Output that nothing goes into: from the node there is that
    /// gives it, or from a new one.
    fn join(
        &mut self,
        on: WorkspaceId,
        to: PortRef,
        env: &Env<'_>,
    ) -> Result<PortRef, CommandError> {
        let gives = |id| effects::given(&self.graph, id, Given::Clip);
        let there = self.graph.on_workspace(on).find_map(|(id, _)| gives(id));
        let from = if let Some(from) = there {
            from
        } else {
            let slug = library::PATCHED.nodes[0];
            let end = self.graph.get(to.node).map_or(Pos2::ZERO, |n| n.pos);
            let at = end - vec2(NODE_WIDTH + HORIZONTAL_MARGIN, 0.0);
            let id = add_node(self.graph_mut(), slug, at, on, env)
                .ok_or(CommandError::NoSuchNodeKind(slug))?;
            let from = effects::given(&self.graph, id, Given::Clip);
            from.ok_or(CommandError::NoSuchNode(id))?
        };
        let joined = self.graph_mut().connect(from, to);
        joined.map(|_| from).map_err(CommandError::Refused)
    }

    /// Put a node to the right of the one before it, and whatever that would cover to the right
    /// of it in turn.
    fn beside(&mut self, on: WorkspaceId, node: NodeId, (before, after): (NodeId, NodeId)) {
        let mut layouts = Layouts::default();
        layouts.lay_out(&self.graph, on);
        let mut rects: BTreeMap<NodeId, Rect> = layouts.iter().map(|l| (l.id, l.rect)).collect();
        let before = rects
            .get(&before)
            .map(|r| r.right_top() + vec2(HORIZONTAL_MARGIN, 0.0));
        // What comes into it may be on another workspace.
        let at = before.or_else(|| rects.get(&after).map(|r| r.min));
        if let (Some(rect), Some(at)) = (rects.get_mut(&node), at) {
            *rect = Rect::from_min_size(at, rect.size());
        }
        // Each goes to the right of what it was under, so none comes back under its own.
        let mut over = vec![node];
        while let Some(id) = over.pop() {
            let Some(rect) = rects.get(&id) else {
                break;
            };
            let room = rect.with_max_x(rect.max.x + HORIZONTAL_MARGIN);
            for (other, rect) in &mut rects {
                if *other != id && rect.intersects(room.shrink(1.0)) {
                    *rect = rect.translate(vec2(room.max.x - rect.min.x, 0.0));
                    over.push(*other);
                }
            }
        }
        for (id, rect) in rects {
            if self.graph.get(id).is_some_and(|n| n.pos != rect.min)
                && let Some(node) = self.graph_mut().get_mut(id)
            {
                node.pos = rect.min;
            }
        }
    }

    /// Take a node away and join up the picture that went through it.
    pub(super) fn remove_effect(
        &mut self,
        out: &mut Applied,
        id: NodeId,
    ) -> Result<(), CommandError> {
        let node = self.graph.get(id).ok_or(CommandError::NoSuchNode(id))?;
        let from = effects::picture_of(&self.graph, id);
        let ports = node.outputs.iter().map(|p| PortRef::new(id, p.key));
        let to: Vec<PortRef> = ports.flat_map(|p| self.graph.targets_of(p)).collect();
        self.mark(out, id);
        let graph = self.graph_mut();
        graph.remove_node(id).expect("just read");
        if let Some(from) = from {
            for to in to {
                // What takes no picture had a number of this node's, and is left with its own.
                graph.connect(from, to).ok();
            }
        }
        out.stale.retain(|output| *output != id);
        out.removed.push(id);
        Ok(())
    }
}
