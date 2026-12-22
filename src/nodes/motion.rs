// SPDX-License-Identifier: AGPL-3.0-or-later

//! Motion: how a picture's brightness moved since last tick, as three number fields.
//!
//! **It measures brightness, not objects.** A picture goes in through an inlet
//! ([`crate::nodes::sim`]) and last tick's brightness is kept in a layer. The change between
//! them is **Amount**, and the way the brightness slope carried it is **Flow X** and **Flow Y**:
//! one-scale Lucas–Kanade. With `It` a cell's change in brightness and `g` the slope of the two
//! pictures' brightness there, a window of cells says that the flow `v` satisfies
//! `(Σ g gᵀ + λ) v = −Σ It g`, and the 2x2 system is solved in place. A window of one cell and
//! no `λ` is `−It · ∇I / |∇I|²`, the flow of a single pixel; the window is what lets an edge's
//! corners and a blob's rim, which each see only the part of the motion across them, agree on
//! the whole. `λ` keeps a flat window, whose system has no solution, from dividing by zero. It is a speed in
//! worldspace units a second on a frame 2 tall with y up: a bright bar sliding right at one
//! unit a second reads Flow X near 1. Where the window holds a single direction of edge, the
//! flow is only the part across it, which is the aperture problem. The linearization holds for
//! a move of about a cell between ticks; a faster move reads slow, and a smaller **Grid**
//! (bigger cells) raises that limit.
//!
//! **Its world is layers on the Grid**, all `Half` pairs: `prev`, last tick's brightness; `raw`
//! and `slope`, each cell's terms of the system; and `flow`, those summed over the **Smooth**
//! window and solved, which is what the outputs sample. A last, `wide`, twice the Grid and
//! never written, is only the size the inlet is drawn at: a cell's brightness reads it at the
//! corner of four texels, which is their mean, so a camera's noise is averaged before it can
//! look like motion.
//!
//! **Threshold** is taken off a cell's change before anything else: a change of less reads as
//! none, and a larger one reads by what is over it, so a quiet camera's grain is silent and a
//! step across the threshold is not a jump. Each tick is one step of the tick's own `dt`, and
//! a tick of no time (paused, a seek) takes none. A camera that delivers 30 pictures a second
//! to a 100 Hz clock gives one tick in three the whole change and the others none; the flow of
//! that tick is the whole change over a tick, so the mean over a camera frame is right and an
//! individual tick is not smooth. The first tick only remembers the picture.
//!
//! Same input frames, same clock, same fields: the kernels use no randomness and no atomics.

use crate::graph::NodeId;
use crate::graph::PortType::{UniformNumber, VaryingColor, VaryingNumber};
use crate::nodes::sim::{Domain, Inlet, InletReads, Kernel, Layer, Pass, Simulation, Texel};
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, FrameOf, InputDef, NodeDef, OptionDef, OptionKind,
    OutputDef, OutputKind, TickContext,
};

/// The picture, drawn at twice the Grid.
pub static INLETS: [Inlet; 1] = [Inlet {
    name: "picture",
    layer: "wide",
    reads: InletReads::Color("picture"),
}];

/// One of the outputs: the `flow` layer it is published as, sampled at the point, the world
/// spanning the frame's height and centered across.
fn sampled(
    node: NodeId,
    ctx: &mut crate::compile::CompileContext,
    key: &'static str,
    swizzle: &str,
) -> String {
    let tex = ctx.texture_uniform(node, key);
    let sampler = ctx.sampler(node, key);
    format!(
        "    let size = vec2f(textureDimensions({tex}));
    let st = vec2f(uv.x * size.y / size.x, uv.y) * 0.5 + 0.5;
    return textureSampleLevel({tex}, {sampler}, st, 0.0){swizzle};"
    )
}

pub static DEF: NodeDef = NodeDef {
    slug: "motion",
    category: Category::Generate,
    icon: "🏃",
    label: "Motion",
    tooltip: "How a picture's brightness moved since last tick, as three number fields: Amount \
              is how much it changed, Flow X and Flow Y which way the brightness slope \
              carried it, in units a second. It measures brightness, not objects: a light \
              dimming reads as motion, and a flat patch moving reads only at its rim. \
              Sensitivity scales all three, Smooth is how many cells round a cell it averages \
              over, and a change under Threshold reads as none, to quiet a camera's grain. \
              Cabled into a Fluid's Push, a camera stirs it.",
    inputs: &[
        InputDef {
            key: "picture",
            label: "Picture",
            ty: VaryingColor,
            control: Control::color("#00000000"),
        },
        InputDef {
            key: "gain",
            label: "Sensitivity",
            ty: UniformNumber,
            control: Control::num(1.0, 0.0, 10.0, 0.05, "x"),
        },
        InputDef {
            key: "reach",
            label: "Smooth",
            ty: UniformNumber,
            control: Control::num(2.0, 0.0, 8.0, 1.0, "cells"),
        },
        InputDef {
            key: "cut",
            label: "Threshold",
            ty: UniformNumber,
            control: Control::num(0.03, 0.0, 0.5, 0.005, ""),
        },
    ],
    outputs: &[
        OutputDef {
            key: "amount",
            label: "Amount",
            ty: VaryingNumber,
            kind: OutputKind::Texture,
            wgsl: |node, ctx, _func| sampled(node, ctx, "amount", ".z"),
            frame: Some(FrameOf::Texture("amount")),
            range: Some("[0, ∞)"),
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "flowx",
            label: "Flow X",
            ty: VaryingNumber,
            kind: OutputKind::Texture,
            wgsl: |node, ctx, _func| sampled(node, ctx, "flowx", ".x"),
            frame: Some(FrameOf::Texture("flowx")),
            range: Some("units/s"),
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "flowy",
            label: "Flow Y",
            ty: VaryingNumber,
            kind: OutputKind::Texture,
            wgsl: |node, ctx, _func| sampled(node, ctx, "flowy", ".y"),
            frame: Some(FrameOf::Texture("flowy")),
            range: Some("units/s"),
            ..OutputDef::EMPTY
        },
    ],
    options: &[OptionDef {
        key: "grid",
        label: "Grid",
        default: "48",
        choices: &[
            ("36", "36"),
            ("48", "48"),
            ("72", "72"),
            ("96", "96"),
            ("128", "128"),
        ],
        // Read by `tick`, which publishes the layers at the new size.
        kind: OptionKind::Runtime,
        ..OptionDef::EMPTY
    }],
    inlets: &INLETS,
    cpu: Some(CpuDef {
        create: || Box::new(Motion::default()),
        integrates: true,
        live: false,
    }),
    ..NodeDef::EMPTY
};

/// The numbers every kernel reads beyond the pass's own, in the order the renderer lays them
/// into its uniform struct.
pub const PARAMS: [&str; 4] = ["u_dt", "u_gain", "u_cut", "u_reach"];

/// The most cells out from a cell the Smooth window reaches.
pub const MOST_REACH: f32 = 8.0;

/// What every kernel shares: a cell's brightness in the picture and before it, clamped at the
/// frame's edge.
pub const COMMON_WGSL: &str = "
const MOTION_FASTEST: f32 = 16.0;

fn motion_cell(c: vec2i) -> vec2i {
    return clamp(c, vec2i(0), vec2i(u.u_size - 1, u.u_height - 1));
}

// The picture's brightness at cell `c`: the mean of the four texels of `wide` round the cell's
// center, premultiplied.
fn motion_now(c: vec2i) -> f32 {
    let st = (vec2f(motion_cell(c)) + 0.5) / vec2f(f32(u.u_size), f32(u.u_height));
    let rgb = textureSampleLevel(inlet_picture, sim_clamp, st, 0.0).rgb;
    return dot(rgb, vec3f(0.2126, 0.7152, 0.0722));
}

fn motion_before(c: vec2i) -> f32 {
    return textureLoad(prev, motion_cell(c), 0).x;
}
";

/// Each cell's change since last tick less the threshold, and the slope of the two pictures
/// round it: `raw` gets the change times the slope, negated, and the change itself, `slope` the
/// slope's outer product with itself.
pub static MEASURE: Kernel = Kernel {
    name: "measure",
    over: Domain::Cells,
    layer: "flow",
    wgsl_common: COMMON_WGSL,
    wgsl: "
fn run_cell(c: vec2i) {
    let change = motion_now(c) - motion_before(c);
    let it = sign(change) * max(abs(change) - u.u_cut, 0.0);
    let ex = vec2i(1, 0);
    let ey = vec2i(0, 1);
    let k = f32(u.u_height) * 0.25;
    let gx = (motion_now(c + ex) + motion_before(c + ex) - motion_now(c - ex) - motion_before(c - ex)) * 0.5 * k;
    let gy = (motion_now(c + ey) + motion_before(c + ey) - motion_now(c - ey) - motion_before(c - ey)) * 0.5 * k;
    textureStore(raw_next, c, vec4f(-it * gx, -it * gy, abs(it), 1.0));
    textureStore(slope_next, c, vec4f(gx * gx, gx * gy, gy * gy, 1.0));
}
",
    flips: &["raw", "slope"],
};

/// `raw` and `slope` summed over the window and the 2x2 system they make solved, with a
/// little added to its diagonal: the flow in units a second and the change, into `flow`.
pub static SMOOTH: Kernel = Kernel {
    name: "smooth",
    over: Domain::Cells,
    layer: "flow",
    wgsl_common: COMMON_WGSL,
    wgsl: "
fn run_cell(c: vec2i) {
    let r = clamp(i32(round(u.u_reach)), 0, 8);
    var b = vec3f(0.0);
    var a = vec3f(0.0);
    for (var dy = -r; dy <= r; dy++) {
        for (var dx = -r; dx <= r; dx++) {
            let at = motion_cell(c + vec2i(dx, dy));
            b += textureLoad(raw, at, 0).xyz;
            a += textureLoad(slope, at, 0).xyz;
        }
    }
    let n = f32((2 * r + 1) * (2 * r + 1));
    let lambda = 0.05 * n;
    let axx = a.x + lambda;
    let ayy = a.z + lambda;
    let det = axx * ayy - a.y * a.y;
    let moved = vec2f(ayy * b.x - a.y * b.y, axx * b.y - a.y * b.x) / det;
    let v = clamp(moved * u.u_gain / max(u.u_dt, 1e-6), vec2f(-MOTION_FASTEST), vec2f(MOTION_FASTEST));
    textureStore(flow_next, c, vec4f(v, b.z / n * u.u_gain, 1.0));
}
",
    flips: &["flow"],
};

/// The picture's brightness kept for the next tick.
pub static KEEP: Kernel = Kernel {
    name: "keep",
    over: Domain::Cells,
    layer: "flow",
    wgsl_common: COMMON_WGSL,
    wgsl: "
fn run_cell(c: vec2i) {
    textureStore(prev_next, c, vec4f(motion_now(c), 0.0, 0.0, 1.0));
}
",
    flips: &["prev"],
};

/// Every kernel, for the test that compiles them all.
pub static KERNELS: [&Kernel; 3] = [&MEASURE, &SMOOTH, &KEEP];

/// The world's layers: the brightness before, the raw terms, the slope's products and the
/// flow on `grid`, and the picture's size at twice it.
pub fn layers(grid: (u32, u32)) -> [Layer; 5] {
    [
        Layer::pair("flow", Texel::Half, grid),
        Layer::pair("raw", Texel::Half, grid),
        Layer::pair("slope", Texel::Half, grid),
        Layer::pair("prev", Texel::Half, grid),
        Layer::pair("wide", Texel::Half, (grid.0 * 2, grid.1 * 2)),
    ]
}

/// Which layer each output samples; the first is the port the world is published under.
pub const PORTS: [(&str, &str); 3] = [("amount", "flow"), ("flowx", "flow"), ("flowy", "flow")];

/// Everything one tick read, so a tick's plan is a function of it and of the state alone.
#[derive(Debug, Clone, Copy)]
pub struct Reading {
    /// Cells on the short side of the grid.
    pub grid: u32,
    pub dt: f32,
    pub gain: f32,
    pub cut: f32,
    pub reach: f32,
}

impl Default for Reading {
    /// The node's defaults, a hundredth of a second.
    fn default() -> Self {
        Self {
            grid: 48,
            dt: 0.01,
            gain: 1.0,
            cut: 0.03,
            reach: 2.0,
        }
    }
}

/// The CPU half: whether the picture has been remembered once.
#[derive(Default)]
pub struct Motion {
    born: bool,
}

impl Motion {
    /// This tick of the world: the first tick remembers the picture, a tick of no time takes no
    /// step, and any other measures, smooths and remembers.
    pub fn plan(&mut self, r: &Reading) -> Simulation {
        let mut passes = Vec::new();
        if !self.born {
            self.born = true;
            passes.push(Pass::of(&KEEP).keep());
        } else if r.dt > 0.0 {
            passes.push(Pass::of(&MEASURE));
            passes.push(Pass::of(&SMOOTH));
            passes.push(Pass::of(&KEEP));
        }
        let finite = |x: f32, or: f32| if x.is_finite() { x } else { or };
        Simulation {
            layers: layers(crate::nodes::sim::grid(r.grid)).to_vec(),
            ports: PORTS.to_vec(),
            inlets: &INLETS,
            rows_up: true,
            agents: 0,
            params: PARAMS
                .into_iter()
                .zip([
                    r.dt.max(0.0),
                    finite(r.gain, 1.0).max(0.0),
                    finite(r.cut, 0.0).max(0.0),
                    finite(r.reach, 0.0).clamp(0.0, MOST_REACH),
                ])
                .collect(),
            table: Vec::new(),
            passes,
            steps: 0,
        }
    }
}

impl CpuNode for Motion {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let reading = Reading {
            grid: ctx.option(id, "grid").parse().unwrap_or(48),
            dt: ctx.dt,
            gain: ctx.input(id, "gain") as f32,
            cut: ctx.input(id, "cut") as f32,
            reach: ctx.input(id, "reach") as f32,
        };
        let sim = self.plan(&reading);
        ctx.publish_sim(id, "amount", sim);
    }

    fn debug(&self) -> Option<String> {
        Some("motion, on the GPU".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(sim: &Simulation, kernel: &Kernel) -> usize {
        sim.passes
            .iter()
            .filter(|p| std::ptr::eq(p.kernel, kernel))
            .count()
    }

    /// The first tick only remembers the picture; after it every tick of time measures,
    /// smooths and remembers, and a tick of none leaves the world where it is.
    #[test]
    fn the_first_tick_remembers_and_a_still_clock_does_not_step() {
        let mut motion = Motion::default();
        let first = motion.plan(&Reading::default());
        assert_eq!(count(&first, &KEEP), 1);
        assert_eq!(count(&first, &MEASURE), 0);
        let next = motion.plan(&Reading::default());
        assert_eq!(
            (
                count(&next, &MEASURE),
                count(&next, &SMOOTH),
                count(&next, &KEEP)
            ),
            (1, 1, 1)
        );
        let none = motion.plan(&Reading {
            dt: 0.0,
            ..Reading::default()
        });
        assert!(none.passes.is_empty(), "no time, no step");
    }

    /// The same readings are the same passes.
    #[test]
    fn the_same_clock_makes_the_same_passes() {
        let dts = [0.016, 0.0, 0.1, 0.004];
        let run = || {
            let mut motion = Motion::default();
            dts.iter()
                .map(|dt| {
                    motion.plan(&Reading {
                        dt: *dt,
                        ..Reading::default()
                    })
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(run(), run());
    }

    /// The picture is drawn at twice the grid, in the frame's shape.
    #[test]
    fn the_picture_is_drawn_at_twice_the_grid() {
        let sim = Motion::default().plan(&Reading::default());
        let (w, h) = sim.size_of("flow");
        assert_eq!(h, 48);
        assert_eq!(sim.size_of("wide"), (w * 2, h * 2));
        assert_eq!(sim.size_of("prev"), (w, h));
    }

    /// Each kernel defines what its domain calls and runs over a layer the world has.
    #[test]
    fn every_kernel_runs_over_a_layer_it_has() {
        let names: Vec<&str> = layers((1, 1)).iter().map(|l| l.name).collect();
        for kernel in KERNELS {
            assert!(
                kernel.wgsl.contains("fn run_cell(c: vec2i)"),
                "{}",
                kernel.name
            );
            assert!(names.contains(&kernel.layer), "{}", kernel.name);
            for flip in kernel.flips {
                assert!(names.contains(flip), "{} flips {flip}", kernel.name);
            }
        }
    }
}
