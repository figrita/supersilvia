// SPDX-License-Identifier: AGPL-3.0-or-later

//! A grid of ready-made choices, each a picture of what it does with its name under it: the looks
//! of words on a timeline, the looks of a picture.
//!
//! It is drawn in a rect its caller gives it, at any zoom, and how tall that has to be is known
//! before anything is drawn ([`Grid::height`]). The picture is the caller's to paint, so one that
//! has not been made yet leaves its tile empty and moves nothing.

use crate::ui::node_widget::{Keep, fit_text, tiny};
use crate::ui::theme::{self, Theme};
use eframe::egui::{
    Align2, CornerRadius, CursorIcon, Painter, Rect, Sense, Stroke, StrokeKind, Ui, WidgetInfo,
    WidgetType, pos2, vec2,
};

/// Between two tiles, across and down.
const GAP: f32 = 4.0;
/// The room a name takes under its picture.
const NAME: f32 = 14.0;

#[derive(Debug, Clone, Copy)]
pub struct Grid<'a> {
    /// What they are of. A tile's accessible name is this and its own: `look Outline`.
    pub name: &'a str,
    /// What each is called, which is written under it.
    pub tiles: &'a [&'a str],
    /// The one that is in use.
    pub chosen: Option<usize>,
    /// How many are side by side.
    pub across: usize,
    /// How tall a picture is at a zoom of 1. It is as wide as its share of the grid.
    pub tall: f32,
}

impl Grid<'_> {
    /// How tall the grid is, however wide.
    pub fn height(&self, zoom: f32) -> f32 {
        let rows = self.tiles.len().div_ceil(self.across.max(1)) as f32;
        (rows * (self.tall + NAME) + (rows - 1.0).max(0.0) * GAP) * zoom
    }

    /// Where a tile is in a grid drawn in `rect`, its name with it.
    pub fn place(&self, rect: Rect, tile: usize, zoom: f32) -> Rect {
        let across = self.across.max(1);
        let gap = GAP * zoom;
        let wide = (rect.width() - gap * (across - 1) as f32) / across as f32;
        let size = vec2(wide.max(0.0), (self.tall + NAME) * zoom);
        let at = vec2((tile % across) as f32, (tile / across) as f32);
        Rect::from_min_size(rect.min + at * (size + vec2(gap, gap)), size)
    }

    /// Draw it, `picture` painting each tile's in the place it is handed, whose corners are
    /// [`theme::RADIUS_SM`] round, and say which was clicked. A click on the one in use asks for
    /// nothing.
    pub fn show(
        &self,
        ui: &mut Ui,
        rect: Rect,
        theme: &Theme,
        zoom: f32,
        mut picture: impl FnMut(&Painter, Rect, usize),
    ) -> Option<usize> {
        let mut clicked = None;
        let radius = CornerRadius::same(theme::RADIUS_SM);
        let font = tiny(zoom);
        for (i, name) in self.tiles.iter().enumerate() {
            let place = self.place(rect, i, zoom);
            if !ui.is_rect_visible(place) {
                continue;
            }
            let chosen = self.chosen == Some(i);
            let called = format!("{} {name}", self.name);
            let tile = ui.interact(place, ui.id().with(("tile", &called)), Sense::click());
            tile.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, chosen, &called));
            crate::ui::cursor(&tile, CursorIcon::PointingHand);
            if tile.clicked() && !chosen {
                clicked = Some(i);
            }

            let shown = place.with_max_y(place.min.y + self.tall * zoom);
            let painter = ui.painter();
            painter.rect_filled(shown, radius, theme.bg_tertiary());
            picture(
                &painter.with_clip_rect(shown.intersect(painter.clip_rect())),
                shown,
                i,
            );
            let (edge, ink) = if chosen {
                (Stroke::new(2.0, theme.primary()), theme.text_primary())
            } else if tile.hovered() {
                (Stroke::new(1.0, theme.text_muted()), theme.text_primary())
            } else {
                (Stroke::new(1.0, theme.edge()), theme.text_secondary())
            };
            painter.rect_stroke(shown, radius, edge, StrokeKind::Inside);
            let (fits, _) = fit_text(ui.ctx(), &font, name, place.width(), Keep::Start);
            let cut = fits.len() != name.len();
            let at = pos2(place.center().x, place.max.y - NAME * 0.5 * zoom);
            painter.text(at, Align2::CENTER_CENTER, fits, font.clone(), ink);
            if cut {
                tile.on_hover_text(*name);
            }
        }
        clicked
    }
}
