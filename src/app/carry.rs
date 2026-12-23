// SPDX-License-Identifier: AGPL-3.0-or-later

//! A file carried out of the media in the Main Input panel, and what it does where it is let go.
//!
//! On the canvas it is a node that plays it, or the file of the node it is let go on. On the
//! panel's own sources it is what the Main Input plays, which is the one place a sound goes: no
//! node plays one. While it is held, an outline shows what would take it and a line says what
//! that would do, as they do for a file held over the window from outside.

use super::App;
use super::files::node_for_drop;
use crate::command::Command;
use crate::graph::{NodeId, WorkspaceId};
use crate::maininput::{AudioSource, VideoSource};
use crate::nodes::NodeDef;
use crate::nodes::solids::model::{FILE, MODEL};
use crate::project::AssetInfo;
use crate::ui::maininput::{Carried, MainInputAction};
use crate::video::look::Kind;
use eframe::egui;
use std::path::Path;

/// What letting go would do.
#[derive(Debug, Clone, Copy)]
enum Lands {
    /// A new node playing it, with its corner here.
    New(&'static NodeDef, WorkspaceId, egui::Pos2),
    /// This node plays it instead of what it plays.
    Swap(NodeId, &'static str),
    /// The Main Input plays it.
    Video,
    Audio,
}

/// How wide the picture in the hand is.
const HELD: f32 = 96.0;

impl App {
    /// Follow a file in the hand: show what it would do, and do it where it is let go. `Escape`
    /// lets go of it for nothing, which is egui's own.
    pub(super) fn carry_file(&mut self, ctx: &egui::Context, sources: Option<egui::Rect>) {
        let Some(carried) = egui::DragAndDrop::payload::<Carried>(ctx) else {
            return;
        };
        let (at, released) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.any_released()));
        let found = (self.media.assets().iter()).find(|f| f.reference == carried.0);
        let (Some(at), Some(file)) = (at, found.cloned()) else {
            return;
        };
        let taken = self.taker(ctx, &file, at, sources);
        if released {
            if let Some((lands, _)) = taken {
                self.land_carried(lands, file.reference);
            }
            return;
        }
        let canvas = self.canvas_rect();
        if let Some((lands, rect)) = taken {
            let within = match lands {
                Lands::New(..) | Lands::Swap(..) => canvas,
                Lands::Video | Lands::Audio => rect,
            };
            self.drop_outline(ctx, rect, within);
            self.drop_words(ctx, canvas, self.landing_line(lands, &file.name));
        } else if canvas.contains(at) && file.kind() == Kind::Sound && !self.shows_timeline() {
            let line = format!("{}: a sound goes on the Main Input", file.name);
            self.drop_words(ctx, canvas, line);
        }
        let picture = self.media.asset_thumbnails().get(&file.reference);
        egui::Area::new(egui::Id::new("carried file"))
            .order(egui::Order::Tooltip)
            .interactable(false)
            .fixed_pos(at + egui::vec2(12.0, 12.0))
            .show(ctx, |ui| {
                let size = egui::vec2(HELD, HELD * 9.0 / 16.0);
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                let picture = picture.and_then(Option::as_ref);
                crate::ui::project::face(ui, &self.theme, &file, picture, rect);
            });
    }

    /// What would take this file here, and its outline.
    fn taker(
        &self,
        ctx: &egui::Context,
        file: &AssetInfo,
        at: egui::Pos2,
        sources: Option<egui::Rect>,
    ) -> Option<(Lands, egui::Rect)> {
        // A window floating over the canvas or the panel is not what is under it.
        if ctx
            .layer_id_at(at)
            .is_some_and(|l| l.order != egui::Order::Background)
        {
            return None;
        }
        let kind = file.kind();
        if let Some(rect) = sources.filter(|r| r.contains(at)) {
            return match kind {
                Kind::Clip | Kind::Picture => Some((Lands::Video, rect)),
                Kind::Sound => Some((Lands::Audio, rect)),
                Kind::Model | Kind::Other => None,
            };
        }
        // A timeline's rows take what is let go of over them themselves.
        let canvas_shows = !self.show.hidden && !self.shows_timeline();
        let workspace = self.active_workspace().filter(|_| canvas_shows)?;
        let canvas = self.canvas_rect();
        if !canvas.contains(at) {
            return None;
        }
        // A node that plays this kind takes it. Any other is only something in the way of the
        // canvas.
        if let Some((id, rect)) = self.canvas.node_at(at)
            && let Some(node) = self.doc.graph().get(id)
            && let Some(option) =
                (node.def.options.iter()).find(|o| o.is_asset() && o.accepts.matches(&file.name))
        {
            return Some((Lands::Swap(id, option.key), rect));
        }
        if !matches!(kind, Kind::Picture | Kind::Clip | Kind::Model) {
            return None;
        }
        let world = self.canvas_transform().to_world(canvas.min, at);
        let def = node_for_drop(Path::new(&file.name), self.active_kind()?);
        Some((Lands::New(def, workspace, world), canvas))
    }

    /// What letting go would do, in words.
    fn landing_line(&self, lands: Lands, name: &str) -> String {
        match lands {
            Lands::New(def, ..) => format!("{name}: new {} node", def.label),
            Lands::Swap(id, _) => {
                let label = (self.doc.graph().get(id)).map_or("this", |n| n.def.label);
                format!("{name}: play it on this {label} node")
            }
            Lands::Video => format!("{name}: show it on the Main Input"),
            Lands::Audio => format!("{name}: play it as the Main Input's sound"),
        }
    }

    fn land_carried(&mut self, lands: Lands, file: String) {
        let edit = match lands {
            // Placed empty: the file is looked at before it is in it.
            Lands::New(def, workspace, at) if def.slug == MODEL.slug => {
                if let Some(node) = self.place_for_file(def.slug, at, workspace) {
                    self.choose_option(node, FILE, file);
                }
                return;
            }
            Lands::New(def, workspace, at) => Command::AddPlaying {
                slug: def.slug,
                at,
                workspace,
                file,
            },
            Lands::Swap(node, key) => return self.choose_option(node, key, file),
            // Not edits, here as on the panel.
            Lands::Video => {
                let source = VideoSource::File { asset: file };
                return self.handle_main_input(MainInputAction::SetVideo(source));
            }
            Lands::Audio => {
                let source = AudioSource::File { asset: file };
                return self.handle_main_input(MainInputAction::SetAudio(source));
            }
        };
        if let Err(err) = self.apply(edit) {
            log::debug!("command refused: {err}");
        }
    }
}
