// SPDX-License-Identifier: AGPL-3.0-or-later

//! A model file drawn, through the whole app and a real GPU: as a solid a ray
//! marches into, and as triangles on a turntable.

#[path = "common/gpu.rs"]
mod gpu;

use eframe::egui;
use std::time::{Duration, Instant};
use supersilvia::graph::{ControlValue, NodeId, PortRef};
use supersilvia::{App, Command};

fn add(app: &mut App, slug: &'static str) -> NodeId {
    app.apply(Command::AddNode {
        slug,
        at: egui::Pos2::ZERO,
        workspace: app.graph().default_workspace(),
    })
    .unwrap();
    app.graph().iter().map(|(id, _)| id).max().unwrap()
}

fn set(app: &mut App, node: NodeId, key: &'static str, value: f32) {
    let value = ControlValue::Float(value);
    app.apply(Command::SetControl { node, key, value }).unwrap();
}

fn choose(app: &mut App, node: NodeId, key: &'static str, value: &str) {
    let value = value.to_owned();
    app.apply(Command::SetOption { node, key, value }).unwrap();
}

fn wire(app: &mut App, from: (NodeId, &'static str), to: (NodeId, &'static str)) {
    app.apply(Command::Connect {
        from: PortRef::new(from.0, from.1),
        to: PortRef::new(to.0, to.1),
    })
    .unwrap();
}

/// A box two wide, one tall and a half deep, in a file of its own.
fn box_file(name: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("ssv-model-{}-{name}.obj", std::process::id()));
    let corners =
        "v -8 -4 -2\nv 8 -4 -2\nv 8 4 -2\nv -8 4 -2\nv -8 -4 2\nv 8 -4 2\nv 8 4 2\nv -8 4 2\n";
    let faces = "f 1 4 3 2\nf 5 6 7 8\nf 1 2 6 5\nf 4 8 7 3\nf 1 5 8 4\nf 2 3 7 6\n";
    std::fs::write(&path, format!("{corners}{faces}")).unwrap();
    path
}

/// Tick until `node` has converted or read its file and `out` has been drawn since, and hand
/// back its picture, rows bottom first, and its size.
fn drawn(
    gpu: &supersilvia::render::Gpu,
    app: &mut App,
    node: NodeId,
    out: NodeId,
) -> (Vec<[u8; 4]>, [usize; 2]) {
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut after = 0;
    loop {
        app.publish_plan();
        app.tick(1.0 / 60.0);
        assert!(Instant::now() < deadline, "never drawn");
        let busy = app.node_status(node).is_some();
        let picture = app
            .ticked()
            .and_then(|s| s.published().outputs.get(&out).cloned());
        after = if busy || picture.is_none() {
            0
        } else {
            after + 1
        };
        // A few more: the last picture may be of the tick before.
        if after > 8
            && let Some(picture) = picture
        {
            let bytes = gpu::rgba_of(gpu, picture.texture.texture()).concat();
            let size = [picture.width as usize, picture.height as usize];
            return (bytes.as_chunks::<4>().0.to_vec(), size);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The box round every pixel lighter than the background, in pixels: its width and height, and
/// where its middle is off the picture's.
fn outline(pixels: &[[u8; 4]], [width, height]: [usize; 2]) -> ([f32; 2], [f32; 2]) {
    let lit = pixels.iter().enumerate().filter(|(_, p)| p[0] > 60);
    let (mut least, mut most) = ([usize::MAX; 2], [0; 2]);
    for (at, _) in lit {
        for (axis, v) in [at % width, at / width].into_iter().enumerate() {
            least[axis] = least[axis].min(v);
            most[axis] = most[axis].max(v);
        }
    }
    assert!(most[0] > 0, "nothing is drawn");
    let size = [width, height];
    (
        std::array::from_fn(|a| (most[a] + 1 - least[a]) as f32),
        std::array::from_fn(|a| (most[a] + 1 + least[a]) as f32 * 0.5 - size[a] as f32 * 0.5),
    )
}

/// Hold `pixels` to a box `across` times as wide as it is tall, in the middle.
fn assert_shape(pixels: &[[u8; 4]], size: [usize; 2], across: f32) {
    let ([w, h], [x, y]) = outline(pixels, size);
    assert!((w - h * across).abs() < 4.0, "{w} by {h}, wanted {across}");
    assert!(x.abs() < 3.0 && y.abs() < 3.0, "off the middle by {x}, {y}");
}

/// The camera both nodes have, straight in front, with no perspective.
fn face_on(app: &mut App, node: NodeId) {
    choose(app, node, "projection", "orthographic");
    choose(app, node, "shading", "flat");
    set(app, node, "orbit", 0.0);
    set(app, node, "tilt", 0.0);
}

/// The converted solid is the file's shape, turns with Transform, and thickens.
#[test]
fn a_model_file_is_a_solid() {
    let mut app = App::headless();
    let gpu = gpu::gpu();
    app.attach_gpu_on(gpu.clone());
    let model = add(&mut app, "model");
    let render = add(&mut app, "solidrender");
    let out = add(&mut app, "output");
    wire(&mut app, (model, "solid"), (render, "solid"));
    wire(&mut app, (render, "output"), (out, "input"));
    choose(&mut app, render, "floor", "none");
    face_on(&mut app, render);
    let path = box_file("solid");
    choose(&mut app, model, "file", path.to_str().unwrap());

    let (front, size) = drawn(&gpu, &mut app, model, out);
    assert_shape(&front, size, 2.0);
    let ([width, _], _) = outline(&front, size);

    set(&mut app, model, "tYaw", 0.25);
    let (side, size) = drawn(&gpu, &mut app, model, out);
    assert_shape(&side, size, 0.5);

    // A tenth of a unit more on each side of a box two wide and one tall.
    set(&mut app, model, "tYaw", 0.0);
    set(&mut app, model, "thickness", 0.1);
    let (thick, size) = drawn(&gpu, &mut app, model, out);
    let ([wider, _], _) = outline(&thick, size);
    assert!((wider / width - 1.1).abs() < 0.03, "{width} to {wider}");
    std::fs::remove_file(path).ok();
}

/// A model whose sheet is six or seven slices wide is whole at every slice: a GPU that puts
/// 7.0 / 7.0 just under 1 read the first of a row off the sheet, and drew the model in shreds.
#[test]
fn a_model_is_whole_however_wide_its_sheet() {
    let mut app = App::headless();
    let gpu = gpu::gpu();
    app.attach_gpu_on(gpu.clone());
    let model = add(&mut app, "model");
    let render = add(&mut app, "solidrender");
    let out = add(&mut app, "output");
    wire(&mut app, (model, "solid"), (render, "solid"));
    wire(&mut app, (render, "output"), (out, "input"));
    choose(&mut app, render, "floor", "none");
    face_on(&mut app, render);
    // Wedges, since a slice read off the sheet is the one beside it mirrored, which a box hides:
    // half of the front is empty. Each as tall and deep as a sheet that many slices wide takes.
    for (columns, half) in [(6, 3.0), (7, 3.5), (12, 6.0)] {
        let file = format!("ssv-model-{}-wedge{columns}.obj", std::process::id());
        let path = std::env::temp_dir().join(file);
        let corners: String = [-half, half]
            .map(|z| format!("v -5 -{half} {z}\nv 5 -{half} {z}\nv -5 {half} {z}\n"))
            .concat();
        let faces = "f 1 3 2\nf 4 5 6\nf 1 2 5 4\nf 2 3 6 5\nf 1 4 6 3\n";
        std::fs::write(&path, format!("{corners}{faces}")).unwrap();
        choose(&mut app, model, "file", path.to_str().unwrap());
        let (front, size) = drawn(&gpu, &mut app, model, out);
        let ([w, h], _) = outline(&front, size);
        let filled = front.iter().filter(|p| p[0] > 60).count() as f32 / (w * h);
        assert!(
            (filled - 0.5).abs() < 0.04,
            "{columns}: {filled} of {w} by {h}"
        );
        std::fs::remove_file(path).ok();
    }
}

/// The turntable draws the file's own triangles, lets the background by, and turns them.
#[test]
fn a_turntable_turns_a_model() {
    let mut app = App::headless();
    let gpu = gpu::gpu();
    app.attach_gpu_on(gpu.clone());
    let table = add(&mut app, "turntable");
    let out = add(&mut app, "output");
    wire(&mut app, (table, "output"), (out, "input"));
    face_on(&mut app, table);
    set(&mut app, table, "speed", 0.0);
    let path = box_file("table");
    choose(&mut app, table, "file", path.to_str().unwrap());

    let (front, size) = drawn(&gpu, &mut app, table, out);
    assert_shape(&front, size, 2.0);
    assert_eq!(
        front[0][..3],
        [0x14, 0x10, 0x19],
        "the background, at a corner"
    );

    set(&mut app, table, "phaseOffset", 0.25);
    let (side, size) = drawn(&gpu, &mut app, table, out);
    assert_shape(&side, size, 0.5);
    std::fs::remove_file(path).ok();
}
