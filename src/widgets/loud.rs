// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a Sound Out plays: how loud each side of it is, over the wave itself.
//!
//! The wave is drawn against full, top and bottom, so a quiet sound looks quiet. All of it is as
//! high whatever is heard.

use super::{RegionDef, RegionEvent, RegionUi};
use crate::graph::Node;
use crate::ui::scope;
use eframe::egui::{Rect, Shape, Stroke, WidgetInfo, WidgetType, pos2, vec2};

pub const LOUD: RegionDef = RegionDef {
    size: |_: &Node, _| HEIGHT,
    show,
    ..RegionDef::EMPTY
};

const HEIGHT: f32 = 78.0;
/// The two bars, and how thick each is.
const BARS: f32 = 22.0;
const BAR: f32 = 5.0;

fn show(r: &mut RegionUi<'_>) -> Vec<RegionEvent> {
    let loud = r.live.loud.unwrap_or_default();
    let side = 8.0 * r.zoom;
    let (bars, wave) = r.rect.split_top_bottom_at_y(r.rect.min.y + BARS * r.zoom);
    let bars = bars.shrink2(vec2(side, 0.0));
    let ink = r.theme.port(crate::graph::PortType::SoundNumber);
    scope::loudness(r.ui.painter(), bars, BAR * r.zoom, &loud, ink, r.theme);
    let response = r.ui.interact(
        bars,
        r.ui.id().with(("loud", r.id)),
        eframe::egui::Sense::hover(),
    );
    let name = r.name(if loud.is_over() {
        "level, too loud"
    } else {
        "level"
    });
    response.widget_info(|| WidgetInfo::labeled(WidgetType::ProgressIndicator, true, &name));
    response.on_hover_text("How loud it is. Past the line it is turned down to fit.");

    let middle = wave.center().y;
    let painter = r.ui.painter();
    let faint = Stroke::new(1.0, r.theme.border_subtle());
    painter.hline(wave.x_range(), middle, faint);
    let Some(ring) = r.live.trace.filter(|ring| ring.len() >= 2 && r.zoom >= 0.4) else {
        return Vec::new();
    };
    let tall = wave.height() * 0.5 - 4.0 * r.zoom;
    let across = |at: f64| wave.min.x + wave.width() * (at / f64::from(ring.span())) as f32;
    let line = ring
        .iter()
        .map(|s| pos2(across(s.at), middle - s.value.clamp(-1.0, 1.0) * tall));
    let clip: Rect = wave.intersect(r.ui.clip_rect());
    let stroke = Stroke::new(1.5 * r.zoom, ink);
    painter
        .with_clip_rect(clip)
        .add(Shape::line(line.collect(), stroke));
    Vec::new()
}
