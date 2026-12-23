// SPDX-License-Identifier: AGPL-3.0-or-later

//! The picture at the playhead, and the handles on the clip selected.

use super::{Desk, Drawn, View, letterbox};
use crate::render::Fit;
use crate::ui::Thumbnail;
use eframe::egui::{Color32, Shape, Ui};

#[derive(Debug, Clone, Default)]
pub(super) struct Viewer {}

pub(super) fn show(ui: &mut Ui, _desk: &mut Desk, view: &View<'_>, out: &mut Drawn) {
    let (w, h) = view.timeline.frame;
    let rect = letterbox(ui.max_rect().shrink(8.0), w as f32 / h as f32);
    ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
    out.effects.thumbnails.push(Thumbnail {
        node: view.node,
        port: None,
        rect,
        slot: ui.painter().add(Shape::Noop),
        fit: Fit::Letterbox,
        corners: crate::render::viewer::Corners::default(),
    });
}
