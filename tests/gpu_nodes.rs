// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the nodes draw and measure on the renderer: every node's module made into a pipeline on the real GPU, a
//! `mask` that reads 1 inside and 0 outside, a `value` that is a field, a tile's period, the
//! unglamorous four, the phyllotaxis against its plain definition, taps and samples through
//! real graphs, every dual node's two implementations held equal, and the probe's exact counts.
//!
//! Every graph is compiled by `compile::wgsl::build` and drawn through the `Renderer`, with its
//! uniforms resolved as the synth resolves them. An Output's texture holds GL's rows, bottom
//! first (`proposals/wgpu.md`, 1.15), and `gpu::rgba_of` rounds as GL's `read_pixels` into
//! bytes does, so the expected pixels are the ones the GL renderer was held to.

#[path = "common/gpu.rs"]
mod gpu;

use gpu::{drain, job, link_all, rgba_of, tick};
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use supersilvia::compile::wgsl;
use supersilvia::compile::{
    self, Diagnostic, EVAL_WORD, Shader, TAP_WORDS, TapKind, UniformProvider, UniformType,
};
use supersilvia::graph::{ControlValue, Graph, NodeId, PortRef, PortType};
use supersilvia::nodes::{self, NodeDef, sample, tap};
use supersilvia::render::program::Program;
use supersilvia::render::{
    FrameJob, OutputMode, PROBE, ProbeJob, Renderer, SourceJob, UniformValue,
};
use supersilvia::{App, Command};

const DRAW: OutputMode = OutputMode::Draw;

// --------------------------------------------------------------------------- the harness

/// Every uniform of `shader` as the synth resolves it: a control and an option off the graph,
/// a color control premultiplied, a texture by the port that publishes it, and a published
/// uniform number from `published`.
fn resolve(
    g: &Graph,
    shader: &Shader,
    published: &dyn Fn(PortRef) -> f32,
) -> Vec<(Arc<str>, UniformValue)> {
    resolve_lists(g, shader, published, &|_| Vec::new())
}

/// [`resolve`], with every list a CPU half publishes read from `lists`, a color list's
/// premultiplied colors four numbers each.
fn resolve_lists(
    g: &Graph,
    shader: &Shader,
    published: &dyn Fn(PortRef) -> f32,
    lists: &dyn Fn(PortRef) -> Vec<f32>,
) -> Vec<(Arc<str>, UniformValue)> {
    let duals = supersilvia::nodes::cpu::evaluate_duals(g);
    shader
        .uniforms
        .iter()
        .filter_map(|(name, provider)| {
            let value = match provider {
                UniformProvider::Control { node, key, .. } => {
                    match g.get(*node)?.controls.get(key)? {
                        ControlValue::Float(v) => UniformValue::Float(*v),
                        ControlValue::Color(v) => {
                            UniformValue::Vec4(supersilvia::nodes::alpha::premultiply(*v))
                        }
                    }
                }
                UniformProvider::NodeTexture { node, port } => {
                    UniformValue::NodeTexture(PortRef::new(*node, port))
                }
                UniformProvider::NodeUniform { node, port, ty } => match ty {
                    UniformType::Vec4 => {
                        UniformValue::Vec4(supersilvia::nodes::alpha::premultiply(
                            duals
                                .colors
                                .get(&PortRef::new(*node, port))
                                .copied()
                                .unwrap_or([0.0; 4]),
                        ))
                    }
                    _ => UniformValue::Float(published(PortRef::new(*node, port))),
                },
                UniformProvider::NodeList { node, port } => {
                    let at = PortRef::new(*node, port);
                    let items = lists(at);
                    let out = g.get(*node)?.output(port);
                    // A list of a node's own, which is no port of it, is numbers.
                    if out.is_some_and(|p| p.ty == PortType::ListColor) {
                        UniformValue::ColorList(items.as_chunks::<4>().0.to_vec())
                    } else {
                        UniformValue::List(items)
                    }
                }
                UniformProvider::NodeCount { node, port } => {
                    UniformValue::Vec2(supersilvia::nodes::phasor::split(f64::from(published(
                        PortRef::new(*node, port),
                    ))))
                }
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

/// `out`'s WGSL module, with nothing but WGSL in it.
fn module_of(g: &Graph, out: NodeId) -> Arc<Shader> {
    let shader = wgsl::build(g, out).expect("the Output is connected");
    assert!(shader.diagnostics.is_empty(), "{:?}", shader.diagnostics);
    Arc::new(shader)
}

/// One graph drawn through the renderer at `size` square, and its pixels as RGBA8, rows
/// bottom first.
fn rendered(g: &Graph, out: NodeId, size: u32) -> Vec<[u8; 4]> {
    rendered_publishing(g, out, size, &|_| 0.0)
}

/// [`rendered`], with every uniform number a CPU half publishes read from `published`.
fn rendered_publishing(
    g: &Graph,
    out: NodeId,
    size: u32,
    published: &dyn Fn(PortRef) -> f32,
) -> Vec<[u8; 4]> {
    rendered_lists(g, out, size, published, &|_| Vec::new())
}

/// [`rendered_publishing`], with every list a CPU half publishes read from `lists`.
fn rendered_lists(
    g: &Graph,
    out: NodeId,
    size: u32,
    published: &dyn Fn(PortRef) -> f32,
    lists: &dyn Fn(PortRef) -> Vec<f32>,
) -> Vec<[u8; 4]> {
    let shader = module_of(g, out);
    let values = resolve_lists(g, &shader, published, lists);
    let gpu = gpu::gpu();
    let mut renderer = Renderer::new(gpu.clone()).expect("renderer");
    let outputs =
        |send: bool, mode| vec![job(out, (size, size), &shader, send, mode, values.clone())];
    link_all(&mut renderer, &outputs);
    renderer.draw(&tick(0.0, outputs(false, DRAW)));
    drain(&gpu);
    rgba_of(&gpu, &renderer.texture_of(out).expect("drawn"))
}

/// A generator's field port, driven into an `rgba`'s three channels so it can be read back
/// as a picture.
fn field_graph(slug: &str, field: &'static str) -> (Graph, NodeId) {
    let mut g = Graph::new();
    let under = nodes::add_to_graph(&mut g, slug, emath::Pos2::ZERO).unwrap();
    let rgba = nodes::add_to_graph(&mut g, "rgba", emath::Pos2::ZERO).unwrap();
    let out = nodes::add_to_graph(&mut g, "output", emath::Pos2::ZERO).unwrap();
    for channel in ["r", "g", "b"] {
        g.connect(PortRef::new(under, field), PortRef::new(rgba, channel))
            .expect("a field is a varying number and a channel takes one");
    }
    g.connect(PortRef::new(rgba, "output"), PortRef::new(out, "input"))
        .unwrap();
    (g, out)
}

/// The red channel at one point of a square render, `y` from the bottom.
fn red_at(pixels: &[[u8; 4]], size: usize, x: usize, y: usize) -> u8 {
    pixels[y * size + x][0]
}

fn set(g: &mut Graph, node: NodeId, key: &'static str, value: f32) {
    g.get_mut(node)
        .expect("in the graph")
        .controls
        .insert(key, ControlValue::Float(value));
}

fn set_color(g: &mut Graph, node: NodeId, key: &'static str, value: [f32; 4]) {
    g.get_mut(node)
        .expect("in the graph")
        .controls
        .insert(key, ControlValue::Color(value));
}

fn add(g: &mut Graph, slug: &str) -> NodeId {
    nodes::add_to_graph(g, slug, emath::Pos2::ZERO).expect("in the registry")
}

// ------------------------------------------------------------------ every node on the GPU

/// A pipeline made from `shader`'s module the way the renderer makes one, or the driver's
/// refusal.
fn pipeline(gpu: &supersilvia::render::Gpu, shader: &Shader) -> Result<Program, String> {
    Program::create(gpu, shader, wgpu::TextureFormat::Rgba16Float)
}

/// The generated module is only correct if the driver accepts it. A snapshot proves the text
/// is what we meant to write; this proves it is WGSL a pipeline is made from, and that every
/// uniform the compiler promised is a member of the struct the module declares.
#[test]
fn the_generated_checkerboard_shader_compiles_on_the_gpu() {
    let (g, _, out) = gpu::one_node("checkerboard");
    let shader = module_of(&g, out);
    let gpu = gpu::gpu();
    if let Err(e) = pipeline(&gpu, &shader) {
        panic!(
            "the checkerboard did not link:\n{e}\n--- source ---\n{}",
            shader.body
        );
    }
    for name in shader.uniforms.keys() {
        assert!(
            shader.body.contains(&format!("{name}: ")),
            "{name} was registered as a provider but never declared"
        );
    }
}

/// A loop in the graph is the case most likely to emit something that reads well and does not
/// compile: a `mix` of a checkerboard and the Output's own frame.
#[test]
fn the_feedback_shader_compiles_on_the_gpu() {
    let mut g = Graph::new();
    let cb = add(&mut g, "checkerboard");
    let mix = add(&mut g, "mix");
    let out = add(&mut g, "output");
    g.connect(PortRef::new(cb, "output"), PortRef::new(mix, "a"))
        .unwrap();
    g.connect(PortRef::new(mix, "output"), PortRef::new(out, "input"))
        .unwrap();
    g.connect(PortRef::new(out, "frame"), PortRef::new(mix, "b"))
        .unwrap();
    let shader = module_of(&g, out);
    let gpu = gpu::gpu();
    if let Err(e) = pipeline(&gpu, &shader) {
        panic!(
            "the feedback module did not link:\n{e}\n--- source ---\n{}",
            shader.body
        );
    }
}

/// The slugs a module holds no WGSL for.
fn untranslated(shader: &Shader) -> BTreeSet<&'static str> {
    shader
        .diagnostics
        .iter()
        .filter_map(|d| match d {
            Diagnostic::Untranslated { slug, .. } => Some(*slug),
            _ => None,
        })
        .collect()
}

/// `def` into an Output as `every_node_compiles_on_the_gpu` wires it: every color input fed
/// from a checkerboard, every varying number from a vignette's falloff and every uniform color
/// from a `color` when `wired`, with `combo`'s options set, and every picture it draws — a
/// node with none reaching the Output through an `rgba` — as the roots to cable in turn.
fn wired_graph(
    def: &'static NodeDef,
    combo: &[(&'static str, &'static str)],
    wired: bool,
) -> (Graph, NodeId, Vec<PortRef>) {
    let mut g = Graph::new();
    let under = add(&mut g, def.slug);
    let out = add(&mut g, "output");
    for (key, value) in combo {
        g.get_mut(under)
            .unwrap()
            .options
            .insert(key, (*value).to_string());
    }
    if wired {
        for port in def.inputs {
            let (source, from) = match port.ty {
                PortType::VaryingColor => ("checkerboard", "output"),
                PortType::VaryingNumber => ("vignette", "mask"),
                PortType::UniformColor => ("color", "output"),
                PortType::Solid => ("sphere", "solid"),
                PortType::UniformNumber
                | PortType::ListNumber
                | PortType::ListColor
                | PortType::SoundNumber
                | PortType::Text
                | PortType::Notes
                | PortType::Action
                | PortType::ListAction => continue,
            };
            let src = add(&mut g, source);
            g.connect(PortRef::new(src, from), PortRef::new(under, port.key))
                .unwrap_or_else(|e| panic!("{}.{}: {e}", def.slug, port.key));
        }
    }
    let mut roots: Vec<PortRef> = def
        .outputs
        .iter()
        .filter(|p| p.ty == PortType::VaryingColor)
        .map(|p| PortRef::new(under, p.key))
        .collect();
    // A solid reaches a picture through a render.
    for p in def.outputs.iter().filter(|p| p.ty.is_solid()) {
        let render = add(&mut g, "solidrender");
        g.connect(PortRef::new(under, p.key), PortRef::new(render, "solid"))
            .unwrap_or_else(|e| panic!("{}.{}: {e}", def.slug, p.key));
        roots.push(PortRef::new(render, "output"));
    }
    if roots.is_empty() {
        let rgba = add(&mut g, "rgba");
        for (field, channel) in def
            .outputs
            .iter()
            .filter(|p| p.ty == PortType::VaryingNumber)
            .zip(["r", "g", "b", "a"])
        {
            g.connect(PortRef::new(under, field.key), PortRef::new(rgba, channel))
                .unwrap_or_else(|e| panic!("{}.{}: {e}", def.slug, field.key));
        }
        if g.source_of(PortRef::new(rgba, "r")).is_some() {
            roots.push(PortRef::new(rgba, "output"));
        }
    }
    (g, out, roots)
}

/// Every option combination of `def`, since options change generated code; free text changes
/// none and its default stands in for it.
fn combos(def: &'static NodeDef) -> Vec<Vec<(&'static str, &'static str)>> {
    let mut combos: Vec<Vec<(&'static str, &'static str)>> = vec![vec![]];
    // What a node of sound is set to is in no shader, and is too much to try together.
    if def.sound.is_some() {
        return combos;
    }
    for option in def.options {
        if option.is_asset() {
            continue;
        }
        combos = combos
            .into_iter()
            .flat_map(|base| {
                option.choices.iter().map(move |(value, _)| {
                    let mut next = base.clone();
                    next.push((option.key, *value));
                    next
                })
            })
            .collect();
    }
    combos
}

/// **Every node in the registry makes a pipeline on the real GPU**, in every option
/// combination, with its inputs both connected and unconnected, and every picture it draws
/// reached: `compile::wgsl::build`'s module through `Program::create`, the renderer's own
/// creation, whose error scope holds the driver's message. A typo in a body is a failure with
/// naga's or the driver's own words rather than a black frame discovered mid-set.
///
/// A node whose WGSL is not written yet is skipped and named — `slimemold`, lane 5d's — so this
/// holds every other node while that lane lands. Two builds with one source make one pipeline.
#[test]
fn every_node_compiles_on_the_gpu() {
    let gpu = gpu::gpu();
    let mut checked = 0;
    let mut seen = HashSet::new();
    let mut not_yet = BTreeSet::new();
    for def in nodes::REGISTRY {
        for wired in [false, true] {
            for combo in &combos(def) {
                let (mut g, out, roots) = wired_graph(def, combo, wired);
                for root in roots {
                    g.connect(root, PortRef::new(out, "input")).unwrap();
                    let shader =
                        wgsl::build(&g, out).unwrap_or_else(|| panic!("{}: no module", def.slug));
                    let missing = untranslated(&shader);
                    if !missing.is_empty() {
                        not_yet.extend(missing);
                        continue;
                    }
                    assert!(
                        shader.diagnostics.is_empty(),
                        "{}.{} (options {combo:?}, wired {wired}): {:?}",
                        def.slug,
                        root.key,
                        shader.diagnostics
                    );
                    checked += 1;
                    if !seen.insert(shader.body.clone()) {
                        continue;
                    }
                    if let Err(e) = pipeline(&gpu, &shader) {
                        panic!(
                            "{}.{} (options {combo:?}, wired {wired}) did not link:\n{e}\n\
                             --- source ---\n{}",
                            def.slug, root.key, shader.body
                        );
                    }
                }
            }
        }
    }
    println!(
        "made {} pipelines for {checked} modules across {} nodes; no WGSL yet: {not_yet:?}",
        seen.len(),
        nodes::REGISTRY.len()
    );
    assert!(
        checked > 20,
        "expected to have exercised rather more than {checked}"
    );
    assert!(
        not_yet.iter().all(|s| *s == "slimemold"),
        "only lane 5d's node may be missing its WGSL: {not_yet:?}"
    );
}

/// **And every node draws a frame through the renderer**, unconnected and connected, as an
/// Output of its own on one renderer: bound by `wgsl::bindings` alone, a texture nothing
/// publishes reading black, one tick submitted and finished with no validation error — which
/// the harness's device turns into a panic — and every Output with a picture to show.
#[test]
fn every_node_draws_a_frame_through_the_renderer() {
    let mut graphs = Vec::new();
    for def in nodes::REGISTRY {
        for wired in [false, true] {
            let (mut g, out, roots) = wired_graph(def, &[], wired);
            let Some(root) = roots.first() else {
                continue;
            };
            g.connect(*root, PortRef::new(out, "input")).unwrap();
            let shader = wgsl::build(&g, out).expect("connected");
            if !untranslated(&shader).is_empty() {
                continue;
            }
            let values = resolve(&g, &shader, &|_| 0.5);
            graphs.push((def.slug, Arc::new(shader), values));
        }
    }
    // One renderer, every graph an Output of its own at an id nothing else uses.
    let ids: Vec<NodeId> = (0..graphs.len())
        .map(|i| NodeId(u32::try_from(10_000 + i).unwrap()))
        .collect();
    let gpu = gpu::gpu();
    let mut renderer = Renderer::new(gpu.clone()).expect("renderer");
    let outputs = |send: bool, mode: OutputMode| {
        graphs
            .iter()
            .zip(&ids)
            .map(|((_, shader, values), id)| job(*id, (32, 32), shader, send, mode, values.clone()))
            .collect::<Vec<_>>()
    };
    link_all(&mut renderer, &outputs);
    renderer.draw(&tick(0.25, outputs(false, DRAW)));
    drain(&gpu);
    let published = renderer.publish();
    for ((slug, _, _), id) in graphs.iter().zip(&ids) {
        assert!(
            published.outputs.contains_key(id),
            "{slug}: drawn and published"
        );
    }
    println!("drew {} graphs through one renderer", graphs.len());
}

// -------------------------------------------------------------- a mask is what it says

/// A circle's `mask` is 1 where the circle is and 0 where it is not: at the default radius of
/// half a unit in a two-unit-tall world, the center is inside and every corner well outside.
#[test]
fn a_circles_mask_is_one_at_its_center_and_zero_at_the_corners() {
    const SIZE: usize = 64;
    let (g, out) = field_graph("circle", "mask");
    let pixels = rendered(&g, out, SIZE as u32);
    assert_eq!(
        red_at(&pixels, SIZE, SIZE / 2, SIZE / 2),
        255,
        "the center of a circle is inside it"
    );
    for (x, y) in [(0, 0), (SIZE - 1, 0), (0, SIZE - 1), (SIZE - 1, SIZE - 1)] {
        assert_eq!(
            red_at(&pixels, SIZE, x, y),
            0,
            "the corner at ({x}, {y}) is outside a circle of radius 0.5"
        );
    }
}

/// A Mandelbrot's `mask` is the set: 1 at the origin, 0 out where the orbit escapes. The
/// default center of -0.5 puts the origin deep inside the main cardioid.
/// The graph a time-driven node is drawn through: `slug` into an Output by `root`, a
/// checkerboard in its picture input where it has one, and its Offset knob at `offset` — each
/// axis's, on a node with a Time per axis.
fn timed(slug: &'static str, root: &'static str, offset: f32) -> (Graph, NodeId, NodeId) {
    let mut g = Graph::new();
    let under = add(&mut g, slug);
    let out = add(&mut g, "output");
    if nodes::find(slug).unwrap().input("input").is_some() {
        let cb = add(&mut g, "checkerboard");
        g.connect(PortRef::new(cb, "output"), PortRef::new(under, "input"))
            .unwrap();
    }
    g.connect(PortRef::new(under, root), PortRef::new(out, "input"))
        .unwrap();
    for key in [nodes::timing::OFFSET, nodes::timing::OFFSET_Y] {
        if nodes::find(slug).unwrap().input(key).is_some() {
            g.get_mut(under)
                .unwrap()
                .controls
                .insert(key, supersilvia::graph::ControlValue::Float(offset));
        }
    }
    (g, out, under)
}

/// How many pixels of two pictures differ by more than two levels in some channel.
fn differ(a: &[[u8; 4]], b: &[[u8; 4]]) -> usize {
    a.iter()
        .zip(b)
        .filter(|(x, y)| x.iter().zip(y.iter()).any(|(p, q)| p.abs_diff(*q) > 2))
        .count()
}

/// **Offset adds, either way.** A node whose Time reads 0.3 with its Offset at 0.4 draws what
/// one whose Time reads 0.7 draws with no Offset, and not what 0.3 alone draws: the two are one
/// sum, in the node's own cycles. An Offset of −0.4 on 0.7 is 0.3 the same way. Held on a
/// noise, a palette, the two transforms that keep time and the tunnel.
#[test]
fn offset_adds_to_time() {
    const SIZE: u32 = 64;
    for (slug, root) in [
        ("perlin", "color"),
        ("cosinegradient", "output"),
        ("rotozoom", "output"),
        ("shakycam", "output"),
        ("tunnel3d", "output"),
    ] {
        let draw = |time: f32, offset: f32| {
            let (g, out, under) = timed(slug, root, offset);
            rendered_publishing(&g, out, SIZE, &move |port| {
                if port.node == under && nodes::is_time(port.key) {
                    time
                } else {
                    0.0
                }
            })
        };
        let summed = draw(0.3, 0.4);
        let whole = draw(0.7, 0.0);
        let alone = draw(0.3, 0.0);
        let pixels = summed.len();
        assert!(
            differ(&summed, &whole) * 1000 <= pixels,
            "{slug}: 0.3 and an Offset of 0.4 is 0.7, but {} of {pixels} pixels differ",
            differ(&summed, &whole)
        );
        assert!(
            differ(&summed, &alone) * 20 > pixels,
            "{slug}: and the Offset moved it"
        );
        let back = draw(0.7, -0.4);
        assert!(
            differ(&back, &alone) * 1000 <= pixels,
            "{slug}: 0.7 and an Offset of −0.4 is 0.3, but {} of {pixels} pixels differ",
            differ(&back, &alone)
        );
    }
}

/// **A field into Offset is a ripple, with one cable.** The distance from the middle cabled
/// into a Cosine Gradient's Offset puts each ring of the picture at its own place in the
/// gradient's cycle: two points the same distance out are the same colour, and the middle
/// and a point a quarter of a unit out — a quarter of the gradient's cycle — are not. One
/// number in the same place colours the whole frame one colour.
#[test]
fn a_field_into_offset_is_a_ripple() {
    const SIZE: usize = 64;
    let draw = |field: bool| {
        let mut g = Graph::new();
        let grad = add(&mut g, "cosinegradient");
        let out = add(&mut g, "output");
        if field {
            let world = add(&mut g, "worldcoordinates");
            let radius = add(&mut g, "pythagorean");
            g.connect(PortRef::new(world, "x"), PortRef::new(radius, "a"))
                .unwrap();
            g.connect(PortRef::new(world, "y"), PortRef::new(radius, "b"))
                .unwrap();
            g.connect(
                PortRef::new(radius, "output"),
                PortRef::new(grad, nodes::timing::OFFSET),
            )
            .expect("a field feeds Offset");
        } else {
            let number = add(&mut g, "number");
            g.connect(
                PortRef::new(number, "output"),
                PortRef::new(grad, nodes::timing::OFFSET),
            )
            .unwrap();
        }
        g.connect(PortRef::new(grad, "output"), PortRef::new(out, "input"))
            .unwrap();
        rendered_publishing(&g, out, SIZE as u32, &|_| 0.35)
    };
    let pixels = draw(true);
    let at = |x: usize, y: usize| pixels[y * SIZE + x];
    let c = SIZE / 2;
    // The world is two units tall, so a pixel is 2 / 64 of a unit.
    let q = SIZE / 4;
    // A pixel's center is half a pixel past its corner, so the mirror of `c + q` is `c - 1 - q`.
    assert_eq!(
        at(c + q, c),
        at(c - 1 - q, c),
        "the same distance, the same colour"
    );
    assert_eq!(at(c + q, c), at(c, c + q), "whichever way out");
    assert_ne!(
        at(c, c),
        at(c + q / 2, c),
        "a quarter of a cycle out is not the middle"
    );
    let flat = draw(false);
    assert!(
        flat.iter().all(|p| *p == flat[0]),
        "one number is one colour"
    );
    assert!(
        pixels.iter().any(|p| *p != pixels[0]),
        "and the field is not"
    );
}

/// **A gear in Time is the node at the gear's reading.** A Ratio Gear's Cycles cabled into a
/// node's Time draw the frame the node draws at that reading unplugged: Time is one number,
/// the moment the node is at, wherever it comes from.
#[test]
fn a_gear_in_time_is_the_node_at_the_gears_reading() {
    const SIZE: u32 = 64;
    for (slug, root) in [("cosinegradient", "output"), ("rotozoom", "output")] {
        let reading: f32 = 0.37;
        let (mut g, out, under) = timed(slug, root, 0.0);
        g.get_mut(under)
            .unwrap()
            .options
            .insert(nodes::timing::MODE.key, nodes::timing::LOOP.to_string());
        let gear = add(&mut g, "ratiogear");
        g.connect(
            PortRef::new(gear, "cycles"),
            PortRef::new(under, nodes::TIME),
        )
        .expect("a gear's Cycles feed Time");
        let driven = rendered_publishing(&g, out, SIZE, &move |port| {
            if port.node == gear && port.key == "cycles" {
                reading
            } else {
                0.0
            }
        });
        let (g, out, under) = timed(slug, root, 0.0);
        let own = rendered_publishing(&g, out, SIZE, &move |port| {
            if port.node == under && port.key == nodes::TIME {
                reading
            } else {
                0.0
            }
        });
        assert_eq!(
            differ(&driven, &own),
            0,
            "{slug}: a gear reading {reading} is its Time at {reading}"
        );
    }
}

/// **The tunnel comes back after its period.** Its path is retuned so Sine and Lissajous come
/// back in a cycle, a flight of 64 units, and the Helix in a quarter of one, each a whole
/// number of both depth wraps, so its Time a period on draws what its Time at zero draws, and
/// half a period on does not; a cycle on, every path is back.
#[test]
fn the_tunnel_comes_back_after_its_period() {
    const SIZE: u32 = 64;
    for path in ["sine", "helix", "lissajous"] {
        for wrap in ["mirror", "repeat"] {
            let (mut g, out, under) = timed("tunnel3d", "output", 0.0);
            let node = g.get_mut(under).unwrap();
            node.options.insert("path", path.to_string());
            node.options.insert("wrap", wrap.to_string());
            let node = g.get(under).unwrap();
            let period = node
                .def
                .timing
                .unwrap()
                .period_of(node, nodes::timing::Axis::X);
            let period = period.expect("it comes back while the depth wraps") as f32;
            assert_eq!(period, if path == "helix" { 0.25 } else { 1.0 }, "{path}");
            let draw = |time: f32| {
                rendered_publishing(&g, out, SIZE, &move |port| {
                    if port.node == under && port.key == nodes::TIME {
                        time
                    } else {
                        0.0
                    }
                })
            };
            let start = draw(0.0);
            let pixels = start.len();
            for round in [period, 1.0] {
                let back = draw(round);
                assert!(
                    differ(&start, &back) * 1000 <= pixels,
                    "{path} {wrap}: {round} on is the start, but {} of {pixels} differ",
                    differ(&start, &back)
                );
            }
            assert!(
                differ(&start, &draw(period / 2.0)) * 20 > pixels,
                "{path} {wrap}: and half its period on is not"
            );
        }
    }
}

/// **Static under Repeat comes back to the bit with a field in its Offset.** It takes its Time
/// round the Repeat before it adds Offset, as every node with a period does, so a Time of
/// 1024.5 draws what a Time of 0.5 draws at Repeat 4 with Offsets a hair under a half in it,
/// where adding first rounds `1024.5 + Offset` up to the next roll; a roll on is another
/// picture.
#[test]
fn static_under_repeat_comes_back_with_a_field_in_its_offset() {
    const SIZE: u32 = 64;
    let draw = |time: f32| {
        let (mut g, out, under) = timed("static", "color", 0.0);
        g.get_mut(under)
            .unwrap()
            .options
            .insert("repeat", "4".to_string());
        // Offset 0.5 + x / 10⁴: across the frame, within a ten-thousandth of a half.
        let world = add(&mut g, "worldcoordinates");
        let scale = add(&mut g, "multiply");
        let shift = add(&mut g, "add");
        set(&mut g, scale, "b", 1e-4);
        set(&mut g, shift, "b", 0.5);
        for (from, to) in [
            (PortRef::new(world, "x"), PortRef::new(scale, "a")),
            (PortRef::new(scale, "output"), PortRef::new(shift, "a")),
            (
                PortRef::new(shift, "output"),
                PortRef::new(under, nodes::timing::OFFSET),
            ),
        ] {
            g.connect(from, to).unwrap();
        }
        rendered_publishing(&g, out, SIZE, &move |port| {
            if port.node == under && port.key == nodes::TIME {
                time
            } else {
                0.0
            }
        })
    };
    let (start, round, next) = (draw(0.5), draw(1024.5), draw(1.5));
    assert_eq!(
        differ(&start, &round),
        0,
        "256 Repeats on is the same picture"
    );
    assert!(differ(&start, &next) > 0, "and a roll on is not");
}

/// **A negative Offset comes back with the period too.** Time is taken round the period
/// before Offset is added, whatever its sign, so a Perlin at Repeat 4 with its Offset at −2.7
/// draws at a Time of 1024.5 exactly what it draws at 0.5, as does the tunnel at −0.3 a
/// thousand flights on, and Static at Repeat 4 with a field a hair over −0.5 in its Offset. An Offset of
/// −1.5 at Repeat 4 is 2.5 there: one period apart, the same picture.
#[test]
fn a_negative_offset_comes_back_with_the_period() {
    const SIZE: u32 = 64;
    let draw = |slug: &'static str, root, options: &[(&'static str, &str)], offset, time| {
        let (mut g, out, under) = timed(slug, root, offset);
        for (key, value) in options {
            g.get_mut(under)
                .unwrap()
                .options
                .insert(key, (*value).to_string());
        }
        rendered_publishing(&g, out, SIZE, &move |port| {
            if port.node == under && port.key == nodes::TIME {
                time
            } else {
                0.0
            }
        })
    };
    let four = [("repeat", "4")];
    let start = draw("perlin", "color", &four, -2.7, 0.5);
    assert_eq!(
        differ(&start, &draw("perlin", "color", &four, -2.7, 1024.5)),
        0,
        "perlin: 256 Repeats on is the same picture"
    );
    assert!(
        differ(&start, &draw("perlin", "color", &four, -2.7, 1.5)) > 0,
        "perlin: and a cell on is not"
    );
    let tunnel = draw("tunnel3d", "output", &[], -0.3, 0.0);
    assert_eq!(
        differ(&tunnel, &draw("tunnel3d", "output", &[], -0.3, 1000.0)),
        0,
        "tunnel: a thousand flights on is the same picture"
    );
    let below = draw("perlin", "color", &four, -1.5, 0.25);
    let above = draw("perlin", "color", &four, 2.5, 0.25);
    assert!(
        differ(&below, &above) * 1000 <= below.len(),
        "−1.5 is 2.5 round 4, but {} pixels differ",
        differ(&below, &above)
    );

    let field = |time: f32| {
        let (mut g, out, under) = timed("static", "color", 0.0);
        g.get_mut(under)
            .unwrap()
            .options
            .insert("repeat", "4".to_string());
        // Offset −0.5 + x / 10⁴: across the frame, within a ten-thousandth of a half back.
        let world = add(&mut g, "worldcoordinates");
        let scale = add(&mut g, "multiply");
        let shift = add(&mut g, "add");
        set(&mut g, scale, "b", 1e-4);
        set(&mut g, shift, "b", -0.5);
        for (from, to) in [
            (PortRef::new(world, "x"), PortRef::new(scale, "a")),
            (PortRef::new(scale, "output"), PortRef::new(shift, "a")),
            (
                PortRef::new(shift, "output"),
                PortRef::new(under, nodes::timing::OFFSET),
            ),
        ] {
            g.connect(from, to).unwrap();
        }
        rendered_publishing(&g, out, SIZE, &move |port| {
            if port.node == under && port.key == nodes::TIME {
                time
            } else {
                0.0
            }
        })
    };
    let (start, round, next) = (field(0.5), field(1024.5), field(1.5));
    assert_eq!(
        differ(&start, &round),
        0,
        "static: 256 Repeats on is the same"
    );
    assert!(differ(&start, &next) > 0, "static: and a roll on is not");
}

#[test]
fn a_mandelbrots_mask_is_one_inside_the_set() {
    const SIZE: usize = 64;
    let (g, out) = field_graph("mandelbrot", "mask");
    let pixels = rendered(&g, out, SIZE as u32);
    assert_eq!(
        red_at(&pixels, SIZE, SIZE / 2, SIZE / 2),
        255,
        "the origin maps to c = -0.5, which never escapes"
    );
    for (x, y) in [(0, 0), (SIZE - 1, 0), (0, SIZE - 1), (SIZE - 1, SIZE - 1)] {
        assert_eq!(
            red_at(&pixels, SIZE, x, y),
            0,
            "the corner at ({x}, {y}) escapes"
        );
    }
}

/// A region's background is behind the input as well as around it: a half-transparent red
/// over opaque blue is half red and half blue, opaque.
/// Over the default transparent background the input is untouched, which is what silvia's
/// `mix(bg, input, mask)` drew and what every patch already relies on.
#[test]
fn a_regions_background_shows_through_a_transparent_input() {
    const SIZE: usize = 64;
    let draw = |background: Option<[f32; 4]>| {
        let mut g = Graph::new();
        let color = add(&mut g, "rgba");
        let region = add(&mut g, "regionabsolute");
        let out = add(&mut g, "output");
        for (channel, value) in [("r", 1.0), ("g", 0.0), ("b", 0.0), ("a", 0.5)] {
            set(&mut g, color, channel, value);
        }
        set(&mut g, region, "left", -0.5);
        set(&mut g, region, "right", 0.5);
        if let Some(bg) = background {
            set_color(&mut g, region, "bgColor", bg);
        }
        g.connect(PortRef::new(color, "output"), PortRef::new(region, "input"))
            .unwrap();
        g.connect(PortRef::new(region, "output"), PortRef::new(out, "input"))
            .unwrap();
        let pixels = rendered(&g, out, SIZE as u32);
        let at = |x: usize| pixels[(SIZE / 2) * SIZE + x];
        (at(SIZE / 2), at(0))
    };

    let (inside, outside) = draw(Some([0.0, 0.0, 1.0, 1.0]));
    assert_eq!(
        inside,
        [128, 0, 128, 255],
        "the blue shows through the red's other half"
    );
    assert_eq!(
        outside,
        [0, 0, 255, 255],
        "outside the rectangle is the background"
    );

    let (inside, outside) = draw(None);
    assert_eq!(
        inside,
        [128, 0, 0, 128],
        "nothing behind the input leaves it as it was"
    );
    assert_eq!(outside, [0, 0, 0, 0], "and outside is transparent");
}

// ------------------------------------------------------ straight colors in, composites over

/// Half-transparent red as a picker holds it: straight, `#ff000080`.
const HALF_RED: [f32; 4] = [1.0, 0.0, 0.0, 0.5];
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const CLEAR: [f32; 4] = [0.0; 4];

/// A node whose picture is one color control, premultiplied as every color control is: a
/// Layer Blend of nothing over that color. A color control is the one way in here whose
/// conversion is the synth's own, so these tests hold whatever an `rgba` makes of its numbers.
fn swatch(g: &mut Graph, color: [f32; 4]) -> NodeId {
    let layer = add(g, "layerblend");
    set_color(g, layer, "background", color);
    set_color(g, layer, "foreground", CLEAR);
    layer
}

/// The middle pixel of `node`'s color output, drawn through an Output.
fn middle_of(mut g: Graph, node: NodeId, port: &'static str) -> [u8; 4] {
    const SIZE: usize = 8;
    let out = add(&mut g, "output");
    g.connect(PortRef::new(node, port), PortRef::new(out, "input"))
        .unwrap();
    rendered(&g, out, SIZE as u32)[(SIZE / 2) * SIZE + SIZE / 2]
}

/// A color control reaches its shader premultiplied: a Region's background, which is the
/// control itself outside the rectangle, of `#ff000080` is half of red at half alpha.
#[test]
fn a_color_control_reaches_the_shader_premultiplied() {
    const SIZE: usize = 16;
    let mut g = Graph::new();
    let region = add(&mut g, "regionabsolute");
    let out = add(&mut g, "output");
    set(&mut g, region, "left", -0.5);
    set(&mut g, region, "right", 0.5);
    set_color(&mut g, region, "bgColor", HALF_RED);
    g.connect(PortRef::new(region, "output"), PortRef::new(out, "input"))
        .unwrap();
    let pixels = rendered(&g, out, SIZE as u32);
    assert_eq!(pixels[(SIZE / 2) * SIZE], [128, 0, 0, 128]);
}

/// Layer Blend's Normal is Porter–Duff over: a half-transparent red over nothing is itself,
/// and over opaque blue is half of each, opaque.
#[test]
fn layer_blends_normal_is_over() {
    let over = |bg: [f32; 4]| {
        let mut g = Graph::new();
        let layer = add(&mut g, "layerblend");
        set_color(&mut g, layer, "background", bg);
        set_color(&mut g, layer, "foreground", HALF_RED);
        middle_of(g, layer, "output")
    };
    assert_eq!(over(CLEAR), [128, 0, 0, 128], "over nothing, as it was");
    assert_eq!(over(BLUE), [128, 0, 128, 255], "over blue, half of each");
}

/// Every mode over nothing leaves the foreground as it is: the blend function only weighs
/// where both layers cover.
#[test]
fn every_layer_blend_mode_over_nothing_is_the_foreground() {
    for mode in [
        "normal",
        "add",
        "multiply",
        "screen",
        "overlay",
        "soft",
        "hard",
        "difference",
        "exclusion",
    ] {
        let mut g = Graph::new();
        let layer = add(&mut g, "layerblend");
        set_color(&mut g, layer, "background", CLEAR);
        set_color(&mut g, layer, "foreground", HALF_RED);
        g.get_mut(layer)
            .unwrap()
            .options
            .insert("blend_mode", mode.to_string());
        assert_eq!(middle_of(g, layer, "output"), [128, 0, 0, 128], "{mode}");
    }
}

/// An opaque foreground over an opaque background draws each mode's blend function as it
/// always has, both branches of Overlay and Hard Light included.
#[test]
fn every_layer_blend_mode_is_its_blend_function_when_both_are_opaque() {
    const FG: [f32; 3] = [0.5, 0.25, 0.75];
    const BG: [f32; 3] = [0.25, 0.5, 0.125];
    type Blend = fn(f32, f32) -> f32;
    let modes: [(&str, Blend); 9] = [
        ("normal", |_, f| f),
        ("add", |b, f| b + f),
        ("multiply", |b, f| b * f),
        ("screen", |b, f| 1.0 - (1.0 - b) * (1.0 - f)),
        ("overlay", |b, f| {
            if b >= 0.5 {
                1.0 - 2.0 * (1.0 - b) * (1.0 - f)
            } else {
                2.0 * b * f
            }
        }),
        ("soft", |b, f| (1.0 - 2.0 * f) * b * b + 2.0 * b * f),
        ("hard", |b, f| {
            if f >= 0.5 {
                1.0 - 2.0 * (1.0 - f) * (1.0 - b)
            } else {
                2.0 * f * b
            }
        }),
        ("difference", |b, f| (b - f).abs()),
        ("exclusion", |b, f| b + f - 2.0 * b * f),
    ];
    for (mode, blend) in modes {
        let mut g = Graph::new();
        let layer = add(&mut g, "layerblend");
        set_color(&mut g, layer, "background", [BG[0], BG[1], BG[2], 1.0]);
        set_color(&mut g, layer, "foreground", [FG[0], FG[1], FG[2], 1.0]);
        g.get_mut(layer)
            .unwrap()
            .options
            .insert("blend_mode", mode.to_string());
        let got = middle_of(g, layer, "output");
        for i in 0..3 {
            let want = (blend(BG[i], FG[i]).clamp(0.0, 1.0) * 255.0).round() as u8;
            assert!(
                got[i].abs_diff(want) <= 1,
                "{mode}: channel {i} is {} where {want} was drawn",
                got[i]
            );
        }
        assert_eq!(got[3], 255, "{mode}: opaque over opaque is opaque");
    }
}

/// An opaque color of 8-bit channels.
fn bytes(rgb: [u8; 3]) -> [f32; 4] {
    let [r, g, b] = rgb.map(|v| f32::from(v) / 255.0);
    [r, g, b, 1.0]
}

/// What a Chroma Key makes of one color, as it comes but for the colors and numbers given.
fn chroma_keyed(input: [u8; 3], key_color: Option<[u8; 3]>, spill: Option<f32>) -> [u8; 4] {
    let mut g = Graph::new();
    let color = swatch(&mut g, bytes(input));
    let key = add(&mut g, "chromakey");
    if let Some(k) = key_color {
        set_color(&mut g, key, "keyColor", bytes(k));
    }
    if let Some(spill) = spill {
        set(&mut g, key, "spill", spill);
    }
    g.connect(PortRef::new(color, "output"), PortRef::new(key, "input"))
        .unwrap();
    middle_of(g, key, "color")
}

/// Greens a screen comes as: pure, a camera's in good and in bad light, a dull one, a paint's
/// and a yellowish one.
const SCREENS: [[u8; 3]; 6] = [
    [0, 255, 0],
    [72, 168, 84],
    [50, 120, 60],
    [80, 150, 88],
    [20, 177, 70],
    [100, 170, 50],
];

/// A Chroma Key as it comes cuts every kind of green screen to nothing, and with the screen's
/// own green as its Key Color it cuts it as well. What a person is made of stays whole under
/// each of those keys.
#[test]
fn one_chroma_key_fits_every_green_screen() {
    let person = [
        ("skin", [220, 170, 140]),
        ("dark skin", [120, 80, 60]),
        ("hair", [66, 44, 32]),
        ("gray cloth", [135, 135, 140]),
        ("white cloth", [235, 235, 235]),
        ("black cloth", [20, 20, 22]),
        ("yellow cloth", [230, 190, 40]),
        ("blue cloth", [50, 70, 130]),
    ];
    for screen in SCREENS {
        assert_eq!(chroma_keyed(screen, None, None), [0; 4], "{screen:?}");
    }
    for key in std::iter::once(None).chain(SCREENS.map(Some)) {
        if let Some(screen) = key {
            assert_eq!(chroma_keyed(screen, key, None), [0; 4], "{screen:?} picked");
        }
        for (what, color) in person {
            let kept = chroma_keyed(color, key, None);
            assert_eq!(kept[3], 255, "{what} under {key:?}: {kept:?}");
        }
    }
}

/// Spill Suppression takes a screen's light off what the key keeps in full: skin and gray cloth
/// with green light on them lose a third or more of what green leads by. Skin and white with no such light
/// on them are left alone, yellow stays yellow, and at 0 nothing is taken.
#[test]
fn spill_is_taken_off_what_is_kept() {
    let lead = |c: [u8; 4]| i32::from(c[1]) - i32::from(c[0].midpoint(c[2]));
    for (what, lit) in [("skin", [171, 172, 120]), ("cloth", [116, 139, 120])] {
        let as_it_is = chroma_keyed(lit, None, Some(0.0));
        assert_eq!(as_it_is[..3], lit, "{what} at 0");
        let pulled = chroma_keyed(lit, None, None);
        assert_eq!(pulled[3], 255, "{what} is kept in full");
        assert!(
            lead(pulled) * 3 <= lead(as_it_is) * 2,
            "{what}: {as_it_is:?} became {pulled:?}"
        );
    }
    for plain in [[220, 170, 140], [235, 235, 235]] {
        assert_eq!(chroma_keyed(plain, None, Some(1.0))[..3], plain);
    }
    let yellow = chroma_keyed([240, 200, 40], None, None);
    assert!(yellow[1] >= 180, "yellow turned orange: {yellow:?}");
}

/// A patch of one color in somebody is one color still when it is keyed, though what is read around
/// it crosses their soft edge into the screen: no pixel of it is over two steps from the next.
#[test]
fn a_flat_patch_beside_a_soft_edge_stays_flat() {
    const SIZE: usize = 256;
    // This color, as wide about the middle and as soft at its sides, over what there is.
    let upright = |g: &mut Graph, under: PortRef, color, width, feather| {
        let color = swatch(g, bytes(color));
        let [cut, over] = ["mask", "layerblend"].map(|slug| add(g, slug));
        let node = g.get_mut(cut).unwrap();
        node.options.insert("shape", "rectangle".into());
        for (key, value) in [("width", width), ("height", 4.0), ("feather", feather)] {
            set(g, cut, key, value);
        }
        for (from, to) in [
            (PortRef::new(color, "output"), PortRef::new(cut, "input")),
            (under, PortRef::new(over, "background")),
            (PortRef::new(cut, "color"), PortRef::new(over, "foreground")),
        ] {
            g.connect(from, to).unwrap();
        }
        PortRef::new(over, "output")
    };
    let dull = [[50, 120, 60], [80, 150, 88]];
    for screen in SCREENS {
        for patch in [[53, 79, 62], [212, 172, 30], [220, 170, 140]] {
            for (feather, picked) in [(0.05, false), (0.2, false), (0.05, true), (0.2, true)] {
                if patch == [53, 79, 62] && dull.contains(&screen) {
                    continue;
                }
                let mut g = Graph::new();
                let ground = swatch(&mut g, bytes(screen));
                let ground = PortRef::new(ground, "output");
                let person = upright(&mut g, ground, [135, 135, 140], 1.0, feather);
                let person = upright(&mut g, person, patch, 0.76, 0.0);
                let [key, out] = ["chromakey", "output"].map(|slug| add(&mut g, slug));
                g.connect(person, PortRef::new(key, "input")).unwrap();
                if picked {
                    set_color(&mut g, key, "keyColor", bytes(screen));
                }
                let keyed = PortRef::new(key, "color");
                g.connect(keyed, PortRef::new(out, "input")).unwrap();
                let row = &rendered(&g, out, SIZE as u32)[SIZE / 2 * SIZE..][..SIZE];
                for (at, two) in row[82..174].windows(2).enumerate() {
                    let apart = two[0].iter().zip(two[1]).map(|(a, b)| a.abs_diff(b)).max();
                    assert!(
                        apart <= Some(2),
                        "{patch:?} before {screen:?}, picked {picked}, at {at}: {two:?}"
                    );
                }
            }
        }
    }
}

/// A small hole in somebody that the screen shows through is cut to nothing, though all that is read
/// around it is them: no screen is too dull for that.
#[test]
fn a_gap_in_somebody_is_cut() {
    const SIZE: usize = 64;
    for screen in SCREENS {
        let mut g = Graph::new();
        let green = swatch(&mut g, bytes(screen));
        let cloth = swatch(&mut g, bytes([135, 135, 140]));
        let [gap, over, key, out] =
            ["mask", "layerblend", "chromakey", "output"].map(|slug| add(&mut g, slug));
        for (key, value) in [("width", 0.2), ("height", 0.2), ("feather", 0.05)] {
            set(&mut g, gap, key, value);
        }
        for (from, to) in [
            ((green, "output"), (gap, "input")),
            ((cloth, "output"), (over, "background")),
            ((gap, "color"), (over, "foreground")),
            ((over, "output"), (key, "input")),
            ((key, "color"), (out, "input")),
        ] {
            g.connect(PortRef::new(from.0, from.1), PortRef::new(to.0, to.1))
                .unwrap();
        }
        let row = &rendered(&g, out, SIZE as u32)[SIZE / 2 * SIZE..][..SIZE];
        assert_eq!(row[SIZE / 2], [0; 4], "{screen:?}");
        assert_eq!(row[SIZE / 4], [135, 135, 140, 255], "{screen:?}");
    }
}

/// A soft edge between a person and a screen is keyed as the share of the person it is. A strip
/// that goes from cloth to screen, over nothing, comes out as the cloth times its cover, whether
/// the screen is as bright as the Key Color, dimmer or yellower. Skin and dark hair, which lean
/// from green, hold their cover a little longer, and no edge is green.
#[test]
fn a_soft_edge_loses_the_screen_and_keeps_its_share() {
    const SIZE: usize = 128;
    let strip = |from: [u8; 3], to: [u8; 3], keyed: bool| {
        let mut g = Graph::new();
        let ramp = add(&mut g, "lineargradient");
        set_color(&mut g, ramp, "startColor", bytes(from));
        set_color(&mut g, ramp, "endColor", bytes(to));
        set(&mut g, ramp, "angle", 0.0);
        set(&mut g, ramp, "frequency", 6.0);
        let out = add(&mut g, "output");
        let mut last = PortRef::new(ramp, "output");
        if keyed {
            let key = add(&mut g, "chromakey");
            g.connect(last, PortRef::new(key, "input")).unwrap();
            last = PortRef::new(key, "color");
        }
        g.connect(last, PortRef::new(out, "input")).unwrap();
        rendered(&g, out, SIZE as u32)[SIZE / 2 * SIZE..][..SIZE].to_vec()
    };
    let cover = strip([255; 3], [0; 3], false);
    assert!(cover.iter().filter(|c| (1..255).contains(&c[0])).count() >= 8);
    for screen in [[56, 176, 72], [50, 120, 60], [100, 170, 50]] {
        for (what, person, off) in [
            ("cloth", [135, 135, 140], 0.28),
            ("skin", [220, 170, 140], 0.45),
            ("hair", [66, 44, 32], 0.35),
        ] {
            let kept = strip(person, screen, true);
            for (at, (kept, cover)) in kept.iter().zip(&cover).enumerate() {
                let is = kept.map(|v| f32::from(v) / 255.0);
                let share = f32::from(cover[0]) / 255.0;
                let told = format!("{what} before {screen:?} at {at}: {kept:?}, {share:.2} of it");
                assert!((is[3] - share).abs() <= off, "{told}");
                assert!(is[1] <= is[0].max(is[2]) + 0.02, "a green rim: {told}");
                if what == "cloth" {
                    for (is, whole) in is.iter().zip(bytes(person)).take(3) {
                        assert!((is - whole * share).abs() <= 0.08, "{told}");
                    }
                }
            }
            assert_eq!(kept[0][3], 255);
            assert_eq!(kept[SIZE - 1], [0; 4]);
        }
    }
}

/// A gray Key Color has no chroma to measure by. Its own color is still cut, a strong color is
/// still kept, and no green is pulled off that.
#[test]
fn a_gray_key_color_keys_and_pulls_no_green() {
    for gray in [[0; 3], [128; 3], [255; 3]] {
        assert_eq!(chroma_keyed(gray, Some(gray), None), [0; 4], "{gray:?}");
        for strong in [[230, 40, 30], [40, 200, 60]] {
            assert_eq!(
                chroma_keyed(strong, Some(gray), None),
                [strong[0], strong[1], strong[2], 255],
                "{strong:?} under {gray:?}"
            );
        }
    }
}

/// Chroma Key keys a transparent picture by its own color and lays what it keeps over the
/// background: a half-transparent red is half over blue, the same red keyed on red is all
/// blue, and nothing at all is the background.
#[test]
fn a_chroma_key_keeps_a_transparent_picture_over_its_background() {
    let keyed = |input: [f32; 4], key_color: Option<[f32; 4]>| {
        let mut g = Graph::new();
        let color = swatch(&mut g, input);
        let key = add(&mut g, "chromakey");
        set_color(&mut g, key, "background", BLUE);
        if let Some(k) = key_color {
            set_color(&mut g, key, "keyColor", k);
        }
        g.connect(PortRef::new(color, "output"), PortRef::new(key, "input"))
            .unwrap();
        middle_of(g, key, "color")
    };
    assert_eq!(keyed(HALF_RED, None), [128, 0, 128, 255], "kept, half over");
    assert_eq!(
        keyed(HALF_RED, Some([1.0, 0.0, 0.0, 1.0])),
        [0, 0, 255, 255],
        "its own color is red, which is the key"
    );
    assert_eq!(
        keyed(CLEAR, None),
        [0, 0, 255, 255],
        "nothing shows the background"
    );
}

/// A Mosaic's border is as clear as the cell it is round, and over an opaque cell it is the
/// Border Color.
#[test]
fn a_mosaics_border_is_as_clear_as_its_cell() {
    let drawn = |input: [f32; 4]| {
        let mut g = Graph::new();
        let color = swatch(&mut g, input);
        let mosaic = add(&mut g, "mosaic");
        set_color(&mut g, mosaic, "borderColor", BLUE);
        g.connect(PortRef::new(color, "output"), PortRef::new(mosaic, "input"))
            .unwrap();
        let out = shown(&mut g, mosaic, "color");
        rendered(&g, out, 64)
    };
    let opaque = drawn([1.0, 0.0, 0.0, 1.0]);
    assert!(opaque.iter().all(|p| p[3] == 255), "all of it is there");
    assert!(opaque.contains(&[255, 0, 0, 255]) && opaque.contains(&[0, 0, 255, 255]));
    let half = drawn(HALF_RED);
    assert!(half.iter().all(|p| p[3] == 128), "a half of all of it is");
    assert!(half.contains(&[128, 0, 0, 128]) && half.contains(&[0, 0, 128, 128]));
    assert!(drawn(CLEAR).iter().all(|p| *p == [0; 4]), "none of it is");
}

/// With no Border Width there is no border, whichever the cells are.
#[test]
fn a_mosaic_of_no_border_width_has_no_border() {
    for shape in ["square", "hexagon", "triangle", "voronoi"] {
        let mut g = Graph::new();
        let color = swatch(&mut g, [1.0, 0.0, 0.0, 1.0]);
        let mosaic = add(&mut g, "mosaic");
        set_color(&mut g, mosaic, "borderColor", BLUE);
        set(&mut g, mosaic, "borderWidth", 0.0);
        let options = &mut g.get_mut(mosaic).unwrap().options;
        options.insert("shape", shape.to_owned());
        g.connect(PortRef::new(color, "output"), PortRef::new(mosaic, "input"))
            .unwrap();
        let out = shown(&mut g, mosaic, "color");
        let drawn = rendered(&g, out, 64);
        assert!(drawn.iter().all(|p| *p == [255, 0, 0, 255]), "{shape}");
    }
}

/// What a Color Range makes of one color, and its mask, with these of its numbers and options.
fn ranged(input: [f32; 4], numbers: &[(&'static str, f32)], keep: &str) -> ([u8; 4], u8) {
    let drawn = |port| {
        let mut g = Graph::new();
        let color = swatch(&mut g, input);
        let range = add(&mut g, "colorrange");
        for (key, value) in numbers {
            set(&mut g, range, key, *value);
        }
        let options = &mut g.get_mut(range).unwrap().options;
        options.insert("keep", keep.to_string());
        g.connect(PortRef::new(color, "output"), PortRef::new(range, "input"))
            .unwrap();
        (g, range, port)
    };
    let (g, range, port) = drawn("color");
    let picture = middle_of(g, range, port);
    let (mut g, range, port) = drawn("mask");
    let rgba = add(&mut g, "rgba");
    g.connect(PortRef::new(range, port), PortRef::new(rgba, "r"))
        .unwrap();
    (picture, middle_of(g, rgba, "output")[0])
}

/// A new Color Range keeps strong oranges whole and leaves green, gray, black and a face clear,
/// and Outside is the other way about. What is half there is kept half there.
#[test]
fn a_color_range_keeps_the_colors_in_its_bands() {
    let orange = [255, 102, 13];
    let rest = [[26, 204, 51], [128, 128, 128], [0, 0, 0], [217, 158, 133]];
    let whole = |[r, g, b]: [u8; 3]| [r, g, b, 255];
    let (kept, mask) = ranged(bytes(orange), &[], "inside");
    is(kept, whole(orange), "an orange");
    assert_eq!(mask, 255);
    assert_eq!(ranged(bytes(orange), &[], "outside"), ([0; 4], 0));
    for color in rest {
        assert_eq!(
            ranged(bytes(color), &[], "inside"),
            ([0; 4], 0),
            "{color:?}"
        );
        let (kept, mask) = ranged(bytes(color), &[], "outside");
        is(kept, whole(color), "outside");
        assert_eq!(mask, 255);
    }
    let [r, g, b, _] = bytes(orange);
    let (half, mask) = ranged([r, g, b, 0.5], &[], "inside");
    is(half, [128, 51, 7, 128], "half an orange");
    assert_eq!(
        mask, 255,
        "the mask is of the color and not of how much there is"
    );
}

/// Hue goes round: a band at one end of it has the other end in it. At a Q of 1 all three bands
/// take in every color, and at the most a band is a sixteenth of its graph either way.
#[test]
fn a_color_ranges_bands_go_from_everything_to_a_sliver() {
    let red = |hue: f32| {
        let [r, g, b] = supersilvia::nodes::colorrange::rgb([hue, 0.9, 0.9]);
        [r, g, b, 1.0]
    };
    let at_red = [("hue", 0.98), ("hueQ", 8.0)];
    assert_eq!(ranged(red(0.02), &at_red, "inside").1, 255);
    assert_eq!(ranged(red(0.12), &at_red, "inside").1, 0);

    let all = [("hueQ", 1.0), ("saturationQ", 1.0), ("brightnessQ", 1.0)];
    for color in [[0, 0, 0], [255; 3], [128; 3], [20, 60, 200], [90, 200, 10]] {
        assert_eq!(ranged(bytes(color), &all, "inside").1, 255, "{color:?}");
    }
    let sliver = |brightness: f32| {
        let numbers = [
            ("hueQ", 1.0),
            ("saturationQ", 1.0),
            ("brightness", 0.5),
            ("brightnessQ", 16.0),
            ("softness", 0.0),
        ];
        ranged(
            [brightness, brightness, brightness, 1.0],
            &numbers,
            "inside",
        )
        .1
    };
    assert_eq!([0.42, 0.45, 0.55, 0.58].map(sliver), [0, 255, 255, 0]);
}

/// A number cabled into a band is where it is. A color cabled into Color is where every band is
/// that has no cable of its own.
#[test]
fn a_cable_says_where_a_color_ranges_bands_are() {
    let green = [26, 204, 51];
    let mask = |hue: Option<f32>, color: bool| {
        let mut g = Graph::new();
        let picture = swatch(&mut g, bytes(green));
        let range = add(&mut g, "colorrange");
        let number = add(&mut g, "number");
        let source = add(&mut g, "hsla");
        let mut cable = |from: (NodeId, &'static str), to: &'static str| {
            g.connect(PortRef::new(from.0, from.1), PortRef::new(range, to))
                .unwrap();
        };
        cable((picture, "output"), "input");
        if hue.is_some() {
            cable((number, "output"), "hue");
        }
        if color {
            cable((source, "output"), "keyColor");
        }
        // The same green.
        let [h, s, l] = [0.357, 0.776, 0.451];
        for (key, value) in [("h", h), ("s", s), ("l", l)] {
            set(&mut g, source, key, value);
        }
        let rgba = add(&mut g, "rgba");
        let out = add(&mut g, "output");
        g.connect(PortRef::new(range, "mask"), PortRef::new(rgba, "r"))
            .unwrap();
        g.connect(PortRef::new(rgba, "output"), PortRef::new(out, "input"))
            .unwrap();
        rendered_publishing(&g, out, 8, &|_| hue.unwrap_or(0.0))[36][0]
    };
    assert_eq!(mask(None, false), 0);
    assert_eq!(mask(Some(0.36), false), 255, "the band is on the green");
    assert_eq!(mask(None, true), 255, "all three are");
    assert_eq!(mask(Some(0.9), true), 0, "its own cable goes first");
}

/// What Color Curves makes of one color, with these handles.
fn curved(input: [f32; 4], [read, change]: [&str; 2], handles: &[f32]) -> [u8; 4] {
    let mut g = Graph::new();
    let color = swatch(&mut g, input);
    let curves = add(&mut g, "colorcurves");
    let options = &mut g.get_mut(curves).unwrap().options;
    options.insert("read", read.to_string());
    options.insert("change", change.to_string());
    g.connect(PortRef::new(color, "output"), PortRef::new(curves, "input"))
        .unwrap();
    let out = shown(&mut g, curves, "output");
    rendered_lists(&g, out, 8, &|_| 0.0, &|_| handles.to_vec())[36]
}

/// A handle on green turns green to pink, and leaves skin, grays, white and black exactly as they
/// are. No handle, and one that is not pulled, change nothing.
#[test]
fn a_color_curve_turns_one_color_and_leaves_the_rest() {
    let green = [0.0, 0.8, 0.4, 1.0];
    let hues = ["hue", "hue"];
    let pull = [5.0 / 12.0, 1.0];
    is(
        curved(green, hues, &pull),
        [204, 0, 102, 255],
        "green to pink",
    );
    let half = curved([0.0, 0.8, 0.4, 0.5], hues, &pull);
    is(half, [102, 0, 51, 128], "half of it");
    for color in [[217, 158, 133], [128; 3], [150, 150, 158], [255; 3], [0; 3]] {
        let same = curved(bytes(color), hues, &pull);
        assert_eq!(same, [color[0], color[1], color[2], 255], "{color:?}");
    }
    for flat in [&[][..], &[5.0 / 12.0, 0.0]] {
        is(
            curved(green, hues, flat),
            [0, 204, 102, 255],
            "a flat curve",
        );
    }
}

/// Each of the three is read, and each is changed, as the two menus say.
#[test]
fn a_color_curve_reads_one_thing_and_changes_another() {
    let green = [0.2, 0.8, 0.5, 1.0];
    let to = |pair, handles: &[f32]| curved(green, pair, handles);
    is(
        to(["hue", "saturation"], &[0.4167, -1.0]),
        [204, 204, 204, 255],
        "gray",
    );
    is(
        to(["hue", "brightness"], &[0.4167, -1.0]),
        [0, 0, 0, 255],
        "black",
    );
    is(
        to(["saturation", "brightness"], &[0.75, -0.5]),
        [26, 102, 64, 255],
        "darker",
    );
    is(
        to(["brightness", "saturation"], &[0.8, 1.0]),
        [0, 204, 102, 255],
        "stronger",
    );
    is(
        to(["brightness", "saturation"], &[0.3, 1.0]),
        [51, 204, 128, 255],
        "too far",
    );
    // Twice as bright would be past white, and it keeps its color there.
    is(
        to(["brightness", "brightness"], &[0.8, 1.0]),
        [64, 255, 159, 255],
        "white is the most",
    );
}

/// Scatter lays each copy over what is under it. Opaque copies over an opaque background
/// leave each pixel one or the other; half-transparent ones leave every pixel opaque, its red
/// and blue adding up to the whole, and a pixel under one copy half of each.
#[test]
fn scatters_copies_are_laid_over_the_background() {
    const SIZE: usize = 64;
    let scattered = |input: [f32; 4]| {
        let mut g = Graph::new();
        let color = swatch(&mut g, input);
        let scatter = add(&mut g, "scatter");
        let out = add(&mut g, "output");
        set_color(&mut g, scatter, "bgColor", BLUE);
        g.connect(
            PortRef::new(color, "output"),
            PortRef::new(scatter, "input"),
        )
        .unwrap();
        g.connect(PortRef::new(scatter, "output"), PortRef::new(out, "input"))
            .unwrap();
        rendered(&g, out, SIZE as u32)
    };

    let opaque = scattered([1.0, 0.0, 0.0, 1.0]);
    assert!(
        opaque
            .iter()
            .all(|p| *p == [255, 0, 0, 255] || *p == [0, 0, 255, 255]),
        "every pixel a copy or the background"
    );
    assert!(opaque.contains(&[255, 0, 0, 255]) && opaque.contains(&[0, 0, 255, 255]));

    let half = scattered(HALF_RED);
    for p in &half {
        assert_eq!(p[3], 255, "opaque over opaque: {p:?}");
        assert!(
            (254..=256).contains(&(u16::from(p[0]) + u16::from(p[2]))),
            "red and blue are the whole: {p:?}"
        );
    }
    assert!(half.contains(&[128, 0, 128, 255]), "one copy is half over");
}

/// The pixel of a square render nearest the worldspace point `(x, y)`.
fn pixel_at(pixels: &[[u8; 4]], size: usize, x: f32, y: f32) -> [u8; 4] {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let at = |w: f32| (f32::midpoint(w, 1.0) * size as f32) as usize;
    pixels[at(y) * size + at(x)]
}

/// Stamp's Points lays copy i at its Offset: three items into Count and Offset X are three
/// copies along the row Offset Y's knob puts them on, over the background, and nothing between.
#[test]
fn stamp_points_lays_each_copy_at_its_offset() {
    const SIZE: usize = 64;
    let mut g = Graph::new();
    let red = swatch(&mut g, [1.0, 0.0, 0.0, 1.0]);
    let stamp = add(&mut g, "stamp");
    let xs = add(&mut g, "range");
    let out = add(&mut g, "output");
    g.get_mut(stamp)
        .unwrap()
        .options
        .insert("layout", "points".to_string());
    set(&mut g, stamp, "size", 0.2);
    set(&mut g, stamp, "copyY", 0.25);
    set_color(&mut g, stamp, "bgColor", BLUE);
    g.connect(PortRef::new(red, "output"), PortRef::new(stamp, "input"))
        .unwrap();
    for key in ["count", "copyX"] {
        g.connect(PortRef::new(xs, "list"), PortRef::new(stamp, key))
            .unwrap();
    }
    g.connect(PortRef::new(stamp, "output"), PortRef::new(out, "input"))
        .unwrap();
    let pixels = rendered_lists(&g, out, SIZE as u32, &|_| 0.0, &|_| vec![-0.5, 0.0, 0.5]);

    for x in [-0.5, 0.0, 0.5] {
        assert_eq!(
            pixel_at(&pixels, SIZE, x, 0.25),
            [255, 0, 0, 255],
            "a copy at {x}"
        );
    }
    for (x, y) in [(-0.25, 0.25), (0.25, 0.25), (0.0, -0.25), (0.8, 0.25)] {
        assert_eq!(
            pixel_at(&pixels, SIZE, x, y),
            [0, 0, 255, 255],
            "the background at {x}, {y}"
        );
    }
}

/// A list into Plot is a line through its items, from the left of its Width to the right, Low at the
/// bottom of its Height; as thick up a steep part as along a level one; and whole where the items are far
/// closer than it is thick.
#[test]
fn a_plot_is_a_line_through_a_list() {
    const SIZE: usize = 128;
    let mut g = Graph::new();
    let list = add(&mut g, "range");
    let plot = add(&mut g, "plot");
    let out = add(&mut g, "output");
    set(&mut g, plot, "low", 0.0);
    set(&mut g, plot, "width", 1.6);
    set(&mut g, plot, "thickness", 0.1);
    set(&mut g, plot, "softness", 0.002);
    g.connect(PortRef::new(list, "list"), PortRef::new(plot, "list"))
        .unwrap();
    g.connect(PortRef::new(plot, "color"), PortRef::new(out, "input"))
        .unwrap();
    let drawn =
        |items: Vec<f32>| rendered_lists(&g, out, SIZE as u32, &|_| 0.0, &|_| items.clone());
    let lit = |pixels: &[[u8; 4]], x: f32, y: f32| pixel_at(pixels, SIZE, x, y)[0] > 127;

    // Up to the middle and down, from corner to corner: a slope of 1 in 0.8.
    let peak = drawn(vec![0.0, 1.0, 0.0]);
    for (x, y) in [
        (-0.8, -0.5),
        (-0.4, 0.0),
        (0.0, 0.48),
        (0.4, 0.0),
        (0.8, -0.5),
    ] {
        assert!(lit(&peak, x, y), "on the line at {x}, {y}");
    }
    for (x, y) in [
        (-0.4, 0.12),
        (-0.4, -0.12),
        (0.0, 0.2),
        (-0.95, -0.5),
        (0.95, -0.5),
    ] {
        assert!(!lit(&peak, x, y), "off the line at {x}, {y}");
    }
    // Across a leap from the bottom to the top it is no thinner than along the bottom.
    let leap = drawn((0..161).map(|i| f32::from(u8::from(i >= 80))).collect());
    let row = |y: f32| {
        let at = |i: usize| (i as f32 + 0.5) / SIZE as f32 * 2.0 - 1.0;
        (0..SIZE).filter(|i| lit(&leap, at(*i), y)).count()
    };
    assert!((5..=8).contains(&row(0.0)), "{}", row(0.0));
    // A thousand items under a line as thick as thirty of them.
    let dense = drawn((0..1000).map(|i| i as f32 / 999.0).collect());
    for i in 0..=20 {
        let part = i as f32 / 20.0;
        assert!(lit(&dense, part * 1.6 - 0.8, part - 0.5), "{part}");
    }
    assert!(!lit(&dense, 0.0, 0.15));
    // Nothing at all is the background.
    assert!(drawn(Vec::new()).iter().all(|p| p[0] == 0));
}

/// A two-item list into Tile's Scale X is a checkerboard of whole tiles and half-width ones:
/// the cell at column c and row r reads item (c + r) mod 2, and a tile narrowed inside its
/// rectangle leaves the rest of it transparent.
#[test]
fn a_two_item_list_on_tile_makes_a_checkerboard() {
    const SIZE: usize = 64;
    let mut g = Graph::new();
    let red = swatch(&mut g, [1.0, 0.0, 0.0, 1.0]);
    let tile = add(&mut g, "tile");
    let widths = add(&mut g, "range");
    let out = add(&mut g, "output");
    set(&mut g, tile, "width", 0.5);
    set(&mut g, tile, "height", 0.5);
    g.connect(PortRef::new(red, "output"), PortRef::new(tile, "input"))
        .unwrap();
    g.connect(
        PortRef::new(widths, "list"),
        PortRef::new(tile, "copyScaleX"),
    )
    .unwrap();
    g.connect(PortRef::new(tile, "output"), PortRef::new(out, "input"))
        .unwrap();
    let pixels = rendered_lists(&g, out, SIZE as u32, &|_| 0.0, &|_| vec![1.0, 0.5]);

    let red = [255, 0, 0, 255];
    assert_eq!(
        pixel_at(&pixels, SIZE, 0.2, 0.0),
        red,
        "a whole tile to its edge"
    );
    assert_eq!(
        pixel_at(&pixels, SIZE, 0.55, 0.0),
        red,
        "the narrow tile's middle"
    );
    assert_eq!(
        pixel_at(&pixels, SIZE, 0.7, 0.0),
        [0, 0, 0, 0],
        "beside the narrow tile"
    );
    assert_eq!(
        pixel_at(&pixels, SIZE, 0.7, 0.5),
        red,
        "the tile above it is whole"
    );
}

/// A Stamp with a list of its own in each of its six per-copy rows, over `below`: the Stamp,
/// and the lists' nodes in the order of [`percopy::ROWS_2D`](nodes::percopy::ROWS_2D).
fn stamp_of_six_lists(g: &mut Graph, below: Option<NodeId>) -> (NodeId, Vec<NodeId>) {
    let white = swatch(g, [1.0; 4]);
    let stamp = add(g, "stamp");
    g.get_mut(stamp)
        .unwrap()
        .options
        .insert("layout", "points".to_string());
    set(g, stamp, "count", 2.0);
    set(g, stamp, "size", 0.2);
    g.connect(PortRef::new(white, "output"), PortRef::new(stamp, "input"))
        .unwrap();
    if let Some(below) = below {
        g.connect(
            PortRef::new(below, "output"),
            PortRef::new(stamp, "bgColor"),
        )
        .unwrap();
    }
    let lists = nodes::percopy::ROWS_2D
        .iter()
        .map(|row| {
            let range = add(g, "range");
            let (node, port) = if row.ty == PortType::ListColor {
                let color = add(g, "hsla");
                g.connect(PortRef::new(range, "list"), PortRef::new(color, "h"))
                    .unwrap();
                (color, "output")
            } else {
                (range, "list")
            };
            g.connect(PortRef::new(node, port), PortRef::new(stamp, row.key))
                .unwrap();
            node
        })
        .collect();
    (stamp, lists)
}

/// Three Stamps with a list in every row are eighteen lists in one module, more than a
/// uniform binding on Direct3D 12 would hold at 4 KB each, and every one of them reaches its
/// own copies.
#[test]
fn eighteen_lists_draw_where_a_uniform_binding_is_64_kb() {
    const SIZE: usize = 64;
    let mut g = Graph::new();
    let mut below = None;
    let mut values: std::collections::HashMap<NodeId, Vec<f32>> = std::collections::HashMap::new();
    let rows = [-0.5_f32, 0.0, 0.5];
    let hues = [RED, GREEN, BLUE];
    for (y, hue) in rows.iter().zip(hues) {
        let (stamp, lists) = stamp_of_six_lists(&mut g, below);
        let copies = [
            vec![-0.5, 0.5],
            vec![*y],
            vec![0.0],
            vec![1.0],
            vec![1.0],
            [hue, [1.0; 4]].concat(),
        ];
        values.extend(lists.into_iter().zip(copies));
        below = Some(stamp);
    }
    let out = add(&mut g, "output");
    g.connect(
        PortRef::new(below.unwrap(), "output"),
        PortRef::new(out, "input"),
    )
    .unwrap();
    let pixels = rendered_lists(&g, out, SIZE as u32, &|_| 0.0, &|p| {
        values.get(&p.node).cloned().unwrap_or_default()
    });
    for (y, hue) in rows.iter().zip(hues) {
        let hue = hue.map(|c| (c * 255.0) as u8);
        assert_eq!(pixel_at(&pixels, SIZE, -0.5, *y), hue, "row {y}, item 0");
        assert_eq!(
            pixel_at(&pixels, SIZE, 0.5, *y),
            [255; 4],
            "row {y}, item 1"
        );
    }
}

/// A workspace's pass holds every tap on it in one module, so three pictures of six lists
/// each are eighteen there, and it measures all three.
#[test]
fn a_pass_over_eighteen_lists_measures_where_a_uniform_binding_is_64_kb() {
    let mut g = Graph::new();
    let mut last = None;
    for _ in 0..3 {
        let (stamp, _) = stamp_of_six_lists(&mut g, None);
        let tap = add(&mut g, "tap");
        let input = g.get(tap).unwrap().inputs[0].key;
        g.connect(PortRef::new(stamp, "output"), PortRef::new(tap, input))
            .unwrap();
        last = Some(stamp);
    }
    let out = add(&mut g, "output");
    g.connect(
        PortRef::new(last.unwrap(), "output"),
        PortRef::new(out, "input"),
    )
    .unwrap();
    let words = gpu::pass_words(&g, out, 3, (32, 32));
    for tap in 0..3 {
        assert_ne!(words[tap * TAP_WORDS], 0, "tap {tap} counted its points");
    }
}

/// A color list is read to its end: the last of four copies is colored by item 768 of a
/// thousand and twenty-four.
#[test]
fn a_color_list_is_read_past_its_256th_item() {
    const SIZE: usize = 64;
    let mut g = Graph::new();
    let (stamp, lists) = stamp_of_six_lists(&mut g, None);
    set(&mut g, stamp, "count", 4.0);
    let out = add(&mut g, "output");
    g.connect(PortRef::new(stamp, "output"), PortRef::new(out, "input"))
        .unwrap();
    let colors: Vec<f32> = (0..1024)
        .flat_map(|i| if i < 768 { GREEN } else { RED })
        .collect();
    let pixels = rendered_lists(&g, out, SIZE as u32, &|_| 0.0, &|p| match lists
        .iter()
        .position(|l| *l == p.node)
    {
        Some(0) => vec![-0.75, -0.25, 0.25, 0.75],
        Some(3 | 4) => vec![1.0],
        Some(5) => colors.clone(),
        _ => vec![0.0],
    });
    assert_eq!(pixel_at(&pixels, SIZE, 0.25, 0.0), [0, 255, 0, 255]);
    assert_eq!(pixel_at(&pixels, SIZE, 0.75, 0.0), [255, 0, 0, 255]);
}

/// Which item copy `i` of `m` reads, on the GPU, is the CPU's `floor(i · n / m)` for every
/// copy of every count to 1,024, and an endless repeat's item is its cell's number round the
/// list's length, below zero too.
#[test]
fn a_copy_reads_the_item_the_cpu_says() {
    const SIZE: usize = 1024;
    let node = NodeId(1);
    let shader = gpu::module(
        &["u_n"],
        &[],
        &format!(
            "
{}
{}
@fragment
fn fs_main(@builtin(position) frag_coord: vec4f) -> @location(0) vec4f {{
    let i = floor(frag_coord.x);
    let m = floor(frag_coord.y) + 1.0;
    return vec4f(list_stretch(i, m, u.u_n), list_cycle(i - 512.0, m), 0.0, 1.0);
}}
",
            nodes::percopy::STRETCH_WGSL,
            nodes::percopy::CYCLE_WGSL
        ),
    );
    let gpu = gpu::gpu();
    let mut renderer = Renderer::new(gpu.clone()).expect("renderer");
    let size = (SIZE as u32, SIZE as u32);
    let outputs = |n: f32, send, mode| {
        let values = vec![(Arc::from("u_n"), UniformValue::Float(n))];
        vec![job(node, size, &shader, send, mode, values)]
    };
    link_all(&mut renderer, &|send, mode| outputs(1.0, send, mode));
    for n in [
        1_usize, 2, 3, 5, 7, 12, 49, 100, 255, 256, 257, 1000, 1023, 1024,
    ] {
        renderer.draw(&tick(0.0, outputs(n as f32, false, DRAW)));
        drain(&gpu);
        let drawn = gpu::floats_of(&gpu, &renderer.texture_of(node).expect("drawn"));
        let mut wrong = Vec::new();
        for m in 1..=SIZE {
            for i in 0..m {
                let read = &drawn[4 * ((m - 1) * SIZE + i)..][..2];
                let stretched = nodes::list::stretch(n, i, m);
                let round = (i as i64 - 512).rem_euclid(m as i64);
                if read != [stretched as f32, round as f32] {
                    wrong.push((i, m, read[0], stretched, read[1], round));
                }
            }
        }
        assert!(
            wrong.is_empty(),
            "a list of {n}: {} copies, first {:?}",
            wrong.len(),
            wrong[0]
        );
    }
}

// --------------------------------------------------- a distortion moves, a noise is a field

/// A tile's picture repeats at exactly the period its width says: a width of 0.75 in a
/// two-unit-tall world is three eighths of the frame, over a checkerboard whose own period of
/// half a unit is deliberately not a multiple of it.
#[test]
fn a_tile_repeats_its_period() {
    const SIZE: usize = 64;
    const WIDTH: f32 = 0.75;
    const PERIOD: usize = 24;

    let mut g = Graph::new();
    let source = add(&mut g, "checkerboard");
    let tile = add(&mut g, "tile");
    let out = add(&mut g, "output");
    set(&mut g, tile, "width", WIDTH);
    set(&mut g, tile, "height", WIDTH);
    g.connect(PortRef::new(source, "output"), PortRef::new(tile, "input"))
        .unwrap();
    g.connect(PortRef::new(tile, "output"), PortRef::new(out, "input"))
        .unwrap();

    let pixels = rendered(&g, out, SIZE as u32);
    let row = SIZE / 2;
    let mut seen = HashSet::new();
    for x in 0..SIZE - PERIOD {
        let here = red_at(&pixels, SIZE, x, row);
        let there = red_at(&pixels, SIZE, x + PERIOD, row);
        assert_eq!(
            here,
            there,
            "the pixel at {x} and the one at {} are one period apart",
            x + PERIOD
        );
        seen.insert(here);
    }
    assert!(
        seen.len() > 1,
        "a row of one color would satisfy any period"
    );
}

/// A Perlin noise's `value` is a field: many levels across the frame, most of them between
/// its ends, and two points a lattice cell apart differ.
#[test]
fn a_perlins_value_is_a_field_between_zero_and_one() {
    const SIZE: usize = 64;
    let (g, out) = field_graph("perlin", "value");
    let pixels = rendered(&g, out, SIZE as u32);
    let mut seen = HashSet::new();
    for y in (0..SIZE).step_by(4) {
        for x in (0..SIZE).step_by(4) {
            seen.insert(red_at(&pixels, SIZE, x, y));
        }
    }
    assert!(
        seen.len() > 8,
        "a noise field takes many values across the frame, not {}",
        seen.len()
    );
    assert!(
        seen.iter().any(|v| *v > 0 && *v < 255),
        "and most of them are between its ends"
    );
    let a = red_at(&pixels, SIZE, SIZE / 4, SIZE / 2);
    let b = red_at(&pixels, SIZE, SIZE / 2, SIZE / 2);
    assert_ne!(a, b, "two points of a noise field differ");
}

// ------------------------------------------------------------------ a solid, rendered

/// A sphere at the origin, rendered flat with no floor and no fog by a camera on the `z` axis
/// three units out and looking at it: the middle of the frame is the sphere's color and the
/// corners, past its edge, are the background.
#[test]
fn a_rendered_sphere_is_its_color_in_the_middle_and_the_background_round_it() {
    const SIZE: usize = 32;
    const SPHERE: [f32; 4] = [0.2, 0.8, 0.4, 1.0];
    const BACKGROUND: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
    let mut g = Graph::new();
    let sphere = add(&mut g, "sphere");
    let render = add(&mut g, "solidrender");
    let out = add(&mut g, "output");
    set_color(&mut g, sphere, "color", SPHERE);
    for (key, value) in [
        ("orbit", 0.0),
        ("tilt", 0.0),
        ("distance", 3.0),
        ("targetX", 0.0),
        ("targetY", 0.0),
        ("targetZ", 0.0),
        ("fog", 0.0),
    ] {
        set(&mut g, render, key, value);
    }
    set_color(&mut g, render, "background", BACKGROUND);
    for (key, value) in [("shading", "flat"), ("floor", "none")] {
        g.get_mut(render)
            .unwrap()
            .options
            .insert(key, value.to_string());
    }
    g.connect(PortRef::new(sphere, "solid"), PortRef::new(render, "solid"))
        .unwrap();
    g.connect(PortRef::new(render, "output"), PortRef::new(out, "input"))
        .unwrap();

    let pixels = rendered(&g, out, SIZE as u32);
    let near = |got: [u8; 4], want: [f32; 4]| {
        got.iter()
            .zip(want)
            .all(|(g, w)| (f32::from(*g) - w * 255.0).abs() <= 3.0)
    };
    let middle = pixels[(SIZE / 2) * SIZE + SIZE / 2];
    assert!(near(middle, SPHERE), "the middle is the sphere: {middle:?}");
    for (x, y) in [(0, 0), (SIZE - 1, 0), (0, SIZE - 1), (SIZE - 1, SIZE - 1)] {
        let corner = pixels[y * SIZE + x];
        assert!(
            near(corner, BACKGROUND),
            "({x}, {y}) is the background: {corner:?}"
        );
    }
}

/// A sphere through a Render 3D into an Output, seen level from the front with no fog and no
/// shadow, with `numbers` and `options` set on the render over that: the graph, the sphere, the
/// render and the Output.
fn sphere_seen(
    numbers: &[(&'static str, f32)],
    options: &[(&'static str, &str)],
) -> (Graph, NodeId, NodeId, NodeId) {
    let mut g = Graph::new();
    let (sphere, render, out) = (
        add(&mut g, "sphere"),
        add(&mut g, "solidrender"),
        add(&mut g, "output"),
    );
    let level = [
        ("orbit", 0.0),
        ("tilt", 0.0),
        ("distance", 4.0),
        ("targetX", 0.0),
        ("targetY", 0.0),
        ("targetZ", 0.0),
        ("fog", 0.0),
    ];
    for (key, value) in level.iter().chain(numbers) {
        set(&mut g, render, key, *value);
    }
    for (key, value) in [("shadows", "none"), ("floor", "none")]
        .iter()
        .chain(options)
    {
        g.get_mut(render)
            .unwrap()
            .options
            .insert(key, (*value).to_string());
    }
    for (from, to) in [
        ((sphere, "solid"), (render, "solid")),
        ((render, "output"), (out, "input")),
    ] {
        g.connect(PortRef::new(from.0, from.1), PortRef::new(to.0, to.1))
            .unwrap();
    }
    (g, sphere, render, out)
}

/// A solid's outline is blended over the pixel it crosses, whatever the size drawn at: along the
/// rim of a flat green sphere on blue there are pixels between the two, and one deep.
#[test]
fn a_solids_outline_is_blended_over_one_pixel() {
    for size in [64_usize, 256] {
        for lens in ["perspective", "orthographic", "fisheye"] {
            let (mut g, sphere, render, out) =
                sphere_seen(&[], &[("shading", "flat"), ("projection", lens)]);
            set_color(&mut g, sphere, "color", [0.0, 1.0, 0.0, 1.0]);
            set_color(&mut g, render, "background", [0.0, 0.0, 1.0, 1.0]);
            let pixels = rendered(&g, out, size as u32);
            let mut between = 0;
            for row in pixels.chunks(size) {
                let blended = |p: &&[u8; 4]| p[1] > 20 && p[1] < 235;
                between += row.iter().filter(blended).count();
                for p in row {
                    let sum = i32::from(p[1]) + i32::from(p[2]);
                    assert!(
                        (sum - 255).abs() <= 4,
                        "{lens} {size}: a blend of the two: {p:?}"
                    );
                }
            }
            let across = pixels[size * (size / 2)..][..size]
                .iter()
                .filter(|p| p[1] > 128)
                .count();
            // A ring as long as the sphere is round, and less than two pixels wide.
            assert!(
                between > across && between < across * 6,
                "{lens} {size}: {between} blended round a sphere {across} across"
            );
        }
    }
}

/// The floor has no far edge: going up the frame it turns into the background a little a row,
/// and into nothing where the background is transparent.
#[test]
fn the_floor_fades_into_the_background_before_its_far_edge() {
    const SIZE: usize = 256;
    for background in [[0.0, 0.0, 1.0, 1.0], [0.0; 4]] {
        let (mut g, _, render, out) = sphere_seen(
            &[("tilt", 0.1), ("distance", 8.0), ("targetX", 60.0)],
            &[("shading", "flat"), ("floor", "plain")],
        );
        set_color(&mut g, render, "background", background);
        let pixels = rendered(&g, out, SIZE as u32);
        let column: Vec<[u8; 4]> = (0..SIZE).map(|y| pixels[y * SIZE + SIZE / 2]).collect();
        assert!(
            column[0]
                .iter()
                .zip(column[SIZE - 1])
                .any(|(a, b)| a.abs_diff(b) > 80),
            "one end is the floor and the other is not: {:?} {:?}",
            column[0],
            column[SIZE - 1]
        );
        let step = column
            .windows(2)
            .flat_map(|two| (0..4).map(|c| two[0][c].abs_diff(two[1][c])))
            .max();
        assert!(
            step < Some(40),
            "no row is an edge: {step:?} on {background:?}"
        );
    }
}

/// [`sphere_seen`] under a Sky all of one blue, with the render's `Mask` in place of its picture
/// into the Output, as a gray.
fn mask_seen(
    numbers: &[(&'static str, f32)],
    options: &[(&'static str, &str)],
) -> (Graph, NodeId, NodeId) {
    let (mut g, _, render, out) = sphere_seen(numbers, options);
    let (sky, gray) = (add(&mut g, "checkerboard"), add(&mut g, "rgba"));
    for key in ["color1", "color2"] {
        set_color(&mut g, sky, key, [0.0, 0.0, 1.0, 1.0]);
    }
    for (from, to) in [
        ((sky, "output"), (render, "sky")),
        ((render, "mask"), (gray, "r")),
        ((gray, "output"), (out, "input")),
    ] {
        g.connect(PortRef::new(from.0, from.1), PortRef::new(to.0, to.1))
            .unwrap();
    }
    (g, render, out)
}

/// Under a Sky, where the picture is opaque all over, Mask is 1 on the solid, 0 on the sky and
/// between them on the pixel between them; and it is the opacity the picture has over nothing:
/// the floor and its fade, the glow, the outline and every lens with it.
#[test]
fn a_renders_mask_is_what_it_covers() {
    type Look = (
        &'static [(&'static str, &'static str)],
        Vec<(&'static str, f32)>,
    );
    const SIZE: usize = 128;
    let (glow, line) = (("glowAmount", 0.8), ("outline", 0.05));
    let far = [("tilt", 0.05), ("distance", 9.0)];
    let looks: [Look; 7] = [
        (&[("shading", "lit")], vec![]),
        (&[("shading", "lit"), ("floor", "plain")], far.to_vec()),
        (&[("shading", "normals"), ("floor", "plain")], far.to_vec()),
        (&[("shading", "flat")], vec![glow]),
        (&[("shading", "toon")], vec![line, glow]),
        (&[("projection", "fisheye")], vec![("lens", 0.5)]),
        (&[("projection", "orthographic")], vec![]),
    ];
    for (options, numbers) in looks {
        let (g, _, out) = mask_seen(&numbers, options);
        let mask = rendered(&g, out, SIZE as u32);
        let (mut g, _, render, out) = sphere_seen(&numbers, options);
        set_color(&mut g, render, "background", [0.0; 4]);
        let over_nothing = rendered(&g, out, SIZE as u32);
        for (i, (mask, over)) in mask.iter().zip(&over_nothing).enumerate() {
            let (x, y) = (i % SIZE, i / SIZE);
            assert!(
                mask[0].abs_diff(over[3]) <= 1,
                "{options:?} ({x}, {y}): {} and {}",
                mask[0],
                over[3]
            );
        }
        assert_eq!(red_at(&mask, SIZE, SIZE / 2, SIZE / 2), 255, "{options:?}");
    }

    let covered = |floor: &str| {
        let (g, _, out) = mask_seen(&[], &[("floor", floor)]);
        let mask = rendered(&g, out, SIZE as u32);
        let between = mask.iter().filter(|p| p[0] > 20 && p[0] < 235).count();
        let below = red_at(&mask, SIZE, 4, 4);
        (below, red_at(&mask, SIZE, 4, SIZE - 5), between)
    };
    let (below, above, between) = covered("none");
    assert_eq!((below, above), (0, 0), "no floor, so the sky");
    assert!(between > 40, "a smooth rim: {between}");
    let (below, above, _) = covered("plain");
    assert_eq!((below, above), (255, 0), "the floor and the sky");
}

/// A render laid over a picture by its Mask shows that picture round the solid, whatever is in the
/// Sky.
#[test]
fn a_render_is_keyed_over_a_picture_by_its_mask() {
    const SIZE: usize = 64;
    let (mut g, render, out) = mask_seen(&[], &[("shading", "flat")]);
    let sphere = g.source_of(PortRef::new(render, "solid")).unwrap().node;
    set_color(&mut g, sphere, "color", [0.0, 1.0, 0.0, 1.0]);
    let (behind, mix) = (swatch(&mut g, [1.0, 0.0, 0.0, 1.0]), add(&mut g, "mix"));
    for (from, to) in [
        ((behind, "output"), (mix, "a")),
        ((render, "output"), (mix, "b")),
        ((render, "mask"), (mix, "amount")),
        ((mix, "output"), (out, "input")),
    ] {
        g.connect(PortRef::new(from.0, from.1), PortRef::new(to.0, to.1))
            .unwrap();
    }
    let pixels = rendered(&g, out, SIZE as u32);
    assert_eq!(pixels[SIZE * SIZE / 2 + SIZE / 2], [0, 255, 0, 255]);
    assert_eq!(pixels[0], [255, 0, 0, 255], "the picture, and no sky");
}

/// With a picture in the Sky, its color is the light from all round: a white sphere's side away
/// from the light is red under a red sky.
#[test]
fn the_sky_colors_the_solids_under_it() {
    const SIZE: usize = 32;
    let (mut g, sphere, render, out) = sphere_seen(&[("light", 0.5), ("lightHeight", 0.0)], &[]);
    set_color(&mut g, sphere, "color", [1.0; 4]);
    let middle = |g: &Graph| rendered(g, out, SIZE as u32)[(SIZE / 2) * SIZE + SIZE / 2];
    let [r, green, ..] = middle(&g);
    assert!(r.abs_diff(green) < 4, "grey with no sky: {r} {green}");
    let sky = add(&mut g, "checkerboard");
    for key in ["color1", "color2"] {
        set_color(&mut g, sky, key, [1.0, 0.0, 0.0, 1.0]);
    }
    g.connect(PortRef::new(sky, "output"), PortRef::new(render, "sky"))
        .unwrap();
    let [r, green, ..] = middle(&g);
    assert!(
        r > green.saturating_add(60),
        "red under a red sky: {r} {green}"
    );
}

/// A scene and the same scene a fifth the size, seen from a fifth as far, are one picture: the
/// shade where a sphere meets the floor is as wide on either.
#[test]
fn a_small_solid_seen_close_is_shaded_as_a_large_one() {
    const SIZE: usize = 64;
    let seen = |scale: f32| {
        let (mut g, sphere, _, out) = sphere_seen(
            &[
                ("tilt", 0.05),
                ("distance", 5.0 * scale),
                ("floorHeight", -scale),
            ],
            &[("floor", "plain")],
        );
        set(&mut g, sphere, "radius", scale);
        rendered(&g, out, SIZE as u32)
    };
    let (large, small) = (seen(1.0), seen(0.2));
    // The sphere and the floor round its foot. Rows run from the bottom, and the
    // horizon above is not the scene's.
    let worst = (0..SIZE * 5 / 8)
        .flat_map(|y| (SIZE / 4..SIZE * 3 / 4).map(move |x| (x, y)))
        .map(|(x, y)| {
            (
                large[y * SIZE + x][1].abs_diff(small[y * SIZE + x][1]),
                x,
                y,
            )
        })
        .max()
        .unwrap();
    assert!(
        worst.0 < 16,
        "the two differ by {}, at {}, {}",
        worst.0,
        worst.1,
        worst.2
    );
}

// ----------------------------------------------------------------- a picture on a solid

/// How wide [`side_seen`] draws.
const SIDE_SIZE: usize = 64;

/// How a picture reaches the box in [`side_seen`].
enum Worn {
    /// Not at all: the picture itself, straight into the Output.
    Flat,
    /// Its Color.
    Color,
    /// A Texture after it, on this Projection.
    Texture(&'static str),
}

/// A box wearing a picture that is red to its right and green to its top, over the box's black,
/// seen square on from `orbit` and `tilt` with `set_up` applied to it: the four quarters of the
/// face, top left, top right, bottom left, bottom right, each whether it is red and green.
fn side_seen(
    worn: &Worn,
    orbit: f32,
    tilt: f32,
    set_up: &[(&'static str, f32)],
) -> [(bool, bool); 4] {
    let mut g = Graph::new();
    let world = add(&mut g, "worldcoordinates");
    let picture = add(&mut g, "rgba");
    for (from, to) in [("x", "r"), ("y", "g")] {
        g.connect(PortRef::new(world, from), PortRef::new(picture, to))
            .expect("a field into a channel");
    }
    if matches!(worn, Worn::Flat) {
        let out = shown(&mut g, picture, "output");
        return quarters(&rendered(&g, out, SIDE_SIZE as u32));
    }
    let shape = add(&mut g, "box");
    set_color(&mut g, shape, "color", [0.0, 0.0, 0.0, 1.0]);
    for (key, value) in set_up {
        set(&mut g, shape, key, *value);
    }
    let picture = PortRef::new(picture, "output");
    let solid = match worn {
        Worn::Flat | Worn::Color => {
            g.connect(picture, PortRef::new(shape, "color")).unwrap();
            shape
        }
        Worn::Texture(projection) => {
            let texture = add(&mut g, "surfacetexture");
            g.get_mut(texture)
                .unwrap()
                .options
                .insert("projection", (*projection).to_string());
            g.connect(PortRef::new(shape, "solid"), PortRef::new(texture, "input"))
                .unwrap();
            g.connect(picture, PortRef::new(texture, "picture"))
                .unwrap();
            texture
        }
    };
    let render = add(&mut g, "solidrender");
    let at = |key: &str| {
        set_up
            .iter()
            .find(|(k, _)| *k == key)
            .map_or(0.0, |(_, v)| *v)
    };
    for (key, value) in [
        ("orbit", orbit),
        ("tilt", tilt),
        ("distance", 5.0),
        ("targetX", at("x")),
        ("targetY", at("y")),
        ("targetZ", at("z")),
        ("fog", 0.0),
    ] {
        set(&mut g, render, key, value);
    }
    for (key, value) in [("shading", "flat"), ("floor", "none")] {
        g.get_mut(render)
            .unwrap()
            .options
            .insert(key, value.to_string());
    }
    g.connect(PortRef::new(solid, "solid"), PortRef::new(render, "solid"))
        .unwrap();
    let out = shown(&mut g, render, "output");
    quarters(&rendered(&g, out, SIDE_SIZE as u32))
}

/// The points either side of the middle of a frame [`SIDE_SIZE`] across, in the four quarters:
/// whether each is red and green.
fn quarters(pixels: &[[u8; 4]]) -> [(bool, bool); 4] {
    let (d, mid) = (SIDE_SIZE / 8, SIDE_SIZE / 2);
    [
        (mid - d, mid - d),
        (mid + d, mid - d),
        (mid - d, mid + d),
        (mid + d, mid + d),
    ]
    .map(|(x, y)| {
        let p = pixels[y * SIDE_SIZE + x];
        (p[0] > 12, p[1] > 12)
    })
}

/// No picture at all.
const BARE: [(bool, bool); 4] = [(false, false); 4];

/// The six sides of a box, by the Projection that covers each alone, and the camera that looks
/// at it.
const FACES: [(&str, f32, f32); 6] = [
    ("front", 0.0, 0.0),
    ("right", 0.25, 0.0),
    ("back", 0.5, 0.0),
    ("left", 0.75, 0.0),
    ("top", 0.0, 0.24),
    ("bottom", 0.0, -0.24),
];

/// **A picture is right way round on every side**, on a shape's Color and on a Texture's All
/// Sides, and each of a Texture's sides alone covers its own and no other.
#[test]
fn a_picture_is_right_way_round_on_every_side_of_a_box() {
    let upright = side_seen(&Worn::Flat, 0.0, 0.0, &[]);
    for (face, orbit, tilt) in FACES {
        for (name, worn) in [("Color", Worn::Color), ("Texture", Worn::Texture("all"))] {
            assert_eq!(
                side_seen(&worn, orbit, tilt, &[]),
                upright,
                "{name}, {face}"
            );
        }
        for (alone, _, _) in FACES {
            assert_eq!(
                side_seen(&Worn::Texture(alone), orbit, tilt, &[]),
                if alone == face { upright } else { BARE },
                "{alone} alone, seen from the {face}"
            );
        }
    }
}

/// **A picture on a shape's Color belongs to the shape**: moved by its X, Y and Z and turned
/// under its Transform, the box wears it the same way, where a Texture after it is a projector
/// the box moves through.
#[test]
fn a_picture_on_a_shapes_color_moves_and_turns_with_it() {
    let upright = side_seen(&Worn::Flat, 0.0, 0.0, &[]);
    let moved = [("x", 3.0), ("y", -2.0), ("z", 1.0)];
    assert_eq!(side_seen(&Worn::Color, 0.0, 0.0, &moved), upright);
    assert_ne!(
        side_seen(&Worn::Texture("all"), 0.0, 0.0, &moved),
        upright,
        "a Texture stays where it is"
    );
    // On its side, the picture's right is the screen's up or its down, and never its right.
    let rolled = side_seen(&Worn::Color, 0.0, 0.0, &[("tRoll", 0.25)]);
    assert!(
        rolled != upright && rolled != BARE,
        "the picture turned with the box: {rolled:?}"
    );
}

// ------------------------------------------------------ a profile as wide as its picture

/// A Text whose frame is `picture` white pixels, through each of `through`'s nodes by its
/// `input`, into `profile`, through a counted Repeat of two copies 9 apart where `repeated`,
/// and drawn flat and orthographic from the front with no floor: whether the solid is there at
/// each `x` of `at` along the middle row, for one program drawn with each picture in turn.
fn profile_at(
    profile: &'static str,
    through: &[&'static str],
    repeated: bool,
    pictures: &[(u32, u32)],
    at: &[f32],
) -> Vec<Vec<bool>> {
    const SIZE: usize = 128;
    let mut g = Graph::new();
    let text = add(&mut g, "text");
    let mut picture = PortRef::new(text, "output");
    for slug in through {
        let node = add(&mut g, slug);
        g.connect(picture, PortRef::new(node, "input")).unwrap();
        picture = PortRef::new(node, g.get(node).unwrap().outputs[0].key);
    }
    let shape = add(&mut g, profile);
    g.connect(picture, PortRef::new(shape, "profile")).unwrap();
    let mut solid = shape;
    if repeated {
        solid = add(&mut g, "repeatgrid");
        g.get_mut(solid)
            .unwrap()
            .options
            .insert("extent", "counted".to_string());
        for (key, value) in [
            ("spacingX", 9.0),
            ("countX", 2.0),
            ("countY", 1.0),
            ("countZ", 1.0),
        ] {
            set(&mut g, solid, key, value);
        }
        g.connect(PortRef::new(shape, "solid"), PortRef::new(solid, "input"))
            .unwrap();
    }
    let render = add(&mut g, "solidrender");
    let out = add(&mut g, "output");
    // A distance of 8 through a lens of 1.6 is a view five units each side of the middle.
    for (key, value) in [
        ("orbit", 0.0),
        ("tilt", 0.0),
        ("distance", 8.0),
        ("lens", 1.6),
        ("targetX", 0.0),
        ("targetY", 0.0),
        ("targetZ", 0.0),
        ("fog", 0.0),
    ] {
        set(&mut g, render, key, value);
    }
    set_color(&mut g, shape, "color", [1.0, 0.0, 0.0, 1.0]);
    set_color(&mut g, render, "background", [0.0, 0.0, 1.0, 1.0]);
    for (key, value) in [
        ("shading", "flat"),
        ("floor", "none"),
        ("projection", "orthographic"),
    ] {
        g.get_mut(render)
            .unwrap()
            .options
            .insert(key, value.to_string());
    }
    g.connect(PortRef::new(solid, "solid"), PortRef::new(render, "solid"))
        .unwrap();
    g.connect(PortRef::new(render, "output"), PortRef::new(out, "input"))
        .unwrap();

    let shader = module_of(&g, out);
    let values = resolve(&g, &shader, &|_| 0.0);
    let gpu = gpu::gpu();
    let mut renderer = Renderer::new(gpu.clone()).expect("renderer");
    let side = SIZE as u32;
    let outputs =
        |send: bool, mode| vec![job(out, (side, side), &shader, send, mode, values.clone())];
    link_all(&mut renderer, &outputs);
    pictures
        .iter()
        .map(|(w, h)| {
            renderer.draw(&FrameJob {
                sources: vec![SourceJob::new(
                    PortRef::new(text, "ink"),
                    Arc::new(nodes::Frame::solid(*w, *h, [255; 4])),
                )],
                ..tick(0.0, outputs(false, DRAW))
            });
            drain(&gpu);
            let pixels = rgba_of(&gpu, &renderer.texture_of(out).expect("drawn"));
            at.iter()
                .map(|x| {
                    let [r, _, b, _] = pixel_at(&pixels, SIZE, x / 5.0, 0.0);
                    assert!(r.abs_diff(b) > 200, "one or the other at {x}: {r} {b}");
                    r > b
                })
                .collect()
        })
        .collect()
}

/// An Extrude is as wide as its picture: a wide one is not cut at 16:9 and a square one gains
/// nothing beside it, each drawn by the one program.
#[test]
fn an_extrude_is_as_wide_as_its_picture() {
    let at = [0.0, 0.9, 1.5, 1.7, 1.9, 3.0, 3.9, 4.2];
    assert_eq!(
        profile_at(
            "extrude",
            &[],
            false,
            &[(1024, 256), (1024, 1024), (1280, 720)],
            &at
        ),
        [
            [true, true, true, true, true, true, true, false],
            [true, true, false, false, false, false, false, false],
            [true, true, true, true, false, false, false, false],
        ]
    );
}

/// The picture's shape is read through the nodes that leave its frame in place.
#[test]
fn an_extrude_of_a_blurred_picture_is_as_wide_as_the_picture() {
    assert_eq!(
        profile_at(
            "extrude",
            &["blur", "invert", "invert"],
            false,
            &[(1024, 256), (1024, 1024)],
            &[0.0, 1.5, 3.0, 4.2]
        ),
        [[true, true, true, false], [true, false, false, false]]
    );
}

/// Streaks leaves its picture's frame in place as the other multi-tap effects do.
#[test]
fn an_extrude_of_a_streaked_picture_is_as_wide_as_the_picture() {
    assert_eq!(
        profile_at(
            "extrude",
            &["streaks"],
            false,
            &[(1024, 256), (1024, 1024)],
            &[0.0, 1.5, 3.0, 4.2]
        ),
        [[true, true, true, false], [true, false, false, false]]
    );
}

/// A counted Repeat's copies are listed by the Extrude's bounds, which hold all of a wide
/// picture: each copy, 4.5 either side of the middle, reaches 4 toward it.
#[test]
fn a_repeated_extrude_keeps_the_whole_of_a_wide_picture() {
    assert_eq!(
        profile_at(
            "extrude",
            &["blur"],
            true,
            &[(1024, 256)],
            &[0.0, 0.7, 1.5, 3.0, 4.5, -1.5]
        ),
        [[false, true, true, true, true, true]]
    );
}

/// A Revolve turns the whole of its picture's right half.
#[test]
fn a_revolve_is_as_wide_as_its_picture() {
    assert_eq!(
        profile_at(
            "revolve",
            &[],
            false,
            &[(1024, 256), (1024, 1024)],
            &[0.0, 1.5, 3.0, 4.2]
        ),
        [[true, true, true, false], [true, false, false, false]]
    );
    assert_eq!(
        profile_at("revolve", &[], true, &[(1024, 256)], &[0.0, 0.7, 1.5, 3.0]),
        [[false, true, true, true]]
    );
}

// ---------------------------------------------------------------- solids where they belong

/// The side of [`solid_drawn`]'s picture, in pixels.
const SOLID_SIDE: usize = 160;

/// `solid` drawn red on blue with no floor, square, orthographic and from the front, five units
/// each side of the middle, `render`'s controls and options set over those.
fn solid_drawn(
    g: &mut Graph,
    solid: NodeId,
    controls: &[(&'static str, f32)],
    options: &[(&'static str, &str)],
) -> Vec<[u8; 4]> {
    let render = add(g, "solidrender");
    drawn_by(g, solid, render, controls, options)
}

/// [`solid_drawn`] by a Render 3D already in the graph.
fn drawn_by(
    g: &mut Graph,
    solid: NodeId,
    render: NodeId,
    controls: &[(&'static str, f32)],
    options: &[(&'static str, &str)],
) -> Vec<[u8; 4]> {
    let out = add(g, "output");
    for (key, value) in [
        ("orbit", 0.0),
        ("tilt", 0.0),
        ("distance", 8.0),
        ("lens", 1.6),
        ("targetX", 0.0),
        ("targetY", 0.0),
        ("targetZ", 0.0),
        ("fog", 0.0),
    ]
    .iter()
    .chain(controls)
    {
        set(g, render, key, *value);
    }
    set_color(g, render, "background", [0.0, 0.0, 1.0, 1.0]);
    for (key, value) in [
        ("shading", "flat"),
        ("floor", "none"),
        ("projection", "orthographic"),
    ]
    .iter()
    .chain(options)
    {
        g.get_mut(render)
            .unwrap()
            .options
            .insert(key, (*value).to_string());
    }
    g.connect(PortRef::new(solid, "solid"), PortRef::new(render, "solid"))
        .unwrap();
    g.connect(PortRef::new(render, "output"), PortRef::new(out, "input"))
        .unwrap();
    let shader = module_of(g, out);
    let values = resolve(g, &shader, &|_| 0.0);
    let gpu = gpu::gpu();
    let mut renderer = Renderer::new(gpu.clone()).expect("renderer");
    let side = SOLID_SIDE as u32;
    let outputs =
        |send: bool, mode| vec![job(out, (side, side), &shader, send, mode, values.clone())];
    link_all(&mut renderer, &outputs);
    renderer.draw(&tick(0.0, outputs(false, DRAW)));
    drain(&gpu);
    rgba_of(&gpu, &renderer.texture_of(out).expect("drawn"))
}

/// Whether [`solid_drawn`]'s picture has the solid at `x`, `y`, in units.
fn stands_at(pixels: &[[u8; 4]], x: f32, y: f32) -> bool {
    let [r, _, b, _] = pixel_at(pixels, SOLID_SIDE, x / 5.0, y / 5.0);
    assert!(r.abs_diff(b) > 200, "one or the other at {x}, {y}: {r} {b}");
    r > b
}

/// A shape in red.
fn red(g: &mut Graph, slug: &str, controls: &[(&'static str, f32)]) -> NodeId {
    let shape = add(g, slug);
    set_color(g, shape, "color", [1.0, 0.0, 0.0, 1.0]);
    for (key, value) in controls {
        set(g, shape, key, *value);
    }
    shape
}

/// Every copy of a counted Repeat stands in its own cell, and none past the ends of a row: a
/// GPU that puts 7.0 / 7.0 just under 1 drew a row's first copy after the last of the row before.
#[test]
fn a_counted_repeat_lays_every_copy_in_its_own_cell() {
    for count in [3_u8, 5, 6, 7] {
        let mut g = Graph::new();
        let ball = red(&mut g, "sphere", &[("radius", 0.3)]);
        let repeat = add(&mut g, "repeatgrid");
        g.get_mut(repeat)
            .unwrap()
            .options
            .insert("extent", "counted".to_string());
        let count = f32::from(count);
        for (key, value) in [
            ("spacingX", 1.0),
            ("spacingY", 1.0),
            ("countX", count),
            ("countY", count),
            ("countZ", 1.0),
        ] {
            set(&mut g, repeat, key, value);
        }
        g.connect(PortRef::new(ball, "solid"), PortRef::new(repeat, "input"))
            .unwrap();
        let pixels = solid_drawn(&mut g, repeat, &[], &[]);
        let end = (count - 1.0) * 0.5;
        // One cell more on every side, which is empty.
        for row in -1..=count as i32 {
            for column in -1..=count as i32 {
                let (x, y) = (column as f32 - end, row as f32 - end);
                let inside = x.abs() <= end && y.abs() <= end;
                assert_eq!(
                    stands_at(&pixels, x, y),
                    inside,
                    "{count} a row: column {column} of row {row}"
                );
            }
        }
    }
}

/// An Amount below zero ripples a solid the other way: it divided the distance by nothing or
/// less, and the whole picture went black.
#[test]
fn a_displace_by_less_than_nothing_draws_its_solid() {
    let mut g = Graph::new();
    let ball = red(&mut g, "sphere", &[("radius", 2.0)]);
    let displace = add(&mut g, "displace");
    set(&mut g, displace, "amount", -0.3);
    g.connect(PortRef::new(ball, "solid"), PortRef::new(displace, "input"))
        .unwrap();
    let pixels = solid_drawn(&mut g, displace, &[], &[]);
    assert!(stands_at(&pixels, 0.0, 0.0) && stands_at(&pixels, 1.2, -1.2));
    for (x, y) in [(3.0, 0.0), (0.0, -3.0), (4.5, 4.5)] {
        assert!(!stands_at(&pixels, x, y), "nothing at {x}, {y}");
    }
}

/// A Bend is an arc of radius one over Curvature toward Y, as thick at its ends as in the
/// middle, with nothing loose beside it, alone and held by its box in a repeat.
#[test]
fn a_bend_is_an_arc_toward_y() {
    for (curvature, repeated) in [(0.5, false), (1.5, false), (1.5, true), (-0.5, true)] {
        let mut g = Graph::new();
        // Rounded edges would thin its ends.
        let bar = red(
            &mut g,
            "box",
            &[
                ("width", 4.0),
                ("height", 0.4),
                ("depth", 0.6),
                ("rounding", 0.0),
            ],
        );
        let mut solid = add(&mut g, "bend");
        set(&mut g, solid, "curvature", curvature);
        g.connect(PortRef::new(bar, "solid"), PortRef::new(solid, "input"))
            .unwrap();
        if repeated {
            let repeat = add(&mut g, "repeatgrid");
            g.get_mut(repeat)
                .unwrap()
                .options
                .insert("extent", "counted".to_string());
            for key in ["countX", "countY", "countZ"] {
                set(&mut g, repeat, key, 1.0);
            }
            g.connect(PortRef::new(solid, "solid"), PortRef::new(repeat, "input"))
                .unwrap();
            solid = repeat;
        }
        let pixels = solid_drawn(&mut g, solid, &[], &[]);
        let radius = 1.0 / curvature;
        let side = SOLID_SIDE as f32;
        let (mut on, mut off) = (0, 0);
        for (at, [r, _, b, _]) in pixels.iter().enumerate() {
            let unit = |i: usize| ((i as f32 + 0.5) / side * 2.0 - 1.0) * 5.0;
            let (x, y) = (unit(at % SOLID_SIDE), unit(at / SOLID_SIDE));
            // How far along the bar the pixel is, and how far off its middle line.
            let way = (radius - y) * radius.signum();
            let along = x.atan2(way).abs() * radius.abs();
            let across = (x.hypot(way) - radius.abs()).abs();
            // A pixel and a half to spare each side of an edge.
            if along < 1.9 && across < 0.1 {
                assert!(r > b, "the bar bent by {curvature} is missing at {x}, {y}");
                on += 1;
            } else if along > 2.1 || across > 0.3 {
                assert!(b > r, "a piece bent by {curvature} is loose at {x}, {y}");
                off += 1;
            }
        }
        assert!(on > 100 && off > 1000, "{on} on and {off} off");
    }
}

/// A box whose end is beside the seam of a Wrap, seen across the seam, has its near face: the
/// distance knew only the seam's own end of the row, and a ray stepped through into the box.
#[test]
fn a_wrap_is_met_across_its_seam() {
    let mut g = Graph::new();
    // Radius 3 has its seam at -X, 3π along the row.
    let block = red(
        &mut g,
        "box",
        &[("x", -8.6), ("width", 1.0), ("height", 1.0), ("depth", 1.0)],
    );
    let wrap = add(&mut g, "wrap");
    set(&mut g, wrap, "radius", 3.0);
    g.connect(PortRef::new(block, "solid"), PortRef::new(wrap, "input"))
        .unwrap();
    let pixels = solid_drawn(&mut g, wrap, &[], &[("shading", "normals")]);
    let near = pixel_at(&pixels, SOLID_SIDE, -0.58, 0.0);
    assert!(
        near[2] > 200,
        "the face toward the camera is drawn, not the inside of the far one: {near:?}"
    );
}

/// A five-sided slab, its edge softened a little, at `steepness`, drawn by the normals of its
/// surface in `steps`.
fn slab_drawn(
    steepness: f32,
    steps: &str,
    [depth, scale]: [f32; 2],
    camera: &[(&'static str, f32)],
    projection: &str,
) -> Vec<[u8; 4]> {
    let mut g = Graph::new();
    let shape = add(&mut g, "polygon");
    set(&mut g, shape, "softness", 0.02);
    let extrude = add(&mut g, "extrude");
    for (key, value) in [("steepness", steepness), ("depth", depth), ("scale", scale)] {
        set(&mut g, extrude, key, value);
    }
    g.connect(
        PortRef::new(shape, "color"),
        PortRef::new(extrude, "profile"),
    )
    .unwrap();
    solid_drawn(
        &mut g,
        extrude,
        camera,
        &[
            ("shading", "normals"),
            ("steps", steps),
            ("projection", projection),
        ],
    )
}

/// The share of two pictures' pixels that differ, in percent.
fn unlike(a: &[[u8; 4]], b: &[[u8; 4]]) -> f32 {
    let off = a
        .iter()
        .zip(b)
        .filter(|(a, b)| a[0].abs_diff(b[0]) > 40)
        .count();
    off as f32 / a.len() as f32 * 100.0
}

/// A profile steeper than its Steepness lets a ray step through the surface, and the ray is put
/// back on it: the sides are what a Steepness high enough to stop short of them draws.
#[test]
fn a_ray_that_lands_inside_is_put_back_on_the_surface() {
    let drawn = |steepness: f32| {
        let camera = [("orbit", 0.12), ("tilt", 0.08)];
        slab_drawn(steepness, "512", [2.0, 3.0], &camera, "orthographic")
    };
    let share = unlike(&drawn(5.0), &drawn(60.0));
    // The outline alone may differ, by a pixel. Left inside, a quarter of the slab does.
    assert!(share < 1.0, "{share:.2}% of pixels differ");
}

/// Beside an Extrude's picture the distance is one small number everywhere, where a ray runs out
/// of steps near nothing: a sheet hung there, and more steps drew the slab alone.
#[test]
fn nothing_hangs_in_the_air_beside_an_extrude() {
    let drawn = |steps: &str| {
        let camera = [("orbit", 0.1), ("tilt", 0.09), ("distance", 5.0)];
        slab_drawn(100.0, steps, [0.6, 1.6], &camera, "perspective")
    };
    let share = unlike(&drawn("128"), &drawn("512"));
    assert!(share < 0.5, "{share:.2}% of pixels differ");
}

/// `solid` through a node `slug` with `controls`.
fn worked(g: &mut Graph, solid: NodeId, slug: &str, controls: &[(&'static str, f32)]) -> NodeId {
    let node = add(g, slug);
    for (key, value) in controls {
        set(g, node, key, *value);
    }
    g.connect(PortRef::new(solid, "solid"), PortRef::new(node, "input"))
        .unwrap();
    node
}

/// Round rounds a solid with flat faces: a corner moves out by Radius and no further, where
/// moving each face out by as much carries it on to a sharp point.
#[test]
fn a_round_rounds_the_corners_of_flat_faced_solids() {
    // A corner of each that stands in the plane of the picture.
    for (slug, corner) in [
        ("octahedron", [0.0, 1.0]),
        ("dodecahedron", [0.356_822, 0.934_172]),
        ("icosahedron", [0.850_651, 0.525_731]),
    ] {
        let mut g = Graph::new();
        let shape = red(&mut g, slug, &[("size", 1.2)]);
        let round = worked(&mut g, shape, "inflate", &[("radius", 1.0)]);
        let pixels = solid_drawn(&mut g, round, &[], &[]);
        let at = |far: f32| stands_at(&pixels, corner[0] * far, corner[1] * far);
        assert!(at(2.1), "{slug}: the corner is Radius out");
        assert!(!at(2.33), "{slug}: and no further");
    }
}

/// A ceiling seen through a glow has no specks: its slope, straight down but for rounding, makes no
/// light less than nothing, which has no power and drew black.
#[test]
fn a_ceiling_has_no_specks() {
    let mut g = Graph::new();
    let size = [("y", 1.4), ("width", 4.6), ("height", 0.1), ("depth", 40.0)];
    let ceiling = add(&mut g, "box");
    for (key, value) in size {
        set(&mut g, ceiling, key, value);
    }
    let twisted = worked(&mut g, ceiling, "twist", &[("rate", 0.012)]);
    let camera = [
        ("fromX", 0.0),
        ("fromY", -0.3),
        ("fromZ", 0.0),
        ("targetY", 0.8),
        ("targetZ", -2.0),
        ("lens", 0.8),
        ("glowAmount", 1.0),
        ("glowReach", 2.0),
    ];
    let look = [
        ("shading", "lit"),
        ("projection", "perspective"),
        ("camera", "lookat"),
    ];
    let pixels = solid_drawn(&mut g, twisted, &camera, &look);
    let specks = pixels.iter().filter(|p| p[..3] == [0, 0, 0]).count();
    assert_eq!(specks, 0, "black pixels");
}

/// Two rings of copies joined by a Union with a little Smooth are lit as by one with none. Away from
/// its copies a ring says only that it is far, and a blend with that lost the other ring's distance:
/// a shadow ray took it for a wall.
#[test]
fn copies_joined_smoothly_are_not_in_their_own_shade() {
    let drawn = |smooth: f32| {
        let mut g = Graph::new();
        let rings = [(1.05, 0.0), (0.5, 0.3)].map(|(radius, y)| {
            let petal = red(
                &mut g,
                "ellipsoid",
                &[("rx", 0.38), ("ry", 0.05), ("rz", 0.6)],
            );
            let ring = [("copies", 8.0), ("radius", radius), ("copyY", y)];
            worked(&mut g, petal, "repeataround", &ring)
        });
        let union = add(&mut g, "union");
        set(&mut g, union, "smooth", smooth);
        for (ring, key) in rings.into_iter().zip(["a", "b"]) {
            g.connect(PortRef::new(ring, "solid"), PortRef::new(union, key))
                .unwrap();
        }
        let camera = [("tilt", 0.15), ("distance", 5.0), ("lightHeight", 0.17)];
        let look = [("shading", "lit"), ("shadows", "soft")];
        solid_drawn(&mut g, union, &camera, &look)
    };
    let share = unlike(&drawn(0.01), &drawn(0.0));
    assert!(share < 0.5, "{share:.2}% of pixels differ");
}

/// A ring of posts, twisted, is the same however many steps a ray may take, with nothing in the air
/// round it. A Twist shrinks a distance the further it is read from its axis, so a ray that ran out
/// of steps in empty space took a small number for a surface.
#[test]
fn a_twisted_ring_leaves_nothing_in_the_air() {
    for rate in [0.2, 0.5, 1.0] {
        let drawn = |steps: &str, step: f32| {
            let mut g = Graph::new();
            let post = red(&mut g, "capsule", &[("radius", 0.12), ("length", 4.0)]);
            let ring = [("copies", 12.0), ("radius", 1.6)];
            let ring = worked(&mut g, post, "repeataround", &ring);
            let twisted = worked(&mut g, ring, "twist", &[("rate", rate)]);
            let camera = [("tilt", 0.07), ("distance", 8.0), ("step", step)];
            let look = [("projection", "perspective"), ("steps", steps)];
            solid_drawn(&mut g, twisted, &camera, &look)
        };
        let pixels = drawn("128", 0.9);
        // The posts stand within 1.72 of the axis, and the camera 8 off: nothing of them is drawn
        // in the outer fifth of the picture on either side.
        let astray = (pixels.iter().enumerate())
            .filter(|(i, p)| {
                (i % SOLID_SIDE).min(SOLID_SIDE - 1 - i % SOLID_SIDE) < 32 && p[0] > p[2]
            })
            .count();
        assert_eq!(astray, 0, "Rate {rate}: pixels in the air");
        let share = unlike(&pixels, &drawn("512", 0.4));
        assert!(share < 2.0, "Rate {rate}: {share:.2}% of pixels differ");
    }
}

/// A case by name, with a direction and the values that set it.
type Axis = (&'static str, [f32; 3], &'static [(&'static str, f32)]);

/// A ring round X or Z is the ring round Y turned over, for a copy longer one way than another.
#[test]
fn a_ring_round_any_axis_draws_its_copies_whole() {
    let axes: [Axis; 2] = [
        ("x", [2.4, 0.3, 0.3], &[("roll", -0.25)]),
        ("z", [0.3, 0.3, 2.4], &[("pitch", 0.25)]),
    ];
    for (axis, size, over) in axes {
        let drawn = |axis: &str, size: [f32; 3], over: &[(&'static str, f32)]| {
            let mut g = Graph::new();
            let size = [("width", size[0]), ("height", size[1]), ("depth", size[2])];
            let bar = red(&mut g, "box", &size);
            let ring = [("copies", 6.0), ("radius", 1.4), ("copyScaleY", 1.3)];
            let ring = worked(&mut g, bar, "repeataround", &ring);
            (g.get_mut(ring).unwrap().options).insert("axis", axis.to_string());
            let placed = worked(&mut g, ring, "place", over);
            // A field for the Spread, 2 all over and held at 1, so the copies cannot be listed and each
            // point finds its own.
            let noise = add(&mut g, "perlin");
            set(&mut g, noise, "contrast", 0.0);
            let more = add(&mut g, "add");
            set(&mut g, more, "b", 1.5);
            g.connect(PortRef::new(noise, "value"), PortRef::new(more, "a"))
                .unwrap();
            g.connect(PortRef::new(more, "output"), PortRef::new(ring, "spread"))
                .unwrap();
            solid_drawn(&mut g, placed, &[("orbit", 0.09), ("tilt", 0.06)], &[])
        };
        let share = unlike(&drawn(axis, size, &[]), &drawn("y", [0.3, 2.4, 0.3], over));
        assert!(share < 1.0, "{axis}: {share:.2}% of pixels differ");
    }
}

/// A mirror ball holds the whole Sky in a few pixels, and draws a Sky of lines finer than those as what
/// they come to together: one line or the next, a pixel each, sparkles as anything moves.
#[test]
fn a_ball_does_not_sparkle_under_a_fine_sky() {
    let mut g = Graph::new();
    let ball = red(&mut g, "sphere", &[("radius", 1.5)]);
    let render = add(&mut g, "solidrender");
    let sky = add(&mut g, "stripes");
    set(&mut g, sky, "frequency", 60.0);
    set_color(&mut g, sky, "color1", [0.0, 0.0, 0.0, 1.0]);
    set_color(&mut g, sky, "color2", [1.0; 4]);
    g.connect(PortRef::new(sky, "output"), PortRef::new(render, "sky"))
        .unwrap();
    let look = [("shading", "lit"), ("reflections", "one")];
    let pixels = drawn_by(&mut g, ball, render, &[("reflectivity", 1.0)], &look);
    let side = SOLID_SIDE as i32;
    // The middle of the ball, away from the rim, and green, which it has none of its own of.
    let middle: Vec<u8> = (0..side * side)
        .filter(|i| (i % side - side / 2).pow(2) + (i / side - side / 2).pow(2) < 400)
        .map(|i| pixels[i as usize][1])
        .collect();
    let stark = middle.iter().filter(|g| !(30..=225).contains(*g)).count();
    let share = stark as f32 / middle.len() as f32 * 100.0;
    assert!(
        share < 10.0,
        "{share:.0}% of the ball is one line or the next"
    );
}

/// At its rim a mirror looks like what is behind it. A shiny floor behind it was matt in the mirror, and
/// drew a dark line round it in dashes.
#[test]
fn a_mirror_has_no_dark_rim() {
    let drawn = |ball: bool| {
        let mut g = Graph::new();
        let radius = if ball { 1.5 } else { 0.01 };
        let ball = add(&mut g, "sphere");
        set(&mut g, ball, "radius", radius);
        set(&mut g, ball, "y", 0.5);
        let render = add(&mut g, "solidrender");
        let sky = add(&mut g, "lineargradient");
        for end in ["startColor", "endColor"] {
            set_color(&mut g, sky, end, [1.0, 0.85, 0.66, 1.0]);
        }
        g.connect(PortRef::new(sky, "output"), PortRef::new(render, "sky"))
            .unwrap();
        let camera = [
            ("tilt", 0.07),
            ("reflectivity", 0.75),
            ("floorHeight", -1.0),
        ];
        let look = [
            ("shading", "lit"),
            ("reflections", "one"),
            ("floor", "plain"),
            ("projection", "perspective"),
            ("shadows", "none"),
        ];
        drawn_by(&mut g, ball, render, &camera, &look)
    };
    let (with, without) = (drawn(true), drawn(false));
    // Above the middle, where what is behind the ball is the floor far off.
    let dark = (with.iter().zip(&without))
        .skip(SOLID_SIDE * SOLID_SIDE * 6 / 10)
        .filter(|(a, b)| f32::from(a[0]) < 0.75 * f32::from(b[0]))
        .count();
    // Where the floor was matt in the mirror there were 18.
    assert!(dark < 8, "{dark} dark pixels");
}

/// The light's Color and Power fall on what faces it, in Lit, in Toon and in a mirror, and the shade
/// keeps its own.
#[test]
fn the_light_has_a_color_and_a_power() {
    const WHITE: [f32; 4] = [1.0; 4];
    const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
    // A white ball lit from the right, its lit side and its shaded one.
    let sides = |shading: &str, color: [f32; 4], power: f32| {
        let mut g = Graph::new();
        let ball = add(&mut g, "sphere");
        set(&mut g, ball, "radius", 2.0);
        set_color(&mut g, ball, "color", [0.5, 0.5, 0.5, 1.0]);
        let render = add(&mut g, "solidrender");
        set_color(&mut g, render, "lightColor", color);
        let camera = [("light", 0.25), ("lightHeight", 0.0), ("lightPower", power)];
        let look = [("shading", shading), ("shadows", "none")];
        let pixels = drawn_by(&mut g, ball, render, &camera, &look);
        [0.25, -0.25].map(|x| pixel_at(&pixels, SOLID_SIDE, x, 0.0))
    };
    for shading in ["lit", "toon"] {
        let [white, shade] = sides(shading, WHITE, 1.0);
        assert!(white[0].abs_diff(white[2]) < 3, "{shading}: {white:?}");
        let [red, red_shade] = sides(shading, RED, 1.0);
        assert!(
            red[0].abs_diff(white[0]) < 3,
            "{shading}: {red:?} {white:?}"
        );
        assert!(red[2] + 40 < white[2], "{shading}: {red:?} {white:?}");
        assert_eq!(red_shade, shade, "{shading}: the shade is not the light's");
        let [strong, _] = sides(shading, WHITE, 2.0);
        assert!(strong[0] > white[0] + 20, "{shading}: {strong:?} {white:?}");
        let [out, _] = sides(shading, WHITE, 0.0);
        assert!(out[0] + 40 < white[0], "{shading}: {out:?} {white:?}");
    }
}

/// The second light is off until it is turned on, shines from its own side, goes round with the
/// camera when it follows it, and is stopped by what stands in its way when its Shadows are soft.
#[test]
fn the_second_light_shines_from_its_own_side() {
    // A grey ball with the first light on its right, seen from `orbit`: its left and right.
    let sides = |orbit: f32, options: &[(&'static str, &str)]| {
        let mut g = Graph::new();
        let ball = add(&mut g, "sphere");
        set(&mut g, ball, "radius", 2.0);
        set_color(&mut g, ball, "color", [0.5, 0.5, 0.5, 1.0]);
        let render = add(&mut g, "solidrender");
        set_color(&mut g, render, "light2Color", [1.0, 0.0, 0.0, 1.0]);
        let controls = [
            ("orbit", orbit),
            ("light", 0.25),
            ("lightHeight", 0.0),
            ("light2", -0.25),
            ("light2Height", 0.0),
        ];
        let options: Vec<_> = [("shading", "lit"), ("shadows", "none")]
            .into_iter()
            .chain(options.iter().copied())
            .collect();
        let pixels = drawn_by(&mut g, ball, render, &controls, &options);
        [-0.25, 0.25].map(|x| pixel_at(&pixels, SOLID_SIDE, x, 0.0))
    };
    let red = |p: [u8; 4]| i32::from(p[0]) - i32::from(p[1]);
    let on = ("secondLight", "on");
    for shading in ["lit", "toon"] {
        let look = ("shading", shading);
        let [left, _] = sides(0.0, &[look, ("secondLight", "off")]);
        assert!(red(left).abs() < 4, "{shading}, off: {left:?}");
        let [left, right] = sides(0.0, &[look, on]);
        assert!(red(left) > 40, "{shading}: its side is red: {left:?}");
        assert!(red(right).abs() < 4, "{shading}: not the other: {right:?}");
    }
    // From behind, left and right change places for a light that stays, and not for one that follows.
    let [left, right] = sides(0.5, &[on, ("light2Follows", "scene")]);
    assert!(red(left) < 4 && red(right) > 40, "{left:?} {right:?}");
    let [left, right] = sides(0.5, &[on, ("light2Follows", "camera")]);
    assert!(red(left) > 40 && red(right) < 4, "{left:?} {right:?}");
}

/// Either light's shadow is its own: with a wall on one side, that side's light alone is stopped.
#[test]
fn each_light_has_its_own_shadow() {
    let ball = |first: &str, second: &str| {
        let mut g = Graph::new();
        let ball = add(&mut g, "sphere");
        set_color(&mut g, ball, "color", [0.5, 0.5, 0.5, 1.0]);
        // A wall to the left, out of the picture's middle and between the ball and the second light.
        let wall = add(&mut g, "box");
        for (key, value) in [("x", -2.5), ("width", 0.2), ("height", 4.0), ("depth", 4.0)] {
            set(&mut g, wall, key, value);
        }
        g.connect(PortRef::new(ball, "solid"), PortRef::new(wall, "onto"))
            .unwrap();
        let render = add(&mut g, "solidrender");
        let controls = [
            ("light", 0.25),
            ("lightHeight", 0.0),
            ("light2", -0.25),
            ("light2Height", 0.0),
        ];
        let options = [
            ("shading", "lit"),
            ("secondLight", "on"),
            ("shadows", first),
            ("light2Shadows", second),
        ];
        let pixels = drawn_by(&mut g, wall, render, &controls, &options);
        [-0.1, 0.1].map(|x| i32::from(pixel_at(&pixels, SOLID_SIDE, x, 0.0)[1]))
    };
    let [left, right] = ball("none", "none");
    for first in ["none", "soft"] {
        let [shaded, lit] = ball(first, "soft");
        assert!(shaded + 25 < left, "{first}: {shaded} {left}");
        assert!((lit - right).abs() < 3, "{first}: {lit} {right}");
    }
    let [open, lit] = ball("soft", "none");
    assert!((open - left).abs() < 3 && (lit - right).abs() < 3);
}

/// A wall facing the camera with `solids` in front of it, balls as x, z and radius, lit by the second
/// light alone: a red one of Power 4, standing at `light` where it is a Point.
fn wall_by_a_point(
    solids: &[[f32; 3]],
    light: [f32; 2],
    controls: &[(&'static str, f32)],
    options: &[(&'static str, &str)],
) -> Vec<[u8; 4]> {
    let mut g = Graph::new();
    let mut last = add(&mut g, "box");
    for (key, value) in [("width", 8.0), ("height", 8.0), ("depth", 0.2)] {
        set(&mut g, last, key, value);
    }
    set_color(&mut g, last, "color", [0.5, 0.5, 0.5, 1.0]);
    for [x, z, radius] in solids {
        let ball = add(&mut g, "sphere");
        for (key, value) in [("x", *x), ("z", *z), ("radius", *radius)] {
            set(&mut g, ball, key, value);
        }
        set_color(&mut g, ball, "color", [0.5, 0.5, 0.5, 1.0]);
        g.connect(PortRef::new(last, "solid"), PortRef::new(ball, "onto"))
            .unwrap();
        last = ball;
    }
    let render = add(&mut g, "solidrender");
    set_color(&mut g, render, "lightColor", [0.0, 1.0, 0.0, 1.0]);
    set_color(&mut g, render, "light2Color", [1.0, 0.0, 0.0, 1.0]);
    let controls: Vec<_> = [
        ("lightPower", 0.0),
        ("light2Power", 4.0),
        ("light2X", light[0]),
        ("light2Y", 0.0),
        ("light2Z", light[1]),
    ]
    .into_iter()
    .chain(controls.iter().copied())
    .collect();
    let options: Vec<_> = [
        ("shading", "lit"),
        ("shadows", "none"),
        ("secondLight", "on"),
        ("light2Kind", "point"),
    ]
    .into_iter()
    .chain(options.iter().copied())
    .collect();
    drawn_by(&mut g, last, render, &controls, &options)
}

/// The red and the green of [`wall_by_a_point`]'s picture at `x` in the scene, seen from the front.
fn red_green(pixels: &[[u8; 4]], x: f32) -> [i32; 2] {
    let [r, g, ..] = pixel_at(pixels, SOLID_SIDE, x / 5.0, 0.0);
    [i32::from(r), i32::from(g)]
}

/// A Point lights what is near it and less what is further off, in Lit and in Toon, where a light From
/// afar lights a flat wall evenly.
#[test]
fn a_point_light_shines_on_what_is_near_it() {
    for shading in ["lit", "toon"] {
        let red = |z: f32, kind: &str, x: f32| {
            let options = [("shading", shading), ("light2Kind", kind)];
            // From afar, straight at the wall.
            let light = [("light2Power", 1.0), ("light2", 0.0), ("light2Height", 0.0)];
            let pixels = wall_by_a_point(&[], [-1.5, z], &light, &options);
            let [r, g] = red_green(&pixels, x);
            r - g
        };
        let near = red(1.1, "point", -1.5);
        assert!(near > 60, "{shading}: {near}");
        let along = red(1.1, "point", 1.5);
        assert!(along + 40 < near, "{shading}: {along} {near}");
        let back = red(3.1, "point", -1.5);
        assert!(back + 40 < near, "{shading}: {back} {near}");
        let sun = [-1.5, 1.5].map(|x| red(1.1, "sun", x));
        assert!(
            sun[0] > 60 && (sun[0] - sun[1]).abs() < 3,
            "{shading}: {sun:?}"
        );
    }
}

/// A Point's shadow is of what stands between it and the surface: not of what is past it, nor of a
/// lamp it stands inside. The first light's shadow stays its own beside it.
#[test]
fn a_point_lights_shadow_ends_at_the_light() {
    const LIGHT: [f32; 2] = [-1.0, 1.6];
    // The first light comes from the right, and the ball between throws its shadow to the left.
    let first = [("lightPower", 1.0), ("light", 0.125), ("lightHeight", 0.0)];
    let at = |solids: &[[f32; 3]], shadows: &str| {
        let options = [("shadows", shadows), ("light2Shadows", "soft")];
        let pixels = wall_by_a_point(solids, LIGHT, &first, &options);
        [1.0, -0.75].map(|x| red_green(&pixels, x))
    };
    let same = |a: i32, b: i32| (a - b).abs() < 6;
    for shadows in ["none", "soft"] {
        let [right, left] = at(&[], shadows);
        let [shaded, other] = at(&[[0.0, 0.85, 0.25]], shadows);
        assert!(
            shaded[0] + 40 < right[0],
            "{shadows}, between: {shaded:?} {right:?}"
        );
        assert!(same(shaded[1], right[1]), "{shadows}: {shaded:?} {right:?}");
        assert!(same(other[0], left[0]), "{shadows}: {other:?} {left:?}");
        assert_eq!(
            other[1] + 40 < left[1],
            shadows == "soft",
            "{shadows}, the first's: {other:?} {left:?}"
        );
        let [past, _] = at(&[[-2.0, 2.35, 0.25]], shadows);
        assert!(
            same(past[0], right[0]),
            "{shadows}, past: {past:?} {right:?}"
        );
        let [lamp, _] = at(&[[LIGHT[0], LIGHT[1], 0.3]], shadows);
        assert!(
            same(lamp[0], right[0]),
            "{shadows}, a lamp round it: {lamp:?} {right:?}"
        );
    }
}

/// A mirror shows the side of a ball that a Point lights, and leaves it dark with the Point behind it.
#[test]
fn a_point_light_is_seen_in_a_mirror() {
    // From the right at 45 degrees, the wall's middle shows the ball's side that faces the wall.
    let red = |light: [f32; 2]| {
        let controls = [("orbit", 0.125), ("reflectivity", 1.0)];
        let options = [("reflections", "one")];
        let pixels = wall_by_a_point(&[[-2.0, 2.1, 0.8]], light, &controls, &options);
        let [r, g] = red_green(&pixels, 0.0);
        r - g
    };
    let (facing, behind) = (red([-1.0, 1.1]), red([-3.0, 3.1]));
    assert!(facing > 60, "{facing}");
    assert!(behind < 4, "{behind}");
}

/// Under a Sky a Point lights a ball all the same, whatever else is on, and the ground beneath the ball
/// sends some of it back up.
#[test]
fn a_point_light_shines_under_a_sky() {
    let ball = |power: f32, light: [f32; 3], options: &[(&'static str, &str)], at: [f32; 2]| {
        let mut g = Graph::new();
        let ball = add(&mut g, "sphere");
        set(&mut g, ball, "radius", 1.5);
        set_color(&mut g, ball, "color", [1.0; 4]);
        let sky = add(&mut g, "checkerboard");
        for key in ["color1", "color2"] {
            set_color(&mut g, sky, key, [0.0, 0.0, 0.0, 1.0]);
        }
        let render = add(&mut g, "solidrender");
        g.connect(PortRef::new(sky, "output"), PortRef::new(render, "sky"))
            .unwrap();
        set_color(&mut g, render, "light2Color", [1.0, 0.0, 0.0, 1.0]);
        let controls = [
            ("lightPower", 0.0),
            ("light2Power", power),
            ("light2X", light[0]),
            ("light2Y", light[1]),
            ("light2Z", light[2]),
            ("floorHeight", -1.6),
        ];
        let options: Vec<_> = [
            ("shading", "lit"),
            ("secondLight", "on"),
            ("light2Kind", "point"),
        ]
        .into_iter()
        .chain(options.iter().copied())
        .collect();
        let pixels = drawn_by(&mut g, ball, render, &controls, &options);
        i32::from(pixel_at(&pixels, SOLID_SIDE, at[0], at[1])[0])
    };
    for floor in ["plain", "none"] {
        for shadow in ["none", "soft"] {
            for reflections in ["none", "one"] {
                let look = [
                    ("floor", floor),
                    ("light2Shadows", shadow),
                    ("reflections", reflections),
                ];
                let seen = |power| ball(power, [0.0, 0.0, 3.0], &look, [0.0, 0.0]);
                let (off, on) = (seen(0.0), seen(2.0));
                assert!(on > off + 60, "{look:?}: {off} {on}");
            }
        }
    }
    // Behind the ball, low and near the floor: its front is reached by way of the ground alone.
    let under = |power| {
        let look = [("floor", "plain")];
        ball(power, [0.0, 0.0, -1.6], &look, [0.0, -0.25])
    };
    let (off, on) = (under(0.0), under(4.0));
    assert!(on > off + 5, "{off} {on}");
}

/// A painted solid's Emit is light of its own: in the dark, over a mirror's reflection, near the
/// color's own hue when it is weak and pale when it is strong.
#[test]
fn emit_shines_without_a_light() {
    let seen = |emit: f32, shading: &str, reflections: &str| {
        let mut g = Graph::new();
        let ball = add(&mut g, "sphere");
        set(&mut g, ball, "radius", 2.0);
        let paint = add(&mut g, "paint");
        set_color(&mut g, paint, "color", [0.8, 0.4, 0.0, 1.0]);
        set(&mut g, paint, "emit", emit);
        g.connect(PortRef::new(ball, "solid"), PortRef::new(paint, "input"))
            .unwrap();
        let render = add(&mut g, "solidrender");
        // A whole mirror, of a blue with neither red nor green in it.
        let dark = [("lightPower", 0.0), ("reflectivity", 1.0)];
        let look = [("shading", shading), ("reflections", reflections)];
        let pixels = drawn_by(&mut g, paint, render, &dark, &look);
        pixel_at(&pixels, SOLID_SIDE, 0.0, 0.0).map(i32::from)
    };
    let middle = |emit, shading| seen(emit, shading, "none");
    for shading in ["lit", "toon"] {
        let mirror = seen(0.9, shading, "one");
        assert!(
            mirror[0] > 100,
            "{shading}: under a mirror's coat: {mirror:?}"
        );
        let (off, half, on) = (
            middle(0.0, shading),
            middle(0.6, shading),
            middle(0.9, shading),
        );
        assert!(half[0] > off[0] + 40, "{shading}: {off:?} {half:?}");
        // By green, since red is at the screen's limit by then.
        assert!(on[1] > half[1] + 30, "{shading}: {half:?} {on:?}");
        assert!(half[2] < half[1] / 2, "{shading}: its own hue: {half:?}");
        assert_eq!(off[2], 0, "{shading}: {off:?}");
        let hot = middle(4.0, shading);
        assert!(hot[2] > 120, "{shading}: pale when it is strong: {hot:?}");
    }
}

/// Round after a node that under-reports its distance moves the surface further than Radius,
/// and a repeat's box holds it: one copy is the solid by itself.
#[test]
fn a_repeat_does_not_cut_what_round_grew() {
    type Before = (&'static str, &'static [(&'static str, f32)]);
    let cases: [Before; 4] = [
        ("stretch", &[("sx", 3.0)]),
        ("twist", &[("rate", 0.3)]),
        ("displace", &[("amount", 0.2)]),
        ("noisedisplace", &[("amount", 0.2)]),
    ];
    for (slug, controls) in cases {
        let drawn = |repeated: bool| {
            let mut g = Graph::new();
            let shape = red(
                &mut g,
                "box",
                &[("width", 1.6), ("height", 1.2), ("depth", 0.6)],
            );
            let before = worked(&mut g, shape, slug, controls);
            let mut solid = worked(&mut g, before, "inflate", &[("radius", 0.2)]);
            if repeated {
                solid = worked(
                    &mut g,
                    solid,
                    "repeatgrid",
                    &[("countX", 1.0), ("countY", 1.0), ("countZ", 1.0)],
                );
                g.get_mut(solid)
                    .unwrap()
                    .options
                    .insert("extent", "counted".to_string());
            }
            solid_drawn(&mut g, solid, &[("orbit", 0.05), ("tilt", 0.05)], &[])
        };
        // Over half a pixel's worth: an outline is blended, and the two blend it a little apart.
        let off = drawn(false)
            .iter()
            .zip(&drawn(true))
            .filter(|(a, b)| a[0].abs_diff(b[0]) > 128)
            .count();
        assert!(off < 12, "{off} pixels cut after {slug}");
    }
}

/// What a scan of the space round a solid finds: whether any of it is inside the solid, and whether any
/// of that is outside the box the solid gives. `None` where it cannot say how big it is.
fn found_outside(g: &Graph, out: NodeId) -> Option<(bool, bool)> {
    const SIZE: u32 = 96;
    let shader = module_of(g, out);
    let between = |from: &str, to: &str| {
        // The render is the last function to say either.
        let at = shader.body.rfind(from).expect("in the module") + from.len();
        let end = shader.body[at..].find(to).expect("and its end");
        shader.body[at..at + end].to_string()
    };
    let (bounds, distance) = (between("let bx = ", ";"), between("let hs = ", "(pp)"));
    if bounds.starts_with("SdBounds(vec3f(-1.0e6)") {
        return None;
    }
    let mut scan = (*shader).clone();
    // In place of the rest of the render, which would take most of the building.
    let at = scan.body.rfind("let bx = ").expect("found above");
    let end = at + scan.body[at..].find("\n}").expect("the function ends");
    scan.body.replace_range(
        at..end,
        &format!(
            "let bx = {bounds};
    var some = 0.0;
    var stray = 0.0;
    for (var k = 0; k < 96; k++) {{
        let p = vec3f(uv, (f32(k) + 0.5) / 48.0 - 1.0) * 4.0;
        if ({distance}(p).x < 0.0) {{
            some = 1.0;
            if (any(p < bx.lo - 0.001) || any(p > bx.hi + 0.001)) {{ stray = 1.0; }}
        }}
    }}
    return vec4f(some, stray, 0.0, 1.0);"
        ),
    );
    let scan = Arc::new(scan);
    let values = resolve(g, &scan, &|_| 0.0);
    let gpu = gpu::gpu();
    let mut renderer = Renderer::new(gpu.clone()).expect("renderer");
    let outputs = |send, mode| vec![job(out, (SIZE, SIZE), &scan, send, mode, values.clone())];
    link_all(&mut renderer, &outputs);
    renderer.draw(&tick(0.0, outputs(false, DRAW)));
    drain(&gpu);
    let pixels = rgba_of(&gpu, &renderer.texture_of(out).expect("drawn"));
    Some((
        pixels.iter().any(|p| p[0] > 128),
        pixels.iter().any(|p| p[1] > 128),
    ))
}

/// A chain of solids, each slug worked on the one before, into a Render 3D and an Output, every number
/// that would leave a node doing nothing moved off that.
fn chain_of(slugs: &[&str]) -> (Graph, NodeId) {
    let mut g = Graph::new();
    let mut last: Option<NodeId> = None;
    for slug in slugs {
        let node = add(&mut g, slug);
        let moved: &[(&'static str, f32)] = match *slug {
            "place" => &[("x", 0.4), ("yaw", 0.12), ("scale", 1.2)],
            "stretch" => &[("sx", 2.0), ("sy", 0.7)],
            "foldplane" => &[("offset", 0.3), ("yaw", 0.1)],
            "twist" => &[("rate", 0.2)],
            "displace" | "noisedisplace" => &[("amount", 0.3)],
            "inflate" => &[("radius", 0.4)],
            _ => &[],
        };
        for (key, value) in moved {
            set(&mut g, node, key, *value);
        }
        if *slug == "repeatgrid" {
            g.get_mut(node)
                .unwrap()
                .options
                .insert("extent", "counted".to_string());
        }
        let ports = |g: &Graph, ty| -> Vec<&'static str> {
            let node = g.get(node).unwrap();
            node.inputs
                .iter()
                .filter(|i| i.ty == ty)
                .map(|i| i.key)
                .collect()
        };
        for key in ports(&g, PortType::VaryingColor) {
            let picture = add(&mut g, "checkerboard");
            g.connect(PortRef::new(picture, "output"), PortRef::new(node, key))
                .unwrap();
        }
        if let Some(before) = last {
            let inputs = ports(&g, PortType::Solid);
            g.connect(PortRef::new(before, "solid"), PortRef::new(node, inputs[0]))
                .unwrap();
            // A second input is a box that reaches out of the first.
            if let Some(second) = inputs.get(1).filter(|key| **key != "onto") {
                let other = red(&mut g, "box", &[("x", 0.7), ("y", 0.5)]);
                g.connect(PortRef::new(other, "solid"), PortRef::new(node, second))
                    .unwrap();
            }
        } else {
            set(&mut g, node, "x", 0.4);
        }
        last = Some(node);
    }
    let (render, out) = (add(&mut g, "solidrender"), add(&mut g, "output"));
    g.connect(
        PortRef::new(last.unwrap(), "solid"),
        PortRef::new(render, "solid"),
    )
    .unwrap();
    g.connect(PortRef::new(render, "output"), PortRef::new(out, "input"))
        .unwrap();
    (g, out)
}

/// The chains of which something is outside the box they give, or which have nothing in them to find.
fn out_of_their_boxes(chains: &[Vec<&str>]) -> Vec<String> {
    let mut wrong = Vec::new();
    for chain in chains {
        let (g, out) = chain_of(chain);
        // A Model has no file here, and these fill space without end. Ground has a top.
        let nothing = chain[0] == "model";
        let endless = ["slab", "gyroid", "heightfield"].contains(&chain[0]);
        let said = match found_outside(&g, out) {
            Some((_, true)) => "reaches out",
            Some((false, _)) if !nothing => "is empty",
            None if !endless => "cannot say",
            _ => continue,
        };
        wrong.push(format!("{} {said}", chain.join(" > ")));
    }
    wrong
}

/// Every shape, and everything that works on a solid over three shapes.
fn solid_chains() -> Vec<Vec<&'static str>> {
    let mut chains = vec![
        vec!["box", "ground"],
        vec!["ground", "box"],
        vec!["ground", "sphere", "torus"],
    ];
    for def in nodes::REGISTRY {
        if !(def.outputs.iter()).any(|o| o.ty == PortType::Solid && o.key == "solid") {
            continue;
        }
        if def.inputs.iter().any(|i| i.key == "onto") {
            chains.push(vec![def.slug]);
        } else {
            chains.extend(["box", "octahedron", "ellipsoid"].map(|base| vec![base, def.slug]));
        }
    }
    chains
}

/// **Nothing of a solid is outside the box it gives.** Render 3D marches a ray inside that box alone,
/// so a box too small slices the solid.
#[test]
fn no_solid_reaches_out_of_its_box() {
    let wrong = out_of_their_boxes(&solid_chains());
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Nor once rounded: Round moves a surface by the distance reported, and some solids report less of it
/// than there is.
#[test]
fn no_rounded_solid_reaches_out_of_its_box() {
    let chains: Vec<Vec<&str>> = (solid_chains().iter())
        // Two bases are enough, and only a render reads Ground's top.
        .filter(|c| c[0] != "octahedron" && !c.contains(&"ground"))
        .map(|c| c.iter().copied().chain(["inflate"]).collect())
        .collect();
    let wrong = out_of_their_boxes(&chains);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Nor where two nodes in a row move it.
#[test]
fn no_solid_moved_twice_reaches_out_of_its_box() {
    const MOVERS: [&str; 13] = [
        "inflate",
        "shell",
        "displace",
        "noisedisplace",
        "place",
        "twist",
        "bend",
        "stretch",
        "foldplane",
        "solidmirror",
        "warp",
        "elongate",
        "repeatgrid",
    ];
    let mut chains = Vec::new();
    for first in MOVERS {
        for second in MOVERS {
            chains.push(vec!["box", first, second]);
        }
    }
    let wrong = out_of_their_boxes(&chains);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A solid's box asks for its input's once, however often its formula names it. A driver writes a call
/// out wherever it stands, and two Bends in a row that each named it forty times took it 25 seconds.
#[test]
fn a_box_asks_for_its_inputs_box_once() {
    for def in nodes::REGISTRY {
        if !def
            .inputs
            .iter()
            .any(|i| i.key == "input" && i.ty == PortType::Solid)
        {
            continue;
        }
        let (g, out) = chain_of(&["box", def.slug]);
        let shader = module_of(&g, out);
        for function in shader.body.split("\nfn ").filter(|f| f.starts_with("sdb_")) {
            let asked =
                function.matches("sdb_box").count() - usize::from(function.starts_with("sdb_box"));
            assert!(asked < 2, "{}: {asked} times in\n{function}", def.slug);
        }
    }
}

/// Two solids that just miss each other meet once rounded, in a repeat too.
#[test]
fn a_repeat_draws_what_round_brought_together() {
    let mut g = Graph::new();
    let left = red(&mut g, "sphere", &[("radius", 1.0), ("x", -1.1)]);
    let right = red(&mut g, "sphere", &[("radius", 1.0), ("x", 1.1)]);
    let meet = add(&mut g, "intersect");
    g.connect(PortRef::new(left, "solid"), PortRef::new(meet, "a"))
        .unwrap();
    g.connect(PortRef::new(right, "solid"), PortRef::new(meet, "b"))
        .unwrap();
    let round = worked(&mut g, meet, "inflate", &[("radius", 0.4)]);
    let repeat = worked(
        &mut g,
        round,
        "repeatgrid",
        &[("countX", 1.0), ("countY", 1.0), ("countZ", 1.0)],
    );
    g.get_mut(repeat)
        .unwrap()
        .options
        .insert("extent", "counted".to_string());
    let pixels = solid_drawn(&mut g, repeat, &[], &[]);
    assert!(stands_at(&pixels, 0.0, 0.0), "the lens between them");
}

/// A field cabled into a shape's size, through arithmetic, makes copies that reach past the next
/// cell, and none is cut: the repeat draws what the same bars placed one by one do.
#[test]
fn a_repeat_does_not_cut_a_copy_sized_by_a_field() {
    // A bar 2.2 long turned an eighth round, so its ends stand over cells two away.
    let bar = |g: &mut Graph, x: f32| {
        let noise = add(g, "perlin");
        set(g, noise, "contrast", 0.0);
        let more = add(g, "add");
        set(g, more, "b", 1.7);
        g.connect(PortRef::new(noise, "value"), PortRef::new(more, "a"))
            .unwrap();
        let bar = red(
            g,
            "box",
            &[("x", x), ("height", 0.2), ("depth", 0.2), ("tYaw", 0.125)],
        );
        g.connect(PortRef::new(more, "output"), PortRef::new(bar, "width"))
            .unwrap();
        bar
    };
    let camera = [("tilt", 0.24)];
    let mut g = Graph::new();
    let one = bar(&mut g, 0.0);
    let repeat = worked(
        &mut g,
        one,
        "repeatgrid",
        &[("spacingX", 0.5), ("spacingZ", 0.0), ("countX", 4.0)],
    );
    g.get_mut(repeat)
        .unwrap()
        .options
        .insert("extent", "counted".to_string());
    let copies = solid_drawn(&mut g, repeat, &camera, &[]);
    let mut g = Graph::new();
    let all = add(&mut g, "union");
    for (key, x) in [("a", -0.75), ("b", -0.25), ("c", 0.25), ("d", 0.75)] {
        let one = bar(&mut g, x);
        g.connect(PortRef::new(one, "solid"), PortRef::new(all, key))
            .unwrap();
    }
    let apart = solid_drawn(&mut g, all, &camera, &[]);
    let off = copies
        .iter()
        .zip(&apart)
        .filter(|(a, b)| a[0].abs_diff(b[0]) > 60)
        .count();
    assert!(off < 4, "{off} pixels cut");
}

/// Intersect and Morph with one solid cabled in are that solid, whichever input it is in.
#[test]
fn a_combine_with_one_solid_draws_it() {
    for slug in ["intersect", "morph"] {
        for key in ["a", "b"] {
            let mut g = Graph::new();
            let ball = red(&mut g, "sphere", &[("radius", 1.0)]);
            let node = add(&mut g, slug);
            g.connect(PortRef::new(ball, "solid"), PortRef::new(node, key))
                .unwrap();
            let pixels = solid_drawn(&mut g, node, &[], &[]);
            assert!(stands_at(&pixels, 0.0, 0.0), "{slug} with {key} alone");
        }
    }
}

/// A light just over the horizon lights the side of a solid that faces it as fully as with no
/// shadow at all: the floor its ray runs along is not in its way.
#[test]
fn the_floor_does_not_dim_a_low_light() {
    let drawn = |shadows: &'static str| {
        let mut g = Graph::new();
        let ball = red(&mut g, "sphere", &[("radius", 1.0)]);
        set_color(&mut g, ball, "color", [0.5, 0.0, 0.0, 1.0]);
        solid_drawn(
            &mut g,
            ball,
            &[("light", 0.0), ("lightHeight", 0.004), ("orbit", 0.0)],
            &[("shadows", shadows), ("floor", "plain"), ("shading", "lit")],
        )
    };
    let [soft, _, _, _] = pixel_at(&drawn("soft"), SOLID_SIDE, 0.0, -0.14);
    let [none, _, _, _] = pixel_at(&drawn("none"), SOLID_SIDE, 0.0, -0.14);
    assert!(soft.abs_diff(none) <= 2, "{soft} for {none}");
}

/// A camera inside a solid looks out of it, at what stands beyond.
#[test]
fn a_camera_inside_a_solid_sees_out() {
    let mut g = Graph::new();
    let round = red(&mut g, "sphere", &[("radius", 2.0), ("z", 6.0)]);
    let far = red(&mut g, "sphere", &[("radius", 0.5), ("z", -6.0)]);
    let both = add(&mut g, "union");
    g.connect(PortRef::new(round, "solid"), PortRef::new(both, "a"))
        .unwrap();
    g.connect(PortRef::new(far, "solid"), PortRef::new(both, "b"))
        .unwrap();
    let pixels = solid_drawn(
        &mut g,
        both,
        &[("distance", 6.0)],
        &[("projection", "perspective")],
    );
    let [r, _, b, _] = pixel_at(&pixels, SOLID_SIDE, 0.0, 0.0);
    assert!(r > b, "the ball beyond: {r} {b}");
    let [r, _, b, _] = pixel_at(&pixels, SOLID_SIDE, 0.8, 0.8);
    assert!(b > r, "and nothing of the one it is in: {r} {b}");
}

/// A mirror box by itself reflects the background alone, and never the face its ray left.
#[test]
fn a_reflection_does_not_start_in_its_own_surface() {
    let mut g = Graph::new();
    let mirror = red(
        &mut g,
        "box",
        &[("width", 4.0), ("height", 4.0), ("depth", 4.0)],
    );
    let pixels = solid_drawn(
        &mut g,
        mirror,
        &[
            ("orbit", 0.24),
            ("tilt", 0.01),
            ("distance", 40.0),
            ("lens", 8.0),
            ("reflectivity", 1.0),
        ],
        &[("projection", "perspective"), ("reflections", "one")],
    );
    let own = pixels.iter().filter(|[r, _, b, _]| r > b).count();
    assert!(own < 3, "{own} pixels of the box reflect the box");
}

/// The Sky's picture has its middle straight ahead of a camera at Orbit 0, the right way round:
/// what is on its right is on the right.
#[test]
fn the_skys_middle_is_ahead_and_reads_the_right_way() {
    let mut g = Graph::new();
    let ball = red(&mut g, "sphere", &[("radius", 0.01), ("y", 50.0)]);
    let bar = add(&mut g, "polygon");
    set(&mut g, bar, "radius", 0.2);
    let moved = add(&mut g, "translate");
    set(&mut g, moved, "x", 0.3);
    g.connect(PortRef::new(bar, "color"), PortRef::new(moved, "input"))
        .unwrap();
    let render = add(&mut g, "solidrender");
    g.connect(PortRef::new(moved, "output"), PortRef::new(render, "sky"))
        .unwrap();
    let pixels = drawn_by(&mut g, ball, render, &[], &[("projection", "perspective")]);
    let half = |right: bool| -> u32 {
        pixels
            .iter()
            .enumerate()
            .filter(|(at, _)| (at % SOLID_SIDE >= SOLID_SIDE / 2) == right)
            .map(|(_, p)| u32::from(p[0]))
            .sum()
    };
    let (left, right) = (half(false), half(true));
    assert!(
        right > 10_000 && right > left * 3,
        "{left} left, {right} right"
    );
}

/// A Blur is soft as it is added: on a picture 1080 high a hard edge is spread over six texels
/// or more, with no step in it that is a fifth of the way from one side to the other.
#[test]
fn a_blur_is_soft_as_it_is_added() {
    let mut g = Graph::new();
    let edges = add(&mut g, "checkerboard");
    let blur = add(&mut g, "blur");
    let out = add(&mut g, "output");
    for (from, to) in [(edges, blur), (blur, out)] {
        g.connect(PortRef::new(from, "output"), PortRef::new(to, "input"))
            .unwrap();
    }
    let pixels = rendered(&g, out, 1080);
    // A row through the middle of a square.
    let row: Vec<u8> = (0..1080).map(|x| red_at(&pixels, 1080, x, 30)).collect();
    let steepest = row.windows(2).map(|w| w[0].abs_diff(w[1])).max();
    assert!(steepest.is_some_and(|s| 0 < s && s < 51), "{steepest:?}");
    let between = |v: &u8| (1..255).contains(v);
    let edge = row
        .iter()
        .skip_while(|v| between(v))
        .skip_while(|v| !between(v));
    let wide = edge.take_while(|v| between(v)).count();
    assert!((6..20).contains(&wide), "{wide} texels");
}

// ------------------------------------------------- the unglamorous four, on the GPU

/// A field that is `value` at every point: an `rgba`'s red channel, read back out by a `red`.
/// Two nodes because every `math` node is dual, so a knob on one publishes a uniform number;
/// this is genuinely a field.
fn constant_field(g: &mut Graph, value: f32) -> PortRef {
    let rgba = add(g, "rgba");
    set(g, rgba, "r", value);
    let red = add(g, "red");
    g.connect(PortRef::new(rgba, "output"), PortRef::new(red, "input"))
        .expect("a color into a conversion");
    PortRef::new(red, "output")
}

/// `invert` of white is black, and of black is white.
#[test]
fn inverting_white_reads_black() {
    const SIZE: usize = 8;
    for (input, expected) in [(1.0_f32, 0_u8), (0.0, 255)] {
        let mut g = Graph::new();
        let flat = add(&mut g, "checkerboard");
        let invert = add(&mut g, "invert");
        let out = add(&mut g, "output");
        for key in ["color1", "color2"] {
            set_color(&mut g, flat, key, [input, input, input, 1.0]);
        }
        g.connect(PortRef::new(flat, "output"), PortRef::new(invert, "input"))
            .unwrap();
        g.connect(PortRef::new(invert, "output"), PortRef::new(out, "input"))
            .unwrap();
        let pixels = rendered(&g, out, SIZE as u32);
        for (x, y) in [(0, 0), (SIZE / 2, SIZE / 2), (SIZE - 1, SIZE - 1)] {
            assert_eq!(
                red_at(&pixels, SIZE, x, y),
                expected,
                "inverting {input} at ({x}, {y})"
            );
        }
    }
}

/// `reframerange` maps 0.5 in [0, 1] onto [0, 10] and reads 5, brought back inside a color
/// channel by a `divide` by ten that is not the node under test.
#[test]
fn reframerange_maps_a_half_onto_the_middle_of_its_output_range() {
    const SIZE: usize = 8;
    let mut g = Graph::new();
    let under = add(&mut g, "reframerange");
    let scale = add(&mut g, "divide");
    let rgba = add(&mut g, "rgba");
    let out = add(&mut g, "output");
    for (key, value) in [
        ("inMin", 0.0),
        ("inMax", 1.0),
        ("outMin", 0.0),
        ("outMax", 10.0),
    ] {
        set(&mut g, under, key, value);
    }
    set(&mut g, scale, "b", 10.0);
    let half = constant_field(&mut g, 0.5);
    g.connect(half, PortRef::new(under, "input")).unwrap();
    g.connect(PortRef::new(under, "output"), PortRef::new(scale, "a"))
        .unwrap();
    for channel in ["r", "g", "b"] {
        g.connect(PortRef::new(scale, "output"), PortRef::new(rgba, channel))
            .unwrap();
    }
    g.connect(PortRef::new(rgba, "output"), PortRef::new(out, "input"))
        .unwrap();
    let pixels = rendered(&g, out, SIZE as u32);
    let mapped = f32::from(red_at(&pixels, SIZE, SIZE / 2, SIZE / 2)) / 255.0 * 10.0;
    assert!(
        (mapped - 5.0).abs() < 0.05,
        "0.5 of [0, 1] onto [0, 10] is 5, not {mapped}"
    );
}

/// `channelsplitter`'s four ports are the four channels of a color asymmetric in every one,
/// built by an `rgba` from the same four numbers.
#[test]
fn a_channel_splitter_reads_the_four_channels_it_was_given() {
    const SIZE: usize = 8;
    const GIVEN: [f32; 4] = [0.8, 0.6, 0.4, 0.2];
    for (i, expected) in GIVEN.iter().enumerate() {
        let channel = ["r", "g", "b", "a"][i];
        let mut g = Graph::new();
        let flat = add(&mut g, "rgba");
        let split = add(&mut g, "channelsplitter");
        let rgba = add(&mut g, "rgba");
        let out = add(&mut g, "output");
        for (key, value) in ["r", "g", "b", "a"].into_iter().zip(GIVEN) {
            set(&mut g, flat, key, value);
        }
        g.connect(PortRef::new(flat, "output"), PortRef::new(split, "input"))
            .unwrap();
        g.connect(PortRef::new(split, channel), PortRef::new(rgba, "r"))
            .unwrap();
        g.connect(PortRef::new(rgba, "output"), PortRef::new(out, "input"))
            .unwrap();
        let pixels = rendered(&g, out, SIZE as u32);
        let read = f32::from(red_at(&pixels, SIZE, SIZE / 2, SIZE / 2)) / 255.0;
        assert!(
            (read - expected).abs() < 0.01,
            "the {channel} port of {GIVEN:?} read {read}"
        );
    }
}

/// The phyllotaxis loop visits only the seeds whose ring passes under the pixel, so the render
/// is held to the plain definition — every seed, nearest wins — computed on the CPU.
#[test]
fn a_phyllotaxis_banded_by_ring_matches_every_seed_tested() {
    const SIZE: usize = 128;
    let (count, angle, max_r, dot) = (137.0_f32, 0.382_f32, 0.9_f32, 0.06_f32);
    let mut g = Graph::new();
    let p = add(&mut g, "phyllotaxis");
    let out = add(&mut g, "output");
    set(&mut g, p, "count", count);
    set(&mut g, p, "angle", angle);
    set(&mut g, p, "radius", max_r);
    set(&mut g, p, "dotSize", dot);
    set_color(&mut g, p, "fg", [0.0, 0.0, 0.0, 1.0]);
    set_color(&mut g, p, "bg", [1.0, 1.0, 1.0, 1.0]);
    g.connect(PortRef::new(p, "output"), PortRef::new(out, "input"))
        .unwrap();
    let px = rendered(&g, out, SIZE as u32);

    let seeds: Vec<(f32, f32)> = (0..count as usize)
        .map(|i| {
            let t = i as f32 / (count - 1.0);
            let r = max_r * t.sqrt();
            let a = i as f32 * angle * std::f32::consts::TAU;
            (r * a.cos(), r * a.sin())
        })
        .collect();
    let smoothstep = |e0: f32, e1: f32, x: f32| {
        let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let mut worst = 0i32;
    let mut lit = 0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let u = (x as f32 + 0.5) / SIZE as f32 * 2.0 - 1.0;
            let v = (y as f32 + 0.5) / SIZE as f32 * 2.0 - 1.0;
            let min = seeds
                .iter()
                .map(|(sx, sy)| ((u - sx).powi(2) + (v - sy).powi(2)).sqrt())
                .fold(f32::MAX, f32::min);
            let expect = (1.0 - smoothstep(dot, dot * 0.5, min)) * 255.0;
            let got = f32::from(red_at(&px, SIZE, x, y));
            worst = worst.max((got - expect).abs() as i32);
            if got < 128.0 {
                lit += 1;
            }
        }
    }
    assert!(
        worst <= 8,
        "a pixel is {worst} levels off the every-seed answer"
    );
    assert!(lit > 200, "the dots are there: {lit} dark pixels");
}

// ------------------------------------------------------------------------------------ taps

/// What the pass measuring `g`'s taps read back after `frames` ticks, `out` drawn at `size`
/// beside it. See `gpu::pass_words`.
fn tap_words_at(g: &Graph, out: NodeId, frames: usize, size: (u32, u32)) -> Vec<u32> {
    gpu::pass_words(g, out, frames, size)
}

fn tap_words(g: &Graph, out: NodeId, frames: usize) -> Vec<u32> {
    tap_words_at(g, out, frames, (64, 64))
}

/// A grid of 64 keeps the pass these draw small; the unit square is measured whatever it is.
fn set_grid(g: &mut Graph, t: NodeId, grid: &str) {
    g.get_mut(t)
        .expect("the tap is in the graph")
        .options
        .insert("grid", grid.to_string());
}

fn slot(words: Vec<u32>) -> [u32; TAP_WORDS] {
    assert_eq!(words.len(), TAP_WORDS, "one slot");
    words.try_into().unwrap()
}

/// `input` into a tap on a grid of 64, the tap into an Output: the tap and the Output.
fn tapped(g: &mut Graph, input: PortRef) -> (NodeId, NodeId) {
    let t = add(g, "tap");
    set_grid(g, t, "64");
    let out = add(g, "output");
    g.connect(input, PortRef::new(t, "input")).unwrap();
    g.connect(PortRef::new(t, "output"), PortRef::new(out, "input"))
        .unwrap();
    (t, out)
}

/// A float plugged into `number` is what the tap measures, whatever the picker says: a `blue`
/// node reading a solid color, sidechained into a tap set to `red`, reads the blue.
#[test]
fn a_sidechained_tap_measures_the_field_and_not_its_picker() {
    let mut g = Graph::new();
    let solid = add(&mut g, "rgba");
    for (key, value) in [("r", 0.25f32), ("g", 0.5), ("b", 0.75)] {
        set(&mut g, solid, key, value);
    }
    let blue = add(&mut g, "blue");
    let (t, out) = tapped(&mut g, PortRef::new(solid, "output"));
    g.connect(PortRef::new(solid, "output"), PortRef::new(blue, "input"))
        .unwrap();
    g.connect(PortRef::new(blue, "output"), PortRef::new(t, "number"))
        .expect("a varying number into the sidechain");
    g.get_mut(t)
        .unwrap()
        .options
        .insert("measure", "red".to_string());

    let s = tap::decode(&slot(tap_words(&g, out, 2)));
    assert_eq!(s.count, 64 * 64);
    assert!((s.mean - 0.75).abs() < 1e-3, "mean {}", s.mean);
    assert_eq!(s.max, 0.75, "the cable won, not the picker's red");
    assert_eq!(s.min, 0.75);
}

/// A level that is not a multiple of the old 1/32 reads back as itself: the sums keep 1/65536
/// of a unit, so 0.51 is 0.51.
#[test]
fn a_tap_reads_a_level_between_the_coarse_steps() {
    let mut g = Graph::new();
    let gray = add(&mut g, "rgba");
    for key in ["r", "g", "b"] {
        set(&mut g, gray, key, 0.51);
    }
    let (_, out) = tapped(&mut g, PortRef::new(gray, "output"));
    let s = tap::decode(&slot(tap_words(&g, out, 2)));
    assert_eq!(s.count, 64 * 64);
    assert!(
        (s.mean - 0.51).abs() <= 1.0 / tap::SCALE,
        "mean {} is 0.51 to 1/{}",
        s.mean,
        tap::SCALE
    );
}

/// A constant negative field measures negative: the mean, the floor and the peak are all below
/// zero, and with nothing positive the centroid has no weight and sits at the origin.
#[test]
fn a_tap_reads_a_negative_field() {
    let mut g = Graph::new();
    let cb = add(&mut g, "checkerboard");
    let sub = add(&mut g, "subtract");
    let zero = constant_field(&mut g, 0.0);
    g.connect(zero, PortRef::new(sub, "a"))
        .expect("a field into a varying number input");
    set(&mut g, sub, "b", 0.25);
    let (t, out) = tapped(&mut g, PortRef::new(cb, "output"));
    g.connect(PortRef::new(sub, "output"), PortRef::new(t, "number"))
        .expect("a varying number into the sidechain");

    let s = tap::decode(&slot(tap_words(&g, out, 2)));
    assert_eq!(s.count, 64 * 64);
    assert!((s.mean + 0.25).abs() < 1e-4, "mean {}", s.mean);
    assert_eq!(s.max, -0.25, "the peak of a negative field is negative");
    assert_eq!(s.min, -0.25);
    assert_eq!((s.x, s.y), (0.0, 0.0), "nothing was positive to weight by");
}

/// A field that crosses zero keeps both signs: a checkerboard's luminance less a half is minus
/// a half on one cell and plus a half on the next.
#[test]
fn a_tap_reads_both_signs_of_a_field_that_crosses_zero() {
    let mut g = Graph::new();
    let cb = add(&mut g, "checkerboard");
    let luma = add(&mut g, "luminosity");
    let sub = add(&mut g, "subtract");
    set(&mut g, sub, "b", 0.5);
    let (t, out) = tapped(&mut g, PortRef::new(cb, "output"));
    g.connect(PortRef::new(cb, "output"), PortRef::new(luma, "input"))
        .unwrap();
    g.connect(PortRef::new(luma, "output"), PortRef::new(sub, "a"))
        .unwrap();
    g.connect(PortRef::new(sub, "output"), PortRef::new(t, "number"))
        .expect("a varying number into the sidechain");

    let s = tap::decode(&slot(tap_words(&g, out, 2)));
    assert_eq!(s.count, 64 * 64);
    assert_eq!(s.max, 0.5);
    assert_eq!(s.min, -0.5);
    assert!(s.mean.abs() < 1e-3, "the two halves cancel: {}", s.mean);
}

/// **A transform between a tap and its Output does not change the reading.** The tap measures
/// its input over the unit square, so a zoom downstream moves the picture and leaves the
/// numbers alone — on a radial gradient, where measuring at the caller's coordinate would have
/// read the bright middle four times over.
#[test]
fn a_zoom_between_a_tap_and_its_output_does_not_change_the_reading() {
    let mut g = Graph::new();
    let ramp = add(&mut g, "radialgradient");
    let zoom = add(&mut g, "zoom");
    set(&mut g, zoom, "zoom", 4.0);
    let (t, out) = tapped(&mut g, PortRef::new(ramp, "output"));
    let plain = tap_words(&g, out, 2);

    g.disconnect(PortRef::new(out, "input"));
    g.connect(PortRef::new(t, "output"), PortRef::new(zoom, "input"))
        .unwrap();
    g.connect(PortRef::new(zoom, "output"), PortRef::new(out, "input"))
        .unwrap();
    let zoomed = tap_words(&g, out, 2);

    assert_eq!(plain, zoomed, "the zoom is downstream of the measurement");
    let s = tap::decode(&slot(plain));
    assert_eq!(s.count, 64 * 64);
    assert!(
        (0.1..0.4).contains(&s.mean),
        "the mean of the whole square: {}",
        s.mean
    );
    assert!(
        s.max > 0.95 && s.min < 0.01,
        "both ends are in it: {} to {}",
        s.min,
        s.max
    );
}

/// **Two Outputs of different resolution and aspect read one tap the same.**
#[test]
fn two_outputs_of_different_size_and_aspect_read_one_tap_the_same() {
    let mut g = Graph::new();
    let ramp = add(&mut g, "radialgradient");
    let (t, square) = tapped(&mut g, PortRef::new(ramp, "output"));
    let wide = add(&mut g, "output");
    g.connect(PortRef::new(t, "output"), PortRef::new(wide, "input"))
        .unwrap();
    let a = tap_words_at(&g, square, 2, (256, 256));
    let b = tap_words_at(&g, wide, 2, (320, 180));
    assert_eq!(a, b, "one input, one reading");
    assert_eq!(tap::decode(&slot(a)).count, 64 * 64);
}

/// The sample's `x` and `y` at (0.125, 0.125).
fn point(g: &mut Graph, s: NodeId) {
    set(g, s, "x", 0.125);
    set(g, s, "y", 0.125);
}

/// A checkerboard's control color, exactly.
fn a_control_color(c: [f32; 4]) -> bool {
    c == [1.0, 1.0, 1.0, 1.0] || c == [0.0, 0.0, 0.0, 1.0]
}

/// A sample reads the color at its point with a zoom of sixteen downstream, which hands its
/// input coordinates inside a sixteenth of the frame: the measurement evaluates the input at
/// the point itself, so there is no fragment for it to miss.
#[test]
fn a_sample_reads_its_point_under_a_zoom_that_would_have_missed_it() {
    let mut g = Graph::new();
    let cb = add(&mut g, "checkerboard");
    let s = add(&mut g, "sample");
    point(&mut g, s);
    let out = add(&mut g, "output");
    g.connect(PortRef::new(cb, "output"), PortRef::new(s, "input"))
        .unwrap();
    g.connect(PortRef::new(s, "output"), PortRef::new(out, "input"))
        .unwrap();
    let before = sample::decode(&slot(tap_words(&g, out, 2))).expect("the point was measured");

    let zoom = add(&mut g, "zoom");
    set(&mut g, zoom, "zoom", 16.0);
    g.disconnect(PortRef::new(out, "input"));
    g.connect(PortRef::new(s, "output"), PortRef::new(zoom, "input"))
        .unwrap();
    g.connect(PortRef::new(zoom, "output"), PortRef::new(out, "input"))
        .unwrap();
    let after = sample::decode(&slot(tap_words(&g, out, 2))).expect("the point is still measured");
    assert_eq!(before, after, "the point is the sample's, not the screen's");
    assert!(
        a_control_color(after),
        "a control color exactly, got {after:?}"
    );
}

/// **A tap on a workspace is measured whether or not it reaches an Output.** A gradient into a
/// tap into nothing, on a workspace whose only Output draws a checkerboard: the workspace's
/// pass measures it, and what comes back is what the same tap cabled into an Output reads, to
/// the bit.
#[test]
fn a_tap_reaching_no_output_reads_its_chain_as_if_it_were_cabled_in() {
    let mut loose = Graph::new();
    let ramp = add(&mut loose, "radialgradient");
    let t = add(&mut loose, "tap");
    set_grid(&mut loose, t, "64");
    let cb = add(&mut loose, "checkerboard");
    let out = add(&mut loose, "output");
    loose
        .connect(PortRef::new(ramp, "output"), PortRef::new(t, "input"))
        .unwrap();
    loose
        .connect(PortRef::new(cb, "output"), PortRef::new(out, "input"))
        .unwrap();

    let mut cabled = Graph::new();
    let ramp2 = add(&mut cabled, "radialgradient");
    let (_, out2) = tapped(&mut cabled, PortRef::new(ramp2, "output"));

    let loose = tap_words(&loose, out, 2);
    let direct = tap_words(&cabled, out2, 2);
    assert_eq!(
        loose, direct,
        "the reading is the input's, whatever the Output beside it draws"
    );
    assert_eq!(t, NodeId(2), "the same id in both, so the slot is the same");
    let s = tap::decode(&slot(loose));
    assert_eq!(s.count, 64 * 64, "every cell of the grid measured once");
    assert!(
        s.mean > 0.2 && s.mean < 0.35 && s.max < 1.0 && s.min == 0.0,
        "the gradient, not the checkerboard the Output drew: {s:?}"
    );
}

/// And a sample the same way: one call at the corner fragment, evaluating its own input at its
/// own point, on a workspace whose Output draws a flat color.
#[test]
fn a_sample_reaching_no_output_reads_its_point_as_if_it_were_cabled_in() {
    let mut loose = Graph::new();
    let cb = add(&mut loose, "checkerboard");
    let s = add(&mut loose, "sample");
    point(&mut loose, s);
    let solid = add(&mut loose, "rgba");
    let out = add(&mut loose, "output");
    loose
        .connect(PortRef::new(cb, "output"), PortRef::new(s, "input"))
        .unwrap();
    loose
        .connect(PortRef::new(solid, "output"), PortRef::new(out, "input"))
        .unwrap();

    let mut cabled = Graph::new();
    let cb2 = add(&mut cabled, "checkerboard");
    let s2 = add(&mut cabled, "sample");
    point(&mut cabled, s2);
    let out2 = add(&mut cabled, "output");
    cabled
        .connect(PortRef::new(cb2, "output"), PortRef::new(s2, "input"))
        .unwrap();
    cabled
        .connect(PortRef::new(s2, "output"), PortRef::new(out2, "input"))
        .unwrap();

    let loose = tap_words(&loose, out, 2);
    let direct = tap_words(&cabled, out2, 2);
    assert_eq!(loose, direct, "one point, one reading");
    let color = sample::decode(&slot(loose)).expect("the point was measured");
    assert!(
        a_control_color(color),
        "a checkerboard color exactly, and not the solid the Output drew: {color:?}"
    );
}

/// The tap's mean color is what its input looks like: a checkerboard of pure red and pure blue
/// over an even grid averages to half of each.
#[test]
fn a_tap_measures_the_mean_color_of_its_input() {
    let mut g = Graph::new();
    let cb = add(&mut g, "checkerboard");
    let t = add(&mut g, "tap");
    let out = add(&mut g, "output");
    g.connect(PortRef::new(cb, "output"), PortRef::new(t, "input"))
        .unwrap();
    g.connect(PortRef::new(t, "output"), PortRef::new(out, "input"))
        .unwrap();
    set_color(&mut g, cb, "color1", [1.0, 0.0, 0.0, 1.0]);
    set_color(&mut g, cb, "color2", [0.0, 0.0, 1.0, 1.0]);

    let stats = tap::decode(&slot(tap_words(&g, out, 2)));
    assert!(stats.count > 0, "the measurement ran");
    let [r, g_, b, a] = stats.color;
    assert!((r - 0.5).abs() < 0.02, "red {r}, color {:?}", stats.color);
    assert!(g_.abs() < 0.02, "green {g_}, color {:?}", stats.color);
    assert!((b - 0.5).abs() < 0.02, "blue {b}, color {:?}", stats.color);
    assert_eq!(a, 1.0, "the mean color is opaque");
}

// -------------------------------------------------------------------------- dual outputs

/// The dual family, and three sets of control values each. The first input listed is the one
/// a constant field drives, so its value is a color channel, 0 to 1; everything else is a
/// knob, inside its declared range.
type DualCase = (&'static str, &'static [&'static [(&'static str, f32)]]);

const DUAL_CASES: &[DualCase] = &[
    // As it is added; `random_formulas_agree_on_both_sides` has the language.
    (
        "formula",
        &[&[("a", 0.25), ("b", 0.5)], &[("a", 1.0), ("b", -7.5)]],
    ),
    (
        "add",
        &[
            &[("a", 0.25), ("b", 0.5)],
            &[("a", 0.75), ("b", -2.5)],
            &[("a", 0.0), ("b", 0.0)],
        ],
    ),
    (
        "subtract",
        &[
            &[("a", 0.25), ("b", 0.75)],
            &[("a", 1.0), ("b", -4.0)],
            &[("a", 0.5), ("b", 0.5)],
        ],
    ),
    (
        "multiply",
        &[
            &[("a", 0.5), ("b", 3.0)],
            &[("a", 0.25), ("b", -8.0)],
            &[("a", 0.125), ("b", 0.0)],
        ],
    ),
    (
        "divide",
        &[
            &[("a", 0.5), ("b", 4.0)],
            &[("a", 0.75), ("b", -0.5)],
            &[("a", 0.25), ("b", 0.0)],
        ],
    ),
    (
        "min",
        &[
            &[("a", 0.5), ("b", 3.0)],
            &[("a", 0.5), ("b", -3.0)],
            &[("a", 0.0), ("b", 0.0)],
        ],
    ),
    (
        "max",
        &[
            &[("a", 0.5), ("b", 3.0)],
            &[("a", 0.5), ("b", -3.0)],
            &[("a", 1.0), ("b", 1.0)],
        ],
    ),
    (
        "abs",
        &[&[("input", 0.25)], &[("input", 0.75)], &[("input", 0.0)]],
    ),
    (
        "ceil",
        &[&[("input", 0.25)], &[("input", 1.0)], &[("input", 0.0)]],
    ),
    (
        "floor",
        &[&[("input", 0.25)], &[("input", 1.0)], &[("input", 0.0)]],
    ),
    (
        "atan2",
        &[
            &[("x", 0.5), ("y", 0.5)],
            &[("x", 0.25), ("y", -3.0)],
            &[("x", 0.0), ("y", 1.0)],
        ],
    ),
    (
        "lerp",
        &[
            &[("a", 0.25), ("b", 4.0), ("t", 0.5)],
            &[("a", 0.75), ("b", -2.0), ("t", 0.0)],
            &[("a", 0.5), ("b", 1.0), ("t", 1.0)],
        ],
    ),
    (
        "modulo",
        &[
            &[("a", 0.75), ("b", 0.5)],
            &[("a", 0.75), ("b", -0.5)],
            &[("a", 0.25), ("b", 0.0)],
        ],
    ),
    (
        "power",
        &[
            &[("base", 0.5), ("exponent", 2.0)],
            &[("base", 0.25), ("exponent", 0.5)],
            &[("base", 0.0), ("exponent", 3.0)],
        ],
    ),
    (
        "pythagorean",
        &[
            &[("a", 0.75), ("b", 1.0)],
            &[("a", 0.5), ("b", -12.0)],
            &[("a", 0.0), ("b", 0.0)],
        ],
    ),
    (
        "smoothstep",
        &[
            &[("input", 0.5), ("edgeA", 0.0), ("edgeB", 1.0)],
            &[("input", 0.25), ("edgeA", 1.0), ("edgeB", -1.0)],
            &[("input", 0.75), ("edgeA", 0.5), ("edgeB", 0.5)],
        ],
    ),
    (
        "threshold",
        &[
            &[("input", 0.5), ("threshold", 0.5), ("smooth", 0.01)],
            &[("input", 0.75), ("threshold", 0.5), ("smooth", 0.5)],
            &[("input", 0.25), ("threshold", 0.5), ("smooth", 0.0)],
        ],
    ),
    (
        "sine",
        &[
            &[
                ("input", 0.25),
                ("frequency", 1.0),
                ("phase", 0.0),
                ("amplitude", 2.0),
            ],
            &[
                ("input", 0.75),
                ("frequency", 2.0),
                ("phase", -0.5),
                ("amplitude", 1.0),
            ],
            &[
                ("input", 0.0),
                ("frequency", 0.5),
                ("phase", 1.5),
                ("amplitude", 3.0),
            ],
        ],
    ),
    (
        "cosine",
        &[
            &[
                ("input", 0.25),
                ("frequency", 1.0),
                ("phase", 0.0),
                ("amplitude", 2.0),
            ],
            &[
                ("input", 0.5),
                ("frequency", 3.0),
                ("phase", -0.75),
                ("amplitude", 2.5),
            ],
            &[
                ("input", 1.0),
                ("frequency", 0.01),
                ("phase", -2.0),
                ("amplitude", 4.0),
            ],
        ],
    ),
    (
        "reframerange",
        &[
            &[
                ("input", 0.5),
                ("inMin", 0.0),
                ("inMax", 1.0),
                ("outMin", 0.0),
                ("outMax", 10.0),
            ],
            &[
                ("input", 0.25),
                ("inMin", 0.0),
                ("inMax", 0.5),
                ("outMin", 4.0),
                ("outMax", -4.0),
            ],
            &[
                ("input", 1.0),
                ("inMin", 0.0),
                ("inMax", 1.0),
                ("outMin", -6.0),
                ("outMax", 6.0),
            ],
        ],
    ),
    (
        "sliderule",
        &[&[("input", 0.5)], &[("input", 0.0)], &[("input", 1.0)]],
    ),
];

/// What the node's `eval` publishes on these values: a headless app, one tick, one read.
fn diamond_value(slug: &'static str, values: &[(&str, f32)]) -> f64 {
    let mut app = App::headless();
    let workspace = app.graph().default_workspace();
    app.apply(Command::AddNode {
        slug,
        at: emath::Pos2::ZERO,
        workspace,
    })
    .expect("in the registry");
    let id = app
        .graph()
        .iter()
        .map(|(id, _)| id)
        .max()
        .expect("just added");
    for (key, value) in values {
        let key = nodes::find(slug)
            .and_then(|d| d.input(key))
            .map(|i| i.key)
            .expect("a key of this node");
        app.apply(Command::SetControl {
            node: id,
            key,
            value: ControlValue::Float(*value),
        })
        .expect("a number control");
    }
    app.tick(1.0 / 60.0);
    app.uniform(PortRef::new(id, "output"))
        .expect("a dual node with knobs only publishes its formula")
}

/// What the node's WGSL computes on the same values, measured on the GPU: the first value
/// arrives as a constant field, which keeps the node in circle mode, the rest are knobs, and
/// the node's field goes into a tap's `number` sidechain, so its mean over the grid is its
/// value.
fn circle_reading(slug: &'static str, values: &[(&str, f32)]) -> f32 {
    let mut g = Graph::new();
    let under = add(&mut g, slug);
    let key_of = |key: &str| {
        nodes::find(slug)
            .and_then(|d| d.input(key))
            .map(|i| i.key)
            .expect("a key of this node")
    };
    let (driven, value) = values[0];
    let field = constant_field(&mut g, value);
    g.connect(field, PortRef::new(under, key_of(driven)))
        .expect("a field into the first input");
    let def = nodes::find(slug).expect("in the registry");
    for (key, value) in &values[1..] {
        let (key, value) =
            nodes::coerce_control(def, key, ControlValue::Float(*value), None).expect("a number");
        g.get_mut(under)
            .expect("just added")
            .controls
            .insert(key, value);
    }
    let cb = add(&mut g, "checkerboard");
    let (t, out) = tapped(&mut g, PortRef::new(cb, "output"));
    g.connect(PortRef::new(under, "output"), PortRef::new(t, "number"))
        .expect("the node under test is a field, so it can be measured");
    let s = tap::decode(&slot(tap_words(&g, out, 2)));
    assert_eq!(s.count, 64 * 64, "{slug}: every cell measured");
    s.mean
}

/// **One formula, two implementations, held equal by the GPU.** Every dual node carries its
/// body twice — once as a shader's and once as Rust for the tick — and nothing but this stops
/// the two drifting. The tolerance is 1e-3: the tap's sums are fixed point at 1/65536, so what
/// is left is the difference between two `sin` implementations.
#[test]
fn a_dual_nodes_two_implementations_agree() {
    for (slug, sets) in DUAL_CASES {
        for values in *sets {
            let cpu = diamond_value(slug, values);
            let gpu = circle_reading(slug, values);
            assert!(
                (cpu - f64::from(gpu)).abs() < 1e-3,
                "{slug} {values:?}: the tick says {cpu}, the shader says {gpu}"
            );
        }
    }
}

/// Numbers drawn from a seed, the same on every run.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % n
    }

    fn pick<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.below(of.len())]
    }

    /// An expression `deep` calls deep, over A to D, `i` in a sum, and a few numbers.
    fn expression(&mut self, deep: usize, names: &[&str]) -> String {
        if deep == 0 || self.below(6) == 0 {
            return self.pick(names).to_string();
        }
        let deep = deep - 1;
        match self.below(9) {
            0..=2 => {
                let sign = self.pick(&[
                    "+", "-", "*", "/", "%", "^", "<", ">=", "==", "and", "or", "+", "-", "*",
                ]);
                format!(
                    "({} {sign} {})",
                    self.expression(deep, names),
                    self.expression(deep, names)
                )
            }
            3 | 4 => {
                let f = self.pick(&[
                    "sin", "cos", "tan", "asin", "acos", "atan", "sqrt", "sqr", "exp", "log",
                    "log2", "log10", "abs", "sign", "floor", "ceil", "round", "int", "frac",
                    "saturate", "not", "-", "noise", "hz", "note",
                ]);
                format!("{f}({})", self.expression(deep, names))
            }
            5 | 6 => {
                let f = self.pick(&[
                    "pow", "mod", "min", "max", "step", "atan2", "length", "above", "below",
                    "equal", "noise", "random",
                ]);
                format!(
                    "{f}({}, {})",
                    self.expression(deep, names),
                    self.expression(deep, names)
                )
            }
            7 => {
                let f = self.pick(&["if", "clamp", "mix", "smoothstep", "wrap", "noise"]);
                format!(
                    "{f}({}, {}, {})",
                    self.expression(deep, names),
                    self.expression(deep, names),
                    self.expression(deep, names)
                )
            }
            _ => {
                let f = self.pick(&["sum", "average", "product"]);
                let to = self.pick(&["1", "3", "5", "0", "b"]);
                let with: Vec<&str> = names.iter().copied().chain(["i"]).collect();
                format!("{f}(i, 1, {to}, {})", self.expression(deep.min(2), &with))
            }
        }
    }
}

/// **The language means one thing.** Formulas made at random, over values that sit on the
/// edges its rules are about, are worked out by the tick and by the shader and have to agree.
///
/// The two round apart, so a formula is only held to it where it is steady: one whose answer
/// jumps when its inputs move by a hundred-thousandth of themselves (a floor at a whole number,
/// a tangent at its pole) says nothing about either side. The steady ones are nearly all.
#[test]
fn random_formulas_agree_on_both_sides() {
    use supersilvia::formula::{Dialect, parse};
    const TRIED: usize = 240;
    const EDGES: [f32; 12] = [
        0.0, 1.0, -1.0, 2.0, -2.0, 0.5, -0.3, 3.7, 100.0, -100.0, 0.01, -7.25,
    ];
    // Named before the formula, so that they can be nudged as the inputs are.
    const NUMBERS: [&str; 7] = ["0", "1", "2", "0.5", "0.000001", "1000000", "3"];
    const E: f64 = 1e-5;

    let mut dice = Dice(11);
    let mut compared = 0;
    for _ in 0..TRIED {
        let names = ["a", "b", "c", "d", "n0", "n1", "n2", "n3", "n4", "n5", "n6"];
        let body = dice.expression(4, &names);
        let text = |by: f64| {
            let text: String = NUMBERS
                .iter()
                .enumerate()
                .map(|(i, n)| match by {
                    0.0 => format!("n{i} = {n}\n"),
                    _ => format!("n{i} = {n} * {} + {}\n", 1.0 + by, by * 0.01),
                })
                .collect();
            text + &format!("r = {body}\n0.5 + 0.5 * r / (1 + abs(r))")
        };
        let values = [
            [0.0, 0.25, 0.625, 1.0][dice.below(4)],
            EDGES[dice.below(12)],
            EDGES[dice.below(12)],
            EDGES[dice.below(12)],
        ];
        let with = |numbers: f64, by: [f64; 4]| {
            let program = parse(&text(numbers), Dialect::Number)
                .unwrap_or_else(|f| panic!("{}: {f:?}", text(numbers)));
            program.eval(
                0,
                &|i| f64::from(values[i]) * (1.0 + by[i]) + by[i] * 0.01,
                (0, 1),
                &mut supersilvia::formula::Scratch::default(),
            )
        };
        let cpu = with(0.0, [0.0; 4]);
        assert!((0.0..=1.0).contains(&cpu), "{body} gave {cpu}");
        let steady = [
            (E, [E, -E, E, -E]),
            (-E, [-E, E, E, E]),
            (0.0, [E; 4]),
            (E, [0.0; 4]),
            (-E, [-E, -E, E, -E]),
        ]
        .into_iter()
        .all(|(numbers, by)| (with(numbers, by) - cpu).abs() < 2e-4);
        let text = text(0.0);

        let mut g = Graph::new();
        let under = add(&mut g, "formula");
        g.write_formula(under, "formula", &text).expect("a formula");
        let field = constant_field(&mut g, values[0]);
        g.connect(field, PortRef::new(under, "a")).unwrap();
        for (key, value) in [("b", values[1]), ("c", values[2]), ("d", values[3])] {
            set(&mut g, under, key, value);
        }
        let cb = add(&mut g, "checkerboard");
        let (t, out) = tapped(&mut g, PortRef::new(cb, "output"));
        g.connect(PortRef::new(under, "output"), PortRef::new(t, "number"))
            .unwrap();
        let s = tap::decode(&slot(tap_words(&g, out, 2)));
        assert_eq!(s.count, 64 * 64);
        assert!((-0.001..=1.001).contains(&s.mean), "{text}: {}", s.mean);
        if steady {
            compared += 1;
            assert!(
                (cpu - f64::from(s.mean)).abs() < 1e-3,
                "{text}\n{values:?}: the tick says {cpu}, the shader says {}",
                s.mean
            );
        }
    }
    println!("{compared} of {TRIED} compared");
    assert!(compared * 10 > TRIED * 7, "{compared} of {TRIED} steady");
}

/// And the family is the whole family: a dual node nobody added to `DUAL_CASES` would go
/// unchecked.
#[test]
fn every_dual_output_in_the_registry_is_covered() {
    for def in nodes::REGISTRY {
        for p in def.outputs.iter().filter(|p| p.eval.is_some()) {
            assert!(
                DUAL_CASES.iter().any(|(slug, _)| *slug == def.slug),
                "{}.{}: a dual output with no equivalence case",
                def.slug,
                p.key,
            );
        }
    }
}

// --------------------------------------------------------------- published values, drawn

/// A headless app with no GPU, and a way to add a node to its workspace.
fn app_adding() -> (App, impl FnMut(&mut App, &'static str) -> NodeId) {
    let app = App::headless();
    let workspace = app.graph().default_workspace();
    let add = move |app: &mut App, slug: &'static str| {
        app.apply(Command::AddNode {
            slug,
            at: emath::Pos2::ZERO,
            workspace,
        })
        .unwrap();
        app.graph().iter().map(|(id, _)| id).max().unwrap()
    };
    (app, add)
}

/// `out` of `app`'s graph drawn at `size` with the uniforms the app's own frame job resolved,
/// on a renderer of its own, and its pixels as RGBA8. Every value the WGSL module reads is one
/// the job names: the two targets agree on uniform names.
fn drawn_with_the_apps_uniforms(app: &mut App, out: NodeId, size: (u32, u32)) -> Vec<[u8; 4]> {
    let job_of = app.build_frame_job();
    let uniforms = job_of
        .outputs
        .iter()
        .find(|o| o.node == out)
        .expect("an Output")
        .uniforms
        .clone();
    let shader = module_of(app.graph(), out);
    for (name, provider) in &shader.uniforms {
        if provider.ty() != UniformType::Sampler2D {
            assert!(
                uniforms.iter().any(|(n, _)| n == name),
                "{name} is resolved by the app's job"
            );
        }
    }
    let gpu = gpu::gpu();
    let mut renderer = Renderer::new(gpu.clone()).expect("renderer");
    let outputs = |send: bool, mode| vec![job(out, size, &shader, send, mode, uniforms.clone())];
    link_all(&mut renderer, &outputs);
    renderer.draw(&tick(0.0, outputs(false, DRAW)));
    drain(&gpu);
    rgba_of(&gpu, &renderer.texture_of(out).expect("drawn"))
}

/// A `color` node's published color reaches the shader as the `vec4f` it is: a checkerboard
/// whose two squares are both fed from one `color` renders in that one color, every pixel. The
/// uniform is resolved through `App`, whose tick is what puts the color in the map at all.
#[test]
fn a_published_color_paints_the_frame() {
    const PINK: [f32; 4] = [1.0, 0.0, 0.5, 1.0];
    let (mut app, mut add) = app_adding();
    let color = add(&mut app, "color");
    let cb = add(&mut app, "checkerboard");
    let out = add(&mut app, "output");
    for key in ["color1", "color2"] {
        app.apply(Command::Connect {
            from: PortRef::new(color, "output"),
            to: PortRef::new(cb, key),
        })
        .unwrap();
    }
    app.apply(Command::Connect {
        from: PortRef::new(cb, "output"),
        to: PortRef::new(out, "input"),
    })
    .unwrap();
    app.apply(Command::SetControl {
        node: color,
        key: "color",
        value: ControlValue::Color(PINK),
    })
    .unwrap();
    app.tick(1.0 / 60.0);
    let body = module_of(app.graph(), out).body.clone();
    assert!(
        body.contains(&format!("u_color_color{color}_output: vec4f,")),
        "the published color is a vec4f in the module:\n{body}"
    );
    for p in drawn_with_the_apps_uniforms(&mut app, out, (32, 32)) {
        assert_eq!(p, [255, 0, 128, 255], "every pixel is the published color");
    }
}

/// `decompose::hsl` is a transcription of three rows of the conversion table, held to the
/// shader's: one `color` read through `hue`, `saturation` and `lightness` into an `rgba`'s
/// three channels, and the pixel compared with what the Rust returns for the same color.
#[test]
fn the_cpu_hsl_is_the_same_formula_the_shader_runs() {
    const COLORS: [[f32; 4]; 5] = [
        [1.0, 0.25, 0.1, 1.0],
        [0.2, 0.9, 0.3, 1.0],
        [0.1, 0.3, 0.95, 1.0],
        [0.6, 0.6, 0.6, 1.0],
        [0.95, 0.1, 0.8, 1.0],
    ];
    let (mut app, mut add) = app_adding();
    let color = add(&mut app, "color");
    let hue = add(&mut app, "hue");
    let saturation = add(&mut app, "saturation");
    let lightness = add(&mut app, "lightness");
    let rgba = add(&mut app, "rgba");
    let out = add(&mut app, "output");
    for node in [hue, saturation, lightness] {
        app.apply(Command::Connect {
            from: PortRef::new(color, "output"),
            to: PortRef::new(node, "input"),
        })
        .unwrap();
    }
    for (node, key) in [(hue, "r"), (saturation, "g"), (lightness, "b")] {
        app.apply(Command::Connect {
            from: PortRef::new(node, "output"),
            to: PortRef::new(rgba, key),
        })
        .unwrap();
    }
    app.apply(Command::Connect {
        from: PortRef::new(rgba, "output"),
        to: PortRef::new(out, "input"),
    })
    .unwrap();

    for want in COLORS {
        app.apply(Command::SetControl {
            node: color,
            key: "color",
            value: ControlValue::Color(want),
        })
        .unwrap();
        app.tick(1.0 / 60.0);
        let pixel = drawn_with_the_apps_uniforms(&mut app, out, (4, 4))[0];
        let shaded = [pixel[0], pixel[1], pixel[2]].map(|c| f32::from(c) / 255.0);
        let cpu = nodes::decompose::hsl(want);
        for (i, name) in ["hue", "saturation", "lightness"].into_iter().enumerate() {
            assert!(
                (shaded[i] - cpu[i]).abs() < 1.0 / 255.0 + 1e-4,
                "{name} of {want:?}: shader {} against cpu {}",
                shaded[i],
                cpu[i],
            );
        }
    }
}

// ----------------------------------------------------------------------------- the probe

/// The probe counts exactly: a 3x3 blur runs its input nine times per pixel, so over the
/// probe's pixels the checkerboard is counted nine times as often as the blur, and the blur's
/// call site counts every one of its nine calls.
#[test]
fn a_probe_counts_a_blurs_nine_taps_exactly() {
    let mut g = Graph::new();
    let cb = add(&mut g, "checkerboard");
    let blur = add(&mut g, "blur");
    g.get_mut(blur)
        .unwrap()
        .options
        .insert("size", "3x3".into());
    let out = add(&mut g, "output");
    g.connect(PortRef::new(cb, "output"), PortRef::new(blur, "input"))
        .unwrap();
    g.connect(PortRef::new(blur, "output"), PortRef::new(out, "input"))
        .unwrap();
    let shader = module_of(&g, out);
    let probe = Arc::new(wgsl::build_probe(&g, out).expect("connected"));
    assert!(probe.diagnostics.is_empty(), "{:?}", probe.diagnostics);
    let values = resolve(&g, &shader, &|_| 0.0);
    let probe_values = resolve(&g, &probe, &|_| 0.0);

    let gpu = gpu::gpu();
    let mut renderer = Renderer::new(gpu.clone()).expect("renderer");
    let frame = |first: bool| FrameJob {
        probes: vec![ProbeJob {
            output: out,
            shader: first.then(|| Arc::clone(&probe)),
            source: compile::source_hash(&probe.body),
            uniforms: probe_values.clone(),
            taps: probe.taps.len(),
        }],
        ..tick(
            0.0,
            vec![job(out, (64, 64), &shader, first, DRAW, values.clone())],
        )
    };
    // The probe links on a linker of its own and is read back a tick after it draws, so the
    // first reading is waited for by the clock rather than counted in ticks.
    renderer.draw(&frame(true));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let words = loop {
        drain(&gpu);
        renderer.draw(&frame(false));
        assert_eq!(renderer.errors.get(&out), None);
        if let Some((_, w)) = renderer.take_probes().pop() {
            break w;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the probe read nothing back"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    let count = |id| {
        let slot = probe
            .taps
            .iter()
            .position(|(n, k)| *n == id && *k == TapKind::Evaluations)
            .unwrap();
        words[slot * TAP_WORDS + EVAL_WORD]
    };
    let pixels = PROBE.0 * PROBE.1;
    assert_eq!(count(blur), pixels, "the blur runs once per probe pixel");
    assert_eq!(count(cb), 9 * pixels, "and its input nine times");
    let site = probe
        .taps
        .iter()
        .position(|(n, k)| *n == blur && *k == TapKind::Taps("input"))
        .expect("the blur's call site has a slot");
    assert_eq!(
        words[site * TAP_WORDS + EVAL_WORD],
        9 * pixels,
        "the call site counts every one of the blur's nine calls"
    );
}

// ------------------------------------------------------------------- premultiplied colors

/// An `rgba` of `rgb` at alpha `a`: a color the shader builds, so nothing on the CPU converts
/// it on the way in.
fn solid(g: &mut Graph, rgb: [f32; 3], a: f32) -> NodeId {
    let n = add(g, "rgba");
    for (key, value) in [("r", rgb[0]), ("g", rgb[1]), ("b", rgb[2]), ("a", a)] {
        set(g, n, key, value);
    }
    n
}

/// `node`'s `port` into a new Output: the Output.
fn shown(g: &mut Graph, node: NodeId, port: &'static str) -> NodeId {
    let out = add(g, "output");
    g.connect(PortRef::new(node, port), PortRef::new(out, "input"))
        .unwrap();
    out
}

/// **RGBA and HSLA premultiply what they build**: half-transparent red is half red at half
/// alpha, and an Alpha of zero is transparent black whatever the channels say.
#[test]
fn a_color_built_from_numbers_is_premultiplied() {
    for (rgb, a, expected) in [
        ([1.0, 0.0, 0.0], 0.5, [128, 0, 0, 128]),
        ([1.0, 1.0, 1.0], 0.0, [0, 0, 0, 0]),
        ([0.5, 1.0, 0.25], 1.0, [128, 255, 64, 255]),
    ] {
        let mut g = Graph::new();
        let color = solid(&mut g, rgb, a);
        let out = shown(&mut g, color, "output");
        for p in rendered(&g, out, 4) {
            assert_eq!(p, expected, "rgba {rgb:?} at alpha {a}");
        }
    }
    let mut g = Graph::new();
    let color = add(&mut g, "hsla");
    for (key, value) in [("h", 0.0), ("s", 1.0), ("l", 0.5), ("a", 0.5)] {
        set(&mut g, color, key, value);
    }
    let out = shown(&mut g, color, "output");
    for p in rendered(&g, out, 4) {
        assert_eq!(p, [128, 0, 0, 128], "hsla red at half alpha");
    }
}

/// **A number read out of a color is the color's own**: every conversion of a
/// half-transparent color reads what it reads of the same color opaque, and `alpha` reads
/// the alpha. Each is drawn through an opaque `rgba`'s red.
#[test]
fn a_conversion_reads_the_colors_own_channels() {
    const RGB: [f32; 3] = [1.0, 0.5, 0.25];
    let read = |slug: &str, port: &'static str, a: f32| {
        let mut g = Graph::new();
        let color = solid(&mut g, RGB, a);
        let under = add(&mut g, slug);
        let carrier = add(&mut g, "rgba");
        let out = add(&mut g, "output");
        g.connect(PortRef::new(color, "output"), PortRef::new(under, "input"))
            .unwrap();
        g.connect(PortRef::new(under, port), PortRef::new(carrier, "r"))
            .unwrap();
        g.connect(PortRef::new(carrier, "output"), PortRef::new(out, "input"))
            .unwrap();
        red_at(&rendered(&g, out, 4), 4, 2, 2)
    };
    assert_eq!(
        read("red", "output", 0.5),
        255,
        "red of half-transparent red"
    );
    assert_eq!(read("channelsplitter", "r", 0.5), 255);
    assert_eq!(read("alpha", "output", 0.5), 128);
    for conversion in nodes::decompose::CONVERSIONS {
        if conversion.slug == "alpha" {
            continue;
        }
        let opaque = read(conversion.slug, "output", 1.0);
        let half = read(conversion.slug, "output", 0.5);
        assert!(
            opaque.abs_diff(half) <= 1,
            "{}: {half} at half alpha, {opaque} opaque",
            conversion.slug
        );
    }
}

/// A sample publishes the color's own channels, and its alpha beside them.
#[test]
fn a_sample_reads_the_colors_own_channels() {
    let mut g = Graph::new();
    let color = solid(&mut g, [1.0, 0.5, 0.25], 0.5);
    let s = add(&mut g, "sample");
    let out = add(&mut g, "output");
    g.connect(PortRef::new(color, "output"), PortRef::new(s, "input"))
        .unwrap();
    g.connect(PortRef::new(s, "output"), PortRef::new(out, "input"))
        .unwrap();
    let read = sample::decode(&slot(tap_words(&g, out, 2))).expect("the point was measured");
    assert_eq!(read, [1.0, 0.5, 0.25, 0.5]);
}

/// A tap measures the color's own channels: its picked quantity and its mean color are those
/// of the same color opaque.
#[test]
fn a_tap_reads_the_colors_own_channels() {
    let mut g = Graph::new();
    let color = solid(&mut g, [1.0, 0.5, 0.25], 0.5);
    let (t, out) = tapped(&mut g, PortRef::new(color, "output"));
    g.get_mut(t)
        .unwrap()
        .options
        .insert("measure", "red".to_string());
    let s = tap::decode(&slot(tap_words(&g, out, 2)));
    assert_eq!(s.count, 64 * 64);
    assert_eq!(s.mean, 1.0, "the red of half-transparent red is one");
    let [r, g_, b, a] = s.color;
    assert!(
        (r - 1.0).abs() < 1e-3 && (g_ - 0.5).abs() < 1e-3 && (b - 0.25).abs() < 1e-3,
        "the mean color is the color's own: {:?}",
        s.color
    );
    assert_eq!(a, 1.0, "and opaque");
}

/// A node that reads its input more than once: the slug, the port drawn, its controls and
/// its options.
type SampledCase = (
    &'static str,
    &'static str,
    &'static [(&'static str, f32)],
    &'static [(&'static str, &'static str)],
);

/// **A color assembled from several samples stays premultiplied.** A checkerboard of opaque
/// red and transparent black puts an edge of alpha under every node that takes a channel
/// from one sample and the alpha from another, or measures an edge and paints it with the
/// center's alpha: no channel of any pixel may exceed its alpha.
#[test]
fn a_color_assembled_from_several_samples_never_exceeds_its_alpha() {
    const SIZE: u32 = 32;
    let cases: &[SampledCase] = &[
        (
            "glitch",
            "color",
            &[("intensity", 1.0), ("rgbSplit", 0.1)],
            &[],
        ),
        ("chromaticaberration", "output", &[("offset", 0.1)], &[]),
        (
            "chromaticaberration",
            "output",
            &[("offset", 0.1)],
            &[("mode", "linear")],
        ),
        ("edgedetection", "output", &[], &[]),
        (
            "edgedetection",
            "output",
            &[],
            &[("mode", "laplacian_gray")],
        ),
        ("kuwahara", "color", &[], &[("size", "5x5")]),
        ("emboss", "output", &[], &[]),
        ("sharpen", "color", &[("amount", 4.0)], &[]),
        ("dilate", "color", &[("radius", 0.05)], &[]),
    ];
    for (slug, output, controls, options) in cases {
        let mut g = Graph::new();
        let cb = add(&mut g, "checkerboard");
        set_color(&mut g, cb, "color1", [1.0, 0.0, 0.0, 1.0]);
        set_color(&mut g, cb, "color2", [0.0, 0.0, 0.0, 0.0]);
        let under = add(&mut g, slug);
        g.connect(PortRef::new(cb, "output"), PortRef::new(under, "input"))
            .unwrap();
        for (key, value) in *controls {
            set(&mut g, under, key, *value);
        }
        for (key, value) in *options {
            g.get_mut(under)
                .unwrap()
                .options
                .insert(key, (*value).to_string());
        }
        let out = shown(&mut g, under, output);
        for (i, p) in rendered(&g, out, SIZE).iter().enumerate() {
            assert!(
                p[..3].iter().all(|c| *c <= p[3]),
                "{slug} {options:?}, pixel {i}: {p:?} has a channel above its alpha"
            );
        }
    }
}

/// `slug` with `input` cabled into each of `ports`, `controls` and `options` set, drawn from
/// its `output` port at 8x8.
fn through(
    slug: &str,
    ports: &[&'static str],
    output: &'static str,
    controls: &[(&'static str, f32)],
    options: &[(&'static str, &'static str)],
    rgb: [f32; 3],
    a: f32,
) -> Vec<[u8; 4]> {
    let mut g = Graph::new();
    let color = solid(&mut g, rgb, a);
    let under = add(&mut g, slug);
    for port in ports {
        g.connect(PortRef::new(color, "output"), PortRef::new(under, port))
            .unwrap();
    }
    for (key, value) in controls {
        set(&mut g, under, key, *value);
    }
    for (key, value) in options {
        g.get_mut(under)
            .unwrap()
            .options
            .insert(key, (*value).to_string());
    }
    let out = shown(&mut g, under, output);
    rendered(&g, out, 8)
}

/// A node's map, one case per row: the slug, the ports the color goes into, the port drawn,
/// its controls and its options.
type MapCase = (
    &'static str,
    &'static [&'static str],
    &'static str,
    &'static [(&'static str, f32)],
    &'static [(&'static str, &'static str)],
);

const MAPS: &[MapCase] = &[
    (
        "contrast",
        &["input"],
        "output",
        &[("contrast", 1.5), ("brightness", 0.1)],
        &[],
    ),
    ("gamma", &["input"], "output", &[("gamma", 2.0)], &[]),
    (
        "levels",
        &["input"],
        "output",
        &[
            ("inBlack", 0.1),
            ("inWhite", 0.9),
            ("gamma", 1.5),
            ("outBlack", 0.05),
            ("outWhite", 0.95),
        ],
        &[],
    ),
    ("invert", &["input"], "output", &[("mix", 0.75)], &[]),
    ("posterize", &["input"], "output", &[("levels", 3.0)], &[]),
    ("colorize", &["input"], "output", &[], &[]),
    ("colormapping", &["input"], "color", &[], &[]),
    (
        "colorshift",
        &["input"],
        "output",
        &[("hue", 0.25), ("saturation", 1.5), ("value", 0.8)],
        &[],
    ),
    ("saturate", &["input"], "output", &[("amount", 1.5)], &[]),
    ("vibrance", &["input"], "output", &[("amount", 0.5)], &[]),
    ("palette", &["input"], "c", &[("lSpread", 0.5)], &[]),
    ("wavefold", &["input"], "output", &[("drive", 3.0)], &[]),
    (
        "wavefold",
        &["input"],
        "output",
        &[("drive", 3.0)],
        &[("channel", "luminance")],
    ),
    ("halftone", &["input"], "color", &[], &[("mode", "cmyk")]),
    ("halftone", &["input"], "color", &[], &[("mode", "rgb")]),
    ("emboss", &["input"], "output", &[], &[]),
    ("lyapunov", &["foreground", "background"], "color", &[], &[]),
];

/// **A color map on a half-transparent color is the map on the opaque color, at half
/// strength**: each node in [`MAPS`] does its work on the color's own channels and
/// premultiplies what it hands back, so a half-transparent input draws the opaque answer
/// scaled by its alpha, and never a channel above it.
#[test]
fn a_color_map_on_a_transparent_color_is_the_opaque_map_scaled_by_alpha() {
    const RGB: [f32; 3] = [0.8, 0.45, 0.2];
    for (slug, ports, output, controls, options) in MAPS {
        let opaque = through(slug, ports, output, controls, options, RGB, 1.0);
        let half = through(slug, ports, output, controls, options, RGB, 0.5);
        for (i, (o, h)) in opaque.iter().zip(&half).enumerate() {
            for c in 0..4 {
                let expected = f32::from(o[c]) * 0.5;
                assert!(
                    (f32::from(h[c]) - expected).abs() <= 1.0,
                    "{slug} {options:?}, pixel {i}: {h:?} at half alpha against {o:?} opaque"
                );
            }
        }
    }
}

/// `invert` of half-transparent white is half-transparent black: what is inverted is the
/// color's own white, not the gray its premultiplied channels hold.
#[test]
fn inverting_half_transparent_white_reads_transparent_black() {
    for p in through("invert", &["input"], "output", &[], &[], [1.0; 3], 0.5) {
        assert_eq!(p, [0, 0, 0, 128]);
    }
}

// ------------------------------------------- slope, offset, ramp and streaks

/// [`rendered`], with every color list a CPU half publishes read from `colors`, straight.
fn rendered_colors(g: &Graph, out: NodeId, size: u32, colors: &[[f32; 4]]) -> Vec<[u8; 4]> {
    let shader = module_of(g, out);
    let values: Vec<_> = resolve(g, &shader, &|_| 0.0)
        .into_iter()
        .map(|(name, value)| match value {
            UniformValue::ColorList(_) => (
                name,
                UniformValue::ColorList(
                    colors
                        .iter()
                        .map(|c| supersilvia::nodes::alpha::premultiply(*c))
                        .collect(),
                ),
            ),
            other => (name, other),
        })
        .collect();
    let gpu = gpu::gpu();
    let mut renderer = Renderer::new(gpu.clone()).expect("renderer");
    let outputs =
        |send: bool, mode| vec![job(out, (size, size), &shader, send, mode, values.clone())];
    link_all(&mut renderer, &outputs);
    renderer.draw(&tick(0.0, outputs(false, DRAW)));
    drain(&gpu);
    rgba_of(&gpu, &renderer.texture_of(out).expect("drawn"))
}

/// A field `x · across + y · up` of the world's own coordinates.
fn tilted_field(g: &mut Graph, across: f32, up: f32) -> PortRef {
    let world = add(g, "worldcoordinates");
    let sum = add(g, "add");
    for (axis, scale, input) in [("x", across, "a"), ("y", up, "b")] {
        let times = add(g, "multiply");
        set(g, times, "b", scale);
        g.connect(PortRef::new(world, axis), PortRef::new(times, "a"))
            .unwrap();
        g.connect(PortRef::new(times, "output"), PortRef::new(sum, input))
            .unwrap();
    }
    PortRef::new(sum, "output")
}

fn close(a: u8, b: u8, within: u8) -> bool {
    a.abs_diff(b) <= within
}

/// Whether each of the first `n` channels of `got` is within two of `want`'s.
fn is(got: [u8; 4], want: [u8; 4], what: &str) {
    assert!(
        (0..4).all(|c| close(got[c], want[c], 2)),
        "{what}: {got:?}, not {want:?}"
    );
}

/// A plane's slope is its constant, along each axis: a field rising 0.5 per unit of X and
/// 0.25 per unit of Y reads those two, whatever the Distance.
#[test]
fn the_slope_of_a_linear_ramp_is_its_constant() {
    const SIZE: usize = 16;
    for distance in [0.01, 0.1, 0.4] {
        let mut g = Graph::new();
        let field = tilted_field(&mut g, 0.5, 0.25);
        let slope = add(&mut g, "slope");
        set(&mut g, slope, "distance", distance);
        g.connect(field, PortRef::new(slope, "input")).unwrap();
        let rgba = add(&mut g, "rgba");
        let out = add(&mut g, "output");
        g.connect(PortRef::new(slope, "x"), PortRef::new(rgba, "r"))
            .unwrap();
        g.connect(PortRef::new(slope, "y"), PortRef::new(rgba, "g"))
            .unwrap();
        g.connect(PortRef::new(rgba, "output"), PortRef::new(out, "input"))
            .unwrap();
        let pixels = rendered(&g, out, SIZE as u32);
        for (x, y) in [(2, 3), (8, 8), (13, 12)] {
            let p = pixels[y * SIZE + x];
            assert!(close(p[0], 128, 2), "d {distance} X at ({x}, {y}): {p:?}");
            assert!(close(p[1], 64, 2), "d {distance} Y at ({x}, {y}): {p:?}");
        }
    }
}

/// Offset by a constant is Translate by its negative, and Amount only scales it.
#[test]
fn offset_by_a_constant_is_translate_by_its_negative() {
    const SIZE: u32 = 32;
    let through = |slug: &str, controls: &[(&'static str, f32)]| {
        let mut g = Graph::new();
        let board = add(&mut g, "checkerboard");
        set(&mut g, board, "frequency", 6.0);
        let node = add(&mut g, slug);
        for (key, value) in controls {
            set(&mut g, node, key, *value);
        }
        let out = add(&mut g, "output");
        g.connect(PortRef::new(board, "output"), PortRef::new(node, "input"))
            .unwrap();
        g.connect(PortRef::new(node, "output"), PortRef::new(out, "input"))
            .unwrap();
        rendered(&g, out, SIZE)
    };
    let translated = through("translate", &[("x", -0.3), ("y", 0.2)]);
    assert!(
        differ(&translated, &through("translate", &[])) > 100,
        "the shift moves the board"
    );
    assert_eq!(
        through("offset", &[("x", 0.3), ("y", -0.2), ("amount", 1.0)]),
        translated
    );
    assert_eq!(
        through("offset", &[("x", 0.15), ("y", -0.1), ("amount", 2.0)]),
        translated,
        "Amount scales the fields"
    );
}

/// A Ramp over `colors` at `t`, under the two options, read at the middle of a small frame.
///
/// A color list needs a producer to be cabled from; an HSLA over a Range stands in for one,
/// and the harness swaps the list it publishes for `colors`.
fn ramp_at(interpolation: &str, ends: &str, t: f32, colors: &[[f32; 4]]) -> [u8; 4] {
    let mut g = Graph::new();
    let ramp = add(&mut g, "ramp");
    set(&mut g, ramp, "t", t);
    let out = add(&mut g, "output");
    let range = add(&mut g, "range");
    let hsla = add(&mut g, "hsla");
    g.connect(PortRef::new(range, "list"), PortRef::new(hsla, "h"))
        .unwrap();
    g.connect(PortRef::new(hsla, "output"), PortRef::new(ramp, "colors"))
        .unwrap();
    for (key, value) in [("interpolation", interpolation), ("ends", ends)] {
        g.get_mut(ramp)
            .unwrap()
            .options
            .insert(key, value.to_string());
    }
    g.connect(PortRef::new(ramp, "output"), PortRef::new(out, "input"))
        .unwrap();
    rendered_colors(&g, out, 8, colors)[4 * 8 + 4]
}

const THREE: [[f32; 4]; 3] = [
    [1.0, 0.0, 0.0, 1.0],
    [0.0, 1.0, 0.0, 1.0],
    [0.0, 0.0, 1.0, 1.0],
];
const STOP_RED: [u8; 4] = [255, 0, 0, 255];
const STOP_GREEN: [u8; 4] = [0, 255, 0, 255];
const STOP_BLUE: [u8; 4] = [0, 0, 255, 255];

/// 0 is the first color and 1 the last, under every interpolation, and Steps give each color
/// its third.
#[test]
fn a_ramp_walks_the_list_from_the_first_color_to_the_last() {
    for interpolation in ["smooth", "linear"] {
        let at = |t| ramp_at(interpolation, "clamp", t, &THREE);
        is(at(0.0), STOP_RED, "0 is the first");
        is(at(0.5), STOP_GREEN, "half is the middle one of three");
        is(at(1.0), STOP_BLUE, "1 is the last");
        is(at(-3.0), STOP_RED, "clamped below");
        is(at(7.0), STOP_BLUE, "clamped above");
        is(
            at(0.25),
            [128, 128, 0, 255],
            "a quarter is between the first two",
        );
    }
    // An eighth is a quarter of the way along the first stretch: a lerp is there, and a
    // smoothstep is held back.
    is(
        ramp_at("linear", "clamp", 0.125, &THREE),
        [191, 64, 0, 255],
        "linear",
    );
    is(
        ramp_at("smooth", "clamp", 0.125, &THREE),
        [215, 40, 0, 255],
        "smooth",
    );
    let steps = |t| ramp_at("steps", "clamp", t, &THREE);
    is(steps(0.0), STOP_RED, "steps, first");
    is(steps(0.3), STOP_RED, "steps, still the first");
    is(steps(0.5), STOP_GREEN, "steps, middle");
    is(steps(0.99), STOP_BLUE, "steps, last");
    is(steps(1.0), STOP_BLUE, "steps at 1 stay on the last");
}

/// Under Cycle the list is a ring: 1 is the first color again, and the last glides into it.
#[test]
fn a_cycling_ramp_closes_on_its_first_color() {
    for interpolation in ["smooth", "linear"] {
        let at = |t| ramp_at(interpolation, "cycle", t, &THREE);
        is(at(0.0), STOP_RED, "0 is the first");
        is(at(1.0), STOP_RED, "1 is the first again");
        is(at(2.0), STOP_RED, "and every whole number");
        is(at(1.0 / 3.0 + 0.001), STOP_GREEN, "a third is the second");
        is(at(2.0 / 3.0 + 0.001), STOP_BLUE, "two thirds is the third");
        is(at(-1.0 / 3.0), STOP_BLUE, "below zero runs backwards round");
    }
    is(
        ramp_at("linear", "cycle", 5.0 / 6.0, &THREE),
        [128, 0, 128, 255],
        "between the last and the first",
    );
    let steps = |t| ramp_at("steps", "cycle", t, &THREE);
    is(steps(0.5), STOP_GREEN, "steps, middle");
    is(steps(0.99), STOP_BLUE, "steps, last");
    is(steps(1.0), STOP_RED, "steps at 1 are the first again");
}

/// A transparent stop fades by premultiplied blending: halfway from opaque red to nothing is
/// red at half alpha, not a gray.
#[test]
fn a_ramp_blends_premultiplied() {
    let got = ramp_at(
        "linear",
        "clamp",
        0.5,
        &[[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 0.0]],
    );
    is(got, [128, 0, 0, 128], "half way to nothing");
}

/// A Ramp with nothing cabled into Colors walks its built-in five, ends included.
#[test]
fn an_uncabled_ramp_walks_the_built_in_colors() {
    let default = supersilvia::nodes::ramp::DEFAULT;
    let byte = |c: f32| (c * 255.0).round() as u8;
    for (t, stop) in [(0.0, 0), (0.25, 1), (0.5, 2), (0.75, 3), (1.0, 4)] {
        let mut g = Graph::new();
        let ramp = add(&mut g, "ramp");
        set(&mut g, ramp, "t", t);
        let out = add(&mut g, "output");
        g.connect(PortRef::new(ramp, "output"), PortRef::new(out, "input"))
            .unwrap();
        let got = rendered(&g, out, 8)[4 * 8 + 4];
        let [r, g, b] = default[stop].map(byte);
        is(got, [r, g, b, 255], &format!("stop {stop}"));
    }
}

/// The picture Streaks combs, with a direction field of two knobs, at 32 square.
fn streaked(checkerboard: bool, x: f32, y: f32, samples: &str) -> Vec<[u8; 4]> {
    let mut g = Graph::new();
    let source = if checkerboard {
        let board = add(&mut g, "checkerboard");
        set(&mut g, board, "frequency", 4.0);
        PortRef::new(board, "output")
    } else {
        let world = add(&mut g, "worldcoordinates");
        let gray = add(&mut g, "rgba");
        for channel in ["r", "g", "b"] {
            g.connect(PortRef::new(world, "y"), PortRef::new(gray, channel))
                .unwrap();
        }
        PortRef::new(gray, "output")
    };
    let streaks = add(&mut g, "streaks");
    set(&mut g, streaks, "x", x);
    set(&mut g, streaks, "y", y);
    set(&mut g, streaks, "length", 0.5);
    g.get_mut(streaks)
        .unwrap()
        .options
        .insert("samples", samples.to_string());
    let out = add(&mut g, "output");
    g.connect(source, PortRef::new(streaks, "input")).unwrap();
    g.connect(PortRef::new(streaks, "output"), PortRef::new(out, "input"))
        .unwrap();
    rendered(&g, out, 32)
}

/// A picture that does not change along the field comes back as it was; across the field it
/// is smeared.
#[test]
fn streaks_leave_a_picture_alone_along_the_field_and_blur_it_across() {
    let soft = |pixels: &[[u8; 4]]| pixels.iter().filter(|p| (24..232).contains(&p[0])).count();
    for samples in ["8", "16", "32"] {
        // Gray rising up the frame, combed sideways: every sample along a row is its own pixel.
        let along = streaked(false, 1.0, 0.0, samples);
        let still = streaked(false, 0.0, 0.0, samples);
        let worst = along
            .iter()
            .zip(&still)
            .map(|(a, b)| a[0].abs_diff(b[0]))
            .max();
        assert!(worst <= Some(1), "{samples} along the field: {worst:?}");

        assert_eq!(
            soft(&streaked(true, 0.0, 0.0, samples)),
            0,
            "no field, no smear"
        );
        let across = soft(&streaked(true, 1.0, 0.0, samples));
        assert!(across > 32 * 32 / 8, "{samples}: {across} soft pixels");
    }
}
