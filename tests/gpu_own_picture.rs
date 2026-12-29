// SPDX-License-Identifier: AGPL-3.0-or-later

//! The picture a Render 3D draws for itself where an effect after it reads it more than once,
//! through the whole app and a real GPU.

#[path = "common/gpu.rs"]
mod gpu;

use eframe::egui;
use std::time::{Duration, Instant};
use supersilvia::compile;
use supersilvia::graph::{ControlValue, NodeId, PortRef};
use supersilvia::render::Gpu;
use supersilvia::synth::Why;
use supersilvia::{App, Command};

/// A picture, rows bottom first, and its width.
type Pixels = (Vec<[u8; 4]>, usize);

fn app() -> (App, Gpu) {
    let mut app = App::headless();
    let gpu = gpu::gpu();
    app.attach_gpu_on(gpu.clone());
    (app, gpu)
}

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

/// A sphere on the checkered floor, in a Render 3D.
fn scene(app: &mut App) -> NodeId {
    let (sphere, render) = (add(app, "sphere"), add(app, "solidrender"));
    wire(app, (sphere, "solid"), (render, "solid"));
    render
}

fn shown(gpu: &Gpu, app: &App, out: NodeId) -> Option<Pixels> {
    let picture = app.ticked()?.published().outputs.get(&out).cloned()?;
    let bytes = gpu::rgba_of(gpu, picture.texture.texture()).concat();
    Some((bytes.as_chunks::<4>().0.to_vec(), picture.width as usize))
}

fn step(app: &mut App) {
    app.publish_plan();
    app.tick(1.0 / 60.0);
    std::thread::sleep(Duration::from_millis(1));
}

/// Tick until every program in the plan is linked and what they draw is shown.
fn settled(gpu: &Gpu, app: &mut App, out: NodeId) -> Pixels {
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut still = 0;
    while still < 8 {
        step(app);
        assert!(Instant::now() < deadline, "never drawn");
        let render = &app.snapshot().render;
        assert!(render.errors.is_empty(), "{:?}", render.errors);
        let ready = render.linking.is_empty()
            && app.ticked().unwrap().published().outputs.contains_key(&out);
        still = if ready { still + 1 } else { 0 };
    }
    shown(gpu, app, out).expect("it is shown")
}

/// How far apart two pictures are: the worst channel of the worst pixel, and the mean.
fn apart(a: &Pixels, b: &Pixels) -> (u8, f64) {
    assert_eq!((a.0.len(), a.1), (b.0.len(), b.1), "the same size");
    let each = a.0.iter().zip(&b.0);
    let each = each.flat_map(|(a, b)| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)));
    let sum: f64 = each.clone().map(f64::from).sum();
    (each.max().unwrap(), sum / (a.0.len() * 4) as f64)
}

/// A Blur of no width over a Render 3D is the Render 3D, to the pixel and to the frame's edge:
/// every pixel of the frame lies on a texel of the picture, whatever the Output's size.
#[test]
fn a_renders_own_picture_lies_on_the_frames_pixels() {
    for size in ["640x360", "333x217"] {
        let (mut app, gpu) = app();
        let render = scene(&mut app);
        let (blur, out) = (add(&mut app, "blur"), add(&mut app, "output"));
        choose(&mut app, out, "resolution", size);
        wire(&mut app, (render, "output"), (out, "input"));
        let plain = settled(&gpu, &mut app, out);
        assert_eq!(app.draws(render), None, "read once, it is drawn in place");

        set(&mut app, blur, "blurX", 0.0);
        set(&mut app, blur, "blurY", 0.0);
        wire(&mut app, (render, "output"), (blur, "input"));
        wire(&mut app, (blur, "output"), (out, "input"));
        let blurred = settled(&gpu, &mut app, out);
        assert_eq!(app.draws(render), Some(Why::Frame(out)));
        let (worst, mean) = apart(&plain, &blurred);
        assert!(worst <= 8 && mean < 0.05, "{size}: {worst}, {mean}");
    }
}

/// Putting a Blur after a Render 3D keeps the last picture up until the render has one of its
/// own, and never shows black.
#[test]
fn an_effect_added_to_a_render_shows_no_black() {
    let (mut app, gpu) = app();
    let render = scene(&mut app);
    let (blur, out) = (add(&mut app, "blur"), add(&mut app, "output"));
    choose(&mut app, out, "resolution", "320x180");
    wire(&mut app, (render, "output"), (out, "input"));
    settled(&gpu, &mut app, out);

    wire(&mut app, (render, "output"), (blur, "input"));
    wire(&mut app, (blur, "output"), (out, "input"));
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut own = 0;
    while own < 20 {
        assert!(Instant::now() < deadline, "never drawn");
        step(&mut app);
        let (pixels, _) = shown(&gpu, &app, out).expect("it stays shown");
        let lit = pixels.iter().filter(|p| p[0] > 24).count();
        assert!(lit > pixels.len() / 4, "{lit} of {} lit", pixels.len());
        let linking = &app.snapshot().render.linking;
        own += usize::from(app.draws(render).is_some() && linking.is_empty());
    }
}

/// An edit to the solid reaches the picture, and one read in frames of two shapes covers both.
#[test]
fn a_renders_own_picture_follows_the_solid_and_every_reader() {
    let (mut app, gpu) = app();
    let render = scene(&mut app);
    let sphere = app.graph().iter().map(|(id, _)| id).min().unwrap();
    let (blur, wide, tall) = (
        add(&mut app, "blur"),
        add(&mut app, "output"),
        add(&mut app, "output"),
    );
    choose(&mut app, wide, "resolution", "320x180");
    choose(&mut app, tall, "resolution", "180x320");
    wire(&mut app, (render, "output"), (blur, "input"));
    wire(&mut app, (blur, "output"), (wide, "input"));
    wire(&mut app, (blur, "output"), (tall, "input"));
    let before = settled(&gpu, &mut app, wide);
    let job = app.synth_job();
    let own = job.outputs.iter().find(|o| o.node == render).unwrap();
    // 320 at 180 tall is 569 at 320, and sixteen pixels more on every side.
    assert_eq!(own.resolution, (569 + 32, 320 + 32));
    let place = |id| job.outputs.iter().position(|o| o.node == id).unwrap();
    assert!(place(render) < place(wide) && place(render) < place(tall));

    set(&mut app, sphere, "radius", 0.3);
    let after = settled(&gpu, &mut app, wide);
    assert!(apart(&before, &after).0 > 40, "a smaller sphere shows");
}

/// A loop through a render's own picture draws, each waiting for the other's program or not: the
/// Output's last frame is painted on the solid whose render the Output blurs.
#[test]
fn a_loop_through_a_renders_own_picture_draws() {
    let (mut app, gpu) = app();
    let (sphere, painted) = (add(&mut app, "sphere"), add(&mut app, "surfacetexture"));
    let (render, blur) = (add(&mut app, "solidrender"), add(&mut app, "blur"));
    let out = add(&mut app, "output");
    choose(&mut app, out, "resolution", "320x180");
    wire(&mut app, (sphere, "solid"), (painted, "input"));
    wire(&mut app, (painted, "solid"), (render, "solid"));
    wire(&mut app, (render, "output"), (blur, "input"));
    wire(&mut app, (blur, "output"), (out, "input"));
    wire(&mut app, (out, "frame"), (painted, "picture"));
    let (pixels, _) = settled(&gpu, &mut app, out);
    let lit = pixels.iter().filter(|p| p[0] > 24).count();
    assert!(lit > pixels.len() / 4, "{lit} of {} lit", pixels.len());
    let job = app.synth_job();
    let place = |id| job.outputs.iter().position(|o| o.node == id).unwrap();
    assert!(place(render) < place(out));
}

/// A render's picture and its Mask read once each are one march: the module that reads them runs
/// neither, and the render draws both into one picture of its own. What shows is what each gives by
/// itself, and unplugging the Mask puts the render back in place.
#[test]
fn a_renders_picture_and_mask_are_drawn_by_one_march() {
    let (mut app, gpu) = app();
    let render = scene(&mut app);
    let (sky, rgba) = (add(&mut app, "lineargradient"), add(&mut app, "rgba"));
    let (behind, mix, out) = (
        add(&mut app, "checkerboard"),
        add(&mut app, "mix"),
        add(&mut app, "output"),
    );
    choose(&mut app, out, "resolution", "320x180");
    choose(&mut app, render, "floor", "none");
    wire(&mut app, (sky, "output"), (render, "sky"));

    wire(&mut app, (render, "output"), (out, "input"));
    let picture = settled(&gpu, &mut app, out);
    wire(&mut app, (render, "mask"), (rgba, "r"));
    wire(&mut app, (rgba, "output"), (out, "input"));
    let mask = settled(&gpu, &mut app, out);
    assert_eq!(
        app.draws(render),
        None,
        "either by itself is drawn in place"
    );
    wire(&mut app, (behind, "output"), (out, "input"));
    let behind_it = settled(&gpu, &mut app, out);

    wire(&mut app, (behind, "output"), (mix, "a"));
    wire(&mut app, (render, "output"), (mix, "b"));
    wire(&mut app, (render, "mask"), (mix, "amount"));
    wire(&mut app, (mix, "output"), (out, "input"));
    let keyed = settled(&gpu, &mut app, out);
    assert_eq!(app.draws(render), Some(Why::Frame(out)));
    let reader = compile::wgsl::build_drawn(app.graph(), out).unwrap();
    assert!(!reader.body.contains("fn sphere"), "it runs no render");
    let own = compile::wgsl::build_picture(app.graph(), render, &["output", "mask"]).unwrap();
    assert_eq!(own.body.matches("sd_march = true;").count(), 1, "one march");
    assert_eq!(own.ports, ["output", "mask"]);

    let mut by_hand = behind_it.clone();
    for (i, to) in by_hand.0.iter_mut().enumerate() {
        let share = f32::from(mask.0[i][0]) / 255.0;
        for (to, over) in to.iter_mut().zip(picture.0[i]) {
            *to = (f32::from(*to) * (1.0 - share) + f32::from(over) * share).round() as u8;
        }
    }
    let (worst, mean) = apart(&by_hand, &keyed);
    assert!(worst <= 8 && mean < 0.1, "{worst}, {mean}");

    wire(&mut app, (render, "output"), (out, "input"));
    let alone = settled(&gpu, &mut app, out);
    assert_eq!(app.draws(render), None, "back in place");
    assert_eq!(apart(&picture, &alone).0, 0);
}

/// The thumbnails beside a render's picture and its Mask come of one run, called once in the
/// pass: the mask's cells are 1 where the solid is and 0 where it is not.
#[test]
fn a_renders_two_thumbnails_are_one_run() {
    let (mut app, _gpu) = app();
    let render = scene(&mut app);
    choose(&mut app, render, "floor", "none");
    let (picture, mask) = (PortRef::new(render, "output"), PortRef::new(render, "mask"));
    let deadline = Instant::now() + Duration::from_secs(120);
    while ![picture, mask]
        .map(|p| app.snapshot().thumbs.contains_key(&p))
        .iter()
        .all(|t| *t)
    {
        assert!(Instant::now() < deadline, "no thumbnails");
        step(&mut app);
    }
    let thumbs = &app.snapshot().thumbs;
    assert!(thumbs[&mask].number && !thumbs[&picture].number);
    let (middle, corner) = (13 * compile::THUMB_W + compile::THUMB_W / 2, 0);
    let covered = |cell: usize| f32::from_bits(thumbs[&mask].words[cell]);
    assert_eq!((covered(middle), covered(corner)), (1.0, 0.0));
    assert_ne!(
        thumbs[&picture].words[middle],
        thumbs[&picture].words[corner]
    );

    let passes = compile::wgsl::build_pass(app.graph(), app.graph().default_workspace(), &[], true);
    let calls = format!("solidrender{render}_output(tp)");
    assert_eq!(passes[0].body.matches(&calls).count(), 1);
    assert!(
        !passes[0]
            .body
            .contains(&format!("fn solidrender{render}_mask"))
    );
}
