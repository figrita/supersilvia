// SPDX-License-Identifier: AGPL-3.0-or-later

//! Media on its way onto a timeline: files from outside, and files and patches added from the
//! panel.
//!
//! **A clip is put down once it is known how long it is**, and all of what was let go of
//! together at once, so it is one step to undo and the first video on an empty timeline gives
//! it its frame and its rate. A small file is in the project and measured within a few frames; a
//! big one is copied first, and what it is for waits here meanwhile.

use crate::app::App;
use crate::app::files::{FileAsk, name_of};
use crate::app::timeline::captions::is_captions;
use crate::app::timeline::copied::Paste;
use crate::app::timeline::songs::is_song;
use crate::command::Command;
use crate::graph::NodeId;
use crate::timeline::edit::{Edit, adding, clear_from, placing, replacing};
use crate::timeline::{ClipId, Frames, Shape, Source, Timeline};
use crate::ui::maininput::Patch;
use crate::ui::timeline::{LetGo, source_of};
use crate::video::look::Shapes;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The files that came with clips of another project, by what each was called there.
pub(super) type Files = BTreeMap<String, String>;

/// One thing on its way, by the number its import was asked with.
struct Arrival {
    number: u64,
    /// What it is called in the project it comes from, where clips came with it.
    was: Option<String>,
    /// `None` while it is copied into the project.
    source: Option<Source>,
}

/// What was let go of together, and where.
struct Batch {
    node: NodeId,
    to: LetGo,
    media: Vec<Arrival>,
    /// The clips these are the files of, which go down as they were.
    paste: Option<Paste>,
}

/// Everything on its way onto a timeline.
#[derive(Default)]
pub(in crate::app) struct Arrivals {
    batches: Vec<Batch>,
    /// The number given last.
    given: u64,
}

impl Arrivals {
    /// Wait for these, which belong together. The answer is the number to ask for the first of them
    /// with, the rest having the ones after it.
    fn expect(&mut self, node: NodeId, to: LetGo, media: Vec<Option<Source>>) -> u64 {
        let media = media.into_iter().map(|source| (None, source)).collect();
        self.wait(node, to, media, None)
    }

    /// The same for clips of another project, and the files they name there.
    pub(super) fn expect_for(&mut self, node: NodeId, paste: Paste, files: Vec<String>) -> u64 {
        let media = files.into_iter().map(|was| (Some(was), None)).collect();
        self.wait(node, LetGo::At(0, 0), media, Some(paste))
    }

    fn wait(
        &mut self,
        node: NodeId,
        to: LetGo,
        media: Vec<(Option<String>, Option<Source>)>,
        paste: Option<Paste>,
    ) -> u64 {
        let first = self.given + 1;
        self.given += media.len() as u64;
        let media = (first..).zip(media).map(|(number, (was, source))| Arrival {
            number,
            was,
            source,
        });
        let media = media.collect();
        self.batches.push(Batch {
            node,
            to,
            media,
            paste,
        });
        first
    }

    /// A file of the project has another name.
    pub(in crate::app) fn rename(&mut self, from: &str, to: &str) {
        let media = self.batches.iter_mut().flat_map(|b| &mut b.media);
        for file in media.filter_map(|m| m.source.as_mut()?.asset_mut()) {
            if file == from {
                to.clone_into(file);
            }
        }
    }

    /// A file of the project is gone, and is not waited for.
    pub(in crate::app) fn removed(&mut self, file: &str) {
        let is = |m: &Arrival| m.source.as_ref().and_then(Source::asset) == Some(file);
        for batch in &mut self.batches {
            batch.media.retain(|m| !is(m));
        }
    }

    /// The file asked for with this number is in the project as `source`, or is not coming.
    pub(in crate::app) fn arrived(&mut self, number: u64, source: Option<&Source>) {
        for batch in &mut self.batches {
            match source {
                None => batch.media.retain(|m| m.number != number),
                Some(source) => {
                    if let Some(media) = batch.media.iter_mut().find(|m| m.number == number) {
                        media.source = Some(source.clone());
                    }
                }
            }
        }
    }

    /// The files in the project that are waiting to be measured.
    pub(super) fn files(&self) -> impl Iterator<Item = &str> {
        let media = self.batches.iter().flat_map(|b| &b.media);
        media.filter_map(|m| m.source.as_ref()?.asset())
    }

    /// The batches of which everything is here and measured, and those with nothing left. None goes
    /// before one that is still being measured, so files are in the order they were added in.
    fn whole(&mut self, shapes: &Shapes) -> Vec<Batch> {
        let known = |m: &Arrival| {
            let source = m.source.as_ref();
            source.is_some_and(|s| s.asset().is_none_or(|file| shapes.contains_key(file)))
        };
        let mut measuring = false;
        let whole = |b: &mut Batch| {
            let whole = b.media.iter().all(known);
            measuring |= !whole && b.media.iter().all(|m| m.source.is_some());
            whole && !measuring
        };
        self.batches.extract_if(.., whole).collect()
    }
}

/// What a timeline says of what it does not take, or `None` where it takes it.
pub(super) fn refusal(path: &std::path::Path) -> Option<String> {
    let name = name_of(path);
    if path.is_dir() {
        return Some(format!("{name} is a folder: drop the files in it instead"));
    }
    (source_of(&name).is_none() && !is_captions(path) && !is_song(path)).then(|| {
        format!(
            "{name} does not go on a timeline, which takes videos, pictures, sounds, \
             captions and MIDI files"
        )
    })
}

/// What puts these down where they were let go of, and the clips that are them.
fn put(timeline: &Timeline, media: &[(Source, Shape)], to: LetGo) -> (Edit, Vec<ClipId>) {
    let added = adding(media.len());
    let (name, (changes, clips)) = match to {
        LetGo::Next(from) => {
            let at = clear_from(timeline, media, from);
            (added, placing(timeline, media, at, 0))
        }
        LetGo::At(at, level) => (added, placing(timeline, media, at, level)),
        LetGo::On(clip) => {
            let changes = media.first().map_or(Vec::new(), |(source, shape)| {
                replacing(timeline, clip, source, *shape)
            });
            ("Replace clip", (changes, vec![clip]))
        }
    };
    (Edit::new(name, changes), clips)
}

impl App {
    /// The timeline in front and its name.
    pub(in crate::app) fn timeline_here(&self) -> Option<(NodeId, &str)> {
        let workspace = self.doc.graph().workspace(self.active_workspace()?)?;
        let (node, _) = self.doc.graph().timeline_on(workspace.id)?;
        Some((node, &workspace.name))
    }

    /// Every patch there is to put on a timeline: each Output of every workspace, and after them each
    /// Sound Out and Tape, in the order of the tabs' project, by the name a clip of it has. A
    /// timeline is an Output and not a patch.
    pub(in crate::app) fn patches(&self) -> Vec<Patch<'_>> {
        let graph = self.doc.graph();
        let pictures = self.media.thumbnails();
        let on = graph.workspaces().iter().flat_map(|workspace| {
            let picture = pictures.get(&workspace.id).and_then(Option::as_ref);
            let patches = graph.patches_on(workspace.id);
            patches.map(move |(node, name)| Patch {
                source: Source::Output(node),
                node,
                name,
                icon: None,
                picture,
            })
        });
        let sounds = graph.workspaces().iter();
        let sounds = sounds.flat_map(|workspace| graph.sounds_on(workspace.id));
        let sounds = sounds.map(|(node, name)| Patch {
            source: Source::Heard(node),
            node,
            name,
            icon: graph.get(node).map(|n| n.def.icon),
            picture: None,
        });
        on.chain(sounds).collect()
    }

    /// The frame the timeline's playhead is on.
    fn playhead(&self, node: NodeId) -> Frames {
        let timeline = self.doc.graph().get(node).and_then(|n| n.timeline());
        let head = self.link.snapshot().heads.get(&node);
        timeline
            .zip(head)
            .map_or(0, |(timeline, head)| timeline.fps.frame(head.at))
    }

    /// Keep files let go of over the window for this timeline until its rows have been drawn,
    /// which say where on it that was.
    pub(in crate::app) fn hold_for_timeline(&mut self, node: NodeId, files: Vec<PathBuf>) {
        self.backstage.held = Some((node, files));
    }

    /// Import what was let go of over the window for a timeline, and put it where the rows say
    /// it was let go, or after what is at the playhead where they say nothing.
    pub(in crate::app) fn land_on_timeline(&mut self) {
        let places = std::mem::take(&mut self.backstage.dropped);
        let Some((node, mut files)) = self.backstage.held.take() else {
            return;
        };
        for (dropped, to) in places {
            let mut here = files.clone();
            here.retain(|file| dropped.contains(file));
            files.retain(|file| !dropped.contains(file));
            self.bring(node, here, to);
        }
        self.bring(node, files, LetGo::Next(self.playhead(node)));
    }

    fn bring(&mut self, node: NodeId, files: Vec<PathBuf>, to: LetGo) {
        if files.is_empty() || self.refuse_while_rendering() {
            return;
        }
        let (captions, mut files): (Vec<_>, Vec<_>) =
            files.into_iter().partition(|f| is_captions(f));
        for file in captions {
            self.read_captions(node, &file);
        }
        let (songs, rest): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| is_song(f));
        files = rest;
        for file in songs {
            self.read_song(node, &file);
        }
        let refused: Vec<String> = files.iter().filter_map(|file| refusal(file)).collect();
        files.retain(|file| refusal(file).is_none());
        let coming = vec![None; files.len()];
        let first = self.backstage.arrivals.expect(node, to, coming);
        for (number, file) in (first..).zip(files) {
            self.take_answer(FileAsk::Timeline(number), file);
        }
        if !refused.is_empty() {
            self.fail(refused.join("; "));
        }
    }

    /// Put files of the project or patches on the timeline in front, at its playhead or after what
    /// is there.
    pub(in crate::app) fn add_to_timeline(&mut self, media: Vec<Source>) {
        if let Some((node, _)) = self.timeline_here() {
            let to = LetGo::Next(self.playhead(node));
            self.expect_on_timeline(node, media, to);
        }
    }

    /// Put a sound of a node's on this timeline, at its playhead or after what is there, or on a new one.
    pub(in crate::app) fn sound_onto(&mut self, timeline: Option<NodeId>, file: String) {
        let node = timeline.or_else(|| {
            self.add_workspace_for(crate::graph::WorkspaceKind::Timeline, None);
            self.timeline_here().map(|(node, _)| node)
        });
        let Some(node) = node else { return };
        let to = LetGo::Next(self.playhead(node));
        self.expect_on_timeline(node, vec![Source::Sound(file)], to);
        let on = self.timeline_name(node).to_owned();
        self.media.set_status(format!("added to {on}"));
    }

    /// Put files of the project or patches down there, once it is known how long they are.
    pub(super) fn expect_on_timeline(&mut self, node: NodeId, media: Vec<Source>, to: LetGo) {
        if !media.is_empty() && !self.refuse_while_rendering() {
            let media = media.into_iter().map(Some).collect();
            self.backstage.arrivals.expect(node, to, media);
        }
    }

    /// Put down everything that has arrived and been measured: one step for what was let go of
    /// together. Its clips are what is selected. Not while a render reads the timeline, and not
    /// while anything is held: a drag says what the timeline is from the one it began on, which
    /// has none of these.
    pub(super) fn put_arrivals_down(&mut self, ctx: &eframe::egui::Context) {
        if self.rendering() || ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        for batch in self.backstage.arrivals.whole(self.media.shapes()) {
            if let Some(paste) = batch.paste {
                let files = batch.media.into_iter().filter_map(|m| {
                    let name = m.source?.asset()?.to_owned();
                    Some((m.was?, name))
                });
                self.put_pasted_down(batch.node, paste, &files.collect());
                continue;
            }
            let (mut media, mut unread) = (Vec::new(), Vec::new());
            for source in batch.media.into_iter().filter_map(|m| m.source) {
                let unseen = source.asset().and_then(|file| self.media.trouble(file));
                let unseen = unseen.map(|why| format!("{why}. Only its sound was added"));
                match self.measured(source) {
                    Ok(measured) => {
                        media.push(measured);
                        unread.extend(unseen);
                    }
                    Err(why) => unread.push(why),
                }
            }
            if !unread.is_empty() {
                self.fail(unread.join("; "));
            }
            let timeline = self.doc.graph().get(batch.node).and_then(|n| n.timeline());
            let Some(timeline) = timeline.filter(|_| !media.is_empty()) else {
                continue;
            };
            let (edit, clips) = put(timeline, &media, batch.to);
            if edit.changes.is_empty() {
                let here = clips.first().and_then(|id| timeline.clip(*id));
                let file = media[0].0.asset().unwrap_or_default();
                if here.is_none_or(|clip| clip.source.asset() != Some(file)) {
                    let name = name_of(std::path::Path::new(file));
                    self.fail(format!("not replaced: {name} does not fit there"));
                }
                continue;
            }
            let edit = Command::EditTimeline {
                node: batch.node,
                edit,
            };
            match self.apply(edit) {
                Ok(()) => {
                    let added = matches!(batch.to, LetGo::Next(_)).then(|| clips.first());
                    self.go_to_added(batch.node, added.flatten().copied());
                    let desk = self.desks.entry(batch.node).or_default();
                    desk.selected = clips.into_iter().collect();
                }
                Err(e) => self.fail(format!("not added: {e}")),
            }
        }
    }

    /// Put the playhead on a clip that was added and is not under it, so what was added is what is
    /// seen. Not while it plays.
    fn go_to_added(&mut self, node: NodeId, clip: Option<ClipId>) {
        let timeline = self.doc.graph().get(node).and_then(|n| n.timeline());
        let head = self.link.snapshot().heads.get(&node).copied();
        let (Some(timeline), Some(head)) = (timeline, head) else {
            return;
        };
        let clip = clip.and_then(|clip| timeline.clip(clip));
        let away = clip.filter(|clip| !clip.holds(timeline.fps.frame(head.at)));
        if let Some(start) = away.filter(|_| !head.playing).map(|clip| clip.start) {
            let to = timeline.fps.seconds(start);
            let desk = self.desks.entry(node).or_default();
            desk.head_to(head.at, start);
            self.timeline_transport(node, crate::transport::Command::Seek(to));
        }
    }

    /// Something that has arrived with what is known of it, or why it cannot be read.
    fn measured(&self, source: Source) -> Result<(Source, Shape), String> {
        let shape = match source.asset() {
            None => self.patch_shape(&source).unwrap_or_default(),
            Some(file) => match self.media.shapes().get(file) {
                Some(Ok(shape)) => *shape,
                Some(Err(why)) => return Err(why.clone()),
                None => return Err(format!("{file} is not in the project")),
            },
        };
        Ok((source.measured(shape), shape))
    }

    /// A patch is as large as its Output, and has no length and no rate of its own. `None` for
    /// one that is gone, and for a file.
    ///
    /// A Tape's is what it plays once: the part of its file, at its Speed.
    pub(super) fn patch_shape(&self, source: &Source) -> Option<Shape> {
        let node = self.doc.graph().get(source.patch()?)?;
        if source.output().is_some() {
            return Some(Shape {
                size: Some(crate::nodes::output::resolution_of(node)),
                ..Shape::default()
            });
        }
        let file = self.media.shapes().get(node.option("file"));
        let long = file.and_then(|shape| shape.as_ref().ok()?.seconds);
        Some(Shape {
            seconds: long.and_then(|long| crate::nodes::sound::tape::lasts(node, long)),
            ..Shape::default()
        })
    }
}
