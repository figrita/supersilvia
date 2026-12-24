// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is let go of over the picture goes on the timeline from the playhead on, as a double click
//! in Media has it. The rows are where a hand says which frame.

use crate::ui::timeline::{Drawn, LetGo, View, in_hand, put_down};
use eframe::egui::{Rect, Stroke, StrokeKind, Ui};

/// Ring the frame while something is carried over `area`, and take it when it is let go of there.
/// Files from outside are put in the same place by the app, which only has to be told of the rows.
pub(super) fn show(ui: &Ui, view: &View<'_>, area: Rect, on: Rect, out: &mut Drawn) {
    if !view.open() || !ui.rect_contains_pointer(area) {
        return;
    }
    let carried = in_hand(ui.ctx(), view.media);
    let outside = ui.input(|i| !i.raw.hovered_files.is_empty());
    if carried.is_some() || outside {
        let line = Stroke::new(2.0, view.theme.primary());
        let ring = ui.painter();
        ring.rect_stroke(on, 0.0, line, StrokeKind::Outside);
    }
    if let Some((source, part)) = carried
        && ui.input(|i| i.pointer.any_released())
    {
        put_down(ui.ctx());
        let from = view.timeline.fps.frame(view.head.at);
        out.landed = Some((source, part, LetGo::Next(from)));
    }
}
