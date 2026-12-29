// SPDX-License-Identifier: AGPL-3.0-or-later

//! Autosave: while the document has unsaved edits, the project is written into its own
//! `.autosave/` ([`crate::project::AUTOSAVE`]) at most once every [`INTERVAL_S`], and a real
//! save, or a Discard, deletes it.
//!
//! **Nothing of it runs on the frame or the synth thread but a pointer copy.** The frame
//! records the newest unsaved document — the graph's `Arc` and a copy of the project's few
//! fields — when its edit serial moves, and a thread named `autosave` does the writing:
//! serializing, the files, their `fsync`s and the renames of [`Project::save`]. Two writes
//! never overlap, because one lock is held across each; the frame never takes that lock
//! except where a save or an open already waits on the disk.
//!
//! **A lost device writes at once**: [`device_lost`] is the same write, called from whichever
//! thread wgpu reports the loss on, with the newest document the frame recorded rather than
//! the one the last timed write took.

use crate::graph::Graph;
use crate::project::{Project, remove_dir};
use crate::workspace::LoadError;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The longest an unsaved edit waits to be written, in seconds. Half a minute of patching is
/// the most a crash can cost, and a write — a few kilobytes of JSON, synced — twice a minute
/// is nothing to a disk.
pub const INTERVAL_S: f64 = 30.0;

/// The editor's side of the autosave.
#[derive(Default)]
pub(super) struct Autosave {
    shared: Arc<Shared>,
    /// The write in flight, handing back why it failed where it did.
    job: Option<std::thread::JoinHandle<Result<(), String>>>,
    /// The last write failed.
    failing: bool,
    /// Why the first of a run of failed writes failed, until [`Autosave::update`] hands it back.
    unsaid: Option<String>,
    /// What [`Shared::latest`] was recorded at, or `None` for a clean document: the edit serial,
    /// and the count of changes to the project's installation, which are no edit.
    recorded: Option<(u64, u64)>,
    /// `latest` has moved since the last write started.
    changed: bool,
    /// When the last write started, on the frame's clock.
    last: Option<f64>,
    /// The project on screen has a folder on disk. A project that was never saved has
    /// nowhere to autosave into, and is not autosaved: that is a test's scratch project.
    enabled: bool,
}

/// What the frame hands the writer, and the writer itself.
#[derive(Default)]
pub struct Shared {
    /// The newest unsaved document and the project it is in, or `None` while the document
    /// is clean.
    latest: Mutex<Option<(Arc<Graph>, Project)>>,
    /// The project is open in another process too, whose autosave the folder holds: nothing is
    /// written or deleted here.
    elsewhere: AtomicBool,
    /// Held across every write, so two never overlap.
    writer: Mutex<Writer>,
}

#[derive(Default)]
struct Writer {
    /// The project `.autosave/` is written through: see [`Project::autosave`].
    shadow: Option<Project>,
    /// The folder the last write went into, which a clean document deletes.
    dir: Option<PathBuf>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    /// Write the newest document recorded, or delete the last write where the document is
    /// clean again. Waits for a write in flight.
    pub fn write_now(&self) -> Result<(), LoadError> {
        let mut writer = lock(&self.writer);
        let latest = lock(&self.latest).clone();
        if self.elsewhere.load(Ordering::Relaxed) {
            return match latest {
                None => Ok(()),
                Some(_) => Err(LoadError::Io(std::io::Error::other(
                    "the project is open in another supersilvia",
                ))),
            };
        }
        if let Some((graph, project)) = latest {
            writer.dir = Some(project.autosave_dir());
            return project.autosave(&graph, &mut writer.shadow);
        }
        writer.shadow = None;
        match writer.dir.take() {
            Some(dir) => remove_dir(&dir).map_err(LoadError::Io),
            None => Ok(()),
        }
    }
}

/// What the person is told when the device is lost, once the newest unsaved document has
/// been written: the same line on stderr and in the log. `why` is wgpu's reason.
pub fn device_lost(shared: &Shared, why: &str) -> String {
    match shared.write_now() {
        Ok(()) => {
            format!("The GPU stopped responding. Your work was saved; restart supersilvia. ({why})")
        }
        Err(e) => format!(
            "The GPU stopped responding, and your unsaved work could not be saved: {e}. \
             Restart supersilvia. ({why})"
        ),
    }
}

impl Autosave {
    /// The half a lost device writes through.
    pub(super) fn shared(&self) -> Arc<Shared> {
        Arc::clone(&self.shared)
    }

    /// Once a frame: record the document where it moved, and start a write where one is due.
    /// A write that failed is due again after [`INTERVAL_S`], edited since or not. Hands back
    /// why, once for each run of failures.
    pub(super) fn update(
        &mut self,
        now: f64,
        dirty: bool,
        edit: (u64, u64),
        graph: &Arc<Graph>,
        project: &Project,
    ) -> Option<String> {
        if !self.enabled {
            return None;
        }
        if self
            .job
            .as_ref()
            .is_some_and(std::thread::JoinHandle::is_finished)
        {
            self.wait();
        }
        let want = dirty.then_some(edit);
        if want != self.recorded {
            *lock(&self.shared.latest) = dirty.then(|| (Arc::clone(graph), project.clone()));
            self.recorded = want;
            self.changed = true;
        }
        if self.shared.elsewhere.load(Ordering::Relaxed) {
            return None;
        }
        let due = self.last.is_none_or(|last| now - last >= INTERVAL_S);
        if !self.changed || self.job.is_some() || !due {
            return self.unsaid.take();
        }
        self.changed = false;
        self.last = Some(now);
        let shared = Arc::clone(&self.shared);
        match std::thread::Builder::new()
            .name("autosave".into())
            .spawn(move || shared.write_now().map_err(|e| e.to_string()))
        {
            Ok(job) => self.job = Some(job),
            Err(e) => self.landed(Err(e.to_string())),
        }
        self.unsaid.take()
    }

    /// A write ended.
    fn landed(&mut self, written: Result<(), String>) {
        let Err(why) = written else {
            self.failing = false;
            return;
        };
        log::warn!("autosave failed: {why}");
        self.changed = true;
        if !self.failing {
            self.failing = true;
            self.unsaid = Some(why);
        }
    }

    /// Whether to write and delete nothing, since another process has the project open. Ahead
    /// of a [`Autosave::reset`] onto that project, or a save into it.
    pub(super) fn leave_alone(&mut self, elsewhere: bool) {
        self.wait();
        self.shared.elsewhere.store(elsewhere, Ordering::Relaxed);
    }

    /// Wait for the write in flight, if there is one.
    pub(super) fn wait(&mut self) {
        if let Some(job) = self.job.take() {
            let written = job.join();
            self.landed(written.unwrap_or_else(|_| Err("it stopped partway".to_owned())));
        }
    }

    /// A file was renamed under the document: take the document again, which says the new name
    /// though nothing was edited. Waits for a write in flight, whose files the rename goes over.
    pub(super) fn take_again(&mut self) {
        self.wait();
        self.recorded = None;
    }

    /// Start over on this project, leaving its folder as it is: a project opened, made or
    /// recovered.
    pub(super) fn reset(&mut self, project: &Project) {
        self.wait();
        *lock(&self.shared.latest) = None;
        *lock(&self.shared.writer) = Writer::default();
        self.failing = false;
        self.unsaid = None;
        self.recorded = None;
        self.changed = false;
        self.last = None;
        self.enabled = Project::is_project(project.root());
    }

    /// Delete the autosave and write no more of this document: its edits were discarded,
    /// and it stays open with them for the frames before the app quits, so one more write
    /// would bring them back as a recovery.
    pub(super) fn forget(&mut self, project: &Project) {
        self.clear(project);
        self.enabled = false;
    }

    /// Delete the autosave: the document was saved, or its edits discarded. The folder the
    /// last write went into goes too, which is a different one after a Save as.
    pub(super) fn clear(&mut self, project: &Project) {
        self.wait();
        let last = lock(&self.shared.writer).dir.take();
        let elsewhere = self.shared.elsewhere.load(Ordering::Relaxed);
        let here = (!elsewhere).then(|| project.autosave_dir());
        for dir in last.into_iter().chain(here) {
            if let Err(e) = remove_dir(&dir) {
                log::warn!("could not remove {}: {e}", dir.display());
            }
        }
        self.reset(project);
    }
}
