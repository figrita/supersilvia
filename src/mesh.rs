// SPDX-License-Identifier: AGPL-3.0-or-later

//! A model file's triangles: STL, binary or text, and OBJ.
//!
//! What is read is the shape and nothing else. A normal in the file is ignored, since many
//! programs write zeros there and a triangle's own winding says it; so is an OBJ's texture and
//! its material. The file came from anywhere, so every count in it is checked against the bytes
//! that are there before anything is allocated for it, and a file that is not a model says why
//! in words a status line can show.

pub mod bake;
pub mod corners;
pub mod grid;

use std::path::Path;

/// The most triangles a model may have: a dense scan, and about 140 MB of corners.
pub const MOST_TRIANGLES: usize = 4_000_000;

/// The largest file that is opened at all.
const MOST_BYTES: u64 = 1 << 30;

/// Bytes ahead of a binary STL's first triangle, the last four of them how many there are, and
/// the bytes of each.
const STL_HEADER: usize = 84;
const STL_TRIANGLE: usize = 50;

/// A model's triangles, in the file's own units and axes.
#[derive(Debug, Clone, PartialEq)]
pub struct Mesh {
    /// Never empty, and every corner finite.
    pub triangles: Vec<[[f32; 3]; 3]>,
    /// The least and the greatest corner of the box they fill.
    pub least: [f32; 3],
    pub greatest: [f32; 3],
}

impl Mesh {
    /// Read the model at `path`, stood up: an STL's third axis is its height, as the programs
    /// that write them have it, and here the second is. Blocks for as long as reading takes:
    /// **call this on a worker.**
    pub fn open(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::metadata(path)
            .map_err(|e| format!("could not open the model: {e}"))?
            .len();
        if bytes > MOST_BYTES {
            return Err("the model file is over 1 GB".to_owned());
        }
        let data = std::fs::read(path).map_err(|e| format!("could not read the model: {e}"))?;
        let obj = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("obj"));
        if obj {
            Self::obj(&data)
        } else {
            let lying = Self::stl(&data)?;
            Self::of(
                lying
                    .triangles
                    .into_iter()
                    .map(|t| t.map(|[x, y, z]| [x, z, -y]))
                    .collect(),
            )
        }
    }

    /// An STL's triangles. The length tells the two kinds apart, not the word *solid* a text
    /// one opens with: plenty of binary files open with it too.
    pub fn stl(data: &[u8]) -> Result<Self, String> {
        let counted = data
            .get(STL_HEADER - 4..STL_HEADER)
            .and_then(|b| b.try_into().ok())
            .map(|b| u32::from_le_bytes(b) as usize);
        let held = data.len().saturating_sub(STL_HEADER) / STL_TRIANGLE;
        let text = data.trim_ascii_start().starts_with(b"solid");
        match counted {
            Some(count) if count == held || (!text && count < held) => Self::binary(data, count),
            Some(count) if !text && count > held => Err(format!(
                "the STL is cut short: it says {count} triangles and holds {held}"
            )),
            _ if text => Self::text(data),
            _ => Err("this is not an STL file".to_owned()),
        }
    }

    fn binary(data: &[u8], count: usize) -> Result<Self, String> {
        within(count)?;
        let float = |at: &[u8]| f32::from_le_bytes([at[0], at[1], at[2], at[3]]);
        let triangles = data[STL_HEADER..]
            .as_chunks::<STL_TRIANGLE>()
            .0
            .iter()
            .take(count)
            .map(|t| {
                // Past the normal.
                std::array::from_fn(|c| std::array::from_fn(|a| float(&t[12 + 12 * c + 4 * a..])))
            })
            .collect();
        Self::of(triangles)
    }

    fn text(data: &[u8]) -> Result<Self, String> {
        let words = String::from_utf8_lossy(data);
        let mut corners: Vec<[f32; 3]> = Vec::new();
        let mut triangles = Vec::new();
        for line in words.lines() {
            let mut parts = line.split_ascii_whitespace();
            if parts.next() != Some("vertex") {
                continue;
            }
            corners.push(point(&mut parts).ok_or("the STL has a corner that is not a number")?);
            if let [a, b, c] = corners[..] {
                within(triangles.len() + 1)?;
                triangles.push([a, b, c]);
                corners.clear();
            }
        }
        Self::of(triangles)
    }

    /// An OBJ's faces, each fanned into triangles from its first corner.
    pub fn obj(data: &[u8]) -> Result<Self, String> {
        let words = String::from_utf8_lossy(data);
        let mut points: Vec<[f32; 3]> = Vec::new();
        let mut triangles = Vec::new();
        for line in words.lines() {
            let mut parts = line.split_ascii_whitespace();
            match parts.next() {
                Some("v") => {
                    points.push(
                        point(&mut parts).ok_or("the OBJ has a corner that is not a number")?,
                    );
                }
                Some("f") => {
                    let mut first = None;
                    let mut last = None;
                    for corner in parts {
                        let at = corner_of(corner, points.len())
                            .ok_or("the OBJ has a face with a corner that is not there")?;
                        let next = points[at];
                        if let (Some(a), Some(b)) = (first, last) {
                            within(triangles.len() + 1)?;
                            triangles.push([a, b, next]);
                        }
                        first = first.or(Some(next));
                        last = Some(next);
                    }
                }
                _ => {}
            }
        }
        Self::of(triangles)
    }

    /// The triangles with area, and the box round them.
    fn of(mut triangles: Vec<[[f32; 3]; 3]>) -> Result<Self, String> {
        if triangles.iter().flatten().flatten().any(|v| !v.is_finite()) {
            return Err("the model has a corner that is not a number".to_owned());
        }
        // One with no area has no side to be on.
        triangles.retain(|[a, b, c]| a != b && b != c && a != c);
        let (mut least, mut greatest) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for corner in triangles.iter().flatten() {
            for axis in 0..3 {
                least[axis] = least[axis].min(corner[axis]);
                greatest[axis] = greatest[axis].max(corner[axis]);
            }
        }
        if triangles.is_empty() {
            return Err("the model has no triangles".to_owned());
        }
        let side = (0..3).map(|a| greatest[a] - least[a]).fold(0.0, f32::max);
        if !side.is_normal() {
            return Err("the model has no size that can be scaled".to_owned());
        }
        Ok(Self {
            triangles,
            least,
            greatest,
        })
    }
}

fn within(count: usize) -> Result<(), String> {
    if count > MOST_TRIANGLES {
        return Err(format!(
            "the model has more than {} million triangles",
            MOST_TRIANGLES / 1_000_000
        ));
    }
    Ok(())
}

fn point<'a>(parts: &mut impl Iterator<Item = &'a str>) -> Option<[f32; 3]> {
    let mut next = || parts.next()?.parse().ok();
    Some([next()?, next()?, next()?])
}

/// Where a face's corner is in the points read so far: `7`, `7/1` or `7/1/3`, counted from one,
/// or back from the newest where it is negative.
fn corner_of(corner: &str, points: usize) -> Option<usize> {
    let index: i64 = corner.split('/').next()?.parse().ok()?;
    let at = if index < 0 {
        i64::try_from(points).ok()?.checked_add(index)?
    } else {
        index - 1
    };
    usize::try_from(at).ok().filter(|at| *at < points)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRIANGLE: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 3.0, 1.0]];

    fn binary(header: &[u8], count: u32, triangles: &[[[f32; 3]; 3]]) -> Vec<u8> {
        let mut out = header.to_vec();
        out.resize(80, b' ');
        out.extend(count.to_le_bytes());
        for t in triangles {
            out.extend([0; 12]);
            out.extend(t.iter().flatten().flat_map(|v| v.to_le_bytes()));
            out.extend([0; 2]);
        }
        out
    }

    #[test]
    fn a_binary_stl_is_read_and_its_box_measured() {
        let mesh = Mesh::stl(&binary(b"made by a slicer", 1, &[TRIANGLE])).unwrap();
        assert_eq!(mesh.triangles, [TRIANGLE]);
        assert_eq!((mesh.least, mesh.greatest), ([0.0; 3], [2.0, 3.0, 1.0]));
    }

    /// Many programs open a binary file with the word a text one opens with.
    #[test]
    fn a_binary_stl_that_opens_with_solid_is_still_binary() {
        let mesh = Mesh::stl(&binary(b"solid part", 1, &[TRIANGLE])).unwrap();
        assert_eq!(mesh.triangles, [TRIANGLE]);
    }

    #[test]
    fn a_text_stl_is_read() {
        let text = b"solid x\n facet normal 0 0 0\n outer loop\n vertex 0 0 0\n vertex 2 0 0\n \
                     vertex 0 3e0 1\n endloop\n endfacet\nendsolid x\n";
        assert_eq!(Mesh::stl(text).unwrap().triangles, [TRIANGLE]);
    }

    /// A square is two triangles, and a face may count back from the newest corner.
    #[test]
    fn an_obj_face_is_fanned_and_may_count_back() {
        let square = b"v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nf 1/1 2/1 3/1 4/1\n";
        assert_eq!(Mesh::obj(square).unwrap().triangles.len(), 2);
        let back = b"v 0 0 0\nv 2 0 0\nv 0 3 1\nf -3 -2 -1\n";
        assert_eq!(Mesh::obj(back).unwrap().triangles, [TRIANGLE]);
    }

    /// A broken file is words, never a panic and never an allocation its count asked for.
    #[test]
    fn a_broken_model_says_why() {
        let refused = |r: Result<Mesh, String>, word: &str| {
            let e = r.expect_err(word);
            assert!(e.contains(word), "{e}");
        };
        refused(Mesh::stl(&binary(b"", u32::MAX, &[TRIANGLE])), "cut short");
        refused(Mesh::stl(b"hello"), "not an STL");
        refused(Mesh::stl(b""), "not an STL");
        refused(Mesh::stl(b"solid nothing\nendsolid\n"), "no triangles");
        let mut nan = TRIANGLE;
        nan[1][1] = f32::NAN;
        refused(Mesh::stl(&binary(b"", 1, &[nan])), "not a number");
        // Finite corners, further apart than a number goes, and nearer than one tells apart.
        for size in [3.0e38, 1.0e-42] {
            let [mut a, mut b, c] = [[0.0; 3]; 3];
            (a[0], b[0]) = (-size, size);
            let c = [c[0], size, c[2]];
            refused(Mesh::stl(&binary(b"", 1, &[[a, b, c]])), "no size");
        }
        refused(Mesh::obj(b"v 0 0 0\nf 1 2 3\n"), "not there");
        refused(Mesh::obj(b"v 0 0 0\nf 0 0 0\n"), "not there");
        refused(Mesh::obj(b"v 0 zero 0\n"), "not a number");
        refused(Mesh::obj(&[0xff; 64]), "no triangles");
    }
}
