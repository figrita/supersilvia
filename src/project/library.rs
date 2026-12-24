// SPDX-License-Identifier: AGPL-3.0-or-later

//! The project's files as the project tab lists them: what is in `assets/`, what the project
//! has made, what each one is, and giving one another name.
//!
//! **A file's name is what everything names it by**, so a rename is the file and every mention
//! of it: the files the last save and the last autosave wrote, the Main Input here, and the
//! graph and its undo history in `App`. None of it is an edit, so a project saved before a
//! rename is saved after it.

use super::copying::Landing;
use super::{
    ASSETS, AUTOSAVE, AssetInfo, AssetPaths, MANIFEST, Project, WORKSPACES, asset_users, file_name,
    folded, is_painting_name, names_in, reference, write_synced,
};
use crate::folder;
use crate::graph::Graph;
use crate::video::look::Kind;
use std::path::{Path, PathBuf};

/// Where an Output's renders, its recordings and its Snaps go in a project.
pub const RENDERS: &str = "renders";
pub const RECORDINGS: &str = "recordings";
pub const SNAPS: &str = "snaps";

impl AssetInfo {
    /// Whether the project made this one: a render, a recording or a Snap.
    pub fn is_made(&self) -> bool {
        !self.reference.starts_with(ASSETS)
    }

    /// What it is, a sequence being its pictures.
    pub fn kind(&self) -> Kind {
        if self.frames > 0 {
            Kind::Picture
        } else {
            Kind::of(&self.name)
        }
    }
}

impl AssetPaths {
    /// Where one of the project's files is, an asset's or one it made.
    pub fn file(&self, reference: &str) -> PathBuf {
        let made = [RENDERS, RECORDINGS, SNAPS].into_iter().any(|dir| {
            reference
                .strip_prefix(dir)
                .and_then(|r| r.strip_prefix('/'))
                .is_some_and(|name| folder::names_one_in(&self.root.join(dir), name))
        });
        if made {
            self.root.join(reference)
        } else {
            super::resolve_in(&self.root, &self.strangers, reference)
        }
    }

    /// The file to look at for one of them: itself, or the first picture of a sequence.
    pub fn face(&self, info: &AssetInfo) -> PathBuf {
        let path = self.file(&info.reference);
        if info.frames == 0 {
            return path;
        }
        let first = names_in(&path).into_iter().filter(|n| is_frame(n)).min();
        first.map_or_else(|| path.clone(), |name| path.join(name))
    }

    /// Every file the project has made that is whole, newest first: its renders, its recordings
    /// and its Snaps. A sequence of pictures is one, its folder's.
    pub fn made(&self) -> Vec<AssetInfo> {
        let mut out: Vec<AssetInfo> = [RENDERS, RECORDINGS, SNAPS]
            .into_iter()
            .filter(|dir| folder::own(&self.root.join(dir)).is_ok())
            .flat_map(|dir| {
                std::fs::read_dir(self.root.join(dir))
                    .into_iter()
                    .flatten()
                    .filter_map(Result::ok)
                    .filter_map(move |entry| made_of(dir, &entry.path()))
            })
            .collect();
        out.sort_by(|a, b| b.modified.cmp(&a.modified).then(a.name.cmp(&b.name)));
        out
    }
}

fn is_frame(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
}

/// One entry of a folder the project makes things in, where it is a whole one.
fn made_of(dir: &str, path: &Path) -> Option<AssetInfo> {
    let name = file_name(path);
    let unfinished = name.contains(&format!(".{}", crate::video::encode::UNFINISHED));
    if name.starts_with('.') || unfinished {
        return None;
    }
    let it = std::fs::symlink_metadata(path).ok()?;
    let (size, frames) = if it.is_dir() {
        let frames: Vec<u64> = std::fs::read_dir(path)
            .ok()?
            .filter_map(Result::ok)
            .filter(|e| is_frame(&e.file_name().to_string_lossy()))
            .filter_map(|e| Some(e.metadata().ok()?.len()))
            .collect();
        if frames.is_empty() {
            return None;
        }
        (frames.iter().sum(), frames.len())
    } else if it.is_file() && Kind::of(&name) != Kind::Other {
        (it.len(), 0)
    } else {
        return None;
    };
    Some(AssetInfo {
        reference: format!("{dir}/{name}"),
        name,
        size,
        modified: it.modified().ok(),
        frames,
    })
}

/// `name` with another stem and its own ending, or why a file cannot be called that.
fn renamed(dir: &Path, name: &str, stem: &str) -> Result<String, String> {
    let stem = stem.trim();
    let to = match name.rsplit_once('.') {
        // A folder's name is all stem.
        Some((old, ending)) if !old.is_empty() && !dir.join(name).is_dir() => {
            format!("{stem}.{ending}")
        }
        _ => stem.to_string(),
    };
    if stem.is_empty() || to.starts_with('.') || !folder::is_plain(&to) {
        return Err(format!("a file cannot be called {to}"));
    }
    if to != name
        && names_in(dir)
            .iter()
            .any(|n| n != name && folded(n) == folded(&to))
        || Landing::is_kept(&dir.join(&to))
    {
        return Err(format!("{to} is already there"));
    }
    Ok(to)
}

impl Project {
    /// Whether the Main Input plays this file.
    pub fn main_input_uses(&self, reference: &str) -> bool {
        self.main_input.assets().any(|asset| asset == reference)
    }

    /// Call an asset `stem`, keeping its ending, wherever this project's own files and its Main
    /// Input name it, and return the reference that names it now. What was made from it is kept.
    ///
    /// # Errors
    /// The name is taken or is no file's, the file is not one of this project's assets or is a
    /// painting a node owns, or the disk refused. It then has the name it had.
    pub fn rename_asset(&mut self, from: &str, stem: &str) -> Result<String, String> {
        if is_painting_name(from) {
            return Err(format!("{from} is a painting, which its node names"));
        }
        let dir = self.root.join(ASSETS);
        let name = from
            .strip_prefix(ASSETS)
            .and_then(|r| r.strip_prefix('/'))
            .filter(|name| folder::names_one_in(&dir, name))
            .ok_or_else(|| format!("{from} is not one of this project's assets"))?;
        folder::own(&dir).map_err(|e| e.to_string())?;
        let new = renamed(&dir, name, stem)?;
        if new == name {
            return Ok(from.to_string());
        }
        let to = reference(&new);
        let (old, path) = (dir.join(name), dir.join(&new));

        // Both names until every file says the new one, so a crash part way leaves nothing
        // naming a file that is not there. Where the disk has no second names, the one moves.
        let both = std::fs::hard_link(&old, &path).is_ok();
        if !both {
            std::fs::rename(&old, &path).map_err(|e| format!("{from}: {e}"))?;
        }
        let done = self.repoint_files(from, &to).and_then(|()| {
            if both {
                std::fs::remove_file(&old)
            } else {
                Ok(())
            }
        });
        if let Err(e) = done {
            let _ = self.repoint_files(&to, from);
            let _ = if both {
                std::fs::remove_file(&path)
            } else {
                std::fs::rename(&path, &old)
            };
            return Err(format!("{from} was not renamed: {e}"));
        }
        self.main_input.repoint(from, &to);
        if folder::own(&self.cache_dir()).is_ok() {
            crate::video::clip::rekey(&self.cache_dir(), &old, &path);
        }
        Ok(to)
    }

    /// Every file the last save and the last autosave wrote that may name an asset.
    fn written(&self) -> Vec<PathBuf> {
        let is_workspace = |name: &String| {
            let ending = Path::new(name).extension();
            ending.is_some_and(|e| e == crate::workspace::EXTENSION)
        };
        let files = [self.root.clone(), self.root.join(AUTOSAVE)].map(|root| {
            let workspaces = root.join(WORKSPACES);
            let names = names_in(&workspaces).into_iter().filter(is_workspace);
            let files = names.map(|n| workspaces.join(n)).collect::<Vec<_>>();
            files.into_iter().chain([root.join(MANIFEST)])
        });
        let files = files.into_iter().flatten();
        files.filter(|p| folder::is_held(&self.root, p)).collect()
    }

    /// Whether any of those names this asset. One that cannot be read may.
    pub(super) fn names(&self, reference: &str) -> bool {
        let Ok(quoted) = serde_json::to_string(reference) else {
            return true;
        };
        let names = |path: &PathBuf| {
            std::fs::read_to_string(path).map_or(true, |text| text.contains(&quoted))
        };
        self.written().iter().any(names)
    }

    /// Say `to` for `from` in every file the last save and the last autosave wrote. Each keeps
    /// the time it was written, which is how an autosave newer than the save is told.
    ///
    /// # Errors
    /// One could not be read or written.
    pub fn repoint_files(&self, from: &str, to: &str) -> std::io::Result<()> {
        let quoted = |text: &str| serde_json::to_string(text).map_err(std::io::Error::other);
        let (from, to) = (quoted(from)?, quoted(to)?);
        for path in self.written() {
            let text = std::fs::read_to_string(&path)?;
            if !text.contains(&from) {
                continue;
            }
            let written = std::fs::metadata(&path)?.modified()?;
            let staged = path.with_extension("renaming");
            write_synced(&staged, &text.replace(&from, &to))
                .and_then(|()| std::fs::File::options().write(true).open(&staged))
                .and_then(|file| file.set_modified(written))
                .and_then(|()| crate::platform::dirs::replace(&staged, &path))
                .inspect_err(|_| {
                    let _ = std::fs::remove_file(&staged);
                })?;
        }
        Ok(())
    }

    /// Call something the project made `stem`, keeping its ending. Nothing names one, so it is
    /// the file alone.
    ///
    /// # Errors
    /// The name is taken or is no file's, or the disk refused.
    pub fn rename_made(&self, from: &str, stem: &str) -> Result<String, String> {
        let path = self.asset_paths().file(from);
        let (Some(dir), Some((folder, name))) = (path.parent(), from.split_once('/')) else {
            return Err(format!("{from} is not one of this project's files"));
        };
        let new = renamed(dir, name, stem)?;
        std::fs::rename(&path, dir.join(&new)).map_err(|e| format!("{from}: {e}"))?;
        Ok(format!("{folder}/{new}"))
    }

    /// Delete something the project made, and what was derived from it.
    ///
    /// # Errors
    /// It is not one, or the disk refused.
    pub fn remove_made(&self, reference: &str) -> Result<(), String> {
        let paths = self.asset_paths();
        let Some(info) = paths.made().into_iter().find(|m| m.reference == reference) else {
            return Err(format!("{reference} is not there"));
        };
        let path = paths.file(reference);
        let derived = crate::video::clip::cache_entries(&self.cache_dir(), &paths.face(&info));
        if info.frames > 0 {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        }
        .map_err(|e| format!("{reference}: {e}"))?;
        if folder::own(&self.cache_dir()).is_ok() {
            for entry in derived {
                let _ = std::fs::remove_file(entry);
            }
        }
        Ok(())
    }
}

/// Point every option and every clip in the graph that names the asset `from` at `to`. False
/// where none does.
pub fn repoint(graph: &mut Graph, from: &str, to: &str) -> bool {
    let users = asset_users(graph).remove(from).unwrap_or_default();
    let mut any = false;
    for (id, _) in users {
        if let Some(node) = graph.get_mut(id) {
            any |= repoint_node(node, from, to);
        }
    }
    any
}

/// The same for one node.
pub fn repoint_node(node: &mut crate::graph::Node, from: &str, to: &str) -> bool {
    let mut any = false;
    for option in node.def.options.iter().filter(|o| o.is_asset()) {
        if let Some(value) = node.options.get_mut(option.key)
            && value == from
        {
            to.clone_into(value);
            any = true;
        }
    }
    for value in node.values.values_mut() {
        if let crate::graph::Value::Timeline(timeline) = value
            && timeline.assets().contains(from)
        {
            any |= std::sync::Arc::make_mut(timeline).repoint(|source| {
                let mut source = source.clone();
                let file = source.asset_mut().filter(|file| *file == from)?;
                to.clone_into(file);
                Some(source)
            });
        }
    }
    any
}
