// SPDX-License-Identifier: AGPL-3.0-or-later

//! A simulation a node runs on the GPU: what its CPU half publishes, as plain data.
//!
//! A node whose state is a world too big to step on the CPU once a tick — `slimemold`'s
//! thousands of agents over a scent field, `fluid`'s motion and dye — keeps that world on the
//! GPU and steps it there with compute kernels it writes itself, the way a generator writes
//! the WGSL of its outputs. Its `tick` still runs on the CPU, because the tick is where the one
//! clock, the presses and the options are: it decides how many steps this tick's `dt` is worth,
//! what the controls say, and what a press or a new grid asks for, and publishes that as a
//! [`Simulation`] through `TickContext::publish_sim`. The renderer runs the passes in order —
//! and each **layer** a port names is bound to a consumer exactly as a CPU node's uploaded
//! frame is. Nothing comes back: no readback, no upload.
//!
//! **A world declares its layers.** Each is a named texture, or a counter per cell, of its
//! own size — a grid need not be square, and two layers of one world need not be one size —
//! and a **pair** where a kernel writes it: the side a pass reads under the layer's name and
//! the side it writes under `{name}_next`, swapped by every pass whose kernel [`Kernel::flips`]
//! the layer. What a kernel may do with a layer is its [`Texel`]'s:
//!
//! | `Texel` | a pair's `name` | a pair's `name_next` | a single layer | kept across a change of size |
//! | --- | --- | --- | --- | --- |
//! | `Half` (`rgba16float`) | `texture_2d<f32>`, sampled filtered | `texture_storage_2d<rgba16float, write>` | written only | scaled in by a linear pass |
//! | `Float` (`r32float`) | `texture_storage_2d<r32float, read_write>` | the same | read and written | resampled nearest |
//! | `Byte` (`rgba8unorm`) | `texture_2d<f32>`, sampled filtered | `texture_storage_2d<rgba8unorm, write>` | written only | scaled in by a linear pass |
//! | `Count` (`array<atomic<u32>>`) | a counter per cell | the same | the same | zero |
//!
//! `Half` is the one a world is made of where it is a picture or a smooth field: HDR, linear,
//! filterable, and what an output samples directly. WebGPU writes it only as a storage
//! texture's `write`, never `read_write`, which is why a layer a pass both reads and writes is a
//! pair. Each of the node's texture outputs names the layer it samples ([`Simulation::ports`]),
//! so several outputs of one node read one world.
//!
//! **Beside the layers every world holds** `agents: array<vec4f>` — one `vec4f` an agent, the
//! node's to mean, the first `min(old, new)` kept across a change of population — and
//! `state: array<atomic<u32>>`, [`STATE_WORDS`] words for whatever the node reduces into; two
//! linear samplers, `sim_clamp` and `sim_repeat`; one uniform struct `u` holding `u_size` and
//! `u_height` (the cells of the layer the pass runs over), `u_agents`, `u_from`, `u_to`,
//! `u_stride` (`i32`), `u_seed` (`u32`) and `u_arg` (`f32`) from the [`Pass`], then an `f32`
//! for each of the simulation's [`Simulation::params`] — `u.u_sensor` — which the renderer
//! writes, so a kernel declares none of them; `SIM_TILE`, and `sim_index(vec2i)`, a cell's place
//! in a per-cell counter. `workgroupBarrier()` is the barrier and `var<workgroup>` the shared
//! memory, and a [`Domain::Tiles`] kernel finds its workgroup and its place in it in the private
//! `sim_group`, `sim_local` and `sim_local_index`, since WGSL hands a built-in only to the entry
//! point.
//!
//! **A pass may draw.** A [`Domain::Points`] kernel is no compute kernel but a soft quad per
//! agent drawn additively into its layer — a `Half` or `Byte` one — over what the layer holds:
//! the points a particle system leaves in a long exposure, where a point several cells across
//! would race on a float texture written from compute. Its quads read the agents, the
//! numbers, the table and the inlets, and no layer, since the layer is what they draw into.
//!
//! **A short table rides with the numbers**: [`Simulation::table`], up to [`TABLE_CAP`]
//! `vec4f`s the tick hands every kernel — a color list read per agent — which a kernel reads
//! as `sim_table(i)` and `sim_table_len()`.
//!
//! **A field input is an inlet.** A node's tick has no `uv`, so a field cannot reach it; a
//! simulation node instead names [`Inlet`]s in its `NodeDef`, and the compiler writes each one
//! a module of its own that evaluates those inputs over the frame, drawn once a tick into a
//! texture at a layer's size which every kernel of the world samples as `inlet_{name}`. A world
//! with inlets steps after every Output has drawn, so an inlet reads this tick's frames and
//! every reader of the world reads the world the tick before left — see
//! [docs/rendering.md](../../docs/rendering.md#simulations).
//!
//! **Deterministic by construction.** A kernel's randomness is a hash of the invocation and
//! the pass's `seed`, which the CPU half draws from its own seeded generator; arrivals are
//! counted with integer atomics, whose sum does not depend on the order the GPU ran them in —
//! on a buffer rather than an image, because agents crowd onto the same cells and Intel's
//! typed atomics under that contention cost ten times what untyped ones do;
//! and the number of steps is a function of the `dt`s the tick was handed. The same seed and
//! the same `dt` sequence make the same world, live or in an offline render at any speed.

/// How many `uint`s `state[]` holds.
pub const STATE_WORDS: usize = 16;

/// The most `vec4f`s [`Simulation::table`] hands a kernel, in a uniform block.
pub const TABLE_CAP: usize = 256;

/// Cells on a side of the workgroup a [`Domain::Cells`] or [`Domain::Tiles`] kernel runs in,
/// which a kernel reads as `SIM_TILE`.
pub const TILE: u32 = 8;

/// Which invocations a kernel runs over, and so which function of its own it defines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Domain {
    /// One invocation per agent, `u_from` to `u_to` every `u_stride`th: the kernel defines
    /// `fn run_agent(i: i32)`.
    Agents,
    /// One invocation per cell of the kernel's [`Kernel::layer`]: `fn run_cell(c: vec2i)`.
    Cells,
    /// One invocation per cell in workgroups of [`TILE`] by [`TILE`] that share memory:
    /// `fn run_tile(c: vec2i, inside: bool)`, called for **every** invocation of a group,
    /// inside the layer or past its edge, so the kernel may call `workgroupBarrier()` — a
    /// diffusion that reads each neighborhood once into `var<workgroup>` memory rather than
    /// nine times from the image.
    Tiles,
    /// One invocation in all, for the bookkeeping between two passes over everything:
    /// `fn run_once()`.
    Once,
    /// One quad per agent, `u_from` to `u_to` every `u_stride`th, drawn into the kernel's
    /// [`Kernel::layer`] and added to what it holds — the front of a pair, which is the side
    /// the layer's readers sample. The kernel defines `fn point_of(i: i32) -> SimPoint`, where
    /// `SimPoint` is `at` (the quad's middle, 0 to 1 across the layer and up its rows, as a
    /// cell's `(c + 0.5) / size` is), `radius` (half its side in cells; none at 0 or less) and
    /// `color`, and `fn point_shade(q: vec2f, color: vec4f) -> vec4f`, what is added at `q`,
    /// −1 to 1 across the quad, of a point of that color.
    Points,
}

/// What one texel of a layer is, and so how a kernel may touch it: see the module's table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Texel {
    Half,
    Float,
    Byte,
    Count,
}

/// One named layer of a world, at the size this tick wants it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layer {
    /// What a kernel calls it, and `{name}_next` the other side of a pair.
    pub name: &'static str,
    pub texel: Texel,
    /// Cells across and down.
    pub size: (u32, u32),
    /// Two of it, swapped by a flipping pass: what a layer a pass both reads and writes is.
    pub pair: bool,
}

impl Layer {
    /// A layer a pass reads under `name` and writes under `{name}_next`.
    pub const fn pair(name: &'static str, texel: Texel, size: (u32, u32)) -> Self {
        Self {
            name,
            texel,
            size,
            pair: true,
        }
    }

    /// One of it.
    pub const fn single(name: &'static str, texel: Texel, size: (u32, u32)) -> Self {
        Self {
            name,
            texel,
            size,
            pair: false,
        }
    }
}

/// What an inlet evaluates: up to four number inputs into its red, green, blue and alpha, the
/// rest zero, or one color input whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InletReads {
    Numbers(&'static [&'static str]),
    Color(&'static str),
}

/// A simulation node's field inputs, drawn over the frame into a texture its kernels sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inlet {
    /// What a kernel calls its texture: `inlet_{name}`.
    pub name: &'static str,
    /// The layer whose size it is drawn at.
    pub layer: &'static str,
    pub reads: InletReads,
}

impl Inlet {
    /// Whether it reads the input `key`.
    pub fn takes(&self, key: &str) -> bool {
        match self.reads {
            InletReads::Numbers(keys) => keys.contains(&key),
            InletReads::Color(color) => color == key,
        }
    }
}

/// One compute kernel of a node's simulation.
///
/// A `static`, so the renderer compiles each once for the life of the run and knows it by its
/// address.
#[derive(Debug)]
pub struct Kernel {
    /// What the node calls it, for the log and a link error.
    pub name: &'static str,
    pub over: Domain,
    /// The layer whose cells a [`Domain::Cells`] or [`Domain::Tiles`] kernel runs over, or a
    /// [`Domain::Points`] kernel draws into, and whose size every kernel reads as `u_size` and
    /// `u_height`. Empty is the world's first layer.
    pub layer: &'static str,
    /// What every kernel of the node shares — its hash, its cell mapping — pasted ahead of
    /// `wgsl`.
    pub wgsl_common: &'static str,
    /// The function [`Domain`] names — `fn run_agent(i: i32)`, `fn run_cell(c: vec2i)`,
    /// `fn run_tile(c: vec2i, inside: bool)` or `fn run_once()`, or a drawing kernel's
    /// `point_of` and `point_shade` — and whatever it calls, compiled after `render::sims`'s
    /// prelude.
    pub wgsl: &'static str,
    /// The pairs swapped after this pass, so the side it wrote is the side the next one reads.
    pub flips: &'static [&'static str],
}

/// One dispatch of one kernel.
#[derive(Debug, Clone, Copy)]
pub struct Pass {
    pub kernel: &'static Kernel,
    /// The agents an [`Domain::Agents`] pass visits: `from`, then every `stride`th, short of
    /// `to`. Ignored by the other domains.
    pub from: u32,
    pub to: u32,
    pub stride: u32,
    /// What the kernel hashes its randomness from. Drawn by the CPU half, so the sequence is
    /// its seeded generator's.
    pub seed: u32,
    /// One number the pass carries for itself — a scale, a fade.
    pub arg: f32,
    /// It makes the world, or answers a press, rather than stepping it: run however late, where
    /// a live world whose kernels were long in linking lets its old steps go.
    pub kept: bool,
}

impl Pass {
    /// A pass over the whole domain, with nothing of its own.
    pub fn of(kernel: &'static Kernel) -> Self {
        Self {
            kernel,
            from: 0,
            to: u32::MAX,
            stride: 1,
            seed: 0,
            arg: 0.0,
            kept: false,
        }
    }

    /// A pass that is run however late: see [`Pass::kept`].
    #[must_use]
    pub fn keep(self) -> Self {
        Self { kept: true, ..self }
    }

    #[must_use]
    pub fn seeded(self, seed: u32) -> Self {
        Self { seed, ..self }
    }

    #[must_use]
    pub fn with_arg(self, arg: f32) -> Self {
        Self { arg, ..self }
    }

    /// Agents `from` to `to`, every `stride`th.
    #[must_use]
    pub fn over(self, from: u32, to: u32, stride: u32) -> Self {
        Self {
            from,
            to,
            stride: stride.max(1),
            ..self
        }
    }
}

impl PartialEq for Pass {
    /// The same kernel — by address, since a kernel is a `static` — over the same agents with
    /// the same seed and argument.
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.kernel, other.kernel)
            && self.from == other.from
            && self.to == other.to
            && self.stride == other.stride
            && self.seed == other.seed
            && self.arg.to_bits() == other.arg.to_bits()
            && self.kept == other.kept
    }
}

/// What a node publishes for its simulation on one tick.
///
/// The layers and the population are the world's as the tick left it; the renderer
/// reallocates to them before the passes run. The passes are this tick's work, in order, and
/// are run once: a tick that publishes none leaves the world where it is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Simulation {
    pub layers: Vec<Layer>,
    /// Which layer each of the node's texture outputs samples, by port key: the first is the
    /// port the world is published under.
    pub ports: Vec<(&'static str, &'static str)>,
    /// The node's inlets, which its kernels sample: its `NodeDef::inlets`.
    pub inlets: &'static [Inlet],
    /// Row zero of every layer is the bottom of the picture, as an Output's frame is, rather
    /// than the top, as an upload's is.
    pub rows_up: bool,
    pub agents: u32,
    /// The numbers every kernel may read, by uniform name.
    pub params: Vec<(&'static str, f32)>,
    /// What every kernel reads as `sim_table(i)`, the first [`TABLE_CAP`] of it.
    pub table: Vec<[f32; 4]>,
    pub passes: Vec<Pass>,
    /// How many steps the world has taken since it was born, for the Status box and a test.
    pub steps: u64,
}

impl Simulation {
    /// One of its layers, by name.
    pub fn layer(&self, name: &str) -> Option<&Layer> {
        self.layers.iter().find(|l| l.name == name)
    }

    /// The size of one of its layers, or nothing.
    pub fn size_of(&self, name: &str) -> (u32, u32) {
        self.layer(name).map_or((0, 0), |l| l.size)
    }
}

/// Cells across and down for a grid `short` cells on its short side in the frame's own shape,
/// [`crate::nodes::output::DEFAULT_RESOLUTION`]'s: what a world drawn into a picture is
/// gridded at, so its cells are square on screen.
pub fn grid(short: u32) -> (u32, u32) {
    let (w, h) = crate::nodes::output::DEFAULT_RESOLUTION;
    let short = short.max(1);
    if w >= h {
        (
            ((u64::from(short) * u64::from(w)).div_ceil(u64::from(h))) as u32,
            short,
        )
    } else {
        (
            short,
            ((u64::from(short) * u64::from(h)).div_ceil(u64::from(w))) as u32,
        )
    }
}
