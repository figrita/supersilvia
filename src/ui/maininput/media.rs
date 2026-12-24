// SPDX-License-Identifier: AGPL-3.0-or-later

//! The project's media under the Main Input, in the same panel: small tiles, found by name, carried
//! out of the panel by a drag.
//!
//! It is for reaching a file while patching. Everything done *to* a file is on the project tab,
//! which a double click opens it on. What a carried file does where it is let go is `App`'s,
//! which knows the canvas under the pointer.
//!
//! Several are chosen as they are in any list of files, and go together, in the order they were
//! chosen in.
//!
//! **With a timeline in front it is what goes on the timeline**: the files, and the project's
//! patches beside them, one kind at a time. A double click adds one from the playhead on, and the
//! rest is on a right click. A timeline is not offered: a picture cannot be made of itself.

use super::{MainInputAction, MainInputOutput, MainInputView, Patch};
use crate::project::AssetInfo;
use crate::timeline::{Part, Source};
use crate::ui::press;
use crate::ui::project::{Tile, patch, tiles};
use crate::ui::skim::Skims;
use crate::ui::surface::RaisedButton as _;
use crate::ui::theme::Theme;
use crate::ui::timeline::Picked;
use crate::ui::timeline::{CarriedPatch, source_of};
use crate::video::look::Kind;
use eframe::egui::{
    Align, CursorIcon, DragAndDrop, Label, Layout, Modifiers, Rect, RichText, Sense, TextEdit, Ui,
    UiBuilder, WidgetType, vec2,
};

/// The files in the hand, by their references, each with the part of it that is marked: what egui
/// carries from the tile to wherever it is let go.
#[derive(Debug, Clone, PartialEq)]
pub struct Carried(pub Vec<(String, Option<Part>)>);

/// The narrowest a tile is: three across at the panel's own width.
const TILE: f32 = 80.0;

/// The least height the tiles have, however little the sections above leave them: two rows.
const LEAST: f32 = 160.0;

/// What the media is narrowed to. Session state.
#[derive(Debug, Clone, Default)]
pub struct Narrowed {
    pub search: String,
    /// The patches and not the files, where a timeline is in front. Until one is chosen it is the
    /// files, or the patches where there are no files.
    pub patches: Option<bool>,
    pub chosen: Chosen,
}

/// The files that are chosen, first to last.
#[derive(Debug, Clone, Default)]
pub struct Chosen {
    files: Vec<String>,
    /// Where a click with `Shift` counts from.
    from: Option<String>,
}

impl Chosen {
    fn has(&self, file: &str) -> bool {
        self.files.iter().any(|f| f == file)
    }

    fn only(&mut self, file: &str) {
        self.files = vec![file.to_owned()];
        self.from = Some(file.to_owned());
    }

    /// A click on `file` with these keys held, among the files `listed`.
    fn click(&mut self, file: &str, held: Modifiers, listed: &[&AssetInfo]) {
        let place = |file: &str| listed.iter().position(|f| f.reference == file);
        let from = self.from.as_deref().and_then(place);
        if let (true, Some(from), Some(to)) = (held.shift, from, place(file)) {
            // From the one clicked before to this one, whichever way that is.
            let these = listed[from.min(to)..=from.max(to)].iter();
            self.files = these.map(|f| f.reference.clone()).collect();
            if to < from {
                self.files.reverse();
            }
        } else if held.command && self.has(file) {
            self.files.retain(|f| f != file);
        } else if held.command {
            self.files.push(file.to_owned());
            self.from = Some(file.to_owned());
        } else {
            self.only(file);
        }
    }
}

/// How large the captions of the choice between files and patches are, of the size a node wears
/// them at.
const CHOICE: f32 = 1.2;

/// Draw what is under its header. `top` is where the panel's contents begin, so the tiles take what is left
/// of its height and scroll in it.
pub(super) fn show(
    ui: &mut Ui,
    view: &MainInputView<'_>,
    top: f32,
    (narrowed, skims): (&mut Narrowed, &mut Skims),
    theme: &Theme,
    out: &mut MainInputOutput,
) {
    let patches = view.onto.as_ref().is_some_and(|onto| {
        let only = view.assets.is_empty() && !onto.patches.is_empty();
        narrowed.patches.unwrap_or(only)
    });
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        let import = ui.raised_button("Import…");
        crate::ui::accessible(&import, WidgetType::Button, "import asset");
        if import.clicked() {
            out.actions.push(MainInputAction::ImportMedia);
        }
        let hint = if patches {
            "Search patches"
        } else {
            "Search media"
        };
        let field = TextEdit::singleline(&mut narrowed.search)
            .hint_text(hint)
            .desired_width(ui.available_width());
        crate::ui::accessible(&ui.add(field), WidgetType::TextEdit, "search media");
    });
    ui.add_space(4.0);
    if let Some(onto) = &view.onto {
        let captions = [
            format!("Files {}", view.assets.len()),
            format!("Patches {}", onto.patches.len()),
        ];
        let captions = captions.each_ref().map(String::as_str);
        let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let on = usize::from(patches);
        if let Some(to) = press::choice(ui, rect, &captions, on, "show", theme, CHOICE) {
            narrowed.patches = Some(to == 1);
        }
        ui.add_space(4.0);
    }

    let search = narrowed.search.trim().to_lowercase();
    let found = |name: &str| search.is_empty() || name.to_lowercase().contains(&search);
    match &view.onto {
        Some(onto) if patches => {
            let does = |p: &Patch<'_>| p.effects.iter().any(|effect| found(effect));
            let patches = onto.patches.iter().filter(|p| found(&p.name) || does(p));
            let patches: Vec<_> = patches.collect();
            if patches.is_empty() {
                let none = "No patches yet. An Output on a workspace makes one.";
                return nothing(ui, onto.patches.is_empty().then_some(none), theme);
            }
            room(ui, top, |ui| {
                tiles(ui, "panel patches", &patches, TILE, 1, |ui, patch, rect| {
                    patch_tile(ui, patch, rect, onto.name, theme, out);
                });
            });
        }
        onto => {
            let files: Vec<&AssetInfo> = view.assets.iter().filter(|f| found(&f.name)).collect();
            if files.is_empty() {
                let none = "No media yet. Press Import… or drop files on the window.";
                return nothing(ui, view.assets.is_empty().then_some(none), theme);
            }
            let onto = onto.as_ref().map(|onto| onto.name);
            room(ui, top, |ui| {
                tiles(ui, "panel media", &files, TILE, 1, |ui, file, rect| {
                    let chosen = (&mut narrowed.chosen, &files[..]);
                    file_tile(ui, (view, onto), (file, rect), chosen, (theme, skims), out);
                });
            });
        }
    }
}

/// Say why there are no tiles: `why`, or that the search finds none.
fn nothing(ui: &mut Ui, why: Option<&str>, theme: &Theme) {
    let why = RichText::new(why.unwrap_or("Nothing matches.")).color(theme.text_muted());
    ui.add(Label::new(why).wrap());
}

/// What is left of the panel's height, for the tiles.
fn room(ui: &mut Ui, top: f32, tiles: impl FnOnce(&mut Ui)) {
    let used = ui.cursor().min.y - top;
    let height = (ui.clip_rect().height() - used - 32.0).max(LEAST);
    let (room, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    ui.scope_builder(UiBuilder::new().max_rect(room), tiles);
}

/// One file. `onto` is the timeline in front, by name.
fn file_tile(
    ui: &mut Ui,
    (view, onto): (&MainInputView<'_>, Option<&str>),
    (file, rect): (&AssetInfo, Rect),
    (chosen, listed): (&mut Chosen, &[&AssetInfo]),
    (theme, skims): (&Theme, &mut Skims),
    out: &mut MainInputOutput,
) {
    let shape = |file: &str| view.shapes.get(file).and_then(|shape| shape.as_ref().ok());
    let seconds = |file: &str| shape(file).and_then(|shape| shape.seconds);
    let tile = Tile {
        info: file,
        picture: view.posters.get(&file.reference).and_then(Option::as_ref),
        seconds: seconds(&file.reference),
        chosen: chosen.has(&file.reference),
        under: None,
    };
    let w = tile.show(ui, rect, Sense::click_and_drag(), skims, theme);
    crate::ui::cursor(&w, CursorIcon::Grab);
    if w.clicked() {
        let held = ui.input(|i| i.modifiers);
        chosen.click(&file.reference, held, listed);
    }
    // A hand or a menu on one that is not chosen is for that one.
    if (w.drag_started() || w.secondary_clicked()) && !chosen.has(&file.reference) {
        chosen.only(&file.reference);
    }
    // One the project has no more is chosen no more.
    let there = |file: &&String| view.assets.iter().any(|f| f.reference == **file);
    let these = |skims: &Skims| -> Vec<(String, Option<Part>)> {
        let files = chosen.files.iter().filter(there);
        files
            .map(|file| (file.clone(), skims.part(file, seconds(file))))
            .collect()
    };
    if w.drag_started() {
        DragAndDrop::set_payload(ui.ctx(), Carried(these(skims)));
    }
    let part = skims.part(&file.reference, tile.seconds);
    let open = || MainInputAction::OpenMedia(file.reference.clone());
    // Not every file is a clip: a model is a node's, and a font is a text's.
    let clip = onto.zip(source_of(&file.reference));
    let does = if let Some((onto, source)) = &clip {
        if crate::ui::clicked_twice(&w) {
            let this = vec![(source.clone(), part)];
            out.actions.push(MainInputAction::AddToTimeline(this));
        }
        w.context_menu(|ui| {
            let clips = these(skims).into_iter();
            let clips = clips.filter_map(|(file, part)| Some((source_of(&file)?, part)));
            let clips: Vec<Picked> = clips.collect();
            let add = match clips.len() {
                0 | 1 => format!("Add to {onto}"),
                n => format!("Add {n} to {onto}"),
            };
            if ui.button(add).clicked() {
                out.actions.push(MainInputAction::AddToTimeline(clips));
                ui.close();
            }
            if source.is_timed() {
                let key = crate::ui::menu::said(ui.ctx(), &crate::ui::skim::keys::ALL);
                if crate::ui::menu::row(ui, "Use all of it", Some(key), part.is_some()).clicked() {
                    skims.whole(&file.reference);
                    ui.close();
                }
            }
            if ui.button("Show its details").clicked() {
                out.actions.push(open());
                ui.close();
            }
        });
        if source.is_timed() {
            "Drag it onto the timeline. Double-click to add it at the playhead, or after the clip \
             there.\nI and O mark where the part to use begins and ends."
        } else {
            "Drag it onto the timeline. Double-click to add it at the playhead, or after the clip \
             there."
        }
    } else {
        if crate::ui::clicked_twice(&w) {
            out.actions.push(open());
        }
        if onto.is_some() && file.kind() == Kind::Look {
            "Drag it onto a clip. Double-click for its details."
        } else if onto.is_some() {
            "It does not go on a timeline. Double-click for its details."
        } else {
            "Drag it onto the canvas. Double-click for its details."
        }
    };
    w.on_hover_text(format!("{}\n{does}", file.name));
}

/// One patch, for the timeline called `onto`.
fn patch_tile(
    ui: &mut Ui,
    of: &Patch<'_>,
    rect: Rect,
    onto: &str,
    theme: &Theme,
    out: &mut MainInputOutput,
) {
    let (w, live) = patch(ui, rect, (of.node, &of.name), of.picture, theme);
    out.patches.push((live, ui.clip_rect()));
    crate::ui::cursor(&w, CursorIcon::Grab);
    if w.drag_started() {
        DragAndDrop::set_payload(ui.ctx(), CarriedPatch(of.node));
    }
    let add = || MainInputAction::AddToTimeline(vec![(Source::Output(of.node), None)]);
    if crate::ui::clicked_twice(&w) {
        out.actions.push(add());
    }
    w.context_menu(|ui| {
        if ui.button(format!("Add to {onto}")).clicked() {
            out.actions.push(add());
            ui.close();
        }
        if ui.button("Go to its workspace").clicked() {
            out.actions.push(MainInputAction::GoToPatch(of.node));
            ui.close();
        }
    });
    let mut named = of.name.clone();
    if !of.effects.is_empty() {
        named = format!("{named}\n{}", of.effects.join(", "));
    }
    w.on_hover_text(format!(
        "{named}\nDrag it onto the timeline. Double-click to add it at the playhead, or after the clip there."
    ));
}
