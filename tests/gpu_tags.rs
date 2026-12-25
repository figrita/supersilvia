// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 2: rows and clips of a timeline in a patch, by the whole `App` on the GPU: what their tag
//! is on every frame, and what the film is with the patch's Output as a clip on it.
//!
//! The expected values are worked out by hand. An Output's frame is read bottom row first and
//! premultiplied, and a film's top row first and straight.

#[path = "common/gpu.rs"]
mod gpu;

#[path = "common/media.rs"]
mod media;

mod common;

use common::{add_on, connect};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use supersilvia::app::render::{Format, Outcome, RenderSettings};
use supersilvia::clock::Warmup;
use supersilvia::graph::{ControlValue, NodeId, PortRef, WorkspaceId, WorkspaceKind};
use supersilvia::render::readback;
use supersilvia::timeline::edit::{Change, Edit};
use supersilvia::timeline::tag::Of;
use supersilvia::timeline::words::{Ink, Words};
use supersilvia::timeline::{Clip, ClipId, Fps, Knob, RowId, RowKind, Shot, Source};
use supersilvia::transport::Command as Transport;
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
    gpu: supersilvia::render::Gpu,
    timeline: NodeId,
    root: PathBuf,
}

impl Drop for Scene {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The patch of a clip: its workspace, the clip's tag and the Output.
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
        let gpu = gpu::gpu();
        app.attach_gpu_on(gpu.clone());
        app.new_project(root.clone());
        std::fs::create_dir_all(root.join("assets")).unwrap();
        app.add_workspace(WorkspaceKind::Timeline);
        let tab = app.active_workspace().expect("a new tab shows");
        let (timeline, _) = app.graph().timeline_on(tab).expect("born holding one");
        let mut scene = Self {
            app,
            gpu,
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

    /// A canvas of its own with an Output on it that is as large as the timeline's picture.
    fn canvas(&mut self) -> (WorkspaceId, NodeId) {
        let on = self.app.active_workspace().unwrap();
        self.app.add_workspace(WorkspaceKind::Video);
        let tab = self.app.active_workspace().unwrap();
        let there: Vec<NodeId> = (self.app.graph().on_workspace(tab))
            .map(|(id, _)| id)
            .collect();
        self.app.apply(Command::RemoveNodes(there)).unwrap();
        let output = add_on(&mut self.app, "output", tab);
        let size = Command::SetOption {
            node: output,
            key: "resolution",
            value: "64x36".to_owned(),
        };
        self.app.apply(size).unwrap();
        self.app.open_workspace(on);
        (tab, output)
    }

    /// Treat one clip alone: cable it into a patch, switch it off and lay the patch's Output over it,
    /// which is the clip 100 and its number.
    fn patch(&mut self, id: u32) -> Patch {
        let (tab, output) = self.canvas();
        let (timeline, of) = (self.timeline, Of::clip(ClipId(id)));
        let to = PortRef::new(output, "input");
        self.app.apply(Command::Tag { timeline, of, to }).unwrap();
        let (mut start, mut length) = (0, 0);
        self.set(id, |clip| {
            clip.off = true;
            (start, length) = (clip.start, clip.length);
        });
        self.over(vec![clip(100 + id, &Source::Output(output), start, length)]);
        let clip = self.app.graph().source_of(to).unwrap();
        Patch { tab, clip, output }
    }

    /// Put a node between a patch's clip and its Output.
    fn between(&mut self, patch: Patch, slug: &'static str) -> NodeId {
        let node = add_on(&mut self.app, slug, patch.tab);
        connect(&mut self.app, (patch.clip.node, "frame"), (node, "input"));
        connect(&mut self.app, (node, "output"), (patch.output, "input"));
        node
    }

    /// The row a clip is on.
    fn row_of(&self, clip: u32) -> RowId {
        let node = self.app.graph().get(self.timeline).unwrap();
        node.timeline().unwrap().find(ClipId(clip)).unwrap().0.id
    }

    /// Cable the row a clip is on into a port.
    fn tag_row(&mut self, clip: u32, to: (NodeId, &'static str)) -> PortRef {
        let (timeline, of) = (self.timeline, Of::Row(self.row_of(clip)));
        let to = PortRef::new(to.0, to.1);
        self.app.apply(Command::Tag { timeline, of, to }).unwrap();
        self.app.graph().source_of(to).unwrap()
    }

    /// A patch on a tab of its own of one node that the row of this clip goes into: the tab, the
    /// node and the Output.
    fn of_row(&mut self, clip: u32, slug: &'static str) -> (WorkspaceId, NodeId, NodeId) {
        let (tab, output) = self.canvas();
        let node = add_on(&mut self.app, slug, tab);
        connect(&mut self.app, (node, "output"), (output, "input"));
        self.tag_row(clip, (node, "input"));
        (tab, node, output)
    }

    /// A patch on a tab of its own of one node, and its Output over everything as this clip, whose box
    /// is a window. The layers under the clip's row go into the node.
    fn over_all(&mut self, id: u32, slug: &'static str) -> (WorkspaceId, NodeId, NodeId) {
        let (tab, output) = self.canvas();
        let node = add_on(&mut self.app, slug, tab);
        connect(&mut self.app, (node, "output"), (output, "input"));
        self.over(vec![clip(id, &Source::Output(output), 0, 40)]);
        self.set(id, |clip| clip.window = true);
        self.tag_under(id, PortRef::new(node, "input"));
        (tab, node, output)
    }

    /// Cable the layers under the row of this clip into a port.
    fn tag_under(&mut self, clip: u32, to: PortRef) {
        let (timeline, of) = (self.timeline, Of::Under(self.row_of(clip)));
        self.app.apply(Command::Tag { timeline, of, to }).unwrap();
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
        let seek = Transport::Seek((frame as f64 + 0.5) / 10.0);
        self.app.timeline_transport(self.timeline, seek);
    }

    fn seen(&self, node: NodeId) -> Option<Seen> {
        let (width, _, bytes) = self.app.read_output(node)?;
        Some(Seen {
            width: width as usize,
            texels: bytes.as_chunks::<4>().0.to_vec(),
        })
    }

    /// The picture a clip has on its row, where it is a patch that reads a tag and has one.
    fn pictured(&self, id: u32) -> Option<supersilvia::render::Picture> {
        let published = self.app.ticked().expect("inline").published();
        published.clips.get(&(self.timeline, ClipId(id))).cloned()
    }

    /// Tick until these clips have a picture, each of one color, and hold them to that for some
    /// ticks more. The others have none.
    fn pictures(&mut self, what: &str, clips: &[(u32, Option<Texel>)]) {
        let is = |scene: &Self, (id, want): &(u32, Option<Texel>)| {
            let Some(picture) = scene.pictured(*id) else {
                return want.is_none();
            };
            let halves = readback::read_texture(&scene.gpu, picture.texture.texture());
            let bytes = readback::half_to_rgba8(&halves);
            let mut texels = bytes.as_chunks::<4>().0.iter();
            want.is_some_and(|want| texels.all(|got| close(*got, want)))
        };
        for _ in 0..4 {
            self.until(what, |scene| clips.iter().all(|clip| is(scene, clip)));
        }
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

/// **One clip is treated by its own cable**, switched off with the patch's Output over it: what goes
/// in is the clip where it is on the frame, its placing and its fades done.
#[test]
fn a_clip_that_is_off_goes_into_its_own_patch() {
    let mut scene = Scene::new("clip-invert");
    let still = scene.still("quarters", 64, &quarters());
    scene.over(vec![clip(1, &still, 0, 40)]);
    let timeline = scene.timeline;
    // A quarter's middle, bottom row first.
    let places = [(8, 27), (56, 27), (8, 9), (56, 9)];
    let all = |colors: [Texel; 4]| -> Vec<_> { places.into_iter().zip(colors).collect() };
    scene.seek(10);
    scene.shows(timeline, "bare", &all([RED, GREEN, BLUE, WHITE]));
    let patch = scene.patch(1);
    scene.shows(timeline, "in a bare patch", &all([RED, GREEN, BLUE, WHITE]));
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
    scene.shows(patch.output, "the patch, where it is", &want);

    // Two frames into a fade of eight, by the middle of the frame: five sixteenths.
    scene.set(1, |clip| clip.fade = (8, 0));
    scene.seek(2);
    let faint = |c: Texel| c.map(|v| (f32::from(v) * 0.3125).round() as u8);
    let faded: Vec<_> = inside.into_iter().zip(negative.map(faint)).collect();
    scene.shows(timeline, "fading in", &faded);
    scene.shows(patch.output, "the patch, fading", &faded);
}

/// **A patch of a row put over it is in the picture at once, paused as it is**, so is a number of it
/// turned, and undone it leaves the picture there was, to the byte.
#[test]
fn a_patch_of_a_row_over_it_changes_the_picture() {
    let mut scene = Scene::new("clip-over");
    let still = scene.still("quarters", 64, &quarters());
    scene.over(vec![clip(1, &still, 0, 40)]);
    let timeline = scene.timeline;
    let places = [(8, 27), (56, 27), (8, 9), (56, 9)];
    let all = |colors: [Texel; 4]| -> Vec<_> { places.into_iter().zip(colors).collect() };
    let plain = all([RED, GREEN, BLUE, WHITE]);
    scene
        .app
        .timeline_transport(scene.timeline, Transport::Pause);
    scene.seek(10);
    scene.shows(timeline, "bare", &plain);
    let bare = scene.seen(timeline).unwrap().texels;
    let steps = scene.app.undo_len();

    let (_, contrast, output) = scene.of_row(1, "contrast");
    scene.over(vec![clip(2, &Source::Output(output), 5, 20)]);
    // Half as far from the middle, 0 to a quarter and all to three, and half as far again.
    for (value, none, full) in [(0.5, 64, 191), (0.25, 96, 159)] {
        let set = Command::SetControl {
            node: contrast,
            key: "contrast",
            value: ControlValue::Float(value),
        };
        scene.app.apply(set).unwrap();
        let to = |v: u8| if v == 0 { none } else { full };
        let turned = |[r, g, b, a]: Texel| [to(r), to(g), to(b), a];
        let turned = all([RED, GREEN, BLUE, WHITE].map(turned));
        scene.shows(timeline, "turned", &turned);
    }
    while scene.app.undo_len() > steps {
        scene.app.undo();
    }
    scene.shows(timeline, "undone", &plain);
    assert_eq!(scene.seen(timeline).unwrap().texels, bare);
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
                scene.shot().is_some() && seen.is_some_and(lit)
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

/// Round shapes any picture, a patch's among them, and words not at all: they have no
/// edge of their own.
#[test]
fn every_picture_has_round_corners_but_words() {
    let mut scene = Scene::new("clip-round");
    let timeline = scene.timeline;
    let red = scene.solid("red", RED);
    let green = scene.solid("green", GREEN);
    let round = |mut clip: Clip| {
        clip.set(Knob::Round, 1.0);
        clip
    };
    let (middle, corner, below) = ((32, 18), (1, 1), (32, 1));
    let pill = |color| [(middle, color), (below, color), (corner, CLEAR)];
    scene.over(vec![
        round(clip(1, &red, 0, 10)),
        round(clip(2, &green, 10, 10)),
        clip(3, &red, 20, 10),
    ]);
    for (frame, want) in [(5, pill(RED)), (15, pill(GREEN))] {
        scene.seek(frame);
        scene.shows(timeline, &format!("frame {frame}"), &want);
    }
    let patch = scene.patch(3);
    scene.between(patch, "invert");
    scene.set(103, |clip| clip.set(Knob::Round, 1.0));
    scene.seek(25);
    scene.shows(timeline, "a patch", &pill([0, 255, 255, 255]));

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
    /// The picture at the back.
    fn shot(&self) -> Option<Shot> {
        let synth = self.app.ticked().expect("inline");
        let layers = synth.layers(self.timeline)?;
        Some(layers.layers.first()?.shot.clone())
    }
}

/// **All that read a row have the same picture**, on every frame: of the row alone, and where the
/// Output of one of them is a clip on it, its last frame.
#[test]
fn two_readers_of_a_row_have_the_same_picture() {
    let mut scene = Scene::new("clip-same");
    let red = scene.solid("red", RED);
    let mut faint = clip(1, &red, 0, 10);
    faint.knobs.insert(Knob::Opacity, 0.5);
    scene.over(vec![faint]);
    let [one, other] = [(); 2].map(|()| scene.of_row(1, "invert").2);
    let row = scene.row_of(1);
    let looped = clip(2, &Source::Output(one), 10, 10);
    scene.edit(vec![Change::Put { row, clip: looped }]);
    scene.over(vec![clip(3, &Source::Output(one), 0, 10)]);
    scene.over(vec![clip(4, &Source::Output(other), 0, 20)]);
    scene.seek(5);
    for node in [one, other] {
        scene.shows(node, "the row", &[((32, 18), [0, 128, 128, 128])]);
    }
    for frame in 0..20 {
        scene.seek(frame);
        scene.tick(0.0);
        let [one, other] = [one, other].map(|node| scene.seen(node).unwrap().texels);
        assert!(one == other, "frame {frame}");
        assert!(one[0][3].abs_diff(128) < 2, "frame {frame}: {:?}", one[0]);
    }
}

/// **A presenter on green, cut and crossed on a row that is off, comes through one long clip of the
/// patch that keys it**: of every cut what was filmed and none of the green, over what is behind.
#[test]
fn every_cut_of_a_row_comes_through_one_clip() {
    const GROUND: Texel = [56, 176, 72, 255];
    let mut scene = Scene::new("clip-presenter");
    let blue = scene.solid("blue", BLUE);
    scene.over(vec![clip(1, &blue, 0, 30)]);
    // Each a block of one color from the bottom to the top.
    let take = |name: &str, from: usize, to: usize, color: Texel| {
        let at = |i: usize| (from..to).contains(&(i % 64));
        let texels = (0..64 * 36).map(|i| if at(i) { color } else { GROUND });
        scene.still(name, 64, &texels.collect::<Vec<_>>())
    };
    let cuts = [
        take("left", 8, 24, RED),
        take("right", 40, 56, WHITE),
        take("middle", 24, 40, RED),
    ];
    let [left, right, middle] = &cuts;
    scene.over(vec![
        clip(2, left, 0, 10),
        clip(3, right, 10, 10),
        clip(4, middle, 16, 9),
    ]);
    let (tab, output) = scene.canvas();
    let key = add_on(&mut scene.app, "chromakey", tab);
    connect(&mut scene.app, (key, "color"), (output, "input"));
    scene.tag_row(2, (key, "input"));
    scene.over(vec![clip(5, &Source::Output(output), 0, 30)]);
    let row = scene.row_of(2);
    scene.edit(vec![Change::SetRow {
        id: row,
        name: String::new(),
        off: true,
    }]);

    let film = scene.film("film", 30);
    let same = film == scene.film("again", 30);
    assert!(same, "to the byte");
    let places = [16, 48, 32];
    let mut want = vec![[RED, BLUE, BLUE]; 10];
    want.extend([[BLUE, WHITE, BLUE]; 6]);
    want.extend([[BLUE, BLUE, RED]; 9]);
    want.extend([[BLUE; 3]; 5]);
    for (i, (frame, want)) in film.iter().zip(want).enumerate() {
        let got = places.map(|x| frame[64 * 18 + x]);
        // Where two cuts cross there is some of each.
        if !(16..20).contains(&i) {
            let is = got.iter().zip(want).all(|(got, want)| close(*got, want));
            assert!(is, "frame {i}: {got:?} and not {want:?}");
        }
        for x in [2, 60] {
            assert_eq!(frame[64 * 18 + x], BLUE, "frame {i}: the green at {x}");
        }
    }
}

/// **Two clips of a row that cross are both in its patch**, on every frame of it: the last of one,
/// some of each and the first of the other.
#[test]
fn a_cross_fade_in_a_patch_is_of_both_clips() {
    let mut scene = Scene::new("clip-cross");
    let (red, blue) = (scene.solid("red", RED), scene.solid("blue", BLUE));
    scene.over(vec![clip(1, &red, 0, 12), clip(2, &blue, 8, 12)]);
    let bare = scene.film("bare", 20);
    let (tab, invert, output) = scene.of_row(1, "invert");
    // A blur, which reads the row from many places, is of one color what that is.
    let blur = add_on(&mut scene.app, "blur", tab);
    scene.tag_row(1, (blur, "input"));
    connect(&mut scene.app, (blur, "output"), (invert, "input"));
    scene.over(vec![clip(3, &Source::Output(output), 0, 20)]);
    let through = scene.film("through", 20);
    assert!(through == scene.film("again", 20), "to the byte");
    // And as it is looked at.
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
            assert!(!off, "frame {i}: {:?} and not {want:?}", got[at]);
        }
        let has = |channel: usize| was.iter().any(|texel| texel[channel] > 20);
        both += usize::from(has(0) && has(2));
    }
    assert!(both >= 3, "{both} frames of both");
}

/// **A patch that is looked at is of its clip where that is on the frame, and of nothing where it is
/// not.**
#[test]
fn off_its_clip_a_patch_is_of_nothing() {
    let mut scene = Scene::new("clip-off");
    let four = scene.gif();
    scene.over(vec![clip(1, &four, 10, 4)]);
    let patch = scene.patch(1);
    scene.show(patch.tab);
    let middle = |color| [((32, 18), color)];
    for (frame, want) in [
        (0, CLEAR),
        (11, FOUR[1]),
        (13, FOUR[3]),
        (40, CLEAR),
        (12, FOUR[2]),
    ] {
        scene.seek(frame);
        scene.shows(patch.output, &format!("frame {frame}"), &middle(want));
    }
    scene.edit(vec![Change::Take(ClipId(1))]);
    scene.shows(patch.output, "with no clip", &middle(CLEAR));
}

/// **A clip and the row beneath it in one patch**: half of each. The timeline is not drawn for it.
#[test]
fn a_patch_may_have_its_clip_and_what_is_beneath_it() {
    let mut scene = Scene::new("clip-both");
    let ground = scene.still("quarters", 64, &quarters());
    let blue = scene.solid("blue", BLUE);
    scene.over(vec![clip(1, &ground, 0, 40)]);
    scene.over(vec![clip(2, &blue, 0, 20)]);
    let patch = scene.patch(2);
    let mix = add_on(&mut scene.app, "mix", patch.tab);
    scene.tag_row(1, (mix, "a"));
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
    scene.show(patch.tab);
    scene.shows(patch.output, "in the patch", &half);
    assert!(!scene.app.synth_drawing().contains(&timeline));
    scene.seek(30);
    let ground = [((8, 27), [128, 0, 0, 128]), ((56, 9), [128, 128, 128, 128])];
    scene.shows(patch.output, "past the clip", &ground);
}

/// **A film of a clip in a patch that remembers is the same film twice**, each frame of it
/// half that frame of the clip and half the one before. It has nothing to remember for the three the
/// clip is not on yet.
#[test]
fn a_film_of_a_patch_that_remembers_is_the_same_twice() {
    let mut scene = Scene::new("clip-film");
    let four = scene.gif();
    scene.over(vec![clip(1, &four, 3, 4)]);
    let patch = scene.patch(1);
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
        let of = if (3..7).contains(&i) {
            FOUR[i - 3]
        } else {
            CLEAR
        };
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

/// **A patch that is a clip on the row it reads is a loop**, and has its own last picture there: half
/// of that and half red, frame after frame, the same film twice. It stands while the playhead does.
#[test]
fn a_patch_on_the_row_it_reads_has_its_last_picture() {
    let mut scene = Scene::new("clip-loop");
    let red = scene.solid("red", RED);
    scene.over(vec![clip(9, &red, 100, 10)]);
    let (tab, mix, output) = scene.of_row(9, "invert");
    let blend = add_on(&mut scene.app, "mix", tab);
    let color = add_on(&mut scene.app, "color", tab);
    let set = Command::SetControl {
        node: color,
        key: "color",
        value: ControlValue::Color([1.0, 0.0, 0.0, 1.0]),
    };
    scene.app.apply(set).unwrap();
    scene.app.apply(Command::RemoveNodes(vec![mix])).unwrap();
    connect(&mut scene.app, (color, "output"), (blend, "a"));
    scene.tag_row(9, (blend, "b"));
    connect(&mut scene.app, (blend, "output"), (output, "input"));
    let row = scene.row_of(9);
    let looped = clip(1, &Source::Output(output), 0, 8);
    scene.edit(vec![Change::Put { row, clip: looped }]);

    let once = scene.film("once", 6);
    assert!(once == scene.film("twice", 6), "to the byte");
    let mut trail = 0.0;
    for (i, frame) in once.iter().enumerate() {
        trail = 0.5 * trail + 127.5;
        let got = frame[64 * 18 + 32];
        let off = got[3].abs_diff(trail as u8) > 2 || got[0] < 253 || got[1] > 1;
        assert!(!off, "frame {i}: {got:?} and not {trail}");
    }
    scene
        .app
        .timeline_transport(scene.timeline, Transport::Pause);
    scene.seek(3);
    scene.until("drawn", |scene| scene.seen(output).is_some());
    let still = |scene: &Scene| scene.seen(output).unwrap().texels;
    let was = still(&scene);
    for _ in 0..5 {
        scene.tick(0.0);
    }
    assert!(still(&scene) == was, "it stands");
}

/// **A clip that is a patch of a row has its own picture on its row**: as it is while the playhead is
/// on it, as it last was from then on, and none before. Two clips of one patch have one each, and one
/// that is taken off lets go of its own.
#[test]
fn a_clip_of_a_patch_keeps_the_last_picture_it_had() {
    let mut scene = Scene::new("clip-kept");
    let (red, blue) = (scene.solid("red", RED), scene.solid("blue", BLUE));
    scene.over(vec![clip(1, &red, 0, 10), clip(2, &blue, 10, 30)]);
    let timeline = scene.timeline;
    scene
        .app
        .timeline_transport(scene.timeline, Transport::Pause);
    scene.seek(35);
    let (tab, _, output) = scene.of_row(1, "invert");
    let source = Source::Output(output);
    scene.over(vec![clip(49, &source, 0, 10), clip(50, &source, 10, 10)]);
    let (cyan, yellow) = ([0, 255, 255, 255], [255, 255, 0, 255]);
    scene.shows(timeline, "neither", &[((32, 18), BLUE)]);
    scene.pictures("neither yet", &[(49, None), (50, None)]);

    scene.seek(5);
    scene.pictures("on one", &[(49, Some(cyan)), (50, None)]);
    scene.seek(15);
    let both = [(49, Some(cyan)), (50, Some(yellow))];
    scene.pictures("on the other", &both);
    scene.seek(35);
    scene.pictures("on neither", &both);
    // The same textures, tick after tick: nothing is drawn for them.
    let textures = |scene: &Scene| [49, 50].map(|id| scene.pictured(id).unwrap().texture);
    let before = textures(&scene);
    for _ in 0..10 {
        scene.tick(0.0);
    }
    assert_eq!(before, textures(&scene));

    // Its patch, looked at by itself, is of no clip.
    scene.show(tab);
    scene.pictures("its patch in front", &both);
    scene.film("film", 25);
    scene.pictures("after a film", &both);

    scene.app.end_gesture();
    scene.edit(vec![Change::Take(ClipId(49))]);
    scene.pictures("taken off", &[(49, None), (50, Some(yellow))]);
    assert!(scene.app.undo());
    let held = scene.app.graph().get(timeline).unwrap().timeline().unwrap();
    assert!(held.clip(ClipId(49)).is_some());
    scene.pictures("put back", &[(49, None), (50, Some(yellow))]);
}

/// **A film of a patch by itself plays its timeline from the start with it**, wherever that was
/// left, and has what is on the frame. The timeline is where it was afterwards.
#[test]
fn a_film_of_the_patch_plays_its_timeline_with_it() {
    let mut scene = Scene::new("clip-patch-film");
    let (four, blue) = (scene.gif(), scene.solid("blue", BLUE));
    scene.over(vec![clip(2, &blue, 0, 20)]);
    scene.over(vec![clip(1, &four, 3, 4)]);
    let patch = scene.patch(1);
    let first = scene.app.graph().default_workspace();
    scene.show(patch.tab);
    scene.seek(5);
    scene.shows(patch.output, "before", &[((32, 18), FOUR[2])]);
    scene.show(first);
    scene.tick(0.0);
    let film = scene.film_of(patch.output, "clip", 9);
    for (i, frame) in film.iter().enumerate() {
        let want = if (3..7).contains(&i) {
            FOUR[i - 3]
        } else {
            CLEAR
        };
        assert!(close(frame[64 * 18 + 32], want), "frame {i}");
    }
    scene.show(patch.tab);
    scene.shows(patch.output, "after", &[((32, 18), FOUR[2])]);
}

/// **What measures a clip measures it as it is on that frame**: a patch of the mean color of its
/// clip, whose reading is back a frame or two later as every reading is. And a thumbnail in the
/// patch is of the frame the playhead is on.
#[test]
fn a_clip_is_measured_and_thumbnailed_as_it_is_this_frame() {
    let mut scene = Scene::new("clip-measured");
    let four = scene.gif();
    scene.over(vec![clip(1, &four, 0, 4)]);
    let patch = scene.patch(1);
    let tap = add_on(&mut scene.app, "tap", patch.tab);
    connect(&mut scene.app, (patch.clip.node, "frame"), (tap, "input"));
    connect(&mut scene.app, (tap, "color"), (patch.output, "input"));
    let film = scene.film("measured", 4);
    for (i, frame) in film.iter().enumerate().skip(2) {
        let got = frame[64 * 18 + 32];
        let is_of = |frame: usize| close(got, FOUR[frame]);
        assert!(is_of(i - 1) || is_of(i - 2), "frame {i} is of {got:?}");
    }

    let invert = add_on(&mut scene.app, "invert", patch.tab);
    connect(
        &mut scene.app,
        (patch.clip.node, "frame"),
        (invert, "input"),
    );
    let port = PortRef::new(invert, "output");
    scene.show(patch.tab);
    let negative = |[r, g, b, a]: Texel| [255 - r, 255 - g, 255 - b, a];
    for (frame, want) in [(2, negative(FOUR[2])), (0, negative(FOUR[0])), (30, CLEAR)] {
        scene.seek(frame);
        scene.until(&format!("the thumbnail at {frame}"), |scene| {
            let thumbs = &scene.app.snapshot().thumbs;
            thumbs.get(&port).is_some_and(|thumb| {
                let mut cells = thumb.words.iter().map(|word| word.to_le_bytes());
                cells.all(|cell| close(cell, want))
            })
        });
    }
}

/// **How loud a sound is on a frame is in that frame**: a mix by a row of sounds, half of it where
/// the sound is half as loud, the same film twice and the same picture looked at.
#[test]
fn a_film_by_the_sound_is_the_same_twice() {
    let mut scene = Scene::new("clip-loud");
    let half = |i: usize| [if i.is_multiple_of(2) { 16384 } else { -16384 }; 2];
    let file = "assets/half.wav".to_owned();
    media::wav(&scene.root.join(&file), (0..media::RATE).map(half));
    let (red, blue) = (scene.solid("red", RED), scene.solid("blue", BLUE));
    scene.over(vec![clip(3, &blue, 0, 10)]);
    scene.over(vec![clip(1, &red, 0, 10)]);
    let held = scene
        .app
        .graph()
        .get(scene.timeline)
        .unwrap()
        .timeline()
        .unwrap();
    let row = held
        .rows
        .iter()
        .find(|r| r.kind == RowKind::Sound)
        .unwrap()
        .id;
    let sound = clip(2, &Source::Sound(file), 4, 4);
    scene.edit(vec![Change::Put { row, clip: sound }]);
    let patch = scene.patch(1);
    let mix = add_on(&mut scene.app, "mix", patch.tab);
    connect(&mut scene.app, (patch.clip.node, "frame"), (mix, "a"));
    scene.tag_row(3, (mix, "b"));
    connect(&mut scene.app, (mix, "output"), (patch.output, "input"));
    let (timeline, to) = (scene.timeline, PortRef::new(mix, "amount"));
    let of = Of::Row(row);
    scene.app.apply(Command::Tag { timeline, of, to }).unwrap();

    let once = scene.film("once", 10);
    assert!(once == scene.film("twice", 10), "to the byte");
    let middle: Vec<Texel> = once.iter().map(|frame| frame[64 * 18 + 32]).collect();
    let half = [128, 0, 128, 255];
    // A frame is its middle, and what is before that is of the frame before too.
    for (i, want) in [(0, RED), (3, RED), (5, half), (7, half), (9, RED)] {
        assert!(close(middle[i], want), "frame {i} of {middle:?}");
    }
    scene.seek(5);
    scene.shows(timeline, "looked at", &[((32, 18), half)]);
}

fn negative([r, g, b, a]: Texel) -> Texel {
    [255 - r, 255 - g, 255 - b, a]
}

/// The box of a clip on [`quarters`], in pixels from the frame's middle, up more.
struct Area {
    middle: (f32, f32),
    half: (f32, f32),
    turn: f32,
}

impl Area {
    /// How far inside its edge a pixel is, and less than nothing where it is outside.
    fn inside(&self, x: usize, y: usize) -> f32 {
        let (sin, cos) = (self.turn * std::f32::consts::TAU).sin_cos();
        let (x, y) = (
            x as f32 + 0.5 - 32.0 - self.middle.0,
            y as f32 + 0.5 - 18.0 - self.middle.1,
        );
        let (across, up) = (cos * x + sin * y, cos * y - sin * x);
        (self.half.0 - across.abs()).min(self.half.1 - up.abs())
    }
}

/// [`quarters`], bottom row first, with the negative of it in these boxes. What is within two pixels
/// of an edge, or of another quarter, is a mix and left out.
fn with(boxes: &[Area]) -> Vec<((usize, usize), Texel)> {
    let quarters = quarters();
    let places = (0..36).flat_map(|y| (0..64).map(move |x| (x, y)));
    let clear = |at: usize, of: usize| at.abs_diff(of) >= 2 && (at + 1).abs_diff(of) >= 2;
    let places = places.filter(|(x, y)| clear(*x, 32) && clear(*y, 18));
    places
        .filter(|(x, y)| boxes.iter().all(|b| b.inside(*x, *y).abs() > 2.0))
        .map(|(x, y)| {
            let bare = quarters[(35 - y) * 64 + x];
            let times = boxes.iter().filter(|b| b.inside(x, y) > 0.0).count();
            let color = if times % 2 == 1 { negative(bare) } else { bare };
            ((x, y), color)
        })
        .collect()
}

/// A name, what is set on the box, and where it is then.
type Case<'a> = (&'a str, &'a [(Knob, f32)], &'a [Area]);

/// **A window onto a patch of what is under it moves, scales, turns and is cut, and the film in it stays
/// where it is.** What the patch gives is the same all the while. Paused, as a hand does it.
#[test]
fn a_window_moves_and_the_film_in_it_does_not() {
    let mut scene = Scene::new("under-box");
    let still = scene.still("quarters", 64, &quarters());
    scene.over(vec![clip(1, &still, 0, 40)]);
    let timeline = scene.timeline;
    scene
        .app
        .timeline_transport(scene.timeline, Transport::Pause);
    scene.seek(10);
    scene.shows(timeline, "bare", &with(&[]));
    let (_, _, output) = scene.over_all(2, "invert");
    let at = |middle, half, turn| [Area { middle, half, turn }];
    let whole = at((0.0, 0.0), (99.0, 99.0), 0.0);
    // Half of the frame's height is 18 pixels, and a place is in those.
    let small = at((9.0, -4.5), (16.0, 9.0), 0.0);
    let turned = at((-9.0, 0.0), (24.0, 13.5), 0.1);
    // A quarter off the left and half off the top.
    let cut = at((8.0, -9.0), (24.0, 9.0), 0.0);
    let boxes: [Case<'_>; 4] = [
        ("all of the frame", &[], &whole),
        (
            "smaller and moved",
            &[(Knob::Scale, 0.5), (Knob::X, 0.5), (Knob::Y, -0.25)],
            &small,
        ),
        (
            "turned",
            &[(Knob::Scale, 0.75), (Knob::X, -0.5), (Knob::Turn, 0.1)],
            &turned,
        ),
        ("cut", &[(Knob::Left, 0.25), (Knob::Top, 0.5)], &cut),
    ];
    for (what, knobs, area) in boxes {
        scene.set(2, |clip| clip.knobs = knobs.iter().copied().collect());
        scene.shows(timeline, what, &with(area));
        scene.shows(output, "the patch", &with(&whole));
    }
    // Any other box takes the picture with it.
    scene.set(2, |clip| {
        clip.window = false;
        clip.knobs = [(Knob::Scale, 0.5), (Knob::X, 0.5)].into();
    });
    // Its middle is at 41, and what is left of that is the film's left.
    let moved = [((36, 22), negative(RED)), ((50, 12), negative(WHITE))];
    scene.shows(timeline, "no window", &moved);
}

/// **Laid over a film, a patch of the layers under changes nothing until something is put into it**, wherever
/// its box is, also where an Output would be made at another shape than the film's.
#[test]
fn a_patch_laid_over_a_film_is_the_film() {
    let mut scene = Scene::new("laid-over");
    let still = scene.still("quarters", 64, &quarters());
    scene.over(vec![clip(1, &still, 0, 40)]);
    let timeline = scene.timeline;
    scene.app.timeline_transport(timeline, Transport::Pause);
    scene.seek(10);
    let film = scene.app.active_workspace().unwrap();
    scene.app.cover(timeline, None, 0);
    let output = scene.app.graph().tags_of(timeline).next().unwrap().0;
    let output = PortRef::new(output, "frame");
    let output = scene.app.graph().targets_of(output).next().unwrap().node;
    scene.shows(output, "the patch", &with(&[]));
    scene.show(film);
    scene.shows(timeline, "laid over", &with(&[]));
    let id = scene.app.desk_mut(timeline).selected.first().unwrap().0;
    scene.set(id, |clip| {
        clip.knobs = [(Knob::Scale, 0.5), (Knob::X, 0.5), (Knob::Turn, 0.1)].into();
    });
    scene.shows(timeline, "in a box", &with(&[]));
    // A node in it is seen in the box and nowhere else.
    let patch = scene.app.graph().patch_of(output).unwrap();
    let node = add_on(&mut scene.app, "invert", patch);
    scene.set(id, |clip| {
        clip.knobs = [(Knob::Scale, 0.5), (Knob::X, 0.5), (Knob::Y, -0.25)].into();
    });
    let under = scene.app.graph().source_of(PortRef::new(output, "input"));
    connect(
        &mut scene.app,
        (under.unwrap().node, "frame"),
        (node, "input"),
    );
    connect(&mut scene.app, (node, "output"), (output, "input"));
    let small = [Area {
        middle: (9.0, -4.5),
        half: (16.0, 9.0),
        turn: 0.0,
    }];
    scene.shows(timeline, "inverted in its box", &with(&small));
}

/// **A patch over another has what that one makes**, in its own box and no other, and neither is a loop.
/// What it is given is of a row, so the box that is off changes nothing for it.
#[test]
fn the_layers_under_a_row_have_the_patches_there() {
    let mut scene = Scene::new("under-stack");
    let still = scene.still("quarters", 64, &quarters());
    scene.over(vec![clip(1, &still, 0, 40)]);
    let timeline = scene.timeline;
    scene
        .app
        .timeline_transport(scene.timeline, Transport::Pause);
    scene.seek(10);
    let mut own = scene.timeline;
    for (id, x) in [(2, -0.5), (3, 0.5)] {
        (_, _, own) = scene.over_all(id, "invert");
        scene.set(id, |clip| {
            clip.knobs.insert(Knob::Scale, 0.75);
            clip.knobs.insert(Knob::X, x);
        });
    }
    let at = |x| Area {
        middle: (x, 0.0),
        half: (24.0, 13.5),
        turn: 0.0,
    };
    let whole = Area {
        half: (99.0, 99.0),
        ..at(0.0)
    };
    // Where both are the picture is what it was.
    scene.shows(timeline, "two boxes", &with(&[at(-9.0), at(9.0)]));
    let taps = |scene: &Scene| scene.app.graph().tags_of(timeline).count();
    assert_eq!(taps(&scene), 2);
    let made = with(&[at(-9.0), whole]);
    scene.shows(own, "what the one on top makes", &made);
    scene.set(3, |clip| clip.off = true);
    scene.shows(timeline, "one of them off", &with(&[at(-9.0)]));
    scene.shows(own, "it makes the same", &made);
}

/// **One patch is seen through as many windows as it has clips**, all on one frame, each with the part of
/// the film that it is over.
#[test]
fn one_patch_is_seen_through_two_windows() {
    let mut scene = Scene::new("under-twice");
    let still = scene.still("quarters", 64, &quarters());
    scene.over(vec![clip(1, &still, 0, 40)]);
    let timeline = scene.timeline;
    scene
        .app
        .timeline_transport(scene.timeline, Transport::Pause);
    scene.seek(10);
    let (_, _, output) = scene.over_all(2, "invert");
    scene.over(vec![clip(3, &Source::Output(output), 0, 40)]);
    for (id, x) in [(2, -1.0), (3, 1.0)] {
        scene.set(id, |clip| {
            clip.window = true;
            clip.knobs.insert(Knob::Scale, 0.4);
            clip.knobs.insert(Knob::X, x);
        });
    }
    let at = |x| Area {
        middle: (x, 0.0),
        half: (12.8, 7.2),
        turn: 0.0,
    };
    scene.shows(timeline, "both", &with(&[at(-18.0), at(18.0)]));
}

/// **A window that hangs over the frame's edge has the film to its last pixel**: a blur there is as strong
/// as in the middle, and lets nothing of what is under it through.
#[test]
fn a_window_over_the_frames_edge_is_whole() {
    let mut scene = Scene::new("under-edge");
    let red = scene.solid("red", RED);
    scene.over(vec![clip(1, &red, 0, 40)]);
    let timeline = scene.timeline;
    scene
        .app
        .timeline_transport(scene.timeline, Transport::Pause);
    scene.seek(10);
    let (tab, blur, output) = scene.over_all(2, "blur");
    let invert = add_on(&mut scene.app, "invert", tab);
    connect(&mut scene.app, (blur, "output"), (invert, "input"));
    connect(&mut scene.app, (invert, "output"), (output, "input"));
    let cyan = negative(RED);
    for (x, y, turn) in [(-1.5, 0.75, 0.0), (1.6, -0.9, 0.07), (0.0, 1.0, -0.2)] {
        scene.set(2, |clip| {
            clip.knobs.insert(Knob::X, x);
            clip.knobs.insert(Knob::Y, y);
            clip.knobs.insert(Knob::Turn, turn);
        });
        let area = Area {
            middle: (x * 18.0, y * 18.0),
            half: (32.0, 18.0),
            turn,
        };
        let places = (0..36).flat_map(|y| (0..64).map(move |x| (x, y)));
        let places = places.filter(|(x, y)| area.inside(*x, *y).abs() > 2.0);
        let want: Vec<_> = places
            .map(|(x, y)| ((x, y), if area.inside(x, y) > 0.0 { cyan } else { RED }))
            .collect();
        scene.shows(timeline, "over the edge", &want);
    }
}

/// **All of a timeline goes into a patch as its film**, with what is off left out of it, wherever the
/// timeline is, and the patch is a clip of another one: a film of that has it from its first frame.
#[test]
fn all_of_a_timeline_goes_into_a_patch_of_another() {
    let mut scene = Scene::new("all-of");
    let still = scene.still("quarters", 64, &quarters());
    let gif = scene.gif();
    let blue = scene.solid("blue", BLUE);
    scene.over(vec![clip(1, &still, 0, 40)]);
    scene.over(vec![clip(2, &gif, 0, 8)]);
    scene.over(vec![clip(3, &blue, 0, 40)]);
    scene.set(2, |clip| clip.set(Knob::Scale, 0.5));
    scene.set(3, |clip| clip.off = true);
    let first = scene.timeline;
    let (tab, output) = scene.canvas();
    let invert = add_on(&mut scene.app, "invert", tab);
    connect(&mut scene.app, (invert, "output"), (output, "input"));
    let to = PortRef::new(invert, "input");
    let (timeline, of) = (first, Of::All);
    scene.app.apply(Command::Tag { timeline, of, to }).unwrap();
    let turned = |[r, g, b, a]: Texel| [255 - r, 255 - g, 255 - b, a];
    let edge = [((4, 31), RED), ((60, 31), GREEN), ((4, 4), BLUE)];
    let edge = edge.map(|(at, color)| (at, turned(color)));
    let middle = (32, 18);
    scene.seek(1);
    for tab in [None, Some(tab)] {
        if let Some(tab) = tab {
            scene.show(tab);
        }
        let mut want = edge.to_vec();
        want.push((middle, turned(FOUR[1])));
        scene.shows(output, "the film, inverted", &want);
    }

    // On a second timeline, half a second in.
    scene.app.add_workspace(WorkspaceKind::Timeline);
    let on = scene.app.active_workspace().unwrap();
    let second = scene.app.graph().timeline_on(on).unwrap().0;
    scene.timeline = second;
    scene.edit(vec![Change::Frame(64, 36), Change::Fps(Fps::whole(10))]);
    scene.over(vec![clip(1, &Source::Output(output), 0, 8)]);
    scene.shows(second, "on another, where the first is", &edge);
    let once = scene.film("once", 8);
    for (i, frame) in once.iter().enumerate() {
        let want = if i < 4 { FOUR[i] } else { FOUR[i - 4] };
        let got = frame[64 * 18 + 32];
        assert!(close(got, turned(want)), "frame {i}: {got:?}");
        assert!(close(frame[64 * 4 + 4], turned(RED)), "frame {i}");
    }
    assert!(once == scene.film("twice", 8), "to the byte");
}

/// **The layers under a row are the same picture wherever they go**: in a patch that is on no timeline, on
/// this one, or on it somewhere else. One at the back has nothing.
#[test]
fn the_layers_under_a_row_do_not_ask_where_they_go() {
    let mut scene = Scene::new("under-free");
    let still = scene.still("quarters", 64, &quarters());
    let blue = scene.solid("blue", BLUE);
    scene.over(vec![clip(1, &still, 0, 40)]);
    scene.over(vec![clip(2, &blue, 0, 40)]);
    scene.over(vec![clip(3, &blue, 80, 40)]);
    scene
        .app
        .timeline_transport(scene.timeline, Transport::Pause);
    scene.seek(10);
    let (tab, output) = scene.canvas();
    scene.tag_under(2, PortRef::new(output, "input"));
    scene.show(tab);
    scene.shows(output, "on no timeline", &with(&[]));
    scene.over(vec![clip(4, &Source::Output(output), 0, 40)]);
    scene.shows(output, "on top", &with(&[]));
    scene.set(4, |clip| {
        clip.start = 60;
        clip.knobs.insert(Knob::Scale, 0.5);
    });
    scene.shows(output, "at another time", &with(&[]));
    scene.tag_under(1, PortRef::new(output, "input"));
    let nothing = [((8, 8), CLEAR), ((50, 30), CLEAR)];
    scene.shows(output, "under the row at the back", &nothing);
}

/// **A film of a patch that remembers, over what moves, is the same twice.**
#[test]
fn a_film_with_layers_under_a_patch_is_the_same_twice() {
    let mut scene = Scene::new("under-film");
    let gif = scene.gif();
    scene.over(vec![clip(1, &gif, 0, 8)]);
    let (_, _, output) = scene.over_all(2, "invert");
    scene.set(2, |clip| {
        (clip.start, clip.length) = (2, 4);
        clip.knobs.insert(Knob::Scale, 0.5);
    });
    let one = scene.film("one", 8);
    let two = scene.film("two", 8);
    assert_eq!(one.len(), two.len());
    let differs = (0..one.len()).find(|&at| one[at] != two[at]);
    assert_eq!(differs, None, "the first frame that differs");
    let middle = |frame: &Vec<Texel>| frame[18 * 64 + 32];
    let corner = |frame: &Vec<Texel>| frame[0];
    for (at, frame) in one.iter().enumerate() {
        let bare = FOUR[at % 4];
        assert!(close(corner(frame), bare), "{at}: {:?}", corner(frame));
        let want = if (2..6).contains(&at) {
            negative(bare)
        } else {
            bare
        };
        assert!(close(middle(frame), want), "{at}: {:?}", middle(frame));
    }
    assert!(scene.app.graph().get(output).is_some());
}
