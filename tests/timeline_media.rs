// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a timeline's rows are drawn from, and how media gets onto them: the pictures along a
//! file, its loudness, its shape, and files and patches put down by a hand. Every file is made
//! here, and what is in it is known.

mod common;
#[path = "common/media.rs"]
mod media;
#[path = "common/window.rs"]
mod window;

use common::picture_on;
use eframe::egui::{self, DragAndDrop, Key, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use media::RATE;
use std::path::{Path, PathBuf};
use std::time::Duration;
use supersilvia::Command;
use supersilvia::audio::loudness;
use supersilvia::graph::{NodeId, WorkspaceId, WorkspaceKind};
use supersilvia::project::Active;
use supersilvia::timeline::{Clip, RowKind, Shape, Source};
use supersilvia::ui::timeline::CarriedPatch;
use supersilvia::video::clip::{self, Codec, Settings, Transcode};
use supersilvia::video::look::{self, Kind};
use supersilvia::video::png::Image;
use supersilvia::video::strip::{self, Plan};
use window::Window;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "supersilvia-timeline-media-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::create_dir_all(dir.join("cache")).unwrap();
    dir
}

/// The color of second `n` of a clip made here: no two within ten seconds are alike.
fn color(n: usize) -> [u8; 3] {
    [n % 5 * 60, n / 5 % 5 * 60, n % 3 * 110].map(|v| v as u8)
}

/// How a clip made here is written.
struct Making<'a> {
    seconds: f64,
    fps: usize,
    size: (usize, usize),
    /// The encoder and the parser, in GStreamer's words.
    encoder: &'a str,
    sound: bool,
}

const EVERY_FRAME_WHOLE: &str = "jpegenc quality=95";

impl Default for Making<'_> {
    fn default() -> Self {
        Self {
            seconds: 5.0,
            fps: 10,
            size: (160, 90),
            encoder: EVERY_FRAME_WHOLE,
            sound: false,
        }
    }
}

/// A Matroska clip that is [`color`] `n` for the whole of its second `n`, with a tone along it
/// that is silent for its first second and at half from then on, where it has sound.
fn make(path: &Path, how: &Making<'_>) {
    gst::init().unwrap();
    let ((width, height), fps) = (how.size, how.fps);
    let sound = if how.sound {
        "appsrc name=sound format=time \
         caps=audio/x-raw,format=S16LE,rate=48000,channels=1,layout=interleaved ! queue ! mux.audio_0"
    } else {
        ""
    };
    let pipeline = gst::parse::launch(&format!(
        "matroskamux name=mux ! filesink location=\"{}\" \
         appsrc name=src format=time \
         caps=video/x-raw,format=RGB,width={width},height={height},framerate={fps}/1 \
         ! videoconvert ! {} ! queue ! mux.video_0 {sound}",
        path.display(),
        how.encoder
    ))
    .unwrap()
    .downcast::<gst::Pipeline>()
    .unwrap();
    let app_src = |name: &str| {
        let src = pipeline.by_name(name)?;
        src.downcast::<gst_app::AppSrc>().ok()
    };
    let (src, voice) = (app_src("src").unwrap(), app_src("sound"));
    supersilvia::platform::video::one_display(&pipeline);
    pipeline.set_state(gst::State::Playing).unwrap();
    if let Some(voice) = voice {
        let samples = (how.seconds * RATE as f64) as usize;
        let bytes: Vec<u8> = tone(samples).iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut buffer = gst::Buffer::from_mut_slice(bytes);
        buffer.get_mut().unwrap().set_pts(gst::ClockTime::ZERO);
        voice.push_buffer(buffer).unwrap();
        voice.end_of_stream().unwrap();
    }
    let stride = (width * 3).next_multiple_of(4);
    for n in 0..(how.seconds * fps as f64).round() as usize {
        let mut bytes = vec![0; stride * height];
        for row in bytes.chunks_mut(stride) {
            for pixel in row[..width * 3].as_chunks_mut::<3>().0 {
                *pixel = color(n / fps);
            }
        }
        let mut buffer = gst::Buffer::from_mut_slice(bytes);
        let b = buffer.get_mut().unwrap();
        let time = |n: usize| gst::ClockTime::from_nseconds(n as u64 * 1_000_000_000 / fps as u64);
        b.set_pts(time(n));
        b.set_duration(time(1));
        src.push_buffer(buffer).unwrap();
    }
    src.end_of_stream().unwrap();
    media::stopped(&pipeline);
}

/// A second of silence, then a square wave at half.
fn tone(samples: usize) -> Vec<i16> {
    let at = |i: usize| match (i < RATE, i / 100 % 2) {
        (true, _) => 0,
        (false, 0) => 16_384,
        (false, _) => -16_384,
    };
    (0..samples).map(at).collect()
}

/// A sound of [`tone`].
fn wav(path: &Path, seconds: f64) {
    let samples = tone((seconds * RATE as f64) as usize);
    media::wav(path, samples.into_iter().map(|sample| [sample; 2]));
}

/// The color in the middle of picture `n`.
fn tile((plan, image): &(Plan, Image), n: u32) -> [u8; 3] {
    let x = n % plan.grid.0 * plan.tile.0 + plan.tile.0 / 2;
    let y = n / plan.grid.0 * plan.tile.1 + plan.tile.1 / 2;
    let i = ((y * image.width + x) * 4) as usize;
    [image.rgba[i], image.rgba[i + 1], image.rgba[i + 2]]
}

fn alike(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < 20)
}

fn shape_of(path: &Path, kind: Kind) -> Shape {
    look::shape(path, kind).unwrap().unwrap()
}

/// The strip of a clip made here, from `copy` where there is one.
fn strip_of(root: &Path, source: &Path, copy: Option<&Path>) -> (Plan, Image) {
    let shape = shape_of(source, Kind::Clip);
    strip::at(
        &root.join("cache"),
        source,
        (Kind::Clip, &shape),
        copy,
        &|| false,
    )
    .unwrap()
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = (std::fs::read_dir(dir).unwrap())
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// **Picture `n` of a clip a minute long is what it shows at second `n`**, and what is drawn is one image a
/// second tile reads back without the clip being opened again.
#[test]
fn a_strip_has_a_picture_for_every_second() {
    let root = scratch("strip");
    let source = root.join("assets/colors.mkv");
    let how = Making {
        seconds: 48.5,
        ..Making::default()
    };
    make(&source, &how);
    let strip = strip_of(&root, &source, None);
    let plan = strip.0;
    // 160 by 90 is 113.8 wide at 64 tall, and 2048 holds 17 of those.
    assert_eq!((plan.tile, plan.grid), ((114, 64), (17, 3)));
    assert_eq!((plan.count, plan.every), (49, 1.0));
    for n in 0..49 {
        let (is, was) = (tile(&strip, n), color(n as usize));
        assert!(alike(is, was), "picture {n} is {is:?} and not {was:?}");
    }

    let kept = clip::strip_path(&root.join("cache"), &source).unwrap();
    assert!(kept.is_file());
    // The same length and size, and nothing that could be decoded: what is kept is read.
    let shape = shape_of(&source, Kind::Clip);
    let bytes = vec![0; std::fs::metadata(&source).unwrap().len() as usize];
    std::fs::write(&source, bytes).unwrap();
    let cache = root.join("cache");
    let again = strip::at(&cache, &source, (Kind::Clip, &shape), None, &|| false);
    assert_eq!(again.unwrap(), strip);

    // Another shape is another plan, and the image kept is not one for it.
    let longer = Shape {
        seconds: Some(70.0),
        ..shape
    };
    let refused = strip::at(&cache, &source, (Kind::Clip, &longer), None, &|| false);
    assert!(refused.is_err(), "it was made again, and cannot be");
    std::fs::remove_dir_all(&root).ok();
}

/// A file whose keyframes are far apart is played through, and its converted copy, which is all
/// keyframes, is sought: both have the same pictures.
#[test]
fn a_strip_is_the_same_from_the_file_and_from_its_copy() {
    let Some(codec) = Codec::probe() else {
        eprintln!("no hardware codec pair here; skipping");
        return;
    };
    let root = scratch("copy");
    let source = root.join("assets/colors.mkv");
    let all_keyframes = codec.encode_chain();
    let how = Making {
        seconds: 12.0,
        size: (640, 360),
        encoder: &all_keyframes,
        ..Making::default()
    };
    make(&source, &how);
    let settings = Settings {
        short_side: 1080,
        codec,
    };
    let cache = root.join("cache");
    let copy = clip::cache_path(&cache, &source, settings).unwrap();
    let job = Transcode::start(source.clone(), copy.clone(), settings);
    while job.result().is_none() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    job.result().unwrap().unwrap();
    let from_file = strip_of(&root, &source, None);
    std::fs::remove_file(clip::strip_path(&cache, &source).unwrap()).unwrap();
    let from_copy = strip_of(&root, &source, Some(&copy));
    // Four to a second, which is 48 of them.
    assert_eq!((from_file.0.count, from_file.0.every), (48, 0.25));
    for n in 0..48 {
        let was = color(n as usize / 4);
        for (what, strip) in [("the file", &from_file), ("the copy", &from_copy)] {
            let is = tile(strip, n);
            assert!(
                alike(is, was),
                "picture {n} of {what} is {is:?}, not {was:?}"
            );
        }
    }
    std::fs::remove_dir_all(&root).ok();
}

/// A long file is one modest image, whatever its shape, and a short one has enough pictures to be
/// looked at closely, or all of its own.
#[test]
fn a_plan_is_bounded() {
    let plan = |seconds: f64, size: (u32, u32)| {
        let shape = Shape {
            seconds: Some(seconds),
            size: Some(size),
            ..Shape::default()
        };
        Plan::of(Kind::Clip, &shape).unwrap()
    };
    let film = plan(7200.0, (1920, 1080));
    assert_eq!((film.count, film.every), (300, 24.0));
    assert_eq!(film.grid, (17, 18));
    assert_eq!(film.size(), (17 * 114, 18 * 64));
    // The widest there is: 256 across is eight to a line, and 32 lines of those.
    let wide = plan(7200.0, (4000, 500));
    assert_eq!((wide.tile, wide.count), ((256, 64), 256));
    assert_eq!(wide.size(), (2048, 2048));
    let tall = plan(300.0, (1080, 1920));
    assert_eq!((tall.tile, tall.count, tall.every), ((36, 64), 300, 1.0));
    let short = plan(3.0, (1920, 1080));
    assert_eq!((short.count, short.every), (48, 0.0625));
    // Thirty a second where it does not say, and its own where it does.
    assert_eq!(plan(0.2, (1920, 1080)).count, 6);
    assert_eq!(plan(0.01, (1920, 1080)).count, 1);
    let own = Shape {
        seconds: Some(1.0),
        size: Some((1920, 1080)),
        fps: Some(25.0),
        ..Shape::default()
    };
    let own = Plan::of(Kind::Clip, &own).unwrap();
    assert_eq!((own.count, own.every), (25, 0.04));
    assert_eq!(plan(3.0, (1, 4000)).tile, (16, 64));
    let sound = Shape {
        seconds: Some(9.0),
        sound: true,
        ..Shape::default()
    };
    assert!(Plan::of(Kind::Sound, &sound).is_none());
}

/// **A wave is what is heard**: silent for the second that is, and half up and half down after
/// it, read back from the cache the next time.
#[test]
fn a_wave_is_as_loud_as_the_sound() {
    let root = scratch("wave");
    let cache = root.join("cache");
    let (song, clip_with) = (root.join("assets/tone.wav"), root.join("assets/both.mkv"));
    wav(&song, 3.0);
    make(
        &clip_with,
        &Making {
            seconds: 3.0,
            sound: true,
            ..Making::default()
        },
    );
    for source in [&song, &clip_with] {
        let wave = loudness::at(&cache, source, &|| false).unwrap().unwrap();
        assert!((wave.rate - 100.0).abs() < 1e-9);
        assert_eq!(wave.peaks.len(), 300, "{}", source.display());
        assert_eq!(wave.between(0.0, 0.99), (0.0, 0.0));
        // Half of 127, rounded.
        let half = 64.0 / 127.0;
        assert_eq!(wave.between(1.01, 3.0), (-half, half));
        assert_eq!(wave.between(2.0, 2.01), (-half, half), "at any stretch");

        let kept = clip::wave_path(&cache, source).unwrap();
        std::fs::write(&kept, b"peak\x81\x7f").unwrap();
        let read = loudness::at(&cache, source, &|| false).unwrap().unwrap();
        assert_eq!(read.peaks, [(-127, 127)], "what is kept is what is read");
    }

    let silent = root.join("assets/silent.mkv");
    make(&silent, &Making::default());
    assert!(loudness::at(&cache, &silent, &|| false).unwrap().is_none());
    std::fs::remove_dir_all(&root).ok();
}

/// What each kind of file is, before any of it is played, and why one cannot be read.
#[test]
fn a_shape_is_length_size_rate_and_sound() {
    let root = scratch("shape");
    let both = root.join("both.mkv");
    make(
        &both,
        &Making {
            seconds: 3.0,
            fps: 25,
            sound: true,
            ..Making::default()
        },
    );
    let shape = shape_of(&both, Kind::Clip);
    assert!((shape.seconds.unwrap() - 3.0).abs() < 0.05, "{shape:?}");
    assert_eq!((shape.size, shape.fps), (Some((160, 90)), Some(25.0)));
    assert!(shape.sound);
    let silent = root.join("silent.mkv");
    make(&silent, &Making::default());
    assert!(!shape_of(&silent, Kind::Clip).sound);

    let song = root.join("tone.wav");
    wav(&song, 2.0);
    let shape = shape_of(&song, Kind::Sound);
    assert!((shape.seconds.unwrap() - 2.0).abs() < 0.01, "{shape:?}");
    assert_eq!((shape.size, shape.fps, shape.sound), (None, None, true));

    // Four pictures of a quarter of a second each, red to begin with and then green.
    let moving = root.join("moving.gif");
    let mut gif = image::codecs::gif::GifEncoder::new(std::fs::File::create(&moving).unwrap());
    let quarter = image::Delay::from_numer_denom_ms(250, 1);
    for color in [
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 255, 0, 255],
        [0, 255, 0, 255],
    ] {
        let picture = image::RgbaImage::from_pixel(80, 40, image::Rgba(color));
        let frame = image::Frame::from_parts(picture, 0, 0, quarter);
        gif.encode_frame(frame).unwrap();
    }
    drop(gif);
    let shape = shape_of(&moving, Kind::Picture);
    assert_eq!((shape.size, shape.seconds), (Some((80, 40)), Some(1.0)));
    let film = strip::at(
        &root.join("cache"),
        &moving,
        (Kind::Picture, &shape),
        None,
        &|| false,
    )
    .unwrap();
    assert_eq!((film.0.count, film.0.every), (8, 0.125));
    let seen: Vec<_> = (0..8).map(|n| tile(&film, n)).collect();
    assert!(
        alike(seen[1], [255, 0, 0]) && alike(seen[2], [0, 255, 0]),
        "{seen:?}"
    );

    let still = root.join("still.png");
    image::RgbaImage::from_pixel(300, 100, image::Rgba([0, 0, 255, 255]))
        .save(&still)
        .unwrap();
    let shape = shape_of(&still, Kind::Picture);
    assert_eq!((shape.size, shape.seconds), (Some((300, 100)), None));
    let film = strip::at(
        &root.join("cache"),
        &still,
        (Kind::Picture, &shape),
        None,
        &|| false,
    )
    .unwrap();
    assert_eq!((film.0.count, film.0.tile), (1, (192, 64)));
    assert!(alike(tile(&film, 0), [0, 0, 255]));

    let words = root.join("words.mp4");
    std::fs::write(&words, "not a video at all").unwrap();
    let why = look::shape(&words, Kind::Clip).unwrap().unwrap_err();
    assert!(why.starts_with("words.mp4"), "{why}");
    assert!(look::shape(&root.join("cube.obj"), Kind::Model).is_none());
    std::fs::remove_dir_all(&root).ok();
}

/// What was made for a file goes where the file goes: a new name keeps it, and removing the
/// file removes it.
#[test]
fn a_strip_and_a_wave_follow_their_file() {
    let root = scratch("follow");
    let cache = root.join("cache");
    let source = root.join("assets/both.mkv");
    let how = Making {
        seconds: 2.0,
        sound: true,
        ..Making::default()
    };
    make(&source, &how);
    let strip = strip_of(&root, &source, None);
    let wave = loudness::at(&cache, &source, &|| false).unwrap();
    // The pictures, the soundtrack and how loud it is, with nothing half made beside them.
    assert_eq!(names(&cache).len(), 3, "{:?}", names(&cache));

    let renamed = root.join("assets/second take.mkv");
    std::fs::rename(&source, &renamed).unwrap();
    clip::rekey(&cache, &source, &renamed);
    let kept = [
        clip::strip_path(&cache, &renamed).unwrap(),
        clip::wave_path(&cache, &renamed).unwrap(),
    ];
    assert!(kept.iter().all(|path| path.is_file()));
    assert_eq!(strip_of(&root, &renamed, None), strip);
    assert_eq!(loudness::at(&cache, &renamed, &|| false).unwrap(), wave);
    let entries = clip::cache_entries(&cache, &renamed);
    assert!(
        kept.iter().all(|path| entries.contains(path)),
        "{entries:?}"
    );
    std::fs::remove_dir_all(&root).ok();
}

/// A window on a project of a picture, a sound, a clip and a model, with a patch on its first
/// workspace, a timeline in front and the Main Input's panel open.
struct Bench<'a> {
    w: Window<'a>,
    root: PathBuf,
    /// The patch's Output and its workspace.
    patch: (NodeId, WorkspaceId),
}

impl<'a> std::ops::Deref for Bench<'a> {
    type Target = Window<'a>;

    fn deref(&self) -> &Self::Target {
        &self.w
    }
}

impl std::ops::DerefMut for Bench<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.w
    }
}

impl Bench<'_> {
    fn new(name: &str) -> Self {
        let root = scratch(name);
        let mut h = window::open(vec2(1400.0, 1000.0));
        let app = h.state_mut();
        app.new_project(root.join("project"));
        let first = app.graph().default_workspace();
        let patch = picture_on(app, first);
        let [picture, sound, clip, model] =
            ["logo.png", "loop.wav", "clip.mkv", "cube.obj"].map(|file| root.join(file));
        image::RgbaImage::from_pixel(80, 40, image::Rgba([200, 30, 30, 255]))
            .save(&picture)
            .unwrap();
        wav(&sound, 2.0);
        let how = Making {
            seconds: 2.0,
            fps: 25,
            size: (320, 180),
            sound: true,
            ..Making::default()
        };
        make(&clip, &how);
        std::fs::write(&model, "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
        for file in [picture, sound, clip, model] {
            app.import_asset(&file).unwrap();
        }
        let mut w = Window::new(h);
        w.h.run_steps(2);
        let patch = (patch, first);
        Self { w, root, patch }
    }

    /// A click on this with that held.
    fn add(&mut self, label: &str, held: Modifiers) {
        self.h.get_by_label(label).click_modifiers(held);
        self.h.run_steps(2);
    }

    fn open(&mut self, label: &str) {
        let at = self.at(label);
        self.double_click(at);
    }

    /// What is on the menu of this.
    fn menu(&mut self, label: &str) {
        let at = self.at(label);
        self.click_with(PointerButton::Secondary, at);
    }

    /// Take hold of this and draw it `to`.
    fn take(&mut self, label: &str, to: Pos2) {
        let at = self.at(label);
        self.hold(at, &[at + vec2(12.0, 0.0), to]);
        self.h.step();
    }

    /// The rows from their first frame, this many points to a frame, and nothing for an edge to
    /// catch on.
    fn look(&mut self, scale: f32) {
        let desk = self.desk();
        (desk.first, desk.scale, desk.catching) = (0.0, Some(scale), false);
        self.h.run_steps(2);
    }
}

/// What is on it, from the first.
fn clips<'t>(w: &'t Window<'_>) -> Vec<&'t Clip> {
    let mut clips: Vec<&Clip> = w.timeline().clips().collect();
    clips.sort_by_key(|c| c.start);
    clips
}

impl Drop for Bench<'_> {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).ok();
    }
}

/// **A double click puts a file at the playhead, and so does its menu.** One no row holds opens
/// as it does on a workspace, and has no such menu.
#[test]
fn a_file_of_the_project_is_added_at_the_playhead() {
    let mut w = Bench::new("add-file");
    w.seek(1.0);
    let undo = w.h.state().undo_len();
    w.open("asset card clip.mkv");
    w.until("added", |w| !clips(w).is_empty());
    assert_eq!(w.h.state().undo_len(), undo + 1, "one step");
    // Its picture and its sound, two seconds at its own rate and in its own frame, from the
    // first second, where the playhead is still.
    let timeline = w.timeline();
    assert_eq!((timeline.frame, timeline.fps.rate()), ((320, 180), 25.0));
    let clip = "assets/clip.mkv".to_owned();
    let mut is: Vec<_> = (clips(&w).iter())
        .map(|c| (c.source.clone(), c.start, c.length))
        .collect();
    is.sort_by_key(|(source, ..)| matches!(source, Source::Sound(_)));
    let both = [Source::Video(clip.clone()), Source::Sound(clip)];
    assert_eq!(is, both.map(|source| (source, 25, 50)));

    w.menu("asset card logo.png");
    assert!(w.there("Show its details"));
    w.seek(6.0);
    w.click_on("Add to Timeline 1");
    let logo = Source::Picture("assets/logo.png".to_owned());
    w.until("added", |w| clips(w).iter().any(|c| c.source == logo));
    let still = clips(&w).into_iter().find(|c| c.source == logo).unwrap();
    // Five seconds of 25 frames, from the sixth.
    assert_eq!((still.start, still.length), (150, 125));

    // Where a clip is, the next is after it, and is what the playhead is on.
    w.open("asset card logo.png");
    w.until("added", |w| {
        clips(w).iter().filter(|c| c.source == logo).count() == 2
    });
    assert_eq!(clips(&w).iter().map(|c| c.start).max(), Some(275));
    w.until("gone to", |w| {
        let head = w.h.state().snapshot().heads[&w.node];
        w.timeline().fps.frame(head.at) == 275
    });
    assert_eq!(
        w.timeline()
            .rows
            .iter()
            .filter(|r| !r.clips.is_empty())
            .count(),
        2
    );

    let before = clips(&w).len();
    w.menu("asset card cube.obj");
    assert!(!w.there("Add to Timeline 1"), "no row holds a model");
    w.open("asset card cube.obj");
    assert_eq!(w.h.state().active(), Active::Project);
    assert_eq!(clips(&w).len(), before);
}

/// **Files clicked twice one quickly after the other are all added**, and one clicked three times
/// is added once.
#[test]
fn files_are_added_as_fast_as_they_are_clicked() {
    let mut w = Bench::new("add-fast");
    for file in ["clip.mkv", "logo.png", "clip.mkv"] {
        w.open(&format!("asset card {file}"));
    }
    let at = w.at("asset card clip.mkv");
    for pressed in [true, false] {
        w.button(at, PointerButton::Primary, pressed);
    }
    w.until("added", |w| clips(w).len() >= 5);
    w.h.run_steps(20);
    let mut is = clips(&w);
    is.retain(|c| !matches!(c.source, Source::Sound(_)));
    is.sort_by_key(|c| c.start);
    let is: Vec<_> = is.iter().map(|c| c.source.asset().unwrap()).collect();
    assert_eq!(
        is,
        ["assets/clip.mkv", "assets/logo.png", "assets/clip.mkv"]
    );
}

/// **A file that arrives while a clip is in the hand waits until it is let go of**, and is then
/// there whole, on a row of its own where it needs one, as a step of its own.
#[test]
fn a_file_that_arrives_during_a_drag_is_put_down_after_it() {
    let mut w = Bench::new("add-during");
    w.open("asset card logo.png");
    w.until("added", |w| clips(w).len() == 1);
    // The rows look at all of the first clip once they are drawn with it.
    w.h.run_steps(2);
    w.look(2.0);
    let path = w.root.join("logo two.png");
    image::RgbaImage::from_pixel(40, 40, image::Rgba([30, 30, 200, 255]))
        .save(&path)
        .unwrap();
    let from = w.place("Picture 1", 50);
    let at = |frame: f32| from + vec2(2.0 * (frame - 50.0), 0.0);
    // Over the row, where a clip has a row of its own made for it.
    let row = w.h.get_by_label("Row Picture 1").rect().height();
    w.hold(from, &[at(60.0) - vec2(0.0, row)]);
    w.drop_files([path]);
    w.until("imported", |w| w.there("asset card logo two.png"));
    for i in 0..60 {
        w.point(at(if i % 2 == 0 { 65.0 } else { 60.0 }));
        std::thread::sleep(Duration::from_millis(2));
    }
    w.point(at(70.0));
    w.let_go(at(70.0));
    w.until("put down", |w| clips(w).len() == 2);
    w.h.run_steps(5);
    let places = |w: &Window<'_>| -> Vec<Vec<_>> {
        let rows = w.timeline().rows.iter();
        let rows = rows.filter(|r| r.kind == RowKind::Picture);
        rows.map(|r| r.clips.iter().map(|c| c.start).collect())
            .collect()
    };
    assert_eq!(
        places(&w),
        [vec![60], vec![20]],
        "one row out and the first"
    );
    assert!(w.h.state_mut().undo());
    assert_eq!(places(&w).concat(), [20], "the file");
    assert!(w.h.state_mut().undo());
    assert_eq!(places(&w).concat(), [0], "the drag");
}

/// **The project's patches are beside its files while a timeline is in front**, by workspace, and
/// a timeline is none of them. On a workspace there are the files alone.
#[test]
fn a_patch_is_put_on_a_timeline_from_the_panel() {
    let mut w = Bench::new("add-patch");
    let (patch, first) = w.patch;
    assert!(w.there("asset card logo.png") && !w.there("patch card Workspace 1"));
    w.click_on("show Patches 1");
    assert!(w.there("patch card Workspace 1") && !w.there("asset card logo.png"));
    assert!(!w.there("patch card Timeline 1"), "not on its own rows");

    w.seek(2.0);
    w.open("patch card Workspace 1");
    w.until("added", |w| !clips(w).is_empty());
    // Five seconds, as a still has, from two.
    let clips = clips(&w);
    let is = (&clips[0].source, clips[0].start, clips[0].length);
    assert_eq!(is, (&Source::Output(patch), 60, 150));

    // In the hand it is the patch, and let go of over nothing it is nothing.
    let undo = w.h.state().undo_len();
    let nowhere = w.at("search media");
    w.take("patch card Workspace 1", nowhere);
    let held = DragAndDrop::payload::<CarriedPatch>(&w.h.ctx);
    assert_eq!(held.as_deref(), Some(&CarriedPatch(Source::Output(patch))));
    w.let_go(nowhere);
    assert!(DragAndDrop::payload::<CarriedPatch>(&w.h.ctx).is_none());
    assert_eq!(w.h.state().undo_len(), undo);

    w.menu("patch card Workspace 1");
    w.click_on("Go to its workspace");
    assert_eq!(w.h.state().active_workspace(), Some(first));
    assert!(
        !w.there("show Patches 1"),
        "a workspace has the files alone"
    );
}

/// **A patch that is heard is beside those that are seen**, and goes on a row of sounds: a Sound Out for as
/// long as a still, which takes it off the speakers, and a Tape for as long as it plays.
#[test]
fn a_patch_that_is_heard_is_put_on_a_row_of_sounds() {
    let mut w = Bench::new("heard-patch");
    let on = w.patch.1;
    let app = w.h.state_mut();
    let [out, file] = ["soundout", "tape"].map(|slug| common::add_on(app, slug, on));
    let (node, key, value) = (file, "file", "assets/loop.wav".to_owned());
    app.apply(Command::SetOption { node, key, value }).unwrap();
    app.end_gesture();
    w.h.run_steps(5);
    w.look(0.2);
    w.click_on("show Patches 3");
    let undo = w.h.state().undo_len();
    let to = w.place("Sound 1", 300);
    w.take("patch card Workspace 1, its sound", to);
    w.let_go(to);
    assert_eq!(w.h.state().undo_len(), undo + 1);
    let speakers = |w: &Bench<'_>| {
        let node = w.h.state().graph().get(out).unwrap();
        node.option("speakers").to_owned()
    };
    assert_eq!(speakers(&w), "off");
    let is: Vec<_> = clips(&w)
        .iter()
        .map(|c| (c.source.clone(), c.length))
        .collect();
    assert_eq!(is, [(Source::Heard(out), 150)]);
    let row = w.timeline().rows.iter().find(|r| !r.clips.is_empty());
    assert_eq!(row.unwrap().kind, RowKind::Sound);
    // Its row's dot is said to be without it.
    let dot = w.at("Drag Sound 1 into a patch");
    w.point(dot);
    w.h.run_steps(60);
    let tip = w.h.query_by_label_contains("without its Sound Out clips");
    assert!(tip.is_some());

    w.look(0.2);
    let to = w.place("Sound 1", 1500);
    w.take("patch card loop.wav, its sound", to);
    w.let_go(to);
    let clip = clips(&w)
        .into_iter()
        .find(|c| c.source == Source::Heard(file));
    assert_eq!(clip.map(|c| c.length), Some(60), "two seconds of it");

    assert!(w.h.state_mut().undo() && w.h.state_mut().undo());
    assert_eq!(speakers(&w), "on");
}

/// A project with patches and no files begins on the patches, and stays on what is chosen.
#[test]
fn a_project_of_patches_alone_shows_them() {
    let mut w = Bench::new("patches-alone");
    let bare = w.root.join("bare");
    let app = w.h.state_mut();
    app.new_project(bare);
    let first = app.graph().default_workspace();
    picture_on(app, first);
    app.add_workspace(WorkspaceKind::Timeline);
    w.h.run_steps(5);
    assert!(w.there("patch card Workspace 1"));
    w.click_on("show Files 0");
    assert!(!w.there("patch card Workspace 1"));
}

/// **What is let go of over the rows is a clip there, once**: a patch and a file out of the panel,
/// and a file from outside, each at the frame under the pointer and one step.
#[test]
fn what_is_let_go_of_over_the_rows_is_a_clip_there() {
    let mut w = Bench::new("rows");
    // Five frames to a point, and nothing for an edge to catch on.
    w.look(0.2);

    w.click_on("show Patches 1");
    let undo = w.h.state().undo_len();
    let to = w.place("Picture 1", 1000);
    w.take("patch card Workspace 1", to);
    w.let_go(to);
    let patch = Source::Output(w.patch.0);
    let is: Vec<_> = clips(&w)
        .iter()
        .map(|c| (c.source.clone(), c.start))
        .collect();
    assert_eq!(is, [(patch, 0)], "the first on a timeline begins it");
    assert_eq!(w.h.state().undo_len(), undo + 1);

    // The first clip on a timeline has the rows fit it.
    w.look(0.2);
    w.click_on("show Files 4");
    let to = w.place("Sound 1", 500);
    w.take("asset card loop.wav", to);
    w.let_go(to);
    w.until("put down", |w| clips(w).len() == 2);
    let sound = Source::Sound("assets/loop.wav".to_owned());
    let clip = clips(&w).into_iter().find(|c| c.source == sound).unwrap();
    // Two seconds, which was measured before it was put down.
    assert_eq!((clip.start, clip.length), (500, 60));
    assert_eq!(w.h.state().undo_len(), undo + 2);
    // No row took it and nothing else did: the Main Input plays nothing.
    assert!(w.h.state().project().main_input().is_unset());

    let path = w.root.join("rain.wav");
    wav(&path, 1.0);
    let to = w.place("Sound 1", 1500);
    w.point(to);
    w.drop_files([path]);
    w.until("put down", |w| clips(w).len() == 3);
    let rain = Source::Sound("assets/rain.wav".to_owned());
    let clip = clips(&w).into_iter().find(|c| c.source == rain).unwrap();
    assert_eq!((clip.start, clip.length), (1500, 30));
    assert_eq!(w.h.state().undo_len(), undo + 3);
}

/// **Files that are chosen go on together**, one after another in the order they were chosen in, as
/// one step. A hand on one that is not chosen has that one alone.
#[test]
fn files_chosen_together_go_on_one_after_another() {
    let mut w = Bench::new("several");
    let card = |file: &str| format!("asset card {file}");
    let chosen = |w: &Window<'_>| -> Vec<&str> {
        ["clip.mkv", "cube.obj", "logo.png", "loop.wav"]
            .into_iter()
            .filter(|file| {
                let label = card(file);
                let card = w.h.get_by_label(&label).accesskit_node();
                card.toggled() == Some(egui::accesskit::Toggled::True)
            })
            .collect()
    };
    let more = Modifiers::COMMAND;
    w.click_on(&card("logo.png"));
    w.add(&card("clip.mkv"), more);
    assert_eq!(chosen(&w), ["clip.mkv", "logo.png"]);

    let undo = w.h.state().undo_len();
    let rows = w.h.get_by_label("Rows").rect();
    let to = pos2(rows.center().x, w.at("Row Picture 1").y);
    w.take(&card("clip.mkv"), to);
    w.let_go(to);
    w.until("both", |w| clips(w).len() == 3);
    assert_eq!(w.h.state().undo_len(), undo + 1);
    let mut starts: Vec<_> = (clips(&w).iter())
        .map(|c| (c.start, c.source.asset().unwrap().to_owned()))
        .collect();
    starts.sort();
    starts.dedup();
    let [logo, clip] = ["assets/logo.png", "assets/clip.mkv"].map(str::to_owned);
    // A still is five seconds of the clip's own 25 frames.
    assert_eq!(starts, [(0, logo), (125, clip)]);

    // From the last one clicked alone to this one, whichever is first.
    w.click_on(&card("loop.wav"));
    w.add(&card("cube.obj"), Modifiers::SHIFT);
    assert_eq!(chosen(&w), ["cube.obj", "logo.png", "loop.wav"]);
    w.add(&card("logo.png"), more);
    assert_eq!(chosen(&w), ["cube.obj", "loop.wav"]);
    // What no row holds is not counted.
    w.add(&card("clip.mkv"), more);
    w.menu(&card("clip.mkv"));
    assert!(w.there("Add 2 to Timeline 1"));
    w.press(Key::Escape);
    w.menu(&card("logo.png"));
    assert!(w.there("Add to Timeline 1"));
    assert_eq!(chosen(&w), ["logo.png"], "a menu is for what it is on");
    w.press(Key::Escape);

    w.click_on(&card("loop.wav"));
    w.take(&card("logo.png"), to);
    assert_eq!(chosen(&w), ["logo.png"]);
    w.let_go(to);
    w.until("one more", |w| clips(w).len() == 4);
}

/// Several let go of on a canvas are a node each, and a sound among them is a Tape.
#[test]
fn files_chosen_together_are_a_node_each_on_a_canvas() {
    let mut w = Bench::new("several-nodes");
    w.h.state_mut().add_workspace(WorkspaceKind::Video);
    let on = w.h.state().active_workspace().unwrap();
    w.h.run_steps(3);
    w.click_on("Show Main Input");
    let more = Modifiers::COMMAND;
    w.click_on("asset card clip.mkv");
    for file in ["loop.wav", "logo.png"] {
        w.add(&format!("asset card {file}"), more);
    }
    let to = pos2(600.0, 500.0);
    w.take("asset card logo.png", to);
    w.let_go(to);
    let graph = w.h.state().graph();
    let mut nodes: Vec<_> = (graph.on_workspace(on))
        .map(|(_, node)| (node.pos.x, node.def.slug))
        .collect();
    nodes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let slugs: Vec<_> = nodes.iter().map(|n| n.1).collect();
    // Between the two a new workspace has.
    assert_eq!(slugs[1..3], ["video", "tape"], "{slugs:?}");
    assert_eq!(slugs[4..], ["imagegif"], "{slugs:?}");
}

/// **What is let go of over the picture goes on as a double click has it**: from the playhead, or
/// after the clips there.
#[test]
fn what_is_let_go_of_over_the_picture_is_added_at_the_playhead() {
    let mut w = Bench::new("picture");
    let rows = w.h.get_by_label("Rows").rect();
    let picture = pos2(rows.center().x, rows.min.y * 0.5);
    let undo = w.h.state().undo_len();
    w.take("asset card logo.png", picture);
    assert!(clips(&w).is_empty(), "still in the hand");
    w.let_go(picture);
    w.until("the still", |w| clips(w).len() == 1);
    assert_eq!((clips(&w)[0].start, clips(&w)[0].length), (0, 150));

    w.seek(1.0);
    w.take("asset card clip.mkv", picture);
    w.let_go(picture);
    w.until("the clip and its sound", |w| clips(w).len() == 3);
    let mut both = clips(&w);
    both.retain(|c| c.source.asset() == Some("assets/clip.mkv"));
    let starts: Vec<_> = both.iter().map(|c| c.start).collect();
    assert_eq!(starts, [150, 150]);

    w.click_on("show Patches 1");
    w.take("patch card Workspace 1", picture);
    w.let_go(picture);
    w.until("the patch", |w| clips(w).len() == 4);
    assert_eq!(w.h.state().undo_len(), undo + 3);
}

/// A phone's HEIC let go of over a timeline is not brought in, and what to do is said. What is let go
/// of with it is.
#[test]
fn a_picture_nothing_reads_is_refused_and_the_rest_is_added() {
    let mut w = Bench::new("heic");
    let [heic, png] = ["IMG_2041.HEIC", "logo two.png"].map(|name| w.root.join(name));
    std::fs::write(&heic, b"any").unwrap();
    std::fs::copy(w.root.join("project/assets/logo.png"), &png).unwrap();
    w.drop_files([heic, png]);
    w.until("put down", |w| !clips(w).is_empty());
    assert_eq!(clips(&w).len(), 1);
    let project = w.h.state().project();
    assert!(!project.resolve("assets/IMG_2041.HEIC").exists());
    let said =
        "IMG_2041.HEIC was not added: HEIC pictures can't be read here. Export it as a JPEG.";
    let problems = w.h.state().problems();
    assert!(problems.iter().any(|p| p.text == said), "{problems:?}");
}

/// **A video with no picture in it is the sound it has**, carried over the rows as when it is added.
#[test]
fn a_video_of_sound_alone_is_carried_as_a_sound() {
    let mut w = Bench::new("sound-alone");
    let path = w.root.join("talk.mkv");
    wav(&path, 3.0);
    w.h.state_mut().import_asset(&path).unwrap();
    w.until("listed", |w| w.there("asset card talk.mkv"));
    w.open("asset card talk.mkv");
    w.until("measured and added", |w| !clips(w).is_empty());
    assert!(w.h.state_mut().undo());
    w.h.run_steps(2);
    let to = w.at("Row Picture 1") + vec2(200.0, 0.0);
    w.take("asset card talk.mkv", to);
    w.let_go(to);
    let talk = Source::Sound("assets/talk.mkv".to_owned());
    let is: Vec<_> = clips(&w).iter().map(|c| (&c.source, c.length)).collect();
    assert_eq!(is, [(&talk, 90)]);
}

/// **A file dropped with no place said goes to the playhead**, copied into the project, as one
/// step; while it is held a line says what letting go does.
#[test]
fn a_file_dropped_from_outside_is_a_clip() {
    let mut w = Bench::new("outside");
    let path = w.root.join("take two.mkv");
    let how = Making {
        seconds: 1.0,
        size: (640, 360),
        ..Making::default()
    };
    make(&path, &how);
    let held = egui::HoveredFile {
        path: Some(path.clone()),
        ..Default::default()
    };
    w.h.input_mut().hovered_files = vec![held];
    w.h.run_steps(2);
    assert!(w.there("take two.mkv: add to Timeline 1"));

    let undo = w.h.state().undo_len();
    w.h.input_mut().hovered_files.clear();
    w.drop_files([path]);
    w.until("put down", |w| !clips(w).is_empty());
    assert_eq!(w.h.state().undo_len(), undo + 1, "one step");
    assert_eq!(w.timeline().frame, (640, 360));
    let clip = clips(&w)[0];
    let source = Source::Video("assets/take two.mkv".to_owned());
    assert_eq!((&clip.source, clip.start), (&source, 0));
    assert!(
        w.h.state()
            .project()
            .resolve("assets/take two.mkv")
            .is_file()
    );
    assert_eq!(w.h.state().graph().on_workspace(w.on).count(), 1);
}

/// The panel is the media's while a timeline is in front: the Main Input's own controls are
/// folded there, and unfolding one there leaves the workspaces' as they were.
#[test]
fn the_panel_is_folded_to_the_media_on_a_timeline() {
    let mut w = Bench::new("folds");
    assert!(!w.there("choose Camera") && w.there("search media"));
    let tall = |w: &Window<'_>| -> Rect { w.h.get_by_label("search media").rect() };
    let folded = tall(&w).min.y;
    let on_workspaces = w.h.state().preferences().main_input_folds;
    assert!(!on_workspaces.video);
    w.click_on("Video");
    assert!(w.there("choose Camera") && tall(&w).min.y > folded + 40.0);
    let prefs = w.h.state().preferences();
    assert_eq!(prefs.main_input_folds, on_workspaces);
    assert!(!prefs.timeline_input_folds.video);
    w.click_on("tab Workspace 1");
    w.click_on("Show Main Input");
    assert!(w.there("choose Camera"));
    w.click_on("Video");
    w.click_on("tab Timeline 1");
    assert!(w.there("choose Camera"), "and the other way");
}

/// A MIDI file of two tracks at 100 beats a minute: a bar of two beats' notes, and one of four.
fn song() -> Vec<u8> {
    let track = |notes: &[(u8, u8)]| {
        let mut said = vec![0, 0xff, 0x51, 3, 0x09, 0x27, 0xc0];
        for (key, long) in notes {
            said.extend([0, 0x90, *key, 100, *long, 0x80, *key, 0]);
        }
        said.extend([0, 0xff, 0x2f, 0]);
        let mut chunk = b"MTrk".to_vec();
        chunk.extend((said.len() as u32).to_be_bytes());
        chunk.extend(said);
        chunk
    };
    let mut file = b"MThd\0\0\0\x06\0\x01\0\x02\0\x18".to_vec();
    file.extend(track(&[(60, 48), (67, 48)]));
    file.extend(track(&[(36, 24), (36, 24), (43, 24), (36, 24)]));
    file
}

/// **A MIDI file let go of over a timeline is a row for each of its tracks**, whether over its rows
/// or beside them, in one step, with what it is dropped beside being what it always is.
#[test]
fn a_midi_file_dropped_from_outside_is_rows_of_notes() {
    let mut w = Bench::new("midi");
    let path = w.root.join("two parts.mid");
    std::fs::write(&path, song()).unwrap();
    let rows = |w: &Window<'_>| -> Vec<Vec<(f64, u8)>> {
        let rows = w.h.state().graph().notes_of(w.node);
        let near = |at: f64| (at * 1e3).round() / 1e3;
        let notes = rows.map(|(_, row)| row.notes().iter().map(|n| (near(n.at), n.key)).collect());
        notes.collect()
    };
    let held = egui::HoveredFile {
        path: Some(path.clone()),
        ..Default::default()
    };
    w.h.input_mut().hovered_files = vec![held];
    w.h.run_steps(2);
    assert!(w.there("two parts.mid: add to Timeline 1"));

    let undo = w.h.state().undo_len();
    w.h.input_mut().hovered_files.clear();
    w.drop_files([path.clone()]);
    w.until("put down", |w| !rows(w).is_empty());
    let two = [
        vec![(0.0, 60), (1.2, 67)],
        vec![(0.0, 36), (0.6, 36), (1.2, 43), (1.8, 36)],
    ];
    assert_eq!(rows(&w), two);
    assert_eq!(w.h.state().undo_len(), undo + 1, "one step");
    assert!((w.timeline().grid.tempo - 100.0).abs() < 1e-3);
    assert_eq!(w.timeline().range, Some((0, 72)), "a bar of 2.4 seconds");
    let said = w.h.state().file_status().to_owned();
    assert_eq!(said, "2 rows of notes from two parts.mid");
    assert!(clips(&w).is_empty());
    w.h.state_mut().undo();
    assert!(rows(&w).is_empty());
    assert_eq!(w.timeline().range, None);

    // Over the rows, with a sound beside it and a file that is no song for all its name.
    let over = w.h.get_by_label("Rows").rect().center();
    w.h.hover_at(over);
    w.h.run_steps(2);
    let (tone, broken) = (w.root.join("beside.wav"), w.root.join("broken.mid"));
    wav(&tone, 1.0);
    std::fs::write(&broken, "la la la").unwrap();
    w.drop_files([path, tone, broken]);
    w.until("put down", |w| !clips(w).is_empty());
    assert_eq!(rows(&w), two);
    let source = Source::Sound("assets/beside.wav".to_owned());
    let is: Vec<_> = clips(&w).iter().map(|clip| clip.source.clone()).collect();
    assert_eq!(is, [source]);
    let assets = std::fs::read_dir(w.root.join("project/assets")).unwrap();
    let kept = assets.filter(|f| {
        f.as_ref()
            .unwrap()
            .path()
            .extension()
            .is_some_and(|e| e == "mid")
    });
    assert_eq!(
        kept.count(),
        0,
        "its notes are in the project, and it is not"
    );
}

/// **A MIDI file let go of over a patch adds nothing and says where it goes**, before and after, and
/// what is dropped with it is a node as ever.
#[test]
fn a_midi_file_dropped_on_a_patch_is_told_where_it_goes() {
    let mut w = Bench::new("midi-patch");
    let (path, tone) = (w.root.join("tune.MID"), w.root.join("beside.wav"));
    std::fs::write(&path, song()).unwrap();
    wav(&tone, 1.0);
    w.click_on("tab Workspace 1");
    let nodes = |w: &Window<'_>| w.h.state().graph().iter().count();
    let (before, undo) = (nodes(&w), w.h.state().undo_len());
    let held = egui::HoveredFile {
        path: Some(path.clone()),
        ..Default::default()
    };
    w.h.input_mut().hovered_files = vec![held];
    w.h.run_steps(2);
    assert!(w.there("tune.MID: goes on a timeline or a Piano Roll"));
    w.h.input_mut().hovered_files.clear();
    w.drop_files([path.clone()]);
    w.h.run_steps(3);
    assert_eq!((nodes(&w), w.h.state().undo_len()), (before, undo));
    let said = w.h.state().file_status().to_owned();
    let why =
        "tune.MID was not added: a MIDI file goes on a timeline or a Piano Roll. Drop it there.";
    assert_eq!(said, why);

    w.drop_files([path, tone]);
    w.until("a node", |w| nodes(w) > before);
    let graph = w.h.state().graph();
    let new = graph.iter().max_by_key(|(id, _)| *id).unwrap().1;
    assert_eq!((nodes(&w), new.def.slug), (before + 1, "tape"));
}
