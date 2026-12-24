// SPDX-License-Identifier: AGPL-3.0-or-later

//! The project tab: the page it is handed, the file it plays, and what is done to one there.

use super::App;
use super::files::{FileAsk, name_of};
use crate::command::Command;
use crate::graph::NodeId;
use crate::nodes::effects;
use crate::project;
use crate::project::{AssetInfo, asset_users};
use crate::ui::ask::{Answer, Ask};
use crate::ui::project::{AssetCard, AssetUser, Holds, Place, ProjectAction, ProjectPage};
use crate::video::preview::Preview;
use eframe::egui;
use std::path::Path;

/// The file the project tab has open to play, and its picture now.
pub(super) struct Previewed {
    reference: String,
    preview: Preview,
    texture: Option<egui::TextureHandle>,
    /// Which of its pictures the texture is.
    picture: u64,
}

impl App {
    /// The project tab, which replaces the canvas while it is showing.
    pub(super) fn show_project_tab(&mut self, ui: &mut egui::Ui) {
        self.media.relist(ui.ctx(), &self.project);
        let graph = self.doc.graph();
        let holds = |id: crate::graph::WorkspaceId| {
            let on_it = graph.on_workspace(id);
            let holds = on_it.fold(Holds::default(), |holds, (_, node)| Holds {
                nodes: holds.nodes + 1,
                output: holds.output || node.def.is_output,
                timeline: holds.timeline.or(node.timeline().map(|t| &**t)),
                effects: Vec::new(),
            });
            let given = graph.on_workspace(id).any(|(_, n)| effects::is_given(n));
            let output = graph.shown_output(id).filter(|_| given);
            let effects = output.map(|output| effects::labels(graph, output));
            Holds {
                effects: effects.unwrap_or_default(),
                ..holds
            }
        };
        let files = self.file_cards();
        let page = ProjectPage {
            workspaces: graph.workspaces(),
            open: &self.project.session().open,
            holds: &holds,
            thumbnails: self.media.thumbnails(),
            files: &files,
            media_size: self.prefs.get().media_size(),
            preview: (self.preview.as_ref()).map(|p| (p.preview.shown(), p.texture.clone())),
        };
        let state = (&mut self.project_tab, &mut self.skims);
        let actions = crate::ui::project::show(ui, state, &page, &self.theme);
        for action in actions {
            self.handle_project_tab(action);
        }
    }

    /// The preview is of the file chosen on the project tab, and there is none while that is
    /// not `showing`.
    pub(super) fn keep_preview(&mut self, ctx: &egui::Context, showing: bool) {
        let chosen = self.project_tab.selected().filter(|_| showing);
        if self.preview.as_ref().map(|p| p.reference.as_str()) != chosen {
            self.preview = chosen.map(|reference| {
                let paths = self.project.asset_paths();
                let made = self.media.made().iter();
                let path = (made.chain(self.media.assets()))
                    .find(|f| f.reference == reference)
                    .map_or_else(|| paths.file(reference), |file| paths.face(file));
                let wake = ctx.clone();
                Previewed {
                    reference: reference.to_owned(),
                    preview: Preview::open(path, move || wake.request_repaint()),
                    texture: None,
                    picture: 0,
                }
            });
        }
        let Some(open) = &mut self.preview else {
            return;
        };
        let shown = open.preview.shown();
        if let Some(picture) = shown.picture.filter(|_| shown.pictures != open.picture) {
            open.picture = shown.pictures;
            let (colors, options) = (super::media::colors(&picture), egui::TextureOptions::LINEAR);
            match &mut open.texture {
                Some(texture) => texture.set(colors, options),
                None => open.texture = Some(ctx.load_texture("preview", colors, options)),
            }
        }
    }

    /// Stop playing this file and let go of it, where it is the one playing.
    fn close_preview(&mut self, reference: &str) {
        if let Some(open) = self.preview.take_if(|p| p.reference == reference) {
            open.preview.close();
        }
    }

    /// Every file in `assets/` and every one the project has made, with what plays it and a
    /// picture where there is one.
    ///
    /// Usage is `project::asset_users`, which walks every node's `Asset` options, and the Main
    /// Input's own choice: an asset reference *is* one of those, and that is the honest question
    /// to ask.
    fn file_cards(&self) -> Vec<AssetCard> {
        let users = asset_users(self.doc.graph());
        let now = std::time::SystemTime::now();
        let card = |info: &AssetInfo| {
            let nodes = users.get(&info.reference).into_iter().flatten();
            let input = self.project.main_input_uses(&info.reference);
            AssetCard {
                users: nodes
                    .filter_map(|(node, key)| self.asset_user(*node, key))
                    .chain(input.then(|| AssetUser {
                        place: Place::MainInput,
                        label: "Main Input".to_owned(),
                    }))
                    .collect(),
                thumbnail: (self.media.asset_thumbnails().get(&info.reference))
                    .cloned()
                    .flatten(),
                seconds: self.media.seconds(&info.reference),
                trouble: self.media.trouble(&info.reference).cloned(),
                painted: project::is_painting_name(&info.reference),
                added: (info.modified)
                    .map(|at| super::ago(now.duration_since(at).unwrap_or_default()))
                    .unwrap_or_default(),
                info: info.clone(),
            }
        };
        let files = self.media.assets().iter().chain(self.media.made());
        files.map(card).collect()
    }

    /// One node that references an asset, named the way a cross-workspace tag is, and
    /// pointed at the workspace clicking it would go to.
    fn asset_user(&self, node: NodeId, key: &str) -> Option<AssetUser> {
        let n = self.doc.graph().get(node)?;
        let workspace = self.home_of(node)?;
        let where_ = self.doc.graph().workspace(workspace)?;
        Some(AssetUser {
            place: Place::Node { node, workspace },
            label: format!("{}{node}.{key} on {}", n.def.slug, where_.name),
        })
    }

    /// Answer one thing the project tab asked for.
    fn handle_project_tab(&mut self, action: ProjectAction) {
        match action {
            ProjectAction::Open(id) => self.open_workspace(id),
            ProjectAction::Close(id) => self.close_workspace(id),
            ProjectAction::Add(kind) => self.add_workspace(kind),
            ProjectAction::Rename { id, name } => {
                let _ = self.apply(Command::RenameWorkspace { id, name });
            }
            ProjectAction::SetBlurb { id, blurb } => {
                let _ = self.apply(Command::SetBlurb { id, blurb });
            }
            ProjectAction::Delete(id) => self.ask_to_delete(id),
            ProjectAction::Move { id, to } => {
                let _ = self.apply(Command::MoveWorkspace { id, to });
            }
            ProjectAction::Duplicate(id) => self.duplicate_workspace(id),
            ProjectAction::Export(id) => self.ask_for_file(FileAsk::ExportWorkspace(id)),
            ProjectAction::ImportWorkspace => self.ask_for_file(FileAsk::ImportWorkspace),
            ProjectAction::ImportAsset => self.ask_for_file(FileAsk::ImportAsset),
            ProjectAction::ExportAsset(reference) => {
                self.ask_for_file(FileAsk::ExportAsset(reference));
            }
            ProjectAction::RevealAsset(reference) => {
                let path = self.project.asset_paths().file(&reference);
                crate::platform::files::reveal_file(path);
            }
            ProjectAction::RemoveAsset(reference) => self.removing = Some(reference),
            ProjectAction::RenameAsset { reference, stem } => self.rename_file(&reference, &stem),
            ProjectAction::ReplaceAsset(reference) => {
                self.ask_for_file(FileAsk::ReplaceAsset(reference));
            }
            ProjectAction::UseAsMedia(reference) => {
                let path = self.project.asset_paths().file(&reference);
                self.take_answer(FileAsk::ImportAsset, path);
            }
            ProjectAction::ShowMediaFolder => {
                let dir = self.project.root().join(project::ASSETS);
                // Made on the first import, so a project with no media has only its own.
                let there = if dir.is_dir() {
                    dir
                } else {
                    self.project.root().to_path_buf()
                };
                crate::platform::files::reveal(there);
            }
            ProjectAction::Play(on) => {
                if let Some(open) = &self.preview {
                    open.preview.play(on);
                }
            }
            ProjectAction::Seek(to) => {
                if let Some(open) = &self.preview {
                    open.preview.seek(to);
                }
            }
            ProjectAction::SetMediaSize(size) => self.prefs.set_media_size(size),
            ProjectAction::Navigate { workspace, node } => self.navigate_to(workspace, node),
            ProjectAction::ShowMainInput => self.fold_main_input(false),
        }
    }

    /// Call a file this, wherever it is named. Not an edit: the file is the same one, and the
    /// files already saved say its new name too.
    pub fn rename_file(&mut self, from: &str, stem: &str) {
        if self.refuse_while_rendering() {
            return;
        }
        self.close_preview(from);
        let asset = from.starts_with(project::ASSETS);
        self.autosave.take_again();
        let renamed = if asset {
            self.project.rename_asset(from, stem)
        } else {
            self.project.rename_made(from, stem)
        };
        match renamed {
            Ok(to) => {
                self.call_file(from, &to);
                self.media.set_status(format!("renamed {from} to {to}"));
                self.project_tab.select(to);
            }
            Err(e) => self.fail(e),
        }
    }

    /// The file `from` is called `to` now: say so everywhere it is named but in the project's own
    /// files.
    pub(super) fn call_file(&mut self, from: &str, to: &str) {
        if from.starts_with(project::ASSETS) {
            self.doc.rename_asset(from, to, self.project.root());
            if let Some(copied) = &mut self.copied {
                copied.rename(from, to, self.project.root());
            }
            self.publish_graph();
        }
        self.media.rename_asset(from, to, &self.project);
        self.backstage.shelf.rename(from, to);
        self.skims.rename(from, to);
        self.backstage.arrivals.rename(from, to);
    }

    /// Play the asset `to` wherever `from` is played. The nodes are one undo step; the Main
    /// Input's choice is not an edit, here as anywhere. The old file stays, unused.
    pub(super) fn replace_asset(&mut self, from: &str, to: &str) {
        let (from, to) = (from.to_owned(), to.to_owned());
        let replaced = Command::ReplaceAsset {
            from: from.clone(),
            to: to.clone(),
        };
        if let Err(e) = self.apply(replaced) {
            self.fail(format!("{from} was not replaced: {e}"));
            return;
        }
        self.project.main_input_mut().repoint(&from, &to);
        self.media.set_status(format!("replaced {from} with {to}"));
        self.project_tab.select(to);
    }

    /// Copy one of the project's files out of it, into a folder somebody picked.
    pub(super) fn export_asset(&mut self, reference: &str, dest: &Path) {
        let source = self.project.asset_paths().file(reference);
        let target = dest.join(name_of(&source));
        match std::fs::copy(&source, &target) {
            Ok(_) => self.media.set_status(format!(
                "exported {} to {}",
                name_of(&source),
                name_of(dest)
            )),
            Err(e) => self.fail(format!("export failed: {e}")),
        }
    }

    /// The question in front of deleting a file, which nothing brings back.
    pub(super) fn removing_window(&mut self, ctx: &egui::Context) {
        let Some(reference) = &self.removing else {
            return;
        };
        let name = name_of(Path::new(reference));
        let answers = vec![
            Answer::beside("Cancel", false),
            Answer::main("Remove", true),
        ];
        let answered = Ask::new("remove-file", format!("Remove {name}?"), answers)
            .dismissed(false)
            .show(ctx, |ui| {
                ui.label(
                    "The file is deleted from the project's folder. Undo does not bring it back.",
                );
            });
        if let Some(remove) = answered
            && let Some(reference) = self.removing.take()
            && remove
        {
            self.remove_file(&reference);
        }
    }

    /// Delete one of the project's files, or say what is still using it.
    pub fn remove_file(&mut self, reference: &str) {
        self.close_preview(reference);
        let removed = if reference.starts_with(project::ASSETS) {
            self.project.remove_asset(self.doc.graph(), reference)
        } else {
            self.project.remove_made(reference)
        };
        match removed {
            Ok(()) => {
                self.media.forget_asset(reference, &self.project);
                self.backstage.arrivals.removed(reference);
                self.skims.whole(reference);
                self.media.set_status(format!("removed {reference}"));
            }
            Err(e) => self.fail(e),
        }
    }
}
