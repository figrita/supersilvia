// SPDX-License-Identifier: AGPL-3.0-or-later

//! The project's media under the Main Input, in the same panel: small tiles, found by name, carried
//! out of the panel by a drag.
//!
//! It is for reaching a file while patching. Everything done *to* a file is on the project tab,
//! which a double click opens it on. What a carried file does where it is let go is `App`'s,
//! which knows the canvas under the pointer.

use super::{MainInputAction, MainInputOutput, MainInputView};
use crate::ui::project::{Tile, tiles};
use crate::ui::surface::RaisedButton as _;
use crate::ui::theme::Theme;
use eframe::egui::{
    Align, CursorIcon, DragAndDrop, Label, Layout, RichText, Sense, TextEdit, Ui, UiBuilder,
    WidgetType, vec2,
};

/// A file in the hand, by its reference: what egui carries from the tile to wherever it is let
/// go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Carried(pub String);

/// The narrowest a tile is: three across at the panel's own width.
const TILE: f32 = 80.0;

/// The least height the tiles have, however little the sections above leave them: two rows.
const LEAST: f32 = 160.0;

/// Draw what is under its header. `top` is where the panel's contents begin, so the tiles take what is left
/// of its height and scroll in it.
pub(super) fn show(
    ui: &mut Ui,
    view: &MainInputView<'_>,
    top: f32,
    search: &mut String,
    theme: &Theme,
    out: &mut MainInputOutput,
) {
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        let import = ui.raised_button("Import…");
        crate::ui::accessible(&import, WidgetType::Button, "import asset");
        if import.clicked() {
            out.actions.push(MainInputAction::ImportMedia);
        }
        let field = TextEdit::singleline(search)
            .hint_text("Search media")
            .desired_width(ui.available_width());
        crate::ui::accessible(&ui.add(field), WidgetType::TextEdit, "search media");
    });
    ui.add_space(4.0);

    let wanted = search.trim().to_lowercase();
    let files: Vec<_> = (view.assets.iter())
        .filter(|f| wanted.is_empty() || f.name.to_lowercase().contains(&wanted))
        .collect();
    if files.is_empty() {
        let why = if view.assets.is_empty() {
            "No media yet. Drop files on the window, or press Import…."
        } else {
            "Nothing matches."
        };
        ui.add(Label::new(RichText::new(why).color(theme.text_muted())).wrap());
        return;
    }

    let used = ui.cursor().min.y - top;
    let height = (ui.clip_rect().height() - used - 32.0).max(LEAST);
    let (room, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    ui.scope_builder(UiBuilder::new().max_rect(room), |ui| {
        tiles(ui, "panel media", &files, TILE, 1, |ui, file, rect| {
            let tile = Tile {
                info: file,
                picture: view.posters.get(&file.reference).and_then(Option::as_ref),
                seconds: view.seconds.get(&file.reference).copied(),
                chosen: false,
                under: None,
            };
            let w = tile.show(ui, rect, Sense::click_and_drag(), theme);
            crate::ui::cursor(&w, CursorIcon::Grab);
            if w.drag_started() {
                DragAndDrop::set_payload(ui.ctx(), Carried(file.reference.clone()));
            }
            if w.double_clicked() {
                out.actions
                    .push(MainInputAction::OpenMedia(file.reference.clone()));
            }
            w.on_hover_text(format!(
                "{}\nDrag it onto the canvas. Double-click for its details.",
                file.name
            ));
        });
    });
}
