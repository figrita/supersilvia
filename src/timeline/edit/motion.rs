// SPDX-License-Identifier: AGPL-3.0-or-later

//! A picture that moves slowly for as long as it is on, made in one go: nearer, away, or along.
//!
//! **What it makes is keys**, one on the clip's first frame and one on its last, on the numbers
//! that move and no others. Nothing else is kept, so they are changed and taken off like any keys.
//!
//! **A clip that is made longer or shorter keeps its motion over all of it** ([`keeping`]), since
//! how long it is to be is often found after how it is to move. Which keys are a motion's is asked
//! of the keys ([`motion_of`]), so once a hand has changed one they are keys like any others and
//! stay where they are, and so they do on both sides of a cut, where the movement runs on through
//! it.
//!
//! **No side of a picture that was out of the frame comes into it.** Every number goes from its
//! first key to its last in step with the others, so each side goes straight from where it is at
//! one to where it is at the other, and it is enough that both are out.

use super::{Change, setting};
use crate::graph::NodeId;
use crate::timeline::curve::{Curve, Ease, Key};
use crate::timeline::{Clip, ClipId, Frames, Knob, Picture, Timeline};
use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::TAU;

/// How a clip's picture moves while it is on. A pan is the way the view goes, so the picture
/// itself goes the other way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Still,
    ZoomIn,
    ZoomOut,
    /// Both at once, another way for each clip along a row.
    ZoomAndPan,
    PanLeft,
    PanRight,
    PanUp,
    PanDown,
}

/// How much larger the near end of a zoom is.
const NEARER: f32 = 1.2;

/// How far a pan goes either way from where the picture is, as a share of half the frame. What is
/// [`NEARER`] has a little more than this to spare on every side that was out of the frame.
const REACH: f32 = 0.18;

/// The ways of [`Motion::ZoomAndPan`] along a row: where the near end looks, and whether it is the
/// first. No two that follow each other are alike.
const WAYS: [([f32; 2], bool); 4] = [
    ([1.0, 1.0], false),
    ([-1.0, 1.0], true),
    ([-1.0, -1.0], false),
    ([1.0, -1.0], true),
];

const KNOBS: [Knob; 3] = [Knob::X, Knob::Y, Knob::Scale];

/// The three numbers, in [`KNOBS`]' order.
type Place = [f32; 3];

impl Motion {
    pub const ALL: [Self; 8] = [
        Self::Still,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::ZoomAndPan,
        Self::PanLeft,
        Self::PanRight,
        Self::PanUp,
        Self::PanDown,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Still => "None",
            Self::ZoomIn => "Zoom in",
            Self::ZoomOut => "Zoom out",
            Self::ZoomAndPan => "Zoom & pan",
            Self::PanLeft => "Pan left",
            Self::PanRight => "Pan right",
            Self::PanUp => "Pan up",
            Self::PanDown => "Pan down",
        }
    }

    /// Where the picture is on the clip's first frame and on its last. `at` is the clip's place on
    /// its row.
    fn ends(self, from: &From, at: usize) -> (Place, Place) {
        let From { base, near, .. } = *from;
        let along = |[x, y]: [f32; 2]| [x * REACH * from.aspect, y * REACH];
        // The view goes one way by moving the picture the other.
        let looking = |[x, y, scale]: Place, [dx, dy]: [f32; 2]| [x - dx, y - dy, scale];
        let pan = |x: f32, y: f32| {
            let [dx, dy] = along([x, y]);
            let whole = dx.hypot(dy);
            let room = from.room[usize::from(x == 0.0)];
            // A little less than usual, where that much is there without coming nearer.
            let (middle, far) = if room >= whole * 0.5 {
                (base, room.min(whole))
            } else {
                (near, whole)
            };
            let by = [x * far, y * far];
            (looking(middle, by.map(|v| -v)), looking(middle, by))
        };
        match self {
            Self::Still => (base, base),
            Self::ZoomIn => (base, near),
            Self::ZoomOut => (near, base),
            Self::PanLeft => pan(-1.0, 0.0),
            Self::PanRight => pan(1.0, 0.0),
            Self::PanUp => pan(0.0, 1.0),
            Self::PanDown => pan(0.0, -1.0),
            Self::ZoomAndPan => {
                let (way, first) = WAYS[at % WAYS.len()];
                let near = looking(near, along(way));
                if first { (near, base) } else { (base, near) }
            }
        }
    }
}

/// What a motion is made from.
struct From {
    /// Where the picture is when it does not move, and when it has come nearer.
    base: Place,
    near: Place,
    /// How far it can go both ways across and both ways up, with no side coming into the frame.
    room: [f32; 2],
    /// Half the frame's width, half its height being 1.
    aspect: f32,
}

fn aspect_of(frame: (u32, u32)) -> f32 {
    frame.0 as f32 / frame.1.max(1) as f32
}

/// The sides of a clip's picture as its crop leaves them, for asking whether they are out of the
/// frame.
struct Sides {
    /// The way out over each, and how far it is from the picture's middle at a scale of 1. None for
    /// words, which have no side to see.
    of: Vec<([f32; 2], f32)>,
    /// Half the frame's width, half its height being 1.
    aspect: f32,
}

impl Sides {
    /// `size` is the picture's own, or `None` for one with no sides.
    fn of(clip: &Clip, frame: (u32, u32), size: Option<(u32, u32)>) -> Self {
        let aspect = aspect_of(frame);
        let Some(size) = size else {
            let of = Vec::new();
            return Self { of, aspect };
        };
        // Which texture it is has no part in where it goes.
        let middle = clip.start + clip.length / 2;
        let mut shot = Timeline::shot(clip, middle, Picture::Output(NodeId(0)));
        shot.scale = 1.0;
        let [wide, tall] = shot.half(size, frame);
        let [mut left, mut right, top, bottom] = shot.crop.map(|cut| 1.0 - 2.0 * cut);
        if shot.mirror {
            std::mem::swap(&mut left, &mut right);
        }
        let (sin, cos) = (shot.turn * TAU).sin_cos();
        let of = vec![
            ([cos, sin], wide * right),
            ([-cos, -sin], wide * left),
            ([-sin, cos], tall * top),
            ([sin, -cos], tall * bottom),
        ];
        Self { of, aspect }
    }

    /// How far past the frame each side is that is out of it, and the way out over it. To within a
    /// twentieth of a pixel of a tall frame, so one that is exactly at its edge is out.
    fn out(&self, [x, y, scale]: Place) -> impl Iterator<Item = ([f32; 2], f32)> {
        self.of.iter().filter_map(move |(way, side)| {
            let at = way[0] * x + way[1] * y + side * scale;
            let corner = way[0].abs() * self.aspect + way[1].abs();
            (at - corner > -1e-4).then_some((*way, (at - corner).max(0.0)))
        })
    }

    /// How far the picture can go both ways along `to` with none of those coming in.
    fn room(&self, base: Place, to: [f32; 2]) -> f32 {
        let room = self.out(base).filter_map(|(way, spare)| {
            let share = (way[0] * to[0] + way[1] * to[1]).abs();
            (share > 1e-6).then(|| spare / share)
        });
        room.fold(f32::INFINITY, f32::min)
    }

    /// `base` nearer: about the frame's middle where the picture fills any of it, which leaves
    /// every side that was out further out, and about the picture's own where it is all inside.
    fn nearer(&self, base: Place) -> Place {
        let [x, y, scale] = base;
        if self.out(base).next().is_some() {
            base.map(|v| v * NEARER)
        } else {
            [x, y, scale * NEARER]
        }
    }

    fn from(&self, base: Place) -> From {
        From {
            base,
            near: self.nearer(base),
            room: [[1.0, 0.0], [0.0, 1.0]].map(|to| self.room(base, to)),
            aspect: self.aspect,
        }
    }
}

/// Where a clip's picture is when it does not move: what a motion was made from, as its own keys
/// say it, or where other keys have it at the clip's middle.
///
/// A zoom was made from its far end and a pan from its middle. A pan that had to come nearer has
/// keys on its Scale too, though that stands still.
fn base(clip: &Clip, aspect: f32) -> Place {
    let numbers = |into: Frames| KNOBS.map(|knob| clip.knob_at(knob, into as f64));
    let curves = KNOBS.map(|knob| clip.curves.get(&knob).map(Curve::keys));
    let spans = curves.iter().flatten().map(|keys| match keys {
        [from, to] => Some((from.at, to.at)),
        _ => None,
    });
    let spans: Vec<_> = spans.collect();
    let one = spans.first().copied().flatten();
    let Some((from, to)) = one.filter(|_| spans.iter().all(|span| *span == one)) else {
        return tidy(numbers(clip.length / 2));
    };
    let (from, to) = (numbers(from), numbers(to));
    let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
    if !near(from[2], to[2]) {
        return tidy(if from[2] < to[2] { from } else { to });
    }
    let middle = [0, 1, 2].map(|i| f32::midpoint(from[i], to[i]));
    let went = [to[0] - from[0], to[1] - from[1]].map(f32::abs);
    let whole = near(went[0], 2.0 * REACH * aspect) || near(went[1], 2.0 * REACH);
    if whole && curves[2].is_some() {
        return tidy(middle.map(|v| v / NEARER));
    }
    tidy(middle)
}

/// Without what the arithmetic there and back has left on the end of each.
fn tidy(place: Place) -> Place {
    place.map(|v| ((f64::from(v) * 1e5).round() / 1e5) as f32)
}

/// What a motion makes of one number.
#[derive(Clone, Copy)]
enum Made {
    /// What it is all through the clip.
    Still(f32),
    Keys([Key; 2]),
}

/// The frame of a clip a motion ends on. A clip of one frame has it after that, for when it is
/// longer.
fn last(clip: &Clip) -> Frames {
    (clip.length - 1).max(1)
}

/// What `motion` makes of each of a clip's [`KNOBS`].
fn made(clip: &Clip, motion: Motion, from: &From, at: usize) -> [Made; 3] {
    let (base, last) = (from.base, last(clip));
    let (from, to) = motion.ends(from, at);
    [0, 1, 2].map(|i| {
        if [from[i], to[i]].iter().all(|v| (v - base[i]).abs() < 1e-5) {
            return Made::Still(base[i]);
        }
        let key = |at, value| Key {
            at,
            value: KNOBS[i].fitted(value),
            ease: Ease::Smooth,
        };
        Made::Keys([key(0, from[i]), key(last, to[i])])
    })
}

/// Give the pictures of `ids` this motion, each over its own length, in place of any keys they have
/// on X, Y and Scale. `size` is a clip's picture's own, or `None` where it has no sides to see.
pub fn animating(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    motion: Motion,
    size: impl Fn(&Clip) -> Option<(u32, u32)>,
) -> Vec<Change> {
    let rows = timeline.rows.iter();
    let places = rows.flat_map(|row| row.clips.iter().enumerate().map(|(at, c)| (c.id, at)));
    let places: BTreeMap<ClipId, usize> = places.collect();
    setting(timeline, ids, |clip| {
        let sides = Sides::of(clip, timeline.frame, size(clip));
        let from = sides.from(base(clip, sides.aspect));
        let at = places.get(&clip.id).copied().unwrap_or(0);
        for (knob, made) in KNOBS.into_iter().zip(made(clip, motion, &from, at)) {
            match made {
                Made::Still(at) => clip.set(knob, at),
                Made::Keys(keys) => {
                    clip.knobs.remove(&knob);
                    let curve = Curve::try_from(keys.to_vec());
                    clip.curves.extend(curve.map(|curve| (knob, curve)));
                }
            }
        }
    })
}

/// The motion a clip has, which is one that would have made the keys it has, of a picture of some
/// size. `None` where they are of a hand's making, or not over all of it.
pub fn motion_of(clip: &Clip, frame: (u32, u32)) -> Option<Motion> {
    if !KNOBS.iter().any(|knob| clip.curves.contains_key(knob)) {
        return Some(Motion::Still);
    }
    let aspect = aspect_of(frame);
    let base = base(clip, aspect);
    // How it comes nearer, and how far a pan can go, are the picture's: here it is each way there
    // is, and as far as this one went or nowhere at all.
    let [x, y, scale] = base;
    let nearer = [base.map(|v| v * NEARER), [x, y, scale * NEARER]];
    let went = [Knob::X, Knob::Y].map(|knob| match clip.curves.get(&knob).map(Curve::keys) {
        Some([from, to]) => (to.value - from.value).abs() * 0.5 + 1e-5,
        _ => 0.0,
    });
    let from = nearer.map(|near| {
        [went, [0.0; 2]].map(|room| From {
            base,
            near,
            room,
            aspect,
        })
    });
    let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
    let alike = |is: &Key, made: &Key| is.at == made.at && near(is.value, made.value);
    let has = |all: [Made; 3]| {
        KNOBS.into_iter().zip(all).all(|(knob, made)| {
            let keys = clip.curves.get(&knob).map(Curve::keys);
            match (keys, made) {
                (None, Made::Still(at)) => near(clip.knob_at(knob, 0.0), at),
                (Some([a, b]), Made::Keys([from, to])) => {
                    a.ease == from.ease && alike(a, &from) && alike(b, &to)
                }
                _ => false,
            }
        })
    };
    let mut all = Motion::ALL.into_iter();
    all.find(|motion| {
        let ways = if *motion == Motion::ZoomAndPan {
            WAYS.len()
        } else {
            1
        };
        let mut from = from.iter().flatten();
        from.any(|from| (0..ways).any(|at| has(made(clip, *motion, from, at))))
    })
}

/// Have a clip begin or end elsewhere, its motion where it has one being over all of it after.
pub(super) fn keeping(clip: &mut Clip, frame: (u32, u32), change: impl FnOnce(&mut Clip)) {
    let moves = moves(clip, frame);
    change(clip);
    if moves {
        spread(clip);
    }
}

/// Whether a clip has a motion.
pub(super) fn moves(clip: &Clip, frame: (u32, u32)) -> bool {
    motion_of(clip, frame).is_some_and(|motion| motion != Motion::Still)
}

/// Put the keys of a clip's motion on its first and its last frame.
pub(super) fn spread(clip: &mut Clip) {
    let last = last(clip);
    for knob in KNOBS {
        if let Some(curve) = clip.curves.get_mut(&knob) {
            let first = curve.keys()[0].at;
            curve.retime(|at| if at == first { 0 } else { last });
        }
    }
}

#[cfg(test)]
mod tests;
