// SPDX-License-Identifier: AGPL-3.0-or-later

//! Big files on their way, off the frame: into the project for whatever asked for them, in with a
//! workspace, and out with one.
//!
//! **One thing at a time, in the order it was asked for**, with a line on the status bar saying
//! which. What a small one does at once is done when it lands.
//!
//! **An imported workspace is there before its media**, and so are nodes pasted from another
//! project. Each names its files as they will be called, and the project says which of them are on
//! their way ([`Project::set_coming`]), so nothing opens one before it is whole and a clip of it is
//! being prepared rather than missing. Where another project is opened meanwhile, the files the last
//! one's own save names go on into it and the rest do not.

use super::App;
use super::files::{FileAsk, name_of};
use crate::project::copying::{BIG, Coming, Copies, Going};
use crate::project::{self, ExportReport, Project};
use std::collections::{BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// Everything being copied, and waiting to be.
#[derive(Default)]
pub(super) struct Imports {
    now: Option<(Work, Receiver<Result<Done, String>>)>,
    waiting: VecDeque<Work>,
    pub(super) copies: Copies,
}

enum Work {
    /// A file from outside, and what is to be done with it in the project in this folder.
    Ask {
        ask: FileAsk,
        path: PathBuf,
        root: PathBuf,
    },
    /// A file of a workspace that has been imported or of nodes pasted, and what is said once it
    /// is here, on the last one.
    Media {
        coming: Arc<Coming>,
        said: Option<String>,
    },
    /// A workspace of the project in the folder `root`, until it is handed to the thread.
    Export {
        going: Option<Box<Going>>,
        name: String,
        to: PathBuf,
        root: PathBuf,
    },
}

enum Done {
    /// A file is in the project, under this reference.
    In(String),
    Out(Box<ExportReport>),
}

impl Work {
    /// What the status line says of it.
    fn doing(&self) -> String {
        match self {
            Self::Ask { path, .. } => format!("importing {}…", name_of(path)),
            Self::Media { coming, .. } => format!("importing {}…", coming.name()),
            Self::Export { name, .. } => format!("exporting {name}…"),
        }
    }

    /// The whole of it, for a thread.
    fn job(&mut self, copies: Copies) -> Box<dyn FnOnce() -> Result<Done, String> + Send> {
        match self {
            Self::Ask { path, root, .. } => {
                let (project, path) = (Project::new(root.clone()), path.clone());
                Box::new(move || here(project.import_asset_with(&path, &copies)))
            }
            Self::Media { coming, .. } => {
                let coming = Arc::clone(coming);
                Box::new(move || here(coming.bring(&copies)))
            }
            Self::Export { going, to, .. } => {
                let (going, to) = (going.take(), to.clone());
                Box::new(move || {
                    let going = going.ok_or("it is written already")?;
                    let written = going.write(&to, &copies).map_err(|e| e.to_string())?;
                    Ok(Done::Out(Box::new(written)))
                })
            }
        }
    }
}

fn here(copied: std::io::Result<String>) -> Result<Done, String> {
    copied.map(Done::In).map_err(|e| e.to_string())
}

impl Imports {
    /// Whether `path` is to be copied on a thread: it is big and not in the project's own
    /// `assets/`.
    pub(super) fn too_big(path: &Path, project: &Project) -> bool {
        path.parent() != Some(&project.root().join(project::ASSETS))
            && std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() >= BIG)
    }

    fn all(&self) -> impl Iterator<Item = &Work> {
        let now = self.now.iter().map(|(work, _)| work);
        now.chain(&self.waiting)
    }

    /// The files of imported workspaces and pasted nodes still to come.
    fn media(&self) -> impl Iterator<Item = &Arc<Coming>> {
        self.all().filter_map(|work| match work {
            Work::Media { coming, .. } => Some(coming),
            Work::Ask { .. } | Work::Export { .. } => None,
        })
    }

    /// Whether anything is being copied, or waits to be.
    pub(super) fn busy(&self) -> bool {
        self.now.is_some()
    }

    /// A file that a workspace here plays already and that is not here yet, by its name.
    pub(super) fn coming(&self) -> Option<String> {
        self.media().next().map(|coming| coming.name())
    }

    /// What is being copied, as a quit has to say it: `clip.mov is being imported`.
    pub(super) fn doing(&self) -> Option<String> {
        let work = self.all().next()?;
        let more = self.all().count() - 1;
        let (what, how) = match work {
            Work::Ask { path, .. } => (name_of(path), "imported"),
            Work::Media { coming, .. } => (coming.name(), "imported"),
            Work::Export { name, .. } => (name.clone(), "exported"),
        };
        Some(match more {
            0 => format!("{what} is being {how}."),
            more => format!("{what} is being {how}, and {more} more to come."),
        })
    }

    /// `project` is about to be replaced: what its own files do not name is not copied into it.
    pub(super) fn leave(&mut self, project: &Project) {
        self.waiting.retain(|work| match work {
            Work::Media { coming, .. } if coming.root() == project.root() => coming.is_kept(),
            _ => true,
        });
    }

    /// One of the files of an import did not come, so the last of them is not to say that all is
    /// well.
    fn hush(&mut self) {
        let last = self.waiting.iter_mut().find_map(|work| match work {
            Work::Media { said, .. } if said.is_some() => Some(said),
            _ => None,
        });
        if let Some(said) = last {
            *said = None;
        }
    }
}

impl App {
    /// Copy a big file into the project for `ask`, which is answered once it is there.
    pub(super) fn copy_for(&mut self, ask: FileAsk, path: PathBuf) {
        let root = self.project.root().to_path_buf();
        self.imports
            .waiting
            .push_back(Work::Ask { ask, path, root });
        self.copy_next();
    }

    /// Copy the media of what is in the project already, and then say `said`. With none to
    /// copy that is said now.
    pub(super) fn fetch(&mut self, coming: Vec<Coming>, said: &str) {
        let last = coming.len();
        self.media.set_status(said);
        for (n, coming) in coming.into_iter().enumerate() {
            let said = (n + 1 == last).then(|| said.to_owned());
            let coming = Arc::new(coming);
            self.imports.waiting.push_back(Work::Media { coming, said });
        }
        self.mark_coming();
        self.copy_next();
    }

    /// Write an export into the folder `to`: now, or on a thread where there is much of it.
    pub(super) fn write_out(&mut self, going: Going, to: &Path) {
        if going.size() < BIG {
            match going.write(to, &self.imports.copies) {
                Ok(report) => self.exported(report),
                Err(e) => self.fail(format!("export failed: {e}")),
            }
            return;
        }
        let work = Work::Export {
            name: going.name().to_owned(),
            going: Some(Box::new(going)),
            to: to.to_path_buf(),
            root: self.project.root().to_path_buf(),
        };
        self.imports.waiting.push_back(work);
        self.copy_next();
    }

    /// Tell the project on screen which of its files are on their way.
    pub(super) fn mark_coming(&mut self) {
        let root = self.project.root();
        let here = self.imports.media().filter(|coming| coming.root() == root);
        let coming: BTreeSet<String> = here.map(|coming| coming.reference()).collect();
        self.project.set_coming(coming);
    }

    /// Start on the next thing waiting, unless one is being copied.
    fn copy_next(&mut self) {
        if self.imports.now.is_some() {
            return;
        }
        let Some(mut work) = self.imports.waiting.pop_front() else {
            return;
        };
        let (tx, done) = channel();
        let job = work.job(self.imports.copies.clone());
        std::thread::spawn(move || {
            let _ = tx.send(job());
        });
        self.media.set_status(work.doing());
        self.imports.now = Some((work, done));
    }

    /// Collect what has been copied, do what it was asked for, and start on the next.
    pub(super) fn land_imports(&mut self) {
        let Some((_, done)) = &self.imports.now else {
            return;
        };
        let done = match done.try_recv() {
            Ok(done) => done,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("the copy stopped".to_owned()),
        };
        let Some((work, _)) = self.imports.now.take() else {
            return;
        };
        match work {
            Work::Ask { ask, path, root } => self.land_asked(ask, &path, &root, done),
            Work::Media { coming, said } => self.land_media(&coming, said, done),
            Work::Export { root, .. } => match done {
                Ok(Done::Out(report)) if self.project.root() == root => self.exported(*report),
                // What stayed behind is on nodes of a project that is not on screen.
                Ok(Done::Out(report)) => self.media.set_status(report.to_string()),
                Ok(Done::In(_)) => {}
                Err(e) => self.fail(format!("export failed: {e}")),
            },
        }
        self.mark_coming();
        self.copy_next();
    }

    fn land_asked(&mut self, ask: FileAsk, path: &Path, root: &Path, done: Result<Done, String>) {
        let name = name_of(path);
        match done {
            // What it was for is in another project, and so is the copy.
            _ if self.project.root() != root => self.fail(format!(
                "{name} was not imported: the project changed while it was copied"
            )),
            Ok(Done::In(reference)) => {
                let imported = self.project.resolve(&reference);
                self.media.set_status(format!("imported {reference}"));
                self.take_answer(ask, imported);
            }
            Ok(Done::Out(_)) => {}
            Err(e) => {
                if let FileAsk::Timeline(number) = ask {
                    self.backstage.arrivals.arrived(number, None);
                }
                self.fail(format!("could not import {name}: {e}"));
            }
        }
    }

    /// One of the files of what was imported or pasted is here, or is not to be had.
    fn land_media(&mut self, coming: &Coming, said: Option<String>, done: Result<Done, String>) {
        let here = coming.root() == self.project.root();
        match done {
            Ok(Done::In(now)) if here => {
                let kept = coming.reference();
                if now == kept {
                    self.media.refresh_assets(&self.project);
                    self.backstage.shelf.landed(&now);
                } else {
                    // The project had it, under another name.
                    self.autosave.take_again();
                    if let Err(e) = self.project.repoint_files(&kept, &now) {
                        log::warn!("the files saved still name {kept}, which is {now}: {e}");
                    }
                    self.call_file(&kept, &now);
                }
                if let Some(said) = said {
                    self.media.set_status(said);
                }
            }
            Ok(Done::In(now)) => coming.settle(&now),
            Ok(Done::Out(_)) => {}
            Err(e) => {
                if said.is_none() {
                    self.imports.hush();
                }
                self.fail(format!("could not import {}: {e}", coming.name()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Command;
    use eframe::egui;
    use std::time::{Duration, Instant};

    /// **A big file is copied on a thread.** The frame that asks for it goes on without it,
    /// the next file waits its turn, no half-copied file is listed as an asset, and each node
    /// is given its file once it is whole.
    #[test]
    fn a_big_file_is_brought_in_behind_the_frame() {
        let dir = std::env::temp_dir().join(format!("ssw-big-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = App::headless();
        app.project = Project::new(dir.join("project"));
        let workspace = app.doc.graph().default_workspace();
        for (name, size) in [("one.mp4", 3 * BIG), ("two.mp4", 2 * BIG)] {
            std::fs::File::create(dir.join(name))
                .and_then(|f| f.set_len(size))
                .unwrap();
            app.apply(Command::AddNode {
                slug: "video",
                at: egui::Pos2::ZERO,
                workspace,
            })
            .unwrap();
            let node = app.doc.graph().iter().map(|(id, _)| id).last().unwrap();
            let ask = FileAsk::Option {
                node,
                key: "file",
                accepts: crate::nodes::Accepts::VIDEO,
            };
            app.take_answer(ask, dir.join(name));
        }
        let files = |app: &App| -> Vec<String> {
            let nodes = app.doc.graph().iter();
            nodes
                .map(|(_, n)| n.options.get("file").cloned().unwrap_or_default())
                .collect()
        };
        assert_eq!(app.media.status(), "importing one.mp4…");
        assert_eq!(files(&app), ["", ""], "neither is waited for");
        assert_eq!(app.imports.waiting.len(), 1, "one at a time");

        let deadline = Instant::now() + Duration::from_secs(60);
        while app.imports.busy() {
            assert!(Instant::now() < deadline, "never copied");
            app.poll_file_dialog();
            for asset in app.project.assets() {
                assert!(asset.size >= 2 * BIG, "half a file is listed: {asset:?}");
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(files(&app), ["assets/one.mp4", "assets/two.mp4"]);
        assert_eq!(app.media.status(), "imported assets/two.mp4");

        app.take_answer(FileAsk::ImportAsset, dir.join("one.mp4"));
        app.project = Project::new(dir.join("other"));
        while app.imports.busy() {
            assert!(Instant::now() < deadline, "never answered");
            app.poll_file_dialog();
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(
            app.media.status(),
            "one.mp4 was not imported: the project changed while it was copied"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
