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
    scene.app.transport(Transport::Pause);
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
    scene.app.transport(Transport::Pause);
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
    scene.app.transport(Transport::Pause);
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
