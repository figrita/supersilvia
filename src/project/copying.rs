// SPDX-License-Identifier: AGPL-3.0-or-later

//! Media on its way into the project's `assets/` or out of it, and a workspace on its way out.
//!
//! **What is big is copied on a thread** ([`BIG`]), since a file is read whole before it is
//! copied, to tell whether its content is there already. What an import and an export are is
//! worked out from the graph first, and holds none of it: [`Coming`] is one file an import
//! brings, under the name kept for it, and [`Going`] is a whole export but for the writing.
//!
//! **A copy is under a name of its own until it is whole**, and an export's are given theirs
//! together, its workspace file last. So one cut short, by a full disk or by a quit
//! ([`Copies::stop`]), leaves nothing.

use super::{
    ASSETS, AssetPaths, ExportError, ExportReport, Project, WORKSPACES, carry_media, file_name,
    fingerprint, names_in, painting_held, painting_path, reference, thumbnail_name,
    unique_file_name, write_painting,
};
use crate::folder;
use crate::workspace::{self, LoadError, WorkspaceFile};
use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

/// How many bytes are copied on a thread: fewer are read and written within a frame or two.
pub const BIG: u64 = 16 << 20;

/// What a file being copied ends in, behind a dot, until it is whole.
const PART: &str = ".part";

/// How long a part is left alone before it is taken for one nobody will finish. The first file of
/// an export waits as long as the rest of them take.
const LEFT: Duration = Duration::from_hours(1);

/// Whether a name in `assets/` is a copy still being written.
pub(super) fn is_part(name: &str) -> bool {
    name.starts_with('.') && name.ends_with(PART)
}

/// The names files being copied into some folder will have.
static LANDING: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// A name kept for one copy until it is there, so a second file of that name, imported while a
/// big one is still copying, takes another.
#[derive(Debug)]
pub(super) struct Landing {
    path: PathBuf,
    name: String,
}

impl Landing {
    pub(super) fn take(dir: &Path, name: &str) -> Arc<Self> {
        let mut landing = LANDING.lock().unwrap_or_else(PoisonError::into_inner);
        let name = unique_asset_name(dir, name, &landing);
        let path = dir.join(&name);
        landing.insert(path.clone());
        Arc::new(Self { path, name })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }

    /// Whether a file being copied will have this path.
    pub(super) fn is_kept(path: &Path) -> bool {
        let landing = LANDING.lock().unwrap_or_else(PoisonError::into_inner);
        landing.contains(path)
    }
}

impl Drop for Landing {
    fn drop(&mut self) {
        let mut landing = LANDING.lock().unwrap_or_else(PoisonError::into_inner);
        landing.remove(&self.path);
    }
}

/// A file name that nothing in the folder, and nothing being copied there, already has.
/// `clip.webm` becomes `clip-2.webm`.
fn unique_asset_name(dir: &Path, name: &str, landing: &BTreeSet<PathBuf>) -> String {
    let mut candidate = name.to_string();
    let mut n = 1;
    // A link to nothing is a name taken: a copy to it would be written where it leads.
    while landing.contains(&dir.join(&candidate))
        || std::fs::symlink_metadata(dir.join(&candidate)).is_ok()
    {
        n += 1;
        candidate = match name.rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() => format!("{stem}-{n}.{ext}"),
            _ => format!("{name}-{n}"),
        };
    }
    candidate
}

/// The copies being written, so that they can be put an end to.
#[derive(Debug, Clone, Default)]
pub struct Copies(Arc<Mutex<Written>>);

#[derive(Debug, Default)]
struct Written {
    parts: BTreeSet<PathBuf>,
    stopped: bool,
}

impl Written {
    fn go_on(&self) -> io::Result<()> {
        if self.stopped {
            return Err(io::Error::other("the copy was stopped"));
        }
        Ok(())
    }
}

/// A file under a name of its own, with the one it is to have. Dropped, it is gone.
struct Part {
    path: PathBuf,
    to: Arc<Landing>,
    copies: Copies,
}

impl Drop for Part {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        self.copies.written().parts.remove(&self.path);
    }
}

impl Copies {
    fn written(&self) -> MutexGuard<'_, Written> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Have `write` make the file that is to be called `to`.
    fn part(
        &self,
        to: Arc<Landing>,
        write: impl FnOnce(&Path) -> io::Result<()>,
    ) -> io::Result<Part> {
        let path = to.path.with_file_name(format!(".{}{PART}", to.name));
        {
            let mut written = self.written();
            written.go_on()?;
            written.parts.insert(path.clone());
        }
        let copies = self.clone();
        let part = Part { path, to, copies };
        folder::clear_the_way(&part.path);
        write(&part.path)?;
        Ok(part)
    }

    /// Copy `source`, to be called `to`.
    fn copy(&self, source: &Path, to: Arc<Landing>) -> io::Result<Part> {
        self.part(to, |path| {
            std::fs::copy(source, path)?;
            // A copy may carry its source's time, and this one says when it came in.
            let file = std::fs::File::options().write(true).open(path)?;
            file.set_modified(SystemTime::now())
        })
    }

    /// Give every one of these its name, in this order, once `first` has been done: all of them
    /// or none.
    fn place(&self, parts: &[Part], first: impl FnOnce()) -> io::Result<()> {
        let written = self.written();
        written.go_on()?;
        first();
        for (n, part) in parts.iter().enumerate() {
            let taken = std::fs::symlink_metadata(&part.to.path).is_ok();
            let placed = if taken {
                let why = format!("{} is there by now", part.to.name);
                Err(io::Error::new(io::ErrorKind::AlreadyExists, why))
            } else {
                crate::platform::dirs::replace(&part.path, &part.to.path)
            };
            if let Err(e) = placed {
                for part in &parts[..n] {
                    let _ = std::fs::remove_file(&part.to.path);
                }
                return Err(e);
            }
        }
        Ok(())
    }

    /// Put an end to every copy: what is written of them goes, and none is written or given its
    /// name after this. For a quit, which stops the threads wherever they are.
    ///
    /// Where the system will not delete a file that is being written, it is left for the project's
    /// next opening ([`Project::clear_parts`]).
    pub fn stop(&self) {
        let mut written = self.written();
        written.stopped = true;
        for part in &written.parts {
            let _ = std::fs::remove_file(part);
        }
    }
}

/// A file on its way into a project under the name kept for it, which what is to play it names
/// already.
#[derive(Debug)]
pub struct Coming {
    source: PathBuf,
    /// The project.
    root: PathBuf,
    kept: Arc<Landing>,
}

impl Coming {
    /// `source`, for the project in the folder `root`, under a name of its own there.
    ///
    /// # Errors
    /// It is not there, or is not an ordinary file.
    pub fn new(root: &Path, source: &Path) -> io::Result<Self> {
        folder::check(source)?;
        let kept = Landing::take(&root.join(ASSETS), &file_name(source));
        Ok(Self {
            source: source.to_path_buf(),
            root: root.to_path_buf(),
            kept,
        })
    }

    /// What it is called where it comes from.
    pub fn name(&self) -> String {
        file_name(&self.source)
    }

    /// The folder of the project it is for.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The reference it will have.
    pub fn reference(&self) -> String {
        reference(&self.kept.name)
    }

    /// Copy it in, and hand back the reference it has: another than the one kept for it where the
    /// project has the same content already.
    ///
    /// # Errors
    /// It could not be read or copied, or the copies were stopped.
    pub fn bring(&self, copies: &Copies) -> io::Result<String> {
        let kept = Some(Arc::clone(&self.kept));
        Project::new(self.root.clone()).copy_in(&self.source, kept, copies)
    }

    /// Whether the project's own files name it.
    pub fn is_kept(&self) -> bool {
        Project::new(self.root.clone()).names(&self.reference())
    }

    /// What it was for is in a project that is no longer on screen. The file stays where that
    /// project's own files name it, under the reference it has now, and goes where none does.
    pub fn settle(&self, now: &str) {
        let project = Project::new(self.root.clone());
        let kept = self.reference();
        if self.is_kept() {
            if now != kept
                && let Err(e) = project.repoint_files(&kept, now)
            {
                log::warn!("{kept} is {now} in {}: {e}", self.root.display());
            }
        } else if now == kept {
            let _ = std::fs::remove_file(project.resolve(&kept));
        }
    }
}

impl Project {
    /// Whether this many bytes of media come in on a thread ([`BIG`]), each file a [`Coming`]:
    /// not into an `assets/` that nothing is written to.
    pub fn brings_behind(&self, much: u64) -> bool {
        much >= BIG && folder::own(&self.root.join(ASSETS)).is_ok()
    }

    /// Copy a file into `assets/`, under the name `kept` for it or one of its own, unless its
    /// content is there already. See [`Project::import_asset`].
    pub(super) fn copy_in(
        &self,
        source: &Path,
        kept: Option<Arc<Landing>>,
        copies: &Copies,
    ) -> io::Result<String> {
        let dir = self.root.join(ASSETS);
        folder::check(source)?;
        folder::own(&dir)?;
        let size = std::fs::metadata(source)?.len();
        let print = fingerprint(source)?;
        if let Some(existing) = self.same_content(&dir, size, print) {
            return Ok(reference(&existing));
        }
        std::fs::create_dir_all(&dir)?;
        let to = kept.unwrap_or_else(|| Landing::take(&dir, &file_name(source)));
        let part = copies.copy(source, to)?;
        copies.place(std::slice::from_ref(&part), || ())?;
        Ok(reference(&part.to.name))
    }

    /// Delete what copies into `assets/` left that were never finished: the app was killed, or
    /// the system would not delete them as it quit.
    pub fn clear_parts(&self) {
        let dir = self.root.join(ASSETS);
        if folder::own(&dir).is_err() {
            return;
        }
        for name in names_in(&dir).into_iter().filter(|name| is_part(name)) {
            let path = dir.join(name);
            let written = std::fs::symlink_metadata(&path).and_then(|m| m.modified());
            let age = written.ok().and_then(|at| at.elapsed().ok());
            if age.is_some_and(|age| age > LEFT) {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// A workspace on its way out of the project: what [`Project::export_workspace`] writes, and what
/// stays behind.
#[derive(Debug)]
pub struct Going {
    pub(super) file: WorkspaceFile,
    pub(super) report: ExportReport,
    pub(super) from: AssetPaths,
    /// Its picture, where it has one.
    pub(super) picture: Option<PathBuf>,
}

impl Going {
    /// What the workspace is called.
    pub fn name(&self) -> &str {
        &self.file.name
    }

    /// How many bytes of media go with it.
    pub fn size(&self) -> u64 {
        let (_, named) = carry_media(&mut self.file.clone(), |_| None);
        let files = named.iter().filter_map(|file| self.from.own_asset(file));
        files
            .filter_map(|f| f.metadata().ok())
            .map(|m| m.len())
            .sum()
    }

    /// Write it into the folder `dest`: everything beside its place first, and then all of it
    /// under its names.
    ///
    /// # Errors
    /// The files could not be written, or the copies were stopped. Nothing of them is there.
    pub fn write(mut self, dest: &Path, copies: &Copies) -> Result<ExportReport, ExportError> {
        // Into a project's own folders where the destination is one, and into the folder itself
        // where it is not. `assets/` is beside the file either way: in a project that is the
        // project's own, and in a plain folder it is what makes the exported `assets/<name>`
        // resolve.
        let dir = if Project::is_project(dest) {
            dest.join(WORKSPACES)
        } else {
            dest.to_path_buf()
        };
        let assets = dest.join(ASSETS);
        let made: Vec<&PathBuf> = [&assets, &dir]
            .into_iter()
            .filter(|d| !d.exists())
            .collect();
        let written = self.write_into(&dir, &assets, copies);
        if written.is_err() {
            for folder in made {
                // Only one with nothing in it goes.
                let _ = std::fs::remove_dir(folder);
            }
        }
        written.map_err(ExportError::File)?;
        Ok(self.report)
    }

    fn write_into(&mut self, dir: &Path, assets: &Path, copies: &Copies) -> Result<(), LoadError> {
        folder::own(dir)
            .and_then(|()| std::fs::create_dir_all(dir))
            .map_err(LoadError::Io)?;
        let (mut out, mut failed) = (Out::new(assets, copies), None);
        let from = &self.from;
        let (copied, missing) = carry_media(&mut self.file, |file| {
            let source = from.own_asset(file).filter(|_| failed.is_none())?;
            out.take(&source).unwrap_or_else(|e| {
                failed = Some(e);
                None
            })
        });
        if let Some(e) = failed {
            return Err(LoadError::Io(e));
        }
        (self.report.assets, self.report.missing) = (copied, missing);

        let name = unique_file_name(&self.file.name, &names_in(dir));
        let text = workspace::to_text(&self.file)?;
        let mut parts = out.parts;
        let file = Landing::take(dir, &name);
        let (name, path) = (file.name.clone(), file.path.clone());
        let file = copies.part(file, |path| std::fs::write(path, text));
        parts.push(file.map_err(LoadError::Io)?);
        let placed = copies.place(&parts, || self.write_paintings(assets));
        placed.map_err(LoadError::Io)?;
        self.report.assets.sort();
        self.report.assets.dedup();

        // The picture travels beside the file, so the card in the other project has one before
        // that project has ever rendered this workspace.
        if let Some(from) = &self.picture {
            let to = dir.join(thumbnail_name(&name));
            folder::clear_the_way(&to);
            let _ = std::fs::copy(from, to);
        }
        self.report.file = path;
        Ok(())
    }

    /// The paintings, written as the project's own save writes them, so the file's
    /// `assets/painting-<print>.png` names a picture wherever the folder ends up.
    fn write_paintings(&mut self, assets: &Path) {
        for node in self.file.every_node() {
            for painting in node.values.values().filter_map(|v| v.painting()) {
                let reference = painting.file().to_string();
                let written = if painting.is_read() {
                    write_painting(painting, assets)
                } else {
                    // Still a name: its file, under the same name, since the name is what the
                    // exported file says.
                    match (
                        painting_held(&self.from.root.join(ASSETS), &reference),
                        painting_path(assets, &reference),
                    ) {
                        (Some(from), Some(to)) => folder::own(assets)
                            .and_then(|()| std::fs::create_dir_all(assets))
                            .and_then(|()| {
                                folder::clear_the_way(&to);
                                std::fs::copy(from, to)
                            })
                            .map(|_| ()),
                        _ => Err(io::ErrorKind::InvalidInput.into()),
                    }
                };
                match written {
                    Ok(()) => self.report.assets.push(reference),
                    Err(_) => self.report.missing.push(reference),
                }
            }
        }
    }
}

/// The media of an export, copied beside where it goes.
struct Out<'a> {
    assets: &'a Path,
    copies: &'a Copies,
    parts: Vec<Part>,
    /// The size and the content of each.
    prints: Vec<(u64, u64)>,
}

impl<'a> Out<'a> {
    fn new(assets: &'a Path, copies: &'a Copies) -> Self {
        Self {
            assets,
            copies,
            parts: Vec::new(),
            prints: Vec::new(),
        }
    }

    /// Copy one file, and hand back the reference it will have. The same content already there
    /// under any name is that asset, and a name already taken by something else gets a numeric
    /// suffix: the same two rules [`Project::import_asset`] follows, because an export is an
    /// import in the other direction. `None` for a file that cannot be read.
    fn take(&mut self, source: &Path) -> io::Result<Option<String>> {
        folder::own(self.assets)?;
        let size = source.metadata().map(|m| m.len());
        let (Ok(size), Ok(print)) = (size, fingerprint(source)) else {
            return Ok(None);
        };
        if let Some(n) = self.prints.iter().position(|p| *p == (size, print)) {
            return Ok(Some(reference(&self.parts[n].to.name)));
        }
        for name in names_in(self.assets).into_iter().filter(|n| !is_part(n)) {
            let path = self.assets.join(&name);
            if path
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() == size)
                && fingerprint(&path).is_ok_and(|p| p == print)
            {
                return Ok(Some(reference(&name)));
            }
        }
        std::fs::create_dir_all(self.assets)?;
        let to = Landing::take(self.assets, &file_name(source));
        let part = self.copies.copy(source, to)?;
        let name = reference(&part.to.name);
        self.parts.push(part);
        self.prints.push((size, print));
        Ok(Some(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ssv-copying-{}-{name}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn within(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = names_in(dir).into_iter().collect();
        names.sort();
        names
    }

    /// Two files, copied for `to` and not yet under their names.
    fn two(dir: &Path, to: &Path, copies: &Copies) -> Vec<Part> {
        std::fs::create_dir_all(to).unwrap();
        let copied = ["a.png", "b.png"].map(|name| {
            let source = dir.join(name);
            std::fs::write(&source, name).unwrap();
            copies.copy(&source, Landing::take(to, name)).unwrap()
        });
        copied.into()
    }

    /// **All of them have their names or none has**, and one there by now is not written over.
    #[test]
    fn copies_have_their_names_together() {
        let dir = dir("together");
        let (to, copies) = (dir.join("to"), Copies::default());
        let parts = two(&dir, &to, &copies);
        assert_eq!(within(&to), [".a.png.part", ".b.png.part"]);
        std::fs::write(to.join("b.png"), "mine").unwrap();
        let placed = copies.place(&parts, || ());
        assert_eq!(placed.unwrap_err().to_string(), "b.png is there by now");
        drop(parts);
        assert_eq!(within(&to), ["b.png"]);
        assert_eq!(std::fs::read(to.join("b.png")).unwrap(), b"mine");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// **A quit leaves nothing**: what is copied and has no name yet goes, and neither it nor
    /// anything after it is given one.
    #[test]
    fn a_stop_leaves_nothing() {
        let dir = dir("stop");
        let (to, copies) = (dir.join("to"), Copies::default());
        let parts = two(&dir, &to, &copies);
        copies.stop();
        assert!(within(&to).is_empty());
        assert!(copies.place(&parts, || panic!("nothing goes on")).is_err());
        let late = copies.copy(&dir.join("a.png"), Landing::take(&to, "late.png"));
        assert!(late.is_err());
        assert!(within(&to).is_empty());

        let project = Project::new(dir.join("project"));
        assert!(project.copy_in(&dir.join("a.png"), None, &copies).is_err());
        assert!(within(&project.root().join(ASSETS)).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// What a killed app left is cleared once nobody can be at it any more, and nothing else is.
    #[test]
    fn a_part_nobody_finishes_is_cleared() {
        let dir = dir("cleared");
        let project = Project::new(dir.clone());
        let assets = dir.join(ASSETS);
        std::fs::create_dir_all(&assets).unwrap();
        let old = SystemTime::now() - LEFT - Duration::from_secs(1);
        for (name, at) in [
            (".old.mov.part", old),
            (".new.mov.part", SystemTime::now()),
            ("old.mov", old),
            (".hidden", old),
        ] {
            let file = std::fs::File::create(assets.join(name)).unwrap();
            file.set_modified(at).unwrap();
        }
        project.clear_parts();
        assert_eq!(within(&assets), [".hidden", ".new.mov.part", "old.mov"]);
        std::fs::remove_dir_all(&dir).ok();
    }
}
