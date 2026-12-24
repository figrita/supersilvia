// SPDX-License-Identifier: AGPL-3.0-or-later

//! How fast clips go through what they play, as the rows' menus and the panel both change it.

use super::View;
use crate::timeline::automation::Automations;
use crate::timeline::edit::{Edit, Paces, pacing_all, restating, ripple};
use crate::timeline::{Clip, Frames, Timeline};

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

/// Whether a clip is at this speed all the way through, whichever way it goes.
pub(super) fn is_at(clip: &Clip, speed: f64) -> bool {
    clip.ramp().is_none() && (clip.speed.abs() - speed).abs() < 0.005
}

/// `of` with their speed as `set` leaves it, worked out from the timeline as it was in `from`: a
/// length that was rounded once is not rounded again. `set` is told how far into the clip the
/// playhead is. `rippling` is the automation rows' keys as they were then.
pub(super) fn pacing(
    view: &View<'_>,
    name: &'static str,
    from: &Timeline,
    of: Paces<'_>,
    mut rippling: Option<Automations>,
    set: impl Fn(&mut Clip, Frames),
) -> Edit {
    let shape = |source: &_| view.media.shape(source).unwrap_or_default();
    let then = pacing_all(from, of, rippling.as_mut(), shape, set);
    let ids = then.with_links(of.ids);
    let changes = if rippling.is_some() {
        ripple::between(view.timeline, &then)
    } else {
        restating(view.timeline, &then, &ids)
    };
    Edit::new(name, changes).by(&ids).along(rippling)
}
