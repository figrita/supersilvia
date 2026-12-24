// SPDX-License-Identifier: AGPL-3.0-or-later

//! The patches made from a timeline: one of a clip, a workspace with the clip in it and an Output,
//! that the clip is shown through from then on; and an effect, which is a clip of a patch of what is
//! beneath it.

use crate::app::App;
use crate::command::{Command, Seed};
use crate::graph::{NodeId, WorkspaceKind};
use crate::nodes::effects::Chains;
use crate::timeline::layer::Beneath;
use crate::timeline::{ClipId, Source, Timeline};
use std::collections::HashSet;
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
        let size = self.clip_size(&held, source);
        let seed = Seed::Clip {
            timeline,
            clip,
            size,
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

    /// Put an effect over what is beneath a place on a timeline, as a clip of its own, without
    /// leaving the timeline.
    pub fn add_effect(&mut self, timeline: NodeId, slug: &'static str, over: Beneath) {
        if self.refuse_while_rendering() {
            return;
        }
        let next = self.timeline_of(timeline).map(|held| held.next());
        let Some((command, next)) = self.effect_over(timeline, slug, over).zip(next) else {
            return;
        };
        if let Err(e) = self.apply(command) {
            self.fail(format!("no effect was added: {e}"));
            return;
        }
        let graph = self.doc.graph();
        let cuts = graph.workspaces().last().is_some_and(|made| {
            let mut nodes = graph.on_workspace(made.id);
            nodes.any(|(_, node)| node.def.outline.is_some())
        });
        // The clip it made is the first thing named after all there was.
        self.desk_mut(timeline).choose_effect(ClipId(next), cuts);
    }

    /// The edit that puts an effect there.
    pub(super) fn effect_over(
        &self,
        timeline: NodeId,
        slug: &'static str,
        over: Beneath,
    ) -> Option<Command> {
        let size = self.timeline_of(timeline)?.frame;
        Some(Command::AddWorkspace {
            name: self.free_name(crate::nodes::label_of(slug)),
            kind: WorkspaceKind::Video,
            layout: self.prefs.get().default_layout,
            seed: Seed::Effect {
                slug,
                timeline,
                over,
                size,
            },
        })
    }

    /// What is in the patches of this timeline's clips. The graph is walked where a cable, a node
    /// or a clip has changed since, and not on every frame.
    pub(super) fn chains_of(&mut self, node: NodeId, timeline: &Timeline) -> Arc<Chains> {
        let shape = self.doc.shape();
        if let Some((of, chains)) = self.backstage.chains.get(&node)
            && *of == shape
        {
            return Arc::clone(chains);
        }
        let chains = Arc::new(Chains::of(self.doc.graph(), timeline));
        let kept = (shape, Arc::clone(&chains));
        self.backstage.chains.insert(node, kept);
        chains
    }

    fn timeline_of(&self, node: NodeId) -> Option<Arc<Timeline>> {
        self.doc.graph().get(node)?.timeline().cloned()
    }

    /// How large the picture of a clip is. Words are drawn on the whole frame, and what has not
    /// been measured fills it.
    fn clip_size(&self, held: &Timeline, source: &Source) -> (u32, u32) {
        let file = source.asset();
        let shape = file.and_then(|file| self.media.shapes().get(file));
        let size = shape.and_then(|shape| shape.as_ref().ok()?.size);
        size.unwrap_or(held.frame)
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
    match source {
        Source::Text(words) => return words.name(),
        Source::Color(paint) => return paint.name().to_owned(),
        _ => {}
    }
    let file = source.asset().unwrap_or("Clip");
    let name = file.rsplit('/').next().unwrap_or(file);
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    stem.to_owned()
}
