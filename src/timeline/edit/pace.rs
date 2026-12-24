// SPDX-License-Identifier: AGPL-3.0-or-later

//! How fast a clip goes through its source.

use super::{Change, Seated, lifted, longest, ripple, seat, whole};
use crate::timeline::automation::Automations;
use crate::timeline::{Clip, ClipId, End, Frames, Shape, Source, Timeline, fitted_speed};
use std::collections::BTreeSet;

/// The fewest and the most frames a clip can be on from where it begins and stay in its place: to
/// a frame past the end of the one before it, and up to the start of the next, or as far over
/// that as it is already.
pub(super) fn berth(timeline: &Timeline, id: ClipId) -> (Frames, Frames) {
    let Some((row, clip)) = timeline.find(id) else {
        return (1, Frames::MAX);
    };
    let at = row.clips.partition_point(|c| c.start < clip.start);
    let before = at.checked_sub(1).map_or(0, |i| row.clips[i].end());
    let after = row.clips.get(at + 1);
    let after = after.map_or(Frames::MAX, |next| next.start.max(clip.end()));
    ((before + 1 - clip.start).max(1), after - clip.start)
}

/// The timeline with each of these clips, and what is linked to it, at the speed that `to` makes of
/// its own ([`pacing`]). `rippling`, what is after them goes along ([`ripple`]), and these keys of
/// the automation rows with it.
pub fn pacing_all(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    mut rippling: Option<&mut Automations>,
    shape: impl Fn(&Source) -> Shape,
    to: impl Fn(f64) -> f64,
) -> Timeline {
    let mut then = timeline.clone();
    let timeline = &*timeline.unlocked();
    let clips = timeline.clips().filter(|c| ids.contains(&c.id));
    let mut clips: Vec<&Clip> = clips.filter(|c| c.source.is_timed()).collect();
    // Those that are linked go by the first of them that plays, a picture before its sound.
    clips.sort_by_key(|clip| clip.speed == 0.0);
    let mut done = BTreeSet::new();
    for clip in clips {
        if done.contains(&clip.id) {
            continue;
        }
        done.extend(timeline.linked(clip.id));
        let speed = to(clip.speed);
        let paced = |timeline: &Timeline| pacing(timeline, clip.id, speed, &shape);
        let changes = ripple::resizing(&then, clip.id, rippling.as_deref_mut(), paced);
        if let Ok(next) = then.apply(&changes) {
            then = next;
        }
    }
    then
}

/// A clip and what is linked to it at another speed, each playing the part of its source that it
/// played, its keys on the pictures they were on.
///
/// It is as long as that takes, in its place: a slower one ends where the next begins, and a faster
/// one is no faster than has the part last through the transition it comes in by. The other way
/// round, it plays the same part from its end.
///
/// Its length is whole frames, so a part of one is lost each time: a drag through many speeds
/// asks it of the timeline the drag began on.
pub fn pacing(
    timeline: &Timeline,
    id: ClipId,
    speed: f64,
    shape: impl Fn(&Source) -> Shape,
) -> Vec<Change> {
    let timeline = &*timeline.unlocked();
    let clips = lifted(timeline, &timeline.linked(id));
    let mut speed = fitted_speed(speed);
    // Backwards, the last frame is the part's first and takes none of it.
    let ends = Frames::from(speed < 0.0);
    let mut room = Frames::MAX;
    for (_, _, clip) in &clips {
        let (least, most) = berth(timeline, clip.id);
        room = room.min(most - clip.length);
        if least > 1 && clip.source.is_timed() && clip.speed != 0.0 {
            let part = clip.speed.abs() * (clip.length - ends) as f64;
            speed = speed.signum() * speed.abs().min(part / (least - ends) as f64);
        }
    }
    let sped = clips.into_iter().map(|(kind, level, was)| {
        if !was.source.is_timed() || was.speed == speed {
            return (kind, level, was);
        }
        let mut clip = was.clone();
        clip.speed = speed;
        if speed * was.speed < 0.0 {
            clip.from = was.second_at(was.end() - 1, timeline.fps).max(0.0);
        }
        if speed != 0.0 && was.speed != 0.0 {
            let slower = (was.speed / speed).abs();
            // Never a frame more than the part has.
            let length = whole((was.length - ends) as f64 * slower) + ends;
            clip.length = length.clamp(1, was.length + room);
            clip.retime_keys(|at| (at as f64 * slower).round() as Frames);
        }
        let (least, _) = berth(timeline, clip.id);
        let seconds = shape(&clip.source).seconds;
        if let Some(longest) = longest(&clip, timeline.fps, seconds) {
            // One that was held near where its source ends begins as much before that as it has
            // to be long.
            let short = (least - longest).max(0);
            clip.from = clip.second_at(clip.start - short, timeline.fps).max(0.0);
            clip.length = clip.length.min(longest);
        }
        clip.length = clip.length.max(least);
        clip.fit_fades(End::Start);
        (kind, level, clip)
    });
    let sped: Vec<Seated> = sped.collect();
    if sped.iter().all(|(_, _, c)| timeline.clip(c.id) == Some(c)) {
        return Vec::new();
    }
    seat(timeline, sped)
}
