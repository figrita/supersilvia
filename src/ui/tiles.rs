// SPDX-License-Identifier: AGPL-3.0-or-later

//! A grid of ready-made choices, each a picture of what it does with its name under it: the looks
//! of words on a timeline, the looks of a picture.
//!
//! It is drawn in a rect its caller gives it, at any zoom, and how tall that has to be is known
//! before anything is drawn ([`Grid::height`]). The picture is the caller's to paint, so one that
//! has not been made yet leaves its tile empty and moves nothing.

use crate::ui::icon::{self, Icon};
use crate::ui::node_widget::{Keep, fit_text, tiny};
use crate::ui::theme::{self, Theme};
use eframe::egui::{
    Align2, CornerRadius, CursorIcon, Painter, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2,
    WidgetInfo, WidgetType, pos2, vec2,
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
        self.height_of(self.tiles.len(), zoom)
    }

    /// The same with [`Self::one_more`] at its end.
    pub fn height_and_one(&self, zoom: f32) -> f32 {
        self.height_of(self.tiles.len() + 1, zoom)
    }

    fn height_of(&self, tiles: usize, zoom: f32) -> f32 {
        let rows = tiles.div_ceil(self.across.max(1)) as f32;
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
        picture: impl FnMut(&Painter, Rect, usize),
    ) -> Option<usize> {
        self.show_with(ui, rect, theme, zoom, picture, |_, _| {})
    }

    /// The same, `more` being handed each tile, for what else there is to do with one.
    pub fn show_with(
        &self,
        ui: &mut Ui,
        rect: Rect,
        theme: &Theme,
        zoom: f32,
        mut picture: impl FnMut(&Painter, Rect, usize),
        mut more: impl FnMut(&Response, usize),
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
            more(&tile, i);
            if cut {
                tile.on_hover_text(*name);
            }
        }
        clicked
    }

    /// One tile more, that is none of the choices and adds one: a plus with `under` written below
    /// it, `called` this. It answers nothing where there is nothing to add, `can` being false.
    pub fn one_more(
        &self,
        ui: &Ui,
        rect: Rect,
        (under, called): (&str, &str),
        can: bool,
        theme: &Theme,
        zoom: f32,
    ) -> Response {
        let place = self.place(rect, self.tiles.len(), zoom);
        let tile = ui.interact(place, ui.id().with(("tile", called)), Sense::click());
        tile.widget_info(|| WidgetInfo::labeled(WidgetType::Button, can, called));
        if can {
            crate::ui::cursor(&tile, CursorIcon::PointingHand);
        }
        let shown = place.with_max_y(place.min.y + self.tall * zoom);
        let radius = CornerRadius::same(theme::RADIUS_SM);
        let (edge, ink) = match (can, tile.hovered()) {
            (true, true) => (theme.text_muted(), theme.text_primary()),
            (true, false) => (theme.edge(), theme.text_secondary()),
            _ => (theme.edge(), theme.text_disabled()),
        };
        let (painter, edge) = (ui.painter(), Stroke::new(1.0, edge));
        painter.rect_stroke(shown, radius, edge, StrokeKind::Inside);
        let plus = Rect::from_center_size(shown.center(), Vec2::splat(12.0 * zoom));
        icon::paint(painter, plus, Icon::Plus, ink);
        let at = pos2(place.center().x, place.max.y - NAME * 0.5 * zoom);
        painter.text(at, Align2::CENTER_CENTER, under, tiny(zoom), ink);
        tile
    }
}
