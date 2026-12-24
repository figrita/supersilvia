// SPDX-License-Identifier: AGPL-3.0-or-later

//! A composability matrix for the Solids nodes, headless: a table of numbers for "this
//! combination is slow" and "this combination clips".
//!
//! ```sh
//! cargo run --release --example solid_matrix -- [--out dir] [--only substring]... [--quick]
//!     [--size 320x180] [--frames 12] [--top 10]
//! cargo run --release --example solid_matrix -- --check
//! ```
//!
//! Every case is a chain of solid nodes into Render 3D into an Output, built in code from the
//! node registry by family, so a new Solids node joins the matrix when it is registered:
//!
//! - **alone**: every node with an Onto row, by itself;
//! - **modifier**: every other solid node (Space, Surface, Color, Combine, Fold) over Sphere,
//!   Box and Octahedron — the last one a bound and not an exact distance;
//! - **repeat**: the four repeats (Counted and Forever Repeat, Repeat Around, Scatter on Sphere)
//!   over the same three;
//! - **pair**: every single-input modifier then each repeat, and each repeat then the modifier,
//!   over Sphere;
//! - **nested**: each repeat inside each repeat.
//!
//! Controls are at their defaults except where the default makes a node a no-op
//! ([`overrides`]). The camera is fixed, the size small, the adapter the integrated GPU.
//!
//! Per case it records, from three renders of the same graph:
//!
//! - **GPU ms** of the Output's span (`Renderer::gpu_time`) and the **wall ms** of a draw
//!   waited for, each the median of the frames after a warm-up, and the **link ms** from the
//!   first draw to the program being ready, the shader compile and link together;
//! - **mean and max steps** of the march and the **share of pixels that ran out of steps**,
//!   from the case's module with Steps shading, whose return is replaced in the harness's copy
//!   of the WGSL by the heat itself, `count / Steps`, in the red channel, because the shading's
//!   own colors do not say a count back exactly (a heat from 0.5 to 0.75 all paints `(1, 1, 0)`);
//! - **reference error**, the share of pixels whose color differs by more than
//!   [`THRESHOLD`] from the same graph at Steps 512 and Step [`SAFE_STEP`], so a cut, crusted
//!   or speckled silhouette is a number;
//! - which **path the repeats took**: `listing` when every repeat is among the module's
//!   listed repeats (`Shader::instancing`), `folding` when none is, else `mixed`. The draw that
//!   outgrows the listing buffers and falls back to folding is found by the renderer at run time
//!   and is not visible here.
//!
//! It writes `matrix.csv`, `summary.txt` and, for the worst few by each measure, the picture
//! and its reference as PNGs into `--out` (default `target/solid-matrix/`). Timings taken
//! while anything else uses the GPU are indicative only.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use supersilvia::compile::{self, Shader, UniformProvider, UniformType, wgsl};
use supersilvia::graph::{ControlValue, Graph, NodeId, PortRef, PortType};
use supersilvia::nodes::{self, Category, REGISTRY};
use supersilvia::render::adapter::Asked;
use supersilvia::render::{FrameJob, Gpu, OutputJob, OutputMode, Renderer, UniformValue, readback};

/// The size every case is drawn at.
const DEFAULT_SIZE: (u32, u32) = (320, 180);

/// How much one channel may differ from the reference before a pixel counts as different.
const THRESHOLD: f32 = 0.1;

/// The Step the reference march takes, with Steps 512.
const SAFE_STEP: f32 = 0.4;

/// Frames drawn before readings count.
const WARM: usize = 5;

/// The line of Render 3D's WGSL that paints the Steps shading.
const STEPS_RETURN: &str = "return vec4f(clamp(vec3f(2.0 * heat, 2.0 - 2.0 * abs(2.0 * heat - 1.0) * 1.0, 1.0 - 2.0 * heat), vec3f(0.0), vec3f(1.0)), 1.0);";

/// Wgpu errors raised on the device, collected by the case that caused them.
static DEVICE_ERRORS: Mutex<Vec<String>> = Mutex::new(Vec::new());

// ------------------------------------------------------------------------------- cases

/// One node in a chain: its slug and the variant of it that is meant (a repeat's extent).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Link {
    slug: &'static str,
    variant: &'static str,
}

impl Link {
    const fn new(slug: &'static str) -> Self {
        Self { slug, variant: "" }
    }

    fn label(self) -> String {
        if self.variant.is_empty() {
            self.slug.to_string()
        } else {
            format!("{}[{}]", self.slug, self.variant)
        }
    }

    fn is_repeat(self) -> bool {
        REPEAT_SLUGS.contains(&self.slug)
    }
}

/// One thing to draw: a base shape and what is chained on it, innermost first.
#[derive(Clone, Debug)]
struct Case {
    kind: &'static str,
    chain: Vec<Link>,
}

impl Case {
    fn name(&self) -> String {
        let chain: Vec<String> = self.chain.iter().map(|l| l.label()).collect();
        format!("{}: {}", self.kind, chain.join(" > "))
    }
}

/// The controls set on a node where its default draws nothing different from having no node:
/// Place at the origin, Stretch at one, a plane through the origin and a Mirror of a ball.
fn overrides(slug: &str) -> &'static [(&'static str, f32)] {
    match slug {
        "place" => &[("x", 0.6), ("yaw", 0.12), ("scale", 1.2)],
        "stretch" => &[("sx", 1.6), ("sy", 0.7)],
        "foldplane" => &[("offset", 0.3), ("yaw", 0.1)],
        _ => &[],
    }
}

/// The controls a base shape takes in a case that is not that shape alone: moved off the
/// center, so a mirror, a fold plane or a ring has something to do.
const BASE_OFFSET: (&str, f32) = ("x", 0.4);

/// The kinds that lay copies of their input.
const REPEAT_SLUGS: [&str; 3] = ["repeatgrid", "repeataround", "scattersphere"];

/// The repeats, in the variants that take different paths.
const REPEATS: [Link; 4] = [
    Link {
        slug: "repeatgrid",
        variant: "counted",
    },
    Link {
        slug: "repeatgrid",
        variant: "forever",
    },
    Link::new("repeataround"),
    Link::new("scattersphere"),
];

/// The bases a modifier or a repeat is laid over: two exact and one a bound.
const BASES: [&str; 3] = ["sphere", "box", "octahedron"];

/// Shapes: a node with an Onto row, which makes a solid on its own.
fn is_shape(def: &nodes::NodeDef) -> bool {
    def.category == Category::Solid && def.inputs.iter().any(|i| i.key == "onto")
}

/// Modifiers: any other solid node publishing a solid that is not a repeat.
fn is_modifier(def: &nodes::NodeDef) -> bool {
    def.category == Category::Solid
        && def.slug != "solidrender"
        && !REPEAT_SLUGS.contains(&def.slug)
        && !is_shape(def)
        && def.outputs.iter().any(|o| o.ty == PortType::Solid)
}

/// The solid inputs of a modifier, in declaration order.
fn solid_inputs(def: &nodes::NodeDef) -> Vec<&'static str> {
    def.inputs
        .iter()
        .filter(|i| i.ty == PortType::Solid)
        .map(|i| i.key)
        .collect()
}

/// Every case of the matrix, in a stable order. `quick` keeps one base, a handful of
/// modifiers in the pairs and a few shapes.
fn enumerate(quick: bool) -> Vec<Case> {
    let mut shapes: Vec<&nodes::NodeDef> =
        REGISTRY.iter().copied().filter(|d| is_shape(d)).collect();
    let mut modifiers: Vec<&nodes::NodeDef> = REGISTRY
        .iter()
        .copied()
        .filter(|d| is_modifier(d))
        .collect();
    shapes.sort_by_key(|d| d.slug);
    modifiers.sort_by_key(|d| d.slug);
    let bases: &[&str] = if quick { &BASES[..1] } else { &BASES };
    let mut cases = Vec::new();

    for d in &shapes {
        if quick && !["sphere", "box", "octahedron", "torus", "mandelbulb"].contains(&d.slug) {
            continue;
        }
        cases.push(Case {
            kind: "alone",
            chain: vec![Link::new(d.slug)],
        });
    }
    for m in &modifiers {
        for base in bases {
            cases.push(Case {
                kind: "modifier",
                chain: vec![Link::new(base), Link::new(m.slug)],
            });
        }
    }
    for r in REPEATS {
        for base in bases {
            cases.push(Case {
                kind: "repeat",
                chain: vec![Link::new(base), r],
            });
        }
    }
    let single: Vec<&&nodes::NodeDef> = modifiers
        .iter()
        .filter(|m| solid_inputs(m).len() == 1)
        .filter(|m| {
            !quick
                || [
                    "twist",
                    "displace",
                    "noisedisplace",
                    "place",
                    "shell",
                    "warp",
                ]
                .contains(&m.slug)
        })
        .collect();
    for m in single {
        for r in REPEATS {
            cases.push(Case {
                kind: "pair",
                chain: vec![Link::new("sphere"), Link::new(m.slug), r],
            });
            cases.push(Case {
                kind: "pair",
                chain: vec![Link::new("sphere"), r, Link::new(m.slug)],
            });
        }
    }
    for outer in REPEATS {
        for inner in REPEATS {
            if quick && outer.slug == "scattersphere" {
                continue;
            }
            cases.push(Case {
                kind: "nested",
                chain: vec![Link::new("sphere"), inner, outer],
            });
        }
    }
    cases
}

// ------------------------------------------------------------------------------- graphs

/// A built case: the graph and the nodes the harness changes or draws.
struct Built {
    graph: Graph,
    render: NodeId,
    output: NodeId,
    repeats: usize,
}

fn add(g: &mut Graph, slug: &str) -> NodeId {
    nodes::add_to_graph(g, slug, emath::Pos2::ZERO).unwrap_or_else(|| panic!("no node {slug:?}"))
}

fn set(g: &mut Graph, node: NodeId, key: &'static str, value: f32) {
    g.get_mut(node)
        .expect("in the graph")
        .controls
        .insert(key, ControlValue::Float(value));
}

fn choose(g: &mut Graph, node: NodeId, key: &'static str, value: &str) {
    g.get_mut(node)
        .expect("in the graph")
        .options
        .insert(key, value.to_string());
}

/// The solid output key of a node.
fn solid_out(g: &Graph, node: NodeId) -> &'static str {
    g.get(node)
        .expect("in the graph")
        .outputs
        .iter()
        .find(|o| o.ty == PortType::Solid)
        .expect("a solid output")
        .key
}

/// One node of a chain, added with its variant, its overrides and a picture on every picture
/// row it has.
fn add_link(g: &mut Graph, link: Link, base: bool) -> NodeId {
    let id = add(g, link.slug);
    if link.slug == "repeatgrid" {
        choose(g, id, "extent", link.variant);
    }
    for (key, value) in overrides(link.slug) {
        set(g, id, key, *value);
    }
    if base {
        set(g, id, BASE_OFFSET.0, BASE_OFFSET.1);
    }
    let pictures: Vec<&'static str> = g
        .get(id)
        .expect("in the graph")
        .inputs
        .iter()
        .filter(|i| i.ty == PortType::VaryingColor)
        .map(|i| i.key)
        .collect();
    for key in pictures {
        let picture = add(g, "checkerboard");
        g.connect(PortRef::new(picture, "output"), PortRef::new(id, key))
            .expect("a picture into a picture row");
    }
    id
}

fn build(case: &Case) -> Built {
    let mut g = Graph::new();
    let alone = case.kind == "alone";
    let mut previous: Option<NodeId> = None;
    let mut repeats = 0;
    for (i, link) in case.chain.iter().enumerate() {
        let def = nodes::find(link.slug).expect("in the registry");
        let id = add_link(&mut g, *link, i == 0 && !alone);
        if link.is_repeat() {
            repeats += 1;
        }
        if let Some(below) = previous {
            let out = PortRef::new(below, solid_out(&g, below));
            let inputs = solid_inputs(def);
            let first = *inputs.first().expect("a solid input");
            g.connect(out, PortRef::new(id, first)).expect("a chain");
            if let Some(second) = inputs.get(1) {
                // A second operand beside the chain: a sphere off to one side.
                let other = add(&mut g, "sphere");
                set(&mut g, other, "x", 0.9);
                g.connect(PortRef::new(other, "solid"), PortRef::new(id, second))
                    .expect("a second operand");
            }
        }
        previous = Some(id);
    }
    let top = previous.expect("a chain");
    let render = add(&mut g, "solidrender");
    let output = add(&mut g, "output");
    let from = PortRef::new(top, solid_out(&g, top));
    g.connect(from, PortRef::new(render, "solid"))
        .expect("render");
    g.connect(
        PortRef::new(render, "output"),
        PortRef::new(output, "input"),
    )
    .expect("output");
    for (key, value) in [("orbit", 0.08), ("tilt", 0.06), ("distance", 7.0)] {
        set(&mut g, render, key, value);
    }
    Built {
        graph: g,
        render,
        output,
        repeats,
    }
}

// ------------------------------------------------------------------------------- rendering

/// The values the synth would resolve for `shader`: every control and option off the graph.
fn resolve(g: &Graph, shader: &Shader) -> Vec<(Arc<str>, UniformValue)> {
    let duals = nodes::cpu::evaluate_duals(g);
    shader
        .uniforms
        .iter()
        .filter_map(|(name, provider)| {
            let value = match provider {
                UniformProvider::Control { node, key, .. } => {
                    match g.get(*node)?.controls.get(key)? {
                        ControlValue::Float(v) => UniformValue::Float(*v),
                        ControlValue::Color(v) => UniformValue::Vec4(nodes::alpha::premultiply(*v)),
                    }
                }
                UniformProvider::NodeTexture { node, port } => {
                    UniformValue::NodeTexture(PortRef::new(*node, port))
                }
                UniformProvider::NodeUniform { node, port, ty } => match ty {
                    UniformType::Vec4 => UniformValue::Vec4(nodes::alpha::premultiply(
                        duals
                            .colors
                            .get(&PortRef::new(*node, port))
                            .copied()
                            .unwrap_or([0.0; 4]),
                    )),
                    _ => UniformValue::Float(0.0),
                },
                UniformProvider::NodeList { .. } => UniformValue::List(Vec::new()),
                UniformProvider::NodeCount { .. } => UniformValue::Vec2([0.0; 2]),
                UniformProvider::Formula { node, index, .. } => UniformValue::Float(
                    g.get(*node)?.formula()?.program().constants()[*index] as f32,
                ),
                UniformProvider::Option { node, key } => {
                    let n = g.get(*node)?;
                    let value = n.options.get(key).map_or("", |v| v.as_str());
                    UniformValue::Int(n.def.option(key)?.index_of(value))
                }
            };
            Some((Arc::clone(name), value))
        })
        .collect()
}

/// What one render of a module gave.
struct Drawn {
    /// Link time from the first draw to a ready program.
    link_ms: f32,
    /// Median GPU span of the Output, where the device times it.
    gpu_ms: Option<f32>,
    /// Median wall time of a draw waited for.
    wall_ms: f32,
    /// Every channel of every pixel, rows bottom first.
    pixels: Vec<f32>,
}

fn median(mut v: Vec<f32>) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f32::total_cmp);
    Some(v[v.len() / 2])
}

/// Draw `shader` as `output` at `size` for `frames` frames and read the last one back.
fn draw(
    gpu: &Gpu,
    g: &Graph,
    output: NodeId,
    shader: &Arc<Shader>,
    size: (u32, u32),
    frames: usize,
) -> Result<Drawn, String> {
    let values = resolve(g, shader);
    let mut renderer = Renderer::new(gpu.clone()).map_err(|e| format!("renderer: {e}"))?;
    let job = |send: bool, mode| FrameJob {
        time: 0.0,
        outputs: vec![OutputJob {
            node: output,
            resolution: size,
            scale: 1,
            shader: send.then(|| Arc::clone(shader)),
            source: compile::source_hash(&shader.body),
            mode,
            uniforms: values.clone(),
            taps: shader.taps.len(),
            clear: false,
            asks: supersilvia::timeline::Asks::default(),
            clip: None,
            layers: None,
        }],
        ..FrameJob::default()
    };
    let started = Instant::now();
    renderer.draw(&job(true, OutputMode::Draw));
    let deadline = started + Duration::from_secs(180);
    while renderer.awaiting_shader(output) || renderer.is_linking(output) {
        if Instant::now() > deadline {
            return Err("the program never linked".into());
        }
        renderer.draw(&job(false, OutputMode::Suspended));
        std::thread::sleep(Duration::from_millis(1));
    }
    let link_ms = started.elapsed().as_secs_f32() * 1000.0;
    if let Some(e) = renderer.errors.get(&output) {
        return Err(format!("link: {e}"));
    }
    let mut gpu_ms = Vec::new();
    let mut wall_ms = Vec::new();
    for frame in 0..WARM + frames {
        let t = Instant::now();
        renderer.draw(&job(false, OutputMode::Draw));
        wait(gpu);
        if frame >= WARM {
            wall_ms.push(t.elapsed().as_secs_f32() * 1000.0);
            if let Some(time) = renderer.gpu_time(output) {
                gpu_ms.push(time.latest);
            }
        }
    }
    let texture = renderer.texture_of(output).ok_or("nothing drawn")?;
    let pixels = floats(&readback::read_texture(gpu, &texture));
    Ok(Drawn {
        link_ms,
        gpu_ms: median(gpu_ms),
        wall_ms: median(wall_ms).unwrap_or(0.0),
        pixels,
    })
}

fn wait(gpu: &Gpu) {
    gpu.device()
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("the GPU finishes");
}

/// An IEEE half float's value.
fn half(bits: u16) -> f32 {
    let sign = if bits & 0x8000 == 0 { 1.0 } else { -1.0 };
    let exponent = i32::from((bits >> 10) & 0x1f);
    let mantissa = f32::from(bits & 0x3ff);
    sign * match exponent {
        0 => mantissa * 2f32.powi(-24),
        31 if mantissa == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        e => (1.0 + mantissa / 1024.0) * 2f32.powi(e - 15),
    }
}

/// An `Rgba16Float` texture's bytes as floats.
fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| half(u16::from_ne_bytes(*b)))
        .collect()
}

/// The module for `g`'s Output, checked.
fn module(g: &Graph, output: NodeId) -> Result<Shader, String> {
    let shader = wgsl::build(g, output).ok_or("the Output is unconnected")?;
    if shader.diagnostics.is_empty() {
        Ok(shader)
    } else {
        Err(format!("diagnostics: {:?}", shader.diagnostics))
    }
}

/// `shader` with the Steps shading's return replaced by the heat in red.
fn heat_module(mut shader: Shader) -> Result<Shader, String> {
    if !shader.body.contains(STEPS_RETURN) {
        return Err("Render 3D's Steps return is not the line this harness replaces".into());
    }
    shader.body = shader
        .body
        .replace(STEPS_RETURN, "return vec4f(heat, 0.0, 0.0, 1.0);");
    Ok(shader)
}

// ------------------------------------------------------------------------------- results

/// One case's row.
#[derive(Default)]
struct Row {
    name: String,
    kind: &'static str,
    chain: String,
    nodes: usize,
    path: &'static str,
    repeat_nodes: usize,
    listed: u32,
    build_ms: f32,
    link_ms: f32,
    gpu_ms: Option<f32>,
    wall_ms: f32,
    mean_steps: f32,
    max_steps: f32,
    out_of_steps: f32,
    ref_error: f32,
    error: String,
    pictures: Option<(Vec<u8>, Vec<u8>)>,
}

/// A frame's floats as RGBA8, rows top first, ready for a PNG.
fn rgba8(pixels: &[f32], size: (u32, u32)) -> Vec<u8> {
    let (w, h) = (size.0 as usize, size.1 as usize);
    let mut out = Vec::with_capacity(pixels.len());
    for y in (0..h).rev() {
        for v in &pixels[y * w * 4..(y + 1) * w * 4] {
            out.push((v.clamp(0.0, 1.0) * 255.0).round() as u8);
        }
    }
    out
}

/// The share of pixels where any color channel differs by more than [`THRESHOLD`].
fn differing(a: &[f32], b: &[f32]) -> f32 {
    let total = a.len() / 4;
    let count = a
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(p, q)| {
            p.iter()
                .zip(q.iter())
                .any(|(x, y)| (x - y).abs() > THRESHOLD)
        })
        .count();
    count as f32 / total.max(1) as f32
}

/// Run one case: the picture and its timing, the march's count, the reference.
fn run(gpu: &Gpu, case: &Case, size: (u32, u32), frames: usize) -> Row {
    let mut row = Row {
        name: case.name(),
        kind: case.kind,
        chain: case
            .chain
            .iter()
            .map(|l| l.label())
            .collect::<Vec<_>>()
            .join(" > "),
        ..Row::default()
    };
    if let Err(e) = measure(gpu, case, size, frames, &mut row) {
        row.error = e;
    }
    let device = std::mem::take(
        &mut *DEVICE_ERRORS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    if !device.is_empty() {
        let _ = write!(row.error, " device: {}", device.join("; "));
    }
    row
}

fn measure(
    gpu: &Gpu,
    case: &Case,
    size: (u32, u32),
    frames: usize,
    row: &mut Row,
) -> Result<(), String> {
    let mut built = build(case);
    row.nodes = built.graph.iter().count();
    row.repeat_nodes = built.repeats;
    let steps: f32 = 128.0;
    let started = Instant::now();
    let shader = module(&built.graph, built.output)?;
    row.build_ms = started.elapsed().as_secs_f32() * 1000.0;
    row.listed = shader.instancing.repeats;
    row.path = match (built.repeats, row.listed as usize) {
        (0, _) => "",
        (_, 0) => "folding",
        (n, l) if n == l => "listing",
        _ => "mixed",
    };
    let lit = draw(
        gpu,
        &built.graph,
        built.output,
        &Arc::new(shader),
        size,
        frames,
    )?;
    row.link_ms = lit.link_ms;
    row.gpu_ms = lit.gpu_ms;
    row.wall_ms = lit.wall_ms;

    // The march's count.
    choose(&mut built.graph, built.render, "shading", "steps");
    let heat = heat_module(module(&built.graph, built.output)?)?;
    let counted = draw(gpu, &built.graph, built.output, &Arc::new(heat), size, 1)?;
    let heats: Vec<f32> = counted
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| p[0])
        .collect();
    let n = heats.len().max(1) as f32;
    row.mean_steps = heats.iter().sum::<f32>() / n * steps;
    row.max_steps = heats.iter().copied().fold(0.0, f32::max) * steps;
    row.out_of_steps = heats.iter().filter(|h| **h >= 0.999).count() as f32 / n;

    // The reference.
    choose(&mut built.graph, built.render, "shading", "lit");
    choose(&mut built.graph, built.render, "steps", "512");
    set(&mut built.graph, built.render, "step", SAFE_STEP);
    let reference = draw(
        gpu,
        &built.graph,
        built.output,
        &Arc::new(module(&built.graph, built.output)?),
        size,
        0,
    )?;
    row.ref_error = differing(&lit.pixels, &reference.pixels);
    row.pictures = Some((rgba8(&lit.pixels, size), rgba8(&reference.pixels, size)));
    Ok(())
}

// ------------------------------------------------------------------------------- output

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn csv(rows: &[Row]) -> String {
    let mut out = String::from(
        "case,kind,chain,nodes,path,repeat_nodes,listed_repeats,build_ms,link_ms,gpu_ms,wall_ms,mean_steps,max_steps,out_of_steps_share,reference_error_share,error\n",
    );
    for r in rows {
        let gpu = r.gpu_ms.map_or(String::new(), |v| format!("{v:.3}"));
        let _ = writeln!(
            out,
            "{},{},{},{},{},{},{},{:.1},{:.1},{},{:.3},{:.2},{:.1},{:.5},{:.5},{}",
            csv_field(&r.name),
            r.kind,
            csv_field(&r.chain),
            r.nodes,
            r.path,
            r.repeat_nodes,
            r.listed,
            r.build_ms,
            r.link_ms,
            gpu,
            r.wall_ms,
            r.mean_steps,
            r.max_steps,
            r.out_of_steps,
            r.ref_error,
            csv_field(&r.error),
        );
    }
    out
}

/// The cost a row is ranked by: the GPU span, else the wall time.
fn cost(r: &Row) -> f32 {
    r.gpu_ms.unwrap_or(r.wall_ms)
}

type Ranking<'a> = (&'a str, fn(&Row) -> f32, &'a str);

const RANKINGS: [Ranking<'static>; 3] = [
    ("slowest by GPU ms", cost, "ms"),
    ("most pixels out of steps", |r| r.out_of_steps, "share"),
    ("largest reference error", |r| r.ref_error, "share"),
];

fn summary(rows: &[Row], size: (u32, u32), adapter: &str, top: usize) -> String {
    let mut out = String::new();
    let ok = rows.iter().filter(|r| r.error.is_empty()).count();
    let _ = writeln!(
        out,
        "solid matrix: {} cases, {} rendered, {} failed; {}x{} on {adapter}\ntimings are indicative only when anything else uses the GPU\n",
        rows.len(),
        ok,
        rows.len() - ok,
        size.0,
        size.1
    );
    for (title, key, unit) in RANKINGS {
        let _ = writeln!(out, "== {title} ==");
        let mut sorted: Vec<&Row> = rows.iter().filter(|r| r.error.is_empty()).collect();
        sorted.sort_by(|a, b| key(b).total_cmp(&key(a)));
        for r in sorted.iter().take(top.max(15)) {
            let _ = writeln!(
                out,
                "{:>9.4} {unit:<5} gpu {:>7.2} ms  steps {:>6.1}/{:>5.0}  oos {:>6.2}%  err {:>6.2}%  {}  {}",
                key(r),
                cost(r),
                r.mean_steps,
                r.max_steps,
                r.out_of_steps * 100.0,
                r.ref_error * 100.0,
                r.path,
                r.name
            );
        }
        out.push('\n');
    }
    let failed: Vec<&Row> = rows.iter().filter(|r| !r.error.is_empty()).collect();
    if !failed.is_empty() {
        out.push_str("== failed ==\n");
        for r in failed {
            let _ = writeln!(out, "{}: {}", r.name, r.error);
        }
    }
    out
}

fn file_stem(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn write_png(path: &Path, size: (u32, u32), rgba: &[u8]) {
    image::save_buffer(path, rgba, size.0, size.1, image::ColorType::Rgba8)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

/// The pictures of the worst `top` cases by each measure.
fn write_worst(rows: &[Row], dir: &Path, size: (u32, u32), top: usize) {
    let mut chosen: BTreeMap<String, &Row> = BTreeMap::new();
    for (_, key, _) in RANKINGS {
        let mut sorted: Vec<&Row> = rows.iter().filter(|r| r.pictures.is_some()).collect();
        sorted.sort_by(|a, b| key(b).total_cmp(&key(a)));
        for r in sorted.into_iter().take(top) {
            chosen.insert(r.name.clone(), r);
        }
    }
    let pictures = dir.join("worst");
    std::fs::create_dir_all(&pictures).expect("a worst folder");
    for (name, r) in chosen {
        if let Some((lit, reference)) = &r.pictures {
            let stem = file_stem(&name);
            write_png(&pictures.join(format!("{stem}.png")), size, lit);
            write_png(&pictures.join(format!("{stem}.ref.png")), size, reference);
        }
    }
}

// ------------------------------------------------------------------------------- main

fn open() -> Gpu {
    let gpu = Gpu::headless(&Asked::integrated()).unwrap_or_else(|e| panic!("{e}"));
    gpu.device().on_uncaptured_error(Arc::new(|e| {
        DEVICE_ERRORS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(e.to_string());
    }));
    gpu
}

/// A few cases checked end to end: a ball alone, a counted repeat of it that lists its copies and
/// the same ball twisted. Panics if the harness no longer fits the renderer or the nodes.
pub fn check() {
    let gpu = open();
    let size = (64, 36);
    let cases = [
        Case {
            kind: "alone",
            chain: vec![Link::new("sphere")],
        },
        Case {
            kind: "repeat",
            chain: vec![Link::new("sphere"), REPEATS[0]],
        },
        Case {
            kind: "modifier",
            chain: vec![Link::new("sphere"), Link::new("twist")],
        },
    ];
    for case in &cases {
        let row = run(&gpu, case, size, 2);
        assert!(row.error.is_empty(), "{}: {}", row.name, row.error);
        assert!(row.mean_steps > 0.0, "{}: no march", row.name);
        assert!(
            row.max_steps <= 128.0 + 0.5,
            "{}: {}",
            row.name,
            row.max_steps
        );
        assert!((0.0..=1.0).contains(&row.out_of_steps), "{}", row.name);
        assert!((0.0..=1.0).contains(&row.ref_error), "{}", row.name);
        assert!(row.link_ms > 0.0 && row.wall_ms > 0.0, "{}", row.name);
        if case.chain.iter().any(|l| l.is_repeat()) {
            assert_eq!(row.path, "listing", "{}", row.name);
        }
    }
    assert!(
        enumerate(false).len() > enumerate(true).len(),
        "quick is a subset"
    );
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut out = PathBuf::from("target/solid-matrix");
    let mut only: Vec<String> = Vec::new();
    let mut quick = false;
    let mut size = DEFAULT_SIZE;
    let mut frames = 12;
    let mut top = 10;
    while let Some(arg) = args.next() {
        let mut value = |what: &str| {
            args.next()
                .unwrap_or_else(|| panic!("a value after {what}"))
        };
        match arg.as_str() {
            "--check" => {
                check();
                println!("solid_matrix: check passed");
                return;
            }
            "--out" => out = PathBuf::from(value("--out")),
            "--only" => only.push(value("--only")),
            "--quick" => quick = true,
            "--frames" => frames = value("--frames").parse().expect("a number of frames"),
            "--top" => top = value("--top").parse().expect("a number"),
            "--size" => {
                let v = value("--size");
                let (w, h) = v.split_once('x').expect("WxH");
                size = (w.parse().expect("a width"), h.parse().expect("a height"));
            }
            other => panic!("unknown argument {other:?}"),
        }
    }
    let cases: Vec<Case> = enumerate(quick)
        .into_iter()
        .filter(|c| only.is_empty() || only.iter().any(|o| c.name().contains(o.as_str())))
        .collect();
    let gpu = open();
    let adapter = supersilvia::render::adapter::describe(&gpu.adapter().get_info());
    println!(
        "adapter: {adapter}\n{} cases at {}x{}",
        cases.len(),
        size.0,
        size.1
    );
    std::fs::create_dir_all(&out).expect("an output folder");

    let mut rows = Vec::new();
    for (i, case) in cases.iter().enumerate() {
        let row = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run(&gpu, case, size, frames)
        }))
        .unwrap_or_else(|p| Row {
            name: case.name(),
            kind: case.kind,
            error: format!(
                "panic: {}",
                p.downcast_ref::<String>()
                    .cloned()
                    .or_else(|| p.downcast_ref::<&str>().map(ToString::to_string))
                    .unwrap_or_default()
            ),
            ..Row::default()
        });
        println!(
            "[{:>3}/{}] {:<60} gpu {:>7.2} ms  link {:>6.0} ms  steps {:>6.1}  oos {:>5.1}%  err {:>5.1}%  {}",
            i + 1,
            cases.len(),
            row.name,
            cost(&row),
            row.link_ms,
            row.mean_steps,
            row.out_of_steps * 100.0,
            row.ref_error * 100.0,
            row.error
        );
        rows.push(row);
    }
    std::fs::write(out.join("matrix.csv"), csv(&rows)).expect("matrix.csv");
    let text = summary(&rows, size, &adapter, top);
    std::fs::write(out.join("summary.txt"), &text).expect("summary.txt");
    write_worst(&rows, &out, size, top);
    println!("\n{text}\nwritten to {}", out.display());
}
