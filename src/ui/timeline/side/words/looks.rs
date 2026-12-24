// SPDX-License-Identifier: AGPL-3.0-or-later

//! The looks words can have, as tiles that show them: the ones that come with the app, then the
//! ones somebody keeps, then one that keeps what the words chosen have on.
//!
//! **The ones somebody keeps are theirs and not the project's**: they are in the preferences, so
//! every project has them. Words have a copy of the look they were given, and keep it where the
//! look is given another name or taken away.

use super::super::super::renaming::Rename;
use super::super::super::{Drawn, View};
use super::super::clip::Set;
use super::super::{LEFT, RIGHT, Rows, Side, ZOOM};
use super::{restyle, styles_of};
use crate::timeline::edit::Edit;
use crate::timeline::words::{Look, Style};
use crate::ui::{menu, node_widget, surface, theme, tiles};
use eframe::egui::emath::GuiRounding as _;
use eframe::egui::{Color32, CornerRadius, Painter, Popup, Rect, Ui, UiBuilder, Vec2, pos2, vec2};

/// How many looks are side by side, and how tall the picture of one is, in points at a zoom of 1.
const ACROSS: usize = 4;
const LOOK: f32 = 32.0;

/// How large the letters on a tile may be, in points: a tile's picture and some air round it.
pub const LOOK_ROOM: Vec2 = vec2(56.0, 28.0);

/// What a look that has just been kept is called, until it is given a name.
const MINE: &str = "My look";

/// The field a look's name is typed in, at a zoom of 1. It is over its tile's name, and over the
/// ones beside it.
const FIELD: Vec2 = vec2(110.0, 17.0);

/// What is asked of the looks somebody keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LookAsk {
    Keep(Look),
    /// The one of this name is called that.
    Rename(String, String),
    /// The one of this name is taken away.
    Remove(String),
}

pub(super) fn show(
    ui: &mut Ui,
    side: &mut Side,
    view: &View<'_>,
    texts: &Set<'_>,
    out: &mut Drawn,
) {
    let ready = Look::ready();
    let looks: Vec<&Look> = ready.iter().chain(view.kept).collect();
    let styles = styles_of(view.timeline, texts);
    let worn = |style: &Style| looks.iter().position(|look| look.on(style) == *style);
    let mut all = styles.iter().map(|style| worn(style));
    let first = all.next().flatten();
    let names: Vec<&str> = looks.iter().map(|look| look.name.as_str()).collect();
    let grid = tiles::Grid {
        name: "look",
        tiles: &names,
        chosen: first.filter(|_| all.all(|look| look == first)),
        across: ACROSS,
        tall: LOOK,
    };
    let band = Rows::band(ui, grid.height_and_one(1.0) + 8.0);
    let rect = Rect::from_x_y_ranges(
        band.min.x + LEFT..=band.max.x - RIGHT,
        band.y_range().shrink(4.0 * ZOOM),
    );
    let fine = ui.ctx().pixels_per_point();
    let picture = |painter: &Painter, place: Rect, i: usize| {
        ground(painter, place);
        let Some(letters) = view.looks.get(&looks[i].style) else {
            return;
        };
        // Pixel for pixel, as they are on a frame.
        let size = letters.size_vec2() / fine;
        let at = (place.center() - size * 0.5).round_to_pixels(fine);
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let at = Rect::from_min_size(at, size);
        painter.image(letters.id(), at, whole, Color32::WHITE);
    };
    let picked = grid.show_with(ui, rect, view.theme, ZOOM, picture, |tile, i| {
        if i < ready.len() {
            return;
        }
        let name = names[i];
        tile.clone()
            .on_hover_text("Right-click to rename it or take it away");
        Popup::context_menu(tile).show(|ui| {
            ui.set_min_width(120.0);
            if menu::row(ui, "Rename", None, true).clicked() {
                side.naming = Some(Rename::over(name.to_owned(), name.to_owned()));
            }
            if menu::row(ui, "Remove", None, true).clicked() {
                out.look = Some(LookAsk::Remove(name.to_owned()));
            }
        });
    });
    if let Some(i) = picked {
        let changes = restyle(view, texts, |style| *style = looks[i].on(style));
        out.edit(view.node, Edit::new("Change the look of text", changes));
    }

    if let Some(style) = styles.first() {
        let mine = Look {
            name: Look::free_name(MINE, view.kept),
            style: (*style).clone(),
        };
        let one = styles.iter().all(|style| mine.on(style) == **style);
        let why = match grid.chosen {
            Some(i) => format!("They are in {}", names[i]),
            None if one => "Keep how these words look, for every project".to_owned(),
            None => "These words look different from each other".to_owned(),
        };
        let can = one && grid.chosen.is_none();
        let called = ("Keep this", "keep this look");
        let keep = grid.one_more(ui, rect, called, can, view.theme, ZOOM);
        if keep.on_hover_text(why).clicked() && can {
            side.naming = Some(Rename::over(mine.name.clone(), mine.name.clone()));
            out.look = Some(LookAsk::Keep(mine));
        }
    }

    // One that has just been kept has its tile in the next pass.
    let named = (side.naming.as_ref())
        .and_then(|naming| names[ready.len()..].iter().position(|n| *n == naming.of));
    if let Some(i) = named {
        let tile = grid.place(rect, ready.len() + i, ZOOM);
        let wide = (FIELD.x * ZOOM).max(tile.width()).min(rect.width());
        let from = tile.min.x.min(rect.max.x - wide);
        let size = vec2(wide, FIELD.y * ZOOM);
        let field = Rect::from_min_size(pos2(from, tile.max.y - size.y), size);
        let font = node_widget::tiny(ZOOM);
        // Over what is there, and so in no room of the panel's.
        let mut over = ui.new_child(UiBuilder::new().max_rect(field).id_salt("look name"));
        let said = Rename::field(&mut side.naming, &mut over, (field, font), "look name");
        called(said, out);
    }
}

/// Give a look the name that was typed, where one was.
pub(in super::super) fn called(said: Option<Rename<String>>, out: &mut Drawn) {
    let Some(said) = said else {
        return;
    };
    let to = said.text.trim();
    if !to.is_empty() && to != said.of {
        out.look = Some(LookAsk::Rename(said.of, to.to_owned()));
    }
}

/// What the letters on a tile stand on: dark at its left and light at its right, and no color.
fn ground(painter: &Painter, rect: Rect) {
    let (dark, light) = (Color32::from_gray(38), Color32::from_gray(200));
    let round = CornerRadius::same(theme::RADIUS_SM);
    painter.add(surface::across(rect.shrink(0.5), round, dark, light));
}
