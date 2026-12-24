// SPDX-License-Identifier: AGPL-3.0-or-later

//! An effect on a timeline, made: a patch of what is beneath a clip, and that clip.

use super::Document;
use super::apply::{Applied, Env, add_node, splice};
use crate::command::CommandError;
use crate::graph::{NodeId, PortRef, WorkspaceId};
use crate::nodes::{attach, library};
use crate::timeline::Source;
use crate::timeline::layer::{Beneath, covering};
use crate::ui::canvas::{NODE_WIDTH, OUTPUT_NODE_WIDTH, node_width};
use crate::ui::layout::{HORIZONTAL_MARGIN, VERTICAL_MARGIN};
use emath::Pos2;

/// A canvas just wide enough for a patch of a clip: the clip, room for a node, and the Output.
pub(super) const WIDTH: f32 = 2.0 * NODE_WIDTH + OUTPUT_NODE_WIDTH + 4.0 * HORIZONTAL_MARGIN;

impl Document {
    /// Fill a brand-new workspace with what is beneath a clip, a node of this kind and an Output,
    /// side by side and cabled in that order, and put a clip of that Output on the timeline.
    pub(super) fn seed_effect(
        &mut self,
        out: &mut Applied,
        workspace: WorkspaceId,
        (slug, timeline, over, size): (&'static str, NodeId, Beneath, (u32, u32)),
        env: &Env<'_>,
    ) -> Result<(), CommandError> {
        let held = self.graph.get(timeline).and_then(|n| n.timeline().cloned());
        let held = held.ok_or(CommandError::NoSuchNode(timeline))?;
        let ends = self.seed_workspace(out, workspace, library::OVER, WIDTH, env);
        let (&[lens, output], [(gives, takes)]) = (&ends[..], library::OVER.cables) else {
            return Err(CommandError::Failed("no patch was made".into()));
        };
        let (from, to) = (PortRef::new(lens, gives), PortRef::new(output, takes));
        let id = add_node(self.graph_mut(), slug, Pos2::ZERO, workspace, env)
            .ok_or(CommandError::NoSuchNodeKind(slug))?;
        let ports = attach::splice_ports(&self.graph, id, from, to).ok_or_else(|| {
            let label = crate::nodes::label_of(slug);
            CommandError::Failed(format!("{label} does not take a picture and give one back"))
        })?;
        splice(self.graph_mut(), id, (from, to), ports)?;
        let mut x = HORIZONTAL_MARGIN;
        for id in [lens, id, output] {
            if let Some(node) = self.graph_mut().get_mut(id) {
                node.pos = Pos2::new(x, VERTICAL_MARGIN);
                x += node_width(node) + HORIZONTAL_MARGIN;
            }
        }
        if let Some(node) = self.graph_mut().get_mut(output) {
            crate::nodes::output::resize(node, size);
        }
        let (changes, _) = covering(&held, over, Source::Output(output));
        self.edit_timeline(timeline, &changes)?;
        Ok(())
    }
}
