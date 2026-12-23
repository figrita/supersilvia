// SPDX-License-Identifier: AGPL-3.0-or-later

//! A model as a grid of distances, which is what a solid is asked for.
//!
//! The model is centered and scaled so its longest side is two units, and every point of a
//! grid round it is given the distance to its nearest triangle, less than zero inside. Points
//! beside a triangle are measured to it; the rest are swept outward, each trying the triangles
//! its neighbors are nearest to, so a point costs a few triangles and not all of them.
//!
//! **Inside is a vote.** A line through the grid crosses a closed surface an even number of
//! times, so counting crossings says which points are inside, until a hole loses one and turns
//! the rest of its line inside out. Each point is on a line along each axis, and two of the
//! three decide. A model too open for that is a [`Fill::Skin`]: its surface alone, as thick as
//! it is asked to be.

use super::Mesh;

/// The coarsest and the finest grid, in points along the model's longest side.
pub const COARSEST: u32 = 16;
pub const FINEST: u32 = 256;

/// Points of room outside the model on every side, before what Thickness adds.
const ROOM: u32 = 3;

/// The thinnest a skin is, in steps of the grid: less falls between its points.
const THINNEST_SKIN: f32 = 0.75;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill {
    /// Solid all through, which asks for a closed model.
    Solid,
    /// The surface alone, whatever its holes.
    Skin,
}

/// What a person sets before a model is brought in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// Points along the longest side.
    pub detail: u32,
    pub fill: Fill,
    /// How far the surface is moved outward, where the longest side is two units.
    pub thickness: f32,
    /// How many times the distances are averaged with their neighbors.
    pub smoothing: u32,
}

/// Distances over a box, `x` fastest and `z` slowest.
#[derive(Debug, Clone, PartialEq)]
pub struct Grid {
    pub size: [usize; 3],
    /// Where the first point is, and the space between two.
    pub origin: [f32; 3],
    pub step: f32,
    pub distance: Vec<f32>,
}

impl Grid {
    /// `mesh` as distances. Blocks for as long as it takes: **call this on a worker.** `None`
    /// where `stop` said to before it was done.
    pub fn of(mesh: &Mesh, settings: Settings, stop: &dyn Fn() -> bool) -> Option<Self> {
        let detail = settings.detail.clamp(COARSEST, FINEST);
        let step = 2.0 / (detail - 1) as f32;
        let thickness = match settings.fill {
            Fill::Solid => settings.thickness.max(0.0),
            Fill::Skin => settings.thickness.max(THINNEST_SKIN * step),
        };
        let room = ROOM + (thickness / step).ceil() as u32;
        let side: [f32; 3] = std::array::from_fn(|a| mesh.greatest[a] - mesh.least[a]);
        let scale = 2.0 / side.into_iter().fold(0.0, f32::max);
        let middle: [f32; 3] =
            std::array::from_fn(|a| mesh.least[a] + (mesh.greatest[a] - mesh.least[a]) * 0.5);
        let size: [usize; 3] = std::array::from_fn(|a| {
            ((side[a] * scale / step).ceil() as u32 + 1 + 2 * room) as usize
        });
        let origin: [f32; 3] = std::array::from_fn(|a| -0.5 * (size[a] - 1) as f32 * step);
        // In steps of the grid from its first point, so a point is its own index.
        let triangles: Vec<[[f32; 3]; 3]> = mesh
            .triangles
            .iter()
            .map(|t| {
                t.map(|c| std::array::from_fn(|a| ((c[a] - middle[a]) * scale - origin[a]) / step))
            })
            .collect();
        let mut distance = nearest(&triangles, size, stop)?;
        if settings.fill == Fill::Solid {
            for (d, inside) in distance.iter_mut().zip(inside(&triangles, size)) {
                if inside {
                    *d = -*d;
                }
            }
        }
        for d in &mut distance {
            *d = *d * step - thickness;
        }
        for _ in 0..settings.smoothing {
            if stop() {
                return None;
            }
            smooth(&mut distance, size);
        }
        Some(Self {
            size,
            origin,
            step,
            distance,
        })
    }

    /// How many points are inside, for saying a model came to nothing.
    pub fn inside(&self) -> usize {
        self.distance.iter().filter(|d| **d < 0.0).count()
    }
}

fn index(size: [usize; 3], [x, y, z]: [usize; 3]) -> usize {
    (z * size[1] + y) * size[0] + x
}

/// How far each point is from its nearest triangle, in steps.
fn nearest(
    triangles: &[[[f32; 3]; 3]],
    size: [usize; 3],
    stop: &dyn Fn() -> bool,
) -> Option<Vec<f32>> {
    const NONE: u32 = u32::MAX;
    let count = size.iter().product();
    let mut square = vec![f32::INFINITY; count];
    let mut owner = vec![NONE; count];
    for (n, t) in triangles.iter().enumerate() {
        if n % 4096 == 0 && stop() {
            return None;
        }
        let span = |a: usize| {
            let (lo, hi) = (
                t[0][a].min(t[1][a]).min(t[2][a]),
                t[0][a].max(t[1][a]).max(t[2][a]),
            );
            (lo.floor().max(0.0) as usize)..=(hi.ceil() as usize).min(size[a] - 1)
        };
        for z in span(2) {
            for y in span(1) {
                for x in span(0) {
                    let at = index(size, [x, y, z]);
                    let d = square_to([x as f32, y as f32, z as f32], t);
                    if d < square[at] {
                        square[at] = d;
                        owner[at] = n as u32;
                    }
                }
            }
        }
    }
    // Two rounds of the eight ways through the grid: the second settles what the first met in
    // the wrong order.
    for way in (0..8).chain(0..8) {
        let forward = [way & 1 == 0, way & 2 == 0, way & 4 == 0];
        let along = |a: usize, n: usize| if forward[a] { n } else { size[a] - 1 - n };
        for nz in 0..size[2] {
            if stop() {
                return None;
            }
            for ny in 0..size[1] {
                for nx in 0..size[0] {
                    let p = [along(0, nx), along(1, ny), along(2, nz)];
                    let at = index(size, p);
                    for (a, n) in [nx, ny, nz].into_iter().enumerate() {
                        if n == 0 {
                            continue;
                        }
                        let mut before = p;
                        before[a] = along(a, n - 1);
                        let theirs = owner[index(size, before)];
                        if theirs == NONE || theirs == owner[at] {
                            continue;
                        }
                        let d = square_to(p.map(|v| v as f32), &triangles[theirs as usize]);
                        if d < square[at] {
                            square[at] = d;
                            owner[at] = theirs;
                        }
                    }
                }
            }
        }
    }
    for d in &mut square {
        *d = d.sqrt();
    }
    Some(square)
}

/// Which points are inside, by two of the three lines through each.
fn inside(triangles: &[[[f32; 3]; 3]], size: [usize; 3]) -> Vec<bool> {
    let mut votes = vec![0u8; size.iter().product()];
    let mut crossed = vec![false; votes.len()];
    for axis in 0..3 {
        crossed.fill(false);
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        for t in triangles {
            cross(t, [axis, u, v], size, &mut crossed);
        }
        let mut p = [0; 3];
        for i in 0..size[u] {
            for j in 0..size[v] {
                (p[u], p[v]) = (i, j);
                let mut within = false;
                for k in 0..size[axis] {
                    p[axis] = k;
                    let at = index(size, p);
                    within ^= crossed[at];
                    votes[at] += u8::from(within);
                }
            }
        }
    }
    votes.into_iter().map(|v| v >= 2).collect()
}

/// Mark, on every line along `axis` that `t` crosses, the first point past the crossing.
fn cross(t: &[[f32; 3]; 3], [axis, u, v]: [usize; 3], size: [usize; 3], crossed: &mut [bool]) {
    let flat = t.map(|c| [f64::from(c[u]), f64::from(c[v])]);
    let turn = |a: [f64; 2], b: [f64; 2], p: [f64; 2]| {
        (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
    };
    let area = turn(flat[0], flat[1], flat[2]);
    if area == 0.0 {
        return;
    }
    // A line through an edge two triangles share is counted by one of them: a point on an edge
    // is on the side a hair further along `v`, then `u`, and every triangle leans the same way.
    let leans = |a: [f64; 2], b: [f64; 2], p: [f64; 2]| {
        // The edge is worked out from its same end whichever triangle asks, so two agree.
        let swap = (b[0], b[1]) < (a[0], a[1]);
        let (a, b, sign) = if swap { (b, a, -1.0) } else { (a, b, 1.0) };
        let side = turn(a, b, p);
        let side = if side != 0.0 {
            side
        } else if b[0] != a[0] {
            b[0] - a[0]
        } else {
            a[1] - b[1]
        };
        side * sign * area > 0.0
    };
    let span = |n: usize, size: usize| {
        let of = flat.map(|c| c[n]);
        let lo = of.into_iter().fold(f64::INFINITY, f64::min).ceil().max(0.0) as usize;
        let hi = of.into_iter().fold(0.0, f64::max).floor() as usize;
        lo..(hi + 1).min(size)
    };
    for i in span(0, size[u]) {
        for j in span(1, size[v]) {
            let p = [i as f64, j as f64];
            if !(leans(flat[0], flat[1], p)
                && leans(flat[1], flat[2], p)
                && leans(flat[2], flat[0], p))
            {
                continue;
            }
            let (a, b) = (
                turn(flat[1], flat[2], p) / area,
                turn(flat[2], flat[0], p) / area,
            );
            let along = a * f64::from(t[0][axis])
                + b * f64::from(t[1][axis])
                + (1.0 - a - b) * f64::from(t[2][axis]);
            let mut at = [0; 3];
            (at[u], at[v], at[axis]) = (i, j, along.ceil().max(0.0) as usize);
            if at[axis] < size[axis] {
                crossed[index(size, at)] ^= true;
            }
        }
    }
}

/// Each distance averaged with its neighbors along each axis in turn, a quarter, a half and a
/// quarter. An average of distances never changes faster than they do, so it is still a bound.
fn smooth(distance: &mut [f32], size: [usize; 3]) {
    let strides = [1, size[0], size[0] * size[1]];
    for (axis, stride) in strides.into_iter().enumerate() {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        for i in 0..size[u] {
            for j in 0..size[v] {
                let start = i * strides[u] + j * strides[v];
                let mut before = distance[start];
                for k in 0..size[axis] {
                    let at = start + k * stride;
                    let here = distance[at];
                    let after = if k + 1 < size[axis] {
                        distance[at + stride]
                    } else {
                        here
                    };
                    distance[at] = 0.25 * before + 0.5 * here + 0.25 * after;
                    before = here;
                }
            }
        }
    }
}

/// The square of how far `p` is from the triangle `[a, b, c]` (Ericson, *Real-Time Collision
/// Detection*, 5.1.5).
fn square_to(p: [f32; 3], [a, b, c]: &[[f32; 3]; 3]) -> f32 {
    let less = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (ab, ac, ap) = (less(*b, *a), less(*c, *a), less(p, *a));
    // How far along `ab` and `ac` the nearest point is.
    let to = |s: f32, t: f32| {
        let gap: [f32; 3] = std::array::from_fn(|i| ap[i] - ab[i] * s - ac[i] * t);
        dot(gap, gap)
    };
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return to(0.0, 0.0);
    }
    let bp = less(p, *b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return to(1.0, 0.0);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 && d1 > d3 {
        return to(d1 / (d1 - d3), 0.0);
    }
    let cp = less(p, *c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return to(0.0, 1.0);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 && d2 > d6 {
        return to(0.0, d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    let (e, f) = (d4 - d3, d5 - d6);
    if va <= 0.0 && e >= 0.0 && f >= 0.0 && e + f > 0.0 {
        let along = e / (e + f);
        return to(1.0 - along, along);
    }
    let whole = va + vb + vc;
    if whole > 0.0 {
        to(vb / whole, vc / whole)
    } else {
        to(0.0, 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Settings = Settings {
        detail: 48,
        fill: Fill::Solid,
        thickness: 0.0,
        smoothing: 0,
    };

    fn grid(mesh: &Mesh, settings: Settings) -> Grid {
        Grid::of(mesh, settings, &|| false).expect("nothing stopped it")
    }

    /// A box `half` out from the origin each way, wound outward.
    fn block(half: [f32; 3]) -> Mesh {
        let corner = |n: usize| -> [f32; 3] {
            std::array::from_fn(|a| if n >> a & 1 == 1 { half[a] } else { -half[a] })
        };
        let faces = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        let triangles = faces
            .iter()
            .flat_map(|[a, b, c, d]| [[*a, *b, *c], [*a, *c, *d]])
            .map(|t| t.map(corner))
            .collect();
        Mesh::of(triangles).unwrap()
    }

    /// A ball of radius 1, in `n` bands.
    fn ball(n: usize) -> Mesh {
        let at = |i: usize, j: usize| {
            let (up, round) = (
                std::f32::consts::PI * i as f32 / n as f32,
                std::f32::consts::TAU * (j % (2 * n)) as f32 / (2 * n) as f32,
            );
            [up.sin() * round.cos(), up.cos(), up.sin() * round.sin()]
        };
        let triangles = (0..n)
            .flat_map(|i| (0..2 * n).map(move |j| (i, j)))
            .flat_map(|(i, j)| {
                let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
                [[a, b, c], [a, c, d]]
            })
            .collect();
        Mesh::of(triangles).unwrap()
    }

    /// The most `grid` is out from what `truth` says at each of its points.
    fn worst(grid: &Grid, truth: impl Fn([f32; 3]) -> f32) -> f32 {
        let mut worst = 0.0f32;
        for z in 0..grid.size[2] {
            for y in 0..grid.size[1] {
                for x in 0..grid.size[0] {
                    let p = [x, y, z];
                    let world = std::array::from_fn(|a| grid.origin[a] + p[a] as f32 * grid.step);
                    worst = worst.max((grid.distance[index(grid.size, p)] - truth(world)).abs());
                }
            }
        }
        worst
    }

    fn block_distance(p: [f32; 3], half: [f32; 3]) -> f32 {
        let q: [f32; 3] = std::array::from_fn(|a| p[a].abs() - half[a]);
        q.map(|v| v.max(0.0))
            .iter()
            .map(|v| v * v)
            .sum::<f32>()
            .sqrt()
            + q[0].max(q[1]).max(q[2]).min(0.0)
    }

    /// Every point, near and far, inside and out, has the true distance, whatever units the
    /// file was in: the longest side comes to two.
    #[test]
    fn a_box_has_a_boxs_distance() {
        let grid = grid(&block([30.0, 15.0, 7.5]), PLAIN);
        let out = worst(&grid, |p| block_distance(p, [1.0, 0.5, 0.25]));
        assert!(out < 1.0e-3, "{out}");
    }

    #[test]
    fn a_ball_has_a_balls_distance() {
        let grid = grid(&ball(40), PLAIN);
        let out = worst(&grid, |p| p.iter().map(|v| v * v).sum::<f32>().sqrt() - 1.0);
        assert!(out < 0.01, "{out}");
    }

    /// A model with a triangle gone keeps its inside: the lines the hole spoils are outvoted.
    #[test]
    fn a_hole_does_not_turn_a_model_inside_out() {
        let whole = ball(24);
        let mut holed = whole.clone();
        let gone = holed.triangles.len() / 2 + 7;
        holed.triangles.remove(gone);
        let (whole, holed) = (grid(&whole, PLAIN).inside(), grid(&holed, PLAIN).inside());
        assert!(whole.abs_diff(holed) * 200 < whole, "{whole} and {holed}");
    }

    /// An open sheet has no inside, and a skin of it is there and as thick as asked.
    #[test]
    fn a_skin_gives_an_open_sheet_a_body() {
        let sheet = Mesh::obj(b"v -1 -1 0\nv 1 -1 0\nv 1 1 0\nv -1 1 0\nf 1 2 3 4\n").unwrap();
        assert_eq!(grid(&sheet, PLAIN).inside(), 0);
        let skin = Settings {
            fill: Fill::Skin,
            thickness: 0.1,
            ..PLAIN
        };
        let out = worst(&grid(&sheet, skin), |p| {
            block_distance(p, [1.0, 1.0, 0.0]) - 0.1
        });
        assert!(out < 1.0e-3, "{out}");
        assert!(
            grid(
                &sheet,
                Settings {
                    thickness: 0.0,
                    ..skin
                }
            )
            .inside()
                > 0
        );
    }

    /// Smoothed or not, no two points differ by more than the space between them, which is what
    /// lets a ray step by what it reads.
    #[test]
    fn a_distance_never_outruns_its_step() {
        for smoothing in [0, 4] {
            let grid = grid(&block([1.0, 0.4, 0.2]), Settings { smoothing, ..PLAIN });
            for (at, d) in grid.distance.iter().enumerate() {
                for stride in [1, grid.size[0], grid.size[0] * grid.size[1]] {
                    let last = match stride {
                        1 => at % grid.size[0] + 1 == grid.size[0],
                        s if s == grid.size[0] => at / s % grid.size[1] + 1 == grid.size[1],
                        s => at / s + 1 == grid.size[2],
                    };
                    if !last {
                        let gap = (grid.distance[at + stride] - d).abs();
                        assert!(gap <= grid.step * 1.001, "{gap} over {}", grid.step);
                    }
                }
            }
        }
    }

    #[test]
    fn a_stopped_conversion_gives_nothing() {
        assert_eq!(Grid::of(&ball(8), PLAIN, &|| true), None);
    }

    /// How long each Detail takes: `cargo test --release --lib mesh:: -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement"]
    fn how_long_a_conversion_takes() {
        for bands in [100, 350] {
            let mesh = ball(bands);
            for detail in [32, 64, 128, 256] {
                let start = std::time::Instant::now();
                grid(&mesh, Settings { detail, ..PLAIN });
                eprintln!(
                    "{} triangles at {detail}: {:?}",
                    mesh.triangles.len(),
                    start.elapsed()
                );
            }
        }
    }
}
