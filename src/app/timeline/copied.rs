// SPDX-License-Identifier: AGPL-3.0-or-later

//! Clips copied off a timeline, and what comes with them into another project.
//!
//! **A clip names its file by where that is in its project**, which in another is no file or a
//! different one of the same name. So a paste there brings the files along, as one of nodes does
//! ([`bring_media`](crate::app::files::bring_media)): each is imported, one that is there already
//! is used as it is, and the clips go down when all of them are. A patch is a workspace of its
//! project and does not come.

use super::arrivals::{Files, not_rippling};
use crate::app::App;
use crate::app::files::{FileAsk, pasted_with};
use crate::command::Command;
use crate::graph::NodeId;
use crate::project::Project;
use crate::timeline::edit::{Edit, Lifted, end_of, ripple};
use crate::timeline::{ClipId, Frames, Source};
use crate::ui::timeline::Clipboard;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The clips last copied, and the folder of the project whose files and patches they name.
pub(in crate::app) struct Copied {
    /// As the timeline they are of pastes them, and as any other does.
    clips: Lifted,
    abroad: Lifted,
    timeline: NodeId,
    from: PathBuf,
}

impl Copied {
    /// The project they are of is in another folder now.
    pub(in crate::app) fn moved(&mut self, from: &Path, to: &Path) {
        if self.from == from {
            to.clone_into(&mut self.from);
        }
    }

    /// A file of the project in `root` has another name.
    pub(in crate::app) fn rename(&mut self, from: &str, to: &str, root: &Path) {
        if self.from == root {
            for clips in [&mut self.clips, &mut self.abroad] {
                clips.keep(|clip| {
                    if let Some(file) = clip.source.asset_mut().filter(|file| *file == from) {
                        to.clone_into(file);
                    }
                    true
                });
            }
        }
    }
}

/// Clips of another project on their way down.
pub(super) struct Paste {
    clips: Lifted,
    at: Frames,
    /// What of them does not come, and why.
    left: Vec<String>,
    /// A file of theirs was not found.
    lost: bool,
}

/// `1 patch`, `3 patches`.
fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

impl App {
    /// What was copied, as this timeline of the project that is open can paste it.
    pub(super) fn clipboard(&self, node: NodeId) -> Clipboard<'_> {
        match &self.copied {
            None => Clipboard::Empty,
            Some(copied) if !self.project.is_at(&copied.from) => Clipboard::Elsewhere,
            Some(copied) if copied.timeline == node => Clipboard::Here(&copied.clips),
            Some(copied) => Clipboard::Here(&copied.abroad),
        }
    }

    pub(super) fn keep_copied(&mut self, timeline: NodeId, clips: Lifted) {
        self.copied = Some(Copied {
            abroad: clips.clone().elsewhere(),
            clips,
            timeline,
            from: self.project.root().to_path_buf(),
        });
    }

    /// Paste what was copied in another project: ask for its files, and put it down at `at` once
    /// they are here.
    pub(super) fn bring_clips(&mut self, node: NodeId, at: Frames) {
        if self.refuse_while_rendering() {
            return;
        }
        let Some(copied) = &self.copied else {
            return;
        };
        let source = Project::new(copied.from.clone());
        let mut clips = copied.abroad.clone();
        let (mut patches, mut bare, mut files) = (0, 0, BTreeSet::new());
        clips.keep(|clip| {
            if matches!(clip.source, Source::Output(_)) {
                patches += 1;
                return false;
            }
            bare += usize::from(clip.through.take().is_some());
            files.extend(clip.source.asset().map(str::to_owned));
            true
        });
        let mut left = Vec::new();
        if patches > 0 {
            let patches = counted(patches, "patch", "patches");
            left.push(format!(
                "{patches} left out: a patch stays in its own project"
            ));
        }
        if bare > 0 {
            let bare = counted(bare, "clip is", "clips are");
            left.push(format!("{bare} without the patch of the other project"));
        }
        let (linked, files): (Vec<_>, Vec<_>) = files
            .into_iter()
            .partition(|file| source.is_linked_out(file));
        if !linked.is_empty() {
            left.push(format!("not copied, a link: {}", linked.join(", ")));
        }
        let (files, gone): (Vec<_>, Vec<_>) = (files.into_iter())
            .map(|file| (source.resolve(&file), file))
            .partition(|(path, _)| path.is_file());
        let lost = !gone.is_empty();
        if lost {
            let gone: Vec<_> = gone.into_iter().map(|(_, file)| file).collect();
            left.push(format!("could not find {}", gone.join(", ")));
        }
        let paste = Paste {
            clips,
            at,
            left,
            lost,
        };
        let (paths, names): (Vec<_>, Vec<_>) = files.into_iter().unzip();
        let first = self.backstage.arrivals.expect_for(node, paste, names);
        for (number, path) in (first..).zip(paths) {
            self.take_answer(FileAsk::Timeline(number), path);
        }
    }

    /// Put these down with each file under the name it came by, as one step. A clip whose file
    /// did not come is left out.
    pub(super) fn put_pasted_down(&mut self, node: NodeId, paste: Paste, files: &Files) {
        let Paste {
            mut clips,
            at,
            left,
            lost,
        } = paste;
        clips.keep(|clip| match clip.source.asset_mut() {
            None => true,
            Some(file) => files.get(file).map(|name| name.clone_into(file)).is_some(),
        });
        let came: BTreeSet<&String> = files.values().collect();
        let came: Vec<&String> = came.into_iter().collect();
        let said: Vec<String> = pasted_with(&came).into_iter().chain(left).collect();
        let timeline = self.doc.graph().get(node).and_then(|n| n.timeline());
        let Some(timeline) = timeline else {
            return;
        };
        if clips.is_empty() {
            self.fail(format!("nothing pasted: {}", said.join("; ")));
            return;
        }
        let desk = self.desks.get(&node);
        let mut along = desk.and_then(|desk| desk.along(self.doc.graph(), node));
        let (changes, ids) = ripple::pasting(timeline, &clips, at, along.as_mut());
        let ids: BTreeSet<ClipId> = ids.into_iter().collect();
        let (fps, end) = (timeline.fps, end_of(&changes, &ids).unwrap_or(at));
        let edit = Edit::new("Paste clips", changes).along(along);
        let stays = not_rippling(timeline, &edit);
        if let Err(e) = self.apply(Command::EditTimeline { node, edit }) {
            self.fail(format!("not pasted: {e}"));
            return;
        }
        if let Some(stays) = stays {
            self.say(stays);
        }
        let was = self.link.snapshot().heads.get(&node).map(|head| head.at);
        let desk = self.desks.entry(node).or_default();
        desk.selected = ids;
        desk.head_to(was.unwrap_or_default(), end);
        self.timeline_transport(node, crate::transport::Command::Seek(fps.seconds(end)));
        if lost {
            self.fail(said.join("; "));
        } else if !said.is_empty() {
            self.media.set_status(said.join("; "));
        }
    }
}
