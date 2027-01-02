// SPDX-License-Identifier: AGPL-3.0-or-later

//! A row of faders under a hand: a Graphic EQ's bands and an organ's drawbars.
//!
//! **A stroke draws.** A press takes the fader under it, by its cap as it is or anywhere else to the pointer, and
//! a pull across sets every one it crosses. One press is one step of undo. A fader with a cable in it is the cable's,
//! and a stroke goes past it. How they look is each face's own.

use super::{RegionEvent, RegionUi};
use crate::ui::number::NumberAction;
use eframe::egui::{CursorIcon, Id, Modifiers, Pos2, Rect, Sense, WidgetType};
use std::ops::RangeInclusive;

pub struct Faders<'a> {
    /// Which row it is, on a face that has several.
    pub row: &'static str,
    pub keys: &'a [&'static str],
    /// Where each may be pressed, and where its cap is, on screen.
    pub lanes: &'a [Rect],
    pub caps: &'a [Rect],
    /// How many of them one stroke goes across. Each after those is by itself.
    pub drawn: usize,
    pub now: &'a [f32],
    /// What a fader is at where its cap is at this height.
    pub at: &'a dyn Fn(f32) -> f32,
    pub range: RangeInclusive<f32>,
    /// What a value under the pointer is rounded to.
    pub settles: fn(f32) -> f32,
}

/// The stroke a hand is in: where it was, and how far from the pointer the fader it began on is.
#[derive(Clone, Copy)]
struct Drag {
    began: usize,
    held: f32,
    at: (usize, f32),
}

impl Faders<'_> {
    /// Which of those a stroke goes across is at `x`, the nearest where none is.
    fn drawn_at(&self, x: f32) -> usize {
        let lanes = self.lanes[..self.drawn].iter();
        let past = lanes.filter(|lane| lane.max.x <= x).count();
        past.min(self.drawn - 1)
    }

    fn fader_at(&self, at: Pos2) -> Option<usize> {
        self.lanes.iter().position(|lane| lane.contains(at))
    }

    /// What a hand does to the faders, and the one it is on.
    pub fn hand(&self, r: &mut RegionUi<'_>) -> (Vec<RegionEvent>, Option<usize>) {
        for (place, key) in self.keys.iter().enumerate() {
            let name = r.name(&format!("fader.{key}"));
            let id = r.ui.id().with(("fader", &name));
            let lane = r.ui.interact(self.lanes[place], id, Sense::hover());
            crate::ui::accessible(&lane, WidgetType::Slider, &name);
        }
        let Some(grab) = r.grab.clone() else {
            return (Vec::new(), None);
        };
        let memory: Id = grab.id.with(("faders", self.row));
        if r.puts_back::<Drag>(memory) {
            return (vec![RegionEvent::PutBack], None);
        }
        let pointer = grab
            .interact_pointer_pos()
            .or_else(|| r.ui.input(|i| i.pointer.latest_pos()));
        let Some(pointer) = pointer else {
            return (Vec::new(), None);
        };
        let over = self.fader_at(pointer).filter(|_| grab.hovered());
        let is_cabled = |r: &RegionUi<'_>, place: usize| r.source(self.keys[place]).is_some();
        let asks = |action: NumberAction, place: usize| RegionEvent::Number {
            key: self.keys[place],
            action,
            at: self.lanes[place].left_bottom(),
        };

        let was: Option<Drag> = r.ui.data(|d| d.get_temp(memory));
        let (is_down, began, held) = r.ui.input(|i| {
            let origin = i.pointer.press_origin();
            (i.pointer.primary_down(), origin, i.modifiers)
        });
        if let Some(place) = over {
            if grab.secondary_clicked() {
                return (vec![asks(NumberAction::OpenRange, place)], over);
            }
            if held.matches_exact(Modifiers::ALT) && was.is_none() {
                let learns = grab.clicked().then(|| asks(NumberAction::Learn, place));
                return (learns.into_iter().collect(), over);
            }
            if was.is_none() && is_cabled(r, place) {
                crate::ui::refused(&grab);
            } else {
                crate::ui::cursor(&grab, CursorIcon::ResizeVertical);
            }
        }
        if crate::ui::clicked_twice(&grab) {
            r.ui.data_mut(|d| d.remove::<Drag>(memory));
            let back = over.filter(|place| !is_cabled(r, *place));
            let back =
                back.map(|place| RegionEvent::Controls(vec![r.node.fitted(self.keys[place], 0.0)]));
            return (back.into_iter().collect(), over);
        }

        let zoom = r.zoom;
        let starts = || {
            let origin = began?;
            let began = self.fader_at(origin)?;
            // By its cap it is taken as it is, and anywhere else it comes to the pointer.
            let cap = self.caps[began].expand(2.0 * zoom);
            let held = if cap.contains(origin) {
                self.now[began] - (self.at)(origin.y)
            } else {
                0.0
            };
            Some(Drag {
                began,
                held,
                at: (began, (self.at)(origin.y) + held),
            })
        };
        let is_held = is_down && grab.is_pointer_button_down_on();
        // A press and its release inside one frame, which a quick click can be, is a stroke too.
        let drag = if is_held || (grab.clicked() && was.is_none()) {
            was.or_else(starts)
        } else {
            None
        };
        let Some(drag) = drag else {
            r.ui.data_mut(|d| d.remove::<Drag>(memory));
            return (Vec::new(), over);
        };
        // A stroke stays on those it goes across, and one on any other stays there.
        let place = if drag.began >= self.drawn {
            drag.began
        } else {
            self.drawn_at(pointer.x)
        };
        let lift = if place == drag.began { drag.held } else { 0.0 };
        let to = ((self.at)(pointer.y) + lift).clamp(*self.range.start(), *self.range.end());
        let mut now = self.now.to_vec();
        for (place, db) in run(drag.at, (place, to)).filter(|(place, _)| !is_cabled(r, *place)) {
            now[place] = (self.settles)(db);
        }
        let is_moved = now.iter().zip(self.now).any(|(a, b)| (a - b).abs() > 0.01);
        // Every one each time, moved or not: only writes of the same rows are one step of undo.
        let rows = if drag.began >= self.drawn {
            drag.began..drag.began + 1
        } else {
            0..self.drawn
        };
        let set = rows.filter(|place| !is_cabled(r, *place));
        let set: Vec<_> = set
            .map(|place| r.node.fitted(self.keys[place], now[place]))
            .collect();
        let next = Drag {
            at: (place, to),
            ..drag
        };
        if is_held {
            r.ui.data_mut(|d| d.insert_temp(memory, next));
        }
        let events = is_moved.then_some(RegionEvent::Controls(set));
        (events.into_iter().collect(), Some(place))
    }
}

/// Every fader from one place of a stroke to the next, each where the straight line between them crosses it.
fn run(from: (usize, f32), to: (usize, f32)) -> impl Iterator<Item = (usize, f32)> {
    let many = from.0.abs_diff(to.0);
    (from.0.min(to.0)..=from.0.max(to.0)).map(move |place| {
        let t = if many == 0 {
            1.0
        } else {
            place.abs_diff(from.0) as f32 / many as f32
        };
        (place, from.1 + (to.1 - from.1) * t)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stroke_sets_every_fader_it_crosses() {
        let set: Vec<_> = run((2, 0.0), (5, 6.0)).collect();
        assert_eq!(set, [(2, 0.0), (3, 2.0), (4, 4.0), (5, 6.0)]);
        let back: Vec<_> = run((5, 6.0), (2, 0.0)).collect();
        assert_eq!(back, set);
        assert_eq!(run((4, 1.0), (4, 3.0)).collect::<Vec<_>>(), [(4, 3.0)]);
    }
}
