// SPDX-License-Identifier: AGPL-3.0-or-later

//! A timeline's picture, laid together on the GPU and read back: where a layer goes and what is
//! cut from it, its edges, its opacity, the nine modes over an opaque and a half-transparent
//! ground and against Layer Blend itself, the eight ways across, the order of layers, which
//! frame of an Output is shown, a size changed, a supersampled render and what is read back.
//!
//! The expected values are worked out by hand. A frame's rows are bottom first, so [`Seen::at`]
//! counts `y` up, as a shot's own Y does.

mod common;
#[path = "common/gpu.rs"]
mod gpu;

use gpu::{drain, floats_of, job, link_all, module, resolved, tick};
use std::sync::Arc;
use supersilvia::compile::{self, Shader};
use supersilvia::graph::{ControlValue, Graph, NodeId, PortRef};
use supersilvia::mixer::Method;
use supersilvia::nodes::{Frame, Pixels};
use supersilvia::render::readback::Alpha;
use supersilvia::render::{FrameJob, Gpu, OutputJob, OutputMode, Renderer, SourceJob};
use supersilvia::timeline::{Blend, ClipId, Fit, Layer, Layers, Over, Picture, Shot};

const DRAW: OutputMode = OutputMode::Draw;
/// The timeline.
const TL: NodeId = NodeId(100);

type Color = [f32; 4];
const CLEAR: Color = [0.0; 4];
const RED: Color = [1.0, 0.0, 0.0, 1.0];
const GREEN: Color = [0.0, 1.0, 0.0, 1.0];
const BLUE: Color = [0.0, 0.0, 1.0, 1.0];
const WHITE: Color = [1.0; 4];

// ------------------------------------------------------------------------------ the helpers

/// The timeline's job.
fn laid(node: NodeId, size: (u32, u32), layers: Vec<Layer>, mode: OutputMode) -> OutputJob {
    OutputJob {
        node,
        resolution: size,
        scale: 1,
        shader: None,
        source: 0,
        mode,
        uniforms: Vec::new(),
        taps: 0,
        clear: false,
        layers: Some(Arc::new(Layers {
            layers,
            warming: Vec::new(),
        })),
    }
}

/// An Output's module drawing one premultiplied color everywhere.
fn card([r, g, b, a]: Color) -> Arc<Shader> {
    module(
        &[],
        &[],
        &format!(
            "
@fragment
fn fs_main(@builtin(position) frag_coord: vec4f) -> @location(0) vec4f {{
    return vec4f({r:?}, {g:?}, {b:?}, {a:?});
}}
"
        ),
    )
}

/// A frame read back.
struct Seen {
    width: usize,
    pixels: Vec<Color>,
}

impl Seen {
    /// The pixel `x` from the left and `y` from the bottom.
    fn at(&self, x: usize, y: usize) -> Color {
        self.pixels[y * self.width + x]
    }

    /// Hold every pixel to what `want` says is there, within a step of eight bits.
    #[track_caller]
    fn holds(&self, what: &str, want: impl Fn(usize, usize) -> Color) {
        for (i, got) in self.pixels.iter().enumerate() {
            let (x, y) = (i % self.width, i / self.width);
            near(*got, want(x, y), &format!("{what}: {x}, {y}"));
        }
    }
}

#[track_caller]
fn near(got: Color, want: Color, what: &str) {
    let off = got
        .iter()
        .zip(want)
        .any(|(g, w)| (g - w).abs() > 1.0 / 255.0);
    assert!(!off, "{what} is {got:?} and not {want:?}");
}

/// A renderer holding one timeline and some Outputs of one color each, all linked.
struct Bench {
    gpu: Gpu,
    renderer: Renderer,
    cards: Vec<(NodeId, Arc<Shader>)>,
    /// What the timeline's node published.
    sources: Vec<(PortRef, Arc<Frame>)>,
}

impl Bench {
    /// Output 1 draws the first of `colors`, Output 2 the second, and so on.
    fn new(colors: &[Color]) -> Self {
        let shaders = colors.iter().map(|c| card(*c)).collect();
        Self::with(shaders)
    }

    fn with(shaders: Vec<Arc<Shader>>) -> Self {
        let gpu = gpu::gpu();
        let mut renderer = Renderer::new(gpu.clone()).expect("renderer");
        let cards: Vec<_> = (1..).map(NodeId).zip(shaders).collect();
        link_all(&mut renderer, &|send, mode| {
            let cards = cards.iter();
            std::iter::once(laid(TL, (8, 8), Vec::new(), mode))
                .chain(cards.map(|(id, s)| job(*id, (8, 8), s, send, mode, Vec::new())))
                .collect()
        });
        Self {
            gpu,
            renderer,
            cards,
            sources: Vec::new(),
        }
    }

    /// Publish a picture of the timeline's own: `rows` top first, each a color a pixel.
    fn publish(&mut self, key: &'static str, rows: &[Vec<[u8; 4]>]) -> Picture {
        let frame = Frame {
            width: rows[0].len() as u32,
            height: rows.len() as u32,
            pixels: Pixels::Bytes(rows.concat().concat()),
        };
        let port = PortRef::new(TL, key);
        self.sources.push((port, Arc::new(frame)));
        Picture::Source(port)
    }

    /// One tick at `time`: the timeline ahead of the Outputs it shows, so nothing here rests on
    /// where a plan happens to put it.
    fn job(&self, time: f32, timeline: OutputJob) -> FrameJob {
        let cards = self.cards.iter();
        let outputs = std::iter::once(timeline)
            .chain(cards.map(|(id, s)| job(*id, (8, 8), s, false, DRAW, Vec::new())))
            .collect();
        let sources = self.sources.iter();
        FrameJob {
            sources: sources
                .map(|(port, frame)| SourceJob::new(*port, Arc::clone(frame)))
                .collect(),
            ..tick(time, outputs)
        }
    }

    fn seen(&self) -> Seen {
        let texture = self.renderer.texture_of(TL).expect("drawn");
        let floats = floats_of(&self.gpu, &texture);
        Seen {
            width: texture.width() as usize,
            pixels: floats.as_chunks::<4>().0.to_vec(),
        }
    }

    /// `layers`, back first, in a frame of `size`.
    fn draw(&mut self, size: (u32, u32), layers: Vec<Layer>) -> Seen {
        self.renderer
            .draw(&self.job(0.0, laid(TL, size, layers, DRAW)));
        drain(&self.gpu);
        assert_eq!(self.renderer.errors.get(&TL), None);
        self.seen()
    }
}

fn shot(picture: Picture) -> Shot {
    Shot {
        picture,
        fit: Fit::Inside,
        at: [0.0, 0.0],
        scale: 1.0,
        turn: 0.0,
        crop: [0.0; 4],
        mirror: false,
        opacity: 1.0,
    }
}

fn output(id: u32) -> Shot {
    shot(Picture::Output(NodeId(id)))
}

/// `shot` as a layer, blended by `blend`.
fn layer(shot: Shot, blend: Blend) -> Layer {
    Layer {
        clip: ClipId(1),
        shot,
        blend,
        over: None,
    }
}

fn normal(shot: Shot) -> Layer {
    layer(shot, Blend::Normal)
}

/// `amount` of the way from one shot to another.
fn across(first: Shot, second: Shot, method: Method, amount: f32) -> Layer {
    Layer {
        over: Some(Over {
            clip: ClipId(2),
            shot: second,
            blend: Blend::Normal,
            method,
            amount,
        }),
        ..normal(first)
    }
}

/// `width` by `height`: red at the top left, green at the top right, blue at the bottom left and
/// white at the bottom right.
fn quarters(width: usize, height: usize) -> Vec<Vec<[u8; 4]>> {
    let bytes = |c: Color| c.map(|v| (v * 255.0) as u8);
    let row = |left, right| {
        let mut row = vec![bytes(left); width / 2];
        row.resize(width, bytes(right));
        row
    };
    let mut rows = vec![row(RED, GREEN); height / 2];
    rows.resize(height, row(BLUE, WHITE));
    rows
}

/// The color of [`quarters`] at a place in it, from the left and from the top.
fn quarter(right: bool, low: bool) -> Color {
    match (right, low) {
        (false, false) => RED,
        (true, false) => GREEN,
        (false, true) => BLUE,
        (true, true) => WHITE,
    }
}

// ---------------------------------------------------------------------------- where it goes

/// A picture fills the frame of its own shape, the right way up, whichever way its rows lie: an
/// upload's are top first and an Output's bottom first.
#[test]
fn a_picture_is_the_right_way_up() {
    let rows = module(
        &[],
        &[],
        "
@fragment
fn fs_main(@builtin(position) frag_coord: vec4f) -> @location(0) vec4f {
    return select(vec4f(1.0, 0.0, 0.0, 1.0), vec4f(0.0, 0.0, 1.0, 1.0), frag_coord.y < 4.0);
}
",
    );
    let mut bench = Bench::with(vec![rows]);
    let picture = bench.publish("frame", &quarters(16, 8));
    let seen = bench.draw((16, 8), vec![normal(shot(picture))]);
    seen.holds("an upload", |x, y| quarter(x >= 8, y < 4));
    let seen = bench.draw((8, 8), vec![normal(output(1))]);
    seen.holds("an Output", |_, y| if y < 4 { BLUE } else { RED });
}

/// Half as large and a unit right and half a unit down: the frame is 2 tall, so in 16 by 8 pixels
/// a unit is 4, and the picture's 8 by 4 are about (12, 2).
#[test]
fn a_shot_is_scaled_about_its_middle_and_moved_in_the_frames_units() {
    let mut bench = Bench::new(&[]);
    let picture = bench.publish("frame", &quarters(16, 8));
    let placed = Shot {
        at: [1.0, -0.5],
        scale: 0.5,
        ..shot(picture)
    };
    let seen = bench.draw((16, 8), vec![normal(placed)]);
    seen.holds("placed", |x, y| match (x, y) {
        (8.., 0..4) => quarter(x >= 12, y < 2),
        _ => CLEAR,
    });
}

/// A square in a frame twice as wide as it is tall: inside, it is as tall as the frame and stands
/// in the middle half. Filling, it is as wide and shows its middle half.
#[test]
fn a_picture_fits_inside_the_frame_or_fills_it() {
    let mut bench = Bench::new(&[]);
    let picture = bench.publish("frame", &quarters(8, 8));
    let seen = bench.draw((16, 8), vec![normal(shot(picture))]);
    seen.holds("inside", |x, y| match x {
        4..12 => quarter(x >= 8, y < 4),
        _ => CLEAR,
    });
    let fill = Shot {
        fit: Fit::Fill,
        ..shot(picture)
    };
    // Its 8 rows over 16, so the colors meet over the two rows either side of the middle.
    let seen = bench.draw((16, 8), vec![normal(fill)]);
    for (x, y) in [(0, 0), (6, 2), (9, 2), (15, 5), (0, 7), (15, 7)] {
        near(seen.at(x, y), quarter(x >= 8, y < 4), "filling");
    }
}

/// At its own size a picture's pixels are the frame's, an odd one's too. In a render drawn twice
/// as large it covers twice as many, in the same place.
#[test]
fn a_picture_at_its_own_size_is_drawn_pixel_for_pixel() {
    let mut bench = Bench::new(&[]);
    let byte = |x: usize, y: usize| [(40 * x + 20) as u8, (60 * y + 30) as u8, 90, 255];
    let rows: Vec<Vec<[u8; 4]>> = (0..3)
        .map(|y| (0..5).map(|x| byte(x, y)).collect())
        .collect();
    let picture = bench.publish("words", &rows);
    let own = Shot {
        fit: Fit::Own,
        ..shot(picture)
    };
    // 5 by 3 in 16 by 8: from 5 across and from 2 up.
    let want = |x: usize, y: usize| match (x, y) {
        (5..10, 2..5) => byte(x - 5, 4 - y).map(|v| f32::from(v) / 255.0),
        _ => CLEAR,
    };
    let seen = bench.draw((16, 8), vec![normal(own.clone())]);
    seen.holds("once", want);
    let twice = OutputJob {
        scale: 2,
        ..laid(TL, (32, 16), vec![normal(own)], DRAW)
    };
    bench.renderer.draw(&bench.job(0.0, twice));
    drain(&bench.gpu);
    let seen = bench.seen();
    // From 10 across to 20, and from 4 up to 10.
    for (x, y) in [(10, 4), (19, 4), (10, 9), (19, 9)] {
        assert_eq!(seen.at(x, y)[3], 1.0, "{x}, {y}");
    }
    for (x, y) in [(9, 4), (20, 4), (10, 3), (10, 10)] {
        assert_eq!(seen.at(x, y), CLEAR, "{x}, {y}");
    }
}

/// A quarter turn counter-clockwise takes the top right to the top left, and an eighth stands a
/// square on its corner, its edges softened by the part of a pixel they cover.
#[test]
fn a_turn_is_counter_clockwise() {
    let mut bench = Bench::new(&[WHITE]);
    let picture = bench.publish("frame", &quarters(8, 8));
    let turned = Shot {
        turn: 0.25,
        ..shot(picture)
    };
    let seen = bench.draw((8, 8), vec![normal(turned)]);
    seen.holds("a quarter", |x, y| match (x >= 4, y < 4) {
        (false, false) => GREEN,
        (true, false) => WHITE,
        (false, true) => RED,
        (true, true) => BLUE,
    });

    // 20 across in a frame of 40, so its corners are 14.142 from the middle.
    let stood = Shot {
        turn: 0.125,
        scale: 0.5,
        ..output(1)
    };
    let seen = bench.draw((40, 40), vec![normal(stood)]);
    near(seen.at(20, 20), WHITE, "the middle");
    // Half a pixel right and 13.5 up: 0.100 inside the one edge, so it covers 0.600 of it.
    near(seen.at(20, 33), [0.6005; 4], "under the top corner");
    near(seen.at(28, 28), CLEAR, "where its corner was");
}

/// A mirror is left for right, and a turn is of the mirrored picture.
#[test]
fn a_mirror_is_left_for_right() {
    let mut bench = Bench::new(&[]);
    let picture = bench.publish("frame", &quarters(8, 8));
    let mirrored = Shot {
        mirror: true,
        ..shot(picture)
    };
    let seen = bench.draw((8, 8), vec![normal(mirrored.clone())]);
    seen.holds("mirrored", |x, y| quarter(x < 4, y < 4));
    let turned = Shot {
        turn: 0.25,
        ..mirrored
    };
    // Mirrored, the top right is red, which a quarter turn takes to the top left.
    let seen = bench.draw((8, 8), vec![normal(turned)]);
    near(seen.at(1, 6), RED, "the top left");
    near(seen.at(1, 1), GREEN, "the bottom left");
}

/// A quarter from the left, an eighth from the right and half from the top of 8 by 8. What is left
/// stays where it was, and mirrored it is the same part of the picture.
#[test]
fn a_crop_is_a_share_of_the_pictures_own_sides() {
    let mut bench = Bench::new(&[]);
    let picture = bench.publish("frame", &quarters(8, 8));
    let cut = Shot {
        crop: [0.25, 0.125, 0.5, 0.0],
        ..shot(picture)
    };
    let seen = bench.draw((8, 8), vec![normal(cut.clone())]);
    seen.holds("cut", |x, y| match (x, y) {
        (2..7, 0..4) => quarter(x >= 4, true),
        _ => CLEAR,
    });
    let mirrored = Shot {
        mirror: true,
        ..cut
    };
    let seen = bench.draw((8, 8), vec![normal(mirrored)]);
    seen.holds("cut and mirrored", |x, y| match (x, y) {
        (1..6, 0..4) => quarter(x < 4, true),
        _ => CLEAR,
    });
    // Half a pixel cut leaves half of it, and none of what was cut in it.
    let thin = Shot {
        crop: [0.5625, 0.0, 0.0, 0.0],
        ..shot(picture)
    };
    let seen = bench.draw((8, 8), vec![normal(thin)]);
    near(seen.at(3, 6), CLEAR, "past the cut");
    near(seen.at(4, 6), [0.0, 0.5, 0.0, 0.5], "on the cut");
    near(seen.at(5, 6), GREEN, "inside the cut");
}

/// A picture much smaller than it is keeps its average, and does not shimmer between its lines.
#[test]
fn a_picture_drawn_small_is_averaged() {
    let mut bench = Bench::new(&[]);
    let line = |x: usize| {
        if x.is_multiple_of(2) {
            [255; 4]
        } else {
            [0, 0, 0, 255]
        }
    };
    let rows: Vec<Vec<[u8; 4]>> = vec![(0..512).map(line).collect(); 512];
    let picture = bench.publish("lines", &rows);
    // 512 lines of one pixel over 128, 70, 37 and 24.
    for size in [128, 70, 37, 24] {
        let seen = bench.draw((size, size), vec![normal(shot(picture))]);
        let worst = seen
            .pixels
            .iter()
            .map(|p| (p[0] - 0.5).abs())
            .fold(0.0, f32::max);
        assert!(worst < 0.1, "{size}: {worst} from gray");
        let alpha = seen.pixels.iter().map(|p| p[3]).fold(1.0, f32::min);
        assert!(alpha > 0.999, "{size}: and opaque, not {alpha}");
    }
}

/// A clip at the frame's own size is the texture a Video node draws, to the last bit.
#[test]
fn a_clip_at_its_own_size_is_what_a_video_node_draws() {
    for (width, height, alpha) in [(1920, 1080, false), (357, 201, true)] {
        let (graph, video, out) = gpu::one_node("video");
        let shader = Arc::new(compile::wgsl::build(&graph, out).expect("connected"));
        let mut bench = Bench::new(&[]);
        let mut state = 0x9E37_79B9_u32;
        let mut noise = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state
        };
        let bytes: Vec<u8> = (0..width * height)
            .flat_map(|_| {
                let [r, g, b, a] = noise().to_ne_bytes();
                let a = if alpha { a } else { 255 };
                [r.min(a), g.min(a), b.min(a), a]
            })
            .collect();
        let port = PortRef::new(video, "frame");
        let frame = Arc::new(Frame {
            width,
            height,
            pixels: Pixels::Bytes(bytes),
        });
        bench.sources.push((port, frame));
        let size = (width, height);
        let layers = vec![normal(shot(Picture::Source(port)))];
        let mut send = true;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while send || bench.renderer.is_linking(out) {
            let values = resolved(&graph, &shader);
            let mut both = bench.job(0.0, laid(TL, size, layers.clone(), DRAW));
            both.outputs
                .push(job(out, size, &shader, send, DRAW, values));
            bench.renderer.draw(&both);
            drain(&bench.gpu);
            send = false;
            assert!(std::time::Instant::now() < deadline, "it never linked");
        }
        let mut both = bench.job(0.0, laid(TL, size, layers, DRAW));
        let values = resolved(&graph, &shader);
        both.outputs
            .push(job(out, size, &shader, false, DRAW, values));
        bench.renderer.draw(&both);
        drain(&bench.gpu);
        let node = bench.renderer.read_output(out).expect("drawn").2;
        let clip = bench.renderer.read_output(TL).expect("drawn").2;
        let off = node.iter().zip(&clip).filter(|(a, b)| a != b).count();
        assert_eq!(off, 0, "{width}x{height}");
        assert!(node.iter().any(|b| *b != 0), "and not of nothing");
    }
}

// ------------------------------------------------------------------------------- how it is laid

#[test]
fn opacity_scales_the_premultiplied_color() {
    let mut bench = Bench::new(&[[0.5, 0.25, 0.0, 0.5]]);
    let half = Shot {
        opacity: 0.5,
        ..output(1)
    };
    let seen = bench.draw((8, 8), vec![normal(half)]);
    seen.holds("half of it", |_, _| [0.25, 0.125, 0.0, 0.25]);
}

/// Back first: the last layer is in front.
#[test]
fn layers_are_laid_back_first() {
    let mut bench = Bench::new(&[RED, GREEN, BLUE]);
    let small = |id, scale| Shot {
        scale,
        ..output(id)
    };
    let layers = vec![
        normal(output(1)),
        normal(small(2, 0.75)),
        normal(small(3, 0.25)),
    ];
    let seen = bench.draw((8, 8), layers);
    let inside = |v: usize, by: usize| (by..8 - by).contains(&v);
    seen.holds("nested", |x, y| {
        if inside(x, 3) && inside(y, 3) {
            BLUE
        } else if inside(x, 1) && inside(y, 1) {
            GREEN
        } else {
            RED
        }
    });
}

/// The ground and the color in front of it, and each mode's blend of the two worked out from the
/// formulas of the W3C's Compositing and Blending.
const GROUND: [f32; 3] = [0.25, 0.75, 0.5];
const FRONT: [f32; 3] = [0.75, 0.5, 0.25];
const BLENDED: [(Blend, [f32; 3]); 9] = [
    (Blend::Normal, [0.75, 0.5, 0.25]),
    (Blend::Add, [1.0, 1.25, 0.75]),
    (Blend::Multiply, [0.1875, 0.375, 0.125]),
    (Blend::Screen, [0.8125, 0.875, 0.625]),
    (Blend::Overlay, [0.375, 0.75, 0.25]),
    (Blend::Soft, [0.34375, 0.75, 0.375]),
    (Blend::Hard, [0.625, 0.75, 0.25]),
    (Blend::Difference, [0.5, 0.25, 0.25]),
    (Blend::Exclusion, [0.625, 0.5, 0.5]),
];

/// Straight `rgb` at `alpha`, premultiplied.
fn at_alpha(rgb: [f32; 3], alpha: f32) -> Color {
    let [r, g, b] = rgb.map(|v| v * alpha);
    [r, g, b, alpha]
}

/// Each mode over an opaque ground and over one that is half there, in front whole and half there.
#[test]
fn every_mode_blends_as_it_is_defined() {
    let mut bench = Bench::new(&[
        at_alpha(GROUND, 1.0),
        at_alpha(GROUND, 0.5),
        at_alpha(FRONT, 1.0),
    ]);
    for (blend, blended) in BLENDED {
        for (ground, under) in [(1, 1.0), (2, 0.5)] {
            for opacity in [1.0, 0.5] {
                let front = Shot {
                    opacity,
                    ..output(3)
                };
                let layers = vec![normal(output(ground)), layer(front, blend)];
                let seen = bench.draw((8, 8), layers);
                // Where only one is, itself. Where both are, what they blend to.
                let color = |i: usize| {
                    opacity * (1.0 - under) * FRONT[i]
                        + under * (1.0 - opacity) * GROUND[i]
                        + opacity * under * blended[i]
                };
                let alpha = opacity + under * (1.0 - opacity);
                let want = [color(0), color(1), color(2), alpha];
                let what = format!("{blend:?}, {opacity} over {under}");
                near(seen.at(3, 3), want, &what);
            }
        }
    }
}

/// The nine are Layer Blend's: the node and a clip give one color for the same two.
#[test]
fn every_mode_is_what_layer_blend_draws() {
    const PAIRS: [(Color, Color); 3] = [
        ([0.8, 0.3, 0.1, 1.0], [0.2, 0.6, 0.9, 0.7]),
        ([0.4, 0.9, 0.6, 0.35], [0.7, 0.1, 0.5, 1.0]),
        ([0.1, 0.5, 0.95, 0.6], [0.9, 0.45, 0.3, 0.25]),
    ];
    let straight = |[r, g, b, a]: Color| at_alpha([r, g, b], a);
    let colors: Vec<Color> = PAIRS
        .iter()
        .flat_map(|(b, f)| [straight(*b), straight(*f)])
        .collect();
    let mut bench = Bench::new(&colors);
    let modes = supersilvia::nodes::mix::LAYERBLEND
        .option("blend_mode")
        .expect("it has one")
        .choices;
    for (blend, (mode, _)) in Blend::ALL.into_iter().zip(modes) {
        for (pair, (ground, front)) in (0..).zip(PAIRS) {
            let mut graph = Graph::new();
            let mut add = |slug| {
                supersilvia::nodes::add_to_graph(&mut graph, slug, emath::Pos2::ZERO).expect("node")
            };
            let (node, out) = (add("layerblend"), add("output"));
            let made = graph.get_mut(node).expect("added");
            let mut set = |key, color| {
                made.controls.insert(key, ControlValue::Color(color));
            };
            set("background", ground);
            set("foreground", front);
            made.options.insert("blend_mode", (*mode).to_string());
            graph
                .connect(PortRef::new(node, "output"), PortRef::new(out, "input"))
                .expect("connect");
            let (shader, values) = gpu::compiled(&graph, out);
            let mut renderer = Renderer::new(bench.gpu.clone()).expect("renderer");
            let outputs =
                |send: bool, mode| vec![job(out, (8, 8), &shader, send, mode, values.clone())];
            link_all(&mut renderer, &outputs);
            renderer.draw(&tick(0.0, outputs(false, DRAW)));
            let texture = renderer.texture_of(out).expect("drawn");
            let node = floats_of(&bench.gpu, &texture);

            let layers = vec![
                normal(output(2 * pair + 1)),
                layer(output(2 * pair + 2), blend),
            ];
            let clip = bench.draw((8, 8), layers).at(0, 0);
            for (i, (clip, node)) in clip.iter().zip(&node[..4]).enumerate() {
                let off = (clip - node).abs();
                assert!(off < 2e-3, "{mode}, {pair}, channel {i}: {clip} and {node}");
            }
        }
    }
}

/// A layer that reads what is beneath it reads all of it, layers that did the same among them,
/// and leaves what it does not cover as it was.
#[test]
fn a_mode_reads_every_layer_beneath_it() {
    let mut bench = Bench::new(&[[0.5, 0.5, 0.5, 1.0], [0.25, 0.5, 1.0, 1.0]]);
    let left = Shot {
        crop: [0.0, 0.5, 0.0, 0.0],
        ..output(2)
    };
    let low = Shot {
        crop: [0.0, 0.0, 0.5, 0.0],
        ..output(2)
    };
    let layers = vec![
        normal(output(1)),
        layer(left, Blend::Multiply),
        layer(low.clone(), Blend::Difference),
        layer(low, Blend::Add),
    ];
    let seen = bench.draw((8, 8), layers);
    // Gray by (1/4, 1/2, 1), then the difference from the same and that added.
    near(seen.at(6, 6), [0.5, 0.5, 0.5, 1.0], "the ground");
    near(seen.at(1, 6), [0.125, 0.25, 0.5, 1.0], "one");
    near(seen.at(6, 1), [0.5, 0.5, 1.5, 1.0], "the other two");
    near(seen.at(1, 1), [0.375, 0.75, 1.5, 1.0], "all three");
}

// ------------------------------------------------------------------------------ the way across

/// Dark on the left and light on the right, crossed to blue in a frame of 16 by 8 by each of the
/// eight ways, at the start, half way and at the end.
#[test]
fn every_way_across_starts_at_one_picture_and_ends_at_the_other() {
    let sides = module(
        &[],
        &[],
        "
@fragment
fn fs_main(@builtin(position) frag_coord: vec4f) -> @location(0) vec4f {
    return vec4f(vec3f(select(0.25, 0.75, frag_coord.x >= 4.0)), 1.0);
}
",
    );
    let mut bench = Bench::with(vec![sides, card(BLUE)]);
    let fill = |id| Shot {
        fit: Fit::Fill,
        ..output(id)
    };
    let gray = |x: usize| if x < 8 { 0.25 } else { 0.75 };
    // The pixels either side of the middle are between the two grays.
    let clear = |x: usize| !(7..9).contains(&x);
    for method in Method::ALL {
        for (amount, second) in [(0.0, false), (1.0, true)] {
            let seen = bench.draw((16, 8), vec![across(fill(1), fill(2), method, amount)]);
            for (x, y) in [(0, 0), (6, 3), (9, 4), (15, 7), (2, 7), (13, 0)] {
                let g = gray(x);
                let want = if second { BLUE } else { [g, g, g, 1.0] };
                near(
                    seen.at(x, y),
                    want,
                    &format!("{method:?} at {amount}: {x}, {y}"),
                );
            }
        }
        let seen = bench.draw((16, 8), vec![across(fill(1), fill(2), method, 0.5)]);
        for (i, got) in seen.pixels.iter().enumerate() {
            let (x, y) = (i % 16, i / 16);
            if !clear(x) {
                continue;
            }
            let second = match method {
                Method::Blend => {
                    let g = gray(x) / 2.0;
                    near(*got, [g, g, g + 0.5, 1.0], "half of each");
                    continue;
                }
                // Half of the way across, or the dark half.
                Method::HorizontalWipe | Method::DarkFirst => x < 8,
                Method::VerticalWipe => y < 4,
                // Half of the way to a corner, which is 8.94 pixels from the middle.
                Method::RadialWipe => (x as f32 - 7.5).hypot(y as f32 - 3.5) < 4.472,
                Method::LightFirst => x >= 8,
                // Squares of an eighth: two pixels by one, every other the other way up.
                Method::Checkerboard => {
                    if (x / 2 + y) % 2 == 1 {
                        y < 4
                    } else {
                        y >= 4
                    }
                }
                // A row a line, every other from the other side.
                Method::HorizontalLines => {
                    if y % 2 == 1 {
                        x < 8
                    } else {
                        x >= 8
                    }
                }
            };
            let g = gray(x);
            let want = if second { BLUE } else { [g, g, g, 1.0] };
            near(*got, want, &format!("{method:?} half way: {x}, {y}"));
        }
    }
}

/// Each picture is placed first and the two are crossed over the frame: a small one comes in over
/// a large one, which is half gone all over.
#[test]
fn a_transition_crosses_two_pictures_of_different_sizes() {
    let mut bench = Bench::new(&[RED, GREEN, WHITE]);
    let small = Shot {
        scale: 0.5,
        ..output(2)
    };
    let cross = across(output(1), small, Method::Blend, 0.5);
    let middle = |x: usize, y: usize| (2..6).contains(&x) && (2..6).contains(&y);
    let seen = bench.draw((8, 8), vec![cross.clone()]);
    seen.holds("over nothing", |x, y| {
        let green = if middle(x, y) { 0.5 } else { 0.0 };
        [0.5, green, 0.0, 0.5 + green]
    });
    let seen = bench.draw((8, 8), vec![normal(output(3)), cross]);
    seen.holds("over white", |x, y| {
        if middle(x, y) {
            [0.5, 0.5, 0.0, 1.0]
        } else {
            [1.0, 0.5, 0.5, 1.0]
        }
    });
}

/// The two clips of a transition may blend differently, and each does all the way across.
#[test]
fn a_transition_keeps_each_clips_own_mode() {
    let gray = [0.5, 0.5, 0.5, 1.0];
    let mut bench = Bench::new(&[gray, RED, [0.25, 0.25, 0.25, 1.0]]);
    let mut cross = across(output(2), output(3), Method::Blend, 0.5);
    if let Some(over) = &mut cross.over {
        over.blend = Blend::Add;
    }
    let seen = bench.draw((8, 8), vec![normal(output(1)), cross.clone()]);
    // Half red, and half of gray with a quarter added.
    seen.holds("half way", |_, _| [0.875, 0.375, 0.375, 1.0]);
    if let Some(over) = &mut cross.over {
        (over.method, over.amount) = (Method::HorizontalWipe, 0.25);
    }
    let seen = bench.draw((8, 8), vec![normal(output(1)), cross]);
    seen.holds("a quarter across", |x, _| {
        if x < 2 { [0.75, 0.75, 0.75, 1.0] } else { RED }
    });
}

// ---------------------------------------------------------------------------- what it is of

/// A picture that is not there is left out, and the other half of its transition is whole. So is
/// an Output with no program, and another timeline.
#[test]
fn a_picture_that_is_not_there_is_left_out() {
    let mut bench = Bench::new(&[RED]);
    let missing = shot(Picture::Source(PortRef::new(TL, "frame")));
    let nobody = output(55);
    let seen = bench.draw((8, 8), Vec::new());
    seen.holds("nothing", |_, _| CLEAR);
    let seen = bench.draw((8, 8), vec![normal(missing.clone()), normal(nobody)]);
    seen.holds("nothing there", |_, _| CLEAR);
    for cross in [
        across(missing.clone(), output(1), Method::Blend, 0.25),
        across(output(1), missing, Method::HorizontalWipe, 0.75),
    ] {
        let seen = bench.draw((8, 8), vec![cross]);
        seen.holds("the other half", |_, _| RED);
    }
}

#[test]
fn a_timeline_never_reads_a_timeline() {
    let mut bench = Bench::new(&[RED, GREEN]);
    let other = NodeId(101);
    for _ in 0..3 {
        let second = laid(other, (8, 8), vec![normal(output(2))], DRAW);
        let itself = shot(Picture::Output(TL));
        let its = shot(Picture::Output(other));
        let layers = vec![normal(output(1)), normal(its), normal(itself)];
        let mut both = bench.job(0.0, laid(TL, (8, 8), layers, DRAW));
        both.outputs.push(second);
        bench.renderer.draw(&both);
        drain(&bench.gpu);
        bench.seen().holds("only its Output", |_, _| RED);
        let texture = bench.renderer.texture_of(other).expect("drawn");
        let seen = floats_of(&bench.gpu, &texture);
        assert_eq!(seen[..4], GREEN, "and the other is drawn too");
    }
}

/// The frame an Output drew this tick and never the one before, though the timeline comes first in
/// the job.
#[test]
fn a_timeline_shows_the_frame_an_output_draws_this_tick() {
    let clock = module(
        &[],
        &[],
        "
@fragment
fn fs_main(@builtin(position) frag_coord: vec4f) -> @location(0) vec4f {
    return vec4f(u.u_time, 0.0, 0.0, 1.0);
}
",
    );
    let mut bench = Bench::with(vec![clock]);
    for i in 1..=8 {
        let time = i as f32 / 8.0;
        let layers = vec![normal(output(1))];
        let job = bench.job(time, laid(TL, (8, 8), layers, DRAW));
        bench.renderer.draw(&job);
        drain(&bench.gpu);
        bench
            .seen()
            .holds("this tick", |_, _| [time, 0.0, 0.0, 1.0]);
    }
}

// ------------------------------------------------------------------- an Output in every other way

/// Until its pipelines are made it is an Output whose program is linking, and nothing of it is
/// published. A job with no timeline makes none.
#[test]
fn it_links_as_an_output_does() {
    let gpu = gpu::gpu();
    let mut renderer = Renderer::new(gpu.clone()).expect("renderer");
    let empty = |mode| tick(0.0, vec![laid(TL, (8, 8), Vec::new(), mode)]);
    renderer.draw(&empty(OutputMode::Suspended));
    assert!(renderer.is_linking(TL), "asked for though it is not drawn");
    assert!(!renderer.awaiting_shader(TL), "and nothing is sent again");
    assert!(renderer.publish().outputs.is_empty());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while renderer.is_linking(TL) {
        assert!(std::time::Instant::now() < deadline, "it never linked");
        renderer.draw(&empty(OutputMode::Suspended));
    }
    assert!(renderer.wants_picture(TL), "it has none of its own");
    renderer.draw(&empty(DRAW));
    drain(&gpu);
    assert!(!renderer.wants_picture(TL));
    let published = renderer.publish();
    let picture = published.outputs.get(&TL).expect("published");
    assert_eq!((picture.width, picture.height, picture.flip), (8, 8, false));
}

/// A new size is drawn on the tick it comes, and the picture before it is what is shown until
/// then.
#[test]
fn it_is_drawn_at_a_new_size_at_once() {
    let mut bench = Bench::new(&[RED, GREEN]);
    let small = Shot {
        scale: 0.5,
        ..output(2)
    };
    let layers = vec![normal(output(1)), normal(small)];
    for side in [8, 16, 24, 8] {
        let seen = bench.draw((side, side), layers.clone());
        assert_eq!(seen.width, side as usize);
        let (low, high) = (side as usize / 4, 3 * side as usize / 4);
        seen.holds("at the new size", |x, y| {
            if (low..high).contains(&x) && (low..high).contains(&y) {
                GREEN
            } else {
                RED
            }
        });
        let published = bench.renderer.publish();
        let picture = published.outputs.get(&TL).expect("published");
        assert_eq!((picture.width, picture.height), (side, side));
    }
    assert_eq!(bench.renderer.drops(TL).total(), 0);
}

/// A render drawn at twice its size comes back at its own, its rows top first, and the modes that
/// read what is beneath do so at the size it is drawn.
#[test]
fn a_supersampled_render_comes_back_at_its_own_size() {
    let mut bench = Bench::new(&[[0.5, 0.5, 0.5, 1.0], [0.5, 1.0, 1.0, 1.0]]);
    let picture = bench.publish("frame", &quarters(16, 8));
    let low = Shot {
        at: [0.0, -0.5],
        fit: Fit::Fill,
        crop: [0.0, 0.0, 0.25, 0.25],
        ..output(2)
    };
    // The multiplied one covers the lower half: 16 across and 16 tall about y = 2, cut to 8.
    let layers = vec![normal(shot(picture)), layer(low, Blend::Multiply)];
    for scale in [1, 2, 4] {
        let set = |renderer: &mut Renderer, on| {
            assert!(renderer.set_capturing(TL, on, scale, Alpha::Straight));
        };
        set(&mut bench.renderer, true);
        let timeline = |mode| OutputJob {
            scale,
            ..laid(TL, (16 * scale, 8 * scale), layers.clone(), mode)
        };
        bench.renderer.draw(&bench.job(0.0, timeline(DRAW)));
        set(&mut bench.renderer, false);
        bench
            .renderer
            .draw(&bench.job(0.0, timeline(OutputMode::Suspended)));
        let frames = bench.renderer.take_captured(TL);
        assert_eq!(frames.len(), 1, "{scale}");
        let film = frames[0].as_chunks::<4>().0;
        assert_eq!(film.len(), 16 * 8);
        let at = |x: usize, y: usize| film[y * 16 + x];
        assert_eq!(at(2, 0), [255, 0, 0, 255], "{scale}: the top left");
        assert_eq!(at(13, 0), [0, 255, 0, 255], "{scale}: the top right");
        assert_eq!(at(2, 6), [0, 0, 255, 255], "{scale}: blue by cyan");
        assert_eq!(at(13, 6), [128, 255, 255, 255], "{scale}: white by cyan");
    }
}

/// A Snap and a thumbnail are of the frame laid, and its GPU time is read as an Output's is, over
/// every pass of it.
#[test]
fn it_is_read_back_and_timed_as_an_output_is() {
    let mut bench = Bench::new(&[RED, [0.5, 0.5, 0.5, 1.0]]);
    let layers = vec![normal(output(1)), layer(output(2), Blend::Multiply)];
    bench.renderer.request_snap(TL);
    bench.renderer.request_thumbnail(TL);
    let (mut snap, mut thumb) = (None, None);
    for _ in 0..8 {
        bench.draw((8, 8), layers.clone());
        snap = snap.or_else(|| bench.renderer.take_snaps().pop());
        thumb = thumb.or_else(|| bench.renderer.take_thumbnails().pop());
    }
    let (node, width, height, bytes) = snap.expect("a Snap came back");
    assert_eq!((node, width, height), (TL, 8, 8));
    assert_eq!(bytes[..4], [128, 0, 0, 255]);
    assert_eq!(thumb.expect("a thumbnail came back").0, TL);
    if bench
        .gpu
        .device()
        .features()
        .contains(wgpu::Features::TIMESTAMP_QUERY)
    {
        assert!(bench.renderer.gpu_time(TL).expect("timed").latest > 0.0);
    }
}

/// Frame after frame of layers that come and go, over an Output whose targets go round: the
/// device ends holding what it held near the start.
#[test]
fn laying_frames_leaves_nothing_behind() {
    let mut bench = Bench::new(&[RED, GREEN, BLUE]);
    let picture = bench.publish("frame", &quarters(8, 8));
    let held = |bench: &Bench| {
        // Textures by their bytes and views: a Vulkan device does not count those it makes.
        let counters = bench.gpu.device().get_internal_counters().hal;
        [
            counters.texture_memory.read(),
            counters.texture_views.read(),
            counters.buffers.read(),
            counters.bind_groups.read(),
        ]
    };
    let mut early = [0; 4];
    for i in 0..200 {
        let modes = [Blend::Normal, Blend::Multiply, Blend::Hard, Blend::Screen];
        let layers = (0..=i % 7)
            .map(|k| {
                let shown = if k % 4 == 3 {
                    shot(picture)
                } else {
                    output(1 + k as u32 % 3)
                };
                layer(shown, modes[(i + k) % 4])
            })
            .collect();
        bench.draw((16, 16), layers);
        if i == 60 {
            early = held(&bench);
        }
    }
    let late = held(&bench);
    assert!(early[1..].iter().all(|n| *n > 0), "counted: {early:?}");
    // A frame's own bind groups differ with its layers, and a target or two are on their way.
    for (early, late) in early.iter().zip(late) {
        assert!(
            late <= early + early / 4 + 8,
            "{early} early and {late} late"
        );
    }
}

// ------------------------------------------------------------------------------- the whole app

/// A patch that moves, on a timeline as its one clip: a render of the timeline is the render of
/// the patch to the byte, so each frame is of the patch at that frame and not the one before.
/// Live, the timeline is published as the patch is.
#[test]
fn a_timeline_of_a_patch_renders_as_the_patch_does() {
    use supersilvia::app::render::{Format, Outcome, RenderSettings};
    use supersilvia::clock::Warmup;
    use supersilvia::graph::WorkspaceKind;
    use supersilvia::timeline::edit::{Change, Edit, placing};
    use supersilvia::timeline::{Shape, Source};
    use supersilvia::{App, Command};
    const FRAMES: u32 = 6;

    let root = std::env::temp_dir().join(format!("supersilvia-composed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut app = App::headless();
    app.attach_gpu_on(gpu::gpu());
    let first = app.graph().default_workspace();
    let patch = common::add_on(&mut app, "output", first);
    let perlin = common::add_on(&mut app, "perlin", first);
    common::connect(&mut app, (perlin, "color"), (patch, "input"));
    app.add_workspace(WorkspaceKind::Timeline);
    let on = app.active_workspace().expect("a new tab shows");
    let (node, timeline) = app.graph().timeline_on(on).expect("born holding one");
    let media = [(Source::Output(patch), Shape::default())];
    let (mut changes, _) = placing(timeline, &media, 0, 0);
    changes.push(Change::Frame(320, 180));
    let edit = Edit::new("Add clips", changes);
    app.apply(Command::EditTimeline { node, edit }).unwrap();
    app.apply(Command::SetOption {
        node: patch,
        key: "resolution",
        value: "320x180".to_string(),
    })
    .unwrap();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let waited = |app: &mut App, done: &dyn Fn(&App) -> bool| {
        while !done(app) {
            assert!(std::time::Instant::now() < deadline, "it never came");
            app.publish_plan();
            app.tick(1.0 / 60.0);
        }
    };
    waited(&mut app, &|app| {
        let published = &app.snapshot().published.outputs;
        published.contains_key(&node) && published.contains_key(&patch)
    });

    let mut render = |output: NodeId, name: &str| -> Vec<Vec<u8>> {
        let destination = root.join(name);
        let settings = RenderSettings {
            fps: 10.0,
            frames: FRAMES,
            warmup: Warmup::Black,
            supersample: 1,
            format: Format::PngSequence,
            sound: None,
            destination: destination.clone(),
        };
        app.start_render(output, &settings).expect("it renders");
        waited(&mut app, &|app| !app.rendering());
        let outcome = app.render_outcome();
        assert!(matches!(outcome, Some(Outcome::Done { .. })), "{outcome:?}");
        let read = |i| supersilvia::video::png::read(&destination.join(format!("{i:05}.png")));
        (0..FRAMES).map(|i| read(i).unwrap().rgba).collect()
    };
    let of_patch = render(patch, "patch");
    let of_timeline = render(node, "timeline");
    for (i, (patch, timeline)) in of_patch.iter().zip(&of_timeline).enumerate() {
        assert!(patch == timeline, "frame {i} is the patch's");
        assert!(i == 0 || *patch != of_patch[i - 1], "and it moves");
    }
    let _ = std::fs::remove_dir_all(&root);
}

// ----------------------------------------------------------------------------------- its cost

/// What ten layers over a whole 1080p frame cost the GPU, by what they are. Printed and not held
/// to: `cargo test --release --test gpu_composite -- --ignored --nocapture`.
#[test]
#[ignore = "prints a measurement"]
fn ten_layers_at_1080p() {
    const SIZE: (u32, u32) = (1920, 1080);
    let mut bench = Bench::new(&[]);
    let mut noise = |key, width: usize, height: usize| {
        let bytes = (0..width * height * 4).map(|i| (i * 31 % 251) as u8 | 128);
        let port = PortRef::new(TL, key);
        let frame = Frame {
            width: width as u32,
            height: height as u32,
            pixels: Pixels::Bytes(bytes.collect()),
        };
        bench.sources.push((port, Arc::new(frame)));
        Picture::Source(port)
    };
    let hd = shot(noise("hd", 1920, 1080));
    let uhd = shot(noise("uhd", 3840, 2160));
    let small = Shot {
        scale: 0.2,
        ..uhd.clone()
    };
    let turned = Shot {
        turn: 0.03,
        ..hd.clone()
    };
    let half = |shot: &Shot| Shot {
        opacity: 0.5,
        ..shot.clone()
    };
    let ten = |layer: Layer| vec![layer; 10];
    let cases = [
        ("no layers", Vec::new()),
        ("one, Normal", vec![normal(half(&hd))]),
        ("ten, Normal", ten(normal(half(&hd)))),
        ("ten, turned", ten(normal(half(&turned)))),
        ("ten of 4K", ten(normal(half(&uhd)))),
        ("ten of 4K at a fifth", ten(normal(half(&small)))),
        ("ten, Screen", ten(layer(half(&hd), Blend::Screen))),
        ("ten, Multiply", ten(layer(half(&hd), Blend::Multiply))),
        (
            "ten cross-fades",
            ten(across(half(&hd), half(&turned), Method::Blend, 0.5)),
        ),
    ];
    for (name, layers) in cases {
        let (mut gpu_ms, mut cpu_ms) = (Vec::new(), Vec::new());
        for _ in 0..40 {
            let job = bench.job(0.0, laid(TL, SIZE, layers.clone(), DRAW));
            let start = std::time::Instant::now();
            bench.renderer.draw(&job);
            cpu_ms.push(start.elapsed().as_secs_f32() * 1e3);
            drain(&bench.gpu);
            gpu_ms.extend(bench.renderer.gpu_time(TL).map(|t| t.latest));
        }
        let middle = |v: &mut Vec<f32>| {
            v.sort_by(f32::total_cmp);
            v.get(v.len() / 2).copied().unwrap_or(f32::NAN)
        };
        println!(
            "{name:<22} {:>7.3} ms on the GPU, {:.3} ms to record",
            middle(&mut gpu_ms),
            middle(&mut cpu_ms)
        );
    }
}
