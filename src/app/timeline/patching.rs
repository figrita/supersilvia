// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is made for a patch from a timeline: a patch of a clip, which is a workspace with an Output
//! that the clip goes into and is shown through from then on, and a row that moves a number.

use crate::app::App;
use crate::command::{Command, Seed};
use crate::graph::{NodeId, PortRef, WorkspaceKind};
use crate::timeline::{ClipId, Source, Timeline};
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

impl App {
    /// Make a patch of this clip and open it.
    pub fn make_patch_of(&mut self, timeline: NodeId, clip: ClipId) {
        if self.refuse_while_rendering() {
            return;
        }
        let Some(held) = self.timeline_of(timeline) else {
            return;
        };
        let Some(source) = held.clip(clip).map(|c| &c.source) else {
            return;
        };
        let seed = Seed::Clip {
            timeline,
            clip,
            size: held.frame,
        };
        let command = Command::AddWorkspace {
            name: self.free_name(&stem(source)),
            kind: WorkspaceKind::Video,
            layout: self.prefs.get().default_layout,
            seed,
        };
        if let Err(e) = self.apply(command) {
            self.fail(format!("no patch was made: {e}"));
            return;
        }
        if let Some(added) = self.doc.graph().workspaces().last().map(|w| w.id) {
            self.open_workspace(added);
        }
    }

    /// Have this number of a patch move along a timeline, from where it stands at the playhead
    /// there.
    pub fn automate(&mut self, to: PortRef, timeline: NodeId) {
        let Some(held) = self.timeline_of(timeline) else {
            return;
        };
        let head = self.link.snapshot().heads.get(&timeline);
        let at = held.fps.frame(head.map_or(0.0, |head| head.at));
        if let Err(e) = self.apply(Command::Automate { to, timeline, at }) {
            self.fail(format!("no row was made: {e}"));
        }
    }

    fn timeline_of(&self, node: NodeId) -> Option<Arc<Timeline>> {
        self.doc.graph().get(node)?.timeline().cloned()
    }

    /// `name` for a workspace, counted where there is one of that name.
    fn free_name(&self, name: &str) -> String {
        let workspaces = self.doc.graph().workspaces().iter();
        let taken: HashSet<&str> = workspaces.map(|w| w.name.as_str()).collect();
        let counted = (2..=taken.len() + 2).map(|n| format!("{name} {n}"));
        std::iter::once(name.to_owned())
            .chain(counted)
            .find(|name| !taken.contains(name.as_str()))
            .unwrap_or_else(|| name.to_owned())
    }
}

/// What the workspace of a patch of `source` is called: as the clip is, without what kind of file
/// it is.
fn stem(source: &Source) -> String {
    if let Source::Text(words) = source {
        return words.name();
    }
    let file = Path::new(source.asset().unwrap_or("Clip"));
    let stem = file.file_stem().unwrap_or(file.as_os_str());
    stem.to_string_lossy().into_owned()
}
