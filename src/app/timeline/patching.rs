// SPDX-License-Identifier: AGPL-3.0-or-later

//! A patch made of a clip: a workspace with the clip in it and an Output, that the clip is shown
//! through from then on.

use crate::app::App;
use crate::command::{Command, Seed};
use crate::graph::{NodeId, WorkspaceKind};
use crate::timeline::{ClipId, Source};
use std::collections::HashSet;

impl App {
    /// Make a patch of this clip and open it.
    pub fn make_patch_of(&mut self, timeline: NodeId, clip: ClipId) {
        if self.refuse_while_rendering() {
            return;
        }
        let held = self.doc.graph().get(timeline).and_then(|n| n.timeline());
        let Some((frame, source)) = held.and_then(|t| Some((t.frame, &t.clip(clip)?.source)))
        else {
            return;
        };
        // Words are drawn on the whole frame, and what has not been measured fills it.
        let shape = source
            .asset()
            .and_then(|file| self.media.shapes().get(file));
        let shape = shape.and_then(|shape| shape.as_ref().ok()?.size);
        let size = shape.unwrap_or(frame);
        let seed = Seed::Clip {
            width: self.canvas.width(),
            timeline,
            clip,
            size,
        };
        let command = Command::AddWorkspace {
            name: self.patch_name(source),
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

    /// What the workspace of a patch of `source` is called: as the clip is, without what kind of
    /// file it is, and counted where there is one of that name.
    fn patch_name(&self, source: &Source) -> String {
        let name = match source {
            Source::Text(words) => words.name(),
            Source::Color(paint) => paint.name().to_owned(),
            source => {
                let file = source.asset().unwrap_or("Clip");
                let name = file.rsplit('/').next().unwrap_or(file);
                name.rsplit_once('.')
                    .map_or(name, |(stem, _)| stem)
                    .to_owned()
            }
        };
        let workspaces = self.doc.graph().workspaces().iter();
        let taken: HashSet<&str> = workspaces.map(|w| w.name.as_str()).collect();
        let counted = (2..=taken.len() + 2).map(|n| format!("{name} {n}"));
        std::iter::once(name.clone())
            .chain(counted)
            .find(|name| !taken.contains(name.as_str()))
            .unwrap_or(name)
    }
}
