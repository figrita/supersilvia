// SPDX-License-Identifier: AGPL-3.0-or-later

//! How fast the clips selected go through what they play: a number that can have keys, the speeds
//! most asked for, and which way it goes.

use super::super::{Desk, Drawn, View, speeds};
use super::clip::{Reading, Set, beside, default_menu, keys, plain, set};
use super::{Rows, ZOOM};
use crate::graph::ControlRange;
use crate::timeline::edit::{Change, Edit, Keys, Paces};
use crate::timeline::{Clip, Frames, Knob, RowKind, SPEEDS};
use crate::ui::check;
use crate::ui::number::{NumberAction, NumberSpec};
use eframe::egui::{Rect, Ui};
use std::sync::Arc;

/// What a change of it is called in the Edit menu.
const NAME: &str = "Change speed";

pub(super) fn show(
    ui: &mut Ui,
    rows: Rows<'_>,
    desk: &mut Desk,
    view: &View<'_>,
    timed: &Set<'_>,
    out: &mut Drawn,
) {
    const LABEL: &str = "Speed";
    let along = desk.along(view.graph, view.node);
    let side = &mut desk.side;
    let range = ControlRange {
        min: SPEEDS.0 as f32,
        max: SPEEDS.1 as f32,
        step: 0.01,
    };
    let head = side.head(view);
    let read = Reading::of(&timed.clips, Knob::Speed, head);
    // All of them changed together, with the playhead on a frame.
    let of = |head: Frames| Paces {
        ids: &timed.ids,
        head,
        keys: Keys::Follow,
    };
    let now = |name: &'static str, to: &dyn Fn(&mut Clip)| -> Edit {
        let keys = along.clone();
        speeds::pacing(view, name, view.timeline, of(head), keys, |clip, _| {
            to(clip);
        })
    };
    let spec = NumberSpec {
        unit: "x",
        log: true,
        ..plain(LABEL, (read.value, read.mixed), 1.0, range)
    };
    let (action, band, slot) = rows.number(ui, "clip speed", &spec);
    pitch(ui, view, timed, beside(band, slot), out);
    let action = action.or_else(|| default_menu(ui, side, LABEL, slot, view.theme));
    match action {
        Some(NumberAction::Set(to)) => {
            let turning = side.turning(view);
            let ((from, keys), head) = (turning.from.clone(), turning.head);
            let along = along.is_some().then_some(keys);
            let turn = |c: &mut Clip, into| c.turn(Knob::Speed, c.start + into, to);
            let mut edit = speeds::pacing(view, NAME, &from, of(head), along, turn);
            edit.live = true;
            // The key in hand stays on its picture and the playhead on the key, so what is seen
            // is the moment that is being made faster or slower.
            let on = |c: &&Clip| timed.ids.contains(&c.id) && c.holds(head) && c.ramp().is_some();
            let key = (from.clips()).find(|c| !view.head.playing && on(c));
            if let Some(key) = key.and_then(|was| turned_to(was, head, &edit.changes)) {
                side.send(view, key, out);
            }
            let (left, at) = (view.timeline.apply(&edit.changes).ok(), side.head(view));
            let keys = if edit.keys.is_empty() {
                view.graph.automation_keys(view.node)
            } else {
                edit.keys.clone()
            };
            side.turning(view).left = left.map(|left| ((Arc::new(left), keys), at));
            out.edit(view.node, edit);
        }
        Some(NumberAction::ResetAll) => {
            let edit = now(NAME, &|c| {
                c.set(Knob::Speed, 1.0);
                c.speed = 1.0;
            });
            out.edit(view.node, edit);
        }
        Some(NumberAction::Cancel(_)) => {
            let head = side.turning(view).head;
            if read.moves && !view.head.playing {
                side.send(view, head, out);
            }
            out.effects.cancel_timeline = Some(view.node);
        }
        Some(NumberAction::OpenRange) => side.menu = Some(LABEL),
        Some(NumberAction::SetStep(_) | NumberAction::Learn) | None => {}
    }
    // A clip that is held has no speed to put a key on.
    if timed.clips.iter().any(|c| c.speed != 0.0)
        && let Some(rekey) = keys(ui, view, timed, (Knob::Speed, &read), band, out)
    {
        let of = Paces {
            keys: Keys::Held,
            ..of(head)
        };
        let put = |clip: &mut Clip, into| rekey.put(clip, Knob::Speed, into);
        let edit = speeds::pacing(view, rekey.name(), view.timeline, of, along.clone(), put);
        out.edit(view.node, edit);
    }

    let common: Vec<f64> = (speeds::OFFERED.into_iter())
        .filter_map(|(speed, common)| common.then_some(speed))
        .collect();
    let chosen = (common.iter()).position(|to| timed.clips.iter().all(|c| speeds::is_at(c, *to)));
    let captions: Vec<String> = common.iter().map(|to| speeds::times(*to)).collect();
    let captions: Vec<&str> = captions.iter().map(String::as_str).collect();
    if let Some(i) = rows.segments(ui, "", "speed", &captions, chosen) {
        let to = common[i] as f32;
        out.edit(view.node, now(NAME, &|c| c.set(Knob::Speed, to)));
    }

    // Held is neither way, and is not a speed a hand scrubs to.
    let going = timed.same(|c| {
        if c.speed == 0.0 {
            2
        } else {
            usize::from(c.speed < 0.0)
        }
    });
    let ways = ["Forward", "Reverse", "Hold"];
    if let Some(i) = rows.segments(ui, "Plays", "plays", &ways, going) {
        let edit = now(ways[i], &|c| {
            let fast = if c.speed == 0.0 { 1.0 } else { c.speed.abs() };
            c.speed = [fast, -fast, 0.0][i];
        });
        out.edit(view.node, edit);
    }
}

/// The frame of the timeline that the key `was` has on `head`, or was given there, is on after
/// these changes. No key goes past another, so it is the one with as many before it.
fn turned_to(was: &Clip, head: Frames, changes: &[Change]) -> Option<Frames> {
    let before = was.ramp()?.keys().iter();
    let before = before.filter(|key| key.at < head - was.start).count();
    let now = changes.iter().find_map(|change| match change {
        Change::Put { clip, .. } if clip.id == was.id => Some(clip),
        _ => None,
    })?;
    Some(now.start + now.ramp()?.keys().get(before)?.at)
}

/// Beside the speed, whether the sound keeps its pitch at it: the clips' own, and what is linked
/// to a video's.
fn pitch(ui: &mut Ui, view: &View<'_>, timed: &Set<'_>, slot: Rect, out: &mut Drawn) {
    let ids = view.timeline.with_links(&timed.ids);
    let rows = view.timeline.rows.iter();
    let sounds = rows.filter(|row| row.kind == RowKind::Sound);
    let sounds: Vec<&Clip> = (sounds.flat_map(|row| &row.clips))
        .filter(|c| ids.contains(&c.id))
        .collect();
    if sounds.is_empty() {
        return;
    }
    let keeps = !sounds[0].tape;
    let keeps = sounds.iter().all(|c| c.tape != keeps).then_some(keeps);
    let name = "keep pitch";
    let tick = check::tick(ui, slot, "Keep pitch", keeps, name, view.theme, ZOOM);
    if tick.clicked() {
        let ids = sounds.iter().map(|c| c.id).collect();
        set(view, out, "Keep pitch", &ids, |c| {
            c.tape = keeps == Some(true);
        });
    }
}
