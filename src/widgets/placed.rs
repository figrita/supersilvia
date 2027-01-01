// SPDX-License-Identifier: AGPL-3.0-or-later

//! A sound on a node's body that goes onto a timeline: picked up by its wave as a file of the media is, or
//! sent there by the menu of a right click.

use super::{RegionEvent, RegionUi};
use crate::nodes::timelineplayer::timelines;
use crate::ui::maininput::Carried;
use crate::ui::menu;
use eframe::egui::{DragAndDrop, Response};

/// `wave` is that of the file the option `key` names: pick it up where it is dragged, and show its menu.
/// `noun` is what the menu calls it.
pub fn sound(
    r: &RegionUi<'_>,
    wave: &Response,
    key: &'static str,
    noun: &str,
) -> Option<RegionEvent> {
    let file = r.node.option(key);
    if wave.drag_started() && !file.is_empty() {
        DragAndDrop::set_payload(r.ui.ctx(), Carried(vec![file.to_owned()]));
    }
    let graph = r.live.arriving.map(|a| a.graph);
    let there = graph.map(timelines).unwrap_or_default();
    let mut out = None;
    wave.context_menu(|ui| {
        let has = !file.is_empty();
        for (timeline, _, name) in &there {
            if menu::row(ui, &format!("Add to {name}"), None, has).clicked() {
                out = Some(RegionEvent::OnTimeline {
                    file: file.to_owned(),
                    timeline: Some(*timeline),
                });
                ui.close();
            }
        }
        if menu::row(ui, "Add to a new timeline", None, has).clicked() {
            out = Some(RegionEvent::OnTimeline {
                file: file.to_owned(),
                timeline: None,
            });
            ui.close();
        }
        ui.separator();
        if menu::row(ui, "Choose a file…", None, true).clicked() {
            out = Some(RegionEvent::File { key, at: wave.rect });
            ui.close();
        }
        if menu::row(ui, &format!("Clear {noun}"), None, has).clicked() {
            out = Some(RegionEvent::Option { key, value: "" });
            ui.close();
        }
    });
    out
}
