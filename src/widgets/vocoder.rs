// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a Vocoder hears: how loud each band of its voice is, from the lowest to the highest, which is
//! what it lays on the synth. While it is frozen they stand still.
//!
//! Read-only, and as high whatever is said: a hand carries the node by it.

use super::synth;
use super::{RegionDef, RegionEvent, RegionUi};
use crate::graph::PortType;
use crate::nodes::sound::vocoder::BANDS;
use crate::ui::{surface, theme};
use eframe::egui::{Align2, CornerRadius, Rect, Sense, Stroke, WidgetType, vec2};

pub const VOCODER: RegionDef = RegionDef {
    size: |_, _| TOP + HIGH + LINE,
    show,
    ..RegionDef::EMPTY
};

const SIDE: f32 = 10.0;
const TOP: f32 = 6.0;
const HIGH: f32 = 64.0;
/// The words under it.
const LINE: f32 = 20.0;

fn show(r: &mut RegionUi<'_>) -> Vec<RegionEvent> {
    let z = r.zoom;
    let well = Rect::from_min_size(
        r.rect.min + vec2(SIDE, TOP) * z,
        vec2(r.rect.width() - 2.0 * SIDE * z, HIGH * z),
    );
    let painter = r.ui.painter();
    let radius = CornerRadius::same(theme::RADIUS_SM);
    surface::recessed(painter, well, radius, r.theme.well(), r.theme.edge());
    let inner = well.shrink2(vec2(5.0, 4.0) * z);
    let many: usize = r.node.option(BANDS).parse().unwrap_or(1);
    let wide = inner.width() / many as f32;
    let ink = r.theme.port(PortType::SoundNumber);
    for band in 0..many {
        let left = inner.min.x + band as f32 * wide;
        let lane = Rect::from_x_y_ranges(left + z..=left + wide - z, inner.y_range());
        let foot = Stroke::new(z.max(1.0), r.theme.border_subtle());
        painter.hline(lane.x_range(), lane.max.y, foot);
        let mut bar = lane;
        bar.min.y = lane.max.y - lane.height() * synth::level(r, band);
        painter.rect_filled(bar, 0.0, ink.gamma_multiply(0.75));
    }
    let under = well.max.y + 3.0 * z;
    for (x, align, words) in [
        (well.min.x, Align2::LEFT_TOP, "low"),
        (well.center().x, Align2::CENTER_TOP, "voice"),
        (well.max.x, Align2::RIGHT_TOP, "high"),
    ] {
        r.caption(
            eframe::egui::pos2(x, under),
            align,
            words,
            r.theme.text_muted(),
        );
    }
    let w =
        r.ui.interact(well, r.ui.id().with(("vocoder", r.id)), Sense::hover());
    crate::ui::accessible(&w, WidgetType::Label, r.name("voice"));
    w.on_hover_text("How loud each part of the voice is, from the lowest to the highest.");
    Vec::new()
}
