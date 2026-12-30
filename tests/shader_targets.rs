// SPDX-License-Identifier: AGPL-3.0-or-later

//! The WGSL gate: every module the compiler writes for wgpu reaches Metal, Vulkan and
//! Direct3D 12.
//!
//! The corpus is every node in the registry built into an Output unconnected and with every
//! input driven, each connected build's cost probe, the workspace pass of each of those
//! graphs — its measurements and its thumbnails — and of one holding every node, every
//! choice of every option that changes the generated code, and a tap's pass with no
//! thumbnail. Each module goes through naga the way wgpu takes it: parse, validate with the capabilities wgpu gives a
//! device that asks for no optional features, then MSL out, SPIR-V out and HLSL out, at the shader
//! model DXC compiles for wgpu. Any error fails.
//!
//! Beside that, each module is held to what the renderer will assume of it without
//! reflection: its uniform struct sits at the offsets `compile::wgsl::uniform_layout` gives,
//! its bindings are the ones `compile::wgsl::bindings` lists, and it samples only with an
//! explicit level, since naga does not check WGSL's uniformity rule for implicit derivatives
//! and the drivers under it leave them undefined in divergent control flow.
//!
//! The renderer's own stages — the conversion pass, the resize's carry, the picture reads, the
//! mix and the viewer's blit, and the simulations' kernels — go through the same naga path
//! beside the corpus, held to the same rule on sampling and to their entry points.
//!
//! A node without WGSL still compiles, to a placeholder, and its module is held to all of the
//! above too. How many nodes have WGSL is printed, never asserted:
//! `cargo test --test shader_targets -- --nocapture`. `SHADER_TARGETS_DUMP=<dir>` writes each
//! module, its MSL, or its failure into that directory. `proposals/shader-path.md` is the
//! record of the decision this gate serves.
//!
//! Every module an example in the Example Library compiles to goes through the same gate, by
//! the example's name, with no diagnostic allowed at all.

use emath::Pos2;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write as _;
use supersilvia::compile::{Diagnostic, Shader, wgsl};
use supersilvia::graph::{Graph, NodeId, PortRef, PortType};
use supersilvia::nodes::{self, NodeDef};

// ------------------------------------------------------------------------------- the corpus

struct Entry {
    name: String,
    shader: Shader,
}

/// Every distinct module, by source.
fn corpus() -> Vec<Entry> {
    let mut entries = Vec::new();
    for def in nodes::REGISTRY {
        for wired in [false, true] {
            let Some((g, out)) = build_graph(def, wired, &[]) else {
                continue;
            };
            let wiring = if wired { "connected" } else { "unconnected" };
            if let Some(shader) = wgsl::build(&g, out) {
                entries.push(Entry {
                    name: format!("node:{}_{wiring}", def.slug),
                    shader,
                });
            }
            if wired && let Some(shader) = wgsl::build_probe(&g, out) {
                entries.push(Entry {
                    name: format!("probe:{}", def.slug),
                    shader,
                });
            }
            for shader in wgsl::build_pass(&g, g.default_workspace(), &measured(&g), true) {
                entries.push(Entry {
                    name: format!("pass:{}_{wiring}", def.slug),
                    shader,
                });
            }
        }
        for option in def.options.iter().filter(|o| o.rebuilds() && !o.is_asset()) {
            for (value, _) in option.choices {
                let Some((g, out)) = build_graph(def, false, &[(option.key, value)]) else {
                    continue;
                };
                if let Some(shader) = wgsl::build(&g, out) {
                    entries.push(Entry {
                        name: format!("option:{}.{}={value}", def.slug, option.key),
                        shader,
                    });
                }
            }
        }
    }
    entries.push(measured_alone());
    entries.extend(fields());
    entries.extend(crowded());
    entries.extend(own_pictures());
    entries.push(everything());
    let mut seen = HashSet::new();
    entries.retain(|e| seen.insert(e.shader.body.clone()));
    entries
}

fn add(g: &mut Graph, slug: &str) -> NodeId {
    nodes::add_to_graph(g, slug, Pos2::ZERO).expect("slug is in the registry")
}

/// `def` into an Output, every output of it folded into one picture, its inputs driven when
/// `wired`, and `options` set on it. `None` for a node with no picture and no field.
///
/// The same construction `tests/compile.rs` snapshots, tolerant of a cable a pin refuses:
/// the build is still a module worth checking.
fn build_graph(
    def: &'static NodeDef,
    wired: bool,
    options: &[(&'static str, &str)],
) -> Option<(Graph, NodeId)> {
    let roots_of = |ty: PortType| -> Vec<&'static str> {
        def.outputs
            .iter()
            .filter(|p| p.ty == ty)
            .map(|p| p.key)
            .collect()
    };
    let (pictures, fields, solids) = (
        roots_of(PortType::VaryingColor),
        roots_of(PortType::VaryingNumber),
        roots_of(PortType::Solid),
    );
    if pictures.is_empty() && fields.is_empty() && solids.is_empty() || def.is_output && !wired {
        return None;
    }
    let mut g = Graph::new();
    let under = add(&mut g, def.slug);
    for (key, value) in options {
        g.get_mut(under)
            .expect("just added")
            .options
            .insert(key, (*value).to_string());
    }
    let out = add(&mut g, "output");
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
            let _ = g.connect(PortRef::new(src, from), PortRef::new(under, port.key));
        }
    }
    let mut roots: Vec<PortRef> = pictures.iter().map(|k| PortRef::new(under, k)).collect();
    // A solid reaches a picture through a render.
    for key in &solids {
        let render = add(&mut g, "solidrender");
        let _ = g.connect(PortRef::new(under, key), PortRef::new(render, "solid"));
        roots.push(PortRef::new(render, "output"));
    }
    if !fields.is_empty() {
        let rgba = add(&mut g, "rgba");
        for (field, channel) in fields.iter().zip(["r", "g", "b", "a"]) {
            let _ = g.connect(PortRef::new(under, field), PortRef::new(rgba, channel));
        }
        roots.push(PortRef::new(rgba, "output"));
    }
    let mut root = roots[0];
    for next in &roots[1..] {
        let blend = add(&mut g, "mix");
        let _ = g.connect(root, PortRef::new(blend, "a"));
        let _ = g.connect(*next, PortRef::new(blend, "b"));
        root = PortRef::new(blend, "output");
    }
    g.connect(root, PortRef::new(out, "input")).ok()?;
    Some((g, out))
}

/// One workspace holding every node in the registry, unconnected: the largest pass there
/// is, a thumbnail for every varying output of every kind.
fn everything() -> Entry {
    let mut g = Graph::new();
    for def in nodes::REGISTRY {
        add(&mut g, def.slug);
    }
    let shader = wgsl::build_pass(&g, g.default_workspace(), &measured(&g), true)
        .pop()
        .expect("varying outputs");
    let textures = wgsl::bindings(&shader)
        .iter()
        .filter(|(_, r)| matches!(r, wgsl::Resource::Texture(_)))
        .count();
    println!(
        "shader_targets: the pass of every node measures {}, holds {} thumbnails and binds \
         {textures} textures",
        shader.taps.len(),
        shader.thumbs.len()
    );
    Entry {
        name: "pass:everything".to_string(),
        shader,
    }
}

/// Every node in `g` with a measurement, in id order: what its workspace's pass measures.
fn measured(g: &Graph) -> Vec<NodeId> {
    g.iter()
        .filter(|(_, n)| n.def.measure_wgsl.is_some())
        .map(|(id, _)| id)
        .collect()
}

/// The options set on a node, key and value.
type Options = &'static [(&'static str, &'static str)];

/// Fields on solids: a field onto a sphere's numbers, through maths and straight on, and Cast
/// by every projection, onto a solid and into a picture. Each through an Output, its probe and
/// its pass.
fn fields() -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut push = |name: String, g: &Graph, out: NodeId| {
        let shader = wgsl::build(g, out).expect("an Output");
        entries.push(Entry {
            name: format!("fields:{name}"),
            shader,
        });
        if let Some(shader) = wgsl::build_probe(g, out) {
            entries.push(Entry {
                name: format!("fields:{name}:probe"),
                shader,
            });
        }
        for shader in wgsl::build_pass(g, g.default_workspace(), &measured(g), true) {
            entries.push(Entry {
                name: format!("fields:{name}:pass"),
                shader,
            });
        }
    };
    // Sphere → repeat → Render 3D → Output, the sphere's Radius from `reader.key`.
    let build =
        |repeat: &str, reader: &str, key: &'static str, options: &[(&'static str, &str)]| {
            let mut g = Graph::new();
            let sphere = add(&mut g, "sphere");
            let r = add(&mut g, reader);
            for (k, v) in options {
                g.get_mut(r)
                    .expect("just added")
                    .options
                    .insert(k, (*v).to_string());
            }
            g.connect(PortRef::new(r, key), PortRef::new(sphere, "radius"))
                .expect("a field into a solid's number");
            let rep = add(&mut g, repeat);
            g.connect(PortRef::new(sphere, "solid"), PortRef::new(rep, "input"))
                .expect("solid into solid");
            let render = add(&mut g, "solidrender");
            g.connect(PortRef::new(rep, "solid"), PortRef::new(render, "solid"))
                .expect("solid into solid");
            let out = add(&mut g, "output");
            g.connect(PortRef::new(render, "output"), PortRef::new(out, "input"))
                .expect("picture into picture");
            (g, out, rep)
        };
    // Every one of the twenty-four arrangements of axes on every kind of input that takes
    // them: a field on a sphere's Radius, Bend's and Twist's planes, Extrude's and
    // Heightfield's pictures, all in one chain.
    for across in 0..3u8 {
        for up in (0..3u8).filter(|u| *u != across) {
            for (fa, fb) in [(false, false), (true, false), (false, true), (true, true)] {
                let axes = supersilvia::graph::Axes {
                    across: supersilvia::graph::Axis::new(across, fa),
                    up: supersilvia::graph::Axis::new(up, fb),
                };
                let mut g = Graph::new();
                let mask = add(&mut g, "vignette");
                let picture = add(&mut g, "star");
                let sphere = add(&mut g, "sphere");
                g.connect(PortRef::new(mask, "mask"), PortRef::new(sphere, "radius"))
                    .expect("a field into a solid's number");
                let bend = add(&mut g, "bend");
                g.connect(PortRef::new(sphere, "solid"), PortRef::new(bend, "input"))
                    .expect("solid into solid");
                let twist = add(&mut g, "twist");
                g.connect(PortRef::new(bend, "solid"), PortRef::new(twist, "input"))
                    .expect("solid into solid");
                let extrude = add(&mut g, "extrude");
                g.connect(PortRef::new(twist, "solid"), PortRef::new(extrude, "onto"))
                    .expect("solid onto a shape");
                g.connect(
                    PortRef::new(picture, "color"),
                    PortRef::new(extrude, "profile"),
                )
                .expect("a picture into Extrude");
                let ground = add(&mut g, "heightfield");
                g.connect(PortRef::new(extrude, "solid"), PortRef::new(ground, "onto"))
                    .expect("solid onto a shape");
                g.connect(
                    PortRef::new(picture, "color"),
                    PortRef::new(ground, "picture"),
                )
                .expect("a picture into Heightfield");
                for (node, key) in [
                    (sphere, "radius"),
                    (bend, "input"),
                    (twist, "input"),
                    (extrude, "profile"),
                    (ground, "picture"),
                ] {
                    g.get_mut(node).expect("just added").axes.insert(key, axes);
                }
                let render = add(&mut g, "solidrender");
                g.connect(PortRef::new(ground, "solid"), PortRef::new(render, "solid"))
                    .expect("solid into solid");
                let out = add(&mut g, "output");
                g.connect(PortRef::new(render, "output"), PortRef::new(out, "input"))
                    .expect("picture into picture");
                push(format!("axes {axes}"), &g, out);
            }
        }
    }

    // A field through maths onto a solid, and a field straight onto one, cast from the front.
    let (mut g, out, _) = build("repeatgrid", "vignette", "mask", &[]);
    let sphere = g
        .iter()
        .find(|(_, n)| n.def.slug == "sphere")
        .map(|(id, _)| id)
        .expect("a sphere");
    let mask = add(&mut g, "vignette");
    let times = add(&mut g, "multiply");
    g.connect(PortRef::new(mask, "mask"), PortRef::new(times, "a"))
        .expect("a field into maths");
    g.connect(PortRef::new(times, "output"), PortRef::new(sphere, "y"))
        .expect("maths into a solid");
    g.connect(PortRef::new(mask, "mask"), PortRef::new(sphere, "blend"))
        .expect("a field into a solid");
    push("maths and a field".to_string(), &g, out);

    // Every repeat with lists in every per-copy row and in its count, counted and endless:
    // the list uniforms and the near-neighbor loop through every backend.
    for (repeat, count, extents) in [
        ("repeatgrid", "countX", &["counted", "forever"][..]),
        ("repeataround", "copies", &["y"][..]),
        ("scattersphere", "copies", &[""][..]),
    ] {
        for extent in extents {
            let (mut g, out, rep) = build(repeat, "vignette", "mask", &[]);
            if repeat == "repeatgrid" {
                g.get_mut(rep)
                    .expect("just added")
                    .options
                    .insert("extent", (*extent).to_string());
            }
            let range = add(&mut g, "range");
            for key in [
                count,
                "copyX",
                "copyY",
                "copyZ",
                "copyTurn",
                "copyScaleX",
                "copyScaleY",
                "copyScaleZ",
            ] {
                g.connect(PortRef::new(range, "list"), PortRef::new(rep, key))
                    .expect("a list into a repeat's row");
            }
            push(format!("lists:{repeat}:{extent}"), &g, out);
            // The same with a sphere whose size is known, so the repeat measures by its bounds,
            // inside a ring, so one repeat's bounds reach another.
            let sphere = g
                .iter()
                .find(|(_, n)| n.def.slug == "sphere")
                .map(|(id, _)| id)
                .expect("a sphere");
            g.disconnect(PortRef::new(sphere, "radius"));
            push(format!("bounded:{repeat}:{extent}"), &g, out);
            let render = g
                .iter()
                .find(|(_, n)| n.def.slug == "solidrender")
                .map(|(id, _)| id)
                .expect("a render");
            let ring = add(&mut g, "repeataround");
            g.connect(PortRef::new(rep, "solid"), PortRef::new(ring, "input"))
                .expect("solid into solid");
            g.connect(PortRef::new(ring, "solid"), PortRef::new(render, "solid"))
                .expect("solid into solid");
            push(format!("nested:{repeat}:{extent}"), &g, out);
        }
    }

    // Every picture's repeat with a list in every per-copy row and every count row, and Stamp
    // on every layout with Overlap off and on: the rows read by the cell, the wedge, the
    // lattice and the stamp.
    let pictures: [(&str, &[&str], Options); 9] = [
        ("tile", &[], &[]),
        ("repeater", &["rows", "columns"], &[]),
        ("kaleidoscope", &["segments"], &[("style", "spiral")]),
        ("scatter", &[], &[("overlap", "on")]),
        (
            "stamp",
            &["count"],
            &[("layout", "grid"), ("overlap", "on")],
        ),
        (
            "stamp",
            &["count"],
            &[("layout", "ring"), ("overlap", "on")],
        ),
        (
            "stamp",
            &["count"],
            &[("layout", "ring"), ("overlap", "off")],
        ),
        (
            "stamp",
            &["count"],
            &[("layout", "line"), ("overlap", "on")],
        ),
        ("stamp", &["count"], &[("layout", "points")]),
    ];
    for (slug, counts, options) in pictures {
        let mut g = Graph::new();
        let board = add(&mut g, "checkerboard");
        let rep = add(&mut g, slug);
        for (k, v) in options {
            g.get_mut(rep)
                .expect("just added")
                .options
                .insert(k, (*v).to_string());
        }
        g.connect(PortRef::new(board, "output"), PortRef::new(rep, "input"))
            .expect("a picture into a repeat");
        let range = add(&mut g, "range");
        for key in
            counts
                .iter()
                .copied()
                .chain(["copyX", "copyY", "copyTurn", "copyScaleX", "copyScaleY"])
        {
            g.connect(PortRef::new(range, "list"), PortRef::new(rep, key))
                .expect("a list into a repeat's row");
        }
        let out = add(&mut g, "output");
        g.connect(PortRef::new(rep, "output"), PortRef::new(out, "input"))
            .expect("picture into picture");
        let named: Vec<String> = options.iter().map(|(_, v)| (*v).to_string()).collect();
        push(format!("lists:{slug}:{}", named.join(":")), &g, out);
    }

    // Every solid that can say how big it is, repeated, so its bounds are compiled and read.
    for def in supersilvia::nodes::REGISTRY
        .iter()
        .filter(|d| d.bounds.is_some() && d.outputs.iter().any(|o| o.ty.is_solid()))
    {
        let mut g = Graph::new();
        let shape = add(&mut g, def.slug);
        let rep = add(&mut g, "repeatgrid");
        g.connect(PortRef::new(shape, "solid"), PortRef::new(rep, "input"))
            .expect("solid into solid");
        let render = add(&mut g, "solidrender");
        g.connect(PortRef::new(rep, "solid"), PortRef::new(render, "solid"))
            .expect("solid into solid");
        let out = add(&mut g, "output");
        g.connect(PortRef::new(render, "output"), PortRef::new(out, "input"))
            .expect("picture into picture");
        push(format!("bounds:{}", def.slug), &g, out);
        // The same with a sphere in every solid input, by every choice of every option that
        // changes the code, so a rule over its inputs' boxes is compiled whole: a shape lands
        // on its Onto by each Mode, which an endless shape's rule reads.
        for input in def.inputs.iter().filter(|i| i.ty.is_solid()) {
            let sphere = add(&mut g, "sphere");
            g.connect(
                PortRef::new(sphere, "solid"),
                PortRef::new(shape, input.key),
            )
            .expect("solid into solid");
        }
        push(format!("bounds:{}:fed", def.slug), &g, out);
        for option in def.options.iter().filter(|o| o.rebuilds() && !o.is_asset()) {
            for (value, _) in option.choices {
                g.get_mut(shape)
                    .expect("just added")
                    .options
                    .insert(option.key, (*value).to_string());
                push(
                    format!("bounds:{}:fed:{}={value}", def.slug, option.key),
                    &g,
                    out,
                );
            }
            g.get_mut(shape)
                .expect("just added")
                .options
                .insert(option.key, option.default.to_string());
        }
    }

    // A field cast onto a sphere's radius by every projection.
    for projection in ["front", "top", "side", "around", "sphere", "box"] {
        let (mut g, out, _) = build("repeatgrid", "cast", "value", &[("projection", projection)]);
        let cast = g
            .iter()
            .find(|(_, n)| n.def.slug == "cast")
            .map(|(id, _)| id)
            .expect("a cast");
        let mask = add(&mut g, "vignette");
        g.connect(PortRef::new(mask, "mask"), PortRef::new(cast, "field"))
            .expect("a field into a cast");
        push(format!("cast.{projection}"), &g, out);
    }

    // A picture on every shape's Color, landed on another shape.
    for def in nodes::REGISTRY
        .iter()
        .filter(|d| supersilvia::nodes::solids::is_shape(d))
    {
        let mut g = Graph::new();
        let board = add(&mut g, "checkerboard");
        let base = add(&mut g, "sphere");
        let shape = add(&mut g, def.slug);
        let render = add(&mut g, "solidrender");
        let out = add(&mut g, "output");
        for (from, to) in [
            (PortRef::new(board, "output"), PortRef::new(shape, "color")),
            (PortRef::new(base, "solid"), PortRef::new(shape, "onto")),
            (PortRef::new(shape, "solid"), PortRef::new(render, "solid")),
            (PortRef::new(render, "output"), PortRef::new(out, "input")),
        ] {
            g.connect(from, to).expect("a picture on a shape");
        }
        push(format!("skin:{}", def.slug), &g, out);
    }
    entries
}

/// A Render 3D's own picture, of its picture and its mask together and of the mask alone, by every
/// Shading, and its probe.
fn own_pictures() -> Vec<Entry> {
    let mut g = Graph::new();
    let (sphere, sky) = (add(&mut g, "sphere"), add(&mut g, "checkerboard"));
    let render = add(&mut g, "solidrender");
    for (from, to) in [((sphere, "solid"), "solid"), ((sky, "output"), "sky")] {
        g.connect(PortRef::new(from.0, from.1), PortRef::new(render, to))
            .expect("into a render");
    }
    let mut entries = Vec::new();
    for shading in ["lit", "toon", "flat", "normals", "depth", "steps"] {
        let options = &mut g.get_mut(render).expect("just added").options;
        options.insert("shading", shading.to_string());
        for ports in [&["output", "mask"][..], &["mask"]] {
            let name = format!("own:{shading}:{}", ports.join("+"));
            let drawn = wgsl::build_picture(&g, render, ports).expect("a picture of its own");
            let probe = wgsl::build_drawn_probe(&g, render, ports).expect("its probe");
            for (name, shader) in [(name.clone(), drawn), (name + ":probe", probe)] {
                entries.push(Entry { name, shader });
            }
        }
    }
    entries
}

/// A workspace binding more textures than one pass may, in its batches.
fn crowded() -> Vec<Entry> {
    let mut g = Graph::new();
    for _ in 0..20 {
        add(&mut g, "cellularautomata");
    }
    let tap = add(&mut g, "tap");
    let batches = wgsl::build_pass(&g, g.default_workspace(), &[tap], true);
    assert!(batches.len() > 1, "crowded enough to split");
    batches
        .into_iter()
        .enumerate()
        .map(|(i, shader)| Entry {
            name: format!("pass:crowded_{i}"),
            shader,
        })
        .collect()
}

/// A tap on a chain that reaches no Output, measured with no thumbnail beside it: a pass on a
/// closed workspace that a deck keeps awake.
fn measured_alone() -> Entry {
    let mut g = Graph::new();
    let noise = add(&mut g, "perlin");
    let tap = add(&mut g, "tap");
    g.connect(PortRef::new(noise, "color"), PortRef::new(tap, "input"))
        .expect("color into color");
    Entry {
        name: "pass:tap_alone".to_string(),
        shader: wgsl::build_pass(&g, g.default_workspace(), &[tap], false)
            .pop()
            .expect("a tap"),
    }
}

// --------------------------------------------------------------------------------- the gate

/// The capabilities `wgpu_naga_bridge::create_validator` gives a device that asks for no
/// optional feature, on an adapter with every downlevel flag, which Vulkan and Metal are:
/// the two that come from downlevel flags rather than features.
fn capabilities() -> naga::valid::Capabilities {
    naga::valid::Capabilities::CUBE_ARRAY_TEXTURES | naga::valid::Capabilities::MULTISAMPLED_SHADING
}

/// The shader model naga writes HLSL for: the floor of the DXC wgpu compiles with, which is
/// linked into the Windows binary (`Cargo.toml`).
const HLSL_MODEL: naga::back::hlsl::ShaderModel = naga::back::hlsl::ShaderModel::V6_0;

/// What a module may not contain: sampling with implicit derivatives, and derivatives.
const FORBIDDEN: &[&str] = &[
    "textureSample(",
    "textureSampleBias(",
    "textureSampleCompare(",
    "dpdx",
    "dpdy",
    "fwidth",
];

/// A local named `u` would shadow the module's uniform struct instance, so every
/// `u.u_…` read in the rest of the body would silently resolve to the wrong thing and naga
/// would not catch it. Checked as a line-anchored declaration or a typed parameter/field,
/// rather than a bare-word search, so a name like `blur` is left alone.
fn check_no_local_u(source: &str) -> Result<(), String> {
    for line in source.lines() {
        let t = line.trim_start();
        if t.starts_with("let u ")
            || t.starts_with("let u=")
            || t.starts_with("var u ")
            || t.starts_with("var u=")
        {
            return Err(format!(
                "declares a local `u`, shadowing the uniform struct: {t}"
            ));
        }
        if !line.contains("var<uniform>") && (line.contains("(u:") || line.contains(" u:")) {
            return Err(format!(
                "names a parameter or field `u`, shadowing the uniform struct: {t}"
            ));
        }
    }
    Ok(())
}

/// One module through the path wgpu takes it: no word [`FORBIDDEN`], parsed, validated with
/// [`capabilities`], then MSL out, SPIR-V out and HLSL out. The module, and the MSL it wrote.
fn translate(source: &str) -> Result<(naga::Module, String), String> {
    for word in FORBIDDEN {
        if source.contains(word) {
            return Err(format!("names {word}"));
        }
    }
    let module = naga::front::wgsl::parse_str(source)
        .map_err(|e| format!("parse: {}", e.emit_to_string(source)))?;
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), capabilities())
        .validate(&module)
        .map_err(|e| format!("validate: {}", e.emit_to_string(source)))?;
    let msl_options = naga::back::msl::Options {
        lang_version: (2, 4),
        fake_missing_bindings: true,
        ..Default::default()
    };
    let (msl, _) = naga::back::msl::write_string(
        &module,
        &info,
        &msl_options,
        &naga::back::msl::PipelineOptions::default(),
    )
    .map_err(|e| format!("msl-out: {}", error_chain(&e)))?;
    naga::back::spv::write_vec(&module, &info, &naga::back::spv::Options::default(), None)
        .map_err(|e| format!("spv-out: {}", error_chain(&e)))?;
    let hlsl_options = naga::back::hlsl::Options {
        shader_model: HLSL_MODEL,
        ..Default::default()
    };
    let mut hlsl = String::new();
    naga::back::hlsl::Writer::new(
        &mut hlsl,
        &hlsl_options,
        &naga::back::hlsl::PipelineOptions::default(),
    )
    .write(&module, &info, None)
    .map_err(|e| format!("hlsl-out: {}", error_chain(&e)))?;
    Ok((module, msl))
}

/// Whether `module` has an entry point `name` of `stage`.
fn has_entry(module: &naga::Module, name: &str, stage: naga::ShaderStage) -> Result<(), String> {
    if module
        .entry_points
        .iter()
        .any(|e| e.name == name && e.stage == stage)
    {
        Ok(())
    } else {
        Err(format!("no {stage:?} entry point {name}"))
    }
}

/// Everything the gate checks of one module, and the MSL it wrote.
fn check(entry: &Entry) -> Result<String, String> {
    let source = &entry.shader.body;
    check_no_local_u(source)?;
    let (module, msl) = translate(source)?;
    check_layout(&module, &entry.shader)?;
    check_bindings(&module, &entry.shader)?;
    has_entry(&module, wgsl::VERTEX_ENTRY, naga::ShaderStage::Vertex)?;
    has_entry(&module, wgsl::FRAGMENT_ENTRY, naga::ShaderStage::Fragment)?;
    if entry.shader.instancing.any() {
        for name in supersilvia::compile::instances::ENTRIES {
            has_entry(&module, name, naga::ShaderStage::Compute)?;
        }
    }
    Ok(msl)
}

/// The uniform struct naga laid out is the one `uniform_layout` says.
fn check_layout(module: &naga::Module, shader: &Shader) -> Result<(), String> {
    let layout = wgsl::uniform_layout(shader);
    let (members, span) = module
        .types
        .iter()
        .find_map(|(_, ty)| match &ty.inner {
            naga::TypeInner::Struct { members, span } if ty.name.as_deref() == Some("Uniforms") => {
                Some((members, *span))
            }
            _ => None,
        })
        .ok_or("no Uniforms struct")?;
    let naga: Vec<(&str, u32)> = members
        .iter()
        .map(|m| (m.name.as_deref().unwrap_or(""), m.offset))
        .collect();
    let ours: Vec<(&str, u32)> = layout.fields.iter().map(|f| (&*f.name, f.offset)).collect();
    if naga != ours || span != layout.size {
        return Err(format!(
            "uniform layout: naga {naga:?} size {span}, uniform_layout {ours:?} size {}",
            layout.size
        ));
    }
    Ok(())
}

/// Every global with a binding is in group 0 at the binding `bindings` gives its resource.
fn check_bindings(module: &naga::Module, shader: &Shader) -> Result<(), String> {
    let expected: BTreeMap<u32, String> = wgsl::bindings(shader)
        .into_iter()
        .map(|(b, r)| {
            let name = match r {
                wgsl::Resource::Uniforms => "u".to_string(),
                wgsl::Resource::Taps => "tap".to_string(),
                wgsl::Resource::Sampler(s) => s.name().to_string(),
                wgsl::Resource::Texture(t) => t.to_string(),
                wgsl::Resource::Instances => "sd_inst".to_string(),
                wgsl::Resource::Grids => "sd_grid".to_string(),
                wgsl::Resource::Counts => "sd_count".to_string(),
                wgsl::Resource::Lists => "sd_list".to_string(),
                wgsl::Resource::Items => "list_items".to_string(),
            };
            (b, name)
        })
        .collect();
    let mut found = BTreeMap::new();
    for (_, var) in module.global_variables.iter() {
        if let Some(binding) = &var.binding {
            if binding.group != 0 {
                return Err(format!("{:?} is in group {}", var.name, binding.group));
            }
            found.insert(binding.binding, var.name.clone().unwrap_or_default());
        }
    }
    if found != expected {
        return Err(format!(
            "bindings: module {found:?}, bindings() {expected:?}"
        ));
    }
    Ok(())
}

fn error_chain(e: &dyn std::error::Error) -> String {
    let mut out = e.to_string();
    let mut source = e.source();
    while let Some(s) = source {
        write!(out, ": {s}").unwrap();
        source = s.source();
    }
    out
}

/// Where `SHADER_TARGETS_DUMP` asks for the corpus to be written, if it does.
fn dump_dir() -> Option<std::path::PathBuf> {
    let dir = std::path::PathBuf::from(std::env::var_os("SHADER_TARGETS_DUMP")?);
    std::fs::create_dir_all(&dir).expect("the dump directory");
    Some(dir)
}

fn dump(dir: &std::path::Path, entry: &Entry, suffix: &str, text: &str) {
    let name = entry.name.replace([':', '/', '='], "_");
    std::fs::write(dir.join(format!("{name}.{suffix}")), text).expect("a dump file");
}

/// The slugs a module has no WGSL for.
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

#[test]
fn every_wgsl_module_reaches_msl_spirv_and_hlsl() {
    let entries = corpus();
    assert!(
        entries.iter().any(|e| e.shader.body.contains("atomicAdd"))
            && entries.iter().any(|e| e.shader.body.contains("texture_2d")),
        "the corpus holds a tap and a texture"
    );
    let dir = dump_dir();
    let mut failures = Vec::new();
    for entry in &entries {
        if let Some(dir) = &dir {
            dump(dir, entry, "wgsl", &entry.shader.body);
        }
        let other: Vec<_> = entry
            .shader
            .diagnostics
            .iter()
            .filter(|d| !matches!(d, Diagnostic::Untranslated { .. }))
            .collect();
        if !other.is_empty() {
            failures.push(format!("{}: diagnostics {other:?}", entry.name));
        }
        match check(entry) {
            Ok(msl) => {
                if let Some(dir) = &dir {
                    dump(dir, entry, "metal", &msl);
                }
            }
            Err(e) => {
                if let Some(dir) = &dir {
                    dump(dir, entry, "fail", &e);
                }
                failures.push(format!("{}: {e}", entry.name));
            }
        }
    }

    // A node has WGSL when neither of its own builds reaches a placeholder of its own.
    let mut written = Vec::new();
    let mut not_yet = Vec::new();
    for def in nodes::REGISTRY {
        let builds: Vec<Shader> = [false, true]
            .into_iter()
            .filter_map(|wired| build_graph(def, wired, &[]))
            .filter_map(|(g, out)| wgsl::build(&g, out))
            .collect();
        if builds.is_empty() {
            continue;
        }
        if builds.iter().any(|s| untranslated(s).contains(def.slug)) {
            not_yet.push(def.slug);
        } else {
            written.push(def.slug);
        }
    }
    println!(
        "\nshader_targets: {} modules checked\nWGSL written for {} of {} nodes with a shader\n\
         not yet ({}): {}",
        entries.len(),
        written.len(),
        written.len() + not_yet.len(),
        not_yet.len(),
        not_yet.join(" ")
    );
    assert!(
        failures.is_empty(),
        "{} of {} WGSL modules fail:\n\n{}",
        failures.len(),
        entries.len(),
        failures.join("\n\n")
    );
}

/// Every module an example in the Example Library compiles to — each Output's, its cost
/// probe and its workspace's pass, and those of the patches a timeline brings — has no diagnostic and goes through the gate above, named
/// by the example's category and title. `tests/examples.rs` holds the rest of what an
/// example promises.
#[test]
fn every_example_compiles_clean_and_reaches_msl_spirv_and_hlsl() {
    let mut failures = Vec::new();
    let mut checked = 0;
    for example in supersilvia::examples::EXAMPLES {
        let named = format!("{}/{}", example.category, example.title);
        let mut g = Graph::new();
        let Ok((id, report)) = supersilvia::project::Project::scratch().import_workspace_text(
            example.file,
            example.title,
            None,
            &mut g,
        ) else {
            failures.push(format!("{named}: does not import"));
            continue;
        };
        let mut canvases = report.patches;
        canvases.extend(g.timeline_on(id).is_none().then_some(id));
        let outputs: Vec<NodeId> = (canvases.iter())
            .flat_map(|on| g.on_workspace(*on))
            .filter(|(_, n)| n.def.is_output)
            .map(|(id, _)| id)
            .collect();
        let mut entries = Vec::new();
        for out in outputs {
            let label = format!("{}{out}", g.get(out).expect("on the workspace").def.slug);
            match wgsl::build(&g, out) {
                Some(shader) => entries.push(Entry {
                    name: format!("example:{named}:{label}"),
                    shader,
                }),
                None => failures.push(format!("{named}: {label} builds no module")),
            }
            if let Some(shader) = wgsl::build_probe(&g, out) {
                entries.push(Entry {
                    name: format!("example:{named}:{label} probe"),
                    shader,
                });
            }
        }
        let passes = canvases.iter();
        let passes = passes.flat_map(|on| wgsl::build_pass(&g, *on, &measured(&g), true));
        for (i, shader) in passes.enumerate() {
            entries.push(Entry {
                name: format!("example:{named}:pass {i}"),
                shader,
            });
        }
        for entry in &entries {
            checked += 1;
            if !entry.shader.diagnostics.is_empty() {
                failures.push(format!(
                    "{}: diagnostics {:?}",
                    entry.name, entry.shader.diagnostics
                ));
            }
            if let Err(e) = check(entry) {
                failures.push(format!("{}: {e}", entry.name));
            }
        }
    }
    println!(
        "shader_targets: {checked} modules from {} examples checked",
        supersilvia::examples::EXAMPLES.len()
    );
    assert!(
        failures.is_empty(),
        "{} example modules fail:\n\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

/// WGSL has no overloading, so two helpers of one name — in two nodes' `wgsl_utils`, or a
/// util and the prelude — are a module that fails to parse on the day a graph holds both.
/// Every distinct util in the registry goes into one module with the prelude, which parses
/// only if every name is unique.
#[test]
fn every_wgsl_util_name_is_unique() {
    let mut seen = HashSet::new();
    let mut source = format!(
        "{}\nstruct Uniforms {{ u_resolution: vec2f, u_time: f32, }}\n\
         @group(0) @binding(0) var<uniform> u: Uniforms;\n",
        wgsl::PRELUDE
    );
    for def in nodes::REGISTRY {
        for util in def.wgsl_utils {
            if seen.insert(*util) {
                write!(source, "\n// {}\n{util}\n", def.slug).unwrap();
            }
        }
    }
    let module = naga::front::wgsl::parse_str(&source)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), capabilities())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
}

// ---------------------------------------------------------------------- the compute kernels

/// One compute module through the path wgpu takes it, with its one compute entry point where
/// the renderer asks for it.
fn check_compute(source: &str) -> Result<String, String> {
    let (module, msl) = translate(source)?;
    has_entry(
        &module,
        supersilvia::render::sims::ENTRY,
        naga::ShaderStage::Compute,
    )?;
    Ok(msl)
}

/// Every kernel `slimemold`, `fluid`, `motion`, `datamosh` and `particles` step their worlds with, as
/// `render::sims::source` assembles it after the renderer's prelude with the numbers and the
/// layers the node hands it, and the renderer's own resample stage, reach Metal, Vulkan and
/// Direct3D 12 — a drawing kernel with its vertex and fragment entry points.
/// `SHADER_TARGETS_DUMP` writes them beside the rest.
#[test]
fn every_simulation_kernel_reaches_msl_spirv_and_hlsl() {
    use supersilvia::nodes::{Domain, datamosh, fluid, motion, particles, slimemold};
    use supersilvia::render::sims::{self, Arrangement};

    let mold = Arrangement::of(&slimemold::layers((8, 8)), &[]);
    let water = Arrangement::of(&fluid::layers((8, 8), (8, 8)), &fluid::INLETS);
    let seen = Arrangement::of(&motion::layers((8, 8)), &motion::INLETS);
    let moshed = Arrangement::of(&datamosh::layers(64, 16), &datamosh::INLETS);
    let points = Arrangement::of(&particles::layers((8, 8)), &particles::INLETS);
    let drawn: Vec<(String, String)> = particles::KERNELS
        .iter()
        .filter(|k| k.over == Domain::Points)
        .map(|k| {
            (
                format!("kernel_particles_{}", k.name),
                sims::source(k, &particles::PARAMS, &points),
            )
        })
        .collect();
    assert!(!drawn.is_empty(), "a drawing kernel to check");
    let mut modules: Vec<(String, String)> = slimemold::KERNELS
        .iter()
        .map(|k| {
            (
                format!("kernel_{}", k.name),
                sims::source(k, &slimemold::PARAMS, &mold),
            )
        })
        .chain(fluid::KERNELS.iter().map(|k| {
            (
                format!("kernel_fluid_{}", k.name.replace(' ', "_")),
                sims::source(k, &fluid::PARAMS, &water),
            )
        }))
        .chain(datamosh::KERNELS.iter().map(|k| {
            (
                format!("kernel_datamosh_{}", k.name),
                sims::source(k, &datamosh::PARAMS, &moshed),
            )
        }))
        .chain(motion::KERNELS.iter().map(|k| {
            (
                format!("kernel_motion_{}", k.name),
                sims::source(k, &motion::PARAMS, &seen),
            )
        }))
        .chain(
            particles::KERNELS
                .iter()
                .filter(|k| k.over != Domain::Points)
                .map(|k| {
                    (
                        format!("kernel_particles_{}", k.name),
                        sims::source(k, &particles::PARAMS, &points),
                    )
                }),
        )
        .collect();
    modules.push(("stage_sim_resample".to_string(), sims::RESAMPLE.to_string()));
    assert!(
        modules
            .iter()
            .any(|(_, s)| s.contains("workgroupBarrier()"))
            && modules.iter().any(|(_, s)| s.contains("atomicAdd"))
            && modules
                .iter()
                .any(|(_, s)| s.contains("r32float, read_write")),
        "the kernels share memory, count with atomics and write the field in place"
    );
    let dir = dump_dir();
    let mut failures = Vec::new();
    for (name, source) in &modules {
        if let Some(dir) = &dir {
            std::fs::write(dir.join(format!("{name}.wgsl")), source).expect("a dump file");
        }
        match check_compute(source) {
            Ok(msl) => {
                if let Some(dir) = &dir {
                    std::fs::write(dir.join(format!("{name}.metal")), msl).expect("a dump file");
                }
            }
            Err(e) => failures.push(format!("{name}: {e}")),
        }
    }
    for (name, source) in &drawn {
        if let Some(dir) = &dir {
            std::fs::write(dir.join(format!("{name}.wgsl")), source).expect("a dump file");
        }
        let checked = translate(source).and_then(|(module, msl)| {
            has_entry(&module, sims::VERTEX_ENTRY, naga::ShaderStage::Vertex)?;
            has_entry(&module, sims::FRAGMENT_ENTRY, naga::ShaderStage::Fragment)?;
            Ok(msl)
        });
        match checked {
            Ok(msl) => {
                if let Some(dir) = &dir {
                    std::fs::write(dir.join(format!("{name}.metal")), msl).expect("a dump file");
                }
            }
            Err(e) => failures.push(format!("{name}: {e}")),
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} simulation modules fail:\n\n{}",
        failures.len(),
        modules.len() + drawn.len(),
        failures.join("\n\n")
    );
}

// ------------------------------------------------------------------- the renderer's stages

/// Every render stage the renderer writes for itself rather than compiling from a graph: the
/// conversion pass a CPU node's planes go through, the carry a resize scales the old frame
/// with, the pass every picture read draws, the mix, a timeline's layer and the viewer's blit.
/// Each reaches Metal, Vulkan and Direct3D 12 and has the vertex and fragment entry points its
/// pipeline names, and none samples with implicit derivatives. `SHADER_TARGETS_DUMP` writes
/// them beside the rest.
#[test]
fn every_renderer_stage_reaches_msl_spirv_and_hlsl() {
    use supersilvia::render::{composite, mixer, readback, shared, sources, viewer};

    let [timeline, plain] = [false, true].map(composite::composite_wgsl);
    let stages = [
        ("stage_convert", sources::CONVERT),
        ("stage_carry", shared::CARRY),
        ("stage_picture", readback::PICTURE),
        ("stage_mix", mixer::MIX),
        ("stage_timeline", &timeline),
        ("stage_timeline_plain", &plain),
        ("stage_blit", viewer::BLIT),
    ];
    let dir = dump_dir();
    let mut failures = Vec::new();
    for (name, source) in stages {
        if let Some(dir) = &dir {
            std::fs::write(dir.join(format!("{name}.wgsl")), source).expect("a dump file");
        }
        let checked = translate(source).and_then(|(module, msl)| {
            has_entry(&module, wgsl::VERTEX_ENTRY, naga::ShaderStage::Vertex)?;
            has_entry(&module, wgsl::FRAGMENT_ENTRY, naga::ShaderStage::Fragment)?;
            Ok(msl)
        });
        match checked {
            Ok(msl) => {
                if let Some(dir) = &dir {
                    std::fs::write(dir.join(format!("{name}.metal")), msl).expect("a dump file");
                }
            }
            Err(e) => failures.push(format!("{name}: {e}")),
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} renderer stages fail:\n\n{}",
        failures.len(),
        stages.len(),
        failures.join("\n\n")
    );
}
