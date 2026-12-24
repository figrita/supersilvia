// SPDX-License-Identifier: AGPL-3.0-or-later

//! Pictures side by side in one frame: each in a cell of it, a half, a third, a quarter or a small
//! one in a corner.
//!
//! **What puts a picture in its cell is its own numbers** ([`KNOBS`]): it is as large as covers the
//! cell and cut to the cell's sides. Nothing else is kept, so its handles and its keys do what they
//! do on any picture, and which cell it is in is read back from where its sides are ([`layout_of`]).
//!
//! **The sides of a cell are on whole pixels**, so two that meet share one and nothing behind them
//! shows between them, in a frame that does not divide by three as well.

use super::{Change, setting};
use crate::graph::NodeId;
use crate::timeline::{Clip, ClipId, Fit, Frames, Knob, Picture, RowKind, Timeline};
use std::collections::BTreeSet;
use std::f64::consts::TAU;

/// What a cell is said in. The Turn is made upright beside them.
pub const KNOBS: [Knob; 7] = [
    Knob::X,
    Knob::Y,
    Knob::Scale,
    Knob::Left,
    Knob::Right,
    Knob::Top,
    Knob::Bottom,
];

/// A part of the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cell {
    /// Which it is of how many across, and which of how many down.
    Part {
        across: (u32, u32),
        down: (u32, u32),
    },
    /// A small one of the frame's own shape, in from two of its sides.
    Corner { right: bool, low: bool },
}

/// A way to share the frame out, a cell to each picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub name: &'static str,
    pub cells: Vec<Cell>,
}

/// How many times a small one goes into the frame each way, and how far in it is, as a share of
/// the frame's shorter side.
const SMALL: f64 = 3.0;
const INSET: f64 = 0.04;

const fn part(across: (u32, u32), down: (u32, u32)) -> Cell {
    Cell::Part { across, down }
}

const HALVES: [(&str, Cell); 4] = [
    ("Left half", part((0, 2), (0, 1))),
    ("Right half", part((1, 2), (0, 1))),
    ("Top half", part((0, 1), (0, 2))),
    ("Bottom half", part((0, 1), (1, 2))),
];
const QUARTERS: [(&str, Cell); 4] = [
    ("Top left", part((0, 2), (0, 2))),
    ("Top right", part((1, 2), (0, 2))),
    ("Bottom left", part((0, 2), (1, 2))),
    ("Bottom right", part((1, 2), (1, 2))),
];

const fn corner(right: bool, low: bool) -> Cell {
    Cell::Corner { right, low }
}

const CORNERS: [(&str, Cell); 4] = [
    ("Small top left", corner(false, false)),
    ("Small top right", corner(true, false)),
    ("Small bottom left", corner(false, true)),
    ("Small bottom right", corner(true, true)),
];

/// The most pictures there is a layout for.
const MOST: usize = 4;

/// The ways to share a frame of this shape out between `count` pictures, all of it to each first.
pub fn layouts(count: usize, frame: (u32, u32)) -> Vec<Layout> {
    let tall = frame.1 > frame.0;
    let one = |(name, cell)| Layout {
        name,
        cells: vec![cell],
    };
    let of = |name, cells: &[Cell]| Layout {
        name,
        cells: cells.to_vec(),
    };
    // Along the frame's longer side.
    let third = |i| {
        let (whole, own) = ((0, 1), (i, 3));
        if tall {
            part(whole, own)
        } else {
            part(own, whole)
        }
    };
    let thirds = [0, 1, 2].map(third);
    let [left, right, top, bottom] = HALVES.map(|(_, cell)| cell);
    let quarters = QUARTERS.map(|(_, cell)| cell);
    let mut all = vec![of("Full", &[Cell::FULL])];
    match count {
        2 => {
            let mut two = [
                of("Side by side", &[left, right]),
                of("Top and bottom", &[top, bottom]),
            ];
            if tall {
                two.reverse();
            }
            all.extend(two);
        }
        3 if tall => all.extend([
            of("Three down", &thirds),
            of("One large", &[top, quarters[2], quarters[3]]),
        ]),
        3 => all.extend([
            of("Three across", &thirds),
            of("One large", &[left, quarters[1], quarters[3]]),
        ]),
        4 => all.push(of("Grid", &quarters)),
        _ => {
            let names = if tall {
                ["Top third", "Middle third", "Bottom third"]
            } else {
                ["Left third", "Middle third", "Right third"]
            };
            let thirds = names.into_iter().zip(thirds);
            let rest = HALVES.into_iter().chain(QUARTERS).chain(CORNERS);
            all.extend(thirds.chain(rest).map(one));
        }
    }
    all
}

impl Cell {
    /// All of the frame. A clip in it is as a new one is put there, whether that covers it or not.
    pub const FULL: Self = part((0, 1), (0, 1));

    /// Whether a gap goes on any side of it.
    pub fn parts(self) -> bool {
        matches!(self, Self::Part { .. }) && self != Self::FULL
    }

    /// Its left, right, top and bottom sides, in pixels of the frame from its top left, with
    /// `gap` pixels, an even number, between it and the next.
    pub fn sides(self, frame: (u32, u32), gap: u32) -> [f64; 4] {
        let (w, h) = (f64::from(frame.0), f64::from(frame.1));
        let half = f64::from(gap / 2);
        let along = |(i, of): (u32, u32), whole: f64| {
            let line = |i: u32| (whole * f64::from(i) / f64::from(of)).round();
            let from = line(i) + if i == 0 { 0.0 } else { half };
            let to = line(i + 1) - if i + 1 == of { 0.0 } else { half };
            [from, to]
        };
        let small = |far: bool, whole: f64| {
            let (inset, long) = ((w.min(h) * INSET).round(), (whole / SMALL).round());
            let from = if far { whole - inset - long } else { inset };
            [from, from + long]
        };
        let ([left, right], [top, bottom]) = match self {
            Self::Part { across, down } => (along(across, w), along(down, h)),
            Self::Corner { right, low } => (small(right, w), small(low, h)),
        };
        [left, right, top, bottom]
    }

    /// The gap that would have one of its sides where `sides` has it, if any goes on one.
    fn gap(self, frame: (u32, u32), sides: [f64; 4]) -> u32 {
        let whole = self.sides(frame, 0);
        let ends = [0.0, f64::from(frame.0), 0.0, f64::from(frame.1)];
        let mut inner = (0..4).filter(|i| self.parts() && whole[*i] != ends[*i]);
        let gap = inner.next().map(|i| (sides[i] - whole[i]).abs() * 2.0);
        gap.map_or(0, |gap| gap.round() as u32)
    }
}

/// How many cells the clips of `ids` are to be dealt into: as many as the rows they are on, where
/// there is a moment they are on all of them, and otherwise one that is the same for each.
pub fn sharing(timeline: &Timeline, ids: &BTreeSet<ClipId>) -> usize {
    let rows = dealt(timeline, ids);
    let on = |at: Frames| rows.iter().all(|row| row.iter().any(|c| c.holds(at)));
    let mut starts = rows.iter().flatten().map(|c| c.start);
    if (2..=MOST).contains(&rows.len()) && starts.any(on) {
        rows.len()
    } else {
        1
    }
}

/// The clips of `ids` a row at a time, the frontmost first. What follows on a row takes the place
/// of what was before it, so it is a row that has a cell.
fn dealt<'a>(timeline: &'a Timeline, ids: &BTreeSet<ClipId>) -> Vec<Vec<&'a Clip>> {
    let rows = timeline.rows.iter().filter(|r| r.kind == RowKind::Picture);
    let theirs = rows.map(|row| row.clips.iter().filter(|c| ids.contains(&c.id)).collect());
    theirs.filter(|clips: &Vec<_>| !clips.is_empty()).collect()
}

/// Deal the pictures of `ids` out to the cells of a layout, `gap` pixels between them, in place of
/// any keys they have on [`KNOBS`] and the Turn. `size` is a clip's picture's own.
pub fn laying(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    layout: &Layout,
    gap: u32,
    size: impl Fn(&Clip) -> (u32, u32),
) -> Vec<Change> {
    let rows = dealt(timeline, ids);
    let cells = rows.iter().zip(layout.cells.iter().cycle());
    let cells: Vec<(ClipId, Cell)> = cells
        .flat_map(|(row, cell)| row.iter().map(|c| (c.id, *cell)))
        .collect();
    setting(timeline, ids, |clip| {
        if let Some((_, cell)) = cells.iter().find(|(id, _)| *id == clip.id) {
            put(clip, *cell, gap, timeline.frame, size(clip));
        }
    })
}

/// Another gap at the sides of the cells the pictures of `ids` are in.
pub fn gapping(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    gap: u32,
    size: impl Fn(&Clip) -> (u32, u32),
) -> Vec<Change> {
    let frame = timeline.frame;
    let cells = layouts(1, frame).into_iter().flat_map(|one| one.cells);
    let cells: Vec<Cell> = cells.filter(|cell| cell.parts()).collect();
    setting(timeline, ids, |clip| {
        let size = size(clip);
        let mut cells = cells.iter();
        if let Some(cell) = cells.find(|cell| gap_in(clip, **cell, frame, size).is_some()) {
            put(clip, *cell, gap, frame, size);
        }
    })
}

/// The turn of a picture that stands, lies or is upside down, nearest to the one it has.
fn upright(turn: f64) -> f64 {
    (turn * 4.0).round() / 4.0
}

/// Half the width and height of a clip's picture on the frame at a scale of 1, the frame being 2
/// tall.
fn half(clip: &Clip, frame: (u32, u32), size: (u32, u32)) -> [f64; 2] {
    // Which texture it is has no part in where it goes.
    let mut shot = Timeline::shot(clip, clip.start, Picture::Output(NodeId(0)));
    shot.scale = 1.0;
    shot.half(size, frame).map(f64::from)
}

/// Where the middle of what is left of a picture is from its own, a share of each of its sides
/// cut off: as it is seen, a share of its width to the right and of its height up.
fn middle(clip: &Clip, [left, right, top, bottom]: [f64; 4]) -> [f64; 2] {
    let across = (left - right) * 0.5;
    let across = if clip.mirror { -across } else { across };
    [across, (bottom - top) * 0.5]
}

/// `by` turned about nothing, counter-clockwise.
fn turned([x, y]: [f64; 2], turn: f64) -> [f64; 2] {
    let (sin, cos) = (turn * TAU).sin_cos();
    [x * cos - y * sin, x * sin + y * cos]
}

/// Put a clip's picture in a cell. What is in the middle of what is seen of it stays there, as
/// far as there is enough of the picture beside that.
fn put(clip: &mut Clip, cell: Cell, gap: u32, frame: (u32, u32), size: (u32, u32)) {
    if cell == Cell::FULL {
        for knob in KNOBS {
            clip.set(knob, knob.default());
        }
        return;
    }
    // Of one that moves, what it is half way.
    let into = (clip.length / 2) as f64;
    let number = |clip: &Clip, knob| f64::from(clip.knob_at(knob, into));
    // Behind a picture in a cell are the others.
    if clip.fit == Fit::Blurred {
        clip.fit = Fit::Inside;
    }
    let turn = upright(number(clip, Knob::Turn));
    let across = turned([1.0, 0.0], turn)[0].abs() > 0.5;

    let tall = f64::from(frame.1.max(1));
    let [left, right, top, bottom] = cell.sides(frame, gap);
    let (wide, high) = ((right - left) / tall, (bottom - top) / tall);
    let own = if across { [wide, high] } else { [high, wide] };
    let whole = half(clip, frame, size);
    let scale = (own[0] / whole[0]).max(own[1] / whole[1]);
    let scale = f64::from(Knob::Scale.fitted(scale as f32));

    // How much of each of its sides is seen, and from where.
    let cuts = [[Knob::Left, Knob::Right], [Knob::Top, Knob::Bottom]];
    let cut = [0, 1].map(|i| {
        let [low, high] = cuts[i].map(|knob| number(clip, knob));
        let seen = (own[i] / (whole[i] * scale)).min(1.0);
        let at = f64::midpoint(low, 1.0 - high) - seen * 0.5;
        let low = at.clamp(0.0, 1.0 - seen);
        [low, 1.0 - seen - low]
    });
    let [[cut_left, cut_right], [cut_top, cut_bottom]] = cut;
    let cut = [cut_left, cut_right, cut_top, cut_bottom];
    let off = middle(clip, cut);
    let off = [0, 1].map(|i| off[i] * 2.0 * whole[i] * scale);
    let [x, y] = turned(off, turn);
    let at = [
        (left + right - f64::from(frame.0)) / tall - x,
        1.0 - (top + bottom) / tall - y,
    ];
    let numbers = [at[0], at[1], scale].into_iter().chain(cut);
    for (knob, number) in KNOBS.into_iter().zip(numbers) {
        clip.set(knob, number as f32);
    }
    clip.set(Knob::Turn, turn as f32);
}

/// Where the sides of what is seen of a clip's picture are, as [`Cell::sides`] has them. `None` of
/// one that moves or is not upright.
fn sides_of(clip: &Clip, frame: (u32, u32), size: (u32, u32)) -> Option<[f64; 4]> {
    let moves = |knob: &Knob| clip.curves.contains_key(knob);
    let number = |knob| f64::from(clip.knob_at(knob, 0.0));
    let turn = number(Knob::Turn);
    if KNOBS.iter().any(moves) || moves(&Knob::Turn) || (turn - upright(turn)).abs() > 1e-5 {
        return None;
    }
    let [x, y, scale, cut @ ..] = KNOBS.map(number);
    let whole = half(clip, frame, size).map(|side| side * scale);
    let off = middle(clip, cut);
    let [off_x, off_y] = turned([0, 1].map(|i| off[i] * 2.0 * whole[i]), turn);
    let left = [1.0 - cut[0] - cut[1], 1.0 - cut[2] - cut[3]];
    let [wide, high] = turned([0, 1].map(|i| left[i] * whole[i]), turn).map(f64::abs);
    let (w, tall) = (f64::from(frame.0), f64::from(frame.1.max(1)));
    let (x, y) = (x + off_x, y + off_y);
    Some([
        f64::midpoint(w, (x - wide) * tall),
        f64::midpoint(w, (x + wide) * tall),
        (1.0 - y - high) * tall * 0.5,
        (1.0 - y + high) * tall * 0.5,
    ])
}

/// The gap at the sides of a cell a clip's picture is in, or `None` where it is not in that one.
fn gap_in(clip: &Clip, cell: Cell, frame: (u32, u32), size: (u32, u32)) -> Option<u32> {
    if cell == Cell::FULL {
        let has = |knob| clip.knobs.contains_key(knob) || clip.curves.contains_key(knob);
        return (!KNOBS.iter().any(has)).then_some(0);
    }
    let sides = sides_of(clip, frame, size)?;
    let gap = cell.gap(frame, sides);
    let mut made = cell.sides(frame, gap).into_iter().zip(sides);
    made.all(|(a, b)| (a - b).abs() < 0.05).then_some(gap)
}

/// Which of `among` the pictures of `ids` are dealt out to, and the gap between them. `None` where
/// they were put where they are by a hand, or move.
pub fn layout_of(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    among: &[Layout],
    size: impl Fn(&Clip) -> (u32, u32),
) -> Option<(usize, u32)> {
    let rows = dealt(timeline, ids);
    let gap = |layout: &Layout| {
        let cells = rows.iter().zip(layout.cells.iter().cycle());
        let mut gaps = cells.flat_map(|(row, cell)| {
            let of = |c: &&Clip| gap_in(c, *cell, timeline.frame, size(c));
            row.iter().map(of)
        });
        let first = gaps.next()??;
        gaps.all(|gap| gap == Some(first)).then_some(first)
    };
    let mut among = among.iter().enumerate();
    among.find_map(|(i, layout)| Some((i, gap(layout)?)))
}

#[cfg(test)]
mod tests;
