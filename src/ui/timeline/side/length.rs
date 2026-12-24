// SPDX-License-Identifier: AGPL-3.0-or-later

//! How long the clips chosen are, as a number: one, or as many stills as are to be three seconds
//! each.
//!
//! It is their ends that are drawn ([`lasting`]), so a clip begins where it did, stops where the
//! next one begins and where its source has no more to play, and what is linked to it goes along.
//! Where the timeline ripples nothing is in the way, and what comes after each goes with its end.

use super::super::rows::gone;
use super::super::{Desk, Drawn, View};
use super::Rows;
use super::clip::{Set, default_menu, plain};
use crate::graph::ControlRange;
use crate::timeline::edit::{Edit, STILL, lasting, longest, restating, ripple};
use crate::timeline::{Clip, RowKind, Shape, Source};
use crate::ui::number::{NumberAction, NumberSpec};
use eframe::egui::Ui;
use std::collections::HashSet;
use std::sync::Arc;

const LABEL: &str = "Length";

/// How far the number goes, in seconds, where nothing chosen is longer or has more to play.
const MOST: f64 = 600.0;

pub(super) fn show(
    ui: &mut Ui,
    rows: Rows<'_>,
    desk: &mut Desk,
    view: &View<'_>,
    clips: &[&Clip],
    out: &mut Drawn,
) {
    let fps = view.timeline.fps;
    let shape = |s: &Source| -> Shape { view.media.shape(s).unwrap_or_default() };
    // A video's own sound goes with it, however long that is.
    let picture = |c: &Clip| c.source.kind() == RowKind::Picture;
    let links: HashSet<u32> = (clips.iter().filter(|c| picture(c)))
        .filter_map(|c| c.link)
        .collect();
    let with = |c: &Clip| c.link.is_some_and(|link| links.contains(&link));
    let all = Set::of(clips, |c| picture(c) || !with(c));
    let Some(first) = all.clips.iter().min_by_key(|c| c.start) else {
        return;
    };
    // All that is left to play of a file, and of anything else what a new one has.
    let whole = |c: &Clip| {
        let left = longest(c, fps, shape(&c.source).seconds);
        left.map_or(STILL, |left| fps.seconds(left))
    };
    let most = all
        .clips
        .iter()
        .map(|c| whole(c).max(fps.seconds(c.length)));
    let range = ControlRange {
        min: fps.seconds(1) as f32,
        max: most.fold(MOST, f64::max) as f32,
        step: fps.seconds(1) as f32,
    };
    let mixed = all.same(|c| c.length).is_none();
    let value = (fps.seconds(first.length) as f32, mixed);
    let spec = NumberSpec {
        unit: "s",
        ..plain(LABEL, value, whole(first) as f32, range)
    };
    let (action, _, slot) = rows.number(ui, "clip length", &spec);
    let action = action.or_else(|| default_menu(ui, &mut desk.side, LABEL, slot, view.theme));
    let to: &dyn Fn(&Clip) -> f64 = match &action {
        Some(NumberAction::Set(seconds)) => &|_| f64::from(*seconds),
        Some(NumberAction::ResetAll) => &whole,
        Some(NumberAction::Cancel(_)) => {
            out.effects.cancel_timeline = Some(view.node);
            return;
        }
        Some(NumberAction::OpenRange) => {
            desk.side.menu = Some(LABEL);
            return;
        }
        Some(NumberAction::SetStep(_) | NumberAction::Learn) | None => return,
    };

    let rippling = desk.rippling();
    let began = desk
        .side
        .began
        .get_or_insert_with(|| Arc::clone(view.timeline));
    let to = |clip: &Clip| fps.nearest(to(clip)).max(1);
    let (then, ids) = lasting(began, &all.ids, to, rippling, shape);
    let changes = if rippling {
        ripple::between(view.timeline, &then)
    } else {
        restating(view.timeline, &then, &ids)
    };
    if !ui.input(|i| i.pointer.any_down()) {
        out.said = gone(view.timeline, &desk.selected, &changes).or(out.said.take());
    }
    out.edit(view.node, Edit::live("Change length", changes).by(&ids));
}
