// SPDX-License-Identifier: AGPL-3.0-or-later

//! A model file as a solid: an STL's or an OBJ's triangles turned into distances.
//!
//! A march asks how far the surface is, which triangles do not say, so the file is converted
//! once into a grid of distances ([`crate::mesh::grid`]) and the solid reads the grid. What it
//! costs to draw is then the grid's and never the file's: a scan of a million triangles
//! marches as fast as a cube.
//!
//! **The grid is a sheet**: its slices side by side on one picture of half floats
//! ([`crate::mesh::bake::Sheet`]), since every texture a module binds is two-dimensional. A
//! march reads it through the GPU's own filter, once in each of the two slices beside the
//! point. That filter blends in steps of 1/256 of a texel, too coarse for the difference of two
//! readings that a surface's slant is, and a straight blend bends at every point of the grid,
//! which a light shows as bands. So off the march, within two steps of the surface, it reads
//! the 27 points round it and blends them here by a quadratic B-spline, whose slant has no
//! bends.
//!
//! **Beyond the grid** the distance is that to the nearest point of its box and the one read
//! there, as the two sides of a right angle: the model is inside the box, which is convex, so
//! the way to it turns at least that much.

use super::{SDF, fill, num, out, skin, tint, uniform};
use crate::compile::SOLID_FAR;
use crate::graph::{Node, NodeId};
use crate::mesh::bake::Bake;
use crate::mesh::grid::{COARSEST, FINEST, Fill, Settings};
use crate::nodes::{
    Accepts, Category, CpuDef, CpuNode, Family, Frame, NodeDef, OptionDef, OptionKind, Pixels,
    Region, TickContext,
};
use std::sync::Arc;

/// The port its sheet is published under, which no output is.
const GRID: &str = "grid";

/// The numbers published beside it: its points along each axis, and the space between two.
pub const SIZE: [&str; 3] = ["gridX", "gridY", "gridZ"];
const STEP: &str = "gridStep";

/// The option the file is in, and the controls that say how it is converted, which the import
/// window sets.
pub const FILE: &str = "file";
pub const DETAIL: &str = "detail";
pub const THICKNESS: &str = "thickness";
pub const SMOOTHING: &str = "smoothing";
pub const HOLES: &str = "holes";
/// [`HOLES`]'s value for a model that is its surface alone.
pub const HOLLOW: &str = "hollow";

const READ: &str = "// The sheet's texel at point `at` of a grid of `size` points.
fn sd_model_point(sheet: texture_2d<f32>, size: vec3i, at: vec3i) -> f32 {
    let columns = max(i32(textureDimensions(sheet).x) / size.x, 1);
    let slice = vec2i(at.z % columns, at.z / columns) * size.xy;
    return textureLoad(sheet, slice + at.xy, 0).r;
}
// How far `q` is from the model whose grid of `size` points, `step` apart, is on `sheet`.
fn sd_model(sheet: texture_2d<f32>, smp: sampler, q: vec3f, size: vec3f, step: f32) -> f32 {
    let half = (size - 1.0) * 0.5 * step;
    let c = clamp(q, -half, half);
    let g = clamp((c + half) / step, vec3f(0.0), size - 1.0);
    let lo = min(floor(g.z), size.z - 2.0);
    let texels = vec2f(textureDimensions(sheet));
    // In integers: a GPU may put 7.0 / 7.0 just under 1, and the slice is then off the sheet.
    let columns = max(i32(textureDimensions(sheet).x) / i32(size.x), 1);
    let slices = vec2i(i32(lo), i32(lo) + 1);
    let row = vec2f(slices / columns);
    let column = vec2f(slices % columns);
    let in_slice = g.xy + 0.5;
    let a = textureSampleLevel(sheet, smp, (vec2f(column.x, row.x) * size.xy + in_slice) / texels, 0.0).r;
    let b = textureSampleLevel(sheet, smp, (vec2f(column.y, row.y) * size.xy + in_slice) / texels, 0.0).r;
    var d = mix(a, b, g.z - lo);
    if (!sd_march && abs(d) < 2.0 * step) {
        // A quadratic B-spline over the 27 points round it.
        let n = vec3i(size);
        let middle = round(g);
        let f = g - middle;
        let w = array<vec3f, 3>(0.5 * (0.5 - f) * (0.5 - f), 0.75 - f * f, 0.5 * (0.5 + f) * (0.5 + f));
        d = 0.0;
        for (var i = 0; i < 27; i++) {
            let k = vec3i(i % 3, (i / 3) % 3, i / 9);
            let at = clamp(vec3i(middle) + k - 1, vec3i(0), n - 1);
            d += w[k.x].x * w[k.y].y * w[k.z].z * sd_model_point(sheet, n, at);
        }
    }
    let gap = length(q - c);
    return select(d, length(vec2f(gap, max(d, 0.0))), gap > 0.0);
}";

pub static MODEL: NodeDef = NodeDef {
    slug: "model",
    category: Category::Solid,
    family: Some(Family::Shapes),
    icon: "🫖",
    label: "Model",
    tooltip: "A 3D model as a solid: an STL or an OBJ file, centered and two units along its \
              longest side. Every solid node works on it. Adjust sets how finely it is \
              converted, how thick it is and how smooth; a Smoothing of 0 keeps the thinnest parts.",
    inputs: crate::nodes::solids::shape_inputs![
        num("x", "X", 0.0, -10.0, 10.0, 0.01, "⬓"),
        num("y", "Y", 0.0, -10.0, 10.0, 0.01, "⬓"),
        num("z", "Z", 0.0, -10.0, 10.0, 0.01, "⬓"),
        skin("color", "Color", "#c9c2b4ff"),
    ],
    hidden: &[
        uniform(num(
            DETAIL,
            "Detail",
            96.0,
            COARSEST as f32,
            FINEST as f32,
            1.0,
            "",
        )),
        uniform(num(THICKNESS, "Thickness", 0.0, 0.0, 0.2, 0.001, "⬓")),
        uniform(num(SMOOTHING, "Smoothing", 1.0, 0.0, 12.0, 1.0, "")),
    ],
    // Each converts the model again, which takes seconds: nothing for a knob to sweep.
    unbindable: &[DETAIL, THICKNESS, SMOOTHING],
    outputs: &[out(|node, ctx, _| {
        let sheet = ctx.texture_uniform(node, GRID);
        let [x, y, z] = SIZE.map(|key| ctx.own_uniform(node, key));
        let step = ctx.own_uniform(node, STEP);
        let c = tint(node, ctx, "color");
        let sampler = crate::compile::wgsl::Sampler::MirrorLinear.name();
        fill(
            node,
            ctx,
            &format!(
                "    let size = vec3f({x}, {y}, {z});
    // Nothing is there until the file has been converted.
    if (size.x < 2.0) {{ return vec4f({SOLID_FAR}, vec3f(0.0)); }}
    let d = sd_model({sheet}, {sampler}, p - {pivot}, size, {step});
    return vec4f(d, {c});",
                pivot = super::pivot(&MODEL),
            ),
        )
    })],
    bounds: Some(|n, ctx| {
        let [x, y, z] = SIZE.map(|key| ctx.own_uniform(n, key));
        let step = ctx.own_uniform(n, STEP);
        let half = format!("max(vec3f({x}, {y}, {z}) - 1.0, vec3f(0.0)) * 0.5 * {step}");
        super::shape_bounds(n, ctx, &super::half(&half))
    }),
    wgsl_utils: &[SDF, READ],
    options: crate::nodes::solids::shape_options![
        OptionDef {
            key: FILE,
            label: "File",
            default: "",
            choices: &[],
            kind: OptionKind::Asset,
            accepts: Accepts::MODEL,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: HOLES,
            label: "Holes",
            default: "filled",
            choices: &[("filled", "Filled"), (HOLLOW, "Hollow")],
            kind: OptionKind::Runtime,
            in_region: true,
            ..OptionDef::EMPTY
        },
    ],
    row_headings: crate::nodes::solids::ROW_HEADINGS,
    regions: &[Region::Adjust],
    cpu: Some(CpuDef {
        create: || Box::new(Model::new()),
        integrates: false,
        live: false,
    }),
    ..NodeDef::EMPTY
};

/// How `node`, a [`MODEL`], says its file is converted.
pub fn settings(node: &Node) -> Settings {
    Settings {
        detail: node.number(DETAIL).round() as u32,
        fill: if node.option(HOLES) == HOLLOW {
            Fill::Skin
        } else {
            Fill::Solid
        },
        thickness: node.number(THICKNESS),
        smoothing: node.number(SMOOTHING).round() as u32,
    }
}

/// The numbers a [`MODEL`]'s shader reads `sheet` by, under the ports it reads them at.
pub fn readings(sheet: &crate::mesh::bake::Sheet) -> [(&'static str, f64); 4] {
    let [x, y, z] = sheet.size.map(|n| n as f64);
    [
        (SIZE[0], x),
        (SIZE[1], y),
        (SIZE[2], z),
        (STEP, f64::from(sheet.step)),
    ]
}

struct Model {
    bake: Bake,
    /// Published until there is a sheet, so a sampler always has a texture.
    nothing: Arc<Frame>,
}

impl Model {
    fn new() -> Self {
        Self {
            bake: Bake::default(),
            nothing: Arc::new(Frame {
                width: 1,
                height: 1,
                pixels: Pixels::Half(vec![0; 2]),
            }),
        }
    }
}

impl CpuNode for Model {
    fn reset_in_place(&self) -> bool {
        true
    }

    fn reset(&mut self) {}

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        match ctx.path(id, FILE).zip(ctx.node(id)) {
            Some((file, node)) => self.bake.ask(file, settings(node)),
            None => self.bake.clear(),
        }
        self.bake.poll();
        let sheet = self.bake.sheet();
        let frame = sheet.map_or(&self.nothing, |s| &s.frame);
        ctx.publish_frame(id, GRID, Arc::clone(frame));
        match sheet {
            Some(sheet) => {
                for (key, value) in readings(sheet) {
                    ctx.publish(id, key, value);
                }
            }
            None => {
                for key in SIZE {
                    ctx.publish(id, key, 0.0);
                }
            }
        }
    }

    /// A render holds for the model as it was asked for, and is never drawn from a rough one.
    fn waiting(&self) -> bool {
        self.bake.working()
    }

    fn error(&self) -> Option<String> {
        self.bake.error().map(str::to_owned)
    }

    fn status(&self) -> Option<String> {
        self.bake.working().then(|| "converting".to_owned())
    }

    fn debug(&self) -> Option<String> {
        let sheet = self.bake.sheet()?;
        let [x, y, z] = sheet.size;
        let megabytes = sheet.bytes() as f32 / 1.0e6;
        Some(format!("model {x}x{y}x{z}, {megabytes:.1} MB"))
    }
}
