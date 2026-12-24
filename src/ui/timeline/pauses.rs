// SPDX-License-Identifier: AGPL-3.0-or-later

//! The pauses of somebody talking, cut out as the rows' menus and the panel both do it, and what is
//! said of it.

use super::rows::gone;
use super::{Desk, Drawn, Media, View};
use crate::timeline::edit::{Edit, Tight, unpausing};
use crate::timeline::{Clip, ClipId, Fps, RowKind};
use std::collections::BTreeSet;

/// Cut the pauses out of the sounds among `ids`, and choose what is left of them.
pub(super) fn cut_out(desk: &mut Desk, view: &View<'_>, ids: &BTreeSet<ClipId>, out: &mut Drawn) {
    if !view.open() {
        return;
    }
    let timeline = view.timeline;
    let mut clips = timeline.clips().filter(|c| ids.contains(&c.id));
    if clips.any(|clip| is_coming(clip, view.media)) {
        out.said = Some("Its sound is still being listened to.".to_owned());
        return;
    }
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

/// Whether how loud a sound is will be known and is not yet.
fn is_coming(clip: &Clip, media: &dyn Media) -> bool {
    let source = &clip.source;
    let sounds = media.shape(source).is_none_or(|shape| shape.sound);
    let sounds = sounds && source.kind() == RowKind::Sound && !media.state(source).is_lost();
    sounds && media.wave(source).is_none_or(|w| w.levels.is_empty())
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
