// SPDX-License-Identifier: AGPL-3.0-or-later

//! A fluid: Stam's stable fluids with vorticity confinement, stepped on the GPU, pushed and
//! dyed by whatever is cabled into it.
//!
//! The solver is Plume's — the single-page toy this node ports, after Pavel Dobryakov's WebGL
//! fluid — pass for pass: curl, vorticity confinement (**Swirl**) with the buoyancy (**Rise**)
//! added in the same pass, divergence with closed walls, pressure by
//! **Accuracy** Jacobi iterations starting from 0.8 of the last step's, the gradient
//! subtracted, then the motion and the dye each carried back along the motion and faded. Its
//! constants are Plume's, in worldspace units: a speed is units a second on a frame 2 tall, so
//! Plume's cells a second become units by the grid's height, and its buoyancy of `k` cells a
//! second squared per density on a 128-cell grid is `k / 64` units here; Swirl confines at
//! half Plume's strength ([`SWIRL`]). Two more things differ,
//! each argued in `docs/decisions.md`: the step is fixed, `1 / (Rate × 30)` of a second, owed
//! to the one clock's `dt` with the fraction carried, so the same pushes on the same ticks make
//! the same fluid live or rendered; and at a wall the edge cells' motion across it is stopped
//! after it is carried, so the dye the motion carries next stays in the frame.
//!
//! **Its world is four layers** ([`crate::nodes::sim`]): `motion` (the velocity in red and
//! green) and `scratch` (the curl in red, the divergence in green), both `Half` pairs on the
//! **Grid**; `pressure`, a `Float` pair on the same grid; and `dye`, a `Half` pair, premultiplied,
//! on the finer **Detail**. Grids are counted on the short side in the frame's own shape, so a
//! cell is square on screen. Its four outputs sample them directly: **Dye**, HDR; **Flow X**
//! and **Flow Y**, the velocity; **Curl**, the signed spin in radians a second.
//!
//! **What pushes it and what dyes it are fields**, Push X, Push Y and Dye, read through two
//! inlets — the push on the grid, the dye at the detail — drawn once a tick from whatever is
//! cabled in, Stroke's capsules, a camera's motion, a knob for a wind. Each is added every
//! second: the push to the motion in units a second squared, the dye to the dye, its alpha the
//! density, capped at 6 as Plume caps it. The dye is added by each step, and **the push once a
//! tick, for the tick's own `dt`** ([`PUSH`]), whether or not a step falls in it: a push held
//! for a single tick, a Stroke's burst, moves the fluid by the same amount at any tick rate,
//! where one read by the steps alone is missed by every tick that owes none. A world with inlets steps after every Output, so
//! its outputs are the world the tick before left, as an Output's `frame` is, and its own Dye
//! may go through any picture nodes and back into its Dye input.
//!
//! **Edges** are Plume's closed walls, where the divergence reflects the motion at the edge
//! and a back-trace is held inside, or **Wrap**, where every read goes round and the fluid
//! tiles: what leaves one side enters the other, and its outputs are read through the
//! repeating sampler so a picture of it tiles with it.
//!
//! **Clear** is Plume's: not a cut but 0.6 s of a fast fade, fourteen more a second on the
//! dye and ten more on the motion, falling to nothing.

use crate::compile::wgsl::Sampler;
use crate::graph::NodeId;
use crate::graph::PortType::{Action, UniformNumber, VaryingColor, VaryingNumber};
use crate::nodes::sim::{Domain, Inlet, InletReads, Kernel, Layer, Pass, Simulation, Texel};
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, FrameOf, Gate, InputDef, NodeDef, OptionDef, OptionKind,
    OutputDef, OutputKind, Region, TickContext,
};

/// What its push and its dye inputs are drawn into: the push on the grid, the dye at the
/// detail.
pub static INLETS: [Inlet; 2] = [
    Inlet {
        name: "push",
        layer: "motion",
        reads: InletReads::Numbers(&["pushx", "pushy"]),
    },
    Inlet {
        name: "dye",
        layer: "dye",
        reads: InletReads::Color("dyeIn"),
    },
];

/// One of the four outputs: its layer sampled at the point, the world spanning the frame's
/// height and centered across, read through the repeating sampler where the edges wrap.
fn sampled(
    node: NodeId,
    ctx: &mut crate::compile::CompileContext,
    key: &'static str,
    swizzle: &str,
) -> String {
    let tex = ctx.texture_uniform(node, key);
    let sampler = if ctx.option(node, "edges") == "wrap" {
        Sampler::RepeatLinear.name().to_string()
    } else {
        ctx.sampler(node, key)
    };
    format!(
        "    let size = vec2f(textureDimensions({tex}));
    let st = vec2f(uv.x * size.y / size.x, uv.y) * 0.5 + 0.5;
    return textureSampleLevel({tex}, {sampler}, st, 0.0){swizzle};"
    )
}

pub static DEF: NodeDef = NodeDef {
    slug: "fluid",
    category: Category::Generate,
    icon: "🌊",
    label: "Fluid",
    tooltip: "A fluid you push and dye. Push X and Push Y are added to its motion every \
              second and Dye to its color, wherever they are not zero: cable a Stroke in to \
              stir it, or a knob for a wind. Swirl keeps eddies spinning, the fades are how \
              fast the color and the motion die, and Rise lifts dense dye like smoke. Dye is \
              the color, Flow X and Flow Y the motion and Curl the spin, each a picture of last \
              tick's fluid.",
    inputs: &[
        InputDef {
            key: "pushx",
            label: "Push X",
            ty: VaryingNumber,
            control: Control::num(0.0, -5.0, 5.0, 0.01, ""),
        },
        InputDef {
            key: "pushy",
            label: "Push Y",
            ty: VaryingNumber,
            control: Control::num(0.0, -5.0, 5.0, 0.01, ""),
        },
        InputDef {
            key: "dyeIn",
            label: "Dye",
            ty: VaryingColor,
            control: Control::color("#00000000"),
        },
        InputDef {
            key: "swirl",
            label: "Swirl",
            ty: UniformNumber,
            control: Control::num(18.0, 0.0, 50.0, 0.5, ""),
        },
        InputDef {
            key: "dyeFade",
            label: "Dye Fade",
            ty: UniformNumber,
            control: Control::num(0.55, 0.0, 10.0, 0.01, "/s"),
        },
        InputDef {
            key: "motionFade",
            label: "Motion Fade",
            ty: UniformNumber,
            control: Control::num(0.22, 0.0, 5.0, 0.01, "/s"),
        },
        InputDef {
            key: "rise",
            label: "Rise",
            ty: UniformNumber,
            control: Control::num(0.0, -200.0, 200.0, 1.0, ""),
        },
        InputDef {
            key: "rate",
            label: "Rate",
            ty: UniformNumber,
            control: Control::num(2.0, 1.0, 8.0, 1.0, "×30/s"),
        },
        InputDef {
            key: "clear",
            label: "Clear",
            ty: Action,
            control: Control::Press,
        },
    ],
    outputs: &[
        OutputDef {
            key: "dye",
            label: "Dye",
            ty: VaryingColor,
            kind: OutputKind::Texture,
            wgsl: |node, ctx, _func| sampled(node, ctx, "dye", ""),
            frame: Some(FrameOf::Texture("dye")),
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
        OutputDef {
            key: "curl",
            label: "Curl",
            ty: VaryingNumber,
            kind: OutputKind::Texture,
            wgsl: |node, ctx, _func| sampled(node, ctx, "curl", ".x"),
            frame: Some(FrameOf::Texture("curl")),
            range: Some("1/s"),
            ..OutputDef::EMPTY
        },
    ],
    options: &[
        OptionDef {
            key: "grid",
            label: "Grid",
            default: "128",
            choices: &[
                ("72", "72"),
                ("96", "96"),
                ("128", "128"),
                ("160", "160"),
                ("256", "256"),
            ],
            // Read by `tick`, which publishes the motion's layers at the new size.
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "detail",
            label: "Detail",
            default: "1024",
            choices: &[
                ("512", "512"),
                ("720", "720"),
                ("1024", "1024"),
                ("1280", "1280"),
            ],
            // Read by `tick`, which publishes the dye's layer at the new size.
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "accuracy",
            label: "Accuracy",
            default: "20",
            choices: &[("12", "12"), ("16", "16"), ("20", "20"), ("24", "24")],
            // Read by `tick`: how many pressure passes each step runs.
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "edges",
            label: "Edges",
            default: "wall",
            choices: &[("wall", "Wall"), ("wrap", "Wrap")],
            // `Code`: the outputs read through the repeating sampler where the edges wrap.
            // The tick reads it too, and hands the kernels a number.
            kind: OptionKind::Code,
            ..OptionDef::EMPTY
        },
        crate::nodes::SHOW_PREVIEW,
    ],
    width: Some(216.0),
    regions: &[Region::Preview("dye")],
    inlets: &INLETS,
    cpu: Some(CpuDef {
        create: || Box::new(Fluid::new()),
        integrates: true,
        live: false,
    }),
    ..NodeDef::EMPTY
};

/// Steps a second for each unit of Rate: the other simulations' thirtieths.
const HZ: f64 = 30.0;

/// The most steps one tick pays: a whole second of the fastest Rate, which is a render's
/// longest frame, an Output's FPS going down to 1. A live tick's `dt` is held to
/// `transport::MAX_DT`, a tenth of a second, so it never owes more than a tenth of this.
const MAX_STEPS_PER_TICK: u64 = 240;

/// How much of the last step's pressure the next starts from: Plume's.
const WARM: f32 = 0.8;

/// What Swirl's number is multiplied by in the confinement: half Plume's. At the default Rate
/// a step is a sixtieth, which smooths the motion half as often as the hundred-and-twentieths
/// the looks were made at, and half the confinement keeps their eddies the size they were.
pub const SWIRL: f32 = 0.5;

/// Plume's Clear: how long its fast fade lasts, and how much faster it fades the dye and the
/// motion at its start, a second.
const CLEAR_SECONDS: f32 = 0.6;
const CLEAR_DYE: f32 = 14.0;
const CLEAR_MOTION: f32 = 10.0;

/// The numbers every kernel reads beyond the pass's own, in the order the renderer lays them
/// into its uniform struct.
pub const PARAMS: [&str; 4] = ["u_dt", "u_swirl", "u_rise", "u_wrap"];

/// What every kernel shares: a neighbor held at the wall or wrapped round, a texel read and a
/// point sampled the same way, a cell's place in the frame, and how far a velocity carries a
/// point in one step.
pub const COMMON_WGSL: &str = "
const FLUID_FASTEST: f32 = 20.0;
const FLUID_CAP: f32 = 6.0;

// The cell `c` on a layer `size` cells: wrapped round where the edges wrap, held at the wall
// where they do not.
fn fluid_cell(c: vec2i, size: vec2i) -> vec2i {
    if (u.u_wrap > 0.5) {
        return ((c % size) + size) % size;
    }
    return clamp(c, vec2i(0), size - vec2i(1));
}

fn fluid_load(t: texture_2d<f32>, c: vec2i) -> vec4f {
    return textureLoad(t, fluid_cell(c, vec2i(textureDimensions(t))), 0);
}

fn fluid_sample(t: texture_2d<f32>, st: vec2f) -> vec4f {
    if (u.u_wrap > 0.5) {
        return textureSampleLevel(t, sim_repeat, st, 0.0);
    }
    return textureSampleLevel(t, sim_clamp, st, 0.0);
}

fn fluid_pressure(c: vec2i) -> f32 {
    return textureLoad(pressure, fluid_cell(c, vec2i(textureDimensions(pressure)))).r;
}

// The center of the pass's cell `c`, from 0 to 1 across the layer.
fn fluid_st(c: vec2i) -> vec2f {
    return (vec2f(c) + 0.5) / vec2f(f32(u.u_size), f32(u.u_height));
}

// How far across the layer velocity `v`, in units a second on a frame 2 tall, carries a point
// in one step.
fn fluid_travel(v: vec2f) -> vec2f {
    let aspect = f32(u.u_size) / f32(u.u_height);
    return u.u_dt * v * vec2f(0.5 / aspect, 0.5);
}
";

/// The curl of the motion, a radian a second, into `scratch`'s red; its green, the divergence,
/// carried.
pub static CURL: Kernel = Kernel {
    name: "curl",
    over: Domain::Cells,
    layer: "motion",
    wgsl_common: COMMON_WGSL,
    wgsl: "
fn run_cell(c: vec2i) {
    let l = fluid_load(motion, c - vec2i(1, 0)).y;
    let r = fluid_load(motion, c + vec2i(1, 0)).y;
    let t = fluid_load(motion, c + vec2i(0, 1)).x;
    let b = fluid_load(motion, c - vec2i(0, 1)).x;
    let curl = 0.5 * (r - l - t + b) * f32(u.u_height) * 0.5;
    textureStore(scratch_next, c, vec4f(curl, textureLoad(scratch, c, 0).y, 0.0, 1.0));
}
",
    flips: &["scratch"],
};

/// The push the inlet holds added to the motion for the pass's argument, in seconds: a tick's
/// own `dt`, once a tick.
pub static PUSH: Kernel = Kernel {
    name: "push",
    over: Domain::Cells,
    layer: "motion",
    wgsl_common: COMMON_WGSL,
    wgsl: "
fn run_cell(c: vec2i) {
    let push = textureSampleLevel(inlet_push, sim_clamp, fluid_st(c), 0.0).xy;
    let v = textureLoad(motion, c, 0).xy + push * u.u_arg;
    textureStore(motion_next, c, vec4f(clamp(v, vec2f(-FLUID_FASTEST), vec2f(FLUID_FASTEST)), 0.0, 1.0));
}
",
    flips: &["motion"],
};

/// The forces of one step: vorticity confinement toward the eddies' cores at Swirl, and dense
/// dye lifted at Rise.
pub static FORCE: Kernel = Kernel {
    name: "force",
    over: Domain::Cells,
    layer: "motion",
    wgsl_common: COMMON_WGSL,
    wgsl: "
fn run_cell(c: vec2i) {
    let l = abs(fluid_load(scratch, c - vec2i(1, 0)).x);
    let r = abs(fluid_load(scratch, c + vec2i(1, 0)).x);
    let t = abs(fluid_load(scratch, c + vec2i(0, 1)).x);
    let b = abs(fluid_load(scratch, c - vec2i(0, 1)).x);
    var f = 0.5 * vec2f(t - b, r - l);
    f = f / (length(f) + 1e-4);
    f = f * u.u_swirl * textureLoad(scratch, c, 0).x * vec2f(1.0, -1.0) * (2.0 / f32(u.u_height));
    let st = fluid_st(c);
    let density = min(fluid_sample(dye, st).a, 2.0);
    let lift = vec2f(0.0, u.u_rise / 64.0 * density);
    let v = textureLoad(motion, c, 0).xy + (f + lift) * u.u_dt;
    textureStore(motion_next, c, vec4f(clamp(v, vec2f(-FLUID_FASTEST), vec2f(FLUID_FASTEST)), 0.0, 1.0));
}
",
    flips: &["motion"],
};

/// The motion's divergence into `scratch`'s green, the curl carried. At a wall the cell past
/// the edge moves as this one does, mirrored, so nothing flows through it.
pub static DIVERGE: Kernel = Kernel {
    name: "diverge",
    over: Domain::Cells,
    layer: "motion",
    wgsl_common: COMMON_WGSL,
    wgsl: "
fn run_cell(c: vec2i) {
    let here = textureLoad(motion, c, 0).xy;
    var l = fluid_load(motion, c - vec2i(1, 0)).x;
    var r = fluid_load(motion, c + vec2i(1, 0)).x;
    var t = fluid_load(motion, c + vec2i(0, 1)).y;
    var b = fluid_load(motion, c - vec2i(0, 1)).y;
    if (u.u_wrap < 0.5) {
        if (c.x == 0) {
            l = -here.x;
        }
        if (c.x == u.u_size - 1) {
            r = -here.x;
        }
        if (c.y == u.u_height - 1) {
            t = -here.y;
        }
        if (c.y == 0) {
            b = -here.y;
        }
    }
    let div = 0.5 * (r - l + t - b);
    textureStore(scratch_next, c, vec4f(textureLoad(scratch, c, 0).x, div, 0.0, 1.0));
}
",
    flips: &["scratch"],
};

/// One Jacobi iteration of the pressure, its neighbors scaled by the pass's argument: Plume's
/// 0.8 of the last step's on the first, then whole.
pub static JACOBI: Kernel = Kernel {
    name: "jacobi",
    over: Domain::Cells,
    layer: "pressure",
    wgsl_common: COMMON_WGSL,
    wgsl: "
fn run_cell(c: vec2i) {
    let around = fluid_pressure(c - vec2i(1, 0)) + fluid_pressure(c + vec2i(1, 0))
        + fluid_pressure(c + vec2i(0, 1)) + fluid_pressure(c - vec2i(0, 1));
    let div = textureLoad(scratch, c, 0).y;
    textureStore(pressure_next, c, vec4f((around * u.u_arg - div) * 0.25));
}
",
    flips: &["pressure"],
};

/// The pressure's gradient taken from the motion: Plume's whole difference.
pub static GRADIENT: Kernel = Kernel {
    name: "gradient",
    over: Domain::Cells,
    layer: "motion",
    wgsl_common: COMMON_WGSL,
    wgsl: "
fn run_cell(c: vec2i) {
    let l = fluid_pressure(c - vec2i(1, 0));
    let r = fluid_pressure(c + vec2i(1, 0));
    let t = fluid_pressure(c + vec2i(0, 1));
    let b = fluid_pressure(c - vec2i(0, 1));
    let v = textureLoad(motion, c, 0).xy - vec2f(r - l, t - b);
    textureStore(motion_next, c, vec4f(v, 0.0, 1.0));
}
",
    flips: &["motion"],
};

/// The motion carried along itself, faded by the pass's argument a second; at a wall, the
/// edge cells' motion across it is stopped, so what is carried next does not cross it.
pub static CARRY_MOTION: Kernel = Kernel {
    name: "carry motion",
    over: Domain::Cells,
    layer: "motion",
    wgsl_common: COMMON_WGSL,
    wgsl: "
fn run_cell(c: vec2i) {
    let st = fluid_st(c);
    let back = st - fluid_travel(textureLoad(motion, c, 0).xy);
    var v = fluid_sample(motion, back).xy / (1.0 + u.u_arg * u.u_dt);
    if (u.u_wrap < 0.5) {
        if ((c.x == 0 && v.x < 0.0) || (c.x == u.u_size - 1 && v.x > 0.0)) {
            v.x = 0.0;
        }
        if ((c.y == 0 && v.y < 0.0) || (c.y == u.u_height - 1 && v.y > 0.0)) {
            v.y = 0.0;
        }
    }
    textureStore(motion_next, c, vec4f(v, 0.0, 1.0));
}
",
    flips: &["motion"],
};

/// The dye carried along the motion, faded by the pass's argument a second, with what the dye
/// inlet holds added and the density capped.
pub static CARRY_DYE: Kernel = Kernel {
    name: "carry dye",
    over: Domain::Cells,
    layer: "dye",
    wgsl_common: COMMON_WGSL,
    wgsl: "
fn run_cell(c: vec2i) {
    let st = fluid_st(c);
    let back = st - fluid_travel(fluid_sample(motion, st).xy);
    var d = fluid_sample(dye, back) / (1.0 + u.u_arg * u.u_dt);
    d = max(d + textureSampleLevel(inlet_dye, sim_clamp, st, 0.0) * u.u_dt, vec4f(0.0));
    if (d.a > FLUID_CAP) {
        d = d * (FLUID_CAP / d.a);
    }
    textureStore(dye_next, c, d);
}
",
    flips: &["dye"],
};

/// A world's first moment on the grid: still, no curl, no pressure.
pub static STILL: Kernel = Kernel {
    name: "still",
    over: Domain::Cells,
    layer: "motion",
    wgsl_common: COMMON_WGSL,
    wgsl: "
fn run_cell(c: vec2i) {
    textureStore(motion_next, c, vec4f(0.0));
    textureStore(scratch_next, c, vec4f(0.0));
    textureStore(pressure, c, vec4f(0.0));
    textureStore(pressure_next, c, vec4f(0.0));
}
",
    flips: &["motion", "scratch"],
};

/// A world's first moment in the dye: none.
pub static CLEAN: Kernel = Kernel {
    name: "clean",
    over: Domain::Cells,
    layer: "dye",
    wgsl_common: COMMON_WGSL,
    wgsl: "
fn run_cell(c: vec2i) {
    textureStore(dye_next, c, vec4f(0.0));
}
",
    flips: &["dye"],
};

/// Every kernel, for the test that compiles them all.
pub static KERNELS: [&Kernel; 10] = [
    &PUSH,
    &CURL,
    &FORCE,
    &DIVERGE,
    &JACOBI,
    &GRADIENT,
    &CARRY_MOTION,
    &CARRY_DYE,
    &STILL,
    &CLEAN,
];

/// The world's layers: the motion, its curl and divergence, and the pressure on `grid`, and
/// the dye on `detail`.
pub fn layers(grid: (u32, u32), detail: (u32, u32)) -> [Layer; 4] {
    [
        Layer::pair("motion", Texel::Half, grid),
        Layer::pair("scratch", Texel::Half, grid),
        Layer::pair("pressure", Texel::Float, grid),
        Layer::pair("dye", Texel::Half, detail),
    ]
}

/// Which layer each output samples.
pub const PORTS: [(&str, &str); 4] = [
    ("dye", "dye"),
    ("flowx", "motion"),
    ("flowy", "motion"),
    ("curl", "scratch"),
];

/// Everything one tick read, so a tick's plan is a function of it and of the state alone.
#[derive(Debug, Clone, Copy)]
pub struct Reading {
    /// Cells on the short side of the grid and the dye.
    pub grid: u32,
    pub detail: u32,
    /// Pressure passes a step.
    pub accuracy: u32,
    pub wrap: bool,
    pub clear: bool,
    pub dt: f32,
    /// Steps per thirtieth of a second.
    pub rate: f32,
    pub swirl: f32,
    pub dye_fade: f32,
    pub motion_fade: f32,
    pub rise: f32,
}

impl Default for Reading {
    /// The node's defaults, a hundredth of a second.
    fn default() -> Self {
        Self {
            grid: 128,
            detail: 1024,
            accuracy: 20,
            wrap: false,
            clear: false,
            dt: 0.01,
            rate: 2.0,
            swirl: 18.0,
            dye_fade: 0.55,
            motion_fade: 0.22,
            rise: 0.0,
        }
    }
}

/// The fluid's CPU half: what the clock owes it, Clear's fade, and whether it is born.
pub struct Fluid {
    born: bool,
    /// The fraction of a step the clock has paid for and the fluid has not taken.
    owed: f64,
    steps: u64,
    /// Steps a second, as the last tick asked, for the Status box.
    rate: f64,
    /// Where Clear's fast fade is, from 1 on the press to 0.
    clearing: f32,
    clear: Gate,
}

impl Default for Fluid {
    fn default() -> Self {
        Self::new()
    }
}

impl Fluid {
    pub fn new() -> Self {
        Self {
            born: false,
            owed: 0.0,
            steps: 0,
            rate: 0.0,
            clearing: 0.0,
            clear: Gate::default(),
        }
    }

    /// This tick of the fluid: its layers, a birth where it is new, the push for as long as the
    /// tick was, and the steps the clock paid for.
    pub fn plan(&mut self, r: &Reading) -> Simulation {
        let mut passes = Vec::new();
        if !self.born {
            self.born = true;
            passes.push(Pass::of(&STILL).keep());
            passes.push(Pass::of(&CLEAN).keep());
        }
        if r.clear {
            self.clearing = 1.0;
        }
        let per = if r.rate.is_finite() {
            f64::from(r.rate.round().clamp(1.0, 8.0))
        } else {
            1.0
        };
        self.rate = per * HZ;
        self.owed += f64::from(r.dt.max(0.0)) * self.rate;
        let due = self.owed.floor();
        self.owed -= due;
        let steps = (due as u64).min(MAX_STEPS_PER_TICK);
        let step = (1.0 / self.rate) as f32;
        let accuracy = r.accuracy.clamp(1, 64);
        if r.dt > 0.0 {
            passes.push(Pass::of(&PUSH).with_arg(r.dt));
        }
        for _ in 0..steps {
            passes.push(Pass::of(&CURL));
            passes.push(Pass::of(&FORCE));
            passes.push(Pass::of(&DIVERGE));
            passes.push(Pass::of(&JACOBI).with_arg(WARM));
            for _ in 1..accuracy {
                passes.push(Pass::of(&JACOBI).with_arg(1.0));
            }
            passes.push(Pass::of(&GRADIENT));
            passes.push(
                Pass::of(&CARRY_MOTION)
                    .with_arg(r.motion_fade.max(0.0) + self.clearing * CLEAR_MOTION),
            );
            passes.push(
                Pass::of(&CARRY_DYE).with_arg(r.dye_fade.max(0.0) + self.clearing * CLEAR_DYE),
            );
            self.clearing = (self.clearing - step / CLEAR_SECONDS).max(0.0);
        }
        self.steps += steps;
        let grid = crate::nodes::sim::grid(r.grid);
        let detail = crate::nodes::sim::grid(r.detail);
        Simulation {
            layers: layers(grid, detail).to_vec(),
            ports: PORTS.to_vec(),
            inlets: &INLETS,
            rows_up: true,
            agents: 0,
            params: PARAMS
                .into_iter()
                .zip([
                    step,
                    r.swirl.max(0.0) * SWIRL,
                    r.rise,
                    if r.wrap { 1.0 } else { 0.0 },
                ])
                .collect(),
            table: Vec::new(),
            passes,
            steps: self.steps,
        }
    }
}

/// An option's choice as a number, or the default's.
fn chosen(ctx: &TickContext<'_>, id: NodeId, key: &str, default: u32) -> u32 {
    ctx.option(id, key).parse().unwrap_or(default)
}

impl CpuNode for Fluid {
    fn reset(&mut self) {
        *self = Self::new();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let reading = Reading {
            grid: chosen(ctx, id, "grid", 128),
            detail: chosen(ctx, id, "detail", 1024),
            accuracy: chosen(ctx, id, "accuracy", 20),
            wrap: ctx.option(id, "edges") == "wrap",
            clear: ctx.downs(id, "clear", &mut self.clear) > 0,
            dt: ctx.dt,
            rate: ctx.input(id, "rate") as f32,
            swirl: ctx.input(id, "swirl") as f32,
            dye_fade: ctx.input(id, "dyeFade") as f32,
            motion_fade: ctx.input(id, "motionFade") as f32,
            rise: ctx.input(id, "rise") as f32,
        };
        let sim = self.plan(&reading);
        ctx.publish_sim(id, "dye", sim);
    }

    fn debug(&self) -> Option<String> {
        Some(format!("fluid, {:.0} steps/s on the GPU", self.rate))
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

    /// A fluid is born still and clean, once, and steps at Rate thirtieths of a second paid as
    /// the clock goes: a second of 100 Hz ticks at the default Rate is 60 steps, none or one a
    /// tick, each with Accuracy pressure passes.
    #[test]
    fn steps_are_owed_to_the_clock_and_each_projects() {
        let mut fluid = Fluid::new();
        let first = fluid.plan(&Reading::default());
        assert_eq!(count(&first, &STILL), 1);
        assert_eq!(count(&first, &CLEAN), 1);
        let mut total = 0;
        for _ in 0..99 {
            let sim = fluid.plan(&Reading::default());
            assert_eq!(count(&sim, &STILL), 0, "born once");
            let steps = count(&sim, &CARRY_DYE);
            assert!(steps <= 1, "{steps} steps in a tick");
            assert_eq!(count(&sim, &JACOBI), 20 * steps);
            total += steps;
        }
        total += count(&first, &CARRY_DYE);
        assert!((59..=60).contains(&total), "{total} steps in a second");
        let still = fluid.plan(&Reading {
            dt: 0.0,
            ..Reading::default()
        });
        assert_eq!(count(&still, &CURL), 0, "no time, no step");
    }

    /// A render's frame of a whole second, the longest there is, takes every step it owes at the
    /// fastest Rate.
    #[test]
    fn a_second_long_frame_drops_no_step() {
        let sim = Fluid::new().plan(&Reading {
            dt: 1.0,
            rate: 8.0,
            ..Reading::default()
        });
        assert_eq!(count(&sim, &CARRY_DYE), 240);
    }

    /// The push is added once a tick for the tick's own time, whether or not a step falls in
    /// it, and not at all in a tick of none.
    #[test]
    fn the_push_is_added_for_every_ticks_own_time() {
        let mut fluid = Fluid::new();
        for dt in [0.01, 0.004, 0.004, 0.1, 0.0] {
            let sim = fluid.plan(&Reading {
                dt,
                ..Reading::default()
            });
            let pushed: Vec<f32> = sim
                .passes
                .iter()
                .filter(|p| std::ptr::eq(p.kernel, &raw const PUSH))
                .map(|p| p.arg)
                .collect();
            assert_eq!(pushed, if dt > 0.0 { vec![dt] } else { vec![] });
        }
    }

    /// The same `dt`s are the same passes: what makes the GPU's fluid the same one twice.
    #[test]
    fn the_same_clock_makes_the_same_passes() {
        let dts = [0.016, 0.017, 0.1, 0.0, 0.004, 0.033];
        let run = || {
            let mut fluid = Fluid::new();
            dts.iter()
                .map(|dt| {
                    fluid.plan(&Reading {
                        dt: *dt,
                        ..Reading::default()
                    })
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(run(), run());
    }

    /// Clear is a fast fade over 0.6 s, not a cut: its first step fades the dye fourteen more
    /// a second, and it is gone by 0.6 s.
    #[test]
    fn clear_fades_fast_and_then_lets_go() {
        // Ticks a fiftieth long, so each pays at least one step at the default Rate.
        let tick = Reading {
            dt: 0.02,
            ..Reading::default()
        };
        let mut fluid = Fluid::new();
        fluid.plan(&tick);
        let pressed = fluid.plan(&Reading {
            clear: true,
            ..tick
        });
        let fade = pressed
            .passes
            .iter()
            .find(|p| std::ptr::eq(p.kernel, &raw const CARRY_DYE))
            .unwrap()
            .arg;
        assert!((fade - (0.55 + CLEAR_DYE)).abs() < 1e-5, "{fade}");
        for _ in 0..60 {
            fluid.plan(&tick);
        }
        let after = fluid.plan(&tick);
        let fade = after
            .passes
            .iter()
            .find(|p| std::ptr::eq(p.kernel, &raw const CARRY_DYE))
            .unwrap()
            .arg;
        assert!((fade - 0.55).abs() < 1e-6, "{fade}");
    }

    /// The grid and the dye are counted on the short side, in the frame's shape.
    #[test]
    fn the_layers_are_in_the_frames_shape() {
        let sim = Fluid::new().plan(&Reading::default());
        assert_eq!(sim.size_of("motion"), (228, 128));
        assert_eq!(sim.size_of("pressure"), (228, 128));
        assert_eq!(sim.size_of("dye"), (1821, 1024));
        for choice in DEF.option("grid").unwrap().choices {
            assert!(choice.0.parse::<u32>().is_ok());
        }
    }

    /// Each kernel defines what its domain calls, and runs over a layer the world has.
    #[test]
    fn every_kernel_runs_over_a_layer_it_has() {
        let names: Vec<&str> = layers((1, 1), (1, 1)).iter().map(|l| l.name).collect();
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
