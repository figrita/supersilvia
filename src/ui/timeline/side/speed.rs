// SPDX-License-Identifier: AGPL-3.0-or-later

//! How fast the clips selected go through what they play: a number, the speeds most asked for, and
//! which way it goes.

use super::super::{Desk, Drawn, View, speeds};
use super::clip::{Set, beside, plain, set};
use super::{Rows, ZOOM};
use crate::graph::ControlRange;
use crate::timeline::{Clip, RowKind, SPEEDS};
use crate::ui::check;
use crate::ui::number::{NumberAction, NumberSpec};
use eframe::egui::{Rect, Ui};
use std::sync::Arc;

/// What a change of it is called in the Edit menu.
const NAME: &str = "Change speed";

pub(super) fn show(ui: &mut Ui, rows: Rows<'_>, desk: &mut Desk, timed: &Set<'_>, out: &mut Drawn) {
    const LABEL: &str = "Speed";
    let view = rows.view;
    let along = desk.along(view.graph, view.node);
    let side = &mut desk.side;
    let range = ControlRange {
        min: SPEEDS.0 as f32,
        max: SPEEDS.1 as f32,
        step: 0.01,
    };
    let now = |name: &'static str, to: &dyn Fn(f64) -> f64| {
        speeds::pacing(view, name, view.timeline, &timed.ids, along.clone(), to)
    };
    let first = timed.clips.first().map_or(1.0, |c| c.speed.abs());
    let mixed = timed.same(|c| c.speed.abs().to_bits()).is_none();
    let spec = NumberSpec {
        unit: "x",
        log: true,
        ..plain(LABEL, (first as f32, mixed), 1.0, range)
    };
    let (action, band, slot) = rows.number(ui, side, "clip speed", &spec, out);
    pitch(ui, view, timed, beside(band, slot), out);
    match action {
        Some(NumberAction::Set(to)) => {
            let (from, keys) = side.turning(view).from.clone();
            let along = along.is_some().then(|| keys.into());
            let turned = |was: f64| f64::from(to).copysign(was);
            let mut edit = speeds::pacing(view, NAME, &from, &timed.ids, along, turned);
            edit.live = true;
            let left = view.timeline.apply(&edit.changes).ok();
            let keys = if edit.keys.is_empty() {
                view.graph.automation_keys(view.node)
            } else {
                edit.keys.clone()
            };
            side.turning(view).left = left.map(|left| (Arc::new(left), keys));
            out.edit(view.node, edit);
        }
        Some(NumberAction::ResetAll) => out.edit(view.node, now(NAME, &|_| 1.0)),
        _ => {}
    }

    let common: Vec<f64> = (speeds::OFFERED.into_iter())
        .filter_map(|(speed, common)| common.then_some(speed))
        .collect();
    let chosen = (common.iter()).position(|to| timed.clips.iter().all(|c| speeds::is_at(c, *to)));
    let captions: Vec<String> = common.iter().map(|to| speeds::times(*to)).collect();
    let captions: Vec<&str> = captions.iter().map(String::as_str).collect();
    if let Some(i) = rows.segments(ui, "", "speed", &captions, chosen) {
        out.edit(view.node, now(NAME, &|was| common[i].copysign(was)));
    }

    // Held is neither way, and is not a speed a hand scrubs to.
    let going = timed.same(|c| {
        if c.speed == 0.0 {
            2
        } else {
            usize::from(c.speed < 0.0)
        }
    });
    let ways = ["Forward", "Reverse", "Hold"];
    if let Some(i) = rows.segments(ui, "Plays", "plays", &ways, going) {
        let edit = now(ways[i], &|was| {
            let fast = if was == 0.0 { 1.0 } else { was.abs() };
            [fast, -fast, 0.0][i]
        });
        out.edit(view.node, edit);
    }
}

/// Beside the speed, whether the sound keeps its pitch at it: the clips' own, and what is linked
/// to a video's.
fn pitch(ui: &mut Ui, view: &View<'_>, timed: &Set<'_>, slot: Rect, out: &mut Drawn) {
    let ids = view.timeline.with_links(&timed.ids);
    let rows = view.timeline.rows.iter();
    let sounds = rows.filter(|row| row.kind == RowKind::Sound);
    let sounds: Vec<&Clip> = (sounds.flat_map(|row| &row.clips))
        .filter(|c| ids.contains(&c.id))
        .collect();
    if sounds.is_empty() {
        return;
    }
    let keeps = !sounds[0].tape;
    let keeps = sounds.iter().all(|c| c.tape != keeps).then_some(keeps);
    let name = "keep pitch";
    let tick = check::tick(ui, slot, "Keep pitch", keeps, name, view.theme, ZOOM);
    if tick.clicked() {
        let ids = sounds.iter().map(|c| c.id).collect();
        set(view, out, "Keep pitch", &ids, |c| {
            c.tape = keeps == Some(true);
        });
    }
}
