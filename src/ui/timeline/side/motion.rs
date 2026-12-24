// SPDX-License-Identifier: AGPL-3.0-or-later

//! The ways a picture can move while its clip is on: a row that says which it does, and under it
//! while that is open a tile for each, of what the view does.

use super::super::viewer::size_of;
use super::super::{Drawn, View};
use super::clip::Set;
use super::{RIGHT, Rows, Side, ZOOM};
use crate::timeline::edit::{Edit, Motion, animating, motion_of};
use crate::timeline::{Clip, Source};
use crate::ui::canvas::OPTION_ROW_PITCH;
use crate::ui::number;
use crate::ui::popup::Popup;
use crate::ui::theme::Theme;
use crate::ui::tiles::Grid;
use eframe::egui::{Painter, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

const MOTION: &str = "Motion";

/// How many tiles are side by side, how wide they are together, and how tall one's picture is.
const ACROSS: usize = 4;
const WIDE: f32 = 292.0;
const TALL: f32 = 32.0;
/// Round the tiles.
const MARGIN: f32 = 8.0;

pub(super) fn show(
    ui: &mut Ui,
    rows: Rows<'_>,
    side: &mut Side,
    view: &View<'_>,
    pictures: &Set<'_>,
    out: &mut Drawn,
) {
    // Words have no side that could come into the frame.
    let size = |clip: &Clip| {
        let sides = !matches!(clip.source, Source::Text(_));
        sides.then(|| size_of(clip, view)).flatten().map(|of| of.0)
    };
    let frame = view.timeline.frame;
    let now = pictures.same(|clip| motion_of(clip, frame, size(clip)));
    let shown = match now {
        Some(Some(motion)) => motion.label(),
        // Moved by a hand, or trimmed since.
        Some(None) => "Keys",
        None => number::MIXED,
    };
    let band = Rows::band(ui, OPTION_ROW_PITCH);
    rows.label(ui, band, MOTION);
    let band = band.with_max_x(band.max.x - RIGHT - rows.end);
    let button = rows.opener(ui, (band, band.width() * 0.6), MOTION, side, shown);
    if side.list != Some(MOTION) {
        return;
    }

    let names = Motion::ALL.map(Motion::label);
    let chosen = Motion::ALL.iter().position(|m| now == Some(Some(*m)));
    let grid = Grid {
        name: "motion",
        tiles: &names,
        chosen,
        across: ACROSS,
        tall: TALL,
    };
    let at = pos2(band.max.x - WIDE, button.rect.max.y);
    let menu = Popup::new(ui.id().with(MOTION), at).margin(MARGIN);
    let theme = view.theme;
    let menu = menu.show(ui.ctx(), theme, |ui| {
        let tiles = vec2(WIDE - 2.0 * MARGIN, grid.height(ZOOM));
        let (rect, _) = ui.allocate_exact_size(tiles, Sense::hover());
        grid.show(ui, rect, theme, ZOOM, |painter, rect, i| {
            paint(painter, rect, Motion::ALL[i], theme);
        })
    });
    if let Some(i) = menu.inner {
        let changes = animating(view.timeline, &pictures.ids, Motion::ALL[i], size);
        out.edit(view.node, Edit::new("Change motion", changes));
    }
    if menu.inner.is_some() || (menu.clicked_away && !button.clicked()) {
        side.list = None;
    }
}

/// Where the view is at the start of a motion and at its end: its middle, as a share of the way to
/// each side of the picture, and its size as a share of the picture's.
fn views(motion: Motion) -> [(Vec2, f32); 2] {
    const FAR: (Vec2, f32) = (Vec2::ZERO, 0.88);
    const NEAR: f32 = 0.42;
    let near = (Vec2::ZERO, NEAR);
    let pan = |to: Vec2| [(-to * 0.4, 0.55), (to * 0.4, 0.55)];
    match motion {
        Motion::Still => [FAR, FAR],
        Motion::ZoomIn => [FAR, near],
        Motion::ZoomOut => [near, FAR],
        Motion::ZoomAndPan => [FAR, (vec2(0.46, -0.46), NEAR)],
        Motion::PanLeft => pan(vec2(-1.0, 0.0)),
        Motion::PanRight => pan(vec2(1.0, 0.0)),
        Motion::PanUp => pan(vec2(0.0, -1.0)),
        Motion::PanDown => pan(vec2(0.0, 1.0)),
    }
}

/// The view where it begins, faint, where it ends, and an arrow from one to the other.
fn paint(painter: &Painter, rect: Rect, motion: Motion, theme: &Theme) {
    let tall = rect.height() - 6.0;
    let whole = Rect::from_center_size(rect.center(), vec2(tall * 16.0 / 9.0, tall));
    let [from, to] = views(motion).map(|(middle, size)| {
        let at = whole.center() + middle * whole.size() * 0.5;
        Rect::from_center_size(at, whole.size() * size)
    });
    let edge = |rect: Rect, ink| {
        painter.rect_stroke(rect, 1.0, Stroke::new(1.0, ink), StrokeKind::Inside);
    };
    if motion == Motion::Still {
        edge(to, theme.text_muted());
        return;
    }
    edge(from, theme.text_disabled());
    edge(to, theme.text_primary());
    let zooms = matches!(motion, Motion::ZoomIn | Motion::ZoomOut);
    let arrows = if zooms {
        // From each side of one to the other, across, where there is the most room.
        vec![
            (from.left_center(), to.left_center()),
            (from.right_center(), to.right_center()),
        ]
    } else if motion == Motion::ZoomAndPan {
        // From the corner across from it, since the two middles are close.
        vec![(from.lerp_inside(vec2(0.18, 0.82)), to.center())]
    } else {
        vec![(from.center(), to.center())]
    };
    for (from, to) in arrows {
        let way = (to - from).normalized();
        let ink = theme.primary();
        painter.line_segment([from + way * 2.0, to - way * 4.0], Stroke::new(1.0, ink));
        let side = way.rot90() * 2.5;
        let back = to - way * 5.0;
        let head = vec![to - way, back + side, back - side];
        painter.add(Shape::convex_polygon(head, ink, Stroke::NONE));
    }
}
