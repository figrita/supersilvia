// SPDX-License-Identifier: AGPL-3.0-or-later

//! Whether the voice in a sound is cleaned, and by how much: a tick, and beside it while that is on
//! a number.

use super::super::{Drawn, View};
use super::clip::{Set, default_menu, plain, set};
use super::{Rows, Side};
use crate::graph::ControlRange;
use crate::timeline::edit::{Edit, setting};
use crate::ui::canvas::CONTROL_ROW_PITCH;
use crate::ui::number::{NumberAction, NumberSpec};
use eframe::egui::Ui;

/// What the row is called, and a change of it in the Edit menu.
const NAME: &str = "Clean voice";

/// How much a voice is cleaned at first: the room is well down and still there.
const HALF: f32 = 0.5;

pub(super) fn show(
    ui: &mut Ui,
    rows: Rows<'_>,
    side: &mut Side,
    view: &View<'_>,
    sounds: &Set<'_>,
    out: &mut Drawn,
) {
    let on = sounds.same(|c| c.clean.is_some());
    let amount = sounds.clips.iter().find_map(|c| c.clean);
    let Some(amount) = amount else {
        let band = Rows::band(ui, CONTROL_ROW_PITCH);
        if rows.tick(ui, band, NAME, "clean voice", on) {
            set(view, out, NAME, &sounds.ids, |c| c.clean = Some(HALF));
        }
        return;
    };
    let range = ControlRange {
        min: 0.0,
        max: 1.0,
        step: 0.01,
    };
    let of = |c: &crate::timeline::Clip| c.clean.map(f32::to_bits);
    let mixed = sounds.same(of).is_none();
    let spec = NumberSpec {
        // The tick says it.
        label: "",
        ..plain(NAME, (amount, mixed), HALF, range)
    };
    let (action, band, slot) = rows.number(ui, "clean voice amount", &spec);
    if rows.tick(ui, band, NAME, "clean voice", on) {
        // Where only some are, all of them.
        set(view, out, NAME, &sounds.ids, |c| {
            c.clean = (on != Some(true)).then(|| c.clean.unwrap_or(HALF));
        });
    }
    let action = action.or_else(|| default_menu(ui, side, NAME, slot, view.theme));
    match action {
        Some(NumberAction::Set(to)) => {
            let changes = setting(view.timeline, &sounds.ids, |c| c.clean = Some(to));
            out.edit(view.node, Edit::live(NAME, changes));
        }
        Some(NumberAction::ResetAll) => {
            set(view, out, NAME, &sounds.ids, |c| c.clean = Some(HALF));
        }
        Some(NumberAction::Cancel(_)) => out.effects.cancel_timeline = Some(view.node),
        Some(NumberAction::OpenRange) => side.menu = Some(NAME),
        Some(NumberAction::SetStep(_) | NumberAction::Learn) | None => {}
    }
}
