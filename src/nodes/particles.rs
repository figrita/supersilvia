// SPDX-License-Identifier: AGPL-3.0-or-later

//! Particles: free points carried by any two number fields, drawn as soft dots into a long
//! exposure that fades.
//!
//! The rules are Plume's particle looks — Stardust, Fireflies and Snow, the single-page toy
//! the Fluid ports — moved off its frame-length step and its clock: each point is carried by
//! **Flow X** and **Flow Y** times **Speed**, drifts by **Gravity** (scaled per point from 0.55
//! to 1.45, as Plume's is) and wanders on a slow loop of its own at **Wander**; it lives about
//! **Life** seconds (Plume's spread, two thirds to one and a half of it; 0 lives forever), fading
//! in and out; it grows and brightens with its speed, and **Speed Glow** says how much of its
//! light its speed is; and **Twinkle** pulses it on a rate of its own. Every number a point
//! moves by is a function of the point and its own age, so nothing in it keeps time but the
//! steps the clock pays for.
//!
//! **What carries them is any field.** The flow is drawn through an inlet, as a Fluid's push is
//! ([`crate::nodes::sim`]): a Fluid's Flow X and Flow Y, the Slope of a noise, a swirl made of
//! maths, or two knobs for a wind. So is **Spawn**, where a point is born: a new point is
//! thrown at a random place and kept with the chance Spawn holds there, up to [`TRIES`] times,
//! and a point that found nowhere waits unseen and tries again on the next step. Uncabled,
//! Spawn is one and a point is born anywhere; an Edge Detection of a camera through it is a
//! picture shedding sparks off its edges. All of it is hashed from the step's seed, so the same
//! seed and the same `dt`s are the same points.
//!
//! **Its world is the points and one picture.** The points are the agents — where each is, 0 to
//! 1 across the picture and up it, its age in seconds (below zero while it waits to be born)
//! and its speed, smoothed as Plume smooths it — and `trail` is a `Half` pair at **Detail**,
//! the long exposure. Each step moves the points, fades the trail at **Fade** a second, and
//! adds every point into it as a soft round dot by the engine's drawing pass — a quad per
//! point, blended one and one — at **Size** pixels across at the reference height, a dot too
//! small to cover a cell drawn a cell across at its own energy. Its color is read from
//! **Colors**, a color list, by the point's seed, its speed or both (**Color By**); with
//! nothing cabled in, Ramp's five. The picture is HDR and premultiplied, its alpha held to 1.
//!
//! **Edges** is **Respawn**, where a point that leaves the frame is born again, or **Wrap**,
//! where it comes in on the other side and the picture tiles. **Clear** is the Fluid's: 0.6 s
//! of a fast fade on the trail, not a cut.

use crate::compile::wgsl::Sampler;
use crate::graph::NodeId;
use crate::graph::PortType::{Action, ListColor, UniformNumber, VaryingColor, VaryingNumber};
use crate::nodes::rng::Rng;
use crate::nodes::sim::{Domain, Inlet, InletReads, Kernel, Layer, Pass, Simulation, Texel};
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, FrameOf, Gate, InputDef, NodeDef, OptionDef, OptionKind,
    OutputDef, OutputKind, Region, TickContext,
};

/// The most points a Particles holds: what the Intel iGPU moves and draws at Rate 4 inside a
/// frame, measured.
pub const MOST: u32 = 250_000;

/// How many places a point tries before it waits for the next step.
pub const TRIES: u32 = 16;

/// Its flow and its Spawn, drawn over the frame at the trail's size into red, green and blue.
pub static INLETS: [Inlet; 1] = [Inlet {
    name: "field",
    layer: "trail",
    reads: InletReads::Numbers(&["flowx", "flowy", "spawn"]),
}];

pub static DEF: NodeDef = NodeDef {
    slug: "particles",
    category: Category::Generate,
    icon: "🎆",
    label: "Particles",
    tooltip: "Points carried by two number fields — a Fluid's Flow X and Flow Y, the Slope of a \
              noise, or two knobs for a wind — drawn as soft dots into a long exposure. Spawn \
              is where they are born: cable an Edge Detection of a camera in to shed sparks \
              off its edges. Fade is how fast the exposure fades, Life how long a point \
              lives, and Colors the color list they are painted from.",
    inputs: &[
        InputDef {
            key: "flowx",
            label: "Flow X",
            ty: VaryingNumber,
            control: Control::num(0.0, -5.0, 5.0, 0.01, "units/s"),
        },
        InputDef {
            key: "flowy",
            label: "Flow Y",
            ty: VaryingNumber,
            control: Control::num(0.0, -5.0, 5.0, 0.01, "units/s"),
        },
        InputDef {
            key: "spawn",
            label: "Spawn",
            ty: VaryingNumber,
            control: Control::num(1.0, 0.0, 1.0, 0.01, ""),
        },
        InputDef {
            key: "colors",
            label: "Colors",
            ty: ListColor,
            control: Control::None,
        },
        InputDef {
            key: "count",
            label: "Count",
            ty: UniformNumber,
            control: Control::num(20_000.0, 0.0, MOST as f32, 100.0, ""),
        },
        InputDef {
            key: "size",
            label: "Size",
            ty: UniformNumber,
            control: Control::num_log(2.0, 0.25, 16.0, 0.01, "px"),
        },
        InputDef {
            key: "life",
            label: "Life",
            ty: UniformNumber,
            control: Control::num(6.0, 0.0, 60.0, 0.1, "s"),
        },
        InputDef {
            key: "speed",
            label: "Speed",
            ty: UniformNumber,
            control: Control::num(1.0, -4.0, 4.0, 0.01, "×"),
        },
        InputDef {
            key: "wander",
            label: "Wander",
            ty: UniformNumber,
            control: Control::num(0.0, 0.0, 1.0, 0.001, "units/s"),
        },
        InputDef {
            key: "gravityx",
            label: "Gravity X",
            ty: UniformNumber,
            control: Control::num(0.0, -2.0, 2.0, 0.005, "units/s"),
        },
        InputDef {
            key: "gravityy",
            label: "Gravity Y",
            ty: UniformNumber,
            control: Control::num(0.0, -2.0, 2.0, 0.005, "units/s"),
        },
        InputDef {
            key: "twinkle",
            label: "Twinkle",
            ty: UniformNumber,
            control: Control::num(0.0, 0.0, 1.0, 0.01, ""),
        },
        InputDef {
            key: "speedGlow",
            label: "Speed Glow",
            ty: UniformNumber,
            control: Control::num(0.5, 0.0, 1.0, 0.01, ""),
        },
        InputDef {
            key: "fade",
            label: "Fade",
            ty: UniformNumber,
            control: Control::num(5.5, 0.0, 60.0, 0.1, "/s"),
        },
        InputDef {
            key: "brightness",
            label: "Brightness",
            ty: UniformNumber,
            control: Control::num(0.3, 0.0, 10.0, 0.01, ""),
        },
        InputDef {
            key: "rate",
            label: "Rate",
            ty: UniformNumber,
            control: Control::num(4.0, 1.0, 8.0, 1.0, "×30/s"),
        },
        InputDef {
            key: "clear",
            label: "Clear",
            ty: Action,
            control: Control::Press,
        },
    ],
    outputs: &[OutputDef {
        key: "trail",
        label: "Trail",
        ty: VaryingColor,
        kind: OutputKind::Texture,
        wgsl: |node, ctx, _func| {
            let tex = ctx.texture_uniform(node, "trail");
            let sampler = if ctx.option(node, "edges") == "wrap" {
                Sampler::RepeatLinear.name().to_string()
            } else {
                ctx.sampler(node, "trail")
            };
            format!(
                "    let size = vec2f(textureDimensions({tex}));
    let st = vec2f(uv.x * size.y / size.x, uv.y) * 0.5 + 0.5;
    let c = textureSampleLevel({tex}, {sampler}, st, 0.0);
    return vec4f(max(c.rgb, vec3f(0.0)), clamp(c.a, 0.0, 1.0));"
            )
        },
        frame: Some(FrameOf::Texture("trail")),
        ..OutputDef::EMPTY
    }],
    options: &[
        OptionDef {
            key: "colorBy",
            label: "Color By",
            default: "both",
            choices: &[("seed", "Seed"), ("speed", "Speed"), ("both", "Both")],
            // Read by `tick`, which hands the kernels a number.
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "edges",
            label: "Edges",
            default: "respawn",
            choices: &[("respawn", "Respawn"), ("wrap", "Wrap")],
            // `Code`: the output reads through the repeating sampler where the edges wrap.
            // The tick reads it too, and hands the kernels a number.
            kind: OptionKind::Code,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "detail",
            label: "Detail",
            default: "720",
            choices: &[
                ("512", "512"),
                ("720", "720"),
                ("1024", "1024"),
                ("1280", "1280"),
            ],
            // Read by `tick`, which publishes the trail at the new size.
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
        crate::nodes::SHOW_PREVIEW,
    ],
    width: Some(216.0),
    regions: &[Region::Preview("trail")],
    inlets: &INLETS,
    cpu: Some(CpuDef {
        create: || Box::new(Particles::new()),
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

/// The most of the trail one step keeps where it fades at all: below about a thousandth a step
/// a half float rounds back to where it was and the fade stops short of black.
const MOST_KEPT: f32 = 0.9989;

/// Plume's Clear: how long its fast fade lasts, and how much faster it fades at its start, a
/// second.
const CLEAR_SECONDS: f32 = 0.6;
const CLEAR_FADE: f32 = 14.0;

/// The frame rate Plume's brightness is per frame of: a step adds `step × 60` of a frame's.
const PLUME_HZ: f32 = 60.0;

/// The numbers every kernel reads beyond the pass's own, in the order the renderer lays them
/// into its uniform struct.
pub const PARAMS: [&str; 12] = [
    "u_dt",
    "u_speed",
    "u_gravx",
    "u_gravy",
    "u_wander",
    "u_life",
    "u_wrap",
    "u_dot",
    "u_bright",
    "u_twinkle",
    "u_glow",
    "u_colorby",
];

/// What every kernel shares: a hash, a point's own seed and a step's randomness, its lifetime,
/// a place to be born, and how far a velocity carries it in one step.
pub const COMMON_WGSL: &str = "
const PART_TRIES: u32 = 16u;
// The speed, in units a second, at which a point is as large and as bright as it gets.
const PART_SWIFT: f32 = 0.6;

fn part_hash(v: u32) -> u32 {
    var x = v;
    x ^= x >> 16u;
    x *= 0x7feb352du;
    x ^= x >> 15u;
    x *= 0x846ca68bu;
    x ^= x >> 16u;
    return x;
}

fn part_unit(h: u32) -> f32 {
    return f32(h >> 8u) / 16777216.0;
}

// Point `i`'s own number in [0, 1), the same on every step: its size, its color, its pace.
fn part_seed(i: i32, k: u32) -> f32 {
    return part_unit(part_hash(part_hash(u32(i) ^ (k * 0x9e3779b9u)) ^ 0x632be5abu));
}

// A random in [0, 1) for point `i`, this pass's seed, and the `k`th draw within it.
fn part_random(i: i32, k: u32) -> f32 {
    return part_unit(part_hash(part_hash(u.u_seed ^ (k * 0x9e3779b9u)) ^ u32(i)));
}

// How long point `i` lives, in seconds, of Life: Plume's spread round it. None at 0.
fn part_lifetime(i: i32) -> f32 {
    return u.u_life * 0.16 / (0.1 + 0.14 * part_seed(i, 0u));
}

// A place to be born, by rejection against Spawn: up to PART_TRIES random places, each kept
// with the chance Spawn holds there. Its `z` is 1 where one was found.
fn part_birth(i: i32) -> vec3f {
    for (var t = 0u; t < PART_TRIES; t++) {
        let p = vec2f(part_random(i, 3u * t), part_random(i, 3u * t + 1u));
        let spawn = textureSampleLevel(inlet_field, sim_clamp, p, 0.0).z;
        if (part_random(i, 3u * t + 2u) < spawn) {
            return vec3f(p, 1.0);
        }
    }
    return vec3f(0.0);
}

// How far across the picture velocity `v`, in units a second on a frame 2 tall, carries a
// point in one step.
fn part_travel(v: vec2f) -> vec2f {
    let aspect = f32(u.u_size) / f32(u.u_height);
    return u.u_dt * v * vec2f(0.5 / aspect, 0.5);
}
";

/// Every point thrown where Spawn says, at an age somewhere in its life so they do not all
/// die together; one that found nowhere waits.
pub static BIRTH: Kernel = Kernel {
    name: "birth",
    over: Domain::Agents,
    layer: "trail",
    wgsl_common: COMMON_WGSL,
    wgsl: "
fn run_agent(i: i32) {
    let b = part_birth(i);
    let span = select(10.0, part_lifetime(i), u.u_life > 0.0);
    let age = (0.15 + 0.7 * part_random(i, 101u)) * span;
    agents[i] = select(vec4f(0.0, 0.0, -1.0, 0.0), vec4f(b.xy, age, 0.0), b.z > 0.0);
}
",
    flips: &[],
};

/// One step of every point: carried by the flow, the gravity and its wander, aged, and born
/// again where it died or left the frame; one waiting to be born tries again.
pub static MOVE: Kernel = Kernel {
    name: "move",
    over: Domain::Agents,
    layer: "trail",
    wgsl_common: COMMON_WGSL,
    wgsl: "
fn run_agent(i: i32) {
    let a = agents[i];
    if (a.z < 0.0) {
        let b = part_birth(i);
        if (b.z > 0.0) {
            agents[i] = vec4f(b.xy, 0.0, 0.0);
        }
        return;
    }
    let sd = part_seed(i, 0u);
    let phase = vec2f(part_seed(i, 1u), part_seed(i, 2u)) * 6.2831853;
    let flow = textureSampleLevel(inlet_field, sim_clamp, a.xy, 0.0).xy * u.u_speed;
    let wander = u.u_wander * vec2f(sin(a.z * (0.5 + sd) + phase.x), cos(a.z * (0.7 + sd * 0.6) + phase.y));
    let gravity = vec2f(u.u_gravx, u.u_gravy) * (0.55 + 0.9 * sd);
    var p = a.xy + part_travel(flow + wander + gravity);
    let age = a.z + u.u_dt;
    let speed = mix(a.w, length(flow), 1.0 - pow(0.84, u.u_dt * 60.0));
    var gone = u.u_life > 0.0 && age > part_lifetime(i);
    if (u.u_wrap > 0.5) {
        p = fract(p);
    } else if (any(p < vec2f(0.0)) || any(p > vec2f(1.0))) {
        gone = true;
    }
    if (gone) {
        let b = part_birth(i);
        agents[i] = select(vec4f(p, -1.0, 0.0), vec4f(b.xy, 0.0, 0.0), b.z > 0.0);
        return;
    }
    agents[i] = vec4f(p, age, speed);
}
",
    flips: &[],
};

/// The long exposure faded by the pass's argument, the share of it a step keeps.
pub static FADE: Kernel = Kernel {
    name: "fade",
    over: Domain::Cells,
    layer: "trail",
    wgsl_common: COMMON_WGSL,
    wgsl: "
fn run_cell(c: vec2i) {
    textureStore(trail_next, c, textureLoad(trail, c, 0) * u.u_arg);
}
",
    flips: &["trail"],
};

/// The trail's first moment: black.
pub static CLEAN: Kernel = Kernel {
    name: "clean",
    over: Domain::Cells,
    layer: "trail",
    wgsl_common: COMMON_WGSL,
    wgsl: "
fn run_cell(c: vec2i) {
    textureStore(trail_next, c, vec4f(0.0));
}
",
    flips: &["trail"],
};

/// Every point added into the trail as a soft round dot, Plume's: brighter at its middle, its
/// size and its light growing with its speed, faded in and out over its life, pulsing at
/// Twinkle, colored from the table.
pub static DRAW: Kernel = Kernel {
    name: "draw",
    over: Domain::Points,
    layer: "trail",
    wgsl_common: COMMON_WGSL,
    wgsl: "
// A point's color from the table: by its seed round the list as a ring, by its speed from the
// first color to the last, or both, Plume's.
fn part_color(sd: f32, s: f32) -> vec4f {
    let n = max(sim_table_len(), 1);
    if (u.u_colorby > 0.5 && u.u_colorby < 1.5) {
        let pos = s * f32(n - 1);
        let a = min(i32(floor(pos)), n - 1);
        return mix(sim_table(a), sim_table(min(a + 1, n - 1)), pos - f32(a));
    }
    let t = select(sd, sd * 0.3 + s * 0.9, u.u_colorby > 1.5);
    let pos = fract(t) * f32(n);
    let a = min(i32(floor(pos)), n - 1);
    return mix(sim_table(a), sim_table((a + 1) % n), pos - f32(a));
}

fn point_of(i: i32) -> SimPoint {
    var p: SimPoint;
    let a = agents[i];
    p.at = a.xy;
    p.radius = 0.0;
    p.color = vec4f(0.0);
    if (a.z < 0.0) {
        return p;
    }
    let sd = part_seed(i, 0u);
    let s = smoothstep(0.0, PART_SWIFT, a.w);
    var env = smoothstep(0.0, 0.3, a.z);
    if (u.u_life > 0.0) {
        let left = 1.0 - a.z / part_lifetime(i);
        env = smoothstep(0.0, 0.1, left) * smoothstep(1.0, 0.86, left);
    }
    let pulse = pow(0.5 + 0.5 * sin(a.z * (0.7 + sd * 2.2) + sd * 40.0), 5.0);
    let twinkle = mix(1.0, pulse, u.u_twinkle);
    let glow = mix(1.0, s, u.u_glow);
    let across = u.u_dot * (0.75 + s * 0.5 + sd * 0.35);
    let drawn = max(across, 2.0);
    let energy = (across / drawn) * (across / drawn);
    p.radius = drawn * 0.5;
    p.color = part_color(sd, s) * (env * twinkle * glow * u.u_bright * energy);
    return p;
}

fn point_shade(q: vec2f, color: vec4f) -> vec4f {
    return color * max(0.0, 1.0 - dot(q, q));
}
",
    flips: &[],
};

/// Every kernel, for the test that compiles them all.
pub static KERNELS: [&Kernel; 5] = [&BIRTH, &MOVE, &FADE, &CLEAN, &DRAW];

/// The world's one layer: the long exposure, at `detail`.
pub fn layers(detail: (u32, u32)) -> [Layer; 1] {
    [Layer::pair("trail", Texel::Half, detail)]
}

/// Which layer the output samples.
pub const PORTS: [(&str, &str); 1] = [("trail", "trail")];

/// How a point's color is read from the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorBy {
    Seed,
    Speed,
    Both,
}

/// Everything one tick read, so a tick's plan is a function of it and of the state alone.
#[derive(Debug, Clone)]
pub struct Reading {
    /// Cells on the short side of the trail.
    pub detail: u32,
    pub count: u32,
    pub wrap: bool,
    pub color_by: ColorBy,
    /// Premultiplied; empty is the built-in five.
    pub colors: Vec<[f32; 4]>,
    pub clear: bool,
    pub dt: f32,
    /// Steps per thirtieth of a second.
    pub rate: f32,
    /// Pixels across at the reference height.
    pub size: f32,
    pub life: f32,
    pub speed: f32,
    pub wander: f32,
    pub gravity: [f32; 2],
    pub twinkle: f32,
    pub speed_glow: f32,
    pub trail: f32,
    pub brightness: f32,
}

impl Default for Reading {
    /// The node's defaults, a hundredth of a second.
    fn default() -> Self {
        Self {
            detail: 720,
            count: 20_000,
            wrap: false,
            color_by: ColorBy::Both,
            colors: Vec::new(),
            clear: false,
            dt: 0.01,
            rate: 4.0,
            size: 2.0,
            life: 6.0,
            speed: 1.0,
            wander: 0.0,
            gravity: [0.0, 0.0],
            twinkle: 0.0,
            speed_glow: 0.5,
            trail: 5.5,
            brightness: 0.3,
        }
    }
}

/// The CPU half: what the clock owes it, how many points have been born, Clear's fade and the
/// seeds.
pub struct Particles {
    born: bool,
    /// Points `0..thrown` have been born once; a Count raised past it births the rest.
    thrown: u32,
    /// The fraction of a step the clock has paid for and the points have not taken.
    owed: f64,
    steps: u64,
    /// Steps a second and points, as the last tick asked, for the Status box.
    rate: f64,
    count: u32,
    /// Where Clear's fast fade is, from 1 on the press to 0.
    clearing: f32,
    clear: Gate,
    rng: Rng,
}

impl Default for Particles {
    fn default() -> Self {
        Self::new()
    }
}

/// A finite number held to a range, or its floor.
fn held(v: f32, min: f32, max: f32) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        min
    }
}

impl Particles {
    pub fn new() -> Self {
        Self {
            born: false,
            thrown: 0,
            owed: 0.0,
            steps: 0,
            rate: 0.0,
            count: 0,
            clearing: 0.0,
            clear: Gate::default(),
            rng: Rng::new(),
        }
    }

    /// Seed the generator from the node's id, once.
    pub fn seed(&mut self, id: NodeId) {
        self.rng.seed(id);
    }

    /// This tick of the points: a birth where they are new or more, and the steps the clock
    /// paid for, each a move, a fade and a draw.
    pub fn plan(&mut self, r: &Reading) -> Simulation {
        let count = r.count.min(MOST);
        let mut passes = Vec::new();
        if !self.born {
            self.born = true;
            self.thrown = 0;
            passes.push(Pass::of(&CLEAN).keep());
        }
        if count > self.thrown {
            passes.push(
                Pass::of(&BIRTH)
                    .keep()
                    .over(self.thrown, count, 1)
                    .seeded(self.rng.next_u32()),
            );
            self.thrown = count;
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
        self.count = count;
        self.owed += f64::from(r.dt.max(0.0)) * self.rate;
        let due = self.owed.floor();
        self.owed -= due;
        let steps = (due as u64).min(MAX_STEPS_PER_TICK);
        let step = (1.0 / self.rate) as f32;
        let trail = held(r.trail, 0.0, 1e4);
        for _ in 0..steps {
            let fade = trail + self.clearing * CLEAR_FADE;
            let kept = if fade > 0.0 {
                (-fade * step).exp().min(MOST_KEPT)
            } else {
                1.0
            };
            passes.push(
                Pass::of(&MOVE)
                    .over(0, count, 1)
                    .seeded(self.rng.next_u32()),
            );
            passes.push(Pass::of(&FADE).with_arg(kept));
            passes.push(Pass::of(&DRAW).over(0, count, 1));
            self.clearing = (self.clearing - step / CLEAR_SECONDS).max(0.0);
        }
        self.steps += steps;
        let detail = crate::nodes::sim::grid(r.detail);
        // A dot's size in the trail's cells, of pixels at the reference height.
        let dot = held(r.size, 0.0, 64.0) * detail.1 as f32 / crate::nodes::REFERENCE_HEIGHT;
        let color_by = match r.color_by {
            ColorBy::Seed => 0.0,
            ColorBy::Speed => 1.0,
            ColorBy::Both => 2.0,
        };
        let table = if r.colors.is_empty() {
            crate::nodes::ramp::DEFAULT
                .iter()
                .map(|[r, g, b]| [*r, *g, *b, 1.0])
                .collect()
        } else {
            r.colors.clone()
        };
        Simulation {
            layers: layers(detail).to_vec(),
            ports: PORTS.to_vec(),
            inlets: &INLETS,
            rows_up: true,
            agents: MOST,
            params: PARAMS
                .into_iter()
                .zip([
                    step,
                    held(r.speed, -100.0, 100.0),
                    held(r.gravity[0], -100.0, 100.0),
                    held(r.gravity[1], -100.0, 100.0),
                    held(r.wander, 0.0, 100.0),
                    held(r.life, 0.0, 1e6),
                    if r.wrap { 1.0 } else { 0.0 },
                    dot,
                    held(r.brightness, 0.0, 1e4) * step * PLUME_HZ,
                    held(r.twinkle, 0.0, 1.0),
                    held(r.speed_glow, 0.0, 1.0),
                    color_by,
                ])
                .collect(),
            table,
            passes,
            steps: self.steps,
        }
    }
}

/// An option's choice as a number, or the default's.
fn chosen(ctx: &TickContext<'_>, id: NodeId, key: &str, default: u32) -> u32 {
    ctx.option(id, key).parse().unwrap_or(default)
}

impl CpuNode for Particles {
    fn reset(&mut self) {
        *self = Self::new();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        self.seed(id);
        let count = ctx.input(id, "count");
        let reading = Reading {
            detail: chosen(ctx, id, "detail", 720),
            count: if count.is_finite() {
                count.round().clamp(0.0, f64::from(MOST)) as u32
            } else {
                0
            },
            wrap: ctx.option(id, "edges") == "wrap",
            color_by: match ctx.option(id, "colorBy") {
                "seed" => ColorBy::Seed,
                "speed" => ColorBy::Speed,
                _ => ColorBy::Both,
            },
            colors: ctx
                .color_list(id, "colors")
                .iter()
                .map(|c| crate::nodes::alpha::premultiply(*c))
                .collect(),
            clear: ctx.downs(id, "clear", &mut self.clear) > 0,
            dt: ctx.dt,
            rate: ctx.input(id, "rate") as f32,
            size: ctx.input(id, "size") as f32,
            life: ctx.input(id, "life") as f32,
            speed: ctx.input(id, "speed") as f32,
            wander: ctx.input(id, "wander") as f32,
            gravity: [
                ctx.input(id, "gravityx") as f32,
                ctx.input(id, "gravityy") as f32,
            ],
            twinkle: ctx.input(id, "twinkle") as f32,
            speed_glow: ctx.input(id, "speedGlow") as f32,
            trail: ctx.input(id, "fade") as f32,
            brightness: ctx.input(id, "brightness") as f32,
        };
        let sim = self.plan(&reading);
        ctx.publish_sim(id, "trail", sim);
    }

    fn debug(&self) -> Option<String> {
        Some(format!(
            "particles, {} points, {:.0} steps/s on the GPU",
            self.count, self.rate
        ))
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

    /// Born once, clean, with every point thrown; then each step a move, a fade and a draw,
    /// at Rate thirtieths of a second paid as the clock goes.
    #[test]
    fn steps_are_owed_to_the_clock_and_each_moves_fades_and_draws() {
        let mut points = Particles::new();
        let first = points.plan(&Reading::default());
        assert_eq!(count(&first, &CLEAN), 1);
        assert_eq!(count(&first, &BIRTH), 1);
        let mut total = count(&first, &MOVE);
        for _ in 0..99 {
            let sim = points.plan(&Reading::default());
            assert_eq!(count(&sim, &CLEAN) + count(&sim, &BIRTH), 0, "born once");
            let steps = count(&sim, &MOVE);
            assert!((1..=2).contains(&steps), "{steps} steps in a tick");
            assert_eq!(count(&sim, &FADE), steps);
            assert_eq!(count(&sim, &DRAW), steps);
            total += steps;
        }
        assert!((119..=120).contains(&total), "{total} steps in a second");
        let still = points.plan(&Reading {
            dt: 0.0,
            ..Reading::default()
        });
        assert!(still.passes.is_empty(), "no time, no step");
    }

    /// A render's frame of a whole second, the longest there is, takes every step it owes at the
    /// fastest Rate.
    #[test]
    fn a_second_long_frame_drops_no_step() {
        let sim = Particles::new().plan(&Reading {
            dt: 1.0,
            rate: 8.0,
            ..Reading::default()
        });
        assert_eq!(count(&sim, &MOVE), 240);
    }

    /// The same `dt`s are the same passes, seeds and all: what makes the GPU's points the same
    /// twice. Another node's are not.
    #[test]
    fn the_same_clock_makes_the_same_passes() {
        let dts = [0.016, 0.017, 0.1, 0.0, 0.004, 0.033];
        let run = |id: u32| {
            let mut points = Particles::new();
            points.seed(NodeId(id));
            dts.iter()
                .map(|dt| {
                    points.plan(&Reading {
                        dt: *dt,
                        ..Reading::default()
                    })
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(run(7), run(7));
        assert_ne!(run(7), run(8), "a different node, the same seeds");
    }

    /// A Count raised births only the new points, and one lowered moves and draws fewer.
    #[test]
    fn a_count_raised_births_the_new_points() {
        let mut points = Particles::new();
        points.plan(&Reading::default());
        let more = points.plan(&Reading {
            count: 30_000,
            ..Reading::default()
        });
        let birth = more
            .passes
            .iter()
            .find(|p| std::ptr::eq(p.kernel, &raw const BIRTH))
            .expect("a birth");
        assert_eq!((birth.from, birth.to), (20_000, 30_000));
        let fewer = points.plan(&Reading {
            count: 100,
            ..Reading::default()
        });
        assert_eq!(count(&fewer, &BIRTH), 0);
        assert!(
            fewer
                .passes
                .iter()
                .filter(|p| !std::ptr::eq(p.kernel, &raw const FADE))
                .all(|p| p.to == 100)
        );
        assert_eq!(fewer.agents, MOST, "the population is the most it holds");
    }

    /// Clear is a fast fade over 0.6 s, not a cut, and a Fade of 0 keeps the exposure whole.
    #[test]
    fn clear_fades_fast_and_trail_zero_keeps() {
        let fade_of = |sim: &Simulation| {
            sim.passes
                .iter()
                .find(|p| std::ptr::eq(p.kernel, &raw const FADE))
                .unwrap()
                .arg
        };
        let mut points = Particles::new();
        points.plan(&Reading::default());
        let step = 1.0 / 120.0f32;
        let pressed = points.plan(&Reading {
            clear: true,
            ..Reading::default()
        });
        let kept = (-(5.5 + CLEAR_FADE) * step).exp();
        assert!((fade_of(&pressed) - kept).abs() < 1e-6);
        for _ in 0..60 {
            points.plan(&Reading::default());
        }
        let after = points.plan(&Reading::default());
        assert!((fade_of(&after) - (-5.5 * step).exp()).abs() < 1e-6);
        let forever = points.plan(&Reading {
            trail: 0.0,
            ..Reading::default()
        });
        assert_eq!(fade_of(&forever), 1.0);
        let slow = points.plan(&Reading {
            trail: 0.01,
            ..Reading::default()
        });
        assert_eq!(fade_of(&slow), MOST_KEPT, "a slow fade still reaches black");
    }

    /// A color list cabled in is the table; nothing cabled in is Ramp's five.
    #[test]
    fn the_colors_are_the_table() {
        let mut points = Particles::new();
        let built_in = points.plan(&Reading::default());
        assert_eq!(built_in.table.len(), 5);
        let red = [1.0, 0.0, 0.0, 1.0];
        let listed = points.plan(&Reading {
            colors: vec![red],
            ..Reading::default()
        });
        assert_eq!(listed.table, vec![red]);
    }

    /// Each kernel defines what its domain calls, and runs over the one layer.
    #[test]
    fn every_kernel_runs_over_the_trail() {
        for kernel in KERNELS {
            let entry = match kernel.over {
                Domain::Agents => "fn run_agent(i: i32)",
                Domain::Cells => "fn run_cell(c: vec2i)",
                Domain::Points => "fn point_of(i: i32) -> SimPoint",
                Domain::Tiles | Domain::Once => unreachable!("{}", kernel.name),
            };
            assert!(kernel.wgsl.contains(entry), "{}", kernel.name);
            assert_eq!(kernel.layer, "trail");
            assert_eq!(kernel.wgsl_common, COMMON_WGSL);
        }
        assert_eq!(TRIES, 16);
        assert!(COMMON_WGSL.contains("PART_TRIES: u32 = 16u"));
    }
}
