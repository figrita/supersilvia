// SPDX-License-Identifier: AGPL-3.0-or-later

//! Turning a graph into one WGSL module per Output node. Pure string generation: no GPU, no
//! egui.
//!
//! Every node output carries a WGSL generator (`OutputDef::wgsl`); the walk, the uniforms,
//! the tap slots and the diagnostics are here, and the module around the functions the walk
//! emits — the prelude, the bindings and `fs_main` — is [`wgsl`]'s. See
//! `proposals/shader-path.md`.
//!
//! A graph is an expression, not a render graph. Every node output is a function, every
//! connection is a call, and [`wgsl::build`] is one recursive descent from the Output's input
//! that prints the whole thing. The four collections on `CompileContext` fill themselves in as a
//! side effect of that walk.
//!
//! A workspace's **pass**, [`wgsl::build_pass`], is the one module that is nobody's picture:
//! every measured node's measurement, and every varying output's thumbnail, each pulling its
//! own chain in. An Output's module measures nothing.

pub mod instances;
pub mod uniform;
mod weight;
pub mod wgsl;

pub use uniform::{UniformProvider, UniformType};

use crate::graph::{Graph, Node, NodeId, PortRef, PortType};
use crate::nodes::{Control, FrameOf};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Something the compiler could not resolve.
///
/// Every one of these means an invariant broke — a node or port that the graph said existed
/// did not. The shader is still produced, and the expression spliced in is the
/// same one an unconnected input gets, because a performance must not stop for a bug in us.
/// The difference is that it is no longer silent: the status line can say it and a test can
/// assert there are none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Diagnostic {
    NoSuchNode(NodeId),
    NoSuchInput {
        node: NodeId,
        key: &'static str,
    },
    NoSuchOutput {
        node: NodeId,
        key: &'static str,
    },
    /// A node reached the compiler without a generator for an output. The function is a
    /// placeholder of the right type — magenta, or zero — so the module still validates.
    Untranslated {
        node: NodeId,
        slug: &'static str,
    },
    /// More than [`MOST_NESTED`] nodes in a row follow this one, up to what is being emitted.
    /// It reads as nothing connected.
    TooLong(NodeId),
}

/// The most nodes in a row one emission follows upstream. Each is a call inside the last one's,
/// so a chain without end would run the thread out of stack. Many times longer than any chain
/// a person patches, and with room to spare in the smallest stack a thread here has.
pub const MOST_NESTED: usize = 300;

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoSuchNode(id) => write!(f, "no node {id}"),
            Self::NoSuchInput { node, key } => write!(f, "node {node}: no input {key:?}"),
            Self::NoSuchOutput { node, key } => write!(f, "node {node}: no output {key:?}"),
            Self::Untranslated { node, slug } => write!(f, "node {node} ({slug}): no WGSL"),
            Self::TooLong(node) => write!(
                f,
                "node {node} is left out: more than {MOST_NESTED} nodes in a row follow it"
            ),
        }
    }
}

/// A finished shader and the uniforms the renderer has to feed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shader {
    /// The whole module: both entry points, the bindings and every function.
    pub body: String,
    /// Uniform name to provider, sorted by name so the output is deterministic.
    ///
    /// Names are `Arc<str>` so the per-frame walk clones a refcount rather than a string.
    pub uniforms: BTreeMap<std::sync::Arc<str>, UniformProvider>,
    /// Invariants that broke while compiling. Empty on every well-formed graph.
    pub diagnostics: Vec<Diagnostic>,
    /// Which node owns each tap slot, in slot order. Empty for a shader with no side
    /// effects, which is then also a shader with no storage buffer.
    ///
    /// In a probe every emitted node has one, and its [`EVAL_WORD`] counts how many times
    /// that node's function ran.
    pub taps: Vec<(NodeId, TapKind)>,
    /// A workspace pass's ports, one thumbnail each, in tile order: see [`wgsl::build_pass`].
    /// Empty in an Output's module and a probe.
    pub thumbs: Vec<(PortRef, PortType)>,
    /// The side of the square from the target's corner a pass's measurements run in: the
    /// largest tap's grid, one for a `sample`, zero with none.
    pub grid: u32,
    /// The node's outputs a module of its own picture draws, one target each: see
    /// [`wgsl::build_picture`]. Empty in every other module, which draws one target.
    pub ports: Vec<&'static str>,
    /// What its repeats' listed copies need on the GPU: see [`instances`].
    pub instancing: instances::Instancing,
}

/// Which of a shape's boxes its `NodeDef::bounds` is being asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxAsked {
    /// With what is on its Onto, by its Mode: the node's.
    Landed,
    /// Its own alone, where it stands.
    Placed,
    /// Its own alone, about its center, before its Transform.
    Own,
}

/// How far away "nothing" is in a solid's distance: an unconnected solid input, and the floor
/// of a scene with no floor. Far past any march's reach, and still exact in an `f32`.
pub const SOLID_FAR: &str = "1.0e4";

/// The point inside a solid a field is being read at, for a node that casts a field onto a
/// solid by a projection of its own (`nodes::solids::cast::CAST`): `.xyz` the point, `.w` 1
/// while a solid is asking and 0 in a picture. Set round each read by
/// [`CompileContext::input_at_point`], which reads the field itself at the point's front
/// view, `p.xy`.
pub const POINT_STATE: &str = "// The point a solid is reading a field at; w is 0 in a picture.
var<private> sd_at: vec4f;
";

/// How wide a picture is for its height, from its texture's size.
const FRAME_ASPECT: &str = "fn frame_aspect(size: vec2u) -> f32 {
    return f32(size.x) / f32(max(size.y, 1u));
}";

/// How much of the height of a picture a node draws for itself is its frame. The rest is a
/// margin, as wide on every side as it is tall, so an effect reading a little past the frame's
/// edge reads what is there. [`own_picture_size`] is the other direction, and the two agree to the pixel.
const PICTURE_HEIGHT: &str = "fn picture_height(size: vec2f) -> f32 {
    return size.y - 2.0 * floor(size.y / 22.0 + 0.5);
}";

/// How tall one pixel of the picture being drawn is in `uv`, whose frame is two units tall: the
/// target's own, and, of a picture a node draws for itself, the one its margin leaves the frame.
const PIXEL: &str = "fn pixel_in_uv() -> f32 {
    return 2.0 / u.u_resolution.y;
}";
const PIXEL_DRAWN: &str = "fn pixel_in_uv() -> f32 {
    return 2.0 / picture_height(u.u_resolution);
}";

/// The size of the picture a node draws for itself, read in a frame of `frame` pixels: that and
/// a twentieth of its height on every side, in whole pixels, so a texel of it lies on every
/// pixel of the frame.
pub fn own_picture_size(frame: (u32, u32)) -> (u32, u32) {
    let margin = (frame.1 + 10) / 20;
    (frame.0 + 2 * margin, frame.1 + 2 * margin)
}

/// The aspect of a picture with no frame of its own: the one a new Output has.
const UNFRAMED_ASPECT: &str = "(16.0 / 9.0)";

/// A port thumbnail's grid: 16:9, square cells, over the frame the worldspace convention
/// fixes — `x` from `-16/9` to `16/9`, `y` from `-1` to `1`.
pub const THUMB_W: usize = 48;
pub const THUMB_H: usize = 27;
/// One thumbnail's words: a packed color or a float's bits per cell.
pub const THUMB_CELLS: usize = THUMB_W * THUMB_H;
/// How many thumbnails a workspace pass lays side by side before starting a row.
pub const PASS_COLS: usize = 8;

/// The target a workspace pass draws, one fragment per cell: its measurements' square of
/// `grid` at the corner and `thumbs` tiles to its right.
pub fn pass_size(grid: u32, thumbs: usize) -> (u32, u32) {
    if thumbs == 0 {
        return (grid.max(1), grid.max(1));
    }
    let cols = thumbs.min(PASS_COLS);
    let rows = thumbs.div_ceil(cols);
    (
        grid + (cols * THUMB_W) as u32,
        grid.max((rows * THUMB_H) as u32),
    )
}

/// Whether a workspace pass draws thumbnails. On unless `SUPERSILVIA_THUMBS=0`, which is for
/// measuring what they cost; a pass measures its taps either way.
pub fn thumbs_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("SUPERSILVIA_THUMBS").map_or(true, |v| v != "0"))
}

/// What a tap slot holds, in `u32` words. Every slot is this long whatever its kind, so the
/// renderer's buffer is `slots * TAP_WORDS` and a slot is found by multiplying.
///
/// A `Stats` slot spends them on a count, four sums of two words each — the measured
/// quantity, the two coordinate sums and the weight — the two extremes, and four one-word
/// sums for the mean color, its three premultiplied channels and its alpha; the layout is in
/// `nodes::tap`. A `Sample` slot uses the first five.
pub const TAP_WORDS: usize = 16;

/// The buffer's initial contents for one slot. Sums and the maximum's key start at zero; the
/// minimum's key starts at the largest so the first fragment wins.
pub const TAP_TEMPLATE: [u32; TAP_WORDS] = {
    let mut t = [0u32; TAP_WORDS];
    t[4] = u32::MAX;
    t
};

/// What kind of measurement a slot receives, so the app knows how to decode it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TapKind {
    /// Atomic sums and extrema over the points a measurement was called at.
    Stats,
    /// One point's value, written by the one call that measured it.
    Sample,
    /// How many times the node's function ran, counted by a probe shader. A probe emits no
    /// measurement, so every slot in one is this or [`TapKind::Taps`]; the count lives in a
    /// word no kind of measurement uses.
    Evaluations,
    /// How many times the node called the function feeding this input: one call site,
    /// counted by a probe. Divided by the node's own evaluations, it is the node's taps.
    Taps(&'static str),
}

/// The word of a slot a probe counts evaluations into. A `Stats` slot uses the first
/// fifteen and a `Sample` slot the first five, so the last is free in both.
pub const EVAL_WORD: usize = TAP_WORDS - 1;

/// A source's hash: of the module the compiler wrote. What the renderer keeps a program under, and what a job names the source of its uniforms and
/// tap slots by.
pub fn source_hash(body: &str) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::hash::DefaultHasher::new();
    body.hash(&mut hasher);
    hasher.finish()
}

impl Shader {
    /// The tap buffer's size in slots: the taps, then the thumbnails' words rounded up to
    /// whole slots. The renderer resets every slot from the template, and every thumbnail
    /// word is written over each frame, so the template's words there are never read.
    pub fn slots(&self) -> usize {
        self.taps.len() + (self.thumbs.len() * THUMB_CELLS).div_ceil(TAP_WORDS)
    }

    /// The word the first thumbnail starts at.
    pub fn thumb_base(&self) -> usize {
        self.taps.len() * TAP_WORDS
    }

    /// The target a workspace pass draws; nothing else reads it.
    pub fn pass_size(&self) -> (u32, u32) {
        pass_size(self.grid, self.thumbs.len())
    }

    /// The part of a pass's target its measurements run in, from the corner: all a pass
    /// draws while nobody is looking at its thumbnails.
    pub fn tap_region(&self) -> (u32, u32) {
        (self.grid.max(1), self.grid.max(1))
    }

    /// How many lists it reads.
    pub fn lists(&self) -> usize {
        self.uniforms
            .values()
            .filter(|p| p.ty() == UniformType::List)
            .count()
    }

    /// The complete source.
    pub fn source(&self) -> String {
        self.body.clone()
    }
}

/// Arithmetic on the least and the most two numbers can be. See [`CompileContext::span`].
const SPANS: &str = "// The least and the most a number can be, as x and y.
fn span_times(a: vec2f, b: vec2f) -> vec2f {
    let c = vec4f(a.xxyy) * b.xyxy;
    return vec2f(min(min(c.x, c.y), min(c.z, c.w)), max(max(c.x, c.y), max(c.z, c.w)));
}
// Without end where the divisor can come near zero, but for one that is zero and reads 0.
fn span_over(a: vec2f, b: vec2f) -> vec2f {
    if (all(abs(b) < vec2f(1.0e-9))) { return vec2f(0.0); }
    if (b.x < 1.0e-9 && b.y > -1.0e-9) { return vec2f(-1.0e9, 1.0e9); }
    return span_times(a, 1.0 / b.yx);
}
fn span_size(a: vec2f) -> vec2f {
    let c = abs(a);
    return vec2f(select(min(c.x, c.y), 0.0, a.x < 0.0 && a.y > 0.0), max(c.x, c.y));
}
fn span_mix(a: vec2f, b: vec2f, t: vec2f) -> vec2f {
    let lo = span_times(a, 1.0 - t.yx) + span_times(b, t);
    // Tighter where the two ends are one number each.
    let e = vec4f(mix(a.x, b.x, t.x), mix(a.x, b.x, t.y), mix(a.y, b.y, t.x), mix(a.y, b.y, t.y));
    let near = vec2f(min(min(e.x, e.y), min(e.z, e.w)), max(max(e.x, e.y), max(e.z, e.w)));
    return select(lo, near, (a.x == a.y && b.x == b.y) || (t.x >= 0.0 && t.y <= 1.0));
}
// Reframe Range: x from a..b onto c..d.
fn span_reframe(x: vec2f, a: vec2f, b: vec2f, c: vec2f, d: vec2f, held: bool) -> vec2f {
    let ends = vec2f(min(c.x, d.x), max(c.y, d.y));
    let wide = b - a.yx;
    if (all(abs(wide) < vec2f(1.0e-5))) { return c; }
    let out = span_mix(c, d, span_over(x - a.yx, wide));
    return select(out, clamp(out, ends.xx, ends.yy), held);
}";

/// What a module draws.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Draws {
    /// An Output's frame.
    Frame,
    /// A node's own picture ([`wgsl::build_picture`]), whose frame is less than its target.
    Own,
    /// A workspace's pass, whose thumbnails are a few cells and whose text is weighed: what only
    /// makes a large picture faster is left out of it.
    Pass,
}

pub struct CompileContext<'a> {
    /// Count every node function's evaluations into its tap slot. The probe shader.
    probe: bool,
    /// The nodes read here as the picture each draws for itself, `NodeDef::own_picture`, rather
    /// than worked out in place. See [`wgsl::build_drawn`].
    pictures: HashSet<NodeId>,
    /// The outputs this module draws of the node whose own picture it is, or none.
    ports: Vec<&'static str>,
    /// The nodes this module draws every output of by one run: see [`CompileContext::kept`].
    together: HashSet<NodeId>,
    /// The largest square a measurement runs over: see [`Shader::grid`].
    grid: u32,
    graph: &'a Graph,
    /// How many nodes' functions are being emitted, each for the one before.
    nested: usize,
    /// Emitted functions, callees before callers. WGSL needs no forward declarations, and the
    /// order keeps a module readable top to bottom.
    functions: Vec<String>,
    emitted: HashSet<String>,
    /// Nodes whose `measure` has run. A measurement belongs to the node, so a node with two
    /// emitted outputs still measures once.
    measured: HashSet<NodeId>,
    /// The guarded calls `main` makes, one per measurement, in the order they were emitted.
    measurements: Vec<String>,
    utils: Vec<&'static str>,
    utils_seen: HashSet<&'static str>,
    uniforms: BTreeMap<String, UniformProvider>,
    diagnostics: Vec<Diagnostic>,
    taps: Vec<(NodeId, TapKind)>,
    /// A workspace pass's ports, in tile order.
    thumbs: Vec<Thumb>,
    /// The type of the function whose generator is running, for [`CompileContext::untranslated`].
    returning: PortType,
    /// Which of a solid's two functions is being emitted: the whole of it, distance and
    /// color, or the distance alone. See [`CompileContext::solid_input`].
    solid_color: bool,
    /// Which of a shape's boxes is being asked for.
    pub box_asked: BoxAsked,
    /// What this module draws.
    pub draws: Draws,
    /// Each solid node's bounds, once worked out: the call that gives them, or `None` where the
    /// node cannot say. See [`CompileContext::solid_bounds`].
    bounds: HashMap<NodeId, Option<String>>,
    /// Each field output's span, once worked out. See [`CompileContext::span`].
    spans: HashMap<PortRef, Option<String>>,
    /// Each solid node's slack, once worked out. See [`CompileContext::solid_slack`].
    slack: HashMap<NodeId, Option<String>>,
    /// The repeats whose copies are listed on the GPU, each with its place function, in the
    /// order their grids are numbered; and each repeat asked, with its slot or `None` where it
    /// cannot list them. See [`CompileContext::instance_slot`].
    instanced: Vec<(instances::Slot, String)>,
    instance_slots: HashMap<NodeId, Option<instances::Slot>>,
}

impl<'a> CompileContext<'a> {
    /// The module `body` is, with everything it was assembled from.
    fn into_shader(self, body: String) -> Shader {
        let instanced: Vec<_> = self.instanced.iter().map(|(s, _)| *s).collect();
        Shader {
            body,
            uniforms: self
                .uniforms
                .into_iter()
                .map(|(name, provider)| (std::sync::Arc::from(&*name), provider))
                .collect(),
            diagnostics: self.diagnostics,
            taps: self.taps,
            thumbs: self.thumbs.iter().map(|t| (t.port, t.ty)).collect(),
            grid: self.grid,
            ports: self.ports,
            instancing: instances::Instancing::of(&instanced),
        }
    }

    /// For unit tests in `nodes/` that need to run a generator without a whole compile.
    #[cfg(test)]
    pub fn new_for_test(graph: &'a Graph) -> Self {
        Self::new(graph)
    }

    fn new(graph: &'a Graph) -> Self {
        Self {
            graph,
            probe: false,
            pictures: HashSet::new(),
            ports: Vec::new(),
            together: HashSet::new(),
            grid: 0,
            nested: 0,
            functions: Vec::new(),
            emitted: HashSet::new(),
            measured: HashSet::new(),
            measurements: Vec::new(),
            diagnostics: Vec::new(),
            utils: Vec::new(),
            utils_seen: HashSet::new(),
            uniforms: BTreeMap::new(),
            taps: Vec::new(),
            thumbs: Vec::new(),
            returning: PortType::VaryingColor,
            solid_color: true,
            box_asked: BoxAsked::Landed,
            draws: Draws::Frame,
            bounds: HashMap::new(),
            slack: HashMap::new(),
            spans: HashMap::new(),
            instanced: Vec::new(),
            instance_slots: HashMap::new(),
        }
    }

    /// A slot for `id`'s copies, listed on the GPU each draw before the picture: at most
    /// `items` copies in at most `cells` cells. `place` writes the body of the function that
    /// lists copy `t`, `fn {slug}{id}_place(t: u32)`, given the slot, or says `None` where the
    /// node cannot list them. Asked once a module: every later call names the same slot. See
    /// [`instances`].
    pub fn instance_slot(
        &mut self,
        id: NodeId,
        items: u32,
        cells: u32,
        place: impl FnOnce(&mut Self, &instances::Slot) -> Option<String>,
    ) -> Option<instances::Slot> {
        if let Some(known) = self.instance_slots.get(&id) {
            return *known;
        }
        // Marked unable first, so a loop in the graph cannot recurse for ever.
        self.instance_slots.insert(id, None);
        let slugged = self
            .graph
            .get(id)
            .map(|n| format!("{}{id}_place", n.def.slug))?;
        let slots: Vec<instances::Slot> = self.instanced.iter().map(|(s, _)| *s).collect();
        let slot = instances::Slot::after(&slots, items, cells);
        let body = place(self, &slot)?;
        self.functions
            .push(format!("fn {slugged}(t: u32) {{\n{body}\n}}"));
        // A place function that asked for another repeat's slot took the number this one was
        // given, so it is numbered again after them.
        let slots: Vec<instances::Slot> = self.instanced.iter().map(|(s, _)| *s).collect();
        let slot = if slots.len() as u32 == slot.grid {
            slot
        } else {
            return None;
        };
        self.instanced.push((slot, slugged));
        self.instance_slots.insert(id, Some(slot));
        Some(slot)
    }

    /// Whether one of `id`'s number inputs is a field, read at the point rather than once a
    /// frame.
    pub fn is_field(&self, id: NodeId, key: &'static str) -> bool {
        self.graph
            .source_of(PortRef::new(id, key))
            .and_then(|s| self.graph.get(s.node)?.output(s.key))
            .is_some_and(|p| p.ty.is_varying())
    }

    /// Claim a slot in this shader's tap buffer for `id`, and return its index.
    ///
    /// A measurement runs in one program, its workspace's pass, so a node has one slot. The
    /// word offset is `index * TAP_WORDS`.
    pub fn tap_slot(&mut self, id: NodeId, kind: TapKind) -> usize {
        if let Some(i) = self
            .taps
            .iter()
            .position(|(n, k)| *n == id && !matches!(k, TapKind::Taps(_)))
        {
            return i;
        }
        self.taps.push((id, kind));
        self.taps.len() - 1
    }

    /// Emit `id`'s measurement and the call `main` makes to it at every cell of an `N`x`N`
    /// grid over the unit square.
    ///
    /// The point handed to the body is the cell's center, `-1` to `1` on both axes, so what
    /// is measured is the node's input over the frame the worldspace convention fixes rather
    /// than over whatever coordinates a consumer asked at. `jitter` is an `int` expression
    /// where the node offers the choice: while it reads 1 the point moves by a hash of the
    /// cell and the clock, inside its own cell.
    ///
    /// The body is emitted as `fn {slug}{id}_measure(p: vec2f)` after whatever `ctx.input(id, key, "p")` calls inside it emitted, so a callee still
    /// precedes its caller. The caller claims its slot with [`CompileContext::tap_slot`]
    /// first, since the body is written against the slot's base.
    pub fn measure_grid(&mut self, id: NodeId, grid: u32, jitter: Option<&str>, body: &str) {
        let Some(name) = self.measure_name(id) else {
            return;
        };
        let center = format!("((vec2f(cell) + 0.5) / f32({grid})) * 2.0 - 1.0");
        let point = match jitter {
            Some(jitter) => format!(
                "{center} + select(vec2f(0.0), \
                 (hash2(vec2f(cell) + fract(u.u_time) * 7.0) - 0.5) * 2.0 / f32({grid}), \
                 ({jitter}) == 1)"
            ),
            None => center,
        };
        self.grid = self.grid.max(grid);
        self.functions
            .push(format!("fn {name}(p: vec2f) {{\n{body}\n}}"));
        self.measurements.push(format!(
            "    if (cell.x < {grid} && cell.y < {grid}) {{ {name}({point}); }}"
        ));
    }

    /// The same for a measurement of one point, which the body names itself: emitted as
    /// `fn {slug}{id}_measure()` and called by the one fragment at the corner.
    pub fn measure_once(&mut self, id: NodeId, body: &str) {
        let Some(name) = self.measure_name(id) else {
            return;
        };
        self.grid = self.grid.max(1);
        self.functions.push(format!("fn {name}() {{\n{body}\n}}"));
        self.measurements
            .push(format!("    if (all(cell == vec2i(0))) {{ {name}(); }}"));
    }

    /// Run `id`'s measurement, once per module: its slot, its chain and the guarded call
    /// `fs_main` makes. Only a workspace's pass asks, for each measured node it holds; an
    /// Output's module and a probe measure nothing.
    fn measure_node(&mut self, id: NodeId) {
        if !self.measured.insert(id) {
            return;
        }
        let Some(node) = self.graph.get(id) else {
            self.diagnostics.push(Diagnostic::NoSuchNode(id));
            return;
        };
        if let Some(measure) = node.def.measure_wgsl {
            measure(id, self);
        }
    }

    /// The name of one node's measurement function.
    fn measure_name(&mut self, id: NodeId) -> Option<String> {
        let Some(node) = self.graph.get(id) else {
            self.diagnostics.push(Diagnostic::NoSuchNode(id));
            return None;
        };
        Some(format!("{}{id}_measure", node.def.slug))
    }

    /// A probe's slot for one call site: `id` calling whatever feeds its input `key`.
    fn call_slot(&mut self, id: NodeId, key: &'static str) -> usize {
        let kind = TapKind::Taps(key);
        if let Some(i) = self.taps.iter().position(|(n, k)| *n == id && *k == kind) {
            return i;
        }
        self.taps.push((id, kind));
        self.taps.len() - 1
    }

    /// The name of one output port's function.
    fn func_name(id: NodeId, node: &Node, port: &str) -> String {
        format!("{}{id}_{}", node.def.slug, port)
    }

    /// The node a generator is currently being run for.
    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.graph.get(id)
    }

    /// How a uniform the compiler declared is read: a member of the one uniform struct `u`.
    fn uniform_ref(name: &str) -> String {
        format!("u.{name}")
    }

    /// The expression to splice in for one of `id`'s inputs, sampled at `uv`.
    ///
    /// Four cases, and they are the whole of the compiler's cleverness: a connected port is
    /// a call; an unconnected port with a control is a uniform; an unconnected port bound to
    /// a prelude global is that global; anything else is a type-appropriate fallback.
    pub fn input(&mut self, id: NodeId, key: &'static str, uv: &str) -> String {
        // A Time is a count, `vec2f(whole, fraction)`: cabled, whatever arrives, split by the
        // synth; unplugged, what the synth publishes under the input's own key — the ambient
        // reading, or a free-running node's own playhead (`nodes::timing`).
        if crate::nodes::is_time(key)
            && let Some(node) = self.graph.get(id)
            && node.def.timing.is_some()
        {
            return match self.graph.source_of(PortRef::new(id, key)) {
                Some(src) => self.published_count(src.node, src.key),
                None => self.published_count(id, key),
            };
        }
        if let Some(src) = self.graph.source_of(PortRef::new(id, key)) {
            // A uniform number never becomes a function. It is one number per frame, so it
            // takes the same path an unconnected number control does: a uniform, and no
            // descent into the producer, which is a CPU node with no function to emit.
            let is_uniform = self
                .graph
                .get(src.node)
                .and_then(|n| n.output(src.key))
                .is_some_and(|p| p.ty.is_uniform());
            if is_uniform {
                let value = self.published_uniform(src.node, src.key);
                // An angle read round a whole turn takes the count's fraction, so a gear's
                // Cycles a whole number of turns on draws to the bit what it drew at zero.
                let turns = self
                    .graph
                    .get(id)
                    .and_then(|n| n.def.input(key))
                    .is_some_and(crate::nodes::InputDef::turns);
                return if turns {
                    format!("fract({value})")
                } else {
                    value
                };
            }
            let Some((func, ret)) = self.emit(src) else {
                return Self::fallback(PortType::VaryingColor, uv);
            };
            if !self.probe {
                return format!("{func}({uv})");
            }
            // The probe counts the call site too, so a consumer's taps — how many times
            // it runs its input per run of its own — are its calls over its evaluations.
            let slot = self.call_slot(id, key);
            let base = slot * TAP_WORDS;
            // WGSL has no sequence operator, so the call site calls a wrapper that counts and
            // then calls through: one per call site, named by its slot.
            let via = format!("{func}_via{slot}");
            if self.emitted.insert(via.clone()) {
                let param = Self::param(ret);
                let name = param.split(':').next().unwrap_or("uv");
                self.functions.push(format!(
                    "fn {via}({param}) -> {} {{\n    atomicAdd(&tap[{base} + {EVAL_WORD}], 1u);\n    return {func}({name});\n}}",
                    Self::wgsl_type(ret)
                ));
            }
            return format!("{via}({uv})");
        }

        let Some(node) = self.graph.get(id) else {
            self.diagnostics.push(Diagnostic::NoSuchNode(id));
            return Self::fallback(PortType::VaryingColor, uv);
        };
        let (def, slug) = (node.def, node.def.slug);
        let Some(input) = def.input(key) else {
            self.diagnostics
                .push(Diagnostic::NoSuchInput { node: id, key });
            return Self::fallback(PortType::VaryingColor, uv);
        };

        match &input.control {
            Control::Number { .. } => {
                let name = format!("u_control_{slug}{id}_{key}");
                let reference = Self::uniform_ref(&name);
                self.uniforms.insert(
                    name,
                    UniformProvider::Control {
                        node: id,
                        key,
                        ty: UniformType::Float,
                    },
                );
                reference
            }
            Control::Color { .. } => {
                let name = format!("u_control_{slug}{id}_{key}");
                let reference = Self::uniform_ref(&name);
                self.uniforms.insert(
                    name,
                    UniformProvider::Control {
                        node: id,
                        key,
                        ty: UniformType::Vec4,
                    },
                );
                reference
            }
            // An action input never reaches here from a working graph: the compiler walks
            // data ports, and an event is a CPU thing that never becomes a uniform. If one
            // is asked for anyway, it falls back like an unconnected port rather than
            // emitting a name nothing declares.
            Control::None | Control::Press => Self::fallback(input.ty, uv),
        }
    }

    /// The expression for one of `id`'s `Solid` inputs at the point `p`: the whole solid —
    /// its distance and its color — where `color`, and its distance alone where not.
    ///
    /// **A solid compiles to two functions.** Marching a ray, finding a normal, a shadow
    /// and an occlusion call a solid dozens to hundreds of times a pixel and read only its
    /// distance; its color is wanted once, where the ray landed. So every solid node's
    /// generator runs twice, once per variant, and the variant without color is named with
    /// a `_d` suffix. A generator asks [`CompileContext::solid_color`] which it is writing
    /// and leaves out whatever only colors — a texture's samples above all. The first
    /// component means the same in both; in the distance-only one the other three are
    /// whatever was cheapest.
    pub fn solid_input(&mut self, id: NodeId, key: &'static str, p: &str, color: bool) -> String {
        let was = std::mem::replace(&mut self.solid_color, color);
        let expr = self.input(id, key, p);
        self.solid_color = was;
        expr
    }

    /// Whether the solid function being emitted is the whole one, distance and color, or the
    /// distance alone. See [`CompileContext::solid_input`].
    pub fn solid_color(&self) -> bool {
        self.solid_color
    }

    /// One of `id`'s number inputs read at the point `p` inside a solid.
    ///
    /// A uniform or a control is what [`CompileContext::input`] makes of it. **A field is read
    /// at the point's front view**, `p.xy`, through a wrapper of its own that says which point
    /// it is being read at round the call (`sd_at`), so a node that casts it by another
    /// projection can find the point, and puts back whatever point was there before: a field
    /// may hold a render of its own, whose solids ask too.
    pub fn input_at_point(&mut self, id: NodeId, key: &'static str, p: &str) -> String {
        let field = self
            .graph
            .source_of(PortRef::new(id, key))
            .and_then(|src| self.graph.get(src.node)?.output(src.key))
            .map(|o| o.ty)
            .filter(|ty| ty.is_varying() && !ty.is_solid());
        let Some(ty) = field else {
            return self.input(id, key, p);
        };
        let Some(node) = self.graph.get(id) else {
            self.diagnostics.push(Diagnostic::NoSuchNode(id));
            return Self::fallback(ty, p);
        };
        let name = format!("{}{id}_{key}_at", node.def.slug);
        if self.emitted.insert(name.clone()) {
            self.util(POINT_STATE);
            // The two of the point's coordinates the field is read at: its front view, or the
            // axes this input was given (`Node::axes`).
            let at = node.axes_of(key).read("q");
            let read = self.input(id, key, &at);
            self.functions.push(format!(
                "fn {name}(q: vec3f) -> {} {{
    let was = sd_at;
    sd_at = vec4f(q, 1.0);
    let v = {read};
    sd_at = was;
    return v;
}}",
                Self::wgsl_type(ty)
            ));
        }
        format!("{name}({p})")
    }

    /// The rgb, at the point `p`, of a picture cabled into the shape `id`'s color input `key`:
    /// laid on every side at its own scale from the shape's center, in the space the shape's own
    /// function is written in, so the chain's turn and scale carry it along. The side is chosen
    /// by the normal of the shape alone, not of what it lands on. `None` where a color that is
    /// one for the whole shape arrives, or nothing does.
    pub fn picture_on_shape(&mut self, id: NodeId, key: &'static str) -> Option<String> {
        use crate::nodes::solids;
        let node = self.graph.get(id)?;
        let src = self.graph.source_of(PortRef::new(id, key))?;
        if !self.graph.get(src.node)?.output(src.key)?.ty.is_varying() {
            return None;
        }
        let name = format!("{}{id}_{key}_on", node.def.slug);
        if self.emitted.insert(name.clone()) {
            self.util(solids::SIDES);
            let was = std::mem::replace(&mut self.solid_color, false);
            let whole = self.emit(PortRef::new(id, "solid"));
            self.solid_color = was;
            let (shape, _) = whole?;
            let normal =
                solids::tap_normal(&solids::TAP_POINTS.map(|at| format!("{shape}_own({at}).x")));
            let center = solids::fill(id, self, solids::pivot(node.def));
            let sides = solids::every_side(|uv| self.input(id, key, uv));
            self.functions.push(format!(
                "fn {name}(p: vec3f) -> vec3f {{\n{normal}    let q = p - {center};\n{sides}    \
                 return c.rgb;\n}}"
            ));
        }
        Some(format!("{name}(p)"))
    }

    /// Is anything plugged into one of `id`'s inputs?
    ///
    /// For a generator whose emitted code turns on whether an input is driven rather than on
    /// what it carries — a `tap` measuring a connected field instead of the quantity its
    /// picker names. `Connect` and `Disconnect` both rebuild, so the answer cannot go stale.
    pub fn connected(&self, id: NodeId, key: &'static str) -> bool {
        self.graph.source_of(PortRef::new(id, key)).is_some()
    }

    /// The node cabled into input `key` of `id`.
    pub fn source_node(&self, id: NodeId, key: &'static str) -> Option<NodeId> {
        self.graph.source_of(PortRef::new(id, key)).map(|p| p.node)
    }

    /// `src` with every `{key}` hole naming one of `id`'s number inputs filled with its value
    /// as one number a frame: its knob, or the number cabled in. `None` where a field is cabled
    /// into a hole, since a field has no one value: what reads this — a solid's bounds — then
    /// knows nothing.
    pub fn uniform_fill(&mut self, id: NodeId, src: &str) -> Option<String> {
        let def = self.graph.get(id)?.def;
        let mut out = src.to_string();
        for input in def.inputs {
            let hole = ["{", input.key, "}"].concat();
            if !out.contains(&hole) {
                continue;
            }
            let field = self
                .graph
                .source_of(PortRef::new(id, input.key))
                .and_then(|s| self.graph.get(s.node)?.output(s.key))
                .is_some_and(|p| p.ty.is_varying() || p.ty.is_list());
            if field {
                return None;
            }
            let expr = self.input(id, input.key, "p");
            out = out.replace(&hole, &expr);
        }
        Some(out)
    }

    /// The least and the most one of `id`'s number inputs can be, as a WGSL `vec2f` over uniforms
    /// only: a knob or a uniform number twice over, and a field's by its node's
    /// [`NodeDef::span`], or the range its output declares. `None` where nobody can say, and
    /// for a list.
    pub fn span(&mut self, id: NodeId, key: &'static str) -> Option<String> {
        let Some(src) = self.graph.source_of(PortRef::new(id, key)) else {
            let def = self.graph.get(id)?.def;
            matches!(def.input(key)?.control, Control::Number { .. }).then_some(())?;
            return Some(format!("vec2f({})", self.input(id, key, "p")));
        };
        let node = self.graph.get(src.node)?;
        let def = node.def;
        let ty = node.output(src.key)?.ty;
        if ty.is_list() {
            return None;
        }
        if ty.is_uniform() {
            return Some(format!("vec2f({})", self.input(id, key, "p")));
        }
        if let Some(known) = self.spans.get(&src) {
            return known.clone();
        }
        // Marked unknown first, as a solid's bounds are.
        self.spans.insert(src, None);
        if self.nested >= MOST_NESTED {
            return None;
        }
        self.nested += 1;
        let answer = match def.span {
            Some(span) => span(src.node, src.key, self),
            None => def
                .outputs
                .iter()
                .find(|o| o.key == src.key)
                .and_then(|o| match o.range? {
                    "[0, 1]" => Some("vec2f(0.0, 1.0)".to_string()),
                    "[-1, 1]" => Some("vec2f(-1.0, 1.0)".to_string()),
                    _ => None,
                }),
        };
        self.nested -= 1;
        let answer = answer.map(|expr| {
            self.util(SPANS);
            let name = format!("span_{}{}_{}", def.slug, src.node, src.key);
            self.functions
                .push(format!("fn {name}() -> vec2f {{\n    return {expr};\n}}"));
            format!("{name}()")
        });
        self.spans.insert(src, answer.clone());
        answer
    }

    /// `src` with every `{key}` hole a field is cabled into filled with the largest size that
    /// field can be, whichever its sign, and the rest left. For an expression that only grows with
    /// each of its numbers, as the box round a shape does with the shape's.
    pub fn widest_fill(&mut self, id: NodeId, src: &str) -> Option<String> {
        let def = self.graph.get(id)?.def;
        let mut out = src.to_string();
        for input in def.inputs {
            let hole = ["{", input.key, "}"].concat();
            if out.contains(&hole) && self.is_field(id, input.key) {
                let span = self.span(id, input.key)?;
                out = out.replace(&hole, &format!("span_size({span}).y"));
            }
        }
        Some(out)
    }

    /// The bounds of the solid cabled into one of `id`'s solid inputs, as a WGSL `SdBounds`
    /// expression: a box that holds it, in the input's own space, worked out each frame from
    /// the same uniforms its distance reads, so a knob turned or an oscillator cabled in keeps
    /// it true. Empty where nothing is cabled in, and `None` where the solid cannot say — its
    /// node declares no `NodeDef::bounds`, or a field reaches a number its size depends on.
    /// Each node's are worked out once a module, in a function of their own.
    pub fn solid_bounds(&mut self, id: NodeId, key: &'static str) -> Option<String> {
        let Some(src) = self.graph.source_of(PortRef::new(id, key)) else {
            return Some("SdBounds(vec3f(1.0e9), vec3f(-1.0e9))".to_string());
        };
        if let Some(known) = self.bounds.get(&src.node) {
            return known.clone();
        }
        let node = self.graph.get(src.node)?;
        let (slug, bounds) = (node.def.slug, node.def.bounds);
        // Marked unknown first, so a loop in the graph cannot recurse for ever, and left so past
        // the longest chain that is followed.
        self.bounds.insert(src.node, None);
        if self.nested >= MOST_NESTED {
            return None;
        }
        self.nested += 1;
        let answer = bounds.and_then(|f| f(src.node, self));
        self.nested -= 1;
        let answer = answer.map(|expr| {
            let name = format!("sdb_{slug}{}", src.node);
            let (bound, expr) = asked_once(&expr);
            self.functions.push(format!(
                "fn {name}() -> SdBounds {{\n{bound}    return {expr};\n}}"
            ));
            format!("{name}()")
        });
        self.bounds.insert(src.node, answer.clone());
        answer
    }

    /// The box round shape `id`'s own solid about its center, before its Transform, its place and
    /// its Onto. `None` where nobody can say.
    pub fn own_box(&mut self, id: NodeId) -> Option<String> {
        self.shape_box(id, BoxAsked::Own)
    }

    /// The box round shape `id`'s own solid where it stands, without what is on its Onto. `None` where
    /// nobody can say.
    pub fn placed_box(&mut self, id: NodeId) -> Option<String> {
        self.shape_box(id, BoxAsked::Placed)
    }

    fn shape_box(&mut self, id: NodeId, asked: BoxAsked) -> Option<String> {
        let bounds = self.graph.get(id)?.def.bounds?;
        self.box_asked = asked;
        let own = bounds(id, self);
        self.box_asked = BoxAsked::Landed;
        own
    }

    /// How many times further off the solid cabled into one of `id`'s solid inputs can be than it
    /// reports, as a WGSL number, through every node before it: a surface moved by a reported
    /// `d` lies within this times `d` of the solid's bounds. `None` where a field reaches a
    /// number it depends on. `by` is that `d`, since past its edge a solid may report less and less
    /// of what there is: a Twist's distances shrink the further from its axis they are read.
    pub fn solid_slack(&mut self, id: NodeId, key: &'static str, by: &str) -> Option<String> {
        let name = self.slack_function(id, key)?;
        Some(if name.is_empty() {
            "1.0".to_string()
        } else {
            format!("{name}({by})")
        })
    }

    /// The WGSL function [`CompileContext::solid_slack`] calls, empty where the answer is always one.
    fn slack_function(&mut self, id: NodeId, key: &'static str) -> Option<String> {
        let Some(src) = self.graph.source_of(PortRef::new(id, key)) else {
            return Some(String::new());
        };
        if let Some(known) = self.slack.get(&src.node) {
            return known.clone();
        }
        let def = self.graph.get(src.node)?.def;
        // Marked unknown first, as its bounds are.
        self.slack.insert(src.node, None);
        if self.nested >= MOST_NESTED {
            return None;
        }
        self.nested += 1;
        let mut before = Some(String::new());
        for input in def.inputs.iter().filter(|i| i.ty.is_solid()) {
            let one = self.slack_function(src.node, input.key);
            before = match (before, one) {
                (Some(a), Some(b)) if a == b || b.is_empty() => Some(a),
                (Some(a), Some(b)) if a.is_empty() => Some(b),
                (Some(a), Some(b)) => {
                    let name = format!("sdm_{}{}", def.slug, src.node);
                    self.functions.push(format!(
                        "fn {name}(by: f32) -> f32 {{\n    return max({a}(by), {b}(by));\n}}"
                    ));
                    Some(name)
                }
                _ => None,
            };
        }
        let own = match def.slack {
            Some(own) => own(src.node, self).map(Some),
            None => Some(None),
        };
        self.nested -= 1;
        let answer = match (before, own) {
            (Some(before), Some(None)) => Some(before),
            (Some(before), Some(Some(own))) => {
                let name = format!("sdk_{}{}", def.slug, src.node);
                // What this node says is of a distance its input has already under-reported.
                let (first, then) = if before.is_empty() {
                    ("d".to_string(), "own".to_string())
                } else {
                    (
                        format!("d * {before}(d)"),
                        format!("own * {before}(d * own)"),
                    )
                };
                self.functions.push(format!(
                    "fn {name}(d: f32) -> f32 {{\n    let by = {first};\n    let own = {own};\n    return {then};\n}}"
                ));
                Some(name)
            }
            _ => None,
        };
        self.slack.insert(src.node, answer.clone());
        answer
    }

    /// The function measuring the solid cabled into one of `id`'s solid inputs at a size
    /// scaled on each axis, `name(ps, sa)` with `ps` the point in the scaled space: a shape
    /// that declares `NodeDef::scaled` and lands on nothing, its body scaled where that is
    /// exact and its ordinary distance bounded by the smallest scale elsewhere. `None` for any
    /// other solid, which the caller measures by the bound itself.
    pub fn solid_scaled(&mut self, id: NodeId, key: &'static str) -> Option<String> {
        let src = self.graph.source_of(PortRef::new(id, key))?;
        let scaled = self.graph.get(src.node)?.def.scaled?;
        if self.connected(src.node, crate::nodes::solids::ONTO.key) {
            return None;
        }
        let (func, _) = self.emit(src)?;
        let name = format!("{func}_scaled");
        if self.emitted.insert(name.clone()) {
            let own = format!("{name}_own");
            let written = (scaled.wgsl)(src.node, self);
            let mut body = crate::nodes::solids::fill(src.node, self, &written);
            if self.probe {
                let base = self.tap_slot(src.node, TapKind::Evaluations) * TAP_WORDS;
                body = format!("    atomicAdd(&tap[{base} + {EVAL_WORD}], 1u);\n{body}");
            }
            self.functions.push(format!(
                "fn {own}(p: vec3f, q: vec3f, sc: vec3f) -> vec4f {{\n{body}\n}}"
            ));
            let wrap =
                crate::nodes::solids::scaled_chain(src.node, self, &func, &own, scaled.exact);
            self.functions.push(format!(
                "fn {name}(ps: vec3f, sa: vec3f) -> vec4f {{\n{wrap}\n}}"
            ));
        }
        Some(name)
    }

    /// The current value of one of `id`'s select options.
    ///
    /// An `OptionKind::Code` option changes generated code, which is why `SetOption` rebuilds
    /// the shader for one while `SetControl` never does. An option the shader should branch
    /// on at run time instead goes through `option_uniform`.
    pub fn option(&self, id: NodeId, key: &str) -> &str {
        self.graph
            .get(id)
            .and_then(|n| n.options.get(key))
            .map_or("", |v| v.as_str())
    }

    /// Register and name the `int` uniform carrying which of an option's choices is chosen.
    ///
    /// The counterpart to `option`: that one reads the value at compile time and bakes the
    /// branch, this one leaves every branch in the program and says at run time which runs.
    /// `SetOption` rebuilds for the first and not for the second, which is the whole point.
    pub fn option_uniform(&mut self, id: NodeId, key: &'static str) -> String {
        let Some(node) = self.graph.get(id) else {
            self.diagnostics.push(Diagnostic::NoSuchNode(id));
            return "0".to_string();
        };
        let name = format!("u_opt_{}{id}_{key}", node.def.slug);
        let reference = Self::uniform_ref(&name);
        self.uniforms
            .insert(name, UniformProvider::Option { node: id, key });
        reference
    }

    /// Register and name the uniform carrying the number at `index` among those typed in `id`'s
    /// formula, `code` its print. The print is in the name, so an edit that keeps every number
    /// and changes a sign is another uniform, read from another formula.
    pub fn formula_uniform(&mut self, id: NodeId, code: u64, index: usize) -> String {
        let name = format!("u_formula_{id}_{code:x}_{index}");
        let reference = Self::uniform_ref(&name);
        self.uniforms.insert(
            name,
            UniformProvider::Formula {
                node: id,
                code,
                index,
            },
        );
        reference
    }

    /// Register and name the texture uniform for one of `id`'s texture outputs.
    ///
    /// A `texture_2d<f32>` binding, sampled with the sampler [`CompileContext::sampler`] names
    /// for the same port.
    pub fn texture_uniform(&mut self, id: NodeId, port: &'static str) -> String {
        let Some(node) = self.graph.get(id) else {
            self.diagnostics.push(Diagnostic::NoSuchNode(id));
            return String::new();
        };
        let name = format!("u_texture_{}{id}_{}", node.def.slug, port);
        self.uniforms.insert(
            name.clone(),
            UniformProvider::NodeTexture { node: id, port },
        );
        name
    }

    /// The size in pixels of the picture cabled into one of `id`'s inputs, as a `vec2u`
    /// expression any stage may read.
    ///
    /// Each output says whose frame it draws (`OutputDef::frame`), so this walks up the cables
    /// through the nodes that leave a picture where it was to the texture it came from, and
    /// reads that texture's size as the shader runs: a picture that changes size rebuilds
    /// nothing. `None` where the walk ends at no texture — nothing cabled in, a pattern, a
    /// transform.
    pub fn frame_size(&mut self, id: NodeId, key: &'static str) -> Option<String> {
        let mut at = self.graph.source_of(PortRef::new(id, key));
        let mut seen = HashSet::new();
        while let Some(src) = at.filter(|src| seen.insert(*src)) {
            let frame = self
                .graph
                .get(src.node)
                .and_then(|n| n.def.output(src.key))
                .and_then(|o| o.frame);
            at = match frame {
                Some(FrameOf::Texture(port)) => {
                    let tex = self.texture_uniform(src.node, port);
                    return Some(format!("textureDimensions({tex})"));
                }
                Some(FrameOf::Input(through)) => {
                    self.graph.source_of(PortRef::new(src.node, through))
                }
                None => None,
            };
        }
        None
    }

    /// How wide the picture cabled into one of `id`'s inputs is for its height, as an `f32`
    /// expression any stage may read: its frame is two units tall and twice this wide. 16:9
    /// for one with no [`Self::frame_size`].
    pub fn frame_aspect(&mut self, id: NodeId, key: &'static str) -> String {
        let Some(size) = self.frame_size(id, key) else {
            return UNFRAMED_ASPECT.to_string();
        };
        self.util(FRAME_ASPECT);
        format!("frame_aspect({size})")
    }

    /// The sampler one of `id`'s texture outputs is read through: one of the module's
    /// four shared samplers, chosen by the port's own `wrap` and `filter`.
    pub fn sampler(&mut self, id: NodeId, port: &'static str) -> String {
        let Some(out) = self.graph.get(id).and_then(|n| n.def.output(port)) else {
            self.diagnostics.push(Diagnostic::NoSuchOutput {
                node: id,
                key: port,
            });
            return wgsl::Sampler::MirrorLinear.name().to_string();
        };
        wgsl::Sampler::of(out.wrap, out.filter).name().to_string()
    }

    /// The uniform carrying one of `id`'s **own** uniform number outputs, for a node whose
    /// WGSL reads what its `tick` computed — an exposure reading the gain it published.
    /// The same provider a connected uniform number gets, so no cable is needed to close the
    /// loop.
    pub fn own_uniform(&mut self, id: NodeId, port: &'static str) -> String {
        self.published_uniform(id, port)
    }

    /// Register and name the uniform carrying one of `id`'s uniform outputs.
    ///
    /// A number and a color take the same path and differ only in the two things the module
    /// needs to be told: the name — `u_float_` or `u_color_`, which is silvia's own pair — and the
    /// type the renderer uploads it as. The kind comes from the port rather than from a
    /// slug, so a node publishing both gets one of each.
    fn published_uniform(&mut self, id: NodeId, port: &'static str) -> String {
        let Some(node) = self.graph.get(id) else {
            self.diagnostics.push(Diagnostic::NoSuchNode(id));
            return "0.0".to_string();
        };
        let color = node
            .output(port)
            .is_some_and(|p| p.ty.kind() == crate::graph::Kind::Color);
        let (prefix, ty) = if color {
            ("u_color_", UniformType::Vec4)
        } else {
            ("u_float_", UniformType::Float)
        };
        let name = format!("{prefix}{}{id}_{}", node.def.slug, port);
        let reference = Self::uniform_ref(&name);
        self.uniforms
            .insert(name, UniformProvider::NodeUniform { node: id, port, ty });
        reference
    }

    /// Have the module carry `source`, one whole function of a node's own beside its output's,
    /// named for the node so no other has it. What it calls is asked for before.
    pub fn function(&mut self, source: String) {
        self.functions.push(source);
    }

    /// The variable that `id`'s first output leaves its output `port` in, a number, where this module
    /// draws both by one run: as the node's own picture, or as two thumbnails. `None` where
    /// each output is worked out by itself.
    pub fn kept(&self, id: NodeId, port: &str) -> Option<String> {
        let node = self.graph.get(id).filter(|_| self.together.contains(&id))?;
        Some(format!("{}{id}_{port}_kept", node.def.slug))
    }

    /// Draw every output of `id`'s `NodeDef::own_picture` by one run of the first from here on.
    fn draw_together(&mut self, id: NodeId) {
        let Some(node) = self.graph.get(id) else {
            return;
        };
        if self.together.insert(id) {
            for port in node.def.own_picture.iter().skip(1) {
                let kept = self.kept(id, port).expect("just added");
                self.functions.push(format!("var<private> {kept}: f32;"));
            }
        }
    }

    /// How tall one pixel is in `uv`, as a WGSL call. **For smoothing an edge over the pixel it
    /// crosses and nothing else**: a node that shaped its picture by it would be another field in
    /// an Output of another size.
    pub fn pixel_in_uv(&mut self) -> &'static str {
        if self.draws == Draws::Own {
            self.util(PICTURE_HEIGHT);
        }
        self.util(if self.draws == Draws::Own {
            PIXEL_DRAWN
        } else {
            PIXEL
        });
        "pixel_in_uv()"
    }

    /// Have the module carry `util`, WGSL at module scope, once however many ask.
    pub fn util(&mut self, util: &'static str) {
        if self.utils_seen.insert(util) {
            self.utils.push(util);
        }
    }

    /// The number list cabled into one of `id`'s inputs, as the stem of two functions in the
    /// module: `{stem}_len()`, its length as an `f32`, and `{stem}_at(item, fallback)`, the item
    /// at an `f32` index held to the list, or `fallback` where the list is empty. `None` where
    /// no list is cabled in — a single number or a knob, which [`CompileContext::input`] reads.
    ///
    /// A number list also carries `{stem}_most()`, the largest of its items' magnitudes.
    /// A color list's `{stem}_at(item, fallback)` takes and gives a `vec4f`, premultiplied, one
    /// color an element where numbers are packed four to one.
    ///
    /// The list's header rides in the uniform block and its items in the module's storage
    /// buffer ([`UniformProvider::NodeList`]), so a length change rebuilds nothing and an item
    /// is one indexed read.
    pub fn list_input(&mut self, id: NodeId, key: &'static str) -> Option<String> {
        let src = self.graph.source_of(PortRef::new(id, key))?;
        let node = self.graph.get(src.node)?;
        if !node.output(src.key).is_some_and(|p| p.ty.is_list()) {
            return None;
        }
        let stem = format!("list_{}{}_{}", node.def.slug, src.node, src.key);
        let name = format!("u_{stem}");
        let reference = Self::uniform_ref(&name);
        self.uniforms.insert(
            name,
            UniformProvider::NodeList {
                node: src.node,
                port: src.key,
            },
        );
        let color = node
            .output(src.key)
            .is_some_and(|p| p.ty == PortType::ListColor);
        if color && self.emitted.insert(stem.clone()) {
            self.functions.push(format!(
                "fn {stem}_len() -> f32 {{
    return {reference}.x;
}}

fn {stem}_at(item: f32, fallback: vec4f) -> vec4f {{
    let n = u32({reference}.x);
    if (n == 0u) {{
        return fallback;
    }}
    let k = min(u32(max(item, 0.0)), n - 1u);
    return list_items[u32({reference}.z) + k];
}}"
            ));
        }
        self.number_list_functions(&stem, &reference);
        Some(stem)
    }

    /// A number list `id` itself publishes on `port` — a key its tick publishes under,
    /// whether or not it is an output — as the stem of the functions [`Self::list_input`]
    /// writes: the list sibling of [`Self::own_uniform`], for a node whose WGSL reads a list
    /// its tick computed, as `stroke` reads its segments.
    pub fn own_list(&mut self, id: NodeId, port: &'static str) -> String {
        let slug = self.graph.get(id).map_or("", |n| n.def.slug);
        let stem = format!("list_{slug}{id}_{port}");
        let name = format!("u_{stem}");
        let reference = Self::uniform_ref(&name);
        self.uniforms
            .insert(name, UniformProvider::NodeList { node: id, port });
        self.number_list_functions(&stem, &reference);
        stem
    }

    /// [`Self::own_list`], with `{stem}_quad(q)` beside its functions: the list's items `4q`
    /// to `4q + 3` as one `vec4f`, read whole where `_at` would read each, and nothing past the
    /// list's end, for a node that lays its list out in fours.
    pub fn own_list_quads(&mut self, id: NodeId, port: &'static str) -> String {
        let stem = self.own_list(id, port);
        let quads = format!("{stem}_quad");
        if self.emitted.insert(quads.clone()) {
            let reference = Self::uniform_ref(&format!("u_{stem}"));
            self.functions.push(format!(
                "fn {quads}(q: i32) -> vec4f {{
    if (q < 0 || 4 * q >= i32({reference}.x)) {{
        return vec4f(0.0);
    }}
    return list_items[u32({reference}.z) + u32(q)];
}}"
            ));
        }
        stem
    }

    /// `{stem}_len()`, `{stem}_most()` and `{stem}_at(item, fallback)` over the number list
    /// uniform `reference`, once per module.
    fn number_list_functions(&mut self, stem: &str, reference: &str) {
        if self.emitted.insert(stem.to_string()) {
            self.functions.push(format!(
                "fn {stem}_len() -> f32 {{
    return {reference}.x;
}}

fn {stem}_most() -> f32 {{
    return {reference}.y;
}}

fn {stem}_at(item: f32, fallback: f32) -> f32 {{
    let n = u32({reference}.x);
    if (n == 0u) {{
        return fallback;
    }}
    let k = min(u32(max(item, 0.0)), n - 1u);
    return list_items[u32({reference}.z) + k / 4u][k % 4u];
}}"
            ));
        }
    }

    /// Register and name the uniform carrying a count one of `id`'s ports published, as a
    /// Time reads it: `vec2f(whole, fraction)`, the whole part wrapped at
    /// [`crate::nodes::phasor::WHOLE_WRAP`] and the `f32` of the fraction. A body that needs
    /// the count modulo a period reduces `.x` by it and adds `.y`; one that needs only the
    /// fraction reads `.y`.
    fn published_count(&mut self, id: NodeId, port: &'static str) -> String {
        let Some(node) = self.graph.get(id) else {
            self.diagnostics.push(Diagnostic::NoSuchNode(id));
            return "vec2f(0.0)".to_string();
        };
        let name = format!("u_count_{}{id}_{}", node.def.slug, port);
        let reference = Self::uniform_ref(&name);
        self.uniforms
            .insert(name, UniformProvider::NodeCount { node: id, port });
        reference
    }

    /// An unconnected input with no control. A color falls back to the hue wheel, which is why
    /// an unplugged color input shows something rather than black.
    fn fallback(ty: PortType, uv: &str) -> String {
        match ty {
            PortType::VaryingColor => format!("defaultUvMap({uv})"),
            PortType::UniformColor => "vec4f(0.0)".to_string(),
            PortType::VaryingNumber | PortType::UniformNumber => "0.0".to_string(),
            // An event, a list, a sound, notes and text never reach a shader.
            PortType::Action
            | PortType::ListAction
            | PortType::ListNumber
            | PortType::ListColor
            | PortType::SoundNumber
            | PortType::Notes
            | PortType::Text => String::new(),
            // Nothing, a long way off: a union with it is the other side alone.
            PortType::Solid => format!("vec4f({SOLID_FAR}, 0.5, 0.5, 0.5)"),
        }
    }

    /// The body a node without a generator gets for one of its outputs: a constant of
    /// the function's type — magenta, or zero — and a [`Diagnostic::Untranslated`] saying so.
    /// What `nodes::no_wgsl` returns.
    pub fn untranslated(&mut self, id: NodeId) -> String {
        let slug = self.graph.get(id).map_or("", |n| n.def.slug);
        self.diagnostics
            .push(Diagnostic::Untranslated { node: id, slug });
        match self.returning {
            PortType::VaryingNumber => "    return 0.0;".to_string(),
            PortType::Solid => format!("    return vec4f({SOLID_FAR}, 1.0, 0.0, 1.0);"),
            _ => "    return vec4f(1.0, 0.0, 1.0, 1.0);".to_string(),
        }
    }

    /// The parameter a function of port type `ty` takes: a point for a solid, a pixel's `uv`
    /// for everything else.
    fn param(ty: PortType) -> &'static str {
        if ty.is_solid() {
            "p: vec3f"
        } else {
            "uv: vec2f"
        }
    }

    /// The WGSL type a function of port type `ty` returns.
    fn wgsl_type(ty: PortType) -> &'static str {
        match ty {
            PortType::VaryingNumber => "f32",
            _ => "vec4f",
        }
    }

    /// The body that reads the picture a node drew for itself: its frame, and the margin round
    /// it, mirrored past that as an Output's frame is.
    fn own_picture(&mut self, id: NodeId, port: &'static str, ty: PortType) -> String {
        self.util(PICTURE_HEIGHT);
        let tex = self.texture_uniform(id, port);
        let sampler = self.sampler(id, port);
        let lane = if ty == PortType::VaryingNumber {
            ".r"
        } else {
            ""
        };
        format!(
            "    let size = vec2f(textureDimensions({tex}));
    let t = uv * (picture_height(size) / size) * 0.5 + 0.5;
    return textureSampleLevel({tex}, {sampler}, t, 0.0){lane};"
        )
    }

    /// Emit the function for `src` if it has not been emitted, and return its name and its
    /// port type — `None`, with a diagnostic, where the graph named something that is not
    /// there.
    fn emit(&mut self, src: PortRef) -> Option<(String, PortType)> {
        let Some(node) = self.graph.get(src.node) else {
            self.diagnostics.push(Diagnostic::NoSuchNode(src.node));
            return None;
        };
        let mut func = Self::func_name(src.node, node, src.key);
        let def = node.def;
        let Some(out) = def.output(src.key) else {
            self.diagnostics.push(Diagnostic::NoSuchOutput {
                node: src.node,
                key: src.key,
            });
            return None;
        };
        if out.ty.is_solid() && !self.solid_color {
            func.push_str("_d");
        }

        if self.emitted.contains(&func) {
            return Some((func, out.ty));
        }

        if self.nested >= MOST_NESTED {
            self.diagnostics.push(Diagnostic::TooLong(src.node));
            return None;
        }

        if self.pictures.contains(&src.node) && def.own_picture.contains(&src.key) {
            self.emitted.insert(func.clone());
            let body = self.own_picture(src.node, src.key, out.ty);
            self.functions.push(format!(
                "fn {func}({}) -> {} {{\n{body}\n}}",
                Self::param(out.ty),
                Self::wgsl_type(out.ty)
            ));
            return Some((func, out.ty));
        }

        for util in def.wgsl_utils {
            self.util(util);
        }

        // Mark before recursing so a diamond in the graph emits the function once. A cycle
        // is impossible: graph/ refuses to create one.
        self.emitted.insert(func.clone());

        // A texture output samples a uniform rather than calling upstream, so its own
        // function still has to exist for consumers to call.
        self.returning = out.ty;
        self.nested += 1;
        let mut body = (out.wgsl)(src.node, self, &func);
        // The probe: one atomic per evaluation, into the slot's spare word. Slots are
        // claimed by node, so a tapping node counts into the slot it already has.
        if self.probe {
            let base = self.tap_slot(src.node, TapKind::Evaluations) * TAP_WORDS;
            body = format!("    atomicAdd(&tap[{base} + {EVAL_WORD}], 1u);\n{body}");
        }
        // A shape in the solids chain: the generator wrote its own shape, which becomes a
        // function of its own, and the chain's turn, scale and combination wrap it.
        if out.ty.is_solid() && crate::nodes::solids::is_shape(def) {
            let own = format!("{func}_own");
            self.functions
                .push(format!("fn {own}(p: vec3f) -> vec4f {{\n{body}\n}}"));
            body = crate::nodes::solids::chain(src.node, self, &own);
        }
        self.nested -= 1;
        self.functions.push(format!(
            "fn {func}({}) -> {} {{\n{body}\n}}",
            Self::param(out.ty),
            Self::wgsl_type(out.ty)
        ));

        Some((func, out.ty))
    }
}

/// Does this Output have a shader at all — is the input the whole expression descends from
/// connected? The one thing [`wgsl::build`] answers `None` for, asked without building anything.
pub fn has_shader(graph: &Graph, output: NodeId) -> bool {
    root_of(graph, output).is_some()
}

/// The key of the input an Output's expression descends from — its first, by definition
/// order — and `None` unless something is connected to it.
fn root_of(graph: &Graph, output: NodeId) -> Option<&'static str> {
    let key = graph.get(output)?.def.inputs.first()?.key;
    graph.source_of(PortRef::new(output, key)).map(|_| key)
}

fn build_with(
    graph: &Graph,
    output: NodeId,
    ports: &[&'static str],
    probe: bool,
    pictures: HashSet<NodeId>,
) -> Option<Shader> {
    let mut ctx = CompileContext::new(graph);
    ctx.probe = probe;
    ctx.pictures = pictures;
    // A node that draws a picture for itself is the root of its own module.
    let roots = if ports.is_empty() {
        vec![ctx.input(output, root_of(graph, output)?, "uv")]
    } else {
        ctx.draws = Draws::Own;
        ctx.ports = ports.to_vec();
        if ports.len() > 1 {
            ctx.draw_together(output);
        }
        let (func, ty) = ctx.emit(PortRef::new(output, ports[0]))?;
        ctx.util(PICTURE_HEIGHT);
        let first = format!("{func}(uv * (u.u_resolution.y / picture_height(u.u_resolution)))");
        let number = |value: String| format!("vec4f(vec3f({value}), 1.0)");
        let mut roots = vec![if ty == PortType::VaryingNumber {
            number(first)
        } else {
            first
        }];
        roots.extend(
            ports[1..]
                .iter()
                .filter_map(|port| ctx.kept(output, port).map(number)),
        );
        roots
    };

    let body = wgsl::assemble(&ctx, &roots);
    Some(ctx.into_shader(body))
}

/// [`build_with`], but where that would run a node that can draw a picture for itself more than
/// once a pixel it reads the picture instead.
fn build_reading(
    graph: &Graph,
    output: NodeId,
    ports: &[&'static str],
    probe: bool,
) -> Option<Shader> {
    let whole = build_with(graph, output, ports, false, HashSet::new())?;
    let mut pictures = read_often(graph, &whole);
    // Its own outputs are what the module is of.
    pictures.remove(&output);
    if pictures.is_empty() && !probe {
        return Some(whole);
    }
    build_with(graph, output, ports, probe, pictures)
}

/// The nodes `whole`, a module with everything worked out in place, reads more than once and
/// that can draw a picture for themselves, all of a node's outputs counted together, since each
/// runs the whole of it. A Super Sampling's reads count as one: reading again
/// between the pixels is what it is for.
fn read_often(graph: &Graph, whole: &Shader) -> HashSet<NodeId> {
    let mut own = HashMap::new();
    let mut once = HashSet::new();
    for (id, node) in graph.iter() {
        if !node.def.own_picture.is_empty() {
            let ports = node.def.own_picture.iter();
            own.extend(ports.map(|port| (CompileContext::func_name(id, node, port), id)));
        } else if node.def.slug == crate::nodes::multisample::SUPERSAMPLING.slug {
            let ports = node.def.outputs.iter();
            once.extend(ports.map(|o| CompileContext::func_name(id, node, o.key)));
        }
    }
    if own.is_empty() {
        return HashSet::new();
    }
    let mut runs: HashMap<NodeId, u64> = HashMap::new();
    for (name, times) in weight::runs_of(&whole.body, |f| own.contains_key(f), |f| once.contains(f))
    {
        let all = runs.entry(own[name]).or_insert(0);
        *all = all.saturating_add(times);
    }
    runs.retain(|_, times| *times > 1);
    runs.into_keys().collect()
}

/// One inlet of a simulation node: its inputs evaluated over the frame, red to alpha, by the
/// same `fs_main` an Output's module has, so a texel of the inlet is the value at the point of
/// the frame it covers. See [`wgsl::build_inlet`].
fn build_inlet(graph: &Graph, node: NodeId, inlet: &crate::nodes::sim::Inlet) -> Shader {
    let whole = build_inlet_with(graph, node, inlet, HashSet::new());
    let pictures = read_often(graph, &whole);
    if pictures.is_empty() {
        return whole;
    }
    build_inlet_with(graph, node, inlet, pictures)
}

fn build_inlet_with(
    graph: &Graph,
    node: NodeId,
    inlet: &crate::nodes::sim::Inlet,
    pictures: HashSet<NodeId>,
) -> Shader {
    use crate::nodes::sim::InletReads;
    let mut ctx = CompileContext::new(graph);
    ctx.pictures = pictures;
    let root = match inlet.reads {
        InletReads::Numbers(keys) => {
            let mut lanes: Vec<String> = keys
                .iter()
                .take(4)
                .map(|key| ctx.input(node, key, "uv"))
                .collect();
            lanes.resize(4, "0.0".to_string());
            format!("vec4f({})", lanes.join(", "))
        }
        InletReads::Color(key) => ctx.input(node, key, "uv"),
    };
    let body = wgsl::assemble(&ctx, &[root]);
    ctx.into_shader(body)
}

/// The most textures one pass binds: WebGPU's floor for sampled textures in a stage, which
/// every adapter wgpu runs on offers. A workspace whose pass would bind more is drawn in
/// batches, each under it. See [`wgsl::build_pass`].
pub const PASS_TEXTURES: usize = 16;

/// One thing a pass does: run a node's measurement, or draw a port's thumbnail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Measure(NodeId),
    Thumb(PortRef),
}

/// Everything one workspace's pass does, in order: `measured`'s measurements, then — where
/// `thumbs` — every varying output of every node shown on the workspace, connected or not,
/// in id order.
fn pass_items(
    graph: &Graph,
    workspace: crate::graph::WorkspaceId,
    measured: &[NodeId],
    thumbs: bool,
) -> Vec<Item> {
    let mut items: Vec<Item> = measured.iter().map(|id| Item::Measure(*id)).collect();
    if !thumbs || !thumbs_enabled() {
        return items;
    }
    for (id, node) in graph.iter() {
        if !node.workspaces.contains(&workspace) || node.def.is_output {
            continue;
        }
        for port in &node.outputs {
            // A port with no WGSL would only be the placeholder's magenta.
            let translated = node.def.output(port.key).is_some_and(|o| {
                !std::ptr::fn_addr_eq(o.wgsl, crate::nodes::no_wgsl as crate::nodes::GenFn)
            });
            if port.ty.is_varying() && translated {
                items.push(Item::Thumb(PortRef::new(id, port.key)));
            }
        }
    }
    items
}

/// One thumbnail of a workspace's pass.
struct Thumb {
    port: PortRef,
    ty: PortType,
    /// The function it is drawn by, which leaves what it shows in the variable `kept` where that is
    /// not what it returns.
    func: String,
    kept: Option<String>,
}

/// One module doing `items`, in order: the measurements' slots come first, so a thumbnail's
/// words start after the last. With it, the function each thumbnail is drawn by. `None` where
/// it does nothing.
fn build_items(graph: &Graph, items: &[Item]) -> Option<(Shader, Vec<String>)> {
    let mut ctx = CompileContext::new(graph);
    ctx.draws = Draws::Pass;
    for item in items {
        if let Item::Measure(id) = item {
            ctx.measure_node(*id);
        }
    }
    // A node's outputs that one run gives are drawn by one, where they are all here.
    for (id, node) in graph.iter() {
        let own = node.def.own_picture;
        let mut thumbs = own.iter().map(|key| Item::Thumb(PortRef::new(id, key)));
        if own.len() > 1 && thumbs.all(|thumb| items.contains(&thumb)) {
            ctx.draw_together(id);
        }
    }
    for item in items {
        let Item::Thumb(port) = item else { continue };
        let first = (graph.get(port.node)).and_then(|n| n.def.own_picture.first());
        let kept = ctx
            .kept(port.node, port.key)
            .filter(|_| first != Some(&port.key));
        // The run that gives it, in place of one of its own.
        let src = match (&kept, first) {
            (Some(_), Some(first)) => PortRef::new(port.node, first),
            _ => *port,
        };
        if let Some((func, ty)) = ctx.emit(src) {
            // A solid's thumbnail is a small render of it, which marches its distance alone.
            if ty.is_solid() {
                ctx.solid_color = false;
                let _ = ctx.emit(src);
                ctx.solid_color = true;
            }
            ctx.thumbs.push(Thumb {
                port: *port,
                ty: if kept.is_some() {
                    PortType::VaryingNumber
                } else {
                    ty
                },
                func,
                kept,
            });
        }
    }
    if ctx.thumbs.is_empty() && ctx.taps.is_empty() {
        return None;
    }
    let body = wgsl::assemble_pass(&ctx);
    let drawn = wgsl::thumb_functions(&ctx);
    let shader = ctx.into_shader(body);
    Some((shader, drawn))
}

/// The textures a module binds, by uniform name.
fn textures_of(shader: &Shader) -> BTreeSet<std::sync::Arc<str>> {
    shader
        .uniforms
        .iter()
        .filter(|(_, p)| matches!(p, UniformProvider::NodeTexture { .. }))
        .map(|(name, _)| std::sync::Arc::clone(name))
        .collect()
}

/// The most a workspace's thumbnails weigh together, in bytes of WGSL with every call written
/// out ([`weight`]). Past it the lightest are kept, so what a chain loses is the thumbnails
/// nearest its end, and no more of a driver's memory goes into thumbnails however long it is.
pub const PASS_WEIGHT: u64 = 1_100_000;

/// The ports whose thumbnails a pass has room for, the lightest first, where the whole of it is
/// over [`PASS_WEIGHT`]; `None` where all of them are.
fn within_weight(whole: &Shader, drawn: &[String]) -> Option<HashSet<PortRef>> {
    let weights = weight::written_out(&whole.body);
    let weight = |name: &String| weights.get(name.as_str()).copied().unwrap_or(0);
    // By function, since the thumbnails one run gives are kept or lost together.
    let mut runs: BTreeMap<(u64, &String), Vec<PortRef>> = BTreeMap::new();
    for (name, (port, _)) in drawn.iter().zip(&whole.thumbs) {
        runs.entry((weight(name), name)).or_default().push(*port);
    }
    let sum = |runs: &BTreeMap<(u64, &String), Vec<PortRef>>| {
        runs.keys().fold(0u64, |s, (w, _)| s.saturating_add(*w))
    };
    if sum(&runs) <= PASS_WEIGHT {
        return None;
    }
    while sum(&runs) > PASS_WEIGHT {
        runs.pop_last();
    }
    Some(runs.into_values().flatten().collect())
}

/// `expr` with every box it asks for more than once asked for once, by a `let` before it: a driver
/// writes a call out wherever it stands, and a Bend's box names its input's forty times.
fn asked_once(expr: &str) -> (String, String) {
    use std::fmt::Write as _;
    let (mut bound, mut left) = (String::new(), expr.to_string());
    let mut at = 0;
    while let Some(start) = left[at..].find("sdb_").map(|i| at + i) {
        let Some(end) = left[start..].find("()").map(|i| start + i + 2) else {
            break;
        };
        let call = left[start..end].to_string();
        at = end;
        if left.matches(&call).count() > 1 {
            let name = format!("b{}", bound.lines().count());
            let _ = writeln!(bound, "    let {name} = {call};");
            left = left.replace(&call, &name);
            at = start;
        }
    }
    (bound, left)
}

/// One workspace's pass, in as many batches as keep each under [`PASS_TEXTURES`]: one module
/// where the whole binds few enough, which is every workspace but a crowded one. See
/// [`wgsl::build_pass`].
fn build_pass(
    graph: &Graph,
    workspace: crate::graph::WorkspaceId,
    measured: &[NodeId],
    thumbs: bool,
) -> Vec<Shader> {
    let mut items = pass_items(graph, workspace, measured, thumbs);
    let Some((mut whole, drawn)) = build_items(graph, &items) else {
        return Vec::new();
    };
    if let Some(kept) = within_weight(&whole, &drawn) {
        items.retain(|item| match item {
            Item::Measure(_) => true,
            Item::Thumb(port) => kept.contains(port),
        });
        match build_items(graph, &items) {
            Some((lighter, _)) => whole = lighter,
            None => return Vec::new(),
        }
    }
    if textures_of(&whole).len() <= PASS_TEXTURES {
        return vec![whole];
    }
    // Greedy, in the pass's own order: an item joins the batch being filled while the
    // textures they bind together stay under the limit. One that alone binds more is a
    // batch of its own, and fails to link as an Output that binds as many would.
    let mut batches: Vec<(Vec<Item>, BTreeSet<std::sync::Arc<str>>)> = Vec::new();
    for item in items {
        let needs =
            build_items(graph, &[item]).map_or_else(BTreeSet::new, |(s, _)| textures_of(&s));
        match batches.last_mut() {
            Some((members, bound))
                if bound.union(&needs).count() <= PASS_TEXTURES || members.is_empty() =>
            {
                members.push(item);
                bound.extend(needs);
            }
            _ => batches.push((vec![item], needs)),
        }
    }
    batches
        .iter()
        .filter_map(|(members, _)| build_items(graph, members))
        .map(|(shader, _)| shader)
        .collect()
}

/// One node's measurement alone, as its pass runs it.
fn build_measure(graph: &Graph, id: NodeId) -> Option<Shader> {
    build_items(graph, &[Item::Measure(id)]).map(|(shader, _)| shader)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes;
    use emath::Pos2;

    fn probe() -> (Graph, NodeId) {
        let mut g = Graph::new();
        let n = nodes::add_to_graph(&mut g, "probe", Pos2::ZERO).unwrap();
        (g, n)
    }

    #[test]
    fn a_connected_varying_input_becomes_a_call() {
        let mut g = Graph::new();
        let a = nodes::add_to_graph(&mut g, "probe", Pos2::ZERO).unwrap();
        let b = nodes::add_to_graph(&mut g, "probe", Pos2::ZERO).unwrap();
        g.connect(PortRef::new(a, "output"), PortRef::new(b, "input"))
            .unwrap();

        let mut ctx = CompileContext::new(&g);
        // A field cabled in is the upstream node's function, evaluated at this point.
        assert_eq!(ctx.input(b, "input", "uv"), "probe1_output(uv)");
    }

    #[test]
    fn a_bare_float_input_falls_back_to_zero() {
        let (g, n) = probe();
        let mut ctx = CompileContext::new(&g);
        assert_eq!(ctx.input(n, "bare", "uv"), "0.0");
        assert!(ctx.uniforms.is_empty(), "and declares nothing");
    }

    #[test]
    fn a_bare_color_input_falls_back_to_the_generative_map() {
        let mut g = Graph::new();
        let out = nodes::add_to_graph(&mut g, "output", Pos2::ZERO).unwrap();
        let mut ctx = CompileContext::new(&g);
        assert_eq!(ctx.input(out, "input", "uv"), "defaultUvMap(uv)");
    }

    /// The hue wheel stands still: it is a function of the point alone, so an unplugged color
    /// input draws the same wheel at every moment and a loop closes on it at any length.
    #[test]
    fn the_hue_wheel_reads_no_time() {
        let prelude = super::wgsl::PRELUDE;
        let start = prelude
            .find("fn defaultUvMap")
            .expect("the prelude has the wheel");
        let body = &prelude[start..];
        let body = &body[..body.find("\n}").expect("the function ends")];
        assert!(!body.contains("u_time"), "{body}");
    }

    fn add(g: &mut Graph, slug: &str) -> NodeId {
        nodes::add_to_graph(g, slug, Pos2::ZERO).expect("in the registry")
    }

    /// The body of the function `name` in `module`, from its signature to its closing brace.
    fn function<'m>(module: &'m str, name: &str) -> &'m str {
        let start = module
            .find(&format!("fn {name}("))
            .unwrap_or_else(|| panic!("no fn {name} in:\n{module}"));
        let body = &module[start..];
        &body[..body.find("\n}").expect("the function ends")]
    }

    /// `chain`'s nodes cabled solid to solid in order, into a `solidrender`, into an Output:
    /// the graph, the chain's ids and the Output's.
    fn solid_chain(chain: &[&str]) -> (Graph, Vec<NodeId>, NodeId) {
        let mut g = Graph::new();
        let ids: Vec<NodeId> = chain.iter().map(|slug| add(&mut g, slug)).collect();
        for pair in ids.windows(2) {
            g.connect(
                PortRef::new(pair[0], "solid"),
                PortRef::new(pair[1], "input"),
            )
            .unwrap();
        }
        let render = add(&mut g, "solidrender");
        let out = add(&mut g, "output");
        g.connect(
            PortRef::new(*ids.last().unwrap(), "solid"),
            PortRef::new(render, "solid"),
        )
        .unwrap();
        g.connect(PortRef::new(render, "output"), PortRef::new(out, "input"))
            .unwrap();
        (g, ids, out)
    }

    /// Every solid on the way to a render is two functions of a point: the whole, and the
    /// distance alone with a `_d` suffix, each calling the same variant of its input.
    #[test]
    fn a_solid_compiles_whole_and_as_its_distance_alone() {
        let (g, ids, out) = solid_chain(&["sphere", "place", "inflate"]);
        let shader = wgsl::build(&g, out).expect("connected");
        assert!(shader.diagnostics.is_empty(), "{:?}", shader.diagnostics);
        let (sphere, place, round) = (ids[0], ids[1], ids[2]);
        for name in [
            format!("sphere{sphere}_solid"),
            format!("place{place}_solid"),
            format!("inflate{round}_solid"),
        ] {
            for variant in [name.clone(), format!("{name}_d")] {
                assert!(
                    shader
                        .body
                        .contains(&format!("fn {variant}(p: vec3f) -> vec4f {{")),
                    "{variant}:\n{}",
                    shader.body
                );
            }
        }
        let whole = function(&shader.body, &format!("inflate{round}_solid"));
        assert!(whole.contains(&format!("place{place}_solid(")), "{whole}");
        assert!(
            !whole.contains(&format!("place{place}_solid_d(")),
            "{whole}"
        );
        let dist = function(&shader.body, &format!("inflate{round}_solid_d"));
        assert!(dist.contains(&format!("place{place}_solid_d(")), "{dist}");
    }

    /// The distance alone of a Texture and of a Paint is its input's distance alone: no
    /// picture is sampled and no color is read, which the whole of each does.
    #[test]
    fn the_distance_alone_reads_no_picture_and_no_color() {
        let (mut g, ids, out) = solid_chain(&["sphere", "surfacetexture", "paint"]);
        let (sphere, texture, paint) = (ids[0], ids[1], ids[2]);
        let picture = add(&mut g, "checkerboard");
        g.connect(
            PortRef::new(picture, "output"),
            PortRef::new(texture, "picture"),
        )
        .unwrap();
        for projection in ["all", "front", "sphere"] {
            g.get_mut(texture)
                .unwrap()
                .options
                .insert("projection", projection.to_string());
            let shader = wgsl::build(&g, out).expect("connected");
            assert!(shader.diagnostics.is_empty(), "{:?}", shader.diagnostics);

            let whole = function(&shader.body, &format!("surfacetexture{texture}_solid"));
            assert!(whole.contains("checkerboard"), "{projection}: {whole}");
            let dist = function(&shader.body, &format!("surfacetexture{texture}_solid_d"));
            assert!(!dist.contains("checkerboard"), "{projection}: {dist}");
            assert!(!dist.contains("u."), "{projection}: {dist}");
            assert!(
                dist.contains(&format!("sphere{sphere}_solid_d(p)")),
                "{dist}"
            );

            let whole = function(&shader.body, &format!("paint{paint}_solid"));
            assert!(whole.contains("u."), "the whole reads its color: {whole}");
            let dist = function(&shader.body, &format!("paint{paint}_solid_d"));
            assert!(!dist.contains("u."), "{dist}");
            assert!(
                dist.contains(&format!("surfacetexture{texture}_solid_d(p)")),
                "{dist}"
            );
        }
    }

    /// A picture's aspect is its texture's, found through every node that leaves its frame in
    /// place and past an Output's frame no further, and 16:9 where a node moves the picture,
    /// where there is no texture, and where nothing is cabled in.
    #[test]
    fn a_pictures_aspect_is_its_textures() {
        let mut g = Graph::new();
        let text = add(&mut g, "text");
        let blur = add(&mut g, "blur");
        let zoom = add(&mut g, "zoom");
        let extrude = add(&mut g, "extrude");
        let out = add(&mut g, "output");
        let into = PortRef::new(extrude, "profile");
        let aspect = |g: &Graph| CompileContext::new(g).frame_aspect(extrude, "profile");
        assert_eq!(aspect(&g), UNFRAMED_ASPECT);

        g.connect(PortRef::new(blur, "output"), into).unwrap();
        assert_eq!(aspect(&g), UNFRAMED_ASPECT);

        g.connect(PortRef::new(text, "output"), PortRef::new(blur, "input"))
            .unwrap();
        let ink = format!("frame_aspect(textureDimensions(u_texture_text{text}_ink))");
        assert_eq!(aspect(&g), ink);

        g.connect(PortRef::new(text, "output"), PortRef::new(zoom, "input"))
            .unwrap();
        g.connect(PortRef::new(zoom, "output"), PortRef::new(blur, "input"))
            .unwrap();
        assert_eq!(aspect(&g), UNFRAMED_ASPECT);

        // An Output fed by its own frame: the walk ends at the texture.
        g.connect(PortRef::new(out, "frame"), PortRef::new(blur, "input"))
            .unwrap();
        g.connect(PortRef::new(blur, "output"), PortRef::new(out, "input"))
            .unwrap();
        let frame = format!("frame_aspect(textureDimensions(u_texture_output{out}_frame))");
        assert_eq!(aspect(&g), frame);
    }

    /// An unconnected solid input is nothing, `SOLID_FAR` away, in both variants.
    #[test]
    fn an_unconnected_solid_input_is_nothing_far_away() {
        let mut g = Graph::new();
        let render = add(&mut g, "solidrender");
        let union = add(&mut g, "union");
        let nothing = format!("vec4f({SOLID_FAR}, 0.5, 0.5, 0.5)");
        let mut ctx = CompileContext::new(&g);
        assert_eq!(ctx.input(render, "solid", "p"), nothing);
        for color in [true, false] {
            assert_eq!(ctx.solid_input(render, "solid", "pp", color), nothing);
            assert_eq!(ctx.solid_input(union, "b", "p", color), nothing);
        }
        assert!(
            ctx.solid_color(),
            "solid_input restores the variant it found"
        );
        assert!(ctx.uniforms.is_empty(), "and declares nothing");
        assert!(SOLID_FAR.parse::<f32>().is_ok_and(|far| far > 80.0));
    }

    /// A solid connects to a solid and to nothing else, either way; a solid node's number
    /// takes a field, read at the point, and a CPU node's number as well.
    #[test]
    fn a_solid_feeds_only_a_solid() {
        use PortType::*;
        let all = [
            VaryingNumber,
            VaryingColor,
            UniformNumber,
            UniformColor,
            Action,
            Solid,
        ];
        for ty in all {
            assert_eq!(Solid.feeds(ty), ty == Solid, "Solid into {ty:?}");
            assert_eq!(ty.feeds(Solid), ty == Solid, "{ty:?} into Solid");
        }
        assert!(!VaryingNumber.feeds(UniformNumber));

        let mut g = Graph::new();
        let sphere = add(&mut g, "sphere");
        let union = add(&mut g, "union");
        let out = add(&mut g, "output");
        let picture = add(&mut g, "checkerboard");
        let field = add(&mut g, "vignette");
        let slew = add(&mut g, "slew");
        assert!(
            g.connect(PortRef::new(sphere, "solid"), PortRef::new(out, "input"))
                .is_err()
        );
        assert!(
            g.connect(PortRef::new(picture, "output"), PortRef::new(union, "a"))
                .is_err()
        );
        assert!(
            g.connect(PortRef::new(field, "mask"), PortRef::new(sphere, "radius"))
                .is_ok()
        );
        assert!(
            g.connect(PortRef::new(slew, "output"), PortRef::new(sphere, "x"))
                .is_ok()
        );
        assert!(
            g.connect(PortRef::new(sphere, "solid"), PortRef::new(union, "a"))
                .is_ok()
        );
    }
}
