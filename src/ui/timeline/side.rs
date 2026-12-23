// SPDX-License-Identifier: AGPL-3.0-or-later

//! The panel beside the picture: what the selected clip has to set, or the timeline itself.

use super::{Desk, Drawn, View};
use eframe::egui::Ui;

#[derive(Debug, Clone, Default)]
pub(super) struct Side {}

pub(super) fn show(ui: &mut Ui, desk: &mut Desk, view: &View<'_>, _out: &mut Drawn) {
    let name = desk
        .subject(view.timeline)
        .map_or_else(|| "Timeline".to_owned(), |c| view.media.name(&c.source));
    ui.label(name);
}
