// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which timeline is in front: the one whose tab is, or the one that a patch in front is of.
//!
//! A patch is of a timeline where a tag of that, or a row that is a node, goes into it. It is worked on
//! as that timeline is, playing.

use crate::app::App;
use crate::graph::{Graph, NodeId, PortRef, WorkspaceId};
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Facing {
    /// The graph's shape and the workspace that `now` is of.
    of: Option<(u64, Option<WorkspaceId>)>,
    now: Option<NodeId>,
    /// The one last in front, which a patch of two is of.
    last: Option<NodeId>,
}

impl App {
    /// Work out which timeline is in front, where another workspace is or the graph has changed.
    pub(in crate::app) fn face(&mut self) {
        let active = self.active_workspace();
        let of = Some((self.doc.shape(), active));
        if self.backstage.facing.of == of {
            return;
        }
        let graph = self.doc.graph();
        let own = active
            .and_then(|on| graph.timeline_on(on))
            .map(|(id, _)| id);
        let now = own.or_else(|| {
            let on = timelines_of(graph, active?);
            let last = self.backstage.facing.last.filter(|last| on.contains(last));
            last.or_else(|| on.first().copied())
        });
        self.backstage.facing = Facing {
            of,
            now,
            last: now.or(self.backstage.facing.last),
        };
    }

    /// The timeline in front, as [`Self::face`] last found it.
    pub(in crate::app) fn faced(&self) -> Option<NodeId> {
        self.backstage.facing.now
    }
}

/// The timelines that the patch on this workspace is of, by id.
fn timelines_of(graph: &Graph, on: WorkspaceId) -> BTreeSet<NodeId> {
    let is_here = |id| graph.get(id).is_some_and(|n| n.workspaces.contains(&on));
    let rows = graph.iter().filter(|(id, node)| {
        let ports = node.def.outputs.iter();
        let mut into = ports.flat_map(|o| graph.targets_of(PortRef::new(*id, o.key)));
        let is_row = node.row_name().is_some() || node.tag().is_some();
        is_row && into.any(|to| is_here(to.node))
    });
    rows.filter_map(|(id, _)| Some(graph.timeline_of(id)?.0))
        .collect()
}
