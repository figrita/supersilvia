// SPDX-License-Identifier: AGPL-3.0-or-later

//! The media around the document: the asset list, the pictures on the cards, the file
//! dialog in flight, the status line, and the offline render's bookkeeping.
//!
//! [`Media`] reads the disk and a worker's channel and never the graph's state beyond what
//! it is handed: which workspaces there are, which project the files are in, which snapshot
//! a picture or an outcome arrived on. Every one of its reads happens off the frame — a
//! dialog and a poster each on a thread of their own, a thumbnail read back by the renderer
//! a frame or two after a save asked — so nothing here costs the show a frame.

use super::files::FileAsk;
use super::render::Outcome;
use crate::graph::{Graph, NodeId, WorkspaceId};
use crate::project::{AssetInfo, Project};
use crate::synth::Snapshot;
use crate::timeline::Shape;
use crate::video::look::{self, Kind, Shapes};
use crate::video::png::Image;
use eframe::egui;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

/// Read a PNG off disk and hand it to egui as a texture. `None` where there is no file, it is
/// not a PNG, or it is larger than a texture may be: a card with no picture draws its placeholder.
fn load_picture(ctx: &egui::Context, path: &std::path::Path) -> Option<egui::TextureHandle> {
    let image = crate::video::png::read(path).ok()?;
    texture(ctx, &path.display().to_string(), &image)
}

/// A picture as egui draws one.
pub(super) fn colors(image: &Image) -> egui::ColorImage {
    let size = [image.width as usize, image.height as usize];
    egui::ColorImage::from_rgba_unmultiplied(size, &image.rgba)
}

/// A picture as a texture, unless it is larger than one may be.
fn texture(ctx: &egui::Context, name: &str, image: &Image) -> Option<egui::TextureHandle> {
    let fits = image.width.max(image.height) as usize <= ctx.input(|i| i.max_texture_side);
    fits.then(|| ctx.load_texture(name, colors(image), egui::TextureOptions::LINEAR))
}

/// How long the project tab's listing stands before the folders are read again.
const RELIST: std::time::Duration = std::time::Duration::from_secs(1);

/// The folders read once: whose project, its assets, and what it has made.
type Listing = (PathBuf, Vec<AssetInfo>, Vec<AssetInfo>);

/// What was found out about one file, where it is one with something to find out.
type Measured = Option<Result<(Shape, Option<String>), String>>;

#[derive(Default)]
pub(super) struct Media {
    /// Every file in `assets/`, as the canvas's file picker offers them.
    ///
    /// Cached rather than read where it is wanted: the canvas asks for it every frame and
    /// this is a directory listing. What keeps it true is that the folder has exactly four
    /// ways to change — an import, a removal, a workspace arriving with media, and the
    /// project being replaced — and each one refreshes it.
    assets: Vec<AssetInfo>,
    /// What the project has made, as the project tab last listed it.
    made: Vec<AssetInfo>,
    /// The folders being read for the project tab, and when they last were.
    listing: Option<Receiver<Listing>>,
    listed: Option<std::time::Instant>,
    /// The file being looked at for its picture, and the one being measured.
    ///
    /// One at a time. Each is a GStreamer pipeline decoding a real file, and a folder of twenty
    /// clips is not a reason to open twenty of them at once while the show is running. They are
    /// apart because a picture of a long sound is the whole of it decoded, and its length is
    /// known at once.
    look: Option<(String, Receiver<Option<Image>>)>,
    measuring: Option<(String, Receiver<Measured>)>,
    /// Each workspace's picture as a texture, loaded from disk once and forgotten when a
    /// save rewrites it. `None` where there is no file: the card draws its placeholder.
    thumbnails: HashMap<WorkspaceId, Option<egui::TextureHandle>>,
    /// The same for a file, keyed by its reference: `None` for one there is no picture of, a
    /// font, or a clip whose codec this machine cannot decode, so it is looked at once.
    asset_thumbnails: HashMap<String, Option<egui::TextureHandle>>,
    /// How long, how large and how fast each file is, once it has been measured.
    shapes: Shapes,
    /// Why a clip's picture is not seen, of the measured ones that have one no decoder here reads.
    unseen: HashMap<String, String>,
    /// Workspaces whose picture a save asked for, and the Output that will supply it.
    ///
    /// A save marks them and moves on; the renderer reads each one back a frame or two
    /// later, the way a tap is collected. **Nothing on the frame thread waits on the GPU**,
    /// so a save never costs a frame.
    thumbnails_pending: BTreeMap<WorkspaceId, NodeId>,
    /// Frames left before a picture that never landed is given up on. A backstop: an Output
    /// that stops rendering between the request and the answer would otherwise leave the
    /// status line saying *pending* for the rest of the session.
    thumbnails_deadline: u32,
    /// An open file dialog, waiting on its own thread. `Some` also means "a dialog is
    /// already up", which is what stops a second one being opened behind it.
    pending_file: Option<(FileAsk, Receiver<Option<PathBuf>>)>,
    /// The result of the last save or load, for the status line.
    file_status: String,
    /// The file the status line is about, where it offers to show it: a Snap's picture, a
    /// render's film or folder. Cleared by every other line.
    status_shows: Option<PathBuf>,
    /// Whether the status line says something failed, which the Status box draws in the
    /// accent. Cleared by every other line.
    status_failed: bool,
    /// Failures said since `App` last heard them, oldest first: each one toasts and joins the
    /// problems list. See [`App::fail`](super::App::fail).
    unheard: Vec<String>,
    /// A render has been asked for and its outcome has not come back. The document is
    /// closed on the frame the button is pressed rather than a tick later. The render
    /// itself is the synth's — see [`crate::synth::offline`].
    render_asked: bool,
    /// How many renders have been asked for. An outcome is this render's only if it carries
    /// this number.
    render_seq: u64,
    /// Where the render in progress is writing, and how the last one ended.
    render_destination: Option<PathBuf>,
    /// The Output it is, or was, of.
    render_output: Option<NodeId>,
    render_outcome: Option<Outcome>,
    /// The live recordings asked for and how each Output's last one ended. The recording
    /// itself is the synth's — see [`crate::synth::record`].
    pub(super) records: super::record::Records,
}

impl Media {
    /// What the status line says.
    pub(super) fn status(&self) -> &str {
        &self.file_status
    }

    pub(super) fn set_status(&mut self, status: impl Into<String>) {
        self.file_status = status.into();
        self.status_shows = None;
        self.status_failed = false;
    }

    /// A line saying something failed: the status line says it, and it waits for `App` to
    /// toast it and list it. Every failure that reaches the status line comes through here.
    pub(super) fn fail(&mut self, status: impl Into<String>) {
        let status = status.into();
        self.set_status(status.clone());
        self.status_failed = true;
        self.unheard.push(status);
    }

    /// Whether the status line says something failed.
    pub(super) fn status_failed(&self) -> bool {
        self.status_failed
    }

    /// The failures said since the last call, oldest first.
    pub(super) fn take_unheard(&mut self) -> Vec<String> {
        std::mem::take(&mut self.unheard)
    }

    /// A line about a file that was just written, which the status line offers to show.
    pub(super) fn set_status_showing(&mut self, status: impl Into<String>, file: PathBuf) {
        self.file_status = status.into();
        self.status_shows = Some(file);
        self.status_failed = false;
    }

    /// The file the status line offers to show, if it offers one.
    pub(super) fn status_shows(&self) -> Option<&std::path::Path> {
        self.status_shows.as_deref()
    }

    /// Every file in `assets/`.
    pub(super) fn assets(&self) -> &[AssetInfo] {
        &self.assets
    }

    /// Read `assets/` again: one of the four ways it changes has just happened.
    pub(super) fn refresh_assets(&mut self, project: &Project) {
        self.assets = project.assets();
    }

    /// What the project has made, newest first, once the project tab has listed it.
    pub(super) fn made(&self) -> &[AssetInfo] {
        &self.made
    }

    /// How long, how large and how fast each file is, or why it cannot be read, once it has been
    /// measured.
    pub(super) fn shapes(&self) -> &Shapes {
        &self.shapes
    }

    /// How long a file plays, once that is known.
    pub(super) fn seconds(&self, reference: &str) -> Option<f64> {
        self.shapes.get(reference)?.as_ref().ok()?.seconds
    }

    /// Why a file that has been measured is not all here: it cannot be read, or its picture cannot.
    pub(super) fn trouble(&self, reference: &str) -> Option<&String> {
        match self.shapes.get(reference)? {
            Ok(_) => self.unseen.get(reference),
            Err(why) => Some(why),
        }
    }

    /// Each asset's picture, where one has been made.
    pub(super) fn asset_thumbnails(&self) -> &HashMap<String, Option<egui::TextureHandle>> {
        &self.asset_thumbnails
    }

    /// Each workspace's picture, where one has been read.
    pub(super) fn thumbnails(&self) -> &HashMap<WorkspaceId, Option<egui::TextureHandle>> {
        &self.thumbnails
    }

    /// The project was replaced: a project carries its own pictures and its own media, so
    /// nothing from the last one may survive.
    pub(super) fn forget_project(&mut self, project: &Project) {
        self.thumbnails.clear();
        self.asset_thumbnails.clear();
        self.shapes.clear();
        (self.look, self.measuring) = (None, None);
        self.made.clear();
        (self.listing, self.listed) = (None, None);
        self.thumbnails_pending.clear();
        self.records.forget_project();
        self.refresh_assets(project);
    }

    /// An asset left the project, and its picture with it.
    pub(super) fn forget_asset(&mut self, reference: &str, project: &Project) {
        self.asset_thumbnails.remove(reference);
        self.shapes.remove(reference);
        // One being looked at or listed now is of the folder as it was.
        (self.look, self.measuring, self.listing) = (None, None, None);
        self.made.retain(|f| f.reference != reference);
        self.listed = None;
        self.refresh_assets(project);
    }

    /// The file of this name is another one now, or is back: it is looked at and measured again.
    pub(super) fn look_again(&mut self, reference: &str) {
        self.asset_thumbnails.remove(reference);
        self.shapes.remove(reference);
        self.measuring.take_if(|(at, _)| at == reference);
    }

    /// A file has another name, and keeps its picture.
    pub(super) fn rename_asset(&mut self, from: &str, to: &str, project: &Project) {
        let picture = self.asset_thumbnails.remove(from);
        let (shape, unseen) = (self.shapes.remove(from), self.unseen.remove(from));
        for file in &mut self.made {
            if file.reference == from {
                to.clone_into(&mut file.reference);
                to.rsplit('/')
                    .next()
                    .unwrap_or(to)
                    .clone_into(&mut file.name);
            }
        }
        self.forget_asset(from, project);
        if let Some(picture) = picture {
            self.asset_thumbnails.insert(to.to_owned(), picture);
        }
        if let Some(shape) = shape {
            self.shapes.insert(to.to_owned(), shape);
        }
        if let Some(why) = unseen {
            self.unseen.insert(to.to_owned(), why);
        }
    }

    /// Read at most one workspace's picture off disk per frame, and look at one file at a time.
    ///
    /// One, because reading a PNG is a GStreamer pipeline: doing every card's on the frame
    /// a project tab first appears would be the one thing the UI is not allowed to do, which
    /// is cost the render a frame. A card with nothing yet draws its placeholder, and has
    /// its picture the frame after. A file's is read, decoded and made small on a worker, and
    /// kept in `cache/` where the transcode and the soundtrack already are.
    pub(super) fn load_one_picture(
        &mut self,
        ctx: &egui::Context,
        graph: &Graph,
        project: &Project,
    ) {
        self.collect_look(ctx);
        let wanted = graph
            .workspaces()
            .iter()
            .map(|w| w.id)
            .find(|id| !self.thumbnails.contains_key(id));
        if let Some(id) = wanted {
            let texture = project
                .thumbnail_path(id)
                .and_then(|path| load_picture(ctx, &path));
            self.thumbnails.insert(id, texture);
            return;
        }
        if self.look.is_some() {
            return;
        }
        let Some(file) = (self.assets.iter())
            .chain(&self.made)
            .find(|f| !self.asset_thumbnails.contains_key(&f.reference))
        else {
            return;
        };
        let (paths, file) = (project.asset_paths(), file.clone());
        let (cache, reference) = (project.cache_dir(), file.reference.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(look::poster(&cache, &paths.face(&file), file.kind()));
            wake.request_repaint();
        });
        self.look = Some((reference, rx));
    }

    /// Take a finished look at a file, if one finished. Never waits. A worker that died without
    /// answering found nothing.
    fn collect_look(&mut self, ctx: &egui::Context) {
        let Some((reference, rx)) = self.look.take() else {
            return;
        };
        let image = match rx.try_recv() {
            Err(TryRecvError::Empty) => {
                self.look = Some((reference, rx));
                return;
            }
            Ok(image) => image,
            Err(TryRecvError::Disconnected) => None,
        };
        let texture = image.and_then(|image| texture(ctx, &reference, &image));
        self.asset_thumbnails.insert(reference, texture);
    }

    /// Find out how long, how large and how fast one file is at a time, off the frame: the ones
    /// `first` names before the rest. Never waits.
    pub(super) fn measure(&mut self, ctx: &egui::Context, project: &Project, first: &[String]) {
        if let Some((reference, rx)) = self.measuring.take() {
            let shape = match rx.try_recv() {
                Err(TryRecvError::Empty) => {
                    self.measuring = Some((reference, rx));
                    return;
                }
                Ok(shape) => shape,
                Err(TryRecvError::Disconnected) => None,
            };
            let unread = || Err(format!("{reference} could not be read"));
            let shape = shape.unwrap_or_else(unread).map(|(shape, unseen)| {
                match unseen {
                    Some(why) => self.unseen.insert(reference.clone(), why),
                    None => self.unseen.remove(&reference),
                };
                shape
            });
            self.shapes.insert(reference, shape);
        }
        let unknown = |reference: &str, kind| {
            !self.shapes.contains_key(reference)
                && matches!(kind, Kind::Clip | Kind::Picture | Kind::Sound)
        };
        let hurried = first
            .iter()
            .map(|file| (file.clone(), project.resolve(file), Kind::of(file)))
            .find(|(file, _, kind)| unknown(file, *kind));
        let paths = project.asset_paths();
        let listed = (self.assets.iter().chain(&self.made))
            .find(|f| unknown(&f.reference, f.kind()))
            .map(|f| (f.reference.clone(), paths.face(f), f.kind()));
        let Some((reference, path, kind)) = hurried.or(listed) else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.measuring = Some((reference, rx));
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(look::measured(&path, kind));
            wake.request_repaint();
        });
    }

    /// Keep the listing true while the project tab is on screen, where files come and go
    /// without this program being asked: read again, off the frame, each time [`RELIST`] has
    /// gone by.
    pub(super) fn relist(&mut self, ctx: &egui::Context, project: &Project) {
        if let Some(rx) = &self.listing {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok((root, assets, made)) if root == project.root() => self.take(assets, made),
                _ => {}
            }
            self.listing = None;
            self.listed = Some(std::time::Instant::now());
        }
        let due = self.listed.map(|at| RELIST.saturating_sub(at.elapsed()));
        if let Some(left) = due.filter(|left| !left.is_zero()) {
            ctx.request_repaint_after(left);
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (paths, root) = (project.asset_paths(), project.root().to_path_buf());
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send((root, paths.assets(), paths.made()));
            wake.request_repaint();
        });
        self.listing = Some(rx);
    }

    /// Take a new listing, forgetting the picture of anything that is another file now or gone.
    fn take(&mut self, assets: Vec<AssetInfo>, made: Vec<AssetInfo>) {
        let was = self.assets.iter().chain(&self.made);
        let changed: Vec<String> = was
            .filter(|old| {
                !assets.iter().chain(&made).any(|new| {
                    new.reference == old.reference
                        && (new.size, new.modified) == (old.size, old.modified)
                })
            })
            .map(|old| old.reference.clone())
            .collect();
        for reference in changed {
            self.asset_thumbnails.remove(&reference);
            self.shapes.remove(&reference);
        }
        (self.assets, self.made) = (assets, made);
    }

    /// Whether a file dialog is already up.
    pub(super) fn file_busy(&self) -> bool {
        self.pending_file.is_some()
    }

    /// Keep the answer channel of a dialog just opened.
    pub(super) fn await_file(&mut self, ask: FileAsk, rx: Receiver<Option<PathBuf>>) {
        self.pending_file = Some((ask, rx));
    }

    /// A finished file dialog's question and the path it answered with, if one finished
    /// with a pick. A cancel, and a thread that died without answering, are both nothing.
    pub(super) fn poll_file(&mut self) -> Option<(FileAsk, PathBuf)> {
        let (ask, rx) = self.pending_file.take()?;
        match rx.try_recv() {
            Ok(chosen) => chosen.map(|path| (ask, path)),
            Err(TryRecvError::Empty) => {
                self.pending_file = Some((ask, rx));
                None
            }
            Err(TryRecvError::Disconnected) => None,
        }
    }

    /// Wait for a picture of each workspace from the Output standing for it: a save asked.
    pub(super) fn await_thumbnails(&mut self, pending: BTreeMap<WorkspaceId, NodeId>) {
        self.thumbnails_pending = pending;
        // Two seconds at sixty frames. A picture takes one or two; anything that has not
        // arrived by then is not coming.
        self.thumbnails_deadline = 120;
    }

    /// What a save says while its pictures are still on their way, and after.
    pub(super) fn saved_status(&self, project: &Project) -> String {
        if self.thumbnails_pending.is_empty() {
            Self::saved_line(project)
        } else {
            format!("{}, thumbnails pending", Self::saved_line(project))
        }
    }

    fn saved_line(project: &Project) -> String {
        format!("saved {}", project.name())
    }

    /// Write the pictures whose readback finished, and forget the textures they replace.
    ///
    /// Collected once a frame beside the taps, and for the same reason: the readback
    /// happens where the completion serial is already read, so nothing here waits.
    pub(super) fn collect_thumbnails(&mut self, snapshot: &Snapshot, project: &Project) {
        if self.thumbnails_pending.is_empty() {
            return;
        }
        if !snapshot.render.has_gpu {
            self.thumbnails_pending.clear();
            return;
        }
        let size = crate::render::readback::THUMBNAIL;
        for (_, (node, rgba)) in snapshot.events.thumbnails.unseen("thumbnails") {
            let wanted: Vec<WorkspaceId> = self
                .thumbnails_pending
                .iter()
                .filter(|(_, n)| *n == node)
                .map(|(w, _)| *w)
                .collect();
            for workspace in wanted {
                self.thumbnails_pending.remove(&workspace);
                let Some(path) = project.thumbnail_path(workspace) else {
                    continue;
                };
                let image = crate::video::png::Image {
                    width: size.0,
                    height: size.1,
                    rgba: rgba.clone(),
                };
                crate::folder::clear_the_way(&path);
                match crate::video::png::write(&path, &image) {
                    // The card reloads it, because the file it had is not the file there is.
                    Ok(()) => {
                        self.thumbnails.remove(&workspace);
                    }
                    Err(e) => log::warn!("could not write {}: {e}", path.display()),
                }
            }
        }
        self.thumbnails_deadline = self.thumbnails_deadline.saturating_sub(1);
        if self.thumbnails_deadline == 0 && !self.thumbnails_pending.is_empty() {
            log::warn!(
                "{} thumbnail(s) never arrived",
                self.thumbnails_pending.len()
            );
            self.thumbnails_pending.clear();
        }
        // The save is finished when the last picture is written, and says so.
        if self.thumbnails_pending.is_empty() && self.file_status.ends_with(", thumbnails pending")
        {
            self.set_status(Self::saved_line(project));
        }
    }

    /// A render has been asked for, writing to `destination`: the document closes now, and
    /// the number that comes back is the one its outcome must carry.
    pub(super) fn begin_render(&mut self, output: NodeId, destination: PathBuf) -> u64 {
        self.render_output = Some(output);
        self.render_destination = Some(destination);
        self.render_outcome = None;
        // This render's own number, so an outcome already in flight from the *last* one is
        // not mistaken for this one's and does not end it on its first frame.
        self.render_seq += 1;
        // Closed here rather than when the snapshot first says so: the very next command
        // must already be refused, and the snapshot is a tick away.
        self.render_asked = true;
        self.render_seq
    }

    /// The synth has stopped: a render asked for has failed, and no recording will start.
    pub(super) fn synth_stopped(&mut self) {
        if std::mem::take(&mut self.render_asked) {
            self.render_outcome = Some(Outcome::Failed("the picture stopped".to_string()));
        }
        self.records.synth_stopped();
    }

    /// Whether the document is closed. True from the moment a render is asked for, so the
    /// command after it is already refused, and false again when the outcome lands.
    pub(super) fn rendering(&self, snapshot: &Snapshot) -> bool {
        self.render_asked || snapshot.offline.running.is_some()
    }

    /// Where the render in progress is writing.
    pub(super) fn render_destination(&self) -> Option<&std::path::Path> {
        self.render_destination.as_deref()
    }

    /// How the last render ended, until the next one starts.
    pub(super) fn render_outcome(&self) -> Option<&Outcome> {
        self.render_outcome.as_ref()
    }

    /// The Output the last render was of.
    pub(super) fn render_output(&self) -> Option<NodeId> {
        self.render_output
    }

    /// Notice a render that ended: the outcome is in the snapshot exactly once, so it is
    /// taken here and turned into the line the file status shows, which names the file from the
    /// project's `root`. True on the frame it is taken.
    pub(super) fn observe_render(&mut self, snapshot: &Snapshot, root: &Path) -> bool {
        let Some((seq, outcome)) = snapshot.offline.outcome.clone() else {
            return false;
        };
        // Only this render's. A snapshot taken before the synth saw `StartRender` still
        // carries the previous outcome, and believing it would close the document again on
        // the frame after it opened.
        if seq != self.render_seq || self.render_outcome.as_ref() == Some(&outcome) {
            return false;
        }
        self.render_asked = false;
        match &outcome {
            Outcome::Done {
                frames,
                destination,
                without,
            } => {
                let file = destination.strip_prefix(root).unwrap_or(destination);
                let without = crate::ui::timeline::without(without);
                let without = without.map_or_else(String::new, |what| format!(", {what}"));
                self.set_status_showing(
                    format!("rendered {frames} frames to {}{without}", file.display()),
                    destination.clone(),
                );
            }
            Outcome::Canceled => self.set_status("render canceled"),
            Outcome::Failed(e) => self.fail(format!("render failed: {e}")),
        }
        self.render_outcome = Some(outcome);
        true
    }
}
