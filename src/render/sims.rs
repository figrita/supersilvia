// SPDX-License-Identifier: AGPL-3.0-or-later

//! Worlds a node steps on the GPU, in compute kernels it writes. A world with no inlets steps
//! in the draw's **sims** phase, after the uploads and before any Output, so an Output samples
//! the world this tick left; a world with inlets steps in the coda, after every Output, its
//! inlets drawn first, so an inlet samples this tick's frames and an Output the world the tick
//! before left.
//!
//! Per world — one per node, known by the port its first layer is published on — the
//! [`World`] holds the agents in a storage buffer, a few words of state, and the **layers** the
//! node declared ([`crate::nodes::sim::Layer`]): textures and per-cell counters, each of its own
//! size, a pair where a kernel writes it. Each tick the node published runs its passes in
//! order. Nothing here knows what an agent, a scent or a velocity is. What is fixed is where
//! each kernel finds what the node declared — [`source`]'s prelude.
//!
//! **Three groups.** Group 0 is the world: the agents, the state, two samplers and every
//! layer in declaration order, the side of each pair a pass reads first. It is made once per
//! arrangement of which side of every pair is in front, and kept until the world changes
//! shape, so a pass that [`Kernel::flips`] a pair picks another group next rather than
//! anything being copied. Group 1 is one uniform struct `u` per pass — the pass's own numbers
//! (`u_size`, `u_from`, `u_seed`…) and then the simulation's [`Simulation::params`] by name,
//! in the order it lists them — and the tick's [`Simulation::table`], packed for every pass of
//! the tick into one buffer and each bound at a dynamic offset. Group 2 is the inlets, made
//! once a tick from the textures their programs drew. The struct and the declarations are written by [`source`] from the names, so a
//! kernel declares none of them and the renderer needs no reflection to fill them.
//!
//! **Pipelines are the renderer's, one per kernel**, keyed by the kernel's address, the names
//! of the numbers it is handed and the arrangement of the world it runs in. The first pass
//! naming one sends it to a thread of its own, `sim-linker`, since creating a compute pipeline
//! compiles it before it returns; a tick whose kernels — or whose inlets' programs — are not
//! all linked stays queued with the ticks after it, so a world steps late on its first frames.
//! Live, a wait longer than a few ticks lets the old steps go ([`LIVE_BACKLOG`]); a render
//! waits for every link before it steps and skips none. A kernel that
//! fails is its node's status line.
//!
//! **A drawing pass is a render pass.** A [`Domain::Points`] kernel is a vertex and a fragment
//! stage rather than a compute one: a quad per agent, instanced, added into its layer's front
//! by a blend of one and one, in a render pass of its own between the compute passes around it.
//! Its group 0 is the agents, read only, and the samplers — no layer, since one of them is the
//! target. A blend runs in the order the quads were drawn, which is the agents' order, so the
//! sum is the same every time it runs.
//!
//! **No barrier is written here.** wgpu places one between two dispatches that touch the same
//! storage resource and between a dispatch and a pass sampling what it wrote.
//!
//! **A change of shape reallocates before the passes that asked for it**, and never shows an
//! empty picture — *zero flash*: a `Half` or `Byte` layer is the old one scaled in by
//! `Shared::carry`'s linear pass, a `Float` layer the old one resampled nearest by a compute
//! pass (an `R32Float` texture is not filterable, so it is read with `textureLoad`), a counter
//! starts at zero, and a new population keeps the agents it can. A `Published` naming an old
//! texture keeps it alive through its view.

use super::UniformValue;
use super::gpu::Gpu;
use super::queue::Recording;
use super::ring::Format;
use super::shared::Shared;
use super::timing::PassTimer;
use super::{Picture, Published, Texture};
use crate::compile::Shader;
use crate::compile::wgsl::Sampler;
use crate::graph::{NodeId, PortRef};
use crate::nodes::sim::{
    Domain, Inlet, Kernel, Layer, Pass, STATE_WORDS, Simulation, TABLE_CAP, TILE, Texel,
};
use crate::nodes::{TextureFilter, TextureWrap};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::sync::{Arc, mpsc};

/// One simulated world this tick: the node's ticks of it, how a viewer samples each port it
/// publishes, and its inlets' programs.
pub struct SimJob {
    /// The port the world is published under: [`Simulation::ports`]'s first.
    pub port: PortRef,
    pub sim: Simulation,
    /// How each of the node's texture outputs is sampled, by key — carried for the reason
    /// [`super::SourceJob`] carries it.
    pub sampling: Vec<(&'static str, TextureWrap, TextureFilter)>,
    /// One per inlet the plan compiled for the node.
    pub inlets: Vec<InletJob>,
}

impl SimJob {
    /// How a port of the world is sampled: what its output declared, or the rule.
    pub fn sampling_of(&self, key: &str) -> (TextureWrap, TextureFilter) {
        self.sampling
            .iter()
            .find(|(k, _, _)| *k == key)
            .map_or((TextureWrap::Mirror, TextureFilter::Linear), |(_, w, f)| {
                (*w, *f)
            })
    }
}

/// One inlet's program this tick: `compile::wgsl::build_inlet`, and its uniforms resolved.
pub struct InletJob {
    /// The inlet's name, [`Inlet::name`].
    pub name: &'static str,
    /// The module, in every job: the renderer links it where it does not hold this source.
    pub shader: Arc<Shader>,
    pub source: u64,
    pub uniforms: Vec<(Arc<str>, UniformValue)>,
    /// No cable reaches what it reads, so it is one value everywhere: drawn as one texel,
    /// which a kernel's linear sample at any point reads whole.
    pub constant: bool,
}

/// One layer as it lies on the GPU, read back for a test. Rows as the texture is addressed.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerReadback {
    pub name: &'static str,
    pub texel: Texel,
    pub size: (u32, u32),
    /// The side a pass reads, and the other side of a pair.
    pub front: Vec<u8>,
    pub back: Option<Vec<u8>>,
}

/// What a simulation holds on the GPU, read back for a test.
#[derive(Debug, Clone, PartialEq)]
pub struct SimReadback {
    pub agents: Vec<[f32; 4]>,
    pub state: Vec<u32>,
    pub layers: Vec<LayerReadback>,
    /// Ticks still waiting for their kernels to link.
    pub queued: usize,
}

fn words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b))
        .collect()
}

impl SimReadback {
    /// One layer, by name. Panics where the world has none: a test's.
    pub fn layer(&self, name: &str) -> &LayerReadback {
        self.layers
            .iter()
            .find(|l| l.name == name)
            .unwrap_or_else(|| panic!("the world has no layer {name}"))
    }

    pub fn size(&self, name: &str) -> (u32, u32) {
        self.layer(name).size
    }

    /// A `Float` layer's values.
    pub fn floats(&self, name: &str) -> Vec<f32> {
        words(&self.layer(name).front)
            .into_iter()
            .map(f32::from_bits)
            .collect()
    }

    /// A `Count` layer's counts: the side a pass reads, and the other.
    pub fn counts(&self, name: &str) -> Vec<u32> {
        words(&self.layer(name).front)
    }

    pub fn counts_next(&self, name: &str) -> Vec<u32> {
        words(self.layer(name).back.as_deref().unwrap_or_default())
    }

    /// A `Byte` layer's texels, or any layer's bytes as they lie.
    pub fn bytes(&self, name: &str) -> Vec<u8> {
        self.layer(name).front.clone()
    }

    /// A `Half` layer's texels.
    pub fn halves(&self, name: &str) -> Vec<[f32; 4]> {
        self.layer(name)
            .front
            .as_chunks::<8>()
            .0
            .iter()
            .map(|t| {
                std::array::from_fn(|i| {
                    super::readback::half(u16::from_le_bytes([t[2 * i], t[2 * i + 1]]))
                })
            })
            .collect()
    }
}

/// Every kernel's entry point, written by [`source`].
pub const ENTRY: &str = "cs_main";

/// A drawing kernel's two entry points, written by [`source`].
pub const VERTEX_ENTRY: &str = "vs_main";
pub const FRAGMENT_ENTRY: &str = "fs_main";

/// Bytes the table's binding spans: its length, then [`TABLE_CAP`] `vec4f`s.
const TABLE_BYTES: u64 = (TABLE_CAP as u64 + 1) * 16;

/// The stages a world's numbers, table and inlets are visible to: every kernel's.
const STAGES: wgpu::ShaderStages = wgpu::ShaderStages::COMPUTE
    .union(wgpu::ShaderStages::VERTEX)
    .union(wgpu::ShaderStages::FRAGMENT);

/// Agents a workgroup of a [`Domain::Agents`] kernel runs.
const AGENT_GROUP: u32 = 64;

/// How many ticks a world may queue while its kernels link. Linking takes a fraction of a
/// second; past this something is wrong, and the oldest tick is dropped rather than the queue
/// growing for the rest of the run.
const MAX_QUEUED: usize = 1024;

/// How many of the newest ticks a live world runs whole when what it waited for has linked.
/// They all run in one draw, so a backlog of every tick would hold the picture still for as
/// long as it takes to step, and past the GPU's own time limit after a link of seconds. An
/// older tick keeps only what [`Pass::kept`] marks.
const LIVE_BACKLOG: usize = 4;

/// The pass's own numbers, first in every kernel's uniform struct.
const PASS_FIELDS: [(&str, &str); 8] = [
    ("u_size", "i32"),
    ("u_height", "i32"),
    ("u_agents", "i32"),
    ("u_from", "i32"),
    ("u_to", "i32"),
    ("u_stride", "i32"),
    ("u_seed", "u32"),
    ("u_arg", "f32"),
];

/// Bytes of one pass's uniform struct, at most: room for the pass's numbers and
/// [`MAX_PARAMS`] of the node's.
const SLOT: u64 = 256;

/// The most numbers a simulation may hand its kernels.
pub const MAX_PARAMS: usize = SLOT as usize / 4 - PASS_FIELDS.len();

/// The bindings of group 0 before the first layer's.
const FIXED: u32 = 4;

/// How a world is arranged, which is what a kernel's prelude and its pipeline's layout are
/// functions of: every layer's name, texel and whether it is a pair, and every inlet's name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Arrangement {
    pub layers: Vec<(&'static str, Texel, bool)>,
    pub inlets: Vec<&'static str>,
}

impl Arrangement {
    pub fn of(layers: &[Layer], inlets: &[Inlet]) -> Self {
        Self {
            layers: layers.iter().map(|l| (l.name, l.texel, l.pair)).collect(),
            inlets: inlets.iter().map(|i| i.name).collect(),
        }
    }
}

/// The WGSL type a layer's side is bound as.
fn binding_type(texel: Texel, pair: bool, front: bool) -> String {
    let storage = |format: &str, access: &str| format!("texture_storage_2d<{format}, {access}>");
    match texel {
        Texel::Half | Texel::Byte if pair && front => "texture_2d<f32>".to_string(),
        Texel::Half => storage("rgba16float", "write"),
        Texel::Byte => storage("rgba8unorm", "write"),
        Texel::Float => storage("r32float", "read_write"),
        Texel::Count => "array<atomic<u32>>".to_string(),
    }
}

/// The world's resources as every kernel sees them, from the arrangement: the agents, the
/// state, the samplers, the layers in group 0 and the inlets in group 2; and the private copies
/// of the built-ins a [`Domain::Tiles`] kernel reads.
fn resources(arrangement: &Arrangement) -> String {
    let mut out = String::from(
        "
@group(0) @binding(0) var<storage, read_write> agents: array<vec4f>;
@group(0) @binding(1) var<storage, read_write> state: array<atomic<u32>>;
@group(0) @binding(2) var sim_clamp: sampler;
@group(0) @binding(3) var sim_repeat: sampler;
",
    );
    let mut binding = FIXED;
    for (name, texel, pair) in &arrangement.layers {
        let sides: &[(&str, bool)] = if *pair {
            &[("", true), ("_next", false)]
        } else {
            &[("", false)]
        };
        for (suffix, front) in sides {
            let ty = binding_type(*texel, *pair, *front);
            let space = if *texel == Texel::Count {
                "<storage, read_write>"
            } else {
                ""
            };
            writeln!(
                out,
                "@group(0) @binding({binding}) var{space} {name}{suffix}: {ty};"
            )
            .unwrap();
            binding += 1;
        }
    }
    inlets(&mut out, arrangement);
    out.push_str(
        "
// The workgroup, and the invocation's place in it — `workgroup_id`, `local_invocation_id`
// and `local_invocation_index` — which WGSL hands to the entry point alone.
var<private> sim_group: vec2i;
var<private> sim_local: vec2i;
var<private> sim_local_index: i32;

// A cell's place in a per-cell counter of the layer the pass runs over.
fn sim_index(c: vec2i) -> i32 {
    return c.y * u.u_size + c.x;
}
",
    );
    out
}

/// The inlets, in group 2.
fn inlets(out: &mut String, arrangement: &Arrangement) {
    for (i, name) in arrangement.inlets.iter().enumerate() {
        writeln!(
            out,
            "@group(2) @binding({i}) var inlet_{name}: texture_2d<f32>;"
        )
        .unwrap();
    }
}

/// What a drawing kernel sees: the agents, read only, the samplers and the inlets — no layer,
/// since it draws into one — and the point it describes and the quad that point is drawn as.
fn points_resources(arrangement: &Arrangement) -> String {
    let mut out = String::from(
        "
@group(0) @binding(0) var<storage, read> agents: array<vec4f>;
@group(0) @binding(2) var sim_clamp: sampler;
@group(0) @binding(3) var sim_repeat: sampler;
",
    );
    inlets(&mut out, arrangement);
    out.push_str(
        "
// One point to draw: its middle, 0 to 1 across the layer and up its rows; half its side in
// cells, none at 0 or less; and its color, handed to `point_shade`.
struct SimPoint {
    at: vec2f,
    radius: f32,
    color: vec4f,
}

struct SimQuad {
    @builtin(position) position: vec4f,
    @location(0) q: vec2f,
    @location(1) color: vec4f,
}
",
    );
    out
}

/// The table every kernel reads, in group 1 beside the numbers: its length in the first
/// `vec4f`'s `x`, then its items.
fn table() -> String {
    format!(
        "
@group(1) @binding(1) var<uniform> sim_table_block: array<vec4f, {}>;

// How many items the tick's table holds.
fn sim_table_len() -> i32 {{
    return i32(sim_table_block[0].x);
}}

// Item `i` of the table, held to its bounds.
fn sim_table(i: i32) -> vec4f {{
    return sim_table_block[clamp(i, 0, {}) + 1];
}}
",
        TABLE_CAP + 1,
        TABLE_CAP - 1
    )
}

/// A drawing kernel's two stages: a quad per agent from `point_of`, its corners from the
/// vertex index — out past the frame where the agent is outside the pass or draws nothing —
/// and `point_shade` across it.
const POINTS_MAIN: &str = "
@vertex
fn vs_main(@builtin(vertex_index) corner: u32, @builtin(instance_index) n: u32) -> SimQuad {
    var out: SimQuad;
    let q = vec2f(f32(corner & 1u), f32(corner >> 1u)) * 2.0 - 1.0;
    out.q = q;
    out.color = vec4f(0.0);
    out.position = vec4f(2.0, 2.0, 0.0, 1.0);
    let i = u.u_from + i32(n) * u.u_stride;
    if (i >= u.u_to) {
        return out;
    }
    let p = point_of(i);
    if (!(p.radius > 0.0)) {
        return out;
    }
    let st = p.at + q * p.radius / vec2f(f32(u.u_size), f32(u.u_height));
    out.position = vec4f(st.x * 2.0 - 1.0, 1.0 - st.y * 2.0, 0.0, 1.0);
    out.color = p.color;
    return out;
}

@fragment
fn fs_main(quad: SimQuad) -> @location(0) vec4f {
    return point_shade(quad.q, quad.color);
}
";

/// The whole of one kernel's module: the uniform struct with `params` after the pass's own
/// numbers, the world's resources as `arrangement` lays them out, the node's WGSL, and an
/// entry point in its domain's workgroup that calls the function the domain names.
pub fn source(kernel: &Kernel, params: &[&str], arrangement: &Arrangement) -> String {
    let (layout, builtins, main) = match kernel.over {
        Domain::Agents => (
            format!("@workgroup_size({AGENT_GROUP})"),
            "@builtin(global_invocation_id) id: vec3u",
            "    let i = u.u_from + i32(id.x) * u.u_stride;
    if (i >= u.u_to) {
        return;
    }
    run_agent(i);",
        ),
        Domain::Cells => (
            format!("@workgroup_size({TILE}, {TILE})"),
            "@builtin(global_invocation_id) id: vec3u",
            "    let c = vec2i(id.xy);
    if (c.x >= u.u_size || c.y >= u.u_height) {
        return;
    }
    run_cell(c);",
        ),
        Domain::Tiles => (
            format!("@workgroup_size({TILE}, {TILE})"),
            "@builtin(global_invocation_id) id: vec3u,
    @builtin(workgroup_id) group: vec3u,
    @builtin(local_invocation_id) local: vec3u,
    @builtin(local_invocation_index) local_index: u32",
            "    sim_group = vec2i(group.xy);
    sim_local = vec2i(local.xy);
    sim_local_index = i32(local_index);
    let c = vec2i(id.xy);
    run_tile(c, c.x < u.u_size && c.y < u.u_height);",
        ),
        Domain::Once => ("@workgroup_size(1)".to_string(), "", "    run_once();"),
        Domain::Points => (String::new(), "", ""),
    };
    let mut out = String::from("struct Uniforms {\n");
    for (name, ty) in PASS_FIELDS {
        writeln!(out, "    {name}: {ty},").unwrap();
    }
    for name in params {
        writeln!(out, "    {name}: f32,").unwrap();
    }
    if kernel.over == Domain::Points {
        write!(
            out,
            "}}
@group(1) @binding(0) var<uniform> u: Uniforms;
{}{}
{}
{}
{POINTS_MAIN}",
            table(),
            points_resources(arrangement),
            kernel.wgsl_common,
            kernel.wgsl
        )
        .unwrap();
        return out;
    }
    write!(
        out,
        "}}
@group(1) @binding(0) var<uniform> u: Uniforms;
const SIM_TILE: i32 = {TILE};
{}{}
{}
{}
@compute {layout}
fn {ENTRY}({builtins}) {{
{main}
}}
",
        table(),
        resources(arrangement),
        kernel.wgsl_common,
        kernel.wgsl
    )
    .unwrap();
    out
}

/// The renderer's own stage for a change of size: the old `Float` layer resampled nearest into
/// the new, each new cell the old cell its center falls in — a nearest blit, which an
/// `R32Float` texture cannot be filtered for.
pub const RESAMPLE: &str = "
@group(0) @binding(0) var old_field: texture_2d<f32>;
@group(0) @binding(1) var new_field: texture_storage_2d<r32float, write>;

@compute @workgroup_size(8, 8)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    let new_size = textureDimensions(new_field);
    if (id.x >= new_size.x || id.y >= new_size.y) {
        return;
    }
    let old_size = textureDimensions(old_field);
    let at = vec2u((vec2f(id.xy) + 0.5) * vec2f(old_size) / vec2f(new_size));
    let value = textureLoad(old_field, vec2i(min(at, old_size - 1u)), 0);
    textureStore(new_field, vec2i(id.xy), value);
}
";

// ------------------------------------------------------------------------------ the kernels

/// A kernel's pipeline, by the kernel's address, the set of names its numbers were laid out
/// from and the arrangement of the world it runs in.
type Key = (usize, usize, usize);

fn address(kernel: &'static Kernel) -> usize {
    std::ptr::from_ref(kernel) as usize
}

/// A linked kernel: a compute pipeline, or a drawing kernel's render pipeline.
enum Pipeline {
    Compute(wgpu::ComputePipeline),
    Render(wgpu::RenderPipeline),
}

enum Program {
    Linking,
    Ready(Pipeline),
    Failed(String),
}

/// A kernel on its way to the linker: a compute one, or a drawing one into a layer of
/// `target`'s format.
struct Request {
    key: Key,
    name: &'static str,
    source: String,
    layout: wgpu::PipelineLayout,
    target: Option<wgpu::TextureFormat>,
}

/// The `sim-linker` thread: requests in, pipelines out.
struct Linker {
    requests: mpsc::Sender<Request>,
    linked: mpsc::Receiver<(Key, Result<Pipeline, String>)>,
}

impl Linker {
    fn spawn(gpu: &Gpu) -> Option<Self> {
        let (requests, inbox) = mpsc::channel::<Request>();
        let (outbox, linked) = mpsc::channel();
        let gpu = gpu.clone();
        let spawned = std::thread::Builder::new()
            .name("sim-linker".to_string())
            .spawn(move || {
                // Ends when the renderer drops its sender, or stops listening.
                for request in inbox {
                    let linked = link(&gpu, &request);
                    if outbox.send((request.key, linked)).is_err() {
                        break;
                    }
                }
            });
        match spawned {
            Ok(_) => Some(Self { requests, linked }),
            Err(e) => {
                log::error!("no simulation linker thread: {e}");
                None
            }
        }
    }
}

/// The blend a drawing kernel's quads are added with: one and one, color and alpha.
const ADD: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
};

/// One kernel's pipeline, or why the device refused it. Waits for the compile: the linker's.
fn link(gpu: &Gpu, request: &Request) -> Result<Pipeline, String> {
    let name = request.name;
    let device = gpu.device();
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(name),
        source: wgpu::ShaderSource::Wgsl(request.source.as_str().into()),
    });
    let pipeline = match request.target {
        None => Pipeline::Compute(device.create_compute_pipeline(
            &wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: Some(&request.layout),
                module: &module,
                entry_point: Some(ENTRY),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            },
        )),
        Some(format) => Pipeline::Render(device.create_render_pipeline(
            &wgpu::RenderPipelineDescriptor {
                label: Some(name),
                layout: Some(&request.layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(VERTEX_ENTRY),
                    buffers: &[],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..wgpu::PrimitiveState::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(FRAGMENT_ENTRY),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(ADD),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                multiview_mask: None,
                cache: None,
            },
        )),
    };
    match crate::render::adapter::block_on(scope.pop()) {
        Some(error) => Err(format!("kernel {name}: {error}")),
        None => Ok(pipeline),
    }
}

/// The layouts of one arrangement: group 0's, group 2's where it has inlets, and the
/// pipeline's over them and the uniforms' group; and a drawing kernel's group 0 and pipeline.
struct Layouts {
    world: wgpu::BindGroupLayout,
    inlets: Option<wgpu::BindGroupLayout>,
    pipeline: wgpu::PipelineLayout,
    points: wgpu::BindGroupLayout,
    points_pipeline: wgpu::PipelineLayout,
}

impl Layouts {
    fn new(gpu: &Gpu, arrangement: &Arrangement, uniforms: &wgpu::BindGroupLayout) -> Self {
        let device = gpu.device();
        let mut entries = vec![
            storage_buffer(0),
            storage_buffer(1),
            sampler_entry(2),
            sampler_entry(3),
        ];
        let mut binding = FIXED;
        for (_, texel, pair) in &arrangement.layers {
            let sides: &[bool] = if *pair { &[true, false] } else { &[false] };
            for front in sides {
                entries.push(layer_entry(binding, *texel, *pair, *front));
                binding += 1;
            }
        }
        let world = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sim world"),
            entries: &entries,
        });
        let inlets = (!arrangement.inlets.is_empty()).then(|| {
            let entries: Vec<_> = (0..arrangement.inlets.len() as u32)
                .map(sampled_entry)
                .collect();
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("sim inlets"),
                entries: &entries,
            })
        });
        let points = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sim points"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                sampler_entry(2),
                sampler_entry(3),
            ],
        });
        let layout = |label, world: &wgpu::BindGroupLayout| {
            let mut groups = vec![Some(world), Some(uniforms)];
            if let Some(inlets) = &inlets {
                groups.push(Some(inlets));
            }
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &groups,
                immediate_size: 0,
            })
        };
        let pipeline = layout("sim", &world);
        let points_pipeline = layout("sim points", &points);
        Self {
            world,
            inlets,
            pipeline,
            points,
            points_pipeline,
        }
    }
}

/// Every kernel a simulation has asked for, and every arrangement a world has had.
#[derive(Default)]
struct Kernels {
    programs: HashMap<Key, (&'static str, Program)>,
    /// Every set of names a simulation has handed its kernels, by the index a [`Key`] holds.
    param_sets: Vec<Vec<&'static str>>,
    arrangements: Vec<(Arrangement, Layouts)>,
    linker: Option<Linker>,
}

impl Kernels {
    /// The index of the set of names `params` carries, interned.
    fn set_of(&mut self, params: &[(&'static str, f32)]) -> usize {
        let same = |set: &Vec<&'static str>| {
            set.len() == params.len() && set.iter().zip(params).all(|(a, (b, _))| a == b)
        };
        if let Some(at) = self.param_sets.iter().position(same) {
            return at;
        }
        self.param_sets
            .push(params.iter().map(|(name, _)| *name).collect());
        self.param_sets.len() - 1
    }

    /// The index of `sim`'s arrangement, interned with its layouts.
    fn arrangement_of(
        &mut self,
        gpu: &Gpu,
        uniforms: &wgpu::BindGroupLayout,
        sim: &Simulation,
    ) -> usize {
        let arrangement = Arrangement::of(&sim.layers, sim.inlets);
        if let Some(at) = self
            .arrangements
            .iter()
            .position(|(a, _)| *a == arrangement)
        {
            return at;
        }
        let layouts = Layouts::new(gpu, &arrangement, uniforms);
        self.arrangements.push((arrangement, layouts));
        self.arrangements.len() - 1
    }

    /// Send every kernel `sim` names that has not been sent. Never waits.
    fn want(&mut self, gpu: &Gpu, uniforms: &wgpu::BindGroupLayout, sim: &Simulation) {
        let set = self.set_of(&sim.params);
        let arranged = self.arrangement_of(gpu, uniforms, sim);
        for pass in &sim.passes {
            let key = (address(pass.kernel), set, arranged);
            if self.programs.contains_key(&key) {
                continue;
            }
            let program = if sim.params.len() > MAX_PARAMS {
                Program::Failed(format!(
                    "kernel {}: {} numbers, of at most {MAX_PARAMS}",
                    pass.kernel.name,
                    sim.params.len()
                ))
            } else {
                if self.linker.is_none() {
                    self.linker = Linker::spawn(gpu);
                }
                let (arrangement, layouts) = &self.arrangements[arranged];
                let drawing = pass.kernel.over == Domain::Points;
                let target = drawing.then(|| target_of(pass.kernel, arrangement));
                let request = Request {
                    key,
                    name: pass.kernel.name,
                    source: source(pass.kernel, &self.param_sets[set], arrangement),
                    layout: if drawing {
                        layouts.points_pipeline.clone()
                    } else {
                        layouts.pipeline.clone()
                    },
                    target: target.flatten(),
                };
                match &self.linker {
                    Some(_) if target == Some(None) => Program::Failed(format!(
                        "kernel {}: draws only into a Half or Byte layer",
                        pass.kernel.name
                    )),
                    Some(linker) if linker.requests.send(request).is_ok() => Program::Linking,
                    _ => Program::Failed(format!("kernel {}: no linker", pass.kernel.name)),
                }
            };
            self.programs.insert(key, (pass.kernel.name, program));
        }
    }

    /// Land every link that has finished. Never waits.
    fn poll(&mut self) {
        let Some(linker) = &self.linker else {
            return;
        };
        while let Ok((key, linked)) = linker.linked.try_recv() {
            let Some((_, program)) = self.programs.get_mut(&key) else {
                continue;
            };
            *program = match linked {
                Ok(pipeline) => Program::Ready(pipeline),
                Err(e) => {
                    log::error!("simulation {e}");
                    Program::Failed(e)
                }
            };
        }
    }

    /// Whether every kernel `sim` names can run in arrangement `arranged`: `Ok(true)` when all
    /// have linked, `Ok(false)` while one is still linking, and the first failure otherwise.
    fn ready(&mut self, sim: &Simulation, arranged: usize) -> Result<bool, String> {
        let set = self.set_of(&sim.params);
        let mut all = true;
        for pass in &sim.passes {
            match self.programs.get(&(address(pass.kernel), set, arranged)) {
                Some((_, Program::Ready(_))) => {}
                Some((_, Program::Failed(e))) => return Err(e.clone()),
                Some((_, Program::Linking)) | None => all = false,
            }
        }
        Ok(all)
    }

    fn pipeline(&self, kernel: &'static Kernel, key: (usize, usize)) -> Option<&Pipeline> {
        match self.programs.get(&(address(kernel), key.0, key.1)) {
            Some((_, Program::Ready(pipeline))) => Some(pipeline),
            _ => None,
        }
    }
}

/// The format a drawing kernel draws in: its layer's, where that is one a blend can add into.
fn target_of(kernel: &Kernel, arrangement: &Arrangement) -> Option<wgpu::TextureFormat> {
    let layer = if kernel.layer.is_empty() {
        arrangement.layers.first()
    } else {
        arrangement
            .layers
            .iter()
            .find(|(n, _, _)| *n == kernel.layer)
    };
    match layer {
        Some((_, texel @ (Texel::Half | Texel::Byte), _)) => Some(format_of(*texel)),
        _ => None,
    }
}

// -------------------------------------------------------------------------------- the world

/// Bytes a counter per cell takes on a layer of `size`.
fn cell_bytes(size: (u32, u32)) -> u64 {
    u64::from(size.0) * u64::from(size.1) * 4
}

/// Bytes the agents' buffer takes for `agents` of them.
fn agent_bytes(agents: u32) -> u64 {
    u64::from(agents) * 16
}

/// A storage buffer of `bytes`, zeroed — wgpu zeroes what it allocates — and never empty,
/// since a binding of an array holds at least one element.
fn buffer(gpu: &Gpu, label: &str, bytes: u64) -> wgpu::Buffer {
    gpu.device().create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: bytes.max(16),
        usage: wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_SRC
            | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// The format a texture layer is.
fn format_of(texel: Texel) -> wgpu::TextureFormat {
    match texel {
        Texel::Half => Format::Half.texture_format(),
        Texel::Byte => Format::Byte.texture_format(),
        Texel::Float | Texel::Count => wgpu::TextureFormat::R32Float,
    }
}

/// A layer's texture, zeroed: written by the kernels, sampled by its readers, the target of a
/// change of size's carry, and read back by a test.
fn layer_texture(gpu: &Gpu, layer: &Layer) -> wgpu::Texture {
    let filterable = matches!(layer.texel, Texel::Half | Texel::Byte);
    let mut usage = wgpu::TextureUsages::STORAGE_BINDING
        | wgpu::TextureUsages::TEXTURE_BINDING
        | wgpu::TextureUsages::COPY_SRC;
    if filterable {
        usage |= wgpu::TextureUsages::RENDER_ATTACHMENT;
    }
    gpu.device().create_texture(&wgpu::TextureDescriptor {
        label: Some(layer.name),
        size: wgpu::Extent3d {
            width: layer.size.0.max(1),
            height: layer.size.1.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: format_of(layer.texel),
        usage,
        view_formats: &[],
    })
}

fn view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// The stage [`RESAMPLE`] runs in.
struct Resample {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

impl Resample {
    fn new(gpu: &Gpu) -> Self {
        let device = gpu.device();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sim resample"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::R32Float,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sim resample"),
            source: wgpu::ShaderSource::Wgsl(RESAMPLE.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sim resample"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("sim resample"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some(ENTRY),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });
        Self { pipeline, layout }
    }

    /// Record `from` resampled into `to`, which is `size`.
    fn record(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        from: &wgpu::TextureView,
        to: &wgpu::TextureView,
        size: (u32, u32),
    ) {
        let group = gpu.device().create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sim resample"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(from),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(to),
                },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("sim resample"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(size.0.div_ceil(TILE), size.1.div_ceil(TILE), 1);
    }
}

fn storage_buffer(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: false },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: STAGES,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

fn sampled_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: STAGES,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

/// One side of a layer at `binding`, as [`binding_type`] declares it.
fn layer_entry(binding: u32, texel: Texel, pair: bool, front: bool) -> wgpu::BindGroupLayoutEntry {
    let storage = |access, format| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::StorageTexture {
            access,
            format,
            view_dimension: wgpu::TextureViewDimension::D2,
        },
        count: None,
    };
    match texel {
        Texel::Half | Texel::Byte if pair && front => sampled_entry(binding),
        Texel::Half | Texel::Byte => {
            storage(wgpu::StorageTextureAccess::WriteOnly, format_of(texel))
        }
        Texel::Float => storage(
            wgpu::StorageTextureAccess::ReadWrite,
            wgpu::TextureFormat::R32Float,
        ),
        Texel::Count => storage_buffer(binding),
    }
}

/// One layer on the GPU: its textures, or its counters, one or two of them.
struct LayerGpu {
    decl: Layer,
    textures: Vec<wgpu::Texture>,
    views: Vec<wgpu::TextureView>,
    counters: Vec<wgpu::Buffer>,
    /// Which of a pair a pass reads: `views[front]` is `name`.
    front: usize,
}

impl LayerGpu {
    /// A layer as declared, all of it zero.
    fn new(gpu: &Gpu, decl: Layer) -> Self {
        let sides = if decl.pair { 2 } else { 1 };
        let (textures, counters) = if decl.texel == Texel::Count {
            (
                Vec::new(),
                (0..sides)
                    .map(|_| buffer(gpu, decl.name, cell_bytes(decl.size)))
                    .collect(),
            )
        } else {
            (
                (0..sides).map(|_| layer_texture(gpu, &decl)).collect(),
                Vec::new(),
            )
        };
        let views = textures.iter().map(view).collect();
        Self {
            decl,
            textures,
            views,
            counters,
            front: 0,
        }
    }

    fn back(&self) -> usize {
        if self.decl.pair { 1 - self.front } else { 0 }
    }

    /// The resource a binding names for one side, `front` or the other.
    fn resource(&self, front: bool) -> wgpu::BindingResource<'_> {
        let side = if front { self.front } else { self.back() };
        match self.decl.texel {
            Texel::Count => self.counters[side].as_entire_binding(),
            _ => wgpu::BindingResource::TextureView(&self.views[side]),
        }
    }
}

/// One world on the GPU.
struct World {
    agents: u32,
    agent_buffer: wgpu::Buffer,
    state_buffer: wgpu::Buffer,
    layers: Vec<LayerGpu>,
    /// Which arrangement it is in: an index into [`Kernels::arrangements`].
    arranged: usize,
    /// Group 0 by which side of each pair is in front, a bit a layer.
    groups: HashMap<u64, wgpu::BindGroup>,
    /// A drawing pass's group 0.
    points_group: Option<wgpu::BindGroup>,
    ports: Vec<(&'static str, &'static str)>,
    sampling: Vec<(&'static str, Sampler)>,
    rows_up: bool,
    inlets: &'static [Inlet],
    /// Ticks published and not yet run, oldest first.
    queued: VecDeque<Simulation>,
}

impl World {
    /// A world of this shape, all of it zero.
    fn new(gpu: &Gpu, sim: &Simulation, arranged: usize) -> Self {
        Self {
            agents: sim.agents,
            agent_buffer: buffer(gpu, "sim agents", agent_bytes(sim.agents)),
            state_buffer: buffer(gpu, "sim state", STATE_WORDS as u64 * 4),
            layers: sim.layers.iter().map(|l| LayerGpu::new(gpu, *l)).collect(),
            arranged,
            groups: HashMap::new(),
            points_group: None,
            ports: sim.ports.clone(),
            sampling: Vec::new(),
            rows_up: sim.rows_up,
            inlets: sim.inlets,
            queued: VecDeque::new(),
        }
    }

    fn layer(&self, name: &str) -> Option<&LayerGpu> {
        self.layers.iter().find(|l| l.decl.name == name)
    }

    /// The shape a tick leaves the world in, to compare.
    fn shape_of(sim: &Simulation) -> (Vec<Layer>, u32) {
        (sim.layers.clone(), sim.agents)
    }

    fn shape(&self) -> (Vec<Layer>, u32) {
        (self.layers.iter().map(|l| l.decl).collect(), self.agents)
    }

    /// Queue one tick of this world, and take the sampling its ports declare. `live` lets the
    /// steps of a tick more than [`LIVE_BACKLOG`] old go; a render keeps every one.
    fn publish(&mut self, job: &SimJob, live: bool) {
        self.sampling = job
            .sim
            .ports
            .iter()
            .map(|(key, _)| {
                let (wrap, filter) = job.sampling_of(key);
                (*key, Sampler::of(wrap, filter))
            })
            .collect();
        self.ports.clone_from(&job.sim.ports);
        self.rows_up = job.sim.rows_up;
        self.inlets = job.sim.inlets;
        let sim = &job.sim;
        let unchanged = self
            .queued
            .back()
            .map_or_else(|| self.shape(), World::shape_of)
            == World::shape_of(sim);
        if sim.passes.is_empty() && unchanged {
            return;
        }
        if self.queued.len() >= MAX_QUEUED {
            log::warn!("a simulation's kernels have not linked: dropping its oldest tick");
            self.queued.pop_front();
        }
        self.queued.push_back(sim.clone());
        if live && let Some(old) = self.queued.len().checked_sub(LIVE_BACKLOG + 1) {
            let made: Vec<Simulation> = self
                .queued
                .drain(..=old)
                .filter_map(|mut sim| {
                    sim.passes.retain(|p| p.kept);
                    (!sim.passes.is_empty()).then_some(sim)
                })
                .collect();
            for sim in made.into_iter().rev() {
                self.queued.push_front(sim);
            }
        }
    }

    /// Take every queued tick whose kernels have linked, oldest first, stopping at the first
    /// that must wait. A kernel that failed empties the queue and says why.
    fn take_ready(
        &mut self,
        kernels: &mut Kernels,
        gpu: &Gpu,
        uniforms: &wgpu::BindGroupLayout,
    ) -> Result<Vec<Simulation>, String> {
        let mut ready = Vec::new();
        while let Some(sim) = self.queued.front() {
            let arranged = kernels.arrangement_of(gpu, uniforms, sim);
            match kernels.ready(sim, arranged) {
                Ok(true) => {}
                Ok(false) => break,
                Err(e) => {
                    self.queued.clear();
                    return Err(e);
                }
            }
            ready.extend(self.queued.pop_front());
        }
        Ok(ready)
    }

    /// Make the world the shape `sim` declares, keeping what can be kept, recording the copies
    /// into `encoder`. What is replaced is dropped here; wgpu keeps it until the commands naming
    /// it have run, and a `Published` naming an old texture keeps that one for as long as it is
    /// held.
    fn reshape(
        &mut self,
        gpu: &Gpu,
        shared: &Shared,
        resample: &Resample,
        encoder: &mut wgpu::CommandEncoder,
        sim: &Simulation,
        arranged: usize,
    ) {
        let mut changed = arranged != self.arranged;
        self.arranged = arranged;
        let mut kept: Vec<LayerGpu> = Vec::with_capacity(sim.layers.len());
        let mut old: Vec<LayerGpu> = std::mem::take(&mut self.layers);
        for decl in &sim.layers {
            let at = old.iter().position(|l| l.decl.name == decl.name);
            match at.map(|i| old.swap_remove(i)) {
                Some(same) if same.decl == *decl => kept.push(same),
                was => {
                    changed = true;
                    let fresh = LayerGpu::new(gpu, *decl);
                    if let Some(was) = was.filter(|w| w.decl.texel == decl.texel) {
                        carry(gpu, shared, resample, encoder, &was, &fresh);
                    }
                    kept.push(fresh);
                }
            }
        }
        changed |= !old.is_empty();
        self.layers = kept;
        if sim.agents != self.agents {
            let fresh = buffer(gpu, "sim agents", agent_bytes(sim.agents));
            let kept = agent_bytes(sim.agents.min(self.agents));
            if kept > 0 {
                encoder.copy_buffer_to_buffer(&self.agent_buffer, 0, &fresh, 0, kept);
            }
            self.agent_buffer = fresh;
            self.agents = sim.agents;
            changed = true;
        }
        if changed {
            self.groups.clear();
            self.points_group = None;
        }
    }

    /// Which side of every pair is in front, a bit a layer: the key of group 0.
    fn fronts(&self) -> u64 {
        self.layers
            .iter()
            .enumerate()
            .fold(0, |bits, (i, l)| bits | ((l.front as u64) << i))
    }

    /// Group 0 as the world stands, made the first time it stands so.
    fn group(
        &mut self,
        gpu: &Gpu,
        samplers: &Samplers,
        layout: &wgpu::BindGroupLayout,
    ) -> wgpu::BindGroup {
        let key = self.fronts();
        if let Some(group) = self.groups.get(&key) {
            return group.clone();
        }
        let mut entries = vec![
            wgpu::BindGroupEntry {
                binding: 0,
                resource: self.agent_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: self.state_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(&samplers.clamp),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(&samplers.repeat),
            },
        ];
        let mut binding = FIXED;
        for layer in &self.layers {
            let sides: &[bool] = if layer.decl.pair {
                &[true, false]
            } else {
                &[true]
            };
            for front in sides {
                entries.push(wgpu::BindGroupEntry {
                    binding,
                    resource: layer.resource(*front),
                });
                binding += 1;
            }
        }
        let group = gpu.device().create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sim world"),
            layout,
            entries: &entries,
        });
        self.groups.insert(key, group.clone());
        group
    }

    /// The layer a kernel runs over or draws into: the one it names, or the first.
    fn over(&self, kernel: &Kernel) -> Option<&LayerGpu> {
        if kernel.layer.is_empty() {
            self.layers.first()
        } else {
            self.layer(kernel.layer)
        }
    }

    /// The agents a pass visits, `from` and `to`, held to the population.
    fn visits(&self, pass: &Pass) -> (u32, u32) {
        let to = pass.to.min(self.agents);
        (pass.from.min(to), to)
    }

    /// A pass's numbers into the next slot, over a layer of `size`, and the slot's offset.
    fn slot(
        &self,
        size: (u32, u32),
        pass: &Pass,
        params: &[(&'static str, f32)],
        slots: &mut Slots<'_>,
    ) -> u32 {
        let (from, to) = self.visits(pass);
        let words: [[u8; 4]; 8] = [
            (size.0 as i32).to_le_bytes(),
            (size.1 as i32).to_le_bytes(),
            (self.agents as i32).to_le_bytes(),
            (from as i32).to_le_bytes(),
            (to as i32).to_le_bytes(),
            (pass.stride.max(1) as i32).to_le_bytes(),
            pass.seed.to_le_bytes(),
            pass.arg.to_le_bytes(),
        ];
        slots.push(
            words
                .into_iter()
                .chain(params.iter().map(|(_, v)| v.to_le_bytes())),
        )
    }

    /// Swap the pairs a pass's kernel flips.
    fn flip(&mut self, kernel: &Kernel) {
        for name in kernel.flips {
            if let Some(layer) = self.layers.iter_mut().find(|l| l.decl.name == *name)
                && layer.decl.pair
            {
                layer.front = 1 - layer.front;
            }
        }
    }

    /// One pass: its numbers into `bytes` at the next slot, and the dispatch over its domain
    /// with the world bound the way round its pairs say.
    #[allow(clippy::too_many_arguments)]
    fn dispatch(
        &mut self,
        gpu: &Gpu,
        samplers: &Samplers,
        compute: &mut wgpu::ComputePass<'_>,
        pipeline: &wgpu::ComputePipeline,
        layouts: &Layouts,
        inlets: Option<&wgpu::BindGroup>,
        pass: &Pass,
        params: &[(&'static str, f32)],
        slots: &mut Slots<'_>,
    ) {
        let size = self.over(pass.kernel).map_or((1, 1), |l| l.decl.size);
        let groups = match pass.kernel.over {
            Domain::Agents => {
                let (from, to) = self.visits(pass);
                let visited = (to - from).div_ceil(pass.stride.max(1));
                (visited.div_ceil(AGENT_GROUP), 1)
            }
            Domain::Cells | Domain::Tiles => (size.0.div_ceil(TILE), size.1.div_ceil(TILE)),
            Domain::Once => (1, 1),
            Domain::Points => (0, 0),
        };
        if groups.0 > 0 && groups.1 > 0 {
            let offset = self.slot(size, pass, params, slots);
            let world = self.group(gpu, samplers, &layouts.world);
            compute.set_pipeline(pipeline);
            compute.set_bind_group(0, &world, &[]);
            compute.set_bind_group(1, slots.group, &[offset, slots.table]);
            if let Some(inlets) = inlets {
                compute.set_bind_group(2, inlets, &[]);
            }
            compute.dispatch_workgroups(groups.0, groups.1, 1);
        }
        self.flip(pass.kernel);
    }

    /// One drawing pass: its numbers into the next slot, and a quad per agent it visits added
    /// into its layer's front, in a render pass of its own.
    #[allow(clippy::too_many_arguments)]
    fn draw(
        &mut self,
        gpu: &Gpu,
        samplers: &Samplers,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::RenderPipeline,
        layouts: &Layouts,
        inlets: Option<&wgpu::BindGroup>,
        pass: &Pass,
        params: &[(&'static str, f32)],
        slots: &mut Slots<'_>,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let (from, to) = self.visits(pass);
        let quads = (to - from).div_ceil(pass.stride.max(1));
        let target = self
            .over(pass.kernel)
            .and_then(|l| Some((l.decl.size, l.views.get(l.front)?.clone())));
        if let Some((size, target)) = target.filter(|_| quads > 0) {
            let offset = self.slot(size, pass, params, slots);
            let group = self.points_group(gpu, samplers, &layouts.points);
            let mut draw = super::shared::begin_timed(
                encoder,
                &target,
                wgpu::LoadOp::Load,
                "sim points",
                timestamps,
            );
            draw.set_pipeline(pipeline);
            draw.set_bind_group(0, &group, &[]);
            draw.set_bind_group(1, slots.group, &[offset, slots.table]);
            if let Some(inlets) = inlets {
                draw.set_bind_group(2, inlets, &[]);
            }
            draw.draw(0..4, 0..quads);
        }
        self.flip(pass.kernel);
    }

    /// A drawing pass's group 0, the agents and the samplers, made the first time it is asked
    /// for after the agents' buffer changed.
    fn points_group(
        &mut self,
        gpu: &Gpu,
        samplers: &Samplers,
        layout: &wgpu::BindGroupLayout,
    ) -> wgpu::BindGroup {
        self.points_group
            .get_or_insert_with(|| {
                gpu.device().create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("sim points"),
                    layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: self.agent_buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(&samplers.clamp),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::Sampler(&samplers.repeat),
                        },
                    ],
                })
            })
            .clone()
    }

    /// What the world holds, read back and waited for.
    fn read(&self, gpu: &Gpu) -> SimReadback {
        let layers = self
            .layers
            .iter()
            .map(|l| {
                let side = |i: usize| match l.decl.texel {
                    Texel::Count => read_buffer(gpu, &l.counters[i], cell_bytes(l.decl.size)),
                    _ => super::readback::read_texture(gpu, &l.textures[i]),
                };
                LayerReadback {
                    name: l.decl.name,
                    texel: l.decl.texel,
                    size: l.decl.size,
                    front: side(l.front),
                    back: l.decl.pair.then(|| side(l.back())),
                }
            })
            .collect();
        let agents = words(&read_buffer(
            gpu,
            &self.agent_buffer,
            agent_bytes(self.agents),
        ))
        .as_chunks::<4>()
        .0
        .iter()
        .map(|a| a.map(f32::from_bits))
        .collect();
        SimReadback {
            agents,
            state: words(&read_buffer(
                gpu,
                &self.state_buffer,
                STATE_WORDS as u64 * 4,
            )),
            layers,
            queued: self.queued.len(),
        }
    }
}

/// `was`'s front carried into `into`'s, at `into`'s size: scaled by the linear carry, or
/// resampled nearest for a `Float`; a counter starts again at zero.
fn carry(
    gpu: &Gpu,
    shared: &Shared,
    resample: &Resample,
    encoder: &mut wgpu::CommandEncoder,
    was: &LayerGpu,
    into: &LayerGpu,
) {
    let (Some(from), Some(to)) = (was.views.get(was.front), into.views.first()) else {
        return;
    };
    match into.decl.texel {
        Texel::Half => shared.carry(
            gpu,
            encoder,
            (from, was.decl.size),
            to,
            into.decl.size,
            Format::Half,
        ),
        Texel::Byte => shared.carry(
            gpu,
            encoder,
            (from, was.decl.size),
            to,
            into.decl.size,
            Format::Byte,
        ),
        Texel::Float => resample.record(gpu, encoder, from, to, into.decl.size),
        Texel::Count => {}
    }
}

/// `bytes` of a buffer, copied out and waited for. A test's.
fn read_buffer(gpu: &Gpu, buffer: &wgpu::Buffer, bytes: u64) -> Vec<u8> {
    if bytes == 0 {
        return Vec::new();
    }
    let staging = gpu.device().create_buffer(&wgpu::BufferDescriptor {
        label: Some("sim read"),
        size: bytes,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = gpu
        .device()
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("sim read"),
        });
    encoder.copy_buffer_to_buffer(buffer, 0, &staging, 0, bytes);
    let ticket = gpu.submit([encoder.finish()]);
    staging.slice(..).map_async(wgpu::MapMode::Read, |r| {
        r.expect("the staging buffer maps");
    });
    gpu.wait(&ticket, super::QUEUE_WAIT)
        .expect("the GPU finishes a read");
    gpu.device()
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("the device polls");
    let out = staging
        .slice(..)
        .get_mapped_range()
        .expect("the staging buffer is mapped")
        .to_vec();
    staging.unmap();
    out
}

// ---------------------------------------------------------------------------------- the phase

/// The two samplers every world binds: linear, clamped to the edge and repeating.
struct Samplers {
    clamp: wgpu::Sampler,
    repeat: wgpu::Sampler,
}

impl Samplers {
    fn new(gpu: &Gpu) -> Self {
        let linear = |mode, label| {
            gpu.device().create_sampler(&wgpu::SamplerDescriptor {
                label: Some(label),
                address_mode_u: mode,
                address_mode_v: mode,
                address_mode_w: mode,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..wgpu::SamplerDescriptor::default()
            })
        };
        Self {
            clamp: linear(wgpu::AddressMode::ClampToEdge, "sim clamp"),
            repeat: linear(wgpu::AddressMode::Repeat, "sim repeat"),
        }
    }
}

/// The tick's uniform slots as a run fills them: the group binding them, the bytes so far,
/// the bytes between two slots, and where the table of the tick being run starts.
struct Slots<'a> {
    group: &'a wgpu::BindGroup,
    bytes: &'a mut Vec<u8>,
    stride: u64,
    table: u32,
}

impl Slots<'_> {
    /// The next slot from `words`, its offset.
    fn push(&mut self, words: impl IntoIterator<Item = [u8; 4]>) -> u32 {
        let offset = self.bytes.len();
        for word in words {
            self.bytes.extend_from_slice(&word);
        }
        let used = (self.bytes.len() - offset) as u64;
        self.bytes
            .resize(offset + used.next_multiple_of(self.stride) as usize, 0);
        offset as u32
    }

    /// One tick's table as its slots, laid down as [`table`] reads it, and where it starts.
    fn push_table(&mut self, table: &[[f32; 4]]) {
        let items = &table[..table.len().min(TABLE_CAP)];
        let head = [items.len() as f32, 0.0, 0.0, 0.0];
        let words = std::iter::once(&head)
            .chain(items)
            .flat_map(|item| item.map(f32::to_le_bytes));
        self.table = self.push(words);
    }
}

/// Bytes one tick's table lays down: its length, then its items.
fn table_bytes(table: &[[f32; 4]]) -> u64 {
    16 * (1 + table.len().min(TABLE_CAP) as u64)
}

/// The tick's uniform buffer, one slot a pass, and the group binding it.
struct Uniforms {
    buffer: wgpu::Buffer,
    group: wgpu::BindGroup,
    capacity: u64,
}

/// Every world, by the port it is published under.
pub struct Sims {
    worlds: HashMap<PortRef, World>,
    /// The live worlds, put aside while a render grows worlds of its own: [`Sims::park`].
    parked: Option<HashMap<PortRef, World>>,
    kernels: Kernels,
    uniform_layout: wgpu::BindGroupLayout,
    resample: Resample,
    samplers: Samplers,
    uniforms: Option<Uniforms>,
    /// Bytes between two passes' slots: [`SLOT`] rounded up to the device's offset alignment.
    stride: u64,
    /// The tick's uniforms: every run's, each range put up as it is recorded.
    bytes: Vec<u8>,
}

impl Sims {
    pub fn new(gpu: &Gpu) -> Self {
        let device = gpu.device();
        let dynamic = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: STAGES,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: None,
            },
            count: None,
        };
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sim uniforms"),
            entries: &[dynamic(0), dynamic(1)],
        });
        let alignment = u64::from(device.limits().min_uniform_buffer_offset_alignment);
        Self {
            worlds: HashMap::new(),
            parked: None,
            kernels: Kernels::default(),
            uniform_layout,
            resample: Resample::new(gpu),
            samplers: Samplers::new(gpu),
            uniforms: None,
            stride: SLOT.next_multiple_of(alignment.max(1)),
            bytes: Vec::new(),
        }
    }

    /// Take this tick's jobs: make, let go of and queue every world, send its kernels to link,
    /// and step every world with no inlets into `recording`. A kernel that failed to link is
    /// its node's entry in `errors`. The worlds with inlets wait for [`Sims::step_late`].
    pub fn sync(
        &mut self,
        gpu: &Gpu,
        shared: &Shared,
        recording: &mut Recording,
        jobs: &[SimJob],
        errors: &mut HashMap<NodeId, String>,
        mut timer: Option<&mut PassTimer>,
    ) {
        let named: HashSet<PortRef> = jobs.iter().map(|j| j.port).collect();
        self.worlds.retain(|port, _| named.contains(port));
        // The live worlds are put aside for as long as a render runs.
        let live = self.parked.is_none();
        for job in jobs {
            if !self.worlds.contains_key(&job.port) {
                let arranged = self
                    .kernels
                    .arrangement_of(gpu, &self.uniform_layout, &job.sim);
                self.worlds
                    .insert(job.port, World::new(gpu, &job.sim, arranged));
            }
            if let Some(world) = self.worlds.get_mut(&job.port) {
                world.publish(job, live);
            }
        }

        // Send what the queues name and land what has linked.
        let queued: Vec<Simulation> = self
            .worlds
            .values()
            .flat_map(|w| w.queued.iter().cloned())
            .collect();
        for sim in &queued {
            self.kernels.want(gpu, &self.uniform_layout, sim);
        }
        self.kernels.poll();
        let slots: u64 = queued.iter().map(|s| self.slots_of(s)).sum();
        self.make_room(gpu, slots);
        self.bytes.clear();

        for job in jobs.iter().filter(|j| j.sim.inlets.is_empty()) {
            self.step(
                gpu,
                shared,
                recording.encoder(),
                job.port,
                &[],
                true,
                errors,
                timer.as_deref_mut(),
            );
        }
    }

    /// Send every kernel `sims` name to link, land what has linked, and say whether none is
    /// still on its way: each has a pipeline, or has failed and will never have one.
    pub fn link<'a>(&mut self, gpu: &Gpu, sims: impl Iterator<Item = &'a Simulation>) -> bool {
        self.kernels.poll();
        let mut all = true;
        for sim in sims {
            self.kernels.want(gpu, &self.uniform_layout, sim);
            let arranged = self.kernels.arrangement_of(gpu, &self.uniform_layout, sim);
            all &= !matches!(self.kernels.ready(sim, arranged), Ok(false));
        }
        all
    }

    /// Step one world with inlets, its inlets' textures drawn this tick as `inlets` names
    /// them; `ready` says whether every one of their programs has linked, and a world waits
    /// for them as for its kernels.
    #[allow(clippy::too_many_arguments)]
    pub fn step_late(
        &mut self,
        gpu: &Gpu,
        shared: &Shared,
        encoder: &mut wgpu::CommandEncoder,
        port: PortRef,
        inlets: &[(&'static str, wgpu::TextureView)],
        ready: bool,
        errors: &mut HashMap<NodeId, String>,
        timer: Option<&mut PassTimer>,
    ) {
        self.step(gpu, shared, encoder, port, inlets, ready, errors, timer);
    }

    /// Run every queued tick of one world that can run.
    #[allow(clippy::too_many_arguments)]
    fn step(
        &mut self,
        gpu: &Gpu,
        shared: &Shared,
        encoder: &mut wgpu::CommandEncoder,
        port: PortRef,
        inlets: &[(&'static str, wgpu::TextureView)],
        ready: bool,
        errors: &mut HashMap<NodeId, String>,
        mut timer: Option<&mut PassTimer>,
    ) {
        let Self {
            worlds,
            kernels,
            uniform_layout,
            resample,
            samplers,
            uniforms,
            stride,
            bytes,
            ..
        } = self;
        let Some(world) = worlds.get_mut(&port) else {
            return;
        };
        if !ready {
            return;
        }
        let ticks = match world.take_ready(kernels, gpu, uniform_layout) {
            Ok(ticks) => {
                errors.remove(&port.node);
                ticks
            }
            Err(e) => {
                errors.insert(port.node, e);
                return;
            }
        };
        let Some(uniforms) = uniforms.as_ref() else {
            return;
        };
        let start = bytes.len();
        let mut slots = Slots {
            group: &uniforms.group,
            bytes,
            stride: *stride,
            table: 0,
        };
        for sim in ticks {
            let set = kernels.set_of(&sim.params);
            let arranged = kernels.arrangement_of(gpu, uniform_layout, &sim);
            world.reshape(gpu, shared, resample, encoder, &sim, arranged);
            if sim.passes.is_empty() {
                continue;
            }
            let layouts = &kernels.arrangements[arranged].1;
            let inlet_group = layouts.inlets.as_ref().map(|layout| {
                let entries: Vec<_> = world
                    .inlets
                    .iter()
                    .enumerate()
                    .map(|(i, inlet)| wgpu::BindGroupEntry {
                        binding: i as u32,
                        resource: wgpu::BindingResource::TextureView(
                            inlets
                                .iter()
                                .find(|(name, _)| *name == inlet.name)
                                .map_or(shared.black(), |(_, v)| v),
                        ),
                    })
                    .collect();
                gpu.device().create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("sim inlets"),
                    layout,
                    entries: &entries,
                })
            });
            // Within the uniform buffer the tick sized, a table's span short of its end: a tick
            // queued since is run on a later draw.
            let room = uniforms.capacity.saturating_sub(TABLE_BYTES) / *stride;
            let wants = sim.passes.len() as u64 + table_bytes(&sim.table).div_ceil(*stride);
            if (slots.bytes.len() as u64) / *stride + wants > room {
                world.queued.push_front(sim);
                break;
            }
            slots.push_table(&sim.table);
            // The passes in runs: a run of compute passes in one compute pass, and each
            // drawing pass in a render pass of its own.
            let mut rest = sim.passes.as_slice();
            while let Some(first) = rest.first() {
                let drawing = first.kernel.over == Domain::Points;
                let run = rest
                    .iter()
                    .position(|p| (p.kernel.over == Domain::Points) != drawing)
                    .unwrap_or(rest.len());
                let (now, later) = rest.split_at(run);
                rest = later;
                if drawing {
                    for pass in now {
                        let Some(Pipeline::Render(pipeline)) =
                            kernels.pipeline(pass.kernel, (set, arranged))
                        else {
                            continue;
                        };
                        let timestamps = timer
                            .as_deref_mut()
                            .and_then(|t| t.render(Some(port.node), pass.kernel.name));
                        world.draw(
                            gpu,
                            samplers,
                            encoder,
                            pipeline,
                            layouts,
                            inlet_group.as_ref(),
                            pass,
                            &sim.params,
                            &mut slots,
                            timestamps,
                        );
                    }
                    continue;
                }
                // Timed, each dispatch is a compute pass of its own, its timestamps either
                // side of it.
                if let Some(timer) = timer.as_deref_mut() {
                    for pass in now {
                        let Some(Pipeline::Compute(pipeline)) =
                            kernels.pipeline(pass.kernel, (set, arranged))
                        else {
                            continue;
                        };
                        let mut compute =
                            encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                                label: Some(pass.kernel.name),
                                timestamp_writes: timer.compute(Some(port.node), pass.kernel.name),
                            });
                        world.dispatch(
                            gpu,
                            samplers,
                            &mut compute,
                            pipeline,
                            layouts,
                            inlet_group.as_ref(),
                            pass,
                            &sim.params,
                            &mut slots,
                        );
                    }
                    continue;
                }
                let mut compute = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("sim"),
                    timestamp_writes: None,
                });
                for pass in now {
                    let Some(Pipeline::Compute(pipeline)) =
                        kernels.pipeline(pass.kernel, (set, arranged))
                    else {
                        continue;
                    };
                    world.dispatch(
                        gpu,
                        samplers,
                        &mut compute,
                        pipeline,
                        layouts,
                        inlet_group.as_ref(),
                        pass,
                        &sim.params,
                        &mut slots,
                    );
                }
            }
        }
        if slots.bytes.len() > start {
            gpu.queue()
                .write_buffer(&uniforms.buffer, start as u64, &slots.bytes[start..]);
        }
    }

    /// A uniform buffer with room for `slots` slots, and a table's span past the last of them,
    /// growing it where it has too little.
    fn make_room(&mut self, gpu: &Gpu, slots: u64) {
        let needed = slots.max(1) * self.stride + TABLE_BYTES;
        if self.uniforms.as_ref().is_some_and(|u| u.capacity >= needed) {
            return;
        }
        let capacity = needed.next_power_of_two().max(self.stride * 16);
        let buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some("sim uniforms"),
            size: capacity,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let span = |binding, size| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &buffer,
                offset: 0,
                size: wgpu::BufferSize::new(size),
            }),
        };
        let group = gpu.device().create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sim uniforms"),
            layout: &self.uniform_layout,
            entries: &[span(0, SLOT), span(1, TABLE_BYTES)],
        });
        self.uniforms = Some(Uniforms {
            buffer,
            group,
            capacity,
        });
    }

    /// The slots one tick of a world takes: one a pass, and its table's.
    fn slots_of(&self, sim: &Simulation) -> u64 {
        sim.passes.len() as u64 + table_bytes(&sim.table).div_ceil(self.stride)
    }

    /// The size of one layer of the world published under `port`, where there is one.
    pub fn layer_size(&self, port: PortRef, layer: &str) -> Option<(u32, u32)> {
        self.worlds.get(&port)?.layer(layer).map(|l| l.decl.size)
    }

    /// Every port's layer, as it stands: what a draw's texture binding looks up first.
    pub fn views(&self) -> impl Iterator<Item = (PortRef, wgpu::TextureView)> + '_ {
        self.worlds.iter().flat_map(|(home, world)| {
            world.ports.iter().filter_map(move |(key, layer)| {
                let layer = world.layer(layer)?;
                let view = layer.views.get(layer.front)?;
                Some((PortRef::new(home.node, key), view.clone()))
            })
        })
    }

    /// Put every port's layer into `out`, with the sampler its output declared. Row zero of a
    /// layer is the top of its picture as an upload's is (`flip`), unless the world says its
    /// rows go up.
    pub fn publish(&self, out: &mut Published) {
        for (home, world) in &self.worlds {
            for (key, layer) in &world.ports {
                let Some(layer) = world.layer(layer) else {
                    continue;
                };
                let (Some(texture), Some(view)) = (
                    layer.textures.get(layer.front),
                    layer.views.get(layer.front),
                ) else {
                    continue;
                };
                let sampler = world
                    .sampling
                    .iter()
                    .find(|(k, _)| k == key)
                    .map_or(Sampler::MirrorLinear, |(_, s)| *s);
                out.sources.insert(
                    PortRef::new(home.node, key),
                    Picture {
                        texture: Texture::new(texture.clone(), view.clone()),
                        width: layer.decl.size.0,
                        height: layer.decl.size.1,
                        flip: !world.rows_up,
                        sampler,
                        drawn_tick: None,
                    },
                );
            }
        }
    }

    /// The texture a node's world publishes first. For a test.
    pub fn texture_of(&self, node: NodeId) -> Option<wgpu::Texture> {
        self.worlds
            .iter()
            .find(|(port, _)| port.node == node)
            .and_then(|(_, world)| {
                let (_, layer) = world.ports.first()?;
                let layer = world.layer(layer)?;
                layer.textures.get(layer.front).cloned()
            })
    }

    /// **Test accessor.** What one world holds on the GPU, read back and waited for.
    pub fn read(&self, gpu: &Gpu, port: PortRef) -> Option<SimReadback> {
        Some(self.worlds.get(&port)?.read(gpu))
    }

    /// Let go of every world: the project is closing. The pipelines are the run's and stay.
    pub fn forget(&mut self) {
        self.worlds.clear();
        self.parked = None;
    }

    /// Put every world aside for a render, which grows a world of its own for each node from
    /// that node's seed, as a node born again does; [`Sims::restore`] puts the live ones back
    /// as the render found them, with the ticks they had queued.
    pub fn park(&mut self) {
        if self.parked.is_none() {
            self.parked = Some(std::mem::take(&mut self.worlds));
        }
    }

    /// The worlds [`Sims::park`] put aside, back in place of the render's own.
    pub fn restore(&mut self) {
        if let Some(parked) = self.parked.take() {
            self.worlds = parked;
        }
    }
}
