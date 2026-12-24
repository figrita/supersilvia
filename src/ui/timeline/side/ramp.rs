// SPDX-License-Identifier: AGPL-3.0-or-later

//! The ways the speed of a clip can move over it: a row that says which it does, and under it while
//! that is open a tile for each, of the line its speed makes.

use super::super::View;
use super::clip::Set;
use super::{Rows, Side};
use crate::timeline::Frames;
use crate::timeline::edit::{Ramp, ramp_of};
use crate::ui::number;
use crate::ui::theme::Theme;
use crate::ui::tiles::Grid;
use eframe::egui::{Painter, Rect, Shape, Stroke, Ui, pos2, vec2};

const RAMP: &str = "Ramp";

/// How wide the tiles are together, which their names want, and how tall the picture on one is.
const WIDE: f32 = 350.0;
const TALL: f32 = 32.0;

/// The one that was chosen.
pub(super) fn show(
    ui: &mut Ui,
    rows: Rows<'_>,
    side: &mut Side,
    view: &View<'_>,
    timed: &Set<'_>,
) -> Option<Ramp> {
    let now = timed.same(|clip| ramp_of(view.timeline, clip));
    let shown = match now {
        Some(Some(ramp)) => ramp.label(),
        // Of a hand's making, or trimmed since.
        Some(None) => "Keys",
        None => number::MIXED,
    };
    let names = Ramp::ALL.map(Ramp::label);
    let grid = Grid {
        name: "ramp",
        tiles: &names,
        chosen: Ramp::ALL.iter().position(|r| now == Some(Some(*r))),
        across: 3,
        tall: TALL,
    };
    let picked = rows.tiles(ui, RAMP, side, shown, (grid, WIDE), |painter, rect, i| {
        paint(painter, rect, Ramp::ALL[i], view.theme);
    });
    picked.map(|i| Ramp::ALL[i])
}

/// How fast it is from the clip's start to its end, over a line at the speed it was.
fn paint(painter: &Painter, rect: Rect, ramp: Ramp, theme: &Theme) {
    let room = rect.shrink2(vec2(10.0, 7.0));
    let ink = if ramp == Ramp::Even {
        theme.text_muted()
    } else {
        let still = Stroke::new(1.0, theme.text_disabled());
        painter.hline(room.x_range(), room.center().y, still);
        theme.primary()
    };
    let line = Stroke::new(1.5, ink);
    // A point of the tile is a frame of it.
    let long = room.width() as Frames + 1;
    let Some(curve) = ramp.line(long) else {
        painter.hline(room.x_range(), room.center().y, line);
        return;
    };
    let points = (0..long).map(|at| {
        // Twice as fast is as far up as half is down.
        let up = curve.at(at as f64).log2() * 0.5;
        pos2(room.min.x + at as f32, room.center().y - up * room.height())
    });
    painter.add(Shape::line(points.collect(), line));
}
