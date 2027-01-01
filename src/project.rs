// SPDX-License-Identifier: AGPL-3.0-or-later

//! The project: a folder, and the only thing supersilvia saves.
//!
//! ```text
//! friday/
//!   project.ssp          the workspaces in project order, the two counters, the glue,
//!                        the MIDI map, the decks and the Main Input
//!   workspaces/
//!     tunnel.ssw         one workspace: kind, name, its nodes and the cables between them
//!   assets/
//!     gumbasia.webm      media, referenced as assets/gumbasia.webm
//! ```
//!
//! **`assets/` is the project's media.** Every file that reaches a node is copied in and
//! referenced as `assets/<name>`, so the folder moves, zips and travels whole. [`Project::resolve`]
//! turns a reference back into a path; nothing outside this module knows where the project is.
//!
//! **The two extensions say which file is which.** A `.ssw` is always one workspace and
//! opens on its own; a `.ssp` is always a project, and is nothing without the folder around
//! it. Nothing has to look inside a file to know what it is.
//!
//! **A workspace file is portable and the project file is not.** A workspace file holds the
//! nodes it writes and every cable with both ends among them, so it means the same thing in
//! any project. Everything that is about *this* set of workspaces together — the order, the
//! id counters, a cable whose ends are on two of them, the other workspaces a shared node is
//! on — is glue, and glue lives in `project.ssp`.
//!
//! **On disk a node is written once, by the first workspace in project order among its set.**
//! Nothing stores that choice: it follows from the order, so reordering the workspaces moves
//! a shared node between files at the next save, and Save rewrites every file anyway.
//!
//! **A save lands whole or not at all, and the manifest's rename is the commit.** Every
//! workspace file is written beside its own as `<file>.<save>.tmp` and synced, then the
//! manifest is written to a temporary name, synced and renamed over `project.ssp`. Only then
//! are the workspace files renamed into place and the removed ones deleted, by [`finish`],
//! which [`Project::open`] runs too — so a save cut off anywhere opens as the last save
//! whole, or as this one whole once its manifest landed. Renaming each workspace file into
//! place before the manifest would open a save cut off between two of them as a mix of both,
//! with a node that moved files loaded twice.
//!
//! **Nothing a save wrote is thrown away for want of a commit.** What a later save staged and
//! never committed is moved into `unfinished/` when the project opens, by [`set_aside`], as is
//! an autosave whose first save never committed, by [`set_autosave_aside`]. A folder holding
//! only such files, no `project.ssp` having landed, is brought into a new project by
//! [`UnfinishedSave`], which reads that folder and its autosave and never writes them.
//!
//! **A painting is a picture file in `assets/`**, `painting-<print>.png`, named by what is in
//! it: a `drawingcanvas`'s picture, which the workspace file names and does not hold. A save
//! writes each one that is not there yet before anything else, so the manifest's rename commits
//! a save whose pictures are already on the disk, and deletes the ones the save before it wrote
//! and this one no longer names, once it has committed — the one thing under `assets/` a save
//! deletes, because a painting file is the project's own and nobody else's. See
//! docs/decisions.md, *A painting is saved with the project*.
//!
//! **`.autosave/` is a project folder of its own**, written by the same save while the
//! document has unsaved edits and deleted by the next real one, so a crash, a kill or a lost
//! GPU costs at most the edits since the last autosave. It is never read except to offer
//! those edits back, and only when it is newer than the last save and differs from it: see
//! [`Project::autosave`] and [`Project::autosave_to_offer`].

use crate::audio::reel::{Reeled, Reels};
use crate::folder::{self, names_in};
use crate::graph::{Graph, NodeId, Workspace, WorkspaceId, WorkspaceKind};
use crate::installation::Installation;
use crate::maininput::{AudioSource, MainInput, PutAway, VideoSource};
use crate::mixer::Mixer;
use crate::nodes::{self, Assets};
use crate::workspace::{self, Ids, LoadError, LoadWarning, SavedConnection, WorkspaceFile};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub mod copying;
pub mod library;

use copying::{Coming, Copies, Going};

/// The project file, at the root of the folder.
pub const MANIFEST: &str = "project.ssp";
/// Its extension, without the dot.
pub const EXTENSION: &str = "ssp";
/// Where the workspace files live, under the root.
pub const WORKSPACES: &str = "workspaces";
/// Where the project's media lives, under the root.
pub const ASSETS: &str = "assets";
/// Where the files derived from that media live, under the root: a transcode, a decoded
/// soundtrack. Made on demand and deletable at any time.
pub const CACHE: &str = "cache";
/// Where the unsaved edits are kept, under the root: see the module doc.
pub const AUTOSAVE: &str = ".autosave";
/// Where the workspace files of a save that never committed are kept, under the root, each
/// save's in a folder of its own that [`UnfinishedSave`] reads.
pub const UNFINISHED: &str = "unfinished";
/// The file in the projects folder naming each unfinished save already brought in, one a line.
pub const RECOVERED: &str = ".recovered";
/// What a scratch project's folder in the system temp folder is called, before its numbers.
const SCRATCH: &str = "supersilvia-scratch-";

/// The `format` field of the project file. A file that does not carry this is not one.
const FORMAT: &str = "supersilvia-project";
/// Bumped only for a change old readers cannot cope with.
const VERSION: u32 = 1;

/// The longest a derived file name may be, before the extension. Long enough for any name
/// someone types and short enough to leave room under every filesystem's limit.
const NAME_LIMIT: usize = 64;

/// The project file itself.
///
/// Every field a later step adds arrives with `#[serde(default)]`, the way `connections` and
/// `shared` did: thumbnails, blurbs and the MIDI map are all glue, and none of them may move
/// the version.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Manifest {
    format: String,
    version: u32,
    /// Every workspace, in project order.
    workspaces: Vec<ManifestWorkspace>,
    /// Which workspaces have a tab. Session state, not an edit: it is the project's, and it
    /// never enters the undo history.
    open: Vec<WorkspaceId>,
    /// Which tab is showing.
    active: Active,
    /// The node id counter. The project owns it, so every node in every file of a project
    /// has an id no other node will be given.
    #[serde(default)]
    next_node_id: u32,
    #[serde(default)]
    next_workspace_id: u32,
    /// Cables whose two ends are written by different workspace files. No workspace file
    /// refers to a node it does not hold, so these have nowhere else to go.
    #[serde(default)]
    connections: Vec<SavedConnection>,
    /// The workspaces a shared node is on beyond the one that writes it.
    #[serde(default)]
    shared: Vec<SharedNode>,
    /// The MIDI map. A port's key rides as a string and is resolved against the node's own
    /// ports on load, the same trip a cable makes.
    #[serde(default)]
    midi: Vec<crate::midi::Saved>,
    /// Which save wrote this file, counted from one: its workspace files are the
    /// `<file>.<save>.tmp` [`finish`] renames into place.
    #[serde(default)]
    save: u64,
    /// The workspace files that save removed, which [`finish`] deletes.
    #[serde(default)]
    removed: Vec<String>,
    /// What the Main Input was pointed at and how it was tuned. A file from before it rode
    /// here opens with the Main Input at its default.
    #[serde(default)]
    main_input: MainInput,
    /// The Output on each deck, the fade and the crossfade method: what of [`Mixer`] is saved.
    #[serde(default)]
    mixer: Mixer,
    /// How it is run as an installation, where that has been set.
    #[serde(default, skip_serializing_if = "Installation::is_unset")]
    installation: Installation,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ManifestWorkspace {
    id: WorkspaceId,
    name: String,
    #[serde(default)]
    kind: WorkspaceKind,
    /// The file under `workspaces/`, name only. Kept here so renaming a workspace does not
    /// lose track of the file its nodes are in.
    file: String,
    /// Where this workspace was left: switching to its tab brings back the view you left. None
    /// for one that has not been looked at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    view: Option<View>,
}

/// Which tab is showing. The project tab is not a workspace, so it is its own case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Active {
    /// The pinned first tab, which lists what the project holds.
    #[default]
    Project,
    Workspace(WorkspaceId),
}

/// One workspace's pan and zoom, as the project file carries it.
///
/// Plain numbers rather than the canvas's `Transform`: the file layer describes the view, and
/// `ui/` is what turns it into a transform.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    pub pan: [f32; 2],
    pub zoom: f32,
}

impl Default for View {
    fn default() -> Self {
        Self {
            pan: [0.0, 0.0],
            zoom: 1.0,
        }
    }
}

/// Which workspaces are open, which tab is showing, and where each view was left.
///
/// **Session state, never an edit.** It is saved in `project.ssp` because it is about this
/// project rather than about the person, and it is not a `Command`, so opening and closing a
/// workspace never enters the undo history — exactly as switching tabs is not an edit.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Session {
    /// Every workspace with a tab. Tab order is project order, so a set is enough.
    pub open: BTreeSet<WorkspaceId>,
    pub active: Active,
    /// Where each workspace's canvas was left. One with no entry has not been looked at yet, and
    /// is shown whole when it is.
    pub views: BTreeMap<WorkspaceId, View>,
}

impl Session {
    /// The workspace whose canvas is showing, if a workspace is showing at all.
    pub fn active_workspace(&self) -> Option<WorkspaceId> {
        match self.active {
            Active::Project => None,
            Active::Workspace(id) => Some(id),
        }
    }

    /// Drop what the graph no longer has, and leave something open and something showing.
    ///
    /// Run on both sides of the file, so neither a hand-edited manifest nor a workspace
    /// deleted since the session was recorded can leave the app with no tab. A session that
    /// has never been recorded — nothing open at all — lands on the first workspace rather
    /// than on the project tab, which is what a project made a moment ago should show.
    pub fn reconcile(&mut self, graph: &Graph) {
        let unrecorded = self.open.is_empty();
        self.open.retain(|w| graph.has_workspace(*w));
        self.views.retain(|w, _| graph.has_workspace(*w));
        if self.open.is_empty() {
            self.open.insert(graph.default_workspace());
        }
        if unrecorded {
            self.active = Active::Workspace(graph.default_workspace());
        }
        if let Active::Workspace(id) = self.active
            && !self.open.contains(&id)
        {
            self.active = Active::Project;
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SharedNode {
    node: NodeId,
    workspaces: Vec<WorkspaceId>,
}

/// A project folder, and which file each workspace was last written to.
#[derive(Debug, Clone)]
pub struct Project {
    root: PathBuf,
    /// One file name per workspace. A workspace missing from this map has never been
    /// written and gets a name derived from its own at the next save; a name in it whose
    /// workspace is gone names the file that save deletes.
    files: BTreeMap<WorkspaceId, String>,
    /// The workspaces whose file is there and could not be read, each with its place in
    /// project order. They are not in the graph; every save lists them again as they were and
    /// leaves their files alone.
    unread: Vec<(usize, ManifestWorkspace)>,
    /// The number of the save on disk, the manifest's `save`.
    saved: u64,
    /// The painting files that save names, `assets/painting-<print>.png`: what the next save
    /// deletes if it no longer names them.
    paintings: BTreeSet<String>,
    /// What lies in `assets/` that is never opened, by [`folder::strangers`]: read when the
    /// project opens, since a reference is resolved on every tick.
    strangers: Arc<BTreeSet<String>>,
    /// The references whose files are still being copied into `assets/`. Nothing opens one until
    /// it is whole.
    coming: Arc<BTreeSet<String>>,
    /// What is recorded in its nodes and is in no file yet. Never saved: it is a file in a moment.
    reels: Reels,
    /// Which workspaces are open, which tab is showing, and each one's view.
    session: Session,
    /// Which Outputs are on the decks and how they are mixed.
    ///
    /// **Saved with the project, and never an edit**, as the session is: written by every
    /// save, read back by Open, carried by Save as. [`Mixer`] says which of it is written.
    mixer: Mixer,
    /// How it is run as an installation, and what of that is on disk. Never an undo step, and
    /// unsaved while the two differ, since nothing on screen would say that it was lost.
    installation: Installation,
    installation_saved: Installation,
    /// What the Main Input is pointed at and how it is tuned.
    ///
    /// **Saved with the project, and never an edit**, as silvia's is: written by every save,
    /// read back by Open through [`MainInput::restored`], carried by Save as. Choosing a
    /// source is playing rather than editing, so it is not a command and does not mark the
    /// project unsaved, as a tab or a MIDI binding does not.
    main_input: MainInput,
    /// What of it was saved and is off since the project opened.
    put_away: PutAway,
    /// Which MIDI message drives which control.
    ///
    /// **Project data, and the tier test says so outright.** A binding names a node in *this*
    /// project, so it is meaningless anywhere else and cannot be a preference; and it is
    /// about the whole patch rather than one workspace, so it cannot ride in a `.ssw`. Which
    /// controller is plugged in is the rig and is written nowhere — the binding names a
    /// channel and a number, not a box.
    midi: crate::midi::Bindings,
}

impl Project {
    /// A project at this root. Writes nothing: the folder is written by [`Project::save`].
    pub fn new(root: PathBuf) -> Self {
        let strangers = folder::strangers(&root, &root.join(ASSETS));
        Self {
            root,
            files: BTreeMap::new(),
            unread: Vec::new(),
            saved: 0,
            paintings: BTreeSet::new(),
            strangers: Arc::new(strangers),
            coming: Arc::default(),
            reels: Reels::default(),
            session: Session::default(),
            mixer: Mixer::default(),
            installation: Installation::default(),
            installation_saved: Installation::default(),
            main_input: MainInput::default(),
            put_away: PutAway::default(),
            midi: crate::midi::Bindings::default(),
        }
    }

    /// How this project is run as an installation. Saved with it, and never an undo step.
    pub fn installation(&self) -> &Installation {
        &self.installation
    }

    pub fn installation_mut(&mut self) -> &mut Installation {
        &mut self.installation
    }

    /// Whether that has changed since the last save.
    pub fn installation_unsaved(&self) -> bool {
        self.installation != self.installation_saved
    }

    pub fn mixer(&self) -> &Mixer {
        &self.mixer
    }

    /// The same, to write. A claim, a fade and a method are playing, not editing, so none
    /// of them is a command and none touches the undo history.
    pub fn mixer_mut(&mut self) -> &mut Mixer {
        &mut self.mixer
    }

    pub fn main_input(&self) -> &MainInput {
        &self.main_input
    }

    /// The same, to write. Choosing a source is playing, not editing, so it is not a command
    /// and it never touches the undo history.
    pub fn main_input_mut(&mut self) -> &mut MainInput {
        &mut self.main_input
    }

    /// The Main Input as a save writes it: as it stands, with what opening the project left off and
    /// nobody has chosen over since.
    pub fn main_input_saved(&self) -> MainInput {
        self.put_away.put_back(&self.main_input)
    }

    /// A hand chose the Main Input's picture. Answers what it was.
    pub fn choose_video(&mut self, source: VideoSource) -> VideoSource {
        self.put_away.video = None;
        std::mem::replace(&mut self.main_input.video, source)
    }

    /// A hand chose the Main Input's sound. The level the last one was heard at goes with it.
    pub fn choose_audio(&mut self, source: AudioSource) {
        self.put_away.audio = None;
        self.put_away.monitor = None;
        self.main_input.audio = source;
    }

    /// A hand set how loud the Main Input is heard.
    pub fn set_monitor(&mut self, level: f32) {
        self.put_away.monitor = None;
        self.main_input.monitor = level;
    }

    /// Turn on what opening the project left off, for an installation's show.
    pub fn show_main_input(&mut self) {
        self.main_input = self.main_input_saved().in_a_show();
    }

    /// Which workspaces are open, which tab is showing, and each one's view.
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// The same, to write. Opening a tab, closing one and panning a canvas all land here;
    /// none of them is a command, so none of them touches the undo history.
    pub fn session_mut(&mut self) -> &mut Session {
        &mut self.session
    }

    /// Check the session and the decks against a graph: see [`Session::reconcile`] and
    /// [`Mixer::reconcile`]. The MIDI map is not: a binding outlives its node, so an undo
    /// brings it back, and only its live half is published or saved — see
    /// [`crate::midi::Bindings::live`].
    pub fn reconcile(&mut self, graph: &Graph) {
        self.session.reconcile(graph);
        self.mixer.reconcile(graph);
    }

    /// Which MIDI message drives which control.
    pub fn midi(&self) -> &crate::midi::Bindings {
        &self.midi
    }

    /// The same, to write. Learning and unlearning land here; neither is a command, so
    /// neither touches the undo history — binding a knob is setting the rig up, not editing
    /// the patch, even though what it *writes* is the patch.
    pub fn midi_mut(&mut self) -> &mut crate::midi::Bindings {
        &mut self.midi
    }

    /// A project under the system temp directory, unique to this process and call.
    ///
    /// What `App::headless` and the kittest harness get, so no test can reach the real data
    /// directory — the same job `preferences::Store::in_memory` does. Nothing is written
    /// until something saves.
    pub fn scratch() -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        Self::new(std::env::temp_dir().join(format!("{SCRATCH}{}-{n}", std::process::id())))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// When this was last saved, or `None` where it never has been.
    pub fn saved_at(&self) -> Option<std::time::SystemTime> {
        std::fs::metadata(self.root.join(MANIFEST))
            .and_then(|m| m.modified())
            .ok()
    }

    /// The folder's name, which is the project's name: what the title bar and the status
    /// line show.
    pub fn name(&self) -> String {
        self.root.file_name().map_or_else(
            || self.root.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        )
    }

    /// Is there a project here? A folder holding a project file.
    pub fn is_project(root: &Path) -> bool {
        root.join(MANIFEST).is_file()
    }

    /// How the project at `root` is run as an installation, out of its project file and nothing
    /// else: for the keeper of one, which opens no project (`crate::kiosk`).
    ///
    /// # Errors
    /// The project file cannot be read.
    pub fn installation_at(root: &Path) -> Result<Installation, LoadError> {
        #[derive(Deserialize)]
        struct Only {
            #[serde(default)]
            installation: Installation,
        }
        let text = folder::read_held(root, &root.join(MANIFEST)).map_err(LoadError::Io)?;
        let only: Only = serde_json::from_str(&text).map_err(LoadError::Json)?;
        Ok(only.installation)
    }

    /// Read a project: the manifest, then every workspace file it lists, then the glue.
    ///
    /// Failures split the way the compiler's do. A missing or unreadable *project* file is a
    /// [`LoadError`] and nothing on screen changes; anything else — a listed file that is
    /// gone, a stray file adopted, a cable the graph refused — is a [`LoadWarning`] and the
    /// project opens without it.
    pub fn open(root: PathBuf) -> Result<(Self, Graph, Vec<LoadWarning>), LoadError> {
        Self::open_as(root, true)
    }

    /// [`Project::open`], of a project another process has open too ([`crate::hold`]): the
    /// folder is only read, since what looks like a save cut off may be one going on.
    ///
    /// # Errors
    /// As [`Project::open`].
    pub fn open_beside(root: PathBuf) -> Result<(Self, Graph, Vec<LoadWarning>), LoadError> {
        let (project, graph, mut warnings) = Self::open_as(root, false)?;
        warnings.insert(
            0,
            LoadWarning::OpenElsewhere {
                project: project.name(),
            },
        );
        Ok((project, graph, warnings))
    }

    fn open_as(root: PathBuf, ours: bool) -> Result<(Self, Graph, Vec<LoadWarning>), LoadError> {
        let text = folder::read_held(&root, &root.join(MANIFEST)).map_err(LoadError::Io)?;
        let header = workspace::Header::of(&text)?;
        if header.format != FORMAT {
            return Err(LoadError::NotAProject(header.format));
        }
        if header.version > VERSION {
            return Err(LoadError::UnsupportedVersion(header.version));
        }
        let manifest: Manifest = serde_json::from_str(&text).map_err(LoadError::Json)?;

        let dir = root.join(WORKSPACES);
        folder::own(&dir).map_err(LoadError::Io)?;
        // Every workspace the project file names, whether or not its file could be read.
        let ids: HashSet<WorkspaceId> = manifest.workspaces.iter().map(|w| w.id).collect();
        // A file it names by anything but a name is left alone before anything is touched.
        let (workspaces, elsewhere): (Vec<_>, Vec<_>) = manifest
            .workspaces
            .into_iter()
            .partition(|w| is_workspace_file(&dir, &w.file));
        let mut warnings: Vec<LoadWarning> = Vec::new();
        if ours {
            warnings.extend(set_aside(&root, manifest.save));
        }
        warnings.extend(
            elsewhere
                .into_iter()
                .map(|w| LoadWarning::NotAWorkspaceFile { file: w.file }),
        );
        // A save cut off after its commit is finished before anything is read. A folder that
        // cannot be written opens as it stands.
        if ours {
            let _ = finish(
                &dir,
                manifest.save,
                workspaces.iter().map(|w| w.file.as_str()),
                &manifest.removed,
                &mut || Ok(()),
            );
            // After it, so the autosave is held against the files this save ends with.
            warnings.extend(set_autosave_aside(&root));
        }
        let mut files = BTreeMap::new();

        // Every listed file is read before any node lands, so a workspace whose file is gone
        // is dropped before a node can name it.
        let mut listed = Vec::new();
        let mut unread = Vec::new();
        for (place, w) in workspaces.into_iter().enumerate() {
            // The other process may be between committing its save and putting it in place.
            let staged = dir.join(staged_name(&w.file, manifest.save));
            let path = if !ours && staged.is_file() {
                staged
            } else {
                dir.join(&w.file)
            };
            match workspace::read_in(&root, &path) {
                Ok(file) => listed.push((w, file)),
                Err(e) if !is_missing(&e) => {
                    warnings.push(LoadWarning::UnreadableWorkspace {
                        file: w.file.clone(),
                        reason: e.to_string(),
                    });
                    unread.push((place, w));
                }
                Err(e) => warnings.push(LoadWarning::MissingWorkspace {
                    file: w.file,
                    reason: e.to_string(),
                }),
            }
        }

        let mut graph = Graph::new();
        // An unread workspace keeps its id, so no other is given it: not a later one, and not
        // the empty one a project with nothing readable opens on.
        let highest = ids.iter().map(|w| w.0).max().unwrap_or(0);
        let mut next_workspace_id = manifest.next_workspace_id.max(highest);
        let blank = (listed.is_empty() && !unread.is_empty()).then(|| {
            let id =
                crate::graph::free_after(next_workspace_id, |id| ids.contains(&WorkspaceId(id)));
            next_workspace_id = next_workspace_id.max(id);
            Workspace {
                id: WorkspaceId(id),
                ..graph.workspaces()[0].clone()
            }
        });
        graph.set_workspaces(
            listed
                .iter()
                // The layout mode is the workspace's own and rides in the workspace file, so
                // it comes back from there rather than from the manifest.
                .map(|(w, file)| Workspace {
                    id: w.id,
                    name: w.name.clone(),
                    kind: w.kind,
                    // The blurb is the workspace's own and rides in its file, beside the
                    // layout mode and for the same reason: both travel with an export.
                    blurb: file.blurb.clone(),
                    layout: file.layout,
                })
                .chain(blank)
                .collect(),
            next_workspace_id,
        );
        graph.set_next_node_id(manifest.next_node_id);
        // Every file and then the glue is one change, settled once at the end.
        graph.begin_bulk();

        let session = Session {
            open: manifest.open.into_iter().collect(),
            active: manifest.active,
            views: (listed.iter())
                .filter_map(|(w, _)| Some((w.id, w.view?)))
                .collect(),
        };

        let assets = root.join(ASSETS);
        let strangers = folder::strangers(&root, &assets);
        warnings.extend(strangers.iter().map(|name| {
            let path = if name.is_empty() {
                assets.clone()
            } else {
                assets.join(name)
            };
            LoadWarning::NeverOpened {
                away: folder::leads_away(&root, &path),
                file: name_from(&root, &path),
            }
        }));
        // A file derived from media is written here and nowhere else, so a link in it is not
        // one, and a transcode would be written through it.
        let cache = root.join(CACHE);
        if ours && !cache.is_symlink() {
            for entry in std::fs::read_dir(cache).into_iter().flatten().flatten() {
                folder::clear_the_way(&entry.path());
            }
        }
        let mut paintings = BTreeSet::new();
        for (w, mut file) in listed {
            files.insert(w.id, w.file);
            paintings.extend(painting_references(&file));
            warnings.extend(read_paintings(&mut file, &[&assets]));
            warnings.extend(file.insert_into(&mut graph, w.id, Ids::Keep));
        }

        // The glue, after every file: both halves name nodes another file may hold.
        //
        // A workspace the project file *lists* but could not read is dropped above, and a
        // membership naming it goes quietly with it — the missing file is already reported.
        // A workspace it does not list at all is a project file that disagrees with itself,
        // and there is nowhere to put the node: that is an error, not a warning.
        for shared in manifest.shared {
            for id in shared.workspaces {
                if !ids.contains(&id) {
                    return Err(LoadError::UnknownWorkspace(id));
                }
                if graph.has_workspace(id)
                    && let Some(node) = graph.get_mut(shared.node)
                {
                    node.workspaces.insert(id);
                }
            }
        }
        let identity = HashMap::new();
        for c in &manifest.connections {
            warnings.extend(workspace::connect(&mut graph, c, &identity));
        }
        // After the glue, which is the last of the project's cables: a dual output fed from
        // another workspace is only decided once every one of them is in.
        warnings.extend(workspace::settle(&mut graph));
        // Two Outputs a file sends under one name: the later takes a ` copy`, in the graph
        // alone, so the project opens clean and the file changes only if it is saved.
        let outputs: Vec<NodeId> = graph
            .iter()
            .filter(|(_, node)| node.def.is_output)
            .map(|(id, _)| id)
            .collect();
        nodes::output::settle_names(&mut graph, &outputs);

        let mut project = Self {
            root,
            files,
            unread,
            saved: manifest.save,
            paintings,
            strangers: Arc::new(strangers),
            coming: Arc::default(),
            reels: Reels::default(),
            session,
            mixer: manifest.mixer,
            installation: manifest.installation.clone(),
            installation_saved: manifest.installation,
            put_away: PutAway::of(&manifest.main_input),
            main_input: manifest.main_input.restored(),
            // The map is, and its port keys are resolved against the graph the file just
            // built — a binding to a control that is gone is dropped in the resolving.
            midi: crate::midi::Bindings::restored(&manifest.midi, &graph),
        };
        project.adopt_strays(&mut graph, &mut warnings);
        // After the strays, so an adopted workspace is one of the ones the session names.
        project.reconcile(&graph);
        Ok((project, graph, warnings))
    }

    /// Take in every `workspaces/*.ssw` the project file does not list.
    ///
    /// Someone who drops a workspace into the folder from a file manager gets what they
    /// meant. Its ids come from another counter, so the file arrives through `insert_node`
    /// with fresh ones and every cable inside it re-pointed to match.
    fn adopt_strays(&mut self, graph: &mut Graph, warnings: &mut Vec<LoadWarning>) {
        let dir = self.root.join(WORKSPACES);
        let known: Vec<&str> = (self.files.values())
            .chain(self.unread.iter().map(|(_, w)| &w.file))
            .map(String::as_str)
            .collect();
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return;
        };
        let mut strays: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == workspace::EXTENSION))
            .filter(|p| {
                let name = file_name(p);
                !known.iter().any(|k| same_file(&dir, k, &name))
            })
            .collect();
        // Read in name order, so two strays adopted together get their ids in an order that
        // does not depend on the directory.
        strays.sort();

        for path in strays {
            let name = file_name(&path);
            match workspace::read_in(&self.root, &path) {
                Ok(mut file) => {
                    self.paintings.extend(painting_references(&file));
                    warnings.extend(read_paintings(&mut file, &[&self.root.join(ASSETS)]));
                    let added = file.add_to(graph, &stem(&path), Ids::Fresh);
                    // Open, so a file someone dropped into the folder arrives with a tab
                    // rather than only a warning.
                    self.session.open.insert(added.workspace);
                    warnings.extend(added.warnings);
                    warnings.push(LoadWarning::AdoptedWorkspace { file: name.clone() });
                    self.files.insert(added.workspace, name);
                }
                Err(e) => warnings.push(LoadWarning::UnreadableWorkspace {
                    file: name,
                    reason: e.to_string(),
                }),
            }
        }
    }

    /// Write the whole folder: the project file and every workspace file, committed by the
    /// manifest's rename — see the module doc.
    ///
    /// A workspace removed since the last save has its file deleted, and so does a save's
    /// own temporary file, and nothing else is ever deleted by a save — a stray somebody put
    /// in the folder is adopted, not binned, and a workspace file Open could not read is left
    /// as it is and listed again.
    pub fn save(&mut self, graph: &Graph) -> Result<(), LoadError> {
        self.save_with(graph, &mut || Ok(()))
    }

    /// [`Project::save`], calling `after_each` once each file is in place and stopping at the
    /// first error it returns: a save cut off after any one file, for a test.
    pub fn save_with(
        &mut self,
        graph: &Graph,
        after_each: &mut dyn FnMut() -> std::io::Result<()>,
    ) -> Result<(), LoadError> {
        // Nothing writes a session naming a workspace that is not there, or a deck naming
        // an Output that is not: a workspace deleted since the tab was recorded leaves the
        // set here rather than on the next open.
        self.reconcile(graph);
        let dir = self.root.join(WORKSPACES);
        folder::own(&dir)
            .and_then(|()| std::fs::create_dir_all(&dir))
            .map_err(LoadError::Io)?;
        // The pictures before the files that name them, so a manifest never commits a
        // painting the disk does not have.
        let paintings = write_paintings(graph, &self.root.join(ASSETS)).map_err(LoadError::Io)?;

        let order: Vec<WorkspaceId> = graph.workspaces().iter().map(|w| w.id).collect();
        let mut owned: BTreeMap<WorkspaceId, BTreeSet<NodeId>> = BTreeMap::new();
        let mut shared: Vec<SharedNode> = Vec::new();
        let mut owner: HashMap<NodeId, WorkspaceId> = HashMap::new();
        for (id, node) in graph.iter() {
            let Some(first) = order.iter().find(|w| node.workspaces.contains(w)) else {
                continue;
            };
            owner.insert(id, *first);
            owned.entry(*first).or_default().insert(id);
            let rest: Vec<WorkspaceId> = node
                .workspaces
                .iter()
                .copied()
                .filter(|w| w != first)
                .collect();
            if !rest.is_empty() {
                shared.push(SharedNode {
                    node: id,
                    workspaces: rest,
                });
            }
        }

        // A workspace keeps the file it was written to, so renaming it does not orphan one.
        // Every name the last save wrote is taken, a removed workspace's included: that file
        // is deleted after this save writes, so a new workspace given it would be deleted too.
        // So is every name in the folder, which may be a file Open could not read.
        let mut files: BTreeMap<WorkspaceId, String> = BTreeMap::new();
        let mut taken = names_in(&dir);
        taken.extend(self.files.values().cloned());
        taken.extend(self.unread.iter().map(|(_, w)| w.file.clone()));
        for w in graph.workspaces() {
            let name = match self.files.get(&w.id) {
                Some(existing)
                    if folder::is_plain(existing)
                        && !files.values().any(|f| folded(f) == folded(existing)) =>
                {
                    existing.clone()
                }
                _ => unique_file_name(&w.name, &taken),
            };
            taken.insert(name.clone());
            files.insert(w.id, name);
        }

        // Held at the largest, which no project counts to but a file can say.
        let save = self.saved.saturating_add(1);
        let removed: Vec<String> = self
            .files
            .values()
            .filter(|file| !files.values().any(|f| f == *file))
            .cloned()
            .collect();
        let mut workspaces: Vec<ManifestWorkspace> = graph
            .workspaces()
            .iter()
            .map(|w| ManifestWorkspace {
                id: w.id,
                name: w.name.clone(),
                kind: w.kind,
                file: files[&w.id].clone(),
                view: self.session.views.get(&w.id).copied(),
            })
            .collect();
        // One the graph holds again, out of an autosave from before its file went bad, is
        // written by its own file above.
        self.unread.retain(|(_, w)| !graph.has_workspace(w.id));
        for (place, w) in &self.unread {
            workspaces.insert((*place).min(workspaces.len()), w.clone());
        }
        let manifest = Manifest {
            format: FORMAT.to_string(),
            version: VERSION,
            save,
            removed,
            // A binding whose node is gone stays in the map for an undo, and not in the file.
            midi: self.midi.live_in(graph).saved(),
            main_input: self.main_input_saved(),
            mixer: self.mixer.clone(),
            installation: self.installation.clone(),
            workspaces,
            open: self.session.open.iter().copied().collect(),
            active: self.session.active,
            next_node_id: graph.next_node_id(),
            next_workspace_id: graph.next_workspace_id(),
            connections: graph
                .connections()
                .iter()
                .filter(|c| owner.get(&c.from.node) != owner.get(&c.to.node))
                .map(SavedConnection::of)
                .collect(),
            shared,
        };
        let json = serde_json::to_string_pretty(&manifest).map_err(LoadError::Json)? + "\n";

        for w in graph.workspaces() {
            let nodes = owned.remove(&w.id).unwrap_or_default();
            let text = workspace::to_text(&WorkspaceFile::of(graph, w, &nodes))?;
            write_synced(&dir.join(staged_name(&files[&w.id], save)), &text)
                .and_then(|()| after_each())
                .map_err(LoadError::Io)?;
        }
        // Another program that moved one of them away would have this save commit without it.
        for file in files.values() {
            let staged = dir.join(staged_name(file, save));
            if !staged.is_file() {
                return Err(LoadError::Io(std::io::Error::other(format!(
                    "another program took {} away while it was being written",
                    file_name(&staged)
                ))));
            }
        }
        let staged = self.root.join(format!("{MANIFEST}.tmp"));
        crate::platform::dirs::sync(&dir)
            .and_then(|()| write_synced(&staged, &json))
            .and_then(|()| crate::platform::dirs::replace(&staged, &self.root.join(MANIFEST)))
            .and_then(|()| crate::platform::dirs::sync(&self.root))
            .map_err(LoadError::Io)?;
        // Committed: the folder is this save now, whatever is left of it to finish.
        self.files = files;
        self.saved = save;
        self.installation_saved = manifest.installation;
        let superseded: Vec<String> = self.paintings.difference(&paintings).cloned().collect();
        self.paintings = paintings;
        after_each().map_err(LoadError::Io)?;
        let listed = manifest.workspaces.iter().map(|w| w.file.as_str());
        finish(&dir, save, listed, &manifest.removed, after_each).map_err(LoadError::Io)?;
        // The pictures the last save named and this one does not, unless a node has taken one
        // up as a file of its own.
        let users = asset_users(graph);
        let assets = self.root.join(ASSETS);
        for reference in superseded {
            if folder::own(&assets).is_err() {
                break;
            }
            if users.contains_key(&reference) || !is_painting_name(&reference) {
                continue;
            }
            if let Some(path) = painting_path(&assets, &reference) {
                let _ = std::fs::remove_file(path);
            }
        }
        Ok(())
    }

    /// Where this workspace's picture lives: `workspaces/<name>.png`, beside its own file.
    ///
    /// `None` for a workspace that has never been written, which has no file name yet. The
    /// picture is written by the app once the renderer has read one back, not by
    /// [`Project::save`]: nothing on the frame thread waits on the GPU for a picture of
    /// itself.
    pub fn thumbnail_path(&self, id: WorkspaceId) -> Option<PathBuf> {
        let file = self.files.get(&id)?;
        Some(self.root.join(WORKSPACES).join(thumbnail_name(file)))
    }

    /// Where this project's autosave lives.
    pub fn autosave_dir(&self) -> PathBuf {
        self.root.join(AUTOSAVE)
    }

    /// Write `graph` with this project's session, MIDI map, decks and Main Input into
    /// `.autosave/`, through the same save as [`Project::save`], and touch nothing else.
    ///
    /// `shadow` is the project that writes there, kept between autosaves so a workspace
    /// removed since the last one has its file removed as a save's would. With none, or one
    /// rooted elsewhere, it is what is there opened, strays and all, so this save removes
    /// every file it does not write and the last autosave stands until this one commits. A
    /// folder that does not open as a project is emptied instead, once what an autosave that
    /// never finished left there is moved aside; where it cannot be, this one fails.
    pub fn autosave(&self, graph: &Graph, shadow: &mut Option<Project>) -> Result<(), LoadError> {
        let dir = self.autosave_dir();
        let writer = match shadow {
            Some(writer) if writer.root == dir => writer,
            _ => {
                // The program makes this folder itself, and never as a link.
                if dir.is_symlink() {
                    remove_dir(&dir).map_err(LoadError::Io)?;
                }
                let there = if let Ok((there, _, _)) = Project::open(dir.clone()) {
                    there
                } else {
                    match set_autosave_aside(&self.root) {
                        Some(LoadWarning::UnfinishedSave {
                            failed: Some(why), ..
                        }) => {
                            return Err(LoadError::Io(std::io::Error::other(format!(
                                "an earlier autosave could not be moved aside: {why}"
                            ))));
                        }
                        Some(kept) => log::warn!("autosaving {}: {kept}", self.root.display()),
                        None => {}
                    }
                    remove_dir(&dir).map_err(LoadError::Io)?;
                    Project::new(dir)
                };
                shadow.insert(there)
            }
        };
        writer.session = self.session.clone();
        writer.midi = self.midi.clone();
        writer.main_input = self.main_input.clone();
        writer.put_away = self.put_away.clone();
        writer.mixer = self.mixer.clone();
        writer.installation = self.installation.clone();
        writer.save(graph)
    }

    /// The autosave, where one is worth offering: newer than `project.ssp` and a different
    /// document from `graph`, which is what that file opened as. One that is not is deleted
    /// here; one that cannot be read is left where it is and not offered.
    pub fn autosave_to_offer(&self, graph: &Graph) -> Option<Recovered> {
        let dir = self.autosave_dir();
        if dir.is_symlink() {
            return None;
        }
        let modified = |path: PathBuf| std::fs::metadata(path).and_then(|m| m.modified()).ok();
        let when = modified(dir.join(MANIFEST))?;
        let newer = modified(self.root.join(MANIFEST)).is_none_or(|saved| when > saved);
        let offer = if newer {
            match Project::open(dir.clone()) {
                Ok((project, autosaved, _)) => {
                    let differs = !autosaved.same_document(graph)
                        || project.installation != self.installation;
                    differs.then_some(Recovered {
                        project,
                        graph: autosaved,
                        when,
                    })
                }
                Err(e) => {
                    log::warn!("could not read the autosave in {}: {e}", dir.display());
                    return None;
                }
            }
        } else {
            None
        };
        if offer.is_none()
            && let Err(e) = remove_dir(&dir)
        {
            log::warn!("could not remove {}: {e}", dir.display());
        }
        offer
    }

    /// Take a recovered autosave as this project's document: its session, MIDI map, decks and
    /// Main Input, and the graph to put on screen. The folder, its files and its last save stay
    /// this project's, so the next Save writes the recovered document here.
    pub fn recover(&mut self, recovered: Recovered) -> Graph {
        self.session = recovered.project.session;
        self.midi = recovered.project.midi;
        self.main_input = recovered.project.main_input;
        self.put_away = recovered.project.put_away;
        self.mixer = recovered.project.mixer;
        self.installation = recovered.project.installation;
        recovered.graph
    }

    /// Copy the folder to a new root and hand back the project there.
    ///
    /// Save as: last week's set is forked for tonight without being touched. The caller
    /// saves into the copy, so whatever is on screen lands in it too. Everything goes —
    /// `renders/`, `recordings/` and `snaps/` are the person's work — but `.autosave/`, which
    /// belongs to the folder it was written for, and `cache/`, which the copy makes again on
    /// demand. A link out of the folder is left behind, and a link to one of its own files is
    /// copied as that file.
    ///
    /// A project whose folder was never written — the launch's scratch one, saved for the
    /// first time — has nothing to copy, and the copy is the save alone.
    ///
    /// A root that is this project's folder or inside it is refused before anything is
    /// written.
    pub fn fork_to(&self, root: PathBuf) -> Result<Self, LoadError> {
        if inside(&root, &self.root) {
            return Err(LoadError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "a project cannot be copied into its own folder",
            )));
        }
        if self.root.exists() {
            copy_dir(
                &self.root,
                &self.root,
                &root,
                &[AUTOSAVE, CACHE, crate::hold::LOCK],
            )
            .map_err(LoadError::Io)?;
        } else {
            std::fs::create_dir_all(&root).map_err(LoadError::Io)?;
        }
        Ok(Self {
            root,
            files: self.files.clone(),
            unread: self.unread.clone(),
            saved: self.saved,
            paintings: self.paintings.clone(),
            strangers: Arc::clone(&self.strangers),
            coming: Arc::default(),
            // What is being recorded goes on over a Save as.
            reels: self.reels.clone(),
            session: self.session.clone(),
            // The map and the Main Input are the project's, so they fork with it; an asset
            // the Main Input names is copied with the folder and resolves against the copy.
            midi: self.midi.clone(),
            main_input: self.main_input.clone(),
            put_away: self.put_away.clone(),
            // Whole, what is never saved too: the show goes on over a Save as.
            mixer: self.mixer.clone(),
            installation: self.installation.clone(),
            installation_saved: self.installation_saved.clone(),
        })
    }

    /// Write one workspace out on its own: the file, its picture, and its media.
    ///
    /// **Every node on the workspace goes, shared or not, as a plain node**, with every
    /// cable whose two ends are both here. That is the point of an export: the file works
    /// on its own, and being shown on three other workspaces is a fact about *this* rig
    /// rather than about the workspace. What stayed behind is the report's business, not a
    /// silence.
    ///
    /// **A timeline takes the patches it plays with it**, in its file, each whole.
    ///
    /// **A folder that is already a project takes the files into its own `workspaces/` and
    /// `assets/`**, so *export into that project* is the same gesture as *export to a
    /// folder*; the other project adopts the stray next time it is opened.
    ///
    /// # Errors
    /// No such workspace, or the files could not be written.
    pub fn export_workspace(
        &self,
        graph: &Graph,
        id: WorkspaceId,
        dest: &Path,
    ) -> Result<ExportReport, ExportError> {
        self.going_out(graph, id)?.write(dest, &Copies::default())
    }

    /// [`Self::export_workspace`] as far as it needs the graph: the rest is
    /// [written](Going::write), on another thread where there is much of it.
    ///
    /// # Errors
    /// No such workspace.
    pub fn going_out(&self, graph: &Graph, id: WorkspaceId) -> Result<Going, ExportError> {
        let workspace = graph
            .workspace(id)
            .ok_or(ExportError::NoSuchWorkspace(id))?;
        let file = WorkspaceFile::leaving(graph, workspace);
        let nodes: BTreeSet<NodeId> = file.every_node().map(|n| n.id).collect();
        let mut report = ExportReport {
            patches: file.patches.len(),
            ..ExportReport::default()
        };

        // The map is the project's, so nothing of it rides in a workspace file. Every
        // binding onto a node being exported is one the other end will not have.
        report.midi = self
            .midi
            .iter()
            .filter(|(_, b)| b.target.port().is_some_and(|p| nodes.contains(&p.node)))
            .count();

        // A cable with one end elsewhere has nowhere to go in a file that names only the
        // nodes it holds, and the other workspaces a node is on are the project's glue.
        for c in graph.connections() {
            let (from, to) = (nodes.contains(&c.from.node), nodes.contains(&c.to.node));
            if from != to {
                report.dropped_cables.push(format!(
                    "{}.{} to {}.{}",
                    c.from.node, c.from.key, c.to.node, c.to.key
                ));
            }
        }
        let gone = graph.played_by(id);
        for node in &nodes {
            let Some(n) = graph.get(*node) else { continue };
            let elsewhere: Vec<String> = n
                .workspaces
                .iter()
                .filter(|w| **w != id && !gone.contains(w))
                .filter_map(|w| graph.workspace(*w))
                .map(|w| w.name.clone())
                .collect();
            if !elsewhere.is_empty() {
                report.shared.push((*node, elsewhere));
            }
        }
        Ok(Going {
            file,
            report,
            from: self.asset_paths(),
            picture: (self.thumbnail_path(id)).filter(|p| folder::is_held(&self.root, p)),
        })
    }

    /// Take a `.ssw` into this project: fresh ids, its media copied in, and a report.
    ///
    /// Every node arrives through `insert_node` under an id from **this** project's counter
    /// and every cable inside the file is re-pointed to match, because a file's ids are
    /// stable once it is in a project and mean nothing outside one.
    ///
    /// A timeline's patches arrive with it, each on a workspace of its own before the timeline's,
    /// and its clips play them.
    ///
    /// Its media is looked for in the `assets/` beside the file — or in `../assets/` when
    /// the file is inside a `workspaces/` folder, which is where an export into a project
    /// put it — and copied in through [`Project::import_asset`], so the references land
    /// pointing at this project's own copies. One that cannot be found is reported and the
    /// option is left pointing at it: a `video` node with a missing file already says so.
    ///
    /// # Errors
    /// The file could not be read, or is not a workspace file.
    pub fn import_workspace(
        &self,
        file: &Path,
        graph: &mut Graph,
    ) -> Result<(WorkspaceId, ImportReport), LoadError> {
        let read = workspace::parse(&folder::read(file).map_err(LoadError::Io)?)?;
        let (name, assets) = (stem(file), assets_beside(file));
        Ok(self.bring_in(read, &name, &[&assets], (Ids::Fresh, None), graph))
    }

    /// [`Self::import_workspace`], but for the copying where there is much of it to do
    /// ([`copying::BIG`]): what its media will be called is settled and the workspace names it so,
    /// and the files are handed back to be [brought](Coming::bring) on another thread. None are
    /// where little was to be copied, and that is done.
    ///
    /// # Errors
    /// As [`Self::import_workspace`].
    pub fn import_workspace_ahead(
        &self,
        file: &Path,
        graph: &mut Graph,
    ) -> Result<(WorkspaceId, ImportReport, Vec<Coming>), LoadError> {
        let read = workspace::parse(&folder::read(file).map_err(LoadError::Io)?)?;
        let (name, assets) = (stem(file), assets_beside(file));
        let mut coming = Vec::new();
        let how = (Ids::Fresh, Some(&mut coming));
        let (id, report) = self.bring_in(read, &name, &[&assets], how, graph);
        Ok((id, report, coming))
    }

    /// Take a workspace file's text into this project, as [`Self::import_workspace`] takes a
    /// file: `name` is the workspace's where the file gives none, and `assets` is the folder
    /// its media is looked for in.
    ///
    /// **With no folder, every file it names is missing**, a painting's included: nothing is
    /// read from anywhere on its behalf. That is an example out of the binary
    /// ([`crate::examples`]), which names none.
    ///
    /// # Errors
    /// The text is not a workspace file.
    pub fn import_workspace_text(
        &self,
        text: &str,
        name: &str,
        assets: Option<&Path>,
        graph: &mut Graph,
    ) -> Result<(WorkspaceId, ImportReport), LoadError> {
        let read = workspace::parse(text)?;
        Ok(self.bring_in(read, name, assets.as_slice(), (Ids::Fresh, None), graph))
    }

    /// Put a workspace file of any kind into `graph`, with each file it names looked for in
    /// every one of these folders, the first that has it winning, and copied into this project, or
    /// put with those that are `coming` where there is somewhere to put them and much to copy.
    fn bring_in(
        &self,
        mut read: WorkspaceFile,
        name: &str,
        assets: &[&Path],
        (ids, coming): (Ids, Option<&mut Vec<Coming>>),
        graph: &mut Graph,
    ) -> (WorkspaceId, ImportReport) {
        let mut report = ImportReport {
            name: if read.name.is_empty() {
                name.to_owned()
            } else {
                read.name.clone()
            },
            nodes: read.every_node().count(),
            ..ImportReport::default()
        };

        // `assets/<name>` and nothing else: a file from elsewhere would name anything on this
        // machine and have it copied into a project that is handed on.
        let held = |file: &str| {
            let name = file.strip_prefix(ASSETS)?.strip_prefix('/')?;
            assets.iter().find_map(|a| folder::held_in(a, name))
        };
        let (_, named) = carry_media(&mut read, |_| None);
        let sources = named.into_iter().filter_map(|f| Some((held(&f)?, f)));
        let sources: BTreeMap<String, PathBuf> = sources.map(|(path, f)| (f, path)).collect();
        let own = self.root.join(ASSETS);
        let is_here = |source: &Path| source.parent().is_some_and(|p| same_folder(p, &own));
        let size = |source: &PathBuf| source.metadata().map_or(0, |m| m.len());
        let much: u64 = (sources.values().filter(|s| !is_here(s))).map(size).sum();
        let mut coming = coming.filter(|_| self.brings_behind(much));
        (report.assets, report.missing) = carry_media(&mut read, |file| {
            let source = sources.get(file)?;
            let Some(coming) = coming.as_mut().filter(|_| !is_here(source)) else {
                return self.import_asset(source).ok();
            };
            let one = Coming::new(&self.root, source).ok()?;
            let reference = one.reference();
            coming.push(one);
            Some(reference)
        });
        // Its paintings, read out of the folder it came with. Held in memory from here, they
        // are written into this project's `assets/` by its next save like any painting.
        for reference in painting_references(&read) {
            if assets
                .iter()
                .any(|a| painting_held(a, &reference).is_some())
            {
                report.assets.push(reference);
            } else {
                report.missing.push(reference);
            }
        }
        let unread = read_paintings(&mut read, assets);
        report.assets.sort();
        report.assets.dedup();

        let added = read.add_to(graph, name, ids);
        report.warnings = added.warnings;
        report.warnings.extend(unread);
        // An Output that arrives under a name another already goes out under takes a
        // ` copy`, as a pasted one does.
        let on = |w: &WorkspaceId| graph.on_workspace(*w).map(|(id, _)| id).collect::<Vec<_>>();
        let arrived: Vec<NodeId> = (added.patches.iter().chain([&added.workspace]))
            .flat_map(on)
            .collect();
        nodes::output::settle_names(graph, &arrived);
        report.patches = added.patches;
        (added.workspace, report)
    }

    /// Delete one asset and everything derived from it.
    ///
    /// **Refused while anything references it**, because a node pointing at a file the
    /// project no longer holds is a silent break: the usage list on the card is the answer
    /// to what to do about it. `cache/` goes with the file, since a transcode of something
    /// that is gone is bytes nobody will ever ask for.
    ///
    /// # Errors
    /// Something references it or a workspace that could not be read may, the reference is not
    /// one of this project's assets, it is in a folder that is a link out of the project, or the
    /// file could not be deleted. An asset that is itself a link goes, and what it leads to
    /// stays.
    pub fn remove_asset(&self, graph: &Graph, reference: &str) -> Result<(), String> {
        if self.main_input_uses(reference) {
            return Err(format!("{reference} is used by the Main Input"));
        }
        let users = asset_users(graph);
        if let Some(using) = users.get(reference).filter(|u| !u.is_empty()) {
            return Err(format!(
                "{reference} is used by {}",
                using
                    .iter()
                    .map(|(node, key)| {
                        let slug = graph.get(*node).map_or("node", |n| n.def.slug);
                        format!("{slug}{node}.{key}")
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        // A workspace that did not open still has its file, which may name this one.
        let quoted = serde_json::to_string(reference).map_err(|e| e.to_string())?;
        for (_, w) in &self.unread {
            let path = self.root.join(WORKSPACES).join(&w.file);
            if folder::read_held(&self.root, &path).map_or(true, |text| text.contains(&quoted)) {
                return Err(format!(
                    "{} could not be read, and may play {reference}",
                    w.file
                ));
            }
        }
        if reference
            .strip_prefix(ASSETS)
            .and_then(|r| r.strip_prefix('/'))
            .is_none()
        {
            return Err(format!("{reference} is not one of this project's assets"));
        }
        let path = self.resolve(reference);
        if !path
            .parent()
            .is_some_and(|p| folder::is_inside(&self.root, p))
        {
            return Err(format!(
                "{reference} is kept in a folder outside the project, so it is not removed"
            ));
        }
        // Before the file goes: what was derived from it is named after it, and the name
        // needs the file to still be there.
        let derived = crate::video::clip::cache_entries(&self.cache_dir(), &path);
        std::fs::remove_file(&path).map_err(|e| format!("{reference}: {e}"))?;
        if folder::own(&self.cache_dir()).is_err() {
            return Ok(());
        }
        for entry in derived {
            let _ = std::fs::remove_file(entry);
        }
        Ok(())
    }

    /// An empty file in `assets/` to be written to, called this or like it, by its reference and where
    /// it is.
    ///
    /// # Errors
    /// It cannot be made.
    pub(crate) fn new_asset(&self, name: &str) -> std::io::Result<(String, PathBuf)> {
        let dir = self.root.join(ASSETS);
        folder::own(&dir)?;
        std::fs::create_dir_all(&dir)?;
        let name = name.replace(|c: char| c.is_control() || "/\\:*?\"<>|".contains(c), "-");
        let kept = copying::Landing::take(&dir, name.trim_start_matches('.'));
        std::fs::File::create_new(kept.path())?;
        Ok((reference(kept.name()), kept.path().to_owned()))
    }

    /// Copy a file into `assets/` and hand back the reference that names it.
    ///
    /// Every way a file reaches a node goes through here: a drop on the window, the file
    /// button's dialog, an import on the project tab. The reference is
    /// `assets/<name>` with forward slashes, so the folder can be moved, zipped and sent and
    /// every reference inside it still resolves.
    ///
    /// A file already in this project's `assets/` is not copied again, and neither is one
    /// whose bytes are already there under another name: the same content is one asset. A
    /// name already taken gets a numeric suffix, so `clip.webm` from two folders becomes
    /// `clip.webm` and `clip-2.webm`.
    ///
    /// # Errors
    /// The file is not an ordinary one or could not be copied, or this project's `assets/` is a
    /// link out of it, which nothing is written through.
    pub fn import_asset(&self, source: &Path) -> std::io::Result<String> {
        self.import_asset_with(source, &Copies::default())
    }

    /// [`Self::import_asset`], as one of these copies.
    pub(crate) fn import_asset_with(
        &self,
        source: &Path,
        copies: &Copies,
    ) -> std::io::Result<String> {
        let dir = self.root.join(ASSETS);
        let name = file_name(source);
        if name.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("{} names no file", source.display()),
            ));
        }
        if source.parent().is_some_and(|p| same_folder(p, &dir)) {
            return Ok(reference(&name));
        }

        self.copy_in(source, None, copies)
    }

    /// Whether this project is the one in `root`, compared as folders rather than as
    /// spellings of a path.
    pub fn is_at(&self, root: &Path) -> bool {
        same_folder(&self.root, root)
    }

    /// The name of the asset holding these bytes already, if one does.
    ///
    /// Length is the cheap half of the comparison: a file of another size cannot be the same
    /// content, so only a candidate that could be is read.
    fn same_content(&self, dir: &Path, size: u64, print: u64) -> Option<String> {
        for asset in self.assets() {
            // One that is a link out of the project would not travel with it.
            let path = dir.join(&asset.name);
            if asset.size != size || !folder::is_held(&self.root, &path) {
                continue;
            }
            if fingerprint(&path).is_ok_and(|p| p == print) {
                return Some(asset.name);
            }
        }
        None
    }

    /// Where a reference names a file on this machine.
    ///
    /// A reference under `assets/` is joined onto the root natively, which is what makes a
    /// forward-slash reference mean the same thing wherever the folder is. Anything else —
    /// an absolute path somebody typed into the option by hand — is its own answer.
    ///
    /// A reference that would climb out of `assets/`, one to another machine, and one to what
    /// is never opened ([`folder::strangers`]) resolve to a file in `assets/` that is not there.
    /// One that is a link to media elsewhere on this machine resolves as any other: it is read
    /// where it is, and what copies or deletes asks [`Project::is_linked_out`] or `own_asset`.
    pub fn resolve(&self, reference: &str) -> PathBuf {
        resolve_in(&self.root, &self.strangers, reference)
    }

    /// Is this a reference under `assets/` to a file that is there, and out of the project
    /// through a link? It plays, and no copy of the project carries it.
    pub fn is_linked_out(&self, reference: &str) -> bool {
        reference
            .strip_prefix(ASSETS)
            .is_some_and(|r| r.starts_with('/'))
            && self.resolve(reference).is_file()
            && self.asset_paths().own_asset(reference).is_none()
    }

    /// The assets the patch and the Main Input name that [are linked out](Self::is_linked_out).
    pub fn linked_out(&self, graph: &Graph) -> Vec<String> {
        let mut used: BTreeSet<String> = asset_users(graph).into_keys().collect();
        used.extend(self.main_input.assets().map(str::to_string));
        used.retain(|reference| self.is_linked_out(reference));
        used.into_iter().collect()
    }

    /// Where the files derived from this project's media go: `cache/` beside `assets/`.
    ///
    /// In the project rather than in `$XDG_CACHE_HOME` because a transcode is minutes of
    /// hardware encoding, and a folder that carries its own opens on another machine at
    /// once. It is still a cache: nothing lists it, Save never touches it, and deleting it
    /// costs a re-import and nothing else.
    pub fn cache_dir(&self) -> PathBuf {
        self.root.join(CACHE)
    }

    /// Every file in `assets/`: see [`AssetPaths::assets`].
    pub fn assets(&self) -> Vec<AssetInfo> {
        self.asset_paths().assets()
    }
}

/// An autosave worth offering back: what [`Project::autosave_to_offer`] found and
/// [`Project::recover`] takes.
#[derive(Debug)]
pub struct Recovered {
    project: Project,
    graph: Graph,
    /// When it was written.
    pub when: std::time::SystemTime,
}

/// What an export wrote, and what it left behind.
///
/// The glue is about *this* rig — a cable to a node on another workspace, the other
/// workspaces a shared node is on, a MIDI binding — so none of it travels, and the report is
/// what makes that a statement rather than a silence. It goes to the status line and to the
/// log.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExportReport {
    /// The `.ssw` that was written.
    pub file: PathBuf,
    /// How many patches a timeline took with it.
    pub patches: usize,
    /// Cables with one end on a node that is not on this workspace, as `from.key to to.key`.
    pub dropped_cables: Vec<String>,
    /// Each node shown here *and* elsewhere, with the other workspaces' names.
    pub shared: Vec<(NodeId, Vec<String>)>,
    /// The media copied under `assets/` beside the file, as references.
    pub assets: Vec<String>,
    /// References to no file of this project's own, so nothing was copied for them: the file is
    /// gone, or is a link out of the project.
    pub missing: Vec<String>,
    /// MIDI bindings onto a node being exported. The map is the project's and no `.ssw`
    /// holds any of it, so every one of them stays behind.
    pub midi: usize,
}

impl std::fmt::Display for ExportReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "exported {}",
            self.file.file_name().map_or_else(
                || self.file.display().to_string(),
                |n| n.to_string_lossy().into_owned()
            )
        )?;
        f.write_str(&along(self.patches, self.assets.len()))?;
        let mut left = Vec::new();
        if !self.dropped_cables.is_empty() {
            left.push(format!("{} cable(s) elsewhere", self.dropped_cables.len()));
        }
        if !self.shared.is_empty() {
            left.push(format!("{} shared node(s)", self.shared.len()));
        }
        if !self.missing.is_empty() {
            left.push(format!("{} missing asset(s)", self.missing.len()));
        }
        if self.midi > 0 {
            left.push(format!("{} MIDI binding(s)", self.midi));
        }
        if !left.is_empty() {
            write!(f, "; left behind: {}", left.join(", "))?;
        }
        Ok(())
    }
}

/// Why a workspace could not be exported.
#[derive(Debug)]
pub enum ExportError {
    NoSuchWorkspace(WorkspaceId),
    File(LoadError),
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoSuchWorkspace(id) => write!(f, "no such workspace: {id}"),
            Self::File(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ExportError {}

/// What went or came with a workspace, as its report says it: nothing where nothing did.
fn along(patches: usize, assets: usize) -> String {
    let patches = match patches {
        0 => None,
        1 => Some("1 patch".to_owned()),
        n => Some(format!("{n} patches")),
    };
    let assets = (assets > 0).then(|| format!("{assets} asset(s)"));
    let both: Vec<String> = patches.into_iter().chain(assets).collect();
    if both.is_empty() {
        return String::new();
    }
    format!(" with {}", both.join(" and "))
}

/// What an import brought in, and what it could not find.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    /// The name the imported workspace arrived under.
    pub name: String,
    /// How many nodes the file described.
    pub nodes: usize,
    /// The workspaces a timeline's patches arrived on.
    pub patches: Vec<WorkspaceId>,
    /// The media copied into this project, as references into it.
    pub assets: Vec<String>,
    /// References the `assets/` beside the file did not hold. The option keeps the
    /// reference it had — a `video` node with a missing file already shows its error.
    pub missing: Vec<String>,
    /// What the file itself lost on the way in: an unknown node kind, a refused cable.
    pub warnings: Vec<LoadWarning>,
}

impl std::fmt::Display for ImportReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "imported {} ({} nodes)", self.name, self.nodes)?;
        f.write_str(&along(self.patches.len(), self.assets.len()))?;
        if !self.missing.is_empty() {
            write!(f, "; {} asset(s) not found", self.missing.len())?;
        }
        if !self.warnings.is_empty() {
            write!(
                f,
                "; {} warning(s) — {}",
                self.warnings.len(),
                self.warnings[0]
            )?;
        }
        Ok(())
    }
}

/// One of the project's files: in `assets/`, or one it [made](AssetInfo::is_made).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetInfo {
    pub name: String,
    /// Bytes on disk.
    pub size: u64,
    /// When it was written: an asset's is when it was brought in.
    pub modified: Option<std::time::SystemTime>,
    /// How many pictures a sequence is, one file to a picture. Zero for a file.
    pub frames: usize,
    /// What names it in the project: `assets/<name>`, which is what a node's option holds, or
    /// `renders/<name>`.
    pub reference: String,
}

/// Which nodes reference which asset, by walking every node's `Asset` options and the clips of
/// every timeline.
///
/// The node declares which of its options name files, so the walk asks rather than infers.
/// Reading it off the shape — an option with no choices holds a path — is what this did
/// before `OptionKind`, and it made every free-running string a file whether it was one or
/// not.
pub fn asset_users(graph: &Graph) -> BTreeMap<String, Vec<(NodeId, &'static str)>> {
    let mut out: BTreeMap<String, Vec<(NodeId, &'static str)>> = BTreeMap::new();
    for (id, node) in graph.iter() {
        // A painting's picture file is used by the node that painted it, which is what keeps
        // its card from offering to delete it.
        for (key, value) in &node.values {
            if let Some(painting) = value.painting() {
                out.entry(painting.file().to_string())
                    .or_default()
                    .push((id, *key));
            }
            for file in value.timeline().iter().flat_map(|t| t.assets()) {
                out.entry(file.to_owned()).or_default().push((id, *key));
            }
        }
        for option in node.def.options {
            if !option.is_asset() {
                continue;
            }
            match node.options.get(option.key) {
                Some(value) if !value.is_empty() => {
                    out.entry(value.clone()).or_default().push((id, option.key));
                }
                _ => {}
            }
        }
    }
    out
}

impl Assets for Project {
    fn resolve(&self, reference: &str) -> PathBuf {
        Project::resolve(self, reference)
    }

    fn is_coming(&self, reference: &str) -> bool {
        self.coming.contains(reference)
    }

    fn cache_dir(&self) -> PathBuf {
        Project::cache_dir(self)
    }
}

/// Where a reference points, as a value rather than as a borrow of the project.
///
/// The synth resolves asset references on a thread of its own and the project is the
/// editor's, so what crosses is this: the root, which is the whole of what
/// [`Project::resolve`] and [`Project::cache_dir`] read. Sent again whenever the project
/// being edited changes, which is the only time it can be wrong.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct AssetPaths {
    root: PathBuf,
    strangers: Arc<BTreeSet<String>>,
    coming: Arc<BTreeSet<String>>,
    /// What is being recorded in its nodes.
    reels: Reels,
}

impl Project {
    /// This project's asset paths, for the synth.
    pub fn asset_paths(&self) -> AssetPaths {
        AssetPaths {
            root: self.root.clone(),
            strangers: Arc::clone(&self.strangers),
            coming: Arc::clone(&self.coming),
            reels: self.reels.clone(),
        }
    }

    /// Say which files are still being copied into `assets/`, by the reference each will have.
    pub fn set_coming(&mut self, coming: BTreeSet<String>) {
        if *self.coming != coming {
            self.coming = Arc::new(coming);
        }
    }
}

impl AssetPaths {
    /// The same for what only plays its nodes beside the show, and for a film, which records for itself.
    #[must_use]
    pub fn with_reels(&self, reels: Reels) -> Self {
        Self {
            reels,
            ..self.clone()
        }
    }

    pub fn reels(&self) -> &Reels {
        &self.reels
    }

    /// The file a reference under `assets/` names, where it is there and in this project's
    /// folder: the only file that leaves with an export.
    fn own_asset(&self, reference: &str) -> Option<PathBuf> {
        reference.strip_prefix(ASSETS)?.strip_prefix('/')?;
        Some(self.resolve(reference)).filter(|p| folder::is_held(&self.root, p))
    }

    /// Every file in `assets/`, used or not, in name order, a link to one among them. An empty
    /// list where there is no folder yet, which is a project nobody has imported into.
    pub fn assets(&self) -> Vec<AssetInfo> {
        if self.strangers.contains("") {
            return Vec::new();
        }
        let Ok(entries) = std::fs::read_dir(self.root.join(ASSETS)) else {
            return Vec::new();
        };
        let mut out: Vec<AssetInfo> = entries
            .filter_map(Result::ok)
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                if copying::is_part(&name) || self.strangers.contains(&name) {
                    return None;
                }
                let it = std::fs::metadata(e.path())
                    .ok()
                    .filter(std::fs::Metadata::is_file)?;
                Some(AssetInfo {
                    size: it.len(),
                    modified: it.modified().ok(),
                    frames: 0,
                    reference: reference(&name),
                    name,
                })
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }
}

impl Assets for AssetPaths {
    fn resolve(&self, reference: &str) -> PathBuf {
        resolve_in(&self.root, &self.strangers, reference)
    }

    fn is_coming(&self, reference: &str) -> bool {
        self.coming.contains(reference)
    }

    fn cache_dir(&self) -> PathBuf {
        self.root.join(CACHE)
    }

    fn reel(&self, node: NodeId, nth: usize) -> Reeled {
        self.reels.of(node, nth)
    }
}

/// Where a reference points in the project at `root`: see [`Project::resolve`].
fn resolve_in(root: &Path, strangers: &BTreeSet<String>, reference: &str) -> PathBuf {
    let assets = root.join(ASSETS);
    let refused = || assets.join(format!("_{}", reference.replace(['/', '\\', ':'], "_")));
    match reference
        .strip_prefix(ASSETS)
        .and_then(|r| r.strip_prefix('/'))
    {
        Some(rest) if rest.split('/').all(folder::stays) && !is_strange(strangers, rest) => {
            let mut path = assets;
            path.extend(rest.split('/'));
            path
        }
        None if !folder::is_remote(Path::new(reference)) => PathBuf::from(reference),
        _ => refused(),
    }
}

/// Is this name in `assets/`, or a folder on the way to it, one of these?
fn is_strange(strangers: &BTreeSet<String>, name: &str) -> bool {
    !strangers.is_empty()
        && (strangers.contains("")
            || strangers.contains(name)
            || name
                .match_indices('/')
                .any(|(at, _)| strangers.contains(&name[..at])))
}

/// Every file a workspace file's nodes and clips name, each asked of `carry` once and renamed as
/// it says: the names they have now, and those it found nothing for.
fn carry_media(
    file: &mut WorkspaceFile,
    mut carry: impl FnMut(&str) -> Option<String>,
) -> (Vec<String>, Vec<String>) {
    let mut carried: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut rename = |file: &mut String| {
        let now = carried.entry(file.clone()).or_insert_with(|| carry(file));
        if let Some(now) = now {
            file.clone_from(now);
        }
    };
    for node in file.every_node_mut() {
        let options = nodes::find(&node.slug).map_or(&[][..], |def| def.options);
        for option in options.iter().filter(|option| option.is_asset()) {
            if let Some(file) = node.options.get_mut(option.key).filter(|v| !v.is_empty()) {
                rename(file);
            }
        }
        for value in node.values.values_mut() {
            if let crate::graph::Value::Timeline(timeline) = value {
                Arc::make_mut(timeline).repoint(|source| {
                    let mut source = source.clone();
                    rename(source.asset_mut()?);
                    Some(source)
                });
            }
        }
    }
    let missing = carried.iter().filter(|(_, now)| now.is_none());
    let missing = missing.map(|(file, _)| file.clone()).collect();
    (carried.into_values().flatten().collect(), missing)
}

/// Every painting a workspace file names, by the reference it names it with.
fn painting_references(file: &WorkspaceFile) -> Vec<String> {
    file.every_node()
        .flat_map(|n| n.values.values())
        .filter_map(crate::graph::Value::painting)
        .map(|p| p.file().to_string())
        .collect()
}

/// Where a painting's reference names a file in a folder of assets: `assets/<name>` with a
/// plain file name, and nothing else — a painting is never a path somebody typed.
fn painting_path(assets: &Path, reference: &str) -> Option<PathBuf> {
    let name = reference
        .strip_prefix(ASSETS)
        .and_then(|r| r.strip_prefix('/'))?;
    folder::is_plain(name).then(|| assets.join(name))
}

/// [`painting_path`], where the file is there and in the folder `assets` is in.
fn painting_held(assets: &Path, reference: &str) -> Option<PathBuf> {
    painting_path(assets, reference)?;
    folder::held_in(assets, reference.strip_prefix(ASSETS)?.strip_prefix('/')?)
}

/// Whether a reference has the name a save gives a painting, `assets/painting-<print>.png`:
/// the only files under `assets/` a save ever deletes, so a hand-edited workspace file naming
/// somebody's clip as a painting cannot have a save bin the clip.
pub(crate) fn is_painting_name(reference: &str) -> bool {
    reference
        .strip_prefix(ASSETS)
        .and_then(|r| r.strip_prefix("/painting-"))
        .and_then(|r| r.strip_suffix(".png"))
        .is_some_and(|print| print.len() == 16 && print.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Read every painting a workspace file names out of `assets`, in place: from here each one is
/// its pixels. One that cannot be read stays the name it was, opens as a blank canvas, and says
/// so.
///
/// One that is a link out of the project is read only where its name is its content, as a save
/// names it: a painting's pixels are written into the next save, and so into any copy of the
/// project, which a private picture somebody else's file links to must never be.
fn read_paintings(file: &mut WorkspaceFile, assets: &[&Path]) -> Vec<LoadWarning> {
    let mut warnings = Vec::new();
    for node in file.every_node_mut() {
        for value in node.values.values_mut() {
            let Some(painting) = value.painting().filter(|p| !p.is_read()) else {
                continue;
            };
            let reference = painting.file().to_string();
            let held = assets.iter().find_map(|a| painting_held(a, &reference));
            let is_held = held.is_some();
            let near = |a: &&Path| {
                let path = painting_path(a, &reference)?;
                (!folder::leads_away(a.parent()?, &path)).then_some(path)
            };
            let read = held
                .or_else(|| assets.iter().find_map(near))
                .ok_or_else(|| {
                    if assets.is_empty() {
                        "no assets/ came with it".to_string()
                    } else {
                        "not a painting in assets/".to_string()
                    }
                })
                .and_then(|path| crate::video::png::read(&path));
            match read {
                Ok(image) if image.width > 0 && image.height > 0 => {
                    let read =
                        crate::graph::Painting::new(image.width, image.height, image.rgba, 0);
                    if is_held || *read.file() == *reference {
                        *value = crate::graph::Value::Painting(read);
                    } else {
                        warnings.push(LoadWarning::UnreadPainting {
                            id: node.id,
                            file: reference,
                            reason: "it is a link to a picture outside the project".to_string(),
                        });
                    }
                }
                Ok(_) => warnings.push(LoadWarning::UnreadPainting {
                    id: node.id,
                    file: reference,
                    reason: "a picture of no size".to_string(),
                }),
                Err(reason) => warnings.push(LoadWarning::UnreadPainting {
                    id: node.id,
                    file: reference,
                    reason,
                }),
            }
        }
    }
    warnings
}

/// Write every painting in the graph that `assets` does not hold yet, and hand back the
/// reference of every painting it names. One still unread is named and not written: its file
/// is wherever it was read from.
fn write_paintings(graph: &Graph, assets: &Path) -> std::io::Result<BTreeSet<String>> {
    let mut named = BTreeSet::new();
    for (_, node) in graph.iter() {
        for value in node.values.values() {
            let Some(painting) = value.painting() else {
                continue;
            };
            if painting.is_read() {
                write_painting(painting, assets)?;
            }
            named.insert(painting.file().to_string());
        }
    }
    if !named.is_empty() && assets.is_dir() {
        crate::platform::dirs::sync(assets)?;
    }
    Ok(named)
}

/// One painting into `assets`, unless it is there already — its name is its content, so a
/// file of that name is that picture. Written beside itself, synced, then renamed into place,
/// so no reader ever finds half of one.
fn write_painting(painting: &crate::graph::Painting, assets: &Path) -> std::io::Result<()> {
    let Some((width, height, rgba)) = painting.pixels() else {
        return Ok(());
    };
    let Some(path) = painting_path(assets, painting.file()) else {
        return Ok(());
    };
    if path.is_file() {
        return Ok(());
    }
    folder::own(assets)?;
    std::fs::create_dir_all(assets)?;
    let staged = path.with_extension("png.tmp");
    folder::clear_the_way(&staged);
    let image = crate::video::png::Image {
        width,
        height,
        rgba: rgba.to_vec(),
    };
    let fail = |reason: String| std::io::Error::other(format!("{}: {reason}", path.display()));
    crate::video::png::write(&staged, &image).map_err(fail)?;
    // For writing, though nothing more is written: Windows flushes no handle that only reads.
    std::fs::File::options()
        .write(true)
        .open(&staged)?
        .sync_all()?;
    crate::platform::dirs::replace(&staged, &path)
}

/// The reference naming a file in `assets/`. Forward slashes, always: the reference is
/// written into a file that has to mean the same thing on another machine.
fn reference(name: &str) -> String {
    format!("{ASSETS}/{name}")
}

/// FNV-1a over a file's bytes, read a block at a time so a long clip is not held in memory.
fn fingerprint(path: &Path) -> std::io::Result<u64> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(path)?;
    let mut buffer = vec![0u8; 64 * 1024];
    let mut hash = FNV;
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            return Ok(hash);
        }
        hash = fnv(hash, &buffer[..n]);
    }
}

/// The hash FNV-1a starts from.
const FNV: u64 = 0xcbf2_9ce4_8422_2325;

/// `hash` carried on over `bytes`, by FNV-1a.
fn fnv(hash: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(hash, |hash, b| {
        (hash ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Are these the same folder? Compared after resolving both, so a relative root and an
/// absolute drop of a file already inside it are the same answer.
pub(crate) fn same_folder(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Is `path` the folder `dir` or somewhere under it? Compared after resolving both: `path` by
/// the longest part of it that is there, since it need not exist yet, and the rest of it by
/// its names, a `..` stepping up.
fn inside(path: &Path, dir: &Path) -> bool {
    use std::path::Component;
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let parts: Vec<Component> = path.components().collect();
    for there in (1..=parts.len()).rev() {
        let Ok(mut resolved) = parts[..there].iter().collect::<PathBuf>().canonicalize() else {
            continue;
        };
        for part in &parts[there..] {
            match part {
                Component::ParentDir => {
                    resolved.pop();
                }
                Component::CurDir => {}
                name => resolved.push(name),
            }
        }
        return resolved.starts_with(&dir);
    }
    path.starts_with(&dir)
}

/// Bring a loose `.ssw` into a project of its own, named after the file, under `into`.
///
/// The one case where "there is no file that is not in a project" has to be said by the
/// program: someone hands you a workspace, and it becomes something you can open.
///
/// Its media is still to be copied where there is much of it, as
/// [`Project::import_workspace_ahead`] says.
#[allow(clippy::type_complexity)]
pub fn import(
    file: &Path,
    into: &Path,
) -> Result<(Project, Graph, ImportReport, Vec<Coming>), LoadError> {
    let base = sanitize(&stem(file));
    let mut root = into.join(&base);
    let mut n = 1;
    while root.exists() {
        n += 1;
        root = into.join(format!("{base}-{n}"));
    }
    let mut project = Project::new(root);
    let mut graph = Graph::new();
    // Through the same import the project tab and a dropped file use, so a loose file
    // arrives with its media copied in and its ids remapped exactly as any other does.
    let empty = graph.default_workspace();
    let (id, report, coming) = project.import_workspace_ahead(file, &mut graph)?;
    // The workspace a new graph starts with is not what anybody asked for, and it holds
    // nothing: the import put every node on its own.
    graph.remove_workspace(empty);
    project.session.open.insert(id);
    project.session.active = Active::Workspace(id);
    project.save(&graph)?;
    Ok((project, graph, report, coming))
}

/// The project a path is inside, if it is inside one. A file in `workspaces/` opens the
/// project that holds it.
pub fn enclosing(path: &Path) -> Option<PathBuf> {
    let mut dir = if path.is_dir() {
        Some(path)
    } else {
        path.parent()
    };
    while let Some(here) = dir {
        if Project::is_project(here) {
            return Some(here.to_path_buf());
        }
        dir = here.parent();
    }
    None
}

/// Where projects live when the `projects_dir` preference says nothing: `supersilvia` in the
/// person's documents folder — `XDG_DOCUMENTS_DIR`, falling back to `$HOME/Documents`, on
/// Linux, and `~/Documents` on macOS. See [`crate::platform::dirs`] and
/// [`crate::preferences::Preferences::projects_dir`].
///
/// `None` means there is nowhere to put one, which is a machine with no `$HOME`.
pub fn default_projects_dir() -> Option<PathBuf> {
    Some(crate::platform::dirs::documents()?.join("supersilvia"))
}

/// Why the projects folder cannot be used, or `None` where it can: it is read, after being made
/// where `make` is set and it is not there. Without `make`, a folder that is not there yet is
/// no problem, since it is made when a project first needs it.
///
/// Nothing falls back to another folder: what failed is said, with the folder's whole path
/// and the system's reason, and on a Mac what to allow where it was not allowed.
pub fn projects_dir_problem(dir: &Path, make: bool) -> Option<String> {
    if make && let Err(e) = std::fs::create_dir_all(dir) {
        return Some(folder_problem("make", dir, &e));
    }
    match std::fs::read_dir(dir) {
        Ok(_) => None,
        Err(e) if !make && e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => Some(folder_problem("read", dir, &e)),
    }
}

/// `could not read the projects folder /x: Permission denied`, and what to allow where the
/// machine has something to say about it.
fn folder_problem(verb: &str, dir: &Path, e: &std::io::Error) -> String {
    let hint = match crate::platform::dirs::DENIED_HINT {
        Some(hint) if e.kind() == std::io::ErrorKind::PermissionDenied => format!(" — {hint}"),
        _ => String::new(),
    };
    format!(
        "could not {verb} the projects folder {}: {e}{hint}",
        dir.display()
    )
}

/// The name New project offers: `Untitled`, or the first `Untitled N` from 2 that is not in
/// `dir` already.
pub fn next_untitled(dir: &Path) -> String {
    let mut name = "Untitled".to_owned();
    let mut n = 1_u64;
    while dir.join(&name).exists() {
        n += 1;
        name = format!("Untitled {n}");
    }
    name
}

/// The folder the launch opens or makes where there is no recent project: the first of
/// `Untitled`, `Untitled 2`, … in `dir` that is a project, or is empty or not there. A folder
/// holding anything else is somebody's, and is passed over.
pub fn launch_root(dir: &Path) -> PathBuf {
    let mut root = dir.join("Untitled");
    let mut n = 1_u64;
    while !Project::is_project(&root)
        && root.exists()
        && !root.read_dir().is_ok_and(|mut d| d.next().is_none())
    {
        n += 1;
        root = dir.join(format!("Untitled {n}"));
    }
    root
}

/// The name Save as… offers a project called `name`: `name` where it is not in `dir`, and
/// otherwise the next free count after it — `Friday 2` for `Friday`, and `Friday 3` rather than
/// `Friday 2 2` for `Friday 2`.
pub fn next_copy(dir: &Path, name: &str) -> String {
    if !dir.join(name).exists() {
        return name.to_owned();
    }
    let (base, from) = match name.rsplit_once(' ') {
        Some((base, n)) if !base.is_empty() => {
            n.parse::<u32>().map_or((name, 1), |n| (base, u64::from(n)))
        }
        _ => (name, 1),
    };
    let mut n = from;
    loop {
        n += 1;
        let candidate = format!("{base} {n}");
        if !dir.join(&candidate).exists() {
            return candidate;
        }
    }
}

/// The folder a new project called `name` is made in, inside `dir`, or why it cannot be: no
/// name, a character a folder's name cannot hold on this machine, or a name already taken
/// there. Spaces at either end are not part of the name.
///
/// # Errors
/// The reason, as the New project window says it.
pub fn new_project_path(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Give the project a name.".to_owned());
    }
    if let Some(c) = name
        .chars()
        .find(|c| crate::platform::dirs::NOT_IN_NAMES.contains(c))
    {
        return Err(format!("A name cannot hold {}", c.escape_default()));
    }
    if name == "." || name == ".." {
        return Err(format!("A name cannot be {name}"));
    }
    let root = dir.join(name);
    if root.exists() {
        return Err(format!("There is already a folder called {name} here."));
    }
    Ok(root)
}

/// A workspace name as a file name: safe, short, and never empty.
///
/// Anything that is not a letter, a digit, a space or one of `-_.` becomes `-`, since a
/// name is typed by a person and a path separator in one would write somewhere else. A name
/// Windows keeps for a device takes a `_` before it, on every machine, since a project travels.
pub(crate) fn sanitize(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.') {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
        if out.chars().count() >= NAME_LIMIT {
            break;
        }
    }
    let out = out.trim().trim_matches('.').trim().to_string();
    if out.is_empty() {
        "workspace".to_string()
    } else if folder::is_reserved(&out) {
        format!("_{out}")
    } else {
        out
    }
}

/// A file name as a filesystem that ignores case compares it: two names that fold to the same
/// one are one file on Windows and on most Macs. Character by character through upper case,
/// so `Σ`, `σ` and `ς` are one.
fn folded(name: &str) -> String {
    name.chars()
        .flat_map(char::to_uppercase)
        .flat_map(char::to_lowercase)
        .collect()
}

/// Do these two names mean one file in `dir`? The same name does; two that differ only in case
/// do where the filesystem says so.
fn same_file(dir: &Path, a: &str, b: &str) -> bool {
    a == b || (folded(a) == folded(b) && same_folder(&dir.join(a), &dir.join(b)))
}

/// A file name derived from a workspace name, with a numeric suffix where the plain one is
/// already spoken for, in any case. Two workspaces called Tunnel, or one Tunnel and one
/// tunnel, get `Tunnel.ssw` and a `-2`.
fn unique_file_name(name: &str, taken: &HashSet<String>) -> String {
    let taken: HashSet<String> = taken.iter().map(|t| folded(t)).collect();
    let base = sanitize(name);
    let mut candidate = format!("{base}.{}", workspace::EXTENSION);
    let mut n = 1;
    while taken.contains(&folded(&candidate)) {
        n += 1;
        candidate = format!("{base}-{n}.{}", workspace::EXTENSION);
    }
    candidate
}

/// Where a workspace file's own media sits: the `assets/` beside it, or `../assets/` where
/// the file is inside a `workspaces/` folder, which is where an export into a project put
/// it. Both of them mean *the project this file came out of*.
fn assets_beside(file: &Path) -> PathBuf {
    let dir = file.parent().unwrap_or(Path::new("."));
    if dir.file_name().is_some_and(|n| n == WORKSPACES)
        && let Some(root) = dir.parent()
    {
        return root.join(ASSETS);
    }
    dir.join(ASSETS)
}

/// Put a committed save's workspace files in place.
///
/// Each `<file>.<save>.tmp` of the listed files is renamed over its file, then each file the
/// save removed from this folder is deleted with its picture, then every other temporary workspace file up to
/// this save's number is deleted. One of a later save is [`set_aside`]'s.
fn finish<'a>(
    dir: &Path,
    save: u64,
    listed: impl Iterator<Item = &'a str>,
    removed: &[String],
    after_each: &mut dyn FnMut() -> std::io::Result<()>,
) -> std::io::Result<()> {
    let listed: HashSet<&str> = listed.collect();
    for file in &listed {
        let staged = dir.join(staged_name(file, save));
        if staged.exists() {
            crate::platform::dirs::replace(&staged, &dir.join(file))?;
            after_each()?;
        }
    }
    for file in removed
        .iter()
        .filter(|f| is_workspace_file(dir, f))
        .filter(|f| !listed.iter().any(|l| same_file(dir, l, f)))
    {
        let _ = std::fs::remove_file(dir.join(file));
        let _ = std::fs::remove_file(dir.join(thumbnail_name(file)));
    }
    for entry in std::fs::read_dir(dir)?.filter_map(Result::ok) {
        if staged_parts(&entry.file_name().to_string_lossy()).is_some_and(|(_, n)| n <= save) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    Ok(())
}

/// Where a save numbered `save` writes a workspace file before it is committed.
fn staged_name(file: &str, save: u64) -> String {
    format!("{file}.{save}.tmp")
}

/// The file and the save a name [`staged_name`] makes is for; `None` for any other name.
fn staged_parts(name: &str) -> Option<(&str, u64)> {
    let (file, save) = name.strip_suffix(".tmp")?.rsplit_once('.')?;
    has_extension(file).then_some(file).zip(save.parse().ok())
}

/// Does the project file mean a workspace file in `dir` by this: the name of one, and never a
/// path to one? The only files an open or a save reads, renames or deletes by name.
fn is_workspace_file(dir: &Path, name: &str) -> bool {
    has_extension(name) && folder::names_one_in(dir, name)
}

/// Is this a workspace file's name?
fn has_extension(name: &str) -> bool {
    name.ends_with(&format!(".{}", workspace::EXTENSION))
}

/// A path in the project at `root` as its files write one: from the root, forward slashes.
fn name_from(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Is this a file that is not there, rather than one that is and cannot be read?
fn is_missing(e: &LoadError) -> bool {
    matches!(e, LoadError::Io(e) if e.kind() == std::io::ErrorKind::NotFound)
}

/// Move the workspace files of a save later than `save`, the one the project file commits,
/// into a folder of their own under [`UNFINISHED`], where no save deletes them, and say so.
///
/// They are what a save that was cut off or refused had written by then, which may be some of
/// its files or all of them. The folder is laid out as a project's is, so [`UnfinishedSave`]
/// opens it.
fn set_aside(root: &Path, save: u64) -> Option<LoadWarning> {
    let dir = root.join(WORKSPACES);
    let names: Vec<String> = names_in(&dir)
        .into_iter()
        .filter(|n| staged_parts(n).is_some_and(|(_, n)| n > save))
        .collect();
    let last = names
        .iter()
        .filter_map(|n| staged_parts(n))
        .map(|p| p.1)
        .max()?;
    let folder = unfinished_folder(root, &format!("save-{last}"));
    let to = root.join(&folder).join(WORKSPACES);
    let made = folder::own(&root.join(UNFINISHED)).and_then(|()| std::fs::create_dir_all(&to));
    let moved = made.and_then(|()| {
        names
            .iter()
            .try_for_each(|name| crate::platform::dirs::replace(&dir.join(name), &to.join(name)))
    });
    Some(LoadWarning::UnfinishedSave {
        folder,
        failed: moved.err().map(|e| e.to_string()),
    })
}

/// The same for `.autosave/`, moved whole with the paintings in it, where its own manifest
/// never landed and a workspace file in it says something none of the project's own does: the
/// next autosave would empty it.
fn set_autosave_aside(root: &Path) -> Option<LoadWarning> {
    let from = root.join(AUTOSAVE);
    if Project::is_project(&from) || from.is_symlink() {
        return None;
    }
    let texts = |dir: PathBuf, wanted: fn(&str) -> bool| -> HashSet<Option<String>> {
        names_in(&dir)
            .iter()
            .filter(|n| wanted(n))
            .map(|n| folder::read_held(root, &dir.join(n)).ok())
            .collect()
    };
    let staged = texts(from.join(WORKSPACES), |n| staged_parts(n).is_some());
    let saved = texts(root.join(WORKSPACES), |n| staged_parts(n).is_none());
    // One that cannot be read is kept: nothing says it is saved.
    if staged
        .iter()
        .all(|text| text.is_some() && saved.contains(text))
    {
        return None;
    }
    let folder = unfinished_folder(root, "autosave");
    let moved = folder::own(&root.join(UNFINISHED))
        .and_then(|()| std::fs::create_dir_all(root.join(UNFINISHED)))
        .and_then(|()| crate::platform::dirs::replace(&from, &root.join(&folder)));
    Some(LoadWarning::UnfinishedSave {
        folder,
        failed: moved.err().map(|e| e.to_string()),
    })
}

/// A folder under [`UNFINISHED`] that is not there, called `name` or the next free count after
/// it, from the project's root.
fn unfinished_folder(root: &Path, name: &str) -> String {
    let mut folder = format!("{UNFINISHED}/{name}");
    let mut n = 1;
    while root.join(&folder).exists() {
        n += 1;
        folder = format!("{UNFINISHED}/{name}-{n}");
    }
    folder
}

/// What a save that never committed left in a folder with no project file: a first save cut
/// off, or refused at its last step. Read whole when found; the folder is never written.
#[derive(Debug)]
pub struct UnfinishedSave {
    source: PathBuf,
    /// The workspaces with something on them, each its file's stem and text: the newest copy
    /// of each that can be read.
    workspaces: Vec<(String, String)>,
    /// The files with no copy that can be read.
    unread: Vec<String>,
    /// When the newest of the files was written.
    when: std::time::SystemTime,
}

impl UnfinishedSave {
    /// The unfinished save in this folder: in its own `workspaces/`, and in its `.autosave/`,
    /// whose files count whether or not that committed. `None` where it is a project, or
    /// neither holds one.
    pub fn find(source: &Path) -> Option<Self> {
        if Project::is_project(source) {
            return None;
        }
        // Each folder counts its saves for itself, so the newest copy is the one written last.
        let mut copies: BTreeMap<String, Vec<(std::time::SystemTime, u64, PathBuf)>> =
            BTreeMap::new();
        for (dir, autosave) in [
            (source.join(WORKSPACES), false),
            (source.join(AUTOSAVE).join(WORKSPACES), true),
        ] {
            for name in names_in(&dir) {
                let committed = autosave && has_extension(&name);
                let Some((file, save)) =
                    staged_parts(&name).or(committed.then_some((name.as_str(), 0)))
                else {
                    continue;
                };
                let path = dir.join(&name);
                let when = std::fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                let copies = copies.entry(file.to_owned()).or_default();
                copies.push((when, save, path));
            }
        }
        if copies.is_empty() {
            return None;
        }
        let mut found = Self {
            source: source.to_path_buf(),
            workspaces: Vec::new(),
            unread: Vec::new(),
            when: std::time::UNIX_EPOCH,
        };
        for (file, mut copies) in copies {
            copies.sort_unstable_by(|a, b| b.cmp(a));
            let read = copies.iter().find_map(|(when, _, path)| {
                let text = folder::read_held(source, path).ok()?;
                let empty = workspace::parse(&text).ok()?.nodes.is_empty();
                Some((text, empty, *when))
            });
            match read {
                Some((text, false, when)) => {
                    found.when = found.when.max(when);
                    found.workspaces.push((stem(Path::new(&file)), text));
                }
                Some((_, true, _)) => {}
                None => found.unread.push(file),
            }
        }
        Some(found)
    }

    /// Every unfinished save the launch looks for that has something in it and is not in
    /// `into`'s [`RECOVERED`], oldest first: `Untitled` in the projects folder `into`, and the
    /// scratch folders in the system's `temp` folder that are this user's own. Two holding the same thing are one.
    pub fn at_launch(into: &Path, temp: &Path) -> Vec<Self> {
        let scratch = names_in(temp)
            .into_iter()
            .filter(|n| n.starts_with(SCRATCH))
            .map(|n| temp.join(n))
            // On Linux every user of the machine writes in the one temp folder.
            .filter(|dir| crate::platform::dirs::is_ours(dir));
        let mut found: Vec<Self> = std::iter::once(into.join("Untitled"))
            .chain(scratch)
            .filter_map(|source| Self::find(&source))
            .filter(|save| !save.is_empty())
            .collect();
        found.sort_by(|a, b| (a.when, &a.source).cmp(&(b.when, &b.source)));
        let recovered = folder::read(&into.join(RECOVERED)).unwrap_or_default();
        let mut seen: HashSet<String> = recovered.lines().map(str::to_owned).collect();
        found.retain(|save| seen.insert(save.print()));
        found
    }

    pub fn is_empty(&self) -> bool {
        self.workspaces.is_empty()
    }

    /// How many workspaces it holds with something on them.
    pub fn len(&self) -> usize {
        self.workspaces.len()
    }

    /// What it holds, as [`RECOVERED`] names it: a hash of every workspace's name and text.
    fn print(&self) -> String {
        let hash = self.workspaces.iter().fold(FNV, |hash, (name, text)| {
            fnv(fnv(fnv(hash, name.as_bytes()), &[0]), text.as_bytes())
        });
        format!("{hash:016x}")
    }

    /// Bring it into a new project in `into`, much as a loose file is imported, and hand
    /// back that project's folder with what there is to say about it. It is noted in
    /// [`RECOVERED`], so no launch brings it in again.
    ///
    /// # Errors
    /// Nothing could be written in `into`. What was made of the new project is deleted.
    pub fn recover(&self, into: &Path) -> Result<(PathBuf, Vec<LoadWarning>), LoadError> {
        use std::io::Write as _;
        // Opened before anything is made: with nowhere to note it, every launch would make
        // another copy.
        let mut note = std::fs::File::options()
            .create(true)
            .append(true)
            .open(into.join(RECOVERED))
            .map_err(LoadError::Io)?;
        // Kept by a project for a later save, or in the temp folder, or in a folder of its own.
        let around = enclosing(&self.source);
        let name = match &around {
            Some(project) => format!("{} recovered", file_name(project)),
            None if file_name(&self.source).starts_with(SCRATCH) => "Recovered".to_owned(),
            None => format!("{} recovered", file_name(&self.source)),
        };
        let root = into.join(next_copy(into, &name));
        // A painting is beside the files that name it, the autosave's in the autosave, and media
        // is the project's.
        let assets = [
            self.source.join(AUTOSAVE).join(ASSETS),
            self.source.join(ASSETS),
            around.as_ref().unwrap_or(&self.source).join(ASSETS),
        ];
        let made = self
            .write_into(&root, &assets.each_ref().map(PathBuf::as_path))
            .and_then(|warnings| {
                writeln!(note, "{}", self.print()).map_err(LoadError::Io)?;
                Ok(warnings)
            });
        match made {
            Ok(warnings) => Ok((root, warnings)),
            Err(e) => {
                let _ = remove_dir(&root);
                Err(e)
            }
        }
    }

    fn write_into(&self, root: &Path, assets: &[&Path]) -> Result<Vec<LoadWarning>, LoadError> {
        let mut project = Project::new(root.to_path_buf());
        let mut graph = Graph::new();
        let empty = graph.default_workspace();
        let mut warnings = vec![LoadWarning::Recovered {
            project: file_name(root),
            from: self.source.clone(),
            unread: self.unread.clone(),
        }];
        for (name, text) in &self.workspaces {
            // Under the ids they had, since a timeline names the patches of the other files.
            let read = workspace::parse(text)?;
            let (id, report) = project.bring_in(read, name, assets, (Ids::Keep, None), &mut graph);
            project.session.open.insert(id);
            warnings.extend(report.warnings);
        }
        graph.remove_workspace(empty);
        project.session.active = Active::Workspace(graph.default_workspace());
        project.save(&graph)?;
        Ok(warnings)
    }
}

/// Write a file whole and wait until it is on the disk.
fn write_synced(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut file = folder::create(path)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()
}

/// Delete a folder and everything in it; one that is not there is already gone.
pub fn remove_dir(dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// A workspace file's name, as the picture beside it: `Tunnel.ssw` becomes `Tunnel.png`.
fn thumbnail_name(file: &str) -> String {
    let stem = file
        .rsplit_once('.')
        .map_or(file, |(stem, _)| stem)
        .to_string();
    format!("{stem}.png")
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Copy a folder and everything under it but the entries of its own named in `skip`. What
/// Save as does before it saves, skipping the autosave and the cache. A link to a file under
/// `root` is copied as that file; any other link, and anything that is not a file, is skipped.
fn copy_dir(root: &Path, from: &Path, to: &Path, skip: &[&str]) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if skip.iter().any(|s| name == *s) || copying::is_part(&name.to_string_lossy()) {
            continue;
        }
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(root, &entry.path(), &target, &[])?;
        } else if folder::is_held(root, &entry.path()) {
            std::fs::copy(entry.path(), target)?;
        } else {
            log::warn!(
                "not copied, not a file of the project: {}",
                entry.path().display()
            );
        }
    }
    Ok(())
}
