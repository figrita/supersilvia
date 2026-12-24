// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which timeline is in front: the one whose tab is, or the one that a patch in front is of.
//!
//! A patch is of a timeline where a clip is shown through one of its Outputs, or where one of them
//! is a clip and is made of what is beneath it, or where an automation row goes into it. It is
//! worked on as that timeline is, playing.

use crate::app::App;
use crate::graph::{Graph, NodeId, PortRef, WorkspaceId};
use crate::nodes::automationrow::VALUE;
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
    let here = |id: &NodeId| {
        let node = graph.get(*id);
        node.is_some_and(|n| n.def.is_output && n.workspaces.contains(&on))
    };
    let outputs: BTreeSet<NodeId> = graph.iter().map(|(id, _)| id).filter(here).collect();
    let over = |id: &&NodeId| !crate::app::link::asks(graph, **id).beneath.is_empty();
    let over: BTreeSet<NodeId> = outputs.iter().filter(over).copied().collect();
    let is_here = |id| graph.get(id).is_some_and(|n| n.workspaces.contains(&on));
    let drives = |timeline: NodeId| {
        let rows = graph.automation_of(timeline);
        let mut into = rows.flat_map(|(row, _)| graph.targets_of(PortRef::new(row, VALUE)));
        into.any(|to| is_here(to.node))
    };
    let timelines = graph.iter().filter_map(|(id, n)| Some((id, n.timeline()?)));
    timelines
        .filter(|(id, timeline)| {
            let mut clips = timeline.rows.iter().flat_map(|row| &row.clips);
            clips.any(|clip| {
                let through = clip.through.is_some_and(|output| outputs.contains(&output));
                through || clip.source.output().is_some_and(|o| over.contains(&o))
            }) || drives(*id)
        })
        .map(|(id, _)| id)
        .collect()
}
