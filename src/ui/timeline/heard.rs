// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is done to sounds by how loud they are, as the rows' menus and the panel both do it, and
//! what is said of it: brought up to full, down under other sounds, or without their pauses.

use super::rows::gone;
use super::{Desk, Drawn, Media, View};
use crate::timeline::edit::{Edit, Tight, dipping, leveling, unpausing};
use crate::timeline::{Clip, ClipId, Fps, RowKind};
use std::collections::BTreeSet;

/// The sounds among `ids` as loud as they go.
pub(super) fn level(view: &View<'_>, ids: &BTreeSet<ClipId>, out: &mut Drawn) {
    if !is_known(view, |clip| ids.contains(&clip.id), out) {
        return;
    }
    let changes = leveling(view.timeline, ids, |source| view.media.wave(source));
    if changes.is_empty() {
        out.said = Some("It is as loud as it goes.".to_owned());
    }
    out.edit(view.node, Edit::new("Normalize volume", changes));
}

/// The sounds among `ids` down while another is heard over them.
pub(super) fn dip(view: &View<'_>, ids: &BTreeSet<ClipId>, out: &mut Drawn) {
    if !is_known(view, |_| true, out) {
        return;
    }
    let changes = dipping(view.timeline, ids, |source| view.media.wave(source));
    if changes.is_empty() {
        out.said = Some("Nothing is heard over it.".to_owned());
    }
    out.edit(view.node, Edit::new("Dip under other sounds", changes));
}

/// The pauses cut out of the sounds among `ids`, and what is left of them chosen.
pub(super) fn cut_out(desk: &mut Desk, view: &View<'_>, ids: &BTreeSet<ClipId>, out: &mut Drawn) {
    if !is_known(view, |clip| ids.contains(&clip.id), out) {
        return;
    }
    let timeline = view.timeline;
    let wave = |source: &_| view.media.wave(source);
    let tight = unpausing(timeline, ids, desk.rippling(), wave);
    let words = gone(timeline, ids, &tight.changes);
    let said = [Some(said(&tight, timeline.fps)), words];
    out.said = Some(said.into_iter().flatten().collect::<Vec<_>>().join(" "));
    if tight.pauses > 0 {
        out.edit(view.node, Edit::new("Cut out the pauses", tight.changes));
        desk.selected = tight.pieces;
    }
}

/// Whether the timeline can be edited, and it is known how loud each of these clips is. Where that
/// is still to come it is said.
fn is_known(view: &View<'_>, which: impl Fn(&Clip) -> bool, out: &mut Drawn) -> bool {
    let mut clips = view.timeline.clips().filter(|clip| which(clip));
    let coming = clips.any(|clip| is_coming(clip, view.media));
    if coming {
        out.said = Some("The sound is still being listened to.".to_owned());
    }
    view.open() && !coming
}

/// Whether how loud a sound is will be known and is not yet.
fn is_coming(clip: &Clip, media: &dyn Media) -> bool {
    let source = &clip.source;
    let sounds = media.shape(source).is_none_or(|shape| shape.sound);
    let sounds = sounds && source.kind() == RowKind::Sound && !media.state(source).is_lost();
    sounds && media.wave(source).is_none_or(|w| w.peaks.is_empty())
}

fn said(tight: &Tight, fps: Fps) -> String {
    let many = match tight.pauses {
        0 => return "There is no pause to cut out.".to_owned(),
        1 => "1 pause cut out".to_owned(),
        many => format!("{many} pauses cut out"),
    };
    if tight.closed {
        format!("{many}, {:.1} s shorter.", fps.seconds(tight.frames))
    } else {
        format!("{many}. Another clip is in the way of closing every gap.")
    }
}
