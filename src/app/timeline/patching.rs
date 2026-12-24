// SPDX-License-Identifier: AGPL-3.0-or-later

//! A patch made of a clip: a workspace with the clip in it and an Output, that the clip is shown
//! through from then on. And the effects put on clips from the timeline, which are nodes in such
//! patches, made where there are none.

use crate::app::App;
use crate::app::files::node_for_drop;
use crate::command::{Command, Patched, Patching, Seed};
use crate::graph::{NodeId, PortRef, WorkspaceKind};
use crate::nodes::effects::Chains;
use crate::timeline::{ClipId, Source, Timeline};
use crate::ui::timeline::On;
use std::collections::{BTreeSet, HashSet};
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
            name: self.free_name(&stem(source), &[]),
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

    /// Put an effect on clips of a timeline, or over what is beneath a place on it, without
    /// leaving it. Clips with no patch get one together, those of each size, since an Output has
    /// one.
    pub fn add_effect(&mut self, timeline: NodeId, slug: &'static str, on: On) {
        self.add_effect_with(timeline, (slug, None), on);
    }

    /// Give a clip a file that is an effect's: a color look. The last effect on it that takes such
    /// a file has this one from then on, and where there is none it gets one.
    pub(in crate::app) fn give_clip_file(&mut self, timeline: NodeId, clip: ClipId, file: String) {
        if self.refuse_while_rendering() {
            return;
        }
        let Some(held) = self.timeline_of(timeline) else {
            return;
        };
        let graph = self.doc.graph();
        let takes = |id: &NodeId| {
            let mut options = graph.get(*id)?.def.options.iter();
            let option = options.find(|o| o.is_asset() && o.accepts.matches(&file))?;
            Some((*id, option.key))
        };
        let chains = Chains::of(graph, &held);
        let home = held.clip(clip).and_then(|clip| chains.home(clip));
        let mut effects = home.and_then(|id| chains.get(id)).into_iter();
        let there = effects.find_map(|chain| chain.effects.iter().rev().find_map(takes));
        let on = BTreeSet::from([clip]);
        self.desk_mut(timeline).selected.clone_from(&on);
        if let Some((node, key)) = there {
            self.choose_option(node, key, file);
        } else {
            let def = node_for_drop(std::path::Path::new(&file), WorkspaceKind::Timeline);
            self.add_effect_with(timeline, (def.slug, Some(file)), On::Clips(on));
        }
    }

    /// The effect, and the file it has from the start.
    fn add_effect_with(&mut self, timeline: NodeId, what: (&'static str, Option<String>), on: On) {
        if self.refuse_while_rendering() {
            return;
        }
        let covers = matches!(on, On::Beneath { .. });
        let next = self.timeline_of(timeline).map(|held| held.next());
        let Some((command, next)) = self.effect_on(timeline, what, on).zip(next) else {
            return;
        };
        if let Err(e) = self.apply(command) {
            self.fail(format!("no effect was added: {e}"));
            return;
        }
        let desk = self.desk_mut(timeline);
        if covers {
            // The clip it made is the first thing named after all there was.
            desk.selected = BTreeSet::from([ClipId(next)]);
        }
        desk.show_new_effect();
    }

    /// The edit that puts an effect on, with the file it has from the start.
    pub(super) fn effect_on(
        &self,
        timeline: NodeId,
        (slug, file): (&'static str, Option<String>),
        on: On,
    ) -> Option<Command> {
        let held = self.timeline_of(timeline)?;
        let (mut into, mut made) = (Vec::new(), Vec::new());
        match on {
            On::Clips(clips) => self.patches_for(&held, &clips, &mut into, &mut made),
            On::Beneath { clicked, at } => made.push(Patching {
                name: self.free_name(crate::nodes::label_of(slug), &[]),
                layout: self.prefs.get().default_layout,
                size: held.frame,
                of: Patched::Beneath { clicked, at },
            }),
        }
        Some(Command::AddEffect {
            slug,
            timeline,
            into,
            made,
            file,
        })
    }

    /// The patches an effect on these clips goes into, and those to be made for the clips that
    /// have none. One on a locked row gets none.
    fn patches_for(
        &self,
        held: &Timeline,
        clips: &BTreeSet<ClipId>,
        into: &mut Vec<NodeId>,
        made: &mut Vec<Patching>,
    ) {
        let chains = Chains::of(self.doc.graph(), held);
        let clips = held.free(clips.clone());
        for clip in held.clips().filter(|c| clips.contains(&c.id)) {
            if let Some(output) = chains.home(clip) {
                if !into.contains(&output) {
                    into.push(output);
                }
                continue;
            }
            if !clip.source.is_patchable() {
                continue;
            }
            let size = self.clip_size(held, &clip.source);
            let same = made.iter_mut().find(|patch| patch.size == size);
            if let Some(Patched::Clips(clips)) = same.map(|patch| &mut patch.of) {
                clips.push(clip.id);
                continue;
            }
            made.push(Patching {
                name: self.free_name(&stem(&clip.source), made),
                layout: self.prefs.get().default_layout,
                size,
                of: Patched::Clips(vec![clip.id]),
            });
        }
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

    /// `name` for a workspace, counted where there is one of that name, or one about to be made.
    fn free_name(&self, name: &str, soon: &[Patching]) -> String {
        let workspaces = self.doc.graph().workspaces().iter();
        let taken = workspaces.map(|w| w.name.as_str());
        let taken: HashSet<&str> = taken.chain(soon.iter().map(|p| p.name.as_str())).collect();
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
