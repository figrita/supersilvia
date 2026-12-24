// SPDX-License-Identifier: AGPL-3.0-or-later

//! What color clips have to set: their color, or the two of a gradient and the way it goes.

use super::super::{Drawn, View};
use super::clip::{Set, default_menu, plain};
use super::{Rows, Side};
use crate::graph::ControlRange;
use crate::timeline::edit::{Change, Edit, setting};
use crate::timeline::paint::Paint;
use crate::timeline::words::Ink;
use crate::timeline::{Clip, Source};
use crate::ui::canvas::CONTROL_ROW_PITCH;
use crate::ui::number::{NumberAction, NumberSpec};
use eframe::egui::Ui;

const COLOR: &str = "Color";
const FIRST: &str = "Its color";
const SECOND: &str = "Second color";
const DIRECTION: &str = "Direction";

fn paint(clip: &Clip) -> Option<&Paint> {
    match &clip.source {
        Source::Color(paint) => Some(paint),
        _ => None,
    }
}

/// The changes that leave every one of `clips` with its color as `to` has it.
fn repaint(view: &View<'_>, clips: &Set<'_>, to: impl Fn(&mut Paint)) -> Vec<Change> {
    setting(view.timeline, &clips.ids, |clip| {
        if let Source::Color(paint) = &mut clip.source {
            to(paint);
        }
    })
}

/// What a gradient goes to until it is told: to black, or from black to white.
fn second(Ink([r, g, b, a]): Ink) -> Ink {
    if r.max(g).max(b) < 48 {
        Ink([255, 255, 255, a])
    } else {
        Ink([0, 0, 0, a])
    }
}

pub(super) fn show(
    ui: &mut Ui,
    rows: Rows<'_>,
    side: &mut Side,
    view: &View<'_>,
    clips: &Set<'_>,
    out: &mut Drawn,
) {
    let Some(first) = clips.clips.first().and_then(|c| paint(c)) else {
        return;
    };
    if !rows.section(ui, COLOR, side) {
        return;
    }
    let same = |of: fn(&Paint) -> bool| clips.same(|c| paint(c).is_some_and(of));
    let band = Rows::band(ui, CONTROL_ROW_PITCH);
    rows.label(ui, band, COLOR);
    if let Some(ink) = rows.swatch(ui, side, band, (FIRST, "clip color"), first.color) {
        let changes = repaint(view, clips, |paint| paint.color = ink);
        out.edit(view.node, Edit::live("Change color", changes));
    }

    let graded = same(|paint| paint.to.is_some());
    let chosen = graded.map(usize::from);
    if let Some(i) = rows.segments(ui, "Fill", "fill", &["Plain", "Gradient"], chosen) {
        let changes = repaint(view, clips, |paint| {
            let to = paint.to.unwrap_or_else(|| second(paint.color));
            paint.to = (i == 1).then_some(to);
        });
        out.edit(view.node, Edit::new("Change fill", changes));
    }

    let Some(to) = first.to.filter(|_| graded == Some(true)) else {
        return;
    };
    let band = Rows::band(ui, CONTROL_ROW_PITCH);
    rows.label(ui, band, SECOND);
    if let Some(ink) = rows.swatch(ui, side, band, (SECOND, "clip second color"), to) {
        let changes = repaint(view, clips, |paint| paint.to = Some(ink));
        out.edit(view.node, Edit::live("Change second color", changes));
    }
    direction(ui, rows, side, view, (clips, first.turn), out);
}

/// Which way a gradient goes, in turns as every other angle is.
fn direction(
    ui: &mut Ui,
    rows: Rows<'_>,
    side: &mut Side,
    view: &View<'_>,
    (clips, turn): (&Set<'_>, u32),
    out: &mut Drawn,
) {
    const STEP: &str = "Turn gradient";
    let turns = |turn: u32| turn as f32 / Paint::ROUND as f32;
    let range = ControlRange {
        min: 0.0,
        max: 1.0,
        step: turns(1),
    };
    let mixed = clips.same(|c| paint(c).map(|p| p.turn)).is_none();
    let spec = NumberSpec {
        unit: crate::nodes::TURNS,
        ..plain(DIRECTION, (turns(turn), mixed), turns(Paint::DOWN), range)
    };
    let (action, _, slot) = rows.number(ui, "gradient direction", &spec);
    let action = action.or_else(|| default_menu(ui, side, DIRECTION, slot, view.theme));
    let turned = |to: u32| repaint(view, clips, |paint| paint.turn = to);
    match action {
        Some(NumberAction::Set(to)) => {
            let to = (to * Paint::ROUND as f32).round().max(0.0) as u32;
            out.edit(view.node, Edit::live(STEP, turned(to)));
        }
        Some(NumberAction::ResetAll) => {
            out.edit(view.node, Edit::new(STEP, turned(Paint::DOWN)));
        }
        Some(NumberAction::Cancel(_)) => out.effects.cancel_timeline = Some(view.node),
        Some(NumberAction::OpenRange) => side.menu = Some(DIRECTION),
        Some(NumberAction::SetStep(_) | NumberAction::Learn) | None => {}
    }
}
