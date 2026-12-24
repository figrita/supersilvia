// SPDX-License-Identifier: AGPL-3.0-or-later

//! How fast clips go through what they play, as the rows' menus and the panel both change it.

use super::View;
use crate::timeline::edit::{self, Edit, Paces, Ramp, pacing_all, restating, ripple};
use crate::timeline::{Clip, Frames, Shape, Source, Timeline};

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
/// playhead is.
pub(super) fn pacing(
    view: &View<'_>,
    name: &'static str,
    from: &Timeline,
    of: Paces<'_>,
    set: impl Fn(&mut Clip, Frames),
) -> Edit {
    let then = pacing_all(from, of, |s| shape(view, s), set);
    changed(view, name, of, &then)
}

/// `of` at this ramp.
pub(super) fn ramping(view: &View<'_>, of: Paces<'_>, ramp: Ramp) -> Edit {
    let then = edit::ramping(view.timeline, of, ramp, |s| shape(view, s));
    changed(view, "Change ramp", of, &then)
}

fn shape(view: &View<'_>, source: &Source) -> Shape {
    view.media.shape(source).unwrap_or_default()
}

/// The edit that leaves the timeline as `then`, where only the speed of `of` was changed.
fn changed(view: &View<'_>, name: &'static str, of: Paces<'_>, then: &Timeline) -> Edit {
    let ids = then.with_links(of.ids);
    let changes = if of.rippling {
        ripple::between(view.timeline, then)
    } else {
        restating(view.timeline, then, &ids)
    };
    Edit::new(name, changes).by(&ids)
}
