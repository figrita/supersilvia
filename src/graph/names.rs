// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a timeline and the patches call each other: a clip by what it plays, an Output by its
//! workspace, and a tag in a patch by the row or the clips it is of.

use super::{Graph, NodeId, WorkspaceId};
use crate::timeline::tag::{Gives, Of};
use crate::timeline::{Row, RowKind, Source, Timeline};
use std::path::Path;

/// What a tag says of what is at its other end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagName {
    /// *No clip* where every clip it is of is gone.
    pub name: String,
    pub gone: bool,
}

impl Graph {
    /// What a clip of this is called: its file, its patch or its first words.
    pub fn source_name(&self, source: &Source) -> String {
        match source {
            Source::Video(file) | Source::Picture(file) | Source::Sound(file) => {
                let name = Path::new(file).file_name();
                name.map_or_else(|| file.clone(), |name| name.to_string_lossy().into())
            }
            Source::Output(patch) | Source::Heard(patch) => {
                (self.patch_name(*patch)).unwrap_or_else(|| "a patch".to_owned())
            }
            Source::Text(words) => words.name(),
        }
    }

    /// What is on a row of a timeline, in short: its first clip, and how many more there are.
    pub fn names_on(&self, row: &Row) -> String {
        match &row.clips[..] {
            [] => "empty".to_owned(),
            [only] => self.source_name(&only.source),
            [first, rest @ ..] => format!("{} +{}", self.source_name(&first.source), rest.len()),
        }
    }

    /// The Outputs that show this workspace in a clip ([`Graph::patch_of`]), first made first, and
    /// what each is called there: the workspace's name, counted from the second one on.
    pub fn patches_on(&self, on: WorkspaceId) -> impl Iterator<Item = (NodeId, String)> {
        let name = self.workspace(on).map_or("", |w| &w.name);
        let nodes = self.on_workspace(on).map(|(id, _)| id);
        let is_seen = |id: &NodeId| matches!(self.clip_of(*id), Some(Source::Output(_)));
        let patches = nodes.filter(move |id| is_seen(id) && self.patch_of(*id) == Some(on));
        (1..).zip(patches).map(move |(nth, id)| match nth {
            1 => (id, name.to_owned()),
            _ => (id, format!("{name} · {nth}")),
        })
    }

    /// The nodes on this workspace that a clip can be the sound of, and what each is called there: a
    /// Tape by its file, and a Sound Out by the workspace, as an Output is.
    pub fn sounds_on(&self, on: WorkspaceId) -> impl Iterator<Item = (NodeId, String)> {
        let name = self.workspace(on).map_or("", |w| &w.name);
        let mut outs = 0;
        let nodes = self.on_workspace(on);
        let heard = nodes.filter(move |(id, _)| {
            matches!(self.clip_of(*id), Some(Source::Heard(_))) && self.patch_of(*id) == Some(on)
        });
        heard.map(move |(id, node)| {
            if node.def.slug == crate::nodes::sound::tape::DEF.slug {
                let file = Path::new(node.option("file")).file_name();
                let label = node.def.label.to_owned();
                return (id, file.map_or(label, |file| file.to_string_lossy().into()));
            }
            outs += 1;
            match outs {
                1 => (id, name.to_owned()),
                _ => (id, format!("{name} · {outs}")),
            }
        })
    }

    /// What a node that is a patch is called where a clip is it.
    pub fn patch_name(&self, patch: NodeId) -> Option<String> {
        let on = self.patch_of(patch)?;
        let mut patches = self.patches_on(on).chain(self.sounds_on(on));
        patches.find_map(|(id, name)| (id == patch).then_some(name))
    }

    /// What a row that is a node, or a tag, is called in the patches: the row's name, or what
    /// [`Self::name_of`] says of it, as a `sound` or not. `None` for any other node.
    pub fn tag_name(&self, id: NodeId, sound: bool) -> Option<TagName> {
        let (_, timeline) = self.timeline_of(id)?;
        let node = self.get(id)?;
        if let Some(name) = node.row_name() {
            let (name, gone) = (name.to_owned(), false);
            return Some(TagName { name, gone });
        }
        if let Some(row) = node.records() {
            return self.name_of(timeline, &Of::Row(row), true);
        }
        if node.tag() == Some(&Of::All) {
            let on = node.workspaces.iter().find_map(|on| self.workspace(*on))?;
            let (name, gone) = (on.name.clone(), false);
            return Some(TagName { name, gone });
        }
        self.name_of(timeline, node.tag()?, sound)
    }

    /// What an Output is drawn from of the timelines' pictures, in short: what the first tag of them is
    /// called, and how many more there are. One that is not of the timeline `here` says whose it is.
    /// `None` where it is drawn from none.
    pub fn fed_by(&self, output: NodeId, here: NodeId) -> Option<String> {
        let tags = self.tags_into(output).into_iter();
        let mut names = tags.filter_map(|id| {
            let (timeline, held) = self.timeline_of(id)?;
            let node = self.get(id)?;
            let of = node.tag()?;
            if of.gives(held)? != Gives::Picture {
                return None;
            }
            let name = self.tag_name(id, false)?.name;
            if timeline == here || *of == Of::All {
                return Some(name);
            }
            let on = node.workspaces.iter().find_map(|on| self.workspace(*on))?;
            Some(format!("{name} on {}", on.name))
        });
        let first = names.next()?;
        Some(match names.count() {
            0 => first,
            more => format!("{first} +{more}"),
        })
    }

    /// What a tag of this on a timeline is called, there or not: the row's name, or that of the
    /// first clip it is of that the timeline has, and how many more there are. One of sounds says
    /// that it is their volume unless it is the `sound` itself, one of what captions say that it is their text, one of what is under a
    /// row is *Under Picture 3*, and one of all of it is as [`Self::tag_name`] has it, the name of its workspace.
    pub fn name_of(&self, timeline: &Timeline, of: &Of, sound: bool) -> Option<TagName> {
        let is = |name| TagName { name, gone: false };
        let heard = |name, kind| match kind {
            RowKind::Sound if !sound => format!("{name} · Volume"),
            _ => name,
        };
        let clips = match of {
            Of::Row(row) => {
                let kind = timeline.row(*row)?.kind;
                return Some(is(heard(timeline.row_name(*row), kind)));
            }
            Of::Words(row) => {
                let name = timeline.row(*row).map(|row| timeline.row_name(row.id))?;
                return Some(is(format!("{name} · Text")));
            }
            Of::Clips(clips) => clips,
            Of::Under(row) => {
                let name = timeline.row(*row).map(|row| timeline.row_name(row.id))?;
                return Some(is(format!("Under {name}")));
            }
            Of::All => return Some(is("Timeline".to_owned())),
        };
        let mut clips = clips.iter().filter_map(|id| timeline.find(*id));
        let Some((row, clip)) = clips.next() else {
            let (name, gone) = ("No clip".to_owned(), true);
            return Some(TagName { name, gone });
        };
        let name = heard(self.source_name(&clip.source), row.kind);
        Some(is(match clips.count() {
            0 => name,
            more => format!("{name} +{more}"),
        }))
    }
}
