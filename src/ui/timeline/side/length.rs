// SPDX-License-Identifier: AGPL-3.0-or-later

//! How long a clip is, as a number.
//!
//! It is its end that is drawn ([`lasting`]), so it begins where it did, stops where the next one
//! begins and where its source has no more to play, and what is linked to it goes along.

use super::super::{Desk, Drawn};
use super::Rows;
use super::clip::plain;
use crate::graph::ControlRange;
use crate::timeline::Clip;
use crate::timeline::edit::{Edit, STILL, lasting, longest, restating};
use crate::ui::number::{NumberAction, NumberSpec};
use eframe::egui::Ui;
use std::sync::Arc;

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

    let began = (desk.side.began).get_or_insert_with(|| Arc::clone(view.timeline));
    let changes = lasting(began, clip.id, to, |s| view.shape(s));
    let Ok(then) = began.apply(&changes) else {
        return;
    };
    let changes = restating(view.timeline, &then, &began.linked(clip.id));
    out.edit(view.node, Edit::live("Change length", changes));
}
