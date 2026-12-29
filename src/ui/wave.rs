// SPDX-License-Identifier: AGPL-3.0-or-later

//! A sound's wave, drawn as one mesh: a clip's on a timeline, and a file's on its node.

use eframe::egui::epaint::{Vertex, WHITE_UV};
use eframe::egui::{Color32, Mesh, Rect, Shape, pos2};
use std::ops::RangeInclusive;

/// How far from the middle of a wave a sample is drawn, as a part of half its height. A quiet one is
/// drawn taller than it is, so that a voice at the level voices are recorded at has words with
/// pauses between them; a loud one is still taller than a quiet one, and full is full.
fn tall(sample: f32) -> f32 {
    sample.abs().min(1.0).powf(0.55).copysign(sample)
}

/// A wave in `rect`, a point at a time from its left edge: how low and how high each of `points` is,
/// and its ink.
pub(crate) fn strip(
    rect: Rect,
    points: RangeInclusive<i64>,
    of: impl Fn(i64) -> ((f32, f32), Color32),
) -> Shape {
    let first = *points.start();
    let mut mesh = Mesh::default();
    mesh.vertices
        .reserve((points.end() - first + 1).max(0) as usize * 2);
    let (middle, half) = (rect.center().y, rect.height() * 0.5);
    for point in points {
        let ((low, high), color) = of(point);
        let reach = |v: f32| tall(v) * half;
        let x = (rect.min.x + point as f32).min(rect.max.x);
        // Silence is a line, not nothing.
        let (top, foot) = (middle - reach(high).max(0.5), middle - reach(low).min(-0.5));
        let at = mesh.vertices.len() as u32;
        for y in [top, foot] {
            mesh.vertices.push(Vertex {
                pos: pos2(x, y),
                uv: WHITE_UV,
                color,
            });
        }
        if point > first {
            mesh.add_triangle(at - 2, at - 1, at);
            mesh.add_triangle(at - 1, at, at + 1);
        }
    }
    Shape::mesh(mesh)
}
