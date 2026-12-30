// SPDX-License-Identifier: AGPL-3.0-or-later

//! Datamosh: a picture put through a video codec whose stream is tampered with, so one picture is
//! dragged about by the motion of another.
//!
//! **A codec sends a picture once and then only how it changes**: for each block of it, where in the
//! frame before that block was, and what is still wrong once every block has been moved. A frame whose
//! change goes missing is never made up for, and every one after it moves the wrong picture. That is the
//! whole effect, and what this node does live, with no file and no codec: it finds the changes, keeps a
//! picture of its own that only they move, and four controls say what becomes of them.
//!
//! - **Break** loses them for as long as it is down. The picture stands, and once it is let go what
//!   moves in the input drags it.
//! - **Glide** makes the last one over and over, so whatever moved goes on moving.
//! - **Stretch** makes each several times, so things move further than they did and tear.
//! - **Clean** sends the picture whole again.
//!
//! **A cut is lost by itself** where Cuts is Smear: a codec sends a cut whole, and leaving that out is
//! the smear from one shot into the next. A cut is a frame that no motion makes out of the one
//! before. After a blank picture there is nothing to smear, so what comes then is shown.
//!
//! **It runs at Frames a second, whatever the tick rate is**, as a video does. A step on which the input
//! has not changed at all changes nothing and leaves the last change standing, so a video slower than
//! Frames glides on a real motion.
//!
//! Its world is layers ([`crate::nodes::sim`]), all `Half` pairs: `held`, the picture that is given;
//! `prev`, the input a step ago; `rest`, what the last change had beside its motion; `small`, the input's
//! brightness now and a step ago at a quarter of the size; and `vectors`, for each block where it was, in
//! cells, as just found and as last made. Counting blocks says in `state` whether a step is a change, a
//! cut or nothing. The colors are 0 to 1, as a video's are.
//!
//! Same input frames, same clock, same picture: the only atomics are sums of whole numbers.

use crate::graph::NodeId;
use crate::graph::PortType::{Action, UniformNumber, VaryingColor};
use crate::nodes::action::Holds;
use crate::nodes::sim::{Domain, Inlet, InletReads, Kernel, Layer, Pass, Simulation, Texel};
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, FrameOf, Gate, InputDef, NodeDef, OptionDef, OptionKind,
    OutputDef, OutputKind, TickContext,
};

pub static INLETS: [Inlet; 1] = [Inlet {
    name: "picture",
    layer: "held",
    reads: InletReads::Color("input"),
}];

const BREAK: &str = "break";
const GLIDE: &str = "glide";
const CLEAN: &str = "clean";

const fn button(key: &'static str, label: &'static str) -> InputDef {
    InputDef {
        key,
        label,
        ty: Action,
        control: Control::Press,
    }
}

pub static DEF: NodeDef = NodeDef {
    slug: "datamosh",
    category: Category::Effect,
    icon: "🧟",
    label: "Datamosh",
    tooltip: "Breaks a picture the way a damaged video file does: the old picture stays, and what moves \
              in the new one drags it around. Every cut in the input smears into the next shot by \
              itself. Hold Break to freeze the picture, and let go to have the motion pull it apart. \
              Hold Glide to keep the last motion going. Stretch makes everything move further than it \
              did. Clean brings the real picture back. Residue is how much of the new picture comes \
              through with its motion, and at 0 only the motion does.",
    inputs: &[
        InputDef {
            key: "input",
            label: "Input",
            ty: VaryingColor,
            control: Control::color("#00000000"),
        },
        button(BREAK, "Break"),
        button(GLIDE, "Glide"),
        button(CLEAN, "Clean"),
        InputDef {
            key: "stretch",
            label: "Stretch",
            ty: UniformNumber,
            control: Control::num(1.0, 1.0, MOST_STRETCH, 1.0, "x"),
        },
        InputDef {
            key: "residue",
            label: "Residue",
            ty: UniformNumber,
            control: Control::num(1.0, 0.0, 1.0, 0.01, ""),
        },
        InputDef {
            key: "frames",
            label: "Frames",
            ty: UniformNumber,
            control: Control::num(30.0, 1.0, MOST_FRAMES, 1.0, "/s"),
        },
    ],
    outputs: &[OutputDef {
        key: "output",
        label: "Output",
        ty: VaryingColor,
        kind: OutputKind::Texture,
        wgsl: |node, ctx, _func| {
            let tex = ctx.texture_uniform(node, "output");
            let sampler = ctx.sampler(node, "output");
            format!(
                "    let size = vec2f(textureDimensions({tex}));
    let st = vec2f(uv.x * size.y / size.x, uv.y) * 0.5 + 0.5;
    return textureSampleLevel({tex}, {sampler}, st, 0.0);"
            )
        },
        frame: Some(FrameOf::Texture("output")),
        ..OutputDef::EMPTY
    }],
    // Each is read by `tick`, which publishes the layers at the size it makes them.
    options: &[
        OptionDef {
            key: "cuts",
            label: "Cuts",
            default: "smear",
            choices: &[("smear", "Smear"), ("show", "Show")],
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "blocks",
            label: "Blocks",
            default: "16",
            choices: &[("8", "Small"), ("16", "Medium"), ("32", "Large")],
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "size",
            label: "Size",
            default: "720",
            choices: &[
                ("360", "360"),
                ("540", "540"),
                ("720", "720"),
                ("1080", "1080"),
            ],
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
    ],
    inlets: &INLETS,
    cpu: Some(CpuDef {
        create: || Box::new(Datamosh::default()),
        integrates: true,
        live: false,
    }),
    ..NodeDef::EMPTY
};

/// The most times a change is made, and the most steps a second.
const MOST_STRETCH: f32 = 8.0;
const MOST_FRAMES: f32 = 60.0;

/// The most steps of one tick: a render's longest frame at the most a second.
const MOST_STEPS: u32 = 60;

/// The numbers every kernel reads beyond the pass's own.
pub const PARAMS: [&str; 3] = ["u_block", "u_residue", "u_show"];

/// What every kernel shares.
pub const COMMON_WGSL: &str = "
// What a step is, in state[3].
const MOSH_SAME: u32 = 0u;
const MOSH_CHANGE: u32 = 1u;
const MOSH_CUT: u32 = 2u;
const MOSH_BIRTH: u32 = 3u;

fn mosh_load(t: texture_2d<f32>, c: vec2i) -> vec4f {
    return textureLoad(t, clamp(c, vec2i(0), vec2i(textureDimensions(t)) - 1), 0);
}

fn mosh_now(c: vec2i) -> vec4f {
    return clamp(mosh_load(inlet_picture, c), vec4f(0.0), vec4f(1.0));
}

fn mosh_light(color: vec4f) -> f32 {
    return dot(color.rgb, vec3f(0.2126, 0.7152, 0.0722));
}

// Where the block that cell `c` is in was, off from where it is.
fn mosh_from(c: vec2i) -> vec2i {
    return vec2i(round(mosh_load(vectors, c / i32(u.u_block)).zw));
}
";

const fn cells(
    name: &'static str,
    layer: &'static str,
    wgsl: &'static str,
    flips: &'static [&'static str],
) -> Kernel {
    Kernel {
        name,
        over: Domain::Cells,
        layer,
        wgsl_common: COMMON_WGSL,
        wgsl,
        flips,
    }
}

/// The input's brightness at a quarter of the size, beside what it was.
pub static SHRINK: Kernel = cells(
    "shrink",
    "small",
    "
fn run_cell(c: vec2i) {
    var sum = 0.0;
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            sum += mosh_light(mosh_now(c * 4 + vec2i(x, y)));
        }
    }
    textureStore(small_next, c, vec4f(sum / 16.0, mosh_load(small, c).x, 0.0, 1.0));
}
",
    &["small"],
);

/// Where each block was: every second place about it in the small picture, then every one round the
/// best, then to the cell in the whole one. One that is as good where it stands has not moved. What it
/// finds is counted: the blocks that are nowhere, how much has changed, and how light it was before
/// and how far off the best of them are.
pub static SEARCH: Kernel = cells(
    "search",
    "vectors",
    "
// How unlike the block is what was `v` small cells off, with a cell of what is round it.
fn mosh_far(c: vec2i, v: vec2i) -> f32 {
    let side = i32(u.u_block) / 4;
    let corner = c * side;
    var sum = 0.0;
    for (var y = -1; y <= side; y++) {
        for (var x = -1; x <= side; x++) {
            let at = corner + vec2i(x, y);
            sum += abs(mosh_load(small, at).x - mosh_load(small, at + v).y);
        }
    }
    return sum / f32((side + 2) * (side + 2)) + 0.0004 * length(vec2f(v));
}

// The same in cells of the whole picture, by 64 of them, and how light those were.
fn mosh_near(c: vec2i, v: vec2i) -> vec2f {
    let stride = i32(u.u_block) / 8;
    let corner = c * i32(u.u_block) + stride / 2;
    var sum = vec2f(0.0);
    for (var y = 0; y < 8; y++) {
        for (var x = 0; x < 8; x++) {
            let at = corner + vec2i(x, y) * stride;
            let was = mosh_load(prev, at + v);
            let off = abs(mosh_now(at) - was);
            sum += vec2f(mosh_light(off) + off.a, mosh_light(was) + was.a);
        }
    }
    return sum / 64.0;
}

fn run_cell(c: vec2i) {
    let still = mosh_near(c, vec2i(0));
    var best = vec2i(0);
    var least = still.x;
    if (still.x > 0.0) {
        var far = vec2i(0);
        var off = mosh_far(c, far);
        for (var y = -8; y <= 8; y += 2) {
            for (var x = -8; x <= 8; x += 2) {
                let is = mosh_far(c, vec2i(x, y));
                if (is < off) {
                    off = is;
                    far = vec2i(x, y);
                }
            }
        }
        let middle = far;
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                let v = middle + vec2i(x, y);
                let is = mosh_far(c, v);
                if (is < off) {
                    off = is;
                    far = v;
                }
            }
        }
        // Clearly better, or a flat wall would wander.
        least = still.x * 0.95 - 0.002;
        for (var y = -3; y <= 3; y++) {
            for (var x = -3; x <= 3; x++) {
                let v = far * 4 + vec2i(x, y);
                let is = mosh_near(c, v).x;
                if (is < least) {
                    least = is;
                    best = v;
                }
            }
        }
        if (all(best == vec2i(0))) {
            least = still.x;
        }
    }
    atomicAdd(&state[0], select(0u, 1u, least > max(0.02, 0.25 * still.x)));
    atomicAdd(&state[1], u32(ceil(still.x * 4096.0)));
    atomicAdd(&state[2], u32(still.y * 4096.0));
    atomicAdd(&state[4], u32(max(least, 0.0) * 4096.0));
    textureStore(vectors_next, c, vec4f(vec2f(best), mosh_load(vectors, c).zw));
}
",
    &["vectors"],
);

/// What the step is, by what the blocks counted.
pub static JUDGE: Kernel = Kernel {
    name: "judge",
    over: Domain::Once,
    layer: "vectors",
    wgsl_common: COMMON_WGSL,
    wgsl: "
fn run_once() {
    let blocks = u32(u.u_size * u.u_height);
    let lost = atomicExchange(&state[0], 0u);
    let changed = atomicExchange(&state[1], 0u);
    let light = atomicExchange(&state[2], 0u);
    let wrong = atomicExchange(&state[4], 0u);
    var is = MOSH_CHANGE;
    if (changed == 0u) {
        is = MOSH_SAME;
    } else if (light < blocks * 8u) {
        is = MOSH_BIRTH;
    } else if (lost * 5u > blocks && wrong > blocks * 90u) {
        // A fifth of it is nowhere in the frame before, and what is found is far off by 0.022. Within
        // a shot of a camera it is under 0.01, and over a cut from 0.035 up.
        is = select(MOSH_CUT, MOSH_BIRTH, u.u_show > 0.5);
    }
    atomicStore(&state[3], is);
}
",
    flips: &[],
};

/// The motion that was found is the last one, where there was a change.
pub static TAKE: Kernel = cells(
    "take",
    "vectors",
    "
fn run_cell(c: vec2i) {
    let v = mosh_load(vectors, c);
    let is = atomicLoad(&state[3]) == MOSH_CHANGE;
    textureStore(vectors_next, c, vec4f(v.xy, select(v.zw, v.xy, is)));
}
",
    &["vectors"],
);

/// What that motion leaves wrong.
pub static REST: Kernel = cells(
    "rest",
    "rest",
    "
fn run_cell(c: vec2i) {
    var left = mosh_load(rest, c);
    if (atomicLoad(&state[3]) == MOSH_CHANGE) {
        left = mosh_now(c) - mosh_load(prev, c + mosh_from(c));
    }
    textureStore(rest_next, c, left);
}
",
    &["rest"],
);

/// The change as it comes, once.
const AS_IT_COMES: f32 = 0.0;
/// The same again, for a Stretch.
const AGAIN: f32 = 1.0;
/// The last there was, whatever the step is, for a Glide.
const THE_LAST: f32 = 2.0;

/// A change made to the picture that is held. Made again it leaves out what is nearly nothing, as a
/// codec would never have sent it, or the picture would burn out in a few of them.
pub static MOVE: Kernel = cells(
    "move",
    "held",
    "
fn run_cell(c: vec2i) {
    let is = atomicLoad(&state[3]);
    let first = u.u_arg < 0.5;
    if (first && is == MOSH_BIRTH) {
        textureStore(held_next, c, mosh_now(c));
        return;
    }
    if (u.u_arg < 1.5 && is != MOSH_CHANGE) {
        textureStore(held_next, c, mosh_load(held, c));
        return;
    }
    let left = mosh_load(rest, c);
    let worth = first || any(abs(left) > vec4f(0.04));
    var moved = mosh_load(held, c + mosh_from(c));
    moved += select(vec4f(0.0), left * u.u_residue, worth);
    moved = clamp(moved, vec4f(0.0), vec4f(1.0));
    // As good as the picture is the picture, or what is rounded off would add up.
    let now = mosh_now(c);
    if (first && all(abs(moved - now) < vec4f(0.002))) {
        moved = now;
    }
    textureStore(held_next, c, moved);
}
",
    &["held"],
);

/// The input kept for the next step, where it has changed or this is told to.
pub static KEEP: Kernel = cells(
    "keep",
    "held",
    "
fn run_cell(c: vec2i) {
    let is_new = u.u_arg > 0.5 || atomicLoad(&state[3]) != MOSH_SAME;
    var kept = mosh_load(prev, c);
    if (is_new) {
        kept = mosh_now(c);
    }
    textureStore(prev_next, c, kept);
}
",
    &["prev"],
);

/// The input whole.
pub static WHOLE: Kernel = cells(
    "whole",
    "held",
    "
fn run_cell(c: vec2i) {
    textureStore(held_next, c, mosh_now(c));
}
",
    &["held"],
);

/// Every kernel, for the test that compiles them all.
pub static KERNELS: [&Kernel; 8] = [&SHRINK, &SEARCH, &JUDGE, &TAKE, &REST, &MOVE, &KEEP, &WHOLE];

/// The world's layers for blocks of `block` cells and a picture about `size` tall, which is a whole
/// number of them.
pub fn layers(size: u32, block: u32) -> [Layer; 5] {
    let blocks = crate::nodes::sim::grid(size.div_ceil(block));
    let picture = (blocks.0 * block, blocks.1 * block);
    [
        Layer::pair("held", Texel::Half, picture),
        Layer::pair("prev", Texel::Half, picture),
        Layer::pair("rest", Texel::Half, picture),
        Layer::pair("small", Texel::Half, (picture.0 / 4, picture.1 / 4)),
        Layer::pair("vectors", Texel::Half, blocks),
    ]
}

/// Everything one tick read.
// Each is a control of its own.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy)]
pub struct Reading {
    pub size: u32,
    pub block: u32,
    pub dt: f32,
    pub frames: f32,
    pub stretch: f32,
    pub residue: f32,
    pub breaks: bool,
    pub glides: bool,
    pub clean: bool,
    /// Cuts are shown.
    pub shows: bool,
}

impl Default for Reading {
    fn default() -> Self {
        Self {
            size: 720,
            block: 16,
            dt: 1.0 / 30.0,
            frames: 30.0,
            stretch: 1.0,
            residue: 1.0,
            breaks: false,
            glides: false,
            clean: false,
            shows: false,
        }
    }
}

/// A button and what is cabled into it.
#[derive(Default)]
struct Held {
    hand: Gate,
    cables: Holds,
}

impl Held {
    /// Whether it was down at any time in this tick, so a press between two steps is not missed.
    fn read(&mut self, id: NodeId, key: &'static str, ctx: &TickContext<'_>) -> bool {
        ctx.drop_gone(id, key, &mut self.cables);
        let mut down = self.cables.is_held();
        for (from, event) in ctx.edges_from(id, key) {
            self.cables.hear(from, event);
            down |= event.is_down();
        }
        self.hand.set(ctx.pressed(id, key));
        down || self.hand.is_down()
    }
}

#[derive(Default)]
pub struct Datamosh {
    born: bool,
    /// The part of a step that has gone by.
    owed: f64,
    steps: u64,
    /// Break or Glide was down since the last step.
    breaks: bool,
    glides: bool,
    on_break: Held,
    on_glide: Held,
    clean: Gate,
}

impl Datamosh {
    /// The passes of this tick.
    pub fn plan(&mut self, r: &Reading) -> Simulation {
        let mut passes = Vec::new();
        let finite = |x: f32, or: f32| if x.is_finite() { x } else { or };
        self.breaks |= r.breaks;
        self.glides |= r.glides;
        if self.born && r.dt > 0.0 {
            let frames = finite(r.frames, 1.0).clamp(1.0, MOST_FRAMES);
            self.owed += f64::from(r.dt) * f64::from(frames);
            // A tick that is a step to the last bit is one.
            let due = (self.owed + 1e-4).floor();
            self.owed -= due;
            let due = (due as u32).min(MOST_STEPS);
            let stretch = finite(r.stretch, 1.0).round().clamp(1.0, MOST_STRETCH) as u32;
            for _ in 0..due {
                self.step(stretch, &mut passes);
            }
            if due > 0 {
                (self.breaks, self.glides) = (false, false);
            }
        }
        if !std::mem::replace(&mut self.born, true) || r.clean {
            passes.push(Pass::of(&SHRINK).keep());
            passes.push(Pass::of(&KEEP).with_arg(1.0).keep());
            passes.push(Pass::of(&WHOLE).keep());
        }
        let residue = finite(r.residue, 1.0).clamp(0.0, 1.0);
        let numbers = [r.block as f32, residue, f32::from(u8::from(r.shows))];
        Simulation {
            layers: layers(r.size, r.block).to_vec(),
            ports: vec![("output", "held")],
            inlets: &INLETS,
            rows_up: true,
            agents: 0,
            params: PARAMS.into_iter().zip(numbers).collect(),
            table: Vec::new(),
            passes,
            steps: self.steps,
        }
    }

    /// One frame of the video.
    fn step(&mut self, stretch: u32, passes: &mut Vec<Pass>) {
        self.steps += 1;
        passes.extend([&SHRINK, &SEARCH, &JUDGE].map(Pass::of));
        let mut makes = |how: f32| passes.push(Pass::of(&MOVE).with_arg(how));
        if self.glides && !self.breaks {
            (0..stretch).for_each(|_| makes(THE_LAST));
        } else if !self.breaks {
            passes.extend([&TAKE, &REST].map(Pass::of));
            passes.push(Pass::of(&MOVE).with_arg(AS_IT_COMES));
            for _ in 1..stretch {
                passes.push(Pass::of(&MOVE).with_arg(AGAIN));
            }
        }
        passes.push(Pass::of(&KEEP));
    }
}

impl CpuNode for Datamosh {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let chosen = |key, or| ctx.option(id, key).parse().unwrap_or(or);
        let reading = Reading {
            size: chosen("size", 720),
            block: chosen("blocks", 16),
            dt: ctx.dt,
            frames: ctx.input(id, "frames") as f32,
            stretch: ctx.input(id, "stretch") as f32,
            residue: ctx.input(id, "residue") as f32,
            breaks: self.on_break.read(id, BREAK, ctx),
            glides: self.on_glide.read(id, GLIDE, ctx),
            clean: ctx.downs(id, CLEAN, &mut self.clean) > 0,
            shows: ctx.option(id, "cuts") == "show",
        };
        let sim = self.plan(&reading);
        ctx.publish_sim(id, "output", sim);
    }

    fn debug(&self) -> Option<String> {
        Some(format!("datamosh, {} frames on the GPU", self.steps))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(sim: &Simulation, kernel: &Kernel) -> usize {
        let is = |p: &&Pass| std::ptr::eq(p.kernel, kernel);
        sim.passes.iter().filter(is).count()
    }

    /// It begins with the picture whole and steps at Frames a second, whatever the ticks are.
    #[test]
    fn it_steps_at_its_own_frames() {
        let mut mosh = Datamosh::default();
        let r = Reading {
            dt: 0.01,
            ..Reading::default()
        };
        let first = mosh.plan(&r);
        assert_eq!((count(&first, &WHOLE), count(&first, &MOVE)), (1, 0));
        let steps: usize = (0..100).map(|_| count(&mosh.plan(&r), &JUDGE)).sum();
        assert_eq!(steps, 30);
        let still = mosh.plan(&Reading { dt: 0.0, ..r });
        assert!(still.passes.is_empty(), "no time, no step");
        let late = mosh.plan(&Reading { dt: 1.0, ..r });
        assert_eq!(count(&late, &JUDGE), 30);
    }

    /// Break makes no change, Glide only the last, Stretch each more than once, and Clean ends with the
    /// picture whole.
    #[test]
    fn each_control_says_what_becomes_of_a_change() {
        let mut mosh = Datamosh::default();
        let r = Reading::default();
        mosh.plan(&r);
        let broken = mosh.plan(&Reading { breaks: true, ..r });
        assert_eq!((count(&broken, &MOVE), count(&broken, &TAKE)), (0, 0));
        assert_eq!(count(&broken, &KEEP), 1, "the input goes on");
        let glides = mosh.plan(&Reading { glides: true, ..r });
        assert_eq!((count(&glides, &MOVE), count(&glides, &TAKE)), (1, 0));
        let far = mosh.plan(&Reading { stretch: 4.0, ..r });
        assert_eq!((count(&far, &MOVE), count(&far, &TAKE)), (4, 1));
        let clean = mosh.plan(&Reading { clean: true, ..r });
        assert!(std::ptr::eq(
            clean.passes.last().unwrap().kernel,
            &raw const WHOLE
        ));
    }

    /// A press that begins and ends between two steps is of the next.
    #[test]
    fn a_short_press_is_not_missed() {
        let mut mosh = Datamosh::default();
        let r = Reading {
            dt: 0.01,
            ..Reading::default()
        };
        mosh.plan(&r);
        mosh.plan(&Reading { breaks: true, ..r });
        let mut next = mosh.plan(&r);
        while count(&next, &JUDGE) == 0 {
            next = mosh.plan(&r);
        }
        assert_eq!(count(&next, &MOVE), 0);
    }

    /// The picture is a whole number of blocks and the small one a quarter of it, at every choice.
    #[test]
    fn the_layers_fit_each_other() {
        for size in [360, 540, 720, 1080] {
            for block in [8, 16, 32] {
                let [held, .., small, vectors] = layers(size, block);
                assert!(held.size.1 >= size && held.size.1 < size + block);
                assert_eq!(held.size, (vectors.size.0 * block, vectors.size.1 * block));
                assert_eq!(held.size, (small.size.0 * 4, small.size.1 * 4));
            }
        }
    }
}
