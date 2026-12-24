// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 2: a clip shown through a patch, by the whole `App` on the GPU: what the Clip node reads
//! on every frame, and what the clip then is on its timeline.
//!
//! The expected values are worked out by hand. An Output's frame is read bottom row first and
//! premultiplied, and a film's top row first and straight.

#[path = "common/gpu.rs"]
mod gpu;

mod common;

use common::{add_on, connect};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use supersilvia::app::render::{Format, Outcome, RenderSettings};
use supersilvia::clock::Warmup;
use supersilvia::command::Seed;
use supersilvia::graph::{ControlValue, LayoutMode, NodeId, PortRef, WorkspaceId, WorkspaceKind};
use supersilvia::mixer::Method;
use supersilvia::render::takes::MOST;
use supersilvia::timeline::edit::{Change, Edit};
use supersilvia::timeline::paint::Paint;
use supersilvia::timeline::ways::{Crossing, Enter};
use supersilvia::timeline::words::{Ink, Words};
use supersilvia::timeline::{Clip, ClipId, Fit, Fps, Knob, Picture, RowId, RowKind, Source};
use supersilvia::transport::Command as Transport;
use supersilvia::ui::timeline::On;
use supersilvia::video::png::{self, Image};
use supersilvia::{App, Command};

type Texel = [u8; 4];
const CLEAR: Texel = [0; 4];
const RED: Texel = [255, 0, 0, 255];
const GREEN: Texel = [0, 255, 0, 255];
const BLUE: Texel = [0, 0, 255, 255];
const WHITE: Texel = [255; 4];
/// The four pictures of a GIF, a tenth of a second each.
const FOUR: [Texel; 4] = [
    [200, 40, 0, 255],
    [0, 160, 80, 255],
    [40, 80, 240, 255],
    [120, 200, 160, 255],
];

/// A project with one timeline of 64 by 36 at ten frames a second, in front.
struct Scene {
    app: App,
    timeline: NodeId,
    root: PathBuf,
}

impl Drop for Scene {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A clip's patch: its workspace, the Clip node in it and the Output.
#[derive(Clone, Copy)]
struct Patch {
    tab: WorkspaceId,
    clip: PortRef,
    output: NodeId,
}

/// An Output's frame, its bottom row first.
struct Seen {
    width: usize,
    texels: Vec<Texel>,
}

impl Seen {
    fn at(&self, x: usize, y: usize) -> Texel {
        self.texels[y * self.width + x]
    }
}

fn close(got: Texel, want: Texel) -> bool {
    got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 1)
}

impl Scene {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("supersilvia-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut app = App::headless();
        app.attach_gpu_on(gpu::gpu());
        app.new_project(root.clone());
        std::fs::create_dir_all(root.join("assets")).unwrap();
        app.add_workspace(WorkspaceKind::Timeline);
        let tab = app.active_workspace().expect("a new tab shows");
        let (timeline, _) = app.graph().timeline_on(tab).expect("born holding one");
        let mut scene = Self {
            app,
            timeline,
            root,
        };
        scene.edit(vec![Change::Frame(64, 36), Change::Fps(Fps::whole(10))]);
        scene
    }

    fn edit(&mut self, changes: Vec<Change>) {
        let edit = Edit::new("Edit", changes);
        let node = self.timeline;
        self.app
            .apply(Command::EditTimeline { node, edit })
            .unwrap();
    }

    /// Put clips on a row of their own, over what is there.
    fn over(&mut self, clips: Vec<Clip>) {
        let node = self.app.graph().get(self.timeline).unwrap();
        let timeline = node.timeline().unwrap();
        let first = &timeline.rows[0];
        let bare = first.kind == RowKind::Picture && first.clips.is_empty();
        let mut changes = Vec::new();
        let mut row = first.id;
        if !bare {
            let mut new = first.clone();
            (new.id, new.clips) = (RowId(200 + timeline.rows.len() as u32), Vec::new());
            row = new.id;
            changes.push(Change::AddRow { row: new, at: 0 });
        }
        changes.extend(clips.into_iter().map(|clip| Change::Put { row, clip }));
        self.edit(changes);
    }

    /// Change a clip where it is.
    fn set(&mut self, id: u32, change: impl FnOnce(&mut Clip)) {
        let node = self.app.graph().get(self.timeline).unwrap();
        let rows = node.timeline().unwrap().rows.iter();
        let mut on = rows.flat_map(|row| row.clips.iter().map(|clip| (row.id, clip.clone())));
        let (row, mut clip) = on.find(|(_, clip)| clip.id == ClipId(id)).unwrap();
        change(&mut clip);
        self.edit(vec![Change::Put { row, clip }]);
    }

    /// A still, its rows top first, and what a clip of it plays.
    fn still(&self, name: &str, width: u32, rows: &[Texel]) -> Source {
        let mut image = Image::new(width, rows.len() as u32 / width);
        image.rgba = rows.concat();
        png::write(&self.root.join(format!("assets/{name}.png")), &image).unwrap();
        Source::Picture(format!("assets/{name}.png"))
    }

    fn solid(&self, name: &str, color: Texel) -> Source {
        self.still(name, 64, &[color; 64 * 36])
    }

    /// [`FOUR`], each a tenth of a second and all of the frame.
    fn gif(&self) -> Source {
        let file = std::fs::File::create(self.root.join("assets/four.gif")).unwrap();
        let mut encoder = image::codecs::gif::GifEncoder::new(file);
        for color in FOUR {
            let picture = image::RgbaImage::from_pixel(64, 36, image::Rgba(color));
            let delay = image::Delay::from_numer_denom_ms(100, 1);
            encoder
                .encode_frame(image::Frame::from_parts(picture, 0, 0, delay))
                .unwrap();
        }
        Source::Picture("assets/four.gif".into())
    }

    /// Make a patch of a clip as the editor does, with an Output this large.
    fn patch(&mut self, clip: u32, size: (u32, u32)) -> Patch {
        let seed = Seed::Clip {
            timeline: self.timeline,
            clip: ClipId(clip),
            size,
        };
        let command = Command::AddWorkspace {
            name: format!("Patch {clip}"),
            kind: WorkspaceKind::Video,
            layout: LayoutMode::Canvas,
            seed,
        };
        self.app.apply(command).unwrap();
        let graph = self.app.graph();
        let tab = graph.workspaces().last().unwrap().id;
        let on = |slug: &str| {
            let mut nodes = graph.iter().filter(|(_, n)| n.workspaces.contains(&tab));
            nodes.find(|(_, n)| n.def.slug == slug).unwrap().0
        };
        Patch {
            tab,
            clip: PortRef::new(on("clip"), "frame"),
            output: on("output"),
        }
    }

    /// Put an effect between a patch's Clip and its Output.
    fn between(&mut self, patch: Patch, slug: &'static str) -> NodeId {
        let effect = add_on(&mut self.app, slug, patch.tab);
        connect(&mut self.app, (patch.clip.node, "frame"), (effect, "input"));
        connect(&mut self.app, (effect, "output"), (patch.output, "input"));
        effect
    }

    fn show(&mut self, tab: WorkspaceId) {
        self.app.open_workspace(tab);
    }

    fn tick(&mut self, dt: f32) {
        self.app.push_inputs();
        self.app.publish_plan();
        self.app.tick(dt);
    }

    /// Put the playhead at the middle of a frame.
    fn seek(&mut self, frame: i64) {
        self.tick(0.0);
        self.app
            .transport(Transport::Seek((frame as f64 + 0.5) / 10.0));
    }

    fn seen(&self, node: NodeId) -> Option<Seen> {
        let (width, _, bytes) = self.app.read_output(node)?;
        Some(Seen {
            width: width as usize,
            texels: bytes.as_chunks::<4>().0.to_vec(),
        })
    }

    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.tick(0.0);
            if done(self) {
                return;
            }
            let report = || self.app.cpu_report(self.timeline);
            assert!(Instant::now() < deadline, "{what}: {}", report());
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Tick until `node` shows `want` at every one of the places given, and hold it to that for
    /// some ticks more.
    fn shows(&mut self, node: NodeId, what: &str, want: &[((usize, usize), Texel)]) {
        let off = |scene: &Self| {
            let seen = scene.seen(node)?;
            let mut all = want.iter();
            all.find_map(|((x, y), want)| {
                let got = seen.at(*x, *y);
                (!close(got, *want)).then_some(((*x, *y), got, *want))
            })
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut held = 0;
        while held < 4 {
            self.tick(0.0);
            let off = off(self);
            let there = off.is_none() && self.seen(node).is_some();
            held = if there { held + 1 } else { 0 };
            let report = || self.app.cpu_report(self.timeline);
            assert!(Instant::now() < deadline, "{what}: {off:?} {}", report());
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// A film of the whole timeline from its start, each frame's texels top row first.
    fn film(&mut self, name: &str, frames: u32) -> Vec<Vec<Texel>> {
        self.film_of(self.timeline, name, frames)
    }

    fn film_of(&mut self, output: NodeId, name: &str, frames: u32) -> Vec<Vec<Texel>> {
        let destination = self.root.join(name);
        let settings = RenderSettings {
            fps: 10.0,
            frames,
            warmup: Warmup::Black,
            supersample: 1,
            format: Format::PngSequence,
            sound: None,
            destination: destination.clone(),
        };
        self.app.start_render(output, &settings).unwrap();
        self.until("the film", |scene| !scene.app.rendering());
        let outcome = self.app.render_outcome();
        assert!(matches!(outcome, Some(Outcome::Done { .. })), "{outcome:?}");
        let read = |i| png::read(&destination.join(format!("{i:05}.png"))).unwrap();
        (0..frames)
            .map(|i| read(i).rgba.as_chunks::<4>().0.to_vec())
            .collect()
    }
}

fn clip(id: u32, source: &Source, start: i64, length: i64) -> Clip {
    Clip::new(ClipId(id), source.clone(), start, length)
}

/// Red at the top left, green at the top right, blue at the bottom left and white at the bottom
/// right, 64 by 36.
fn quarters() -> Vec<Texel> {
    let at = |i: usize| match (i / 64 < 18, i % 64 < 32) {
        (true, true) => RED,
        (true, false) => GREEN,
        (false, true) => BLUE,
        (false, false) => WHITE,
    };
    (0..64 * 36).map(at).collect()
}

/// **What stands between a clip and the Output it goes through is done to the clip**, and the
/// clip's own placing and fades are done to that. The Clip node has none of them.
#[test]
fn an_effect_between_a_clip_and_its_output_is_on_the_clip() {
    let mut scene = Scene::new("clip-invert");
    let still = scene.still("quarters", 64, &quarters());
    scene.over(vec![clip(1, &still, 0, 40)]);
    let timeline = scene.timeline;
    // A quarter's middle, bottom row first.
    let places = [(8, 27), (56, 27), (8, 9), (56, 9)];
    let all = |colors: [Texel; 4]| -> Vec<_> { places.into_iter().zip(colors).collect() };
    scene.seek(10);
    scene.shows(timeline, "bare", &all([RED, GREEN, BLUE, WHITE]));
    let patch = scene.patch(1, (64, 36));
    scene.shows(timeline, "through", &all([RED, GREEN, BLUE, WHITE]));
    scene.between(patch, "invert");
    let negative = [
        [0, 255, 255, 255],
        [255, 0, 255, 255],
        [255, 255, 0, 255],
        [0, 0, 0, 255],
    ];
    scene.shows(timeline, "inverted", &all(negative));

    let half = |clip: &mut Clip| {
        clip.knobs.insert(Knob::Scale, 0.5);
    };
    scene.set(1, half);
    // 32 by 18 in the middle: 16 to 48 across and 9 to 27 up.
    let inside = [(20, 22), (44, 22), (20, 13), (44, 13)];
    let mut want: Vec<_> = inside.into_iter().zip(negative).collect();
    want.extend([((8, 27), CLEAR), ((56, 9), CLEAR), ((32, 4), CLEAR)]);
    scene.shows(timeline, "at half its size", &want);
    scene.shows(patch.output, "the patch at its own", &all(negative));

    // Two frames into a fade of eight, by the middle of the frame: five sixteenths.
    scene.set(1, |clip| clip.fade = (8, 0));
    scene.seek(2);
    let faint = |c: Texel| c.map(|v| (f32::from(v) * 0.3125).round() as u8);
    let want: Vec<_> = inside.into_iter().zip(negative.map(faint)).collect();
    scene.shows(timeline, "fading in", &want);
    scene.shows(patch.output, "the patch as it was", &all(negative));
}

/// **An effect put on from the timeline is in its picture at once, paused as it is**, so is a number
/// of it turned, and taking it off gives back the picture there was, to the byte. So does undoing
/// the lot.
#[test]
fn an_effect_changes_the_picture_and_taken_off_puts_it_back() {
    let mut scene = Scene::new("clip-effect");
    let still = scene.still("quarters", 64, &quarters());
    scene.over(vec![clip(1, &still, 0, 40)]);
    let timeline = scene.timeline;
    let places = [(8, 27), (56, 27), (8, 9), (56, 9)];
    let all = |colors: [Texel; 4]| -> Vec<_> { places.into_iter().zip(colors).collect() };
    let plain = all([RED, GREEN, BLUE, WHITE]);
    let negative = [
        [0, 255, 255, 255],
        [255, 0, 255, 255],
        [255, 255, 0, 255],
        [0, 0, 0, 255],
    ];
    scene.app.transport(Transport::Pause);
    scene.seek(10);
    scene.shows(timeline, "bare", &plain);
    let bare = scene.seen(timeline).unwrap().texels;
    let steps = scene.app.undo_len();

    let on = |slug, scene: &mut Scene| {
        let clips = On::Clips([ClipId(1)].into());
        scene.app.add_effect(timeline, slug, clips);
        scene.app.end_gesture();
        let graph = scene.app.graph();
        let mut nodes = graph.iter().filter(|(_, n)| n.def.slug == slug);
        nodes.next().unwrap().0
    };
    let invert = on("invert", &mut scene);
    scene.shows(timeline, "inverted", &all(negative));

    // Half as far from the middle: 0 to a quarter, and all to three.
    let contrast = on("contrast", &mut scene);
    let set = Command::SetControl {
        node: contrast,
        key: "contrast",
        value: ControlValue::Float(0.5),
    };
    scene.app.apply(set).unwrap();
    let near = |v: u8| if v == 0 { 64 } else { 191 };
    let flat = negative.map(|[r, g, b, a]| [near(r), near(g), near(b), a]);
    scene.shows(timeline, "turned down", &all(flat));

    for node in [contrast, invert] {
        scene.app.apply(Command::RemoveEffect(node)).unwrap();
    }
    scene.shows(timeline, "taken off", &plain);
    assert_eq!(scene.seen(timeline).unwrap().texels, bare);
    while scene.app.undo_len() > steps {
        scene.app.undo();
    }
    scene.shows(timeline, "undone", &plain);
    assert_eq!(scene.seen(timeline).unwrap().texels, bare);
}

/// **A clip looks the same bare and through a patch with nothing in it**: a picture of another
/// shape than the frame, fitted each way, moved, cut and turned, and words, whatever is odd about
/// their size.
#[test]
fn a_clip_looks_the_same_through_a_patch() {
    let mut scene = Scene::new("clip-same");
    scene.edit(vec![Change::Frame(320, 180)]);
    let byte = |i: usize| {
        let [r, g, b, _] = (i as u32 * 7919 + 1)
            .wrapping_mul(2_654_435_761)
            .to_ne_bytes();
        [r, g, b, if i.is_multiple_of(5) { 0 } else { 255 }]
    };
    let noise: Vec<Texel> = (0..100 * 75).map(byte).collect();
    let still = scene.still("noise", 100, &noise);
    let picture = |fit: Fit| Clip {
        fit,
        ..clip(1, &still, 0, 10)
    };
    let words = |text: &str| clip(1, &Source::Text(Words::new(text)), 0, 10);
    let sized = |size: u32| {
        let mut words = Words::new("Hill");
        words.style.size = size;
        clip(1, &Source::Text(words), 0, 10)
    };
    // With no shadow round them and of another size, which makes what is drawn another shape.
    let bare_words = |text: &str| {
        let mut words = Words::new(text);
        words.style.shadow = None;
        words.style.size = 114;
        clip(1, &Source::Text(words), 0, 10)
    };
    let moved = |mut clip: Clip| {
        for (knob, value) in [
            (Knob::X, 0.25),
            (Knob::Y, -0.125),
            (Knob::Scale, 0.75),
            (Knob::Turn, 0.04),
            (Knob::Opacity, 0.5),
        ] {
            clip.knobs.insert(knob, value);
        }
        clip
    };
    let mut cut = moved(picture(Fit::Inside));
    cut.knobs.insert(Knob::Left, 0.2);
    cut.knobs.insert(Knob::Top, 0.1);
    let mut about = moved(words("Gorse"));
    about.mirror = true;
    let gradient = Source::Color(Paint {
        color: Ink([255, 160, 40, 255]),
        to: Some(Ink([20, 40, 200, 90])),
        turn: 140,
    });
    let cases = [
        ("a picture", picture(Fit::Inside), (100, 75)),
        ("one that fills", picture(Fit::Fill), (100, 75)),
        ("one at its size", picture(Fit::Own), (100, 75)),
        (
            "one with the frame filled",
            picture(Fit::Blurred),
            (100, 75),
        ),
        ("one moved and cut", cut, (100, 75)),
        ("words", words("Gorse Hill"), (320, 180)),
        ("a word", words("ill"), (320, 180)),
        ("a smaller word", sized(72), (320, 180)),
        ("one smaller still", sized(66), (320, 180)),
        ("two lines", words("Gorse\nHill 7"), (320, 180)),
        ("two bare lines", bare_words("ill\ni"), (320, 180)),
        ("a bare word", bare_words("ill"), (320, 180)),
        ("words moved", moved(words("Gorse Hill")), (320, 180)),
        ("words turned about", about, (320, 180)),
        ("a gradient", clip(1, &gradient, 0, 10), (320, 180)),
        (
            "a gradient moved",
            moved(clip(1, &gradient, 0, 10)),
            (320, 180),
        ),
    ];
    let timeline = scene.timeline;
    let mut sizes = Vec::new();
    for (id, (what, clip, size)) in (1..).zip(cases) {
        let id = ClipId(id);
        scene.over(vec![Clip { id, ..clip }]);
        scene.seek(3);
        let bare = |scene: &Scene| match scene.layer()? {
            Picture::Source(port) => {
                let frame = scene.app.frame(port)?;
                Some((frame.width, frame.height))
            }
            Picture::Output(_) => None,
        };
        scene.until(what, |scene| bare(scene).is_some());
        sizes.extend(bare(&scene).filter(|_| size.0 == 320));
        let lit = |scene: &Scene| {
            let seen = scene.seen(timeline)?;
            Some(seen.texels.iter().filter(|t| t[3] > 0).count())
        };
        scene.until(what, |scene| lit(scene) > Some(100));
        for _ in 0..3 {
            scene.tick(0.0);
        }
        let before = scene.seen(timeline).unwrap();
        let output = scene.patch(id.0, size).output;
        scene.until(what, |scene| {
            let drawn = scene.app.snapshot().published.outputs.contains_key(&output);
            drawn && scene.layer() == Some(Picture::Output(output))
        });
        for _ in 0..3 {
            scene.tick(0.0);
        }
        let after = scene.seen(timeline).unwrap();
        for (i, (got, want)) in after.texels.iter().zip(&before.texels).enumerate() {
            let at = (i % 320, i / 320);
            assert!(
                close(*got, *want),
                "{what} at {at:?}: {got:?}, was {want:?}"
            );
        }
        scene.edit(vec![Change::Take(id)]);
    }
    let odd = |side: fn(&(u32, u32)) -> u32| sizes.iter().map(side).any(|side| side % 2 == 1);
    assert!(
        odd(|s| s.0) && odd(|s| s.1),
        "some words are an odd number of pixels: {sizes:?}"
    );
}

/// **Words are as sharp at a Scale as words set that large**: at one that stands still they are
/// the same pixels, line and panel too, and at one that moves they are where it is largest.
#[test]
fn words_are_drawn_as_large_as_they_are_shown() {
    let mut scene = Scene::new("clip-sharp");
    scene.edit(vec![Change::Frame(320, 180)]);
    // A frame of 180 takes a sixth of what a style says.
    let words = |id: u32, times: u32| {
        let mut words = Words::new("Gorse");
        words.style.size = 96 * times;
        words.style.outline = Some((12, Ink([200, 40, 0, 255])));
        words.style.ground = (id < 3).then_some(Ink([0, 0, 90, 180]));
        clip(id, &Source::Text(words), 0, 30)
    };
    let timeline = scene.timeline;
    let drawn = |scene: &mut Scene, clip: Clip, frames: &[i64]| -> Vec<Vec<Texel>> {
        let id = clip.id;
        scene.over(vec![clip]);
        let mut seen = Vec::new();
        for frame in frames {
            scene.seek(*frame);
            scene.until("drawn", |scene| {
                let seen = scene.seen(timeline);
                let lit = |seen: Seen| seen.texels.iter().any(|t| t[3] > 0);
                scene.layer().is_some() && seen.is_some_and(lit)
            });
            for _ in 0..3 {
                scene.tick(0.0);
            }
            seen.push(scene.seen(timeline).unwrap().texels);
        }
        scene.edit(vec![Change::Take(id)]);
        scene.tick(0.0);
        seen
    };
    let placed = |mut clip: Clip| {
        clip.knobs.insert(Knob::X, 0.125);
        clip.knobs.insert(Knob::Turn, 0.05);
        clip
    };
    let mut scaled = placed(words(1, 1));
    scaled.knobs.insert(Knob::Scale, 3.0);
    let scaled = drawn(&mut scene, scaled, &[3]);
    let large = drawn(&mut scene, placed(words(2, 3)), &[3]);
    let same = scaled == large;
    assert!(same, "at a Scale that stands still");

    let mut moving = placed(words(3, 1));
    moving.key(Knob::Scale, 0);
    moving.turn(Knob::Scale, 10, 1.0);
    moving.turn(Knob::Scale, 20, 3.0);
    let moving = drawn(&mut scene, moving, &[3, 25]);
    let large = drawn(&mut scene, placed(words(4, 3)), &[3]);
    let same = moving[1] == large[0];
    assert!(same, "at the largest of one that moves");
    // Small, they are as much of each channel as words set small.
    let small = drawn(&mut scene, placed(words(5, 1)), &[3]);
    let all = |texels: &[Texel]| -> [u64; 4] {
        std::array::from_fn(|i| texels.iter().map(|t| u64::from(t[i])).sum())
    };
    let (a, b) = (all(&moving[0]), all(&small[0]));
    assert!(
        a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < b / 10),
        "{a:?}, and {b:?}"
    );
}

/// Round shapes any picture, a color and a patch among them, and words not at all: they have no
/// edge of their own.
#[test]
fn every_picture_has_round_corners_but_words() {
    let mut scene = Scene::new("clip-round");
    let timeline = scene.timeline;
    let red = scene.solid("red", RED);
    let color = Source::Color(Paint {
        color: Ink(GREEN),
        ..Paint::default()
    });
    let round = |mut clip: Clip| {
        clip.set(Knob::Round, 1.0);
        clip
    };
    let (middle, corner, below) = ((32, 18), (1, 1), (32, 1));
    let pill = |color| [(middle, color), (below, color), (corner, CLEAR)];
    scene.over(vec![
        round(clip(1, &red, 0, 10)),
        round(clip(2, &color, 10, 10)),
        clip(3, &red, 20, 10),
    ]);
    for (frame, want) in [(5, pill(RED)), (15, pill(GREEN))] {
        scene.seek(frame);
        scene.shows(timeline, &format!("frame {frame}"), &want);
    }
    let patch = scene.patch(3, (64, 36));
    scene.between(patch, "invert");
    scene.set(3, |clip| clip.set(Knob::Round, 1.0));
    scene.seek(25);
    scene.shows(timeline, "a patch", &pill([0, 255, 255, 255]));
    // The patch itself is the whole picture.
    let whole = [(middle, [0, 255, 255, 255]), (corner, [0, 255, 255, 255])];
    scene.shows(patch.output, "the patch", &whole);

    // A panel fills its words' picture to the corners, but for its own.
    let mut words = Words::new("Gorse");
    words.style.ground = Some(Ink(BLUE));
    words.style.size = 400;
    let seen = |scene: &mut Scene, clip: Clip| {
        scene.over(vec![clip]);
        scene.seek(45);
        let lit = |scene: &Scene| {
            let seen = scene.seen(timeline)?;
            Some(seen.texels.iter().any(|t| t[2] > 200 && t[1] < 50))
        };
        scene.until("words", |scene| lit(scene) == Some(true));
        for _ in 0..3 {
            scene.tick(0.0);
        }
        scene.seen(timeline).unwrap().texels
    };
    let words = Source::Text(words);
    let plain = seen(&mut scene, clip(4, &words, 40, 10));
    scene.edit(vec![Change::Take(ClipId(4))]);
    let mut shaped = round(clip(5, &words, 40, 10));
    shaped.set(Knob::Feather, 0.5);
    let shaped = seen(&mut scene, shaped);
    let same = plain == shaped;
    assert!(same, "words are as they were");
}

impl Scene {
    /// What the picture at the back is of.
    fn layer(&self) -> Option<Picture> {
        let synth = self.app.ticked().expect("inline");
        let layers = synth.layers(self.timeline)?;
        Some(layers.layers.first()?.shot.picture)
    }
}

/// **Of two clips shown through one Output at once each is its own picture**, and what everything
/// else has of the Output is the picture of the one in front. By itself a clip has no target of
/// its own.
#[test]
fn two_clips_through_one_output_are_each_its_own() {
    let mut scene = Scene::new("clip-two");
    let (red, blue) = (scene.solid("red", RED), scene.solid("blue", BLUE));
    scene.over(vec![clip(1, &blue, 0, 30)]);
    let mut front = clip(2, &red, 10, 10);
    front.knobs.insert(Knob::Scale, 0.5);
    scene.over(vec![front]);
    let patch = scene.patch(1, (64, 36));
    scene.between(patch, "invert");
    scene.set(2, |clip| clip.through = Some(patch.output));
    // Another patch that samples the first.
    let other = add_on(&mut scene.app, "output", patch.tab);
    connect(&mut scene.app, (patch.output, "frame"), (other, "input"));
    let timeline = scene.timeline;
    let (middle, corner) = ((32, 18), (4, 4));
    let (cyan, yellow) = ([0, 255, 255, 255], [255, 255, 0, 255]);
    for tab in [None, Some(patch.tab)] {
        if let Some(tab) = tab {
            scene.show(tab);
        }
        for (frame, inside, takes) in [(5, yellow, 0), (15, cyan, 1), (25, yellow, 0)] {
            scene.seek(frame);
            let what = format!("frame {frame}, {tab:?}");
            if tab.is_none() {
                scene.shows(timeline, &what, &[(middle, inside), (corner, yellow)]);
                assert_eq!(scene.app.takes(patch.output), takes, "{what}");
            } else {
                scene.shows(other, &what, &[(middle, inside), (corner, inside)]);
            }
            scene.shows(patch.output, &what, &[(middle, inside), (corner, inside)]);
        }
    }
}

/// **Two clips that cross through one patch cross as two pictures**, whatever way they cross by,
/// on every frame of it: the last of one, some of each and the first of the other.
#[test]
fn a_cross_fade_through_one_patch_is_of_both_clips() {
    let mut scene = Scene::new("clip-cross");
    let (red, blue) = (scene.solid("red", RED), scene.solid("blue", BLUE));
    let mut second = clip(2, &blue, 8, 12);
    scene.over(vec![clip(1, &red, 0, 12), second.clone()]);
    let ways = [
        Enter::default(),
        Enter::Mixed(Method::HorizontalWipe),
        Enter::Moved(Crossing::PushLeft),
    ];
    let mut bare = Vec::new();
    for enter in ways {
        scene.set(2, |clip| clip.enter = enter);
        bare.push(scene.film("bare", 20));
    }
    let patch = scene.patch(1, (64, 36));
    let invert = scene.between(patch, "invert");
    // A blur, which reads its clip from many places, is of one color what that is.
    let blur = add_on(&mut scene.app, "blur", patch.tab);
    connect(&mut scene.app, (patch.clip.node, "frame"), (blur, "input"));
    connect(&mut scene.app, (blur, "output"), (invert, "input"));
    second.through = Some(patch.output);
    for (enter, bare) in ways.into_iter().zip(bare) {
        scene.set(2, |clip| {
            *clip = Clip {
                enter,
                ..second.clone()
            }
        });
        let through = scene.film("through", 20);
        assert!(through == scene.film("again", 20), "{enter:?}: to the byte");
        // And as it is looked at, clear of the seam between two pushed pictures.
        let places = [(12, 18), (44, 18), (4, 30)];
        let want = places.map(|(x, y)| ((x, y), through[10][64 * (35 - y) + x]));
        scene.seek(10);
        scene.shows(scene.timeline, "frame 10", &want);
        let mut both = 0;
        for (i, (got, was)) in through.iter().zip(&bare).enumerate() {
            for at in [0, 64 * 18 + 20, 64 * 18 + 44, 64 * 36 - 1] {
                // The frame is opaque: the negative of what it is with no patch.
                let [r, g, b, a] = was[at];
                let want = [255 - r, 255 - g, 255 - b, a];
                let off = got[at].iter().zip(want).any(|(g, w)| g.abs_diff(w) > 2);
                assert!(!off, "{enter:?}, frame {i}: {:?} and not {want:?}", got[at]);
            }
            let has = |channel: usize| was.iter().any(|texel| texel[channel] > 20);
            both += usize::from(has(0) && has(2));
        }
        assert!(both >= 3, "{enter:?}: {both} frames of both");
    }
}

/// Clips past the most drawn apart show what the one in front does, and the rest are each their
/// own.
#[test]
fn past_the_most_a_clip_shows_the_one_in_front() {
    let mut scene = Scene::new("clip-most");
    let most = u32::try_from(MOST).unwrap();
    let color = |id: u32| [20 * id as u8, 0, 255 - 20 * id as u8, 255];
    // Each is a strip four pixels wide, the first at the back.
    for id in 1..=most + 2 {
        let still = scene.solid(&format!("still{id}"), color(id));
        let mut strip = clip(id, &still, 0, 10);
        let left = (id - 1) as f32 / 16.0;
        strip.knobs.insert(Knob::Left, left);
        strip.knobs.insert(Knob::Right, 1.0 - left - 1.0 / 16.0);
        scene.over(vec![strip]);
    }
    let patch = scene.patch(1, (64, 36));
    for id in 2..=most + 2 {
        scene.set(id, |clip| clip.through = Some(patch.output));
    }
    scene.seek(5);
    let front = most + 2;
    let want: Vec<_> = (1..=front)
        .map(|id| {
            let own = id == front || id < most;
            let place = (4 * (id as usize - 1) + 2, 18);
            (place, color(if own { id } else { front }))
        })
        .collect();
    scene.shows(scene.timeline, "each in its strip", &want);
    assert_eq!(scene.app.takes(patch.output), MOST - 1);
}

/// **A patch that is looked at while its clip is elsewhere is of the nearest frame of it**, and of
/// nothing once no clip is shown through it.
#[test]
fn off_its_clip_a_patch_shows_the_nearest_frame_of_it() {
    let mut scene = Scene::new("clip-off");
    let four = scene.gif();
    scene.over(vec![clip(1, &four, 10, 4)]);
    let patch = scene.patch(1, (64, 36));
    scene.show(patch.tab);
    for (frame, want) in [(0, 0), (11, 1), (13, 3), (40, 3), (12, 2), (9, 0)] {
        scene.seek(frame);
        let want = [((32, 18), FOUR[want])];
        scene.shows(patch.output, &format!("frame {frame}"), &want);
    }
    scene.set(1, |clip| clip.through = None);
    scene.shows(patch.output, "with no clip", &[((32, 18), CLEAR)]);
}

/// **A Clip and a Lens in one patch** are the clip and what is beneath it: half of each.
#[test]
fn a_patch_may_have_its_clip_and_what_is_beneath_it() {
    let mut scene = Scene::new("clip-lens");
    let ground = scene.still("quarters", 64, &quarters());
    let blue = scene.solid("blue", BLUE);
    scene.over(vec![clip(1, &ground, 0, 40)]);
    scene.over(vec![clip(2, &blue, 0, 20)]);
    let patch = scene.patch(2, (64, 36));
    let lens = add_on(&mut scene.app, "lens", patch.tab);
    let mix = add_on(&mut scene.app, "mix", patch.tab);
    connect(&mut scene.app, (lens, "frame"), (mix, "a"));
    connect(&mut scene.app, (patch.clip.node, "frame"), (mix, "b"));
    connect(&mut scene.app, (mix, "output"), (patch.output, "input"));
    let half = [
        ((8, 27), [128, 0, 128, 255]),
        ((56, 27), [0, 128, 128, 255]),
        ((8, 9), [0, 0, 255, 255]),
        ((56, 9), [128, 128, 255, 255]),
    ];
    let timeline = scene.timeline;
    scene.seek(10);
    scene.shows(timeline, "on the timeline", &half);
    // The patch in front: its timeline is drawn for what is beneath, and only on its clip.
    scene.show(patch.tab);
    scene.shows(patch.output, "in the patch", &half);
    assert!(scene.app.synth_drawing().contains(&timeline));
    scene.seek(30);
    let blue = [((8, 27), [0, 0, 128, 128]), ((56, 9), [0, 0, 128, 128])];
    scene.shows(patch.output, "past it", &blue);
    assert!(!scene.app.synth_drawing().contains(&timeline));
}

/// **A film of a clip through a patch that remembers is the same film twice**, each frame of it
/// half that frame of the clip and half the one before. The patch warms up on the clip's first
/// frame for the three it is not on yet.
#[test]
fn a_film_through_a_patch_that_remembers_is_the_same_twice() {
    let mut scene = Scene::new("clip-film");
    let four = scene.gif();
    scene.over(vec![clip(1, &four, 3, 4)]);
    let patch = scene.patch(1, (64, 36));
    let mix = add_on(&mut scene.app, "mix", patch.tab);
    connect(&mut scene.app, (patch.clip.node, "frame"), (mix, "a"));
    connect(&mut scene.app, (patch.output, "frame"), (mix, "b"));
    connect(&mut scene.app, (mix, "output"), (patch.output, "input"));
    // Played first, so what a film finds is not what it starts from.
    scene.show(patch.tab);
    scene.seek(5);
    scene.until("the patch", |scene| {
        scene
            .app
            .snapshot()
            .published
            .outputs
            .contains_key(&patch.output)
    });
    let once = scene.film("once", 8);
    let twice = scene.film("twice", 8);
    assert!(once == twice, "to the byte");
    let mut trail = [0.0; 4];
    for (i, frame) in once.iter().enumerate() {
        let of = FOUR[i.saturating_sub(3).min(3)];
        trail = std::array::from_fn(|c| 0.5 * trail[c] + 0.5 * f32::from(of[c]));
        // A film is straight.
        let straight = |c: usize| match c {
            3 => trail[3],
            c => trail[c] * 255.0 / trail[3],
        };
        let want = if (3..7).contains(&i) {
            std::array::from_fn(|c| straight(c).round() as u8)
        } else {
            CLEAR
        };
        for got in [frame[0], frame[64 * 18 + 32], frame[64 * 36 - 1]] {
            let off = got.iter().zip(want).any(|(g, w)| g.abs_diff(w) > 2);
            assert!(!off, "frame {i}: {got:?} and not {want:?}");
        }
    }
}

/// **Of two clips through a patch that remembers each keeps its own trail**: the one that goes goes
/// on with what it had, whichever of the two is in front, and the one that comes in goes on from
/// there as after a cut. The film is the same twice.
#[test]
fn clips_that_cross_through_a_patch_that_remembers_keep_their_own_trails() {
    let mut scene = Scene::new("clip-trails");
    let (red, blue) = (scene.solid("red", RED), scene.solid("blue", BLUE));
    // Side by side, so each trail is seen. The second is in front from frame 4 to 8.
    let mut left = clip(1, &red, 0, 12);
    left.knobs.insert(Knob::Right, 0.5);
    let mut right = clip(2, &blue, 4, 4);
    right.knobs.insert(Knob::Left, 0.5);
    scene.over(vec![left]);
    scene.over(vec![right]);
    let patch = scene.patch(1, (64, 36));
    scene.set(2, |clip| clip.through = Some(patch.output));
    let mix = add_on(&mut scene.app, "mix", patch.tab);
    connect(&mut scene.app, (patch.clip.node, "frame"), (mix, "a"));
    connect(&mut scene.app, (patch.output, "frame"), (mix, "b"));
    connect(&mut scene.app, (mix, "output"), (patch.output, "input"));
    let once = scene.film("once", 12);
    assert!(once == scene.film("twice", 12), "to the byte");
    let step = |trail: [f32; 4], of: Texel| -> [f32; 4] {
        std::array::from_fn(|c| 0.5 * trail[c] + 0.5 * f32::from(of[c]))
    };
    let (mut one, mut two) = ([0.0; 4], [0.0; 4]);
    for (i, frame) in once.iter().enumerate() {
        two = step(if i <= 4 { one } else { two }, BLUE);
        one = step(one, RED);
        let straight = |trail: [f32; 4]| -> Texel {
            std::array::from_fn(|c| match c {
                3 => trail[3].round() as u8,
                c => (trail[c] * 255.0 / trail[3]).round() as u8,
            })
        };
        let there = (4..8).contains(&i);
        let sides = [
            (16, straight(one)),
            (48, if there { straight(two) } else { CLEAR }),
        ];
        for (x, want) in sides {
            let got = frame[64 * 18 + x];
            let off = got.iter().zip(want).any(|(g, w)| g.abs_diff(w) > 2);
            assert!(!off, "frame {i} at {x}: {got:?} and not {want:?}");
        }
    }
}

/// **A patch of what is beneath it, over two clips, is of what is beneath each**: one that is over
/// the other has the other in it.
#[test]
fn a_lens_patch_under_two_clips_is_of_what_is_beneath_each() {
    let mut scene = Scene::new("clip-lenses");
    let ground = scene.solid("ground", [200, 40, 0, 255]);
    let blue = scene.solid("blue", BLUE);
    scene.over(vec![clip(1, &ground, 0, 30)]);
    let mut lower = clip(2, &blue, 0, 30);
    lower.knobs.insert(Knob::Right, 0.25);
    let mut upper = clip(3, &blue, 0, 20);
    upper.knobs.insert(Knob::Left, 0.25);
    scene.over(vec![lower]);
    scene.over(vec![upper]);
    let patch = scene.patch(2, (64, 36));
    let lens = add_on(&mut scene.app, "lens", patch.tab);
    let invert = scene.between(patch, "invert");
    connect(&mut scene.app, (lens, "frame"), (invert, "input"));
    scene.set(3, |clip| clip.through = Some(patch.output));
    let (is, not) = ([200, 40, 0, 255], [55, 215, 255, 255]);
    let timeline = scene.timeline;
    let places = |colors: [Texel; 3]| [(8, 18), (32, 18), (56, 18)].into_iter().zip(colors);
    scene.seek(10);
    let both: Vec<_> = places([not, is, not]).collect();
    scene.shows(timeline, "one over the other", &both);
    // The part both are over is turned twice, and the last fourth once by the one in front.
    let front: Vec<_> = places([not, is, not]).collect();
    scene.shows(
        patch.output,
        "the patch is the one in front",
        &[front[1], front[2]],
    );
    scene.seek(25);
    let one: Vec<_> = places([not, not, is]).collect();
    scene.shows(timeline, "one alone", &one);
    assert_eq!(scene.app.takes(patch.output), 0);
}

/// **A film of a patch by itself plays its timeline from the start with it**, wherever that was
/// left: the clip on its own frames and the nearest one off them, and what is beneath it on those
/// alone. The timeline is where it was afterwards.
#[test]
fn a_film_of_the_patch_plays_its_timeline_with_it() {
    let mut scene = Scene::new("clip-patch-film");
    let (four, blue) = (scene.gif(), scene.solid("blue", BLUE));
    scene.over(vec![clip(2, &blue, 0, 20)]);
    scene.over(vec![clip(1, &four, 3, 4)]);
    let patch = scene.patch(1, (64, 36));
    let first = scene.app.graph().default_workspace();
    scene.show(patch.tab);
    scene.seek(5);
    scene.shows(patch.output, "before", &[((32, 18), FOUR[2])]);
    scene.show(first);
    scene.tick(0.0);
    let film = scene.film_of(patch.output, "clip", 9);
    for (i, frame) in film.iter().enumerate() {
        let want = FOUR[i.saturating_sub(3).min(3)];
        assert!(close(frame[64 * 18 + 32], want), "frame {i}");
    }
    let lens = add_on(&mut scene.app, "lens", patch.tab);
    connect(&mut scene.app, (lens, "frame"), (patch.output, "input"));
    let film = scene.film_of(patch.output, "lens", 9);
    for (i, frame) in film.iter().enumerate() {
        let want = if (3..7).contains(&i) { BLUE } else { CLEAR };
        assert!(close(frame[64 * 18 + 32], want), "frame {i} beneath");
    }
    let clip = patch.clip.node;
    connect(&mut scene.app, (clip, "frame"), (patch.output, "input"));
    scene.show(patch.tab);
    scene.shows(patch.output, "after", &[((32, 18), FOUR[2])]);
}

/// **What measures a Clip measures it as it is on that frame**: a patch of the mean color of its
/// clip, whose reading is back a frame or two later as every reading is. And a thumbnail in the
/// patch is of the frame the playhead is on.
#[test]
fn a_clip_is_measured_and_thumbnailed_as_it_is_this_frame() {
    let mut scene = Scene::new("clip-measured");
    let four = scene.gif();
    scene.over(vec![clip(1, &four, 0, 4)]);
    let patch = scene.patch(1, (64, 36));
    let tap = add_on(&mut scene.app, "tap", patch.tab);
    connect(&mut scene.app, (patch.clip.node, "frame"), (tap, "input"));
    connect(&mut scene.app, (tap, "color"), (patch.output, "input"));
    let film = scene.film("measured", 4);
    for (i, frame) in film.iter().enumerate().skip(2) {
        let got = frame[64 * 18 + 32];
        let is_of = |frame: usize| close(got, FOUR[frame]);
        assert!(is_of(i - 1) || is_of(i - 2), "frame {i} is of {got:?}");
    }

    scene.show(patch.tab);
    for (frame, want) in [(2, 2), (0, 0), (30, 3)] {
        scene.seek(frame);
        scene.until(&format!("the thumbnail at {frame}"), |scene| {
            let thumbs = &scene.app.snapshot().thumbs;
            thumbs.get(&patch.clip).is_some_and(|thumb| {
                let mut cells = thumb.words.iter().map(|word| word.to_le_bytes());
                cells.all(|cell| close(cell, FOUR[want]))
            })
        });
    }
}

/// **One Clip node in two Outputs is each one's own clip.**
#[test]
fn one_clip_node_is_the_clip_of_each_output_it_is_in() {
    let mut scene = Scene::new("clip-shared");
    let (red, blue) = (scene.solid("red", RED), scene.solid("blue", BLUE));
    let mut left = clip(1, &red, 0, 30);
    left.knobs.insert(Knob::Right, 0.5);
    scene.over(vec![clip(2, &blue, 0, 30)]);
    scene.over(vec![left]);
    let patch = scene.patch(1, (64, 36));
    let other = add_on(&mut scene.app, "output", patch.tab);
    connect(&mut scene.app, (patch.clip.node, "frame"), (other, "input"));
    scene.set(2, |clip| clip.through = Some(other));
    scene.seek(5);
    let timeline = scene.timeline;
    scene.shows(timeline, "both", &[((8, 18), RED), ((56, 18), BLUE)]);
}

/// **A clip on screen does not blink when a patch is made of it**: it is shown as it is until the
/// patch has a program to draw it with.
#[test]
fn a_clip_is_shown_bare_until_its_patch_can_draw() {
    let mut scene = Scene::new("clip-linking");
    let red = scene.solid("red", RED);
    scene.over(vec![clip(1, &red, 0, 30)]);
    let timeline = scene.timeline;
    scene.seek(5);
    scene.shows(timeline, "bare", &[((32, 18), RED)]);
    let patch = scene.patch(1, (64, 36));
    let shows = |scene: &Scene| scene.seen(timeline).unwrap().at(32, 18);
    for i in 0..30 {
        scene.tick(0.0);
        scene.app.hold_link(patch.output, true);
        assert_eq!(shows(&scene), RED, "tick {i} of the link");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        !(scene.app.snapshot().published.outputs).contains_key(&patch.output),
        "nothing drew it"
    );
    scene.app.hold_link(patch.output, false);
    for i in 0..30 {
        scene.tick(0.0);
        assert_eq!(shows(&scene), RED, "tick {i} once it may land");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!((scene.app.snapshot().published.outputs).contains_key(&patch.output));
}

/// **A color fills the frame to its edges, whatever the frame's shape**: a plain one is itself in
/// every pixel, and a gradient is its first color in one corner, its second in the corner across,
/// and half of each in the middle, though it is drawn from a picture far smaller than the frame.
#[test]
fn a_color_fills_the_frame_and_a_gradient_goes_from_corner_to_corner() {
    let mut scene = Scene::new("clip-color");
    let timeline = scene.timeline;
    let gradient = |turn: u32| {
        Source::Color(Paint {
            color: Ink(RED),
            to: Some(Ink(BLUE)),
            turn,
        })
    };
    let plain = |ink: Texel| {
        Source::Color(Paint {
            color: Ink(ink),
            ..Paint::default()
        })
    };
    scene.over(vec![
        clip(1, &plain([48, 96, 192, 255]), 0, 10),
        clip(2, &plain([200, 100, 0, 128]), 10, 10),
        clip(3, &gradient(0), 20, 10),
        clip(4, &gradient(750), 30, 10),
        clip(5, &gradient(125), 40, 10),
    ]);
    for (wide, high) in [(640, 360), (366, 640)] {
        scene.edit(vec![Change::Frame(wide, high)]);
        for (frame, color) in [(5, [48, 96, 192, 255]), (15, [100, 50, 0, 128])] {
            scene.seek(frame);
            let is = |scene: &Scene| scene.seen(timeline).filter(|s| s.width == wide as usize);
            scene.until("a plain one", |scene| {
                is(scene).is_some_and(|seen| seen.at(9, 9) == color)
            });
            let seen = is(&scene).unwrap();
            assert_eq!(seen.texels.len(), (wide * high) as usize);
            assert!(seen.texels.iter().all(|t| *t == color), "{color:?}");
        }
        // An Output's bottom row is first.
        let (right, top) = (wide as usize - 1, high as usize - 1);
        let middle = ((right / 2, top / 2), [128, 0, 128, 255]);
        let corners = |colors: [Texel; 4]| {
            let at = [(0, 0), (right, 0), (0, top), (right, top)];
            let mut all: Vec<_> = at.into_iter().zip(colors).collect();
            all.push(middle);
            all
        };
        scene.seek(25);
        scene.shows(timeline, "to the right", &corners([RED, BLUE, RED, BLUE]));
        scene.seek(35);
        scene.shows(timeline, "down", &corners([BLUE, BLUE, RED, RED]));
        // Half way between up and to the right, the other two corners are as far along as the
        // side that leads to them is of both together.
        let part = f64::from(wide) / f64::from(wide + high);
        let along = |t: f64| {
            let blue = (t * 255.0).round() as u8;
            [255 - blue, 0, blue, 255]
        };
        let askew = [RED, along(part), along(1.0 - part), BLUE];
        scene.seek(45);
        scene.shows(timeline, "up to the right", &corners(askew));
    }
}

/// **It is a picture like any other**: cut, faded and shown through a patch.
#[test]
fn a_color_is_cut_and_shown_through_a_patch() {
    let mut scene = Scene::new("clip-color-patch");
    let timeline = scene.timeline;
    let color = Source::Color(Paint {
        color: Ink(GREEN),
        ..Paint::default()
    });
    let mut bar = clip(1, &color, 0, 30);
    bar.knobs.insert(Knob::Top, 0.75);
    bar.knobs.insert(Knob::Opacity, 0.5);
    scene.over(vec![bar]);
    scene.seek(5);
    let half = [0, 128, 0, 128];
    let lower = [((2, 1), half), ((62, 7), half), ((32, 11), CLEAR)];
    scene.shows(timeline, "a bar", &lower);
    let patch = scene.patch(1, (64, 36));
    scene.between(patch, "invert");
    let half = [128, 0, 128, 128];
    let lower = [((2, 1), half), ((62, 7), half), ((32, 11), CLEAR)];
    scene.shows(timeline, "through an Invert", &lower);
}
