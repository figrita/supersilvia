// SPDX-License-Identifier: AGPL-3.0-or-later

//! A model's triangles as a GPU draws them: centered, two units along the longest side, each
//! corner with the direction its surface faces.
//!
//! **A corner faces the way the triangles round it do**, so a curve made of flats is shaded as
//! a curve, but only those within [`CREASE`] of its own: a cube's edge stays an edge. A file
//! says nothing usable about either, and an STL not even which triangles share a corner, so
//! corners are matched by where they are.

use super::Mesh;

/// The cosine of the sharpest turn between two triangles that is shaded as a curve: 40°.
const CREASE: f32 = 0.766;

/// The most corners in one place that are weighed against each other. A model has a few there;
/// a file written to be slow has all of them.
const MOST_MEETING: usize = 512;

/// The bytes of a corner: three floats of where it is and four signed bytes of its direction.
pub const CORNER: usize = 16;

/// Every corner of a model, three to a triangle, [`CORNER`] bytes each.
#[derive(Debug, PartialEq)]
pub struct Corners {
    pub bytes: Vec<u8>,
    pub count: u32,
}

type Vector = [f32; 3];

fn facing([a, b, c]: &[Vector; 3]) -> Vector {
    let (u, v): (Vector, Vector) = (
        std::array::from_fn(|i| b[i] - a[i]),
        std::array::from_fn(|i| c[i] - a[i]),
    );
    [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ]
}

fn dot(a: Vector, b: Vector) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `v` one long, or up where it has no direction.
fn unit(v: Vector) -> Vector {
    let long = dot(v, v).sqrt();
    if long > 0.0 {
        v.map(|c| c / long)
    } else {
        [0.0, 1.0, 0.0]
    }
}

/// How wide `triangle` is at its corner `at`, in radians: its say in which way the surface
/// faces there, so a face counts once however many triangles it is cut into.
fn angle(triangle: &[Vector; 3], at: usize) -> f32 {
    let side = |to: usize| {
        unit(std::array::from_fn(|i| {
            triangle[to % 3][i] - triangle[at][i]
        }))
    };
    dot(side(at + 1), side(at + 2)).clamp(-1.0, 1.0).acos()
}

impl Corners {
    /// Blocks for as long as sorting the corners takes: **call this on a worker.**
    pub fn of(mesh: &Mesh) -> Self {
        let side: Vector = std::array::from_fn(|a| mesh.greatest[a] - mesh.least[a]);
        let scale = 2.0 / side.into_iter().fold(0.0, f32::max);
        let placed: Vec<[Vector; 3]> = mesh
            .triangles
            .iter()
            .map(|t| {
                t.map(|c| std::array::from_fn(|a| (c[a] - mesh.least[a] - side[a] * 0.5) * scale))
            })
            .collect();
        let facings: Vec<Vector> = placed.iter().map(|t| unit(facing(t))).collect();

        let at = |corner: u32| placed[corner as usize / 3][corner as usize % 3];
        // The bits rather than the numbers, so two corners written alike are together; a zero
        // and a minus zero are one place.
        let place = |corner: u32| at(corner).map(|v| (v + 0.0).to_bits());
        let count = (placed.len() * 3) as u32;
        let mut order: Vec<u32> = (0..count).collect();
        order.sort_unstable_by_key(|c| place(*c));

        let mut bytes = vec![0u8; count as usize * CORNER];
        for meeting in order.chunk_by(|a, b| place(*a) == place(*b)) {
            for &corner in meeting {
                let own = facings[corner as usize / 3];
                let mut sum = [0.0; 3];
                for &other in meeting.iter().take(MOST_MEETING) {
                    let facing = facings[other as usize / 3];
                    if dot(own, facing) >= CREASE {
                        let share = angle(&placed[other as usize / 3], other as usize % 3);
                        sum = std::array::from_fn(|i| sum[i] + facing[i] * share);
                    }
                }
                let faces = if dot(sum, sum) > 0.0 { unit(sum) } else { own };
                let to = &mut bytes[corner as usize * CORNER..][..CORNER];
                for (into, v) in to.as_chunks_mut::<4>().0.iter_mut().zip(at(corner)) {
                    into.copy_from_slice(&v.to_le_bytes());
                }
                for (into, v) in to[12..].iter_mut().zip(faces) {
                    *into = (v * 127.0).round() as i8 as u8;
                }
            }
        }
        Self { bytes, count }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normal(corners: &Corners, n: usize) -> Vector {
        std::array::from_fn(|i| f32::from(corners.bytes[n * CORNER + 12 + i] as i8) / 127.0)
    }

    /// Two squares meeting along an edge, the second turned `rise` up for every one across.
    fn fold(rise: f32) -> Corners {
        let text = format!(
            "v 0 0 0\nv 1 0 0\nv 1 0 1\nv 0 0 1\nv 2 {rise} 0\nv 2 {rise} 1\nf 1 4 3 2\nf 2 3 6 5\n"
        );
        Corners::of(&Mesh::obj(text.as_bytes()).unwrap())
    }

    /// Every direction given to a corner on the fold, over the two squares.
    fn along_the_fold(corners: &Corners) -> Vec<Vector> {
        (0..corners.count as usize)
            .filter(|n| {
                let x = &corners.bytes[n * CORNER..][..4];
                f32::from_le_bytes(x.try_into().unwrap()).abs() < 1.0e-6
            })
            .map(|n| normal(corners, n))
            .collect()
    }

    #[test]
    fn a_gentle_fold_is_a_curve_and_a_sharp_one_an_edge() {
        let gentle = along_the_fold(&fold(0.3));
        assert_eq!(gentle.len(), 6);
        for n in &gentle {
            assert!(dot(*n, gentle[0]) > 0.999, "{gentle:?}");
        }
        let sharp = along_the_fold(&fold(2.0));
        assert!(sharp.iter().any(|n| dot(*n, sharp[0]) < 0.6), "{sharp:?}");
    }
}
