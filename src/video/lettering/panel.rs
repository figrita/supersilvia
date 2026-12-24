// SPDX-License-Identifier: AGPL-3.0-or-later

//! What words stand on: a panel round all of them, one that goes round every line, or the box of a
//! lit word.
//!
//! Each is **bands from the top down, joined where they meet**. Where a line is wider than the one
//! beside it the panel steps out, and both corners of the step are round: the one that sticks out
//! and the one that goes in. A step with no room for the two is taken out, so lines that nearly end
//! together do.

use std::cmp::Ordering;

/// Some rows of a picture from one side to the other, in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Band {
    /// Its left and its right.
    pub sides: [f32; 2],
    /// Its top and its bottom.
    pub rows: [f32; 2],
}

/// How many times over a pixel a panel's edge is measured, down it.
const FINE: u32 = 8;

/// How much of every pixel of a picture this large the bands cover, their corners this round.
pub(super) fn joined(bands: &[Band], corner: f32, (wide, high): (u32, u32)) -> Vec<f32> {
    let mut covers = vec![0.0f32; (wide * high) as usize];
    let meet = |a: &Band, b: &Band| {
        a.rows[1] >= b.rows[0] && a.sides[0] < b.sides[1] && b.sides[0] < a.sides[1]
    };
    let mut line = vec![0.0f32; wide as usize];
    for piece in bands.chunk_by(meet) {
        // How far out each band is to the left, then to the right.
        let [left, right] = [(0, -1.0), (1, 1.0)].map(|(side, out)| {
            let far = piece.iter().map(|b| b.sides[side] * out).collect();
            Edge::new(piece, &evened(far, 2.0 * corner), corner)
        });
        for (y, row) in (0u32..).zip(covers.chunks_exact_mut(wide as usize)) {
            line.fill(0.0);
            for part in 0..FINE {
                let y = y as f32 + (part as f32 + 0.5) / FINE as f32;
                let (Some(left), Some(right)) = (left.at(y), right.at(y)) else {
                    continue;
                };
                let left = -left;
                let ends = (left.max(0.0) as usize, right.ceil().max(0.0) as usize);
                for (x, sum) in line.iter_mut().enumerate().take(ends.1).skip(ends.0) {
                    let x = x as f32;
                    *sum += ((x + 1.0).min(right) - x.max(left)).max(0.0);
                }
            }
            for (covers, sum) in row.iter_mut().zip(&line) {
                *covers = covers.max(sum / FINE as f32);
            }
        }
    }
    covers
}

/// How far out bands are on one side, the ones less than a `step` from the next as far as that.
fn evened(mut far: Vec<f32>, step: f32) -> Vec<f32> {
    loop {
        let near = |i: &usize| far[*i] != far[i + 1] && (far[*i] - far[i + 1]).abs() < step;
        let Some(i) = (0..far.len().saturating_sub(1)).find(near) else {
            return far;
        };
        let most = far[i].max(far[i + 1]);
        (far[i], far[i + 1]) = (most, most);
    }
}

/// One side of bands that meet.
struct Edge {
    steps: Vec<Step>,
}

/// The rows one of them has to itself, which are fewer than its own where the one it meets is
/// wider.
struct Step {
    rows: [f32; 2],
    far: f32,
    /// How round it is at its top and at its bottom, under zero where the next one is wider and it
    /// goes out to that.
    round: [f32; 2],
}

impl Edge {
    fn new(bands: &[Band], far: &[f32], corner: f32) -> Self {
        let step = |i: usize| {
            let above = i.checked_sub(1);
            let below = Some(i + 1).filter(|&i| i < bands.len());
            let rows = [
                match above {
                    Some(above) if far[above] >= far[i] => bands[above].rows[1],
                    _ => bands[i].rows[0],
                },
                match below {
                    Some(below) if far[below] > far[i] => bands[below].rows[0],
                    _ => bands[i].rows[1],
                },
            ];
            let round = corner.min((rows[1] - rows[0]) / 2.0).max(0.0);
            let out = |beside: usize| match far[i].total_cmp(&far[beside]) {
                Ordering::Greater => round,
                Ordering::Equal => 0.0,
                Ordering::Less => -round,
            };
            let round = [above, below].map(|beside| beside.map_or(round, out));
            Step {
                rows,
                far: far[i],
                round,
            }
        };
        Self {
            steps: (0..bands.len()).map(step).collect(),
        }
    }

    /// How far out the edge is here. `None` over the first and under the last.
    fn at(&self, y: f32) -> Option<f32> {
        let step = (self.steps.iter()).find(|s| (s.rows[0]..s.rows[1]).contains(&y))?;
        let ends = [y - step.rows[0], step.rows[1] - y];
        let taken = ends.iter().zip(step.round).map(|(from_end, round)| {
            let in_it = (round.abs() - from_end).max(0.0);
            let short = round.abs() - (round * round - in_it * in_it).max(0.0).sqrt();
            short.copysign(round)
        });
        Some(step.far - taken.sum::<f32>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn band(sides: [f32; 2], rows: [f32; 2]) -> Band {
        Band { sides, rows }
    }

    /// Hold every pixel against how far its middle is inside of the edge.
    fn hold(covers: &[f32], wide: usize, inside: impl Fn(f32, f32) -> f32) {
        for (i, covers) in covers.iter().enumerate() {
            let (x, y) = ((i % wide) as f32 + 0.5, (i / wide) as f32 + 0.5);
            let want = (inside(x, y) + 0.5).clamp(0.0, 1.0);
            assert!((covers - want).abs() < 0.13, "{x} {y}: {covers} for {want}");
        }
    }

    /// How far inside a rect with round corners a point is.
    fn rect((x, y): (f32, f32), sides: [f32; 2], rows: [f32; 2], corner: f32) -> f32 {
        let past = |at: f32, ends: [f32; 2]| (ends[0] + corner - at).max(at - ends[1] + corner);
        let (x, y) = (past(x, sides), past(y, rows));
        corner - x.max(0.0).hypot(y.max(0.0)) - x.max(y).min(0.0)
    }

    #[test]
    fn a_band_is_a_rect_with_round_corners() {
        let covers = joined(&[band([10.0, 90.0], [5.0, 45.0])], 12.0, (100, 50));
        hold(&covers, 100, |x, y| {
            rect((x, y), [10.0, 90.0], [5.0, 45.0], 12.0)
        });
        // One too low for two whole corners ends in halves of a circle.
        let covers = joined(&[band([10.0, 90.0], [5.0, 15.0])], 12.0, (100, 20));
        hold(&covers, 100, |x, y| {
            rect((x, y), [10.0, 90.0], [5.0, 15.0], 5.0)
        });
    }

    /// The step from a line to a wider one has the wider one's corner, and one that goes in to
    /// the other's side.
    #[test]
    fn both_corners_of_a_step_are_round() {
        let (a, b) = (
            band([40.0, 80.0], [0.0, 40.0]),
            band([10.0, 110.0], [30.0, 70.0]),
        );
        for (bands, over) in [([a, b], false), ([b, a].map(flipped), true)] {
            let covers = joined(&bands, 8.0, (120, 70));
            hold(&covers, 120, |x, y| {
                let y = if over { 70.0 - y } else { y };
                let either =
                    rect((x, y), a.sides, a.rows, 8.0).max(rect((x, y), b.sides, b.rows, 8.0));
                // From 8 beside the narrow one and 8 over the wide one, outside of a circle there.
                let x = x.min(120.0 - x);
                let within = (32.0..40.5).contains(&x) && (22.0..30.5).contains(&y);
                let corner = if within {
                    (x - 32.0).hypot(y - 22.0) - 8.0
                } else {
                    f32::MIN
                };
                either.max(corner)
            });
        }
    }

    fn flipped(b: Band) -> Band {
        band(b.sides, [70.0 - b.rows[1], 70.0 - b.rows[0]])
    }

    #[test]
    fn lines_that_nearly_end_together_do() {
        let bands = |ends: [f32; 3]| {
            let of = |(i, end): (usize, f32)| {
                let top = i as f32 * 20.0;
                band([10.0, end], [top, top + 25.0])
            };
            let bands: Vec<_> = ends.into_iter().enumerate().map(of).collect();
            joined(&bands, 8.0, (120, 65))
        };
        // Each is under 16 from the next, so all of them go as far as the farthest.
        assert_eq!(bands([84.0, 90.0, 105.0]), bands([105.0; 3]));
        hold(&bands([105.0; 3]), 120, |x, y| {
            rect((x, y), [10.0, 105.0], [0.0, 65.0], 8.0)
        });
        assert_ne!(bands([84.0, 90.0, 106.0]), bands([106.0; 3]));
    }

    #[test]
    fn bands_that_do_not_meet_are_by_themselves() {
        // The first two are over one another, and side by side.
        let bands = [
            band([0.0, 40.0], [0.0, 30.0]),
            band([60.0, 100.0], [20.0, 50.0]),
            band([60.0, 100.0], [60.0, 90.0]),
        ];
        let covers = joined(&bands, 6.0, (100, 90));
        hold(&covers, 100, |x, y| {
            let far = bands.iter().map(|b| rect((x, y), b.sides, b.rows, 6.0));
            far.fold(f32::MIN, f32::max)
        });
    }
}
