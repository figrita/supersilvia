// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which part of the frame a picture is in: a row that says it, under it while that is open a tile
//! for each way the frame can be shared out between the clips chosen, and once it is, a row for the
//! gap between them.

use super::super::viewer::{Handles, size_of};
use super::super::{Desk, Drawn, View};
use super::clip::{Set, default_menu, plain};
use super::{RIGHT, Rows, Side, ZOOM};
use crate::graph::ControlRange;
use crate::timeline::edit::{Edit, Layout, gapping, laying, layout_of, layouts, sharing};
use crate::timeline::{Clip, Given, Source};
use crate::ui::canvas::OPTION_ROW_PITCH;
use crate::ui::number::{self, NumberAction, NumberSpec};
use crate::ui::popup::Popup;
use crate::ui::theme::Theme;
use crate::ui::tiles::Grid;
use eframe::egui::{Painter, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

const LAYOUT: &str = "Layout";
const GAP: &str = "Gap";

/// How wide a tile is, how many are side by side at the most, and how tall one's picture is.
const TILE: f32 = 102.0;
const ACROSS: usize = 4;
const TALL: f32 = 40.0;
/// Round the tiles.
const MARGIN: f32 = 8.0;
/// Round the frame in a tile.
const ROUND: f32 = 4.0;

pub(super) fn show(
    ui: &mut Ui,
    rows: Rows<'_>,
    desk: &mut Desk,
    view: &View<'_>,
    pictures: &Set<'_>,
    out: &mut Drawn,
) {
    // Words are put on a frame and do not fill a part of it, and an adjustment is of what is
    // beneath it, wherever that is.
    let own = |clip: &Clip| match clip.source {
        Source::Text(_) => false,
        Source::Output(id) => !view.graph.is_given(id, Given::Beneath),
        _ => true,
    };
    let laid = Set::of(&pictures.clips, own);
    let side = &mut desk.side;
    if laid.is_empty() {
        return;
    }
    let (timeline, frame) = (view.timeline, view.timeline.frame);
    let size = |clip: &Clip| size_of(clip, view).map_or(frame, |of| of.0);
    let count = sharing(timeline, &laid.ids);
    let all = layouts(count, frame);
    let now = layout_of(timeline, &laid.ids, &all, size);
    let shown = match now {
        Some((i, _)) => all[i].name,
        None if count == 1 && laid.clips.len() > 1 => number::MIXED,
        None => "Custom",
    };
    let band = Rows::band(ui, OPTION_ROW_PITCH);
    rows.label(ui, band, LAYOUT);
    let band = band.with_max_x(band.max.x - RIGHT - rows.end);
    let button = rows.opener(ui, (band, band.width() * 0.6), LAYOUT, side, shown);

    let gap = now.map_or(0, |(_, gap)| gap);
    if now.is_some_and(|(i, _)| all[i].cells.iter().any(|cell| cell.parts())) {
        gaps(ui, rows, side, view, &laid, gap, out);
    }
    if side.list != Some(LAYOUT) {
        return;
    }

    let names: Vec<&str> = all.iter().map(|layout| layout.name).collect();
    let across = names.len().min(ACROSS);
    let grid = Grid {
        name: "layout",
        tiles: &names,
        chosen: now.map(|(i, _)| i),
        across,
        tall: TALL,
    };
    let wide = TILE * across as f32;
    let at = pos2(band.max.x - wide - 2.0 * MARGIN, button.rect.max.y);
    let menu = Popup::new(ui.id().with(LAYOUT), at).margin(MARGIN);
    let theme = view.theme;
    let menu = menu.show(ui.ctx(), theme, |ui| {
        let tiles = vec2(wide, grid.height(ZOOM));
        let (rect, _) = ui.allocate_exact_size(tiles, Sense::hover());
        grid.show(ui, rect, theme, ZOOM, |painter, rect, i| {
            paint(painter, rect, &all[i], frame, theme);
        })
    });
    if let Some(i) = menu.inner {
        let changes = laying(timeline, &laid.ids, &all[i], gap, size);
        out.edit(view.node, Edit::new("Change layout", changes));
        desk.viewer.handles = Handles::Follow;
    }
    if menu.inner.is_some() || (menu.clicked_away && !button.clicked()) {
        desk.side.list = None;
    }
}

/// The gap between the cells, in pixels of the frame.
fn gaps(
    ui: &mut Ui,
    rows: Rows<'_>,
    side: &mut Side,
    view: &View<'_>,
    laid: &Set<'_>,
    gap: u32,
    out: &mut Drawn,
) {
    let (w, h) = view.timeline.frame;
    let range = ControlRange {
        min: 0.0,
        max: (w.min(h) / 16 * 2) as f32,
        // Half of it goes on either side of a line that is between two pixels.
        step: 2.0,
    };
    let spec = NumberSpec {
        unit: "px",
        ..plain(GAP, (gap as f32, false), 0.0, range)
    };
    let (action, _, slot) = rows.number(ui, "layout gap", &spec);
    let gap = match action.or_else(|| default_menu(ui, side, GAP, slot, view.theme)) {
        Some(NumberAction::Set(gap)) => (gap * 0.5).round() as u32 * 2,
        Some(NumberAction::ResetAll) => 0,
        Some(NumberAction::Cancel(_)) => {
            out.effects.cancel_timeline = Some(view.node);
            return;
        }
        Some(NumberAction::OpenRange) => {
            side.menu = Some(GAP);
            return;
        }
        Some(NumberAction::SetStep(_) | NumberAction::Learn) | None => return,
    };
    let frame = view.timeline.frame;
    let size = |clip: &Clip| size_of(clip, view).map_or(frame, |of| of.0);
    let changes = gapping(view.timeline, &laid.ids, gap, size);
    out.edit(view.node, Edit::live("Change gap", changes));
}

/// The frame in its own shape, and the cells of it that are taken, the frontmost clip's brightest.
fn paint(painter: &Painter, rect: Rect, layout: &Layout, frame: (u32, u32), theme: &Theme) {
    let room = rect.shrink(ROUND);
    let (w, h) = (frame.0.max(1) as f32, frame.1.max(1) as f32);
    let times = (room.width() / w).min(room.height() / h);
    let whole = Rect::from_center_size(rect.center(), vec2(w, h) * times);
    painter.rect_filled(whole, 1.0, theme.bg_sunken());
    for (i, cell) in layout.cells.iter().enumerate() {
        let [left, right, top, bottom] = cell.sides(frame, 0).map(|side| side as f32 * times);
        let cell = Rect::from_min_max(pos2(left, top), pos2(right, bottom));
        let cell = cell.translate(whole.min.to_vec2()).shrink(0.5);
        let ink = theme.primary().gamma_multiply(0.6 - 0.12 * i as f32);
        painter.rect_filled(cell, 1.0, ink);
    }
    let edge = Stroke::new(1.0, theme.text_muted());
    painter.rect_stroke(whole, 1.0, edge, StrokeKind::Outside);
}
