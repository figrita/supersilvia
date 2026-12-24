// SPDX-License-Identifier: AGPL-3.0-or-later

//! How long a clip is, as a number.
//!
//! It is its end that is drawn ([`lasting`]), so it begins where it did, stops where the next one
//! begins and where its source has no more to play, and what is linked to it goes along. Where the
//! timeline ripples nothing is in the way on the film, and what comes after goes with the end.

use super::super::{Desk, Drawn};
use super::clip::plain;
use super::{Rows, as_it_is};
use crate::graph::ControlRange;
use crate::timeline::Clip;
use crate::timeline::edit::{Edit, STILL, lasting, longest, restating, ripple};
use crate::ui::number::{NumberAction, NumberSpec};
use eframe::egui::Ui;

const LABEL: &str = "Length";

/// How far the number goes, in seconds, where the clip is no longer and has no more to play.
const MOST: f64 = 600.0;

pub(super) fn show(ui: &mut Ui, rows: Rows<'_>, desk: &mut Desk, clip: &Clip, out: &mut Drawn) {
    let view = rows.view;
    let fps = view.timeline.fps;
    let long = fps.seconds(clip.length);
    // All that is left to play of a file, and of anything else what a new one has.
    let left = longest(clip, fps, view.shape(&clip.source).seconds);
    let whole = left.map_or(STILL, |left| fps.seconds(left));
    let range = ControlRange {
        min: fps.seconds(1) as f32,
        max: MOST.max(whole).max(long) as f32,
        step: fps.seconds(1) as f32,
    };
    let spec = NumberSpec {
        unit: "s",
        ..plain(LABEL, (long as f32, false), whole as f32, range)
    };
    let (action, ..) = rows.number(ui, &mut desk.side, "clip length", &spec, out);
    let to = match action {
        Some(NumberAction::Set(seconds)) => fps.nearest(f64::from(seconds)),
        Some(NumberAction::ResetAll) => fps.nearest(whole),
        _ => return,
    };

    let rippling = desk.rippling();
    let (began, keys) = desk.side.began.get_or_insert_with(|| as_it_is(view));
    let mut along: Option<ripple::Along> = rippling.then(|| keys.clone().into());
    let changes = ripple::resizing(began, clip.id, along.as_mut(), |timeline| {
        lasting(timeline, clip.id, to, |s| view.shape(s))
    });
    let Ok(then) = began.apply(&changes) else {
        return;
    };
    let ids = began.linked(clip.id);
    let changes = if rippling {
        ripple::between(view.timeline, &then)
    } else {
        restating(view.timeline, &then, &ids)
    };
    let edit = Edit::live("Change length", changes);
    out.edit(view.node, edit.by(&ids).along(along));
}
