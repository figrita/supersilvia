// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rows of clips, the ruler over them and every gesture on them.

use super::{Desk, Drawn, View};
use eframe::egui::Ui;

/// What is held between frames while a gesture runs.
#[derive(Debug, Clone, Default)]
pub(super) struct Rows {}

pub(super) fn show(ui: &mut Ui, _desk: &mut Desk, view: &View<'_>, _out: &mut Drawn) {
    for row in &view.timeline.rows {
        ui.label(format!(
            "{}: {} clips",
            view.timeline.row_name(row.id),
            row.clips.len()
        ));
    }
}
