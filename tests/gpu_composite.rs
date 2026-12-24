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
use supersilvia::app::render::{Format, Outcome, RenderSettings};
use supersilvia::clock::Warmup;
use supersilvia::compile::{self, Shader};
use supersilvia::graph::{ControlValue, Graph, NodeId, PortRef, WorkspaceKind};
use supersilvia::mixer::Method;
use supersilvia::nodes::effects::Chain;
use supersilvia::nodes::{Frame, Pixels};
use supersilvia::render::readback::Alpha;
use supersilvia::render::{
    FrameJob, Gpu, OutputJob, OutputMode, Renderer, SourceJob, UniformValue,
};
use supersilvia::timeline::edit::{Change, Edit, placing};
use supersilvia::timeline::{
    Across, Asks, Blend, ClipId, Fit, Layer, Layers, Moved, Over, Picture, Shape, Shot, Source,
};
use supersilvia::{App, Command};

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
        asks: Asks::default(),
        clip: None,
        layers: Some(Arc::new(Layers {
            layers,
            warming: Vec::new(),
            feeds: Vec::new(),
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

    #[track_caller]
    fn each(&self, what: &str, is: impl Fn(Color) -> bool) {
        let off = self.pixels.iter().position(|pixel| !is(*pixel));
        assert!(off.is_none(), "{what}: pixel {off:?}");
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
    /// Outputs drawn from what is beneath their clips.
    patches: Vec<Patch>,
    /// What each card is drawn at.
    sizes: (u32, u32),
}

/// An Output compiled from a graph with a Lens in it.
struct Patch {
    node: NodeId,
    size: (u32, u32),
    shader: Arc<Shader>,
    values: Vec<(Arc<str>, UniformValue)>,
    lens: PortRef,
    instead: bool,
}

/// A graph whose ids are past the cards'.
fn patching() -> Graph {
    let mut graph = Graph::new();
    for _ in 0..10 {
        supersilvia::nodes::add_to_graph(&mut graph, "note", emath::Pos2::ZERO).expect("note");
    }
    graph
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
            patches: Vec::new(),
            sizes: (8, 8),
        }
    }

    /// Link an Output of `size` drawing a Lens through each of `effects` in turn: the shot of it.
    fn lens(&mut self, graph: &mut Graph, effects: &[&str], size: (u32, u32)) -> Shot {
        let mut add = |slug: &str| {
            supersilvia::nodes::add_to_graph(graph, slug, emath::Pos2::ZERO).expect("node")
        };
        let source = add("lens");
        let chain: Vec<NodeId> = effects.iter().map(|slug| add(slug)).collect();
        let node = add("output");
        let mut from = PortRef::new(source, "frame");
        for effect in chain {
            let input = PortRef::new(effect, "input");
            graph.connect(from, input).expect("connect");
            let picture = graph.get(effect).expect("added").def.outputs[0].key;
            from = PortRef::new(effect, picture);
        }
        let input = PortRef::new(node, "input");
        graph.connect(from, input).expect("connect");
        let shader = Arc::new(compile::wgsl::build(graph, node).expect("connected"));
        let values = resolved(graph, &shader);
        self.patch(Patch {
            node,
            size,
            shader,
            values,
            lens: PortRef::new(source, "frame"),
            instead: Chain::of(graph, node).is_instead(graph),
        })
    }

    /// Link an Output of what is beneath its clip: the shot of it.
    fn patch(&mut self, patch: Patch) -> Shot {
        let node = patch.node;
        self.patches.push(patch);
        let mut send = true;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while send || self.renderer.is_linking(node) {
            let mut tick = self.job(0.0, laid(TL, (8, 8), Vec::new(), OutputMode::Suspended));
            for out in tick.outputs.iter_mut().filter(|o| o.node == node && send) {
                out.shader = self.patches.last().map(|p| Arc::clone(&p.shader));
            }
            self.renderer.draw(&tick);
            drain(&self.gpu);
            send = false;
            assert!(std::time::Instant::now() < deadline, "it never linked");
        }
        assert_eq!(self.renderer.errors.get(&node), None);
        shot(Picture::Output(node))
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
            .chain(cards.map(|(id, s)| job(*id, self.sizes, s, false, DRAW, Vec::new())))
            .chain(self.patches.iter().map(|p| OutputJob {
                asks: Asks {
                    beneath: vec![p.lens],
                    instead: p.instead,
                    ..Asks::default()
                },
                ..job(p.node, p.size, &p.shader, false, DRAW, p.values.clone())
            }))
            .collect();
        let sources = self.sources.iter();
        FrameJob {
            asks: Asks {
                beneath: self.patches.iter().map(|p| p.lens).collect(),
                ..Asks::default()
            },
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
        fine: 1.0,
        fit: Fit::Inside,
        at: [0.0, 0.0],
        scale: 1.0,
        turn: 0.0,
        crop: [0.0; 4],
        round: 0.0,
        feather: 0.0,
        mirror: false,
        opacity: 1.0,
        moved: Moved::default(),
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

/// The same layer of another clip.
fn of_clip(id: u32, layer: Layer) -> Layer {
    Layer {
        clip: ClipId(id),
        ..layer
    }
}

/// `amount` of the way from one shot to another.
fn across(first: Shot, second: Shot, method: Method, amount: f32) -> Layer {
    Layer {
        over: Some(Over {
            clip: ClipId(2),
            shot: second,
            blend: Blend::Normal,
            across: Across::Mixed(method),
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

/// **A picture drawn smaller inside its own sides goes on to them as in a mirror**, and one drawn
/// larger is cut by them: half as large, each quarter of a frame's side is half of the picture.
#[test]
fn a_picture_zoomed_inside_its_sides_has_no_edge() {
    let mut bench = Bench::new(&[]);
    let picture = bench.publish("frame", &quarters(32, 16));
    let zoomed = |zoom, crop| Shot {
        crop,
        moved: Moved {
            zoom,
            ..Moved::default()
        },
        ..shot(picture)
    };
    // The pixels clear of where two colors meet.
    let clear = |x: usize| (1..7).contains(&(x % 8));
    let seen = bench.draw((32, 16), vec![normal(zoomed(0.5, [0.0; 4]))]);
    for (y, x) in (0..16).flat_map(|y| (0..32).map(move |x| (y, x))) {
        if clear(x) && (1..3).contains(&(y % 4)) {
            // From the middle out the picture and then its mirror.
            let want = quarter(x >= 16, y < 8);
            near(seen.at(x, y), want, &format!("half as large, {x}, {y}"));
        }
    }
    let seen = bench.draw((32, 16), vec![normal(zoomed(2.0, [0.0; 4]))]);
    for (x, y) in [(0, 0), (14, 6), (17, 9), (31, 15)] {
        near(seen.at(x, y), quarter(x >= 16, y < 8), "twice as large");
    }
    // Cut to its right half, it is that half that is mirrored and none of what was cut away.
    let seen = bench.draw((32, 16), vec![normal(zoomed(0.5, [0.5, 0.0, 0.0, 0.0]))]);
    for (x, y) in [(17, 1), (24, 2), (31, 14)] {
        near(seen.at(x, y), quarter(true, y < 8), "what is left of it");
    }
    near(seen.at(14, 3), CLEAR, "where it is cut");
}

/// Two shots as a transition that moves the second clip's frame over the first's, this far off its
/// place.
fn slid(first: Shot, second: &Shot, by: [f32; 2]) -> Layer {
    let at = [second.at[0] + by[0], second.at[1] + by[1]];
    let moved = Moved {
        by,
        ..Moved::default()
    };
    let mut layer = across(
        first,
        Shot {
            at,
            moved,
            ..second.clone()
        },
        Method::Blend,
        0.5,
    );
    layer.over.as_mut().expect("there are two").across = Across::Slid;
    layer
}

/// **There is no seam between two pictures that push one another**, wherever in a pixel it falls
/// and whatever they are blended by.
#[test]
fn a_push_has_no_seam() {
    let mut bench = Bench::new(&[WHITE, WHITE, BLUE]);
    for part in [0.0, 0.25, 0.5, 0.9] {
        // Of 8 pixels, 3 and a part. The frame is 2 tall.
        let by = (3.0 + part) / 4.0;
        for blend in [Blend::Normal, Blend::Multiply] {
            let mut push = slid(output(1), &output(2), [by, 0.0]);
            push.shot.at = [by - 2.0, 0.0];
            push.shot.moved.by = [by - 2.0, 0.0];
            push.blend = blend;
            push.over.as_mut().unwrap().blend = blend;
            let want = if blend == Blend::Normal { WHITE } else { BLUE };
            let seen = bench.draw((8, 8), vec![normal(output(3)), push]);
            seen.holds(&format!("{blend:?} at {part}"), |_, _| want);
        }
    }
}

/// A clip slides in as the frame it is seen in: a picture that is larger comes no sooner than its
/// frame does, and beside one that is smaller the frame is as empty as it is once it is there.
#[test]
fn a_clip_slides_as_its_whole_frame() {
    let mut bench = Bench::new(&[RED]);
    // Three times as wide as the frame, a pixel of it is a pixel of the frame.
    let picture = bench.publish("frame", &quarters(48, 24));
    let ground = output(1);
    let (large, small) = (
        Shot {
            scale: 3.0,
            ..shot(picture)
        },
        Shot {
            scale: 0.5,
            ..shot(picture)
        },
    );
    // Half of the frame's width, which is 4 units.
    let by = [1.0, 0.0];
    let seen = bench.draw((16, 16), vec![slid(ground.clone(), &large, by)]);
    seen.holds("over the first", |x, y| match x {
        ..8 => RED,
        _ => quarter(x >= 16, y < 8),
    });
    let seen = bench.draw((16, 16), vec![slid(ground.clone(), &small, by)]);
    seen.holds("in an empty frame", |x, y| match (x, y) {
        (..8, _) => RED,
        (12.., 6..10) => quarter(false, y < 8),
        _ => CLEAR,
    });
    // By itself, over a row beneath it.
    let alone = |shot: Shot| Shot {
        at: by,
        moved: Moved {
            by,
            ..Moved::default()
        },
        ..shot
    };
    let seen = bench.draw((16, 16), vec![normal(ground), normal(alone(large))]);
    seen.holds("over another row", |x, y| match x {
        ..8 => RED,
        _ => quarter(x >= 16, y < 8),
    });
}

/// What fills the frame behind a picture is this much of it.
fn dark(color: Color) -> Color {
    let [r, g, b, a] = color;
    [r * 0.65, g * 0.65, b * 0.65, a]
}

/// **A picture with the frame filled behind it is one picture**: a wide one in an upright frame is
/// in the middle and its own middle, blurred and darker, is over the rest. The clip's place and
/// size are the picture's in front, and its opacity and the way it comes in are both's.
#[test]
fn the_frame_is_filled_behind_a_picture_that_does_not_fill_it() {
    let mut bench = Bench::new(&[BLUE]);
    let picture = bench.publish("frame", &quarters(64, 36));
    let blurred = Shot {
        fit: Fit::Blurred,
        ..shot(picture)
    };
    let size = (36, 64);
    // Clear of where two colors meet, by three times the blur and more. The picture is 36 by 20
    // about the middle.
    let corners = [(4, 4), (31, 4), (4, 59), (31, 59)];
    let front = [(4, 26), (31, 26), (4, 37), (31, 37)];
    let of = |(x, y): (usize, usize)| quarter(x >= 18, y < 32);
    let ground = Shot {
        fit: Fit::Fill,
        ..output(1)
    };
    let over = |bench: &mut Bench, shot: Shot| {
        bench.draw(size, vec![normal(ground.clone()), normal(shot)])
    };
    let seen = over(&mut bench, blurred.clone());
    for at in corners {
        near(
            seen.at(at.0, at.1),
            dark(of(at)),
            &format!("behind at {at:?}"),
        );
    }
    for at in front {
        near(seen.at(at.0, at.1), of(at), &format!("in front at {at:?}"));
    }
    seen.each("it covers all of the frame", |[.., a]| {
        (a - 1.0).abs() < 1e-3
    });

    let small = Shot {
        at: [0.0, 0.5],
        scale: 0.5,
        turn: 0.25,
        opacity: 0.5,
        ..blurred.clone()
    };
    let seen = over(&mut bench, small);
    let half = |c: Color| -> Color { std::array::from_fn(|i| 0.5 * c[i] + 0.5 * BLUE[i]) };
    for at in corners {
        near(seen.at(at.0, at.1), half(dark(of(at))), "behind one moved");
    }
    // A quarter turn counter-clockwise, 10 by 18 about (18, 48): its right is up.
    for ((x, y), color) in [((15, 42), RED), ((15, 53), GREEN), ((20, 42), BLUE)] {
        near(seen.at(x, y), half(color), "one moved");
    }

    // Half a frame up on its way in, and half as large.
    let coming = |by, times| Shot {
        at: by,
        scale: times,
        moved: Moved {
            by,
            times,
            ..Moved::default()
        },
        ..blurred.clone()
    };
    let seen = over(&mut bench, coming([0.0, 1.0], 1.0));
    near(seen.at(4, 20), BLUE, "under one that slides up");
    near(seen.at(4, 40), dark(BLUE), "its low part");
    let seen = over(&mut bench, coming([0.0, 0.0], 0.5));
    for (x, y) in [(4, 32), (31, 32), (18, 12), (18, 51)] {
        near(seen.at(x, y), BLUE, "round one that grows");
    }
    near(seen.at(12, 20), dark(BLUE), "its low corner");
    near(seen.at(23, 43), dark(GREEN), "its high one");
}

/// What is behind a picture is of what its cut leaves, mirrored as it is, and as an Output's rows
/// lie.
#[test]
fn what_is_behind_a_picture_is_what_is_left_of_it() {
    let mut bench = Bench::new(&[]);
    let picture = bench.publish("frame", &quarters(64, 36));
    let blurred = Shot {
        fit: Fit::Blurred,
        ..shot(picture)
    };
    let cut = Shot {
        crop: [0.5, 0.0, 0.0, 0.0],
        ..blurred.clone()
    };
    let seen = bench.draw((36, 64), vec![normal(cut)]);
    for (x, y) in [(4, 4), (31, 4), (4, 59), (31, 59)] {
        near(
            seen.at(x, y),
            dark(quarter(true, y < 32)),
            "of the right half",
        );
    }
    let mirrored = Shot {
        mirror: true,
        ..blurred
    };
    let seen = bench.draw((36, 64), vec![normal(mirrored)]);
    for (x, y) in [(4, 4), (31, 4), (4, 59), (31, 59)] {
        near(seen.at(x, y), dark(quarter(x < 18, y < 32)), "mirrored");
    }
}

/// The blur is a share of the frame: an export of any size has what a preview has, and one drawn
/// larger and averaged down too.
#[test]
fn what_is_behind_a_picture_is_the_same_at_any_size() {
    let mut bench = Bench::new(&[]);
    let rows: Vec<Vec<[u8; 4]>> = (0..90u32)
        .map(|y| {
            let at = |x: u32| {
                let on = (x / 7 + y / 9).is_multiple_of(3);
                [
                    if on { 255 } else { 20 },
                    (x * 255 / 159) as u8,
                    (y * 2) as u8,
                    255,
                ]
            };
            (0..160).map(at).collect()
        })
        .collect();
    let picture = bench.publish("frame", &rows);
    let blurred = Shot {
        fit: Fit::Blurred,
        ..shot(picture)
    };
    let small = bench.draw((36, 64), vec![normal(blurred.clone())]);
    for times in [2, 5, 20] {
        let large = bench.draw((36 * times, 64 * times), vec![normal(blurred.clone())]);
        let times = times as usize;
        for y in (0..20).chain(44..64) {
            for x in 0..36 {
                let mut sum = [0.0; 4];
                for i in 0..times * times {
                    let at = large.at(x * times + i % times, y * times + i / times);
                    (0..4).for_each(|c| sum[c] += at[c] / (times * times) as f32);
                }
                // A pixel's middle is not quite the average of the pixel.
                let off = sum.iter().zip(small.at(x, y)).map(|(a, b)| (a - b).abs());
                let off = off.fold(0.0, f32::max);
                assert!(off < 0.01, "{times} times as large, {x}, {y}: {off}");
            }
        }
    }
}

/// At its own size a picture's pixels are the frame's, an odd one's too. In a render drawn twice
/// as large each is two by two of them, in the same place.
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
    seen.holds("twice", |x, y| want(x / 2, y / 2));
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

/// **A plain layer is what any other pipeline draws of it**, by every mode and turned, cut and
/// mirrored. Nothing says which pipeline draws one, so it is told apart by a second picture that
/// is not there yet and is too large to be plain.
#[test]
fn a_plain_layer_is_drawn_as_any_is() {
    let mut bench = Bench::new(&[]);
    let noise = |width: usize, height: usize| -> Vec<Vec<[u8; 4]>> {
        let texel = |i: usize| {
            let [r, g, b, a] = ((i * 7919 + 1) as u32)
                .wrapping_mul(2_654_435_761)
                .to_ne_bytes();
            [r.min(a), g.min(a), b.min(a), a]
        };
        let row = |y| (0..width).map(move |x| texel(y * width + x)).collect();
        (0..height).map(row).collect()
    };
    let ground = shot(bench.publish("ground", &noise(48, 32)));
    let picture = shot(bench.publish("picture", &noise(48, 32)));
    let large = Shot {
        fit: Fit::Fill,
        ..shot(bench.publish("large", &noise(240, 160)))
    };
    let placed = Shot {
        at: [0.2, -0.1],
        turn: 0.07,
        crop: [0.1, 0.0, 0.2, 0.05],
        mirror: true,
        opacity: 0.7,
        ..picture.clone()
    };
    for (what, shot) in [("whole", picture), ("placed", placed)] {
        for blend in Blend::ALL {
            let mut any = across(shot.clone(), large.clone(), Method::Blend, 0.0);
            any.blend = blend;
            any.over.as_mut().unwrap().blend = blend;
            let plain = bench.draw(
                (48, 32),
                vec![normal(ground.clone()), layer(shot.clone(), blend)],
            );
            let any = bench.draw((48, 32), vec![normal(ground.clone()), any]);
            plain.holds(&format!("{what}, {blend:?}"), |x, y| any.at(x, y));
        }
    }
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

/// How much of each pixel a white picture covers, over nothing.
fn covers(
    bench: &mut Bench,
    size: (u32, u32),
    shot: &Shot,
) -> impl Fn(usize, usize) -> f32 + use<> {
    let seen = bench.draw(size, vec![normal(shot.clone())]);
    move |x, y| {
        let [r, g, b, a] = seen.at(x, y);
        assert!([r, g, b].iter().all(|c| (c - a).abs() < 1e-3), "white");
        a
    }
}

/// 64 by 36, all of it white.
fn sheet(bench: &mut Bench) -> Shot {
    shot(bench.publish("white", &vec![vec![[255; 4]; 64]; 36]))
}

fn sum_of(covers: impl Fn(usize, usize) -> f32) -> f32 {
    let all = (0..36).flat_map(|y| (0..64).map(move |x| (x, y)));
    all.map(|(x, y)| covers(x, y)).sum()
}

/// **A square clip at Round 1 is a circle and a wide one a pill**, their edges covering the part of
/// a pixel they are on. The radius is of what the cut leaves, and mirrored it goes with that.
#[test]
fn a_round_clip_is_a_circle_or_a_pill() {
    const SIZE: (u32, u32) = (64, 36);
    let mut bench = Bench::new(&[]);
    let white = sheet(&mut bench);
    let pi = std::f32::consts::PI;
    // 36 square about the middle.
    let square = Shot {
        crop: [14.0 / 64.0, 14.0 / 64.0, 0.0, 0.0],
        round: 1.0,
        ..white.clone()
    };
    let circle = covers(&mut bench, SIZE, &square);
    for (x, y) in (0..36).flat_map(|y| (0..64).map(move |x| (x, y))) {
        let away = (x as f32 + 0.5 - 32.0).hypot(y as f32 + 0.5 - 18.0);
        let got = circle(x, y);
        if away < 17.4 {
            assert!(got > 0.999, "{x} {y}: {got}");
        } else if away > 18.6 {
            assert!(got < 0.001, "{x} {y}: {got}");
        } else {
            assert!((0.0..1.0).contains(&got) || got > 0.9, "{x} {y}: {got}");
        }
    }
    let area = pi * 18.0 * 18.0;
    assert!((sum_of(circle) - area).abs() < area * 0.004);

    let with = |round| Shot {
        round,
        ..white.clone()
    };
    let pill = covers(&mut bench, SIZE, &with(1.0));
    assert!(pill(0, 0) < 0.001 && pill(63, 35) < 0.001 && pill(5, 3) < 0.001);
    assert!(pill(32, 0) > 0.999 && pill(18, 35) > 0.999 && pill(0, 18) > 0.98);
    let area = 28.0 * 36.0 + pi * 18.0 * 18.0;
    assert!((sum_of(pill) - area).abs() < area * 0.004);
    // Half of that is nine pixels.
    let half = covers(&mut bench, SIZE, &with(0.5));
    assert!(half(0, 0) < 0.001 && half(1, 1) < 0.001 && half(3, 3) > 0.9);
    assert!(half(9, 0) > 0.98 && half(0, 9) > 0.98);
    let area = 64.0 * 36.0 - (4.0 - pi) * 81.0;
    assert!((sum_of(half) - area).abs() < area * 0.004);
    let square = covers(&mut bench, SIZE, &with(0.0));
    assert!((sum_of(square) - 64.0 * 36.0).abs() < 0.01);

    // What is left of it is its left half, seen on the right.
    let cut = Shot {
        crop: [0.0, 0.5, 0.0, 0.0],
        mirror: true,
        ..with(1.0)
    };
    let cut = covers(&mut bench, SIZE, &cut);
    assert!(cut(32, 0) < 0.001 && cut(63, 0) < 0.001 && cut(20, 18) < 0.001);
    assert!(cut(48, 0) > 0.98 && cut(48, 18) > 0.999 && cut(33, 18) > 0.98);
}

/// Soft fades the edge on its way in: nothing at the edge, half of it half way, all of it as far in
/// as it is wide, and nothing outside.
#[test]
fn a_soft_edge_fades_inward() {
    const SIZE: (u32, u32) = (64, 36);
    let mut bench = Bench::new(&[]);
    // Half the frame's size, 16 to 48 across and 9 to 27 up, and faded over 4.5.
    let soft = Shot {
        scale: 0.5,
        feather: 0.25,
        ..sheet(&mut bench)
    };
    let seen = covers(&mut bench, SIZE, &soft);
    let across: Vec<f32> = (16..32).map(|x| seen(x, 18)).collect();
    assert!((0..16).all(|x| seen(x, 18) == 0.0), "nothing outside");
    assert!(across[0] < 0.12, "{across:?}");
    assert!((across[2] - 0.55).abs() < 0.06, "{across:?}");
    assert!(across[5..].iter().all(|a| *a > 0.999), "{across:?}");
    assert!(across.windows(2).all(|w| w[0] <= w[1]), "{across:?}");
    for (i, a) in across.iter().enumerate() {
        assert!(
            (seen(47 - i, 17) - a).abs() < 0.002,
            "the same from the right"
        );
    }
    for (up, a) in (9..18).zip(&across) {
        assert!((seen(32, up) - a).abs() < 0.002, "and from below");
    }
    // Its corners are round, so no crease goes in from one.
    assert_eq!(seen(16, 9), 0.0);
    assert!(seen(17, 10) < seen(17, 18) / 3.0);

    // The most of it is a fade all the way to the middle.
    let most = Shot {
        feather: 0.5,
        ..soft
    };
    let seen = covers(&mut bench, SIZE, &most);
    assert!(seen(31, 17) > 0.95 && seen(31, 13) < 0.7 && seen(31, 9) < 0.05);
}

/// The shape is turned and scaled with the picture.
#[test]
fn a_round_clip_turns_with_its_corners() {
    const SIZE: (u32, u32) = (64, 36);
    let mut bench = Bench::new(&[]);
    // 18 square about the middle, its corners a quarter of that round, stood on one of them.
    let square = Shot {
        crop: [14.0 / 64.0, 14.0 / 64.0, 0.0, 0.0],
        scale: 0.5,
        turn: 0.125,
        ..sheet(&mut bench)
    };
    let sharp = covers(&mut bench, SIZE, &square);
    let round = Shot {
        round: 0.5,
        ..square.clone()
    };
    let round = covers(&mut bench, SIZE, &round);
    // A sharp corner is 12.7 from the middle, and a round one 10.9.
    assert!(sharp(32, 18 + 11) > 0.9 && round(32, 18 + 9) > 0.99);
    assert!(round(32, 18 + 11) < 0.1 && round(32 + 11, 18) < 0.1);
    let area = 18.0 * 18.0 - (4.0 - std::f32::consts::PI) * 4.5 * 4.5;
    assert!((sum_of(round) - area).abs() < area * 0.01);

    // A circle is the same turned any way, with a soft edge too.
    for soft in [0.0, 0.2] {
        let circle = |turn| Shot {
            round: 1.0,
            feather: soft,
            turn,
            ..square.clone()
        };
        let (a, b) = (circle(0.0), circle(0.07));
        let (a, b) = (covers(&mut bench, SIZE, &a), covers(&mut bench, SIZE, &b));
        for (x, y) in (0..36).flat_map(|y| (0..64).map(move |x| (x, y))) {
            assert!((a(x, y) - b(x, y)).abs() < 0.004, "{soft} at {x} {y}");
        }
    }
}

/// Outside its round corners a clip leaves what is beneath it as it was, by every mode, and inside
/// them it is what a square one is. Half way across a fade each has half.
#[test]
fn a_round_clip_goes_by_every_mode_and_way() {
    const SIZE: (u32, u32) = (64, 36);
    let mut bench = Bench::new(&[at_alpha(GROUND, 1.0), at_alpha(FRONT, 0.8), RED]);
    let fill = |id| Shot {
        fit: Fit::Fill,
        ..output(id)
    };
    let (ground, front) = (fill(1), fill(2));
    let round = Shot {
        round: 1.0,
        ..front.clone()
    };
    for mode in Blend::ALL {
        let mut over = |shot: &Shot| {
            let layers = vec![normal(ground.clone()), layer(shot.clone(), mode)];
            bench.draw(SIZE, layers)
        };
        let (square, round) = (over(&front), over(&round));
        for (x, y) in [(0, 0), (63, 0), (2, 33), (61, 33)] {
            let what = format!("{mode:?} outside");
            near(round.at(x, y), at_alpha(GROUND, 1.0), &what);
        }
        for (x, y) in [(32, 18), (32, 0), (10, 18), (55, 25)] {
            near(round.at(x, y), square.at(x, y), &format!("{mode:?} inside"));
        }
    }
    let faded = bench.draw(SIZE, vec![across(fill(3), round, Method::Blend, 0.5)]);
    near(faded.at(0, 0), RED.map(|c| c * 0.5), "a corner of it");
    let both = at_alpha(FRONT, 0.8);
    let both = std::array::from_fn(|i| 0.5 * RED[i] + 0.5 * both[i]);
    near(faded.at(32, 18), both, "the middle of it");
}

/// The picture is shaped and what fills the frame behind it is not, so the frame stays full.
#[test]
fn what_is_behind_a_round_picture_shows_at_its_corners() {
    let mut bench = Bench::new(&[]);
    let picture = bench.publish("frame", &quarters(64, 36));
    let round = Shot {
        fit: Fit::Blurred,
        round: 1.0,
        ..shot(picture)
    };
    let seen = bench.draw((36, 64), vec![normal(round.clone())]);
    // The picture is 36 by 20 about the middle: from 22 up to 42.
    for (x, y) in [(0, 22), (35, 22), (0, 41), (35, 41)] {
        let color = quarter(x >= 18, y < 32);
        near(seen.at(x, y), dark(color), "behind its corner");
    }
    for (x, y) in [(10, 24), (25, 24), (10, 39), (25, 39)] {
        near(seen.at(x, y), quarter(x >= 18, y < 32), "the picture");
    }
    let soft = Shot {
        feather: 0.3,
        ..round
    };
    let soft = bench.draw((36, 64), vec![normal(soft)]);
    for seen in [seen, soft] {
        seen.each("all of the frame", |[.., a]| (a - 1.0).abs() < 1e-3);
    }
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
                // Half of the way to a corner, which is 8.94 pixels from the middle. A pixel the
                // circle goes through is some of each.
                Method::RadialWipe => {
                    let from_middle = (x as f32 - 7.5).hypot(y as f32 - 3.5) - 4.472;
                    if from_middle.abs() < 0.5 {
                        assert!(got[2] > gray(x) && got[2] < 1.0, "{x}, {y}: {got:?}");
                        continue;
                    }
                    from_middle < 0.0
                }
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
        (over.across, over.amount) = (Across::Mixed(Method::HorizontalWipe), 0.25);
    }
    let seen = bench.draw((8, 8), vec![normal(output(1)), cross]);
    seen.holds("a quarter across", |x, _| {
        if x < 2 { [0.75, 0.75, 0.75, 1.0] } else { RED }
    });
}

// ------------------------------------------------------------------------- what is beneath a clip

const GRAY: Color = [0.25, 0.75, 0.5, 1.0];
const NEGATIVE: Color = [0.75, 0.25, 0.5, 1.0];

/// An Invert of what is beneath turns it over, at half opacity comes half way, and cut away shows
/// it as it was.
#[test]
fn an_inverted_lens_inverts_what_is_beneath_its_clip() {
    let mut bench = Bench::new(&[GRAY]);
    let invert = bench.lens(&mut patching(), &["invert"], (8, 8));
    let over = |shot: &Shot| vec![normal(output(1)), normal(shot.clone())];
    let seen = bench.draw((8, 8), over(&invert));
    seen.holds("inverted", |_, _| NEGATIVE);
    let half = Shot {
        opacity: 0.5,
        ..invert.clone()
    };
    let seen = bench.draw((8, 8), over(&half));
    seen.holds("half way", |_, _| [0.5, 0.5, 0.5, 1.0]);
    let cut = Shot {
        crop: [0.5, 0.0, 0.0, 0.25],
        ..invert
    };
    let seen = bench.draw((8, 8), over(&cut));
    seen.holds("cut", |x, y| if x >= 4 && y >= 2 { NEGATIVE } else { GRAY });
}

/// A patch of what is beneath and nothing else is not to be seen: whole, scaled, moved and
/// mirrored, its clip puts every pixel back where it was taken from.
#[test]
fn a_lens_clip_lines_up_with_what_it_covers() {
    let mut bench = Bench::new(&[]);
    let noise: Vec<Vec<[u8; 4]>> = (0..72_u32)
        .map(|y| {
            let at = |x: u32| {
                (x * 7919 + y * 104_729)
                    .wrapping_mul(2_654_435_761)
                    .to_ne_bytes()
            };
            (0..128)
                .map(|x| {
                    let [r, g, b, _] = at(x);
                    [r, g, b, 255]
                })
                .collect()
        })
        .collect();
    let ground = normal(shot(bench.publish("frame", &noise)));
    let plain = bench.draw((128, 72), vec![ground.clone()]);
    let same = bench.lens(&mut patching(), &[], (128, 72));
    let half = Shot {
        scale: 0.5,
        at: [0.5, -0.25],
        ..same.clone()
    };
    let mirrored = Shot {
        mirror: true,
        ..half.clone()
    };
    for (what, lens) in [
        ("whole", same),
        ("half as large", half),
        ("mirrored", mirrored),
    ] {
        let seen = bench.draw((128, 72), vec![ground.clone(), normal(lens)]);
        seen.holds(what, |x, y| plain.at(x, y));
    }
}

/// Turned, scaled and moved over a picture that is a slope, an Invert is one minus the slope at
/// each pixel it covers, and the slope is what it was everywhere else. So it is where its Output
/// has another resolution, or another shape.
#[test]
fn a_turned_lens_clip_covers_a_turned_part() {
    let slope = module(
        &[],
        &[],
        "
@fragment
fn fs_main(@builtin(position) frag_coord: vec4f) -> @location(0) vec4f {
    return vec4f(frag_coord.x / 160.0, frag_coord.y / 90.0, 0.25, 1.0);
}
",
    );
    let mut bench = Bench::with(vec![slope]);
    bench.sizes = (160, 90);
    let mut graph = patching();
    let (sin, cos) = (0.09 * std::f32::consts::TAU).sin_cos();
    // Half the picture's sides as it is drawn, at half its size.
    for (size, half) in [
        ((160, 90), [40.0, 22.5]),
        ((320, 180), [40.0, 22.5]),
        ((100, 50), [40.0, 20.0]),
        ((64, 64), [22.5, 22.5]),
    ] {
        let turned = Shot {
            at: [0.4, 0.1],
            scale: 0.5,
            turn: 0.09,
            ..bench.lens(&mut graph, &["invert"], size)
        };
        let layers = vec![normal(output(1)), normal(turned)];
        let seen = bench.draw((160, 90), layers);
        let (mut inside, mut outside) = (0, 0);
        for (i, got) in seen.pixels.iter().enumerate() {
            let at = [(i % 160) as f32 + 0.5, (i / 160) as f32 + 0.5];
            let [x, y] = [at[0] / 160.0, at[1] / 90.0];
            // From the clip's middle, (98, 49.5), along its own sides.
            let d = [at[0] - 98.0, at[1] - 49.5];
            let q = [cos * d[0] + sin * d[1], cos * d[1] - sin * d[0]];
            let past = (q[0].abs() - half[0]).max(q[1].abs() - half[1]);
            let what = format!("{size:?} at {at:?}");
            if past < -1.0 {
                near(*got, [1.0 - x, 1.0 - y, 0.75, 1.0], &what);
                inside += 1;
            } else if past > 1.0 {
                near(*got, [x, y, 0.25, 1.0], &what);
                outside += 1;
            }
        }
        assert!(inside > 1500 && outside > 9000, "{inside} and {outside}");
    }
}

/// An Output of what is beneath its clip, moved `by` this many of its pixels to the right.
fn along(bench: &mut Bench, size: (u32, u32), by: u32) -> Shot {
    let (node, source) = (NodeId(50), NodeId(51));
    let textures = [("u_beneath", source)];
    let body = "
@fragment
fn fs_main(@builtin(position) frag_coord: vec4f) -> @location(0) vec4f {
    let last = vec2i(textureDimensions(u_beneath)) - 1;
    let at = vec2i(frag_coord.xy) - vec2i(BY, 0);
    return textureLoad(u_beneath, clamp(at, vec2i(0), last), 0);
}
";
    let shader = module(&[], &textures, &body.replace("BY", &by.to_string()));
    bench.patch(Patch {
        node,
        size,
        shader,
        values: gpu::reading(&textures),
        lens: PortRef::new(source, "frame"),
        instead: true,
    })
}

/// **A clip that changes what is beneath it takes the place of that**, as far as its box covers a
/// pixel: each is so much of the one and the rest of the other, over what is half there and over
/// nothing as over an opaque picture, with an edge that fades, turned, and half way out.
#[test]
fn an_effect_clip_is_shown_instead_of_what_it_was_made_from() {
    const SIZE: (u32, u32) = (64, 36);
    let mut bench = Bench::new(&[at_alpha(GROUND, 1.0), at_alpha(GROUND, 0.5)]);
    let invert = bench.lens(&mut patching(), &["invert"], SIZE);
    let boxed = |shot: Shot| Shot {
        scale: 0.8,
        turn: 0.07,
        round: 0.4,
        feather: 0.3,
        opacity: 0.75,
        ..shot
    };
    let white = boxed(sheet(&mut bench));
    let cover = covers(&mut bench, SIZE, &white);
    let mixed = |was: Color, is: Color, x, y| {
        let c = cover(x, y);
        std::array::from_fn(|i| was[i] * (1.0 - c) + is[i] * c)
    };
    for (id, a) in [(1, 1.0), (2, 0.5)] {
        let ground = Shot {
            fit: Fit::Fill,
            ..output(id)
        };
        let seen = bench.draw(SIZE, vec![normal(ground), normal(boxed(invert.clone()))]);
        let [was, is] = [GROUND, GROUND.map(|c| 1.0 - c)].map(|color| at_alpha(color, a));
        seen.holds("inverted", |x, y| mixed(was, is, x, y));
    }

    // A bar over nothing, 8 wide, that its patch moves along by as much: where it was there is
    // less of it by what is seen of it where it goes.
    let bar = |x: usize| (24..32).contains(&x);
    let row: Vec<[u8; 4]> = (0..64).map(|x| [255 * u8::from(bar(x)); 4]).collect();
    let ground = normal(shot(bench.publish("bar", &vec![row; 36])));
    let moved = Shot {
        scale: 1.0,
        turn: 0.0,
        ..boxed(along(&mut bench, SIZE, 8))
    };
    let white = Shot {
        picture: white.picture,
        ..moved.clone()
    };
    let cover = covers(&mut bench, SIZE, &white);
    let seen = bench.draw(SIZE, vec![ground, normal(moved)]);
    seen.holds("moved along", |x, y| {
        let c = cover(x, y);
        let (was, is) = (
            f32::from(u8::from(bar(x))),
            f32::from(u8::from(x > 7 && bar(x - 8))),
        );
        [was * (1.0 - c) + is * c; 4]
    });
    assert!((cover(28, 18) - 0.75).abs() < 0.01 && cover(28, 1) < 0.1);
}

/// A Mask says where the rest of its patch works, so what it leaves out is there as it was.
#[test]
fn what_a_mask_leaves_out_of_an_effect_is_as_it_was() {
    let mut bench = Bench::new(&[GRAY]);
    let masked = bench.lens(&mut patching(), &["invert", "mask"], (64, 64));
    let seen = bench.draw((64, 64), vec![normal(output(1)), normal(masked)]);
    near(seen.at(32, 32), NEGATIVE, "inside its circle");
    for (x, y) in [(1, 1), (62, 1), (32, 2), (1, 62)] {
        near(seen.at(x, y), GRAY, "outside it");
    }
}

/// The frame goes on past its edge for a clip that reaches off it, so what a patch reads there is
/// no darker.
#[test]
fn an_effect_clip_reads_on_past_the_edge_of_the_frame() {
    let mut bench = Bench::new(&[GRAY]);
    let moved = along(&mut bench, (32, 32), 6);
    for (at, turn) in [([-1.0, 0.5], 0.0), ([1.0, 1.0], 0.0), ([-0.7, 0.2], 0.1)] {
        let reaching = Shot {
            at,
            turn,
            ..moved.clone()
        };
        let seen = bench.draw((32, 32), vec![normal(output(1)), normal(reaching)]);
        seen.holds("no edge", |_, _| GRAY);
    }
}

/// Two on two rows: the upper is of the frame with the lower in it, on the same tick.
#[test]
fn a_lens_over_a_lens_sees_what_it_did() {
    let mut bench = Bench::new(&[GRAY]);
    let mut graph = patching();
    let lower = bench.lens(&mut graph, &["invert"], (8, 8));
    let upper = Shot {
        scale: 0.5,
        ..bench.lens(&mut graph, &["invert"], (8, 8))
    };
    let layers = vec![normal(output(1)), normal(lower), normal(upper)];
    let seen = bench.draw((8, 8), layers);
    let middle = |v: usize| (2..6).contains(&v);
    seen.holds("twice in the middle", |x, y| {
        if middle(x) && middle(y) {
            GRAY
        } else {
            NEGATIVE
        }
    });
}

/// An Output under two clips at once is drawn for each, from what is beneath that, and its own
/// frame is the one in front's.
#[test]
fn an_output_on_two_rows_is_drawn_from_beneath_each() {
    let mut bench = Bench::new(&[GRAY, BLUE]);
    let invert = bench.lens(&mut patching(), &["invert"], (8, 8));
    let Picture::Output(node) = invert.picture else {
        unreachable!("a patch is an Output");
    };
    let left = Shot {
        crop: [0.0, 0.5, 0.0, 0.0],
        ..invert.clone()
    };
    let right = Shot {
        crop: [0.75, 0.0, 0.0, 0.0],
        ..invert
    };
    let small = Shot {
        crop: [0.25, 0.0, 0.0, 0.0],
        ..output(2)
    };
    let layers = vec![
        normal(output(1)),
        normal(left),
        normal(small),
        of_clip(2, normal(right)),
    ];
    let seen = bench.draw((8, 8), layers.clone());
    let turned = [1.0, 1.0, 0.0, 1.0];
    seen.holds("two pictures", |x, _| match x {
        ..2 => NEGATIVE,
        2..6 => BLUE,
        _ => turned,
    });
    let own = |bench: &Bench| {
        let texture = bench.renderer.texture_of(node).expect("drawn");
        floats_of(&bench.gpu, &texture)
    };
    // The middle row's first pixel, which the clip beneath has turned already, and its last.
    let frame = own(&bench);
    let at = |x: usize| -> Color { std::array::from_fn(|c| frame[(4 * 8 + x) * 4 + c]) };
    near(at(0), GRAY, "turned twice");
    near(at(7), turned, "what the one in front is of");
    assert_eq!(bench.renderer.takes(node), 1);
    bench.draw((8, 8), layers[..2].to_vec());
    bench.draw((8, 8), layers[..2].to_vec());
    assert_eq!(bench.renderer.takes(node), 0, "one clip has none");
}

/// Beneath a transition is the frame under all of it, whichever side the Lens is on.
#[test]
fn a_lens_in_a_transition_is_of_the_frame_under_the_layer() {
    let mut bench = Bench::new(&[GRAY, GREEN]);
    let invert = bench.lens(&mut patching(), &["invert"], (8, 8));
    // Half of green and half of the negative of the ground.
    let want = [0.375, 0.625, 0.25, 1.0];
    for (first, second) in [(output(2), invert.clone()), (invert, output(2))] {
        let cross = across(first, second, Method::Blend, 0.5);
        let seen = bench.draw((8, 8), vec![normal(output(1)), cross]);
        seen.holds("half across", |_, _| want);
    }
}

/// A mode that reads what is beneath it has the Lens's own frame there: a picture multiplied by
/// itself.
#[test]
fn a_lens_blends_into_what_it_came_from() {
    let mut bench = Bench::new(&[GRAY]);
    let lens = bench.lens(&mut patching(), &[], (8, 8));
    let layers = vec![normal(output(1)), layer(lens, Blend::Multiply)];
    let seen = bench.draw((8, 8), layers);
    seen.holds("squared", |_, _| [0.0625, 0.5625, 0.25, 1.0]);
}

/// Transparent on no timeline, and with nothing beneath it. What it was on one is not kept.
#[test]
fn a_lens_with_nothing_beneath_it_is_transparent() {
    let mut bench = Bench::new(&[GRAY]);
    let lens = bench.lens(&mut patching(), &[], (8, 8));
    let node = bench.patches[0].node;
    let own = |bench: &Bench| {
        let texture = bench.renderer.texture_of(node).expect("drawn");
        floats_of(&bench.gpu, &texture)[..4].to_vec()
    };
    bench.draw((8, 8), vec![normal(output(1)), normal(lens.clone())]);
    for (got, want) in own(&bench).iter().zip(GRAY) {
        assert!((got - want).abs() < 1e-3);
    }
    bench.draw((8, 8), vec![normal(output(1))]);
    assert_eq!(own(&bench), CLEAR, "off the timeline");
    bench.draw((8, 8), vec![normal(output(1)), normal(lens.clone())]);
    bench.draw((8, 8), vec![normal(lens), normal(output(1))]);
    assert_eq!(own(&bench), CLEAR, "at the back");
}

/// An Output that remembers its last frame steps once a tick on a timeline, under two clips, under
/// one that is faded out, and off it.
#[test]
fn an_output_that_remembers_steps_once_a_tick() {
    let mut bench = Bench::new(&[GRAY]);
    let (node, source) = (NodeId(50), NodeId(51));
    let textures = [("u_beneath", source), ("u_self", node)];
    let shader = module(
        &[],
        &textures,
        "
@fragment
fn fs_main(@builtin(position) frag_coord: vec4f) -> @location(0) vec4f {
    let last = textureLoad(u_self, vec2i(frag_coord.xy), 0).r;
    let beneath = textureLoad(u_beneath, vec2i(frag_coord.xy), 0).g;
    return vec4f(last + 0.0625, beneath, 0.0, 1.0);
}
",
    );
    let counts = bench.patch(Patch {
        node,
        size: (8, 8),
        shader,
        values: gpu::reading(&textures),
        lens: PortRef::new(source, "frame"),
        instead: false,
    });
    let at = |bench: &Bench| {
        let texture = bench.renderer.texture_of(node).expect("drawn");
        let seen = floats_of(&bench.gpu, &texture);
        [seen[0], seen[1]]
    };
    let mut last = at(&bench)[0];
    let gone = Shot {
        opacity: 0.0,
        ..counts.clone()
    };
    let ground = normal(output(1));
    let twice = vec![
        ground.clone(),
        normal(counts.clone()),
        of_clip(2, normal(counts.clone())),
    ];
    for (what, layers, beneath) in [
        ("on two rows", twice, 0.75),
        ("on one", vec![ground.clone(), normal(counts)], 0.75),
        ("faded out", vec![ground.clone(), normal(gone)], 0.75),
        ("on none", vec![ground], 0.0),
    ] {
        for _ in 0..2 {
            bench.draw((8, 8), layers.clone());
            let [count, seen] = at(&bench);
            assert!(
                (count - last - 0.0625).abs() < 1e-4,
                "{what}: {last}, {count}"
            );
            assert!((seen - beneath).abs() < 1e-3, "{what}: over {seen}");
            last = count;
        }
    }
    assert_eq!(bench.renderer.drops(node).total(), 0);
}

/// In a render drawn larger the patch is of the frame at its own size, and one that changes
/// nothing leaves the film as it is without it. So does a picture at its own size.
#[test]
fn a_supersampled_render_keeps_what_is_at_its_own_size() {
    let mut bench = Bench::new(&[]);
    let byte = |x: u32, y: u32| {
        let [r, g, b, _] = (x * 7919 + y * 104_729 + 1)
            .wrapping_mul(2_654_435_761)
            .to_ne_bytes();
        [r, g, b, 255]
    };
    let rows: Vec<Vec<[u8; 4]>> = (0..18)
        .map(|y| (0..32).map(|x| byte(x, y)).collect())
        .collect();
    let picture = shot(bench.publish("frame", &rows));
    let own = Shot {
        fit: Fit::Own,
        ..picture.clone()
    };
    let lens = bench.lens(&mut patching(), &[], (32, 18));
    for (what, layers) in [
        ("a picture", vec![normal(picture.clone())]),
        ("at its own size", vec![normal(own)]),
        ("under a Lens", vec![normal(picture), normal(lens)]),
    ] {
        for scale in [1, 2, 4] {
            let timeline = |mode| OutputJob {
                scale,
                ..laid(TL, (32 * scale, 18 * scale), layers.clone(), mode)
            };
            assert!(
                bench
                    .renderer
                    .set_capturing(TL, true, scale, Alpha::Straight)
            );
            bench.renderer.draw(&bench.job(0.0, timeline(DRAW)));
            bench
                .renderer
                .set_capturing(TL, false, scale, Alpha::Straight);
            bench
                .renderer
                .draw(&bench.job(0.0, timeline(OutputMode::Suspended)));
            let frames = bench.renderer.take_captured(TL);
            let film = frames[0].as_chunks::<4>().0;
            for (i, (got, want)) in film.iter().zip(rows.iter().flatten()).enumerate() {
                let off = got.iter().zip(want).any(|(g, w)| g.abs_diff(*w) > 1);
                assert!(
                    !off,
                    "{what} at {scale}, pixel {i}: {got:?} and not {want:?}"
                );
            }
        }
    }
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

/// An app with a GPU, a timeline of 320 by 180 and Outputs on it, each on a row over the last
/// one's.
struct Whole {
    app: App,
    timeline: NodeId,
    root: std::path::PathBuf,
}

impl Whole {
    const FRAMES: u32 = 6;

    fn new(name: &str, patches: impl Fn(&mut App) -> Vec<NodeId>) -> Self {
        let root = std::env::temp_dir().join(format!("supersilvia-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut app = App::headless();
        app.attach_gpu_on(gpu::gpu());
        let patches = patches(&mut app);
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().expect("a new tab shows");
        let timeline = app.graph().timeline_on(on).expect("born holding one").0;
        for (row, &patch) in patches.iter().enumerate() {
            app.apply(Command::SetOption {
                node: patch,
                key: "resolution",
                value: "320x180".to_string(),
            })
            .unwrap();
            let media = [(Source::Output(patch), Shape::default())];
            let (_, laid) = app.graph().timeline_on(on).expect("still there");
            let (mut changes, _) = placing(laid, &media, 0, row);
            changes.push(Change::Frame(320, 180));
            let edit = Edit::new("Add clips", changes);
            app.apply(Command::EditTimeline {
                node: timeline,
                edit,
            })
            .unwrap();
        }
        let mut whole = Self {
            app,
            timeline,
            root,
        };
        whole.wait(&|app| {
            let published = &app.snapshot().published.outputs;
            let mut shown = patches.iter().chain([&timeline]);
            shown.all(|node| published.contains_key(node))
        });
        whole
    }

    fn wait(&mut self, done: &dyn Fn(&App) -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !done(&self.app) {
            assert!(std::time::Instant::now() < deadline, "it never came");
            self.app.publish_plan();
            self.app.tick(1.0 / 60.0);
        }
    }

    /// The frames of a render of `output`.
    fn render(&mut self, output: NodeId, name: &str) -> Vec<Vec<u8>> {
        let destination = self.root.join(name);
        let settings = RenderSettings {
            fps: 10.0,
            frames: Self::FRAMES,
            warmup: Warmup::Black,
            supersample: 1,
            format: Format::PngSequence,
            sound: None,
            destination: destination.clone(),
        };
        let started = self.app.start_render(output, &settings);
        started.expect("it renders");
        self.wait(&|app| !app.rendering());
        let outcome = self.app.render_outcome();
        assert!(matches!(outcome, Some(Outcome::Done { .. })), "{outcome:?}");
        let read = |i| supersilvia::video::png::read(&destination.join(format!("{i:05}.png")));
        (0..Self::FRAMES).map(|i| read(i).unwrap().rgba).collect()
    }
}

impl Drop for Whole {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// An Output of a Perlin noise, which moves.
fn moving(app: &mut App) -> NodeId {
    let first = app.graph().default_workspace();
    let patch = common::add_on(app, "output", first);
    let perlin = common::add_on(app, "perlin", first);
    common::connect(app, (perlin, "color"), (patch, "input"));
    patch
}

/// A patch that moves, on a timeline as its one clip: a render of the timeline is the render of
/// the patch to the byte, so each frame is of the patch at that frame and not the one before.
/// Live, the timeline is published as the patch is.
#[test]
fn a_timeline_of_a_patch_renders_as_the_patch_does() {
    let patch = std::cell::Cell::new(NodeId(0));
    let mut whole = Whole::new("composed", |app| {
        patch.set(moving(app));
        vec![patch.get()]
    });
    let of_patch = whole.render(patch.get(), "patch");
    let of_timeline = whole.render(whole.timeline, "timeline");
    for (i, (patch, timeline)) in of_patch.iter().zip(&of_timeline).enumerate() {
        assert!(patch == timeline, "frame {i} is the patch's");
        assert!(i == 0 || *patch != of_patch[i - 1], "and it moves");
    }
}

/// A clip that inverts what is beneath it and leaves a trail, over a patch that moves. Every
/// frame of its Output is half the negative of that frame of the patch and half the frame before,
/// so it is of this frame's picture and steps once in it. A trail that starts from nothing is
/// half there after one frame, three quarters after two, and the patch shows through the rest. A
/// second render is the first to the byte.
#[test]
fn a_lens_with_a_trail_renders_the_same_twice() {
    let patch = std::cell::Cell::new(NodeId(0));
    let mut whole = Whole::new("beneath", |app| {
        patch.set(moving(app));
        let first = app.graph().default_workspace();
        let [lens, invert, mix, over] =
            ["lens", "invert", "mix", "output"].map(|slug| common::add_on(app, slug, first));
        common::connect(app, (lens, "frame"), (invert, "input"));
        common::connect(app, (invert, "output"), (mix, "a"));
        common::connect(app, (over, "frame"), (mix, "b"));
        common::connect(app, (mix, "output"), (over, "input"));
        vec![patch.get(), over]
    });
    let of_patch = whole.render(patch.get(), "patch");
    let once = whole.render(whole.timeline, "once");
    let twice = whole.render(whole.timeline, "twice");
    let mut trail = vec![0.0; of_patch[0].len()];
    let mut through = 1.0;
    for (i, (patch, seen)) in of_patch.iter().zip(&once).enumerate() {
        assert!(*seen == twice[i], "frame {i} of a second render");
        through *= 0.5;
        for (at, (under, got)) in patch.iter().zip(seen).enumerate() {
            let (under, got) = (f32::from(*under), f32::from(*got));
            let color = at % 4 != 3;
            let half = if color { 255.0 - under } else { 255.0 };
            trail[at] = 0.5 * trail[at] + 0.5 * half;
            let want = trail[at] + through * under;
            assert!(
                (got - want).abs() <= 1.5,
                "frame {i}, byte {at}: {got} and not {want}"
            );
        }
    }
}

/// What is measured of a Lens is what was beneath its clip, though the measuring is done once
/// every Output has drawn: a patch of the mean color beneath it, inverted, over one of a single
/// color.
#[test]
fn a_measurement_of_a_lens_is_of_what_was_beneath_its_clip() {
    let mut whole = Whole::new("measured", |app| {
        let first = app.graph().default_workspace();
        let [color, ground, lens, tap, invert, over] =
            ["color", "output", "lens", "tap", "invert", "output"]
                .map(|slug| common::add_on(app, slug, first));
        common::connect(app, (color, "output"), (ground, "input"));
        common::connect(app, (lens, "frame"), (tap, "input"));
        common::connect(app, (tap, "color"), (invert, "input"));
        common::connect(app, (invert, "output"), (over, "input"));
        vec![ground, over]
    });
    let seen = whole.render(whole.timeline, "measured");
    // A measurement is one frame late, so the first frame is of none.
    for (i, frame) in seen.iter().enumerate().skip(1) {
        for got in frame.as_chunks::<4>().0 {
            // The negative of #ff0080.
            let off = got.iter().zip([0, 255, 127, 255]);
            let most = off.map(|(g, w): (&u8, u8)| g.abs_diff(w)).max();
            assert!(most <= Some(1), "frame {i} is {got:?}");
        }
    }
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
    let round = Shot {
        round: 0.5,
        feather: 0.1,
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
        ("ten, round and soft", ten(normal(half(&round)))),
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
