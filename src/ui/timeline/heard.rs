// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is done to sounds by how loud they are, as the rows' menus and the panel both do it, and
//! what is said of it: brought up to full, or down under other sounds.

use super::{Drawn, Media, View};
use crate::timeline::edit::{Edit, dipping, leveling};
use crate::timeline::{Clip, ClipId, RowKind};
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
