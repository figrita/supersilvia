// SPDX-License-Identifier: AGPL-3.0-or-later

//! How fast clips go through what they play, as the rows' menus and the panel both change it.

use super::View;
use crate::timeline::automation::Automations;
use crate::timeline::edit::{Edit, pacing_all, restating, ripple};
use crate::timeline::{Clip, ClipId, Timeline};
use std::collections::BTreeSet;

/// The speeds there are to choose, and whether the panel has a button for one as well.
pub(super) const OFFERED: [(f64, bool); 10] = [
    (0.25, true),
    (0.5, true),
    (0.75, false),
    (1.0, true),
    (1.25, false),
    (1.5, false),
    (2.0, true),
    (4.0, true),
    (8.0, false),
    (16.0, false),
];

/// A speed as it is said: `2x`, `0.25x`, `-1x` for backwards.
pub(super) fn times(speed: f64) -> String {
    let text = format!("{speed:.2}");
    format!("{}x", text.trim_end_matches('0').trim_end_matches('.'))
}

/// Whether a clip is at this speed, whichever way it goes.
pub(super) fn is_at(clip: &Clip, speed: f64) -> bool {
    (clip.speed.abs() - speed).abs() < 0.005
}

/// `ids`, and what is linked to them, at the speed that `to` makes of their own, worked out from the
/// timeline as it was in `from`: a length that was rounded once is not rounded again. `rippling` is
/// the automation rows' keys as they were then.
pub(super) fn pacing(
    view: &View<'_>,
    name: &'static str,
    from: &Timeline,
    ids: &BTreeSet<ClipId>,
    mut rippling: Option<Automations>,
    to: impl Fn(f64) -> f64,
) -> Edit {
    let then = pacing_all(from, ids, rippling.as_mut(), |s| view.shape(s), to);
    let ids = then.with_links(ids);
    let changes = if rippling.is_some() {
        ripple::between(view.timeline, &then)
    } else {
        restating(view.timeline, &then, &ids)
    };
    Edit::new(name, changes).by(&ids).along(rippling)
}
