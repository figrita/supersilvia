// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a timeline's rows are drawn from, and how media gets onto them: the pictures along a
//! file, its loudness, its shape, and files and patches put down by a hand. Every file is made
//! here, and what is in it is known.

mod common;

use common::picture_on;
use eframe::egui::{self, DragAndDrop, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use supersilvia::App;
use supersilvia::audio::loudness;
use supersilvia::graph::{Node, NodeId, WorkspaceId, WorkspaceKind};
use supersilvia::nodes::effects::Chain;
use supersilvia::project::Active;
use supersilvia::timeline::wave::SILENT;
use supersilvia::timeline::{Clip, RowKind, Shape, Source, Timeline};
use supersilvia::transport::Command as Transport;
use supersilvia::ui::timeline::CarriedPatch;
use supersilvia::video::clip::{self, Codec, Settings, Transcode};
use supersilvia::video::look::{self, Kind};
use supersilvia::video::png::Image;
use supersilvia::video::strip::{self, Plan};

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

const RATE: usize = 48_000;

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
    let end = pipeline.bus().unwrap().timed_pop_filtered(
        gst::ClockTime::from_seconds(120),
        &[gst::MessageType::Eos, gst::MessageType::Error],
    );
    pipeline.set_state(gst::State::Null).unwrap();
    let end = end.expect("made in time");
    assert!(!matches!(end.view(), gst::MessageView::Error(_)), "{end:?}");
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

/// A mono WAV of [`tone`].
fn wav(path: &Path, seconds: f64) {
    let samples = tone((seconds * RATE as f64) as usize);
    let data = samples.len() as u32 * 2;
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((36 + data).to_le_bytes());
    bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    bytes.extend((RATE as u32).to_le_bytes());
    bytes.extend((RATE as u32 * 2).to_le_bytes());
    bytes.extend(b"\x02\0\x10\0data");
    bytes.extend(data.to_le_bytes());
    bytes.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    std::fs::write(path, bytes).unwrap();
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
/// looked along, or all of its own.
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
        assert_eq!((wave.levels.len(), wave.level(0.0, 0.99)), (300, SILENT));
        assert_eq!(wave.between(0.0, 0.99), (0.0, 0.0));
        // Half of 127, rounded.
        let half = 64.0 / 127.0;
        assert_eq!(wave.between(1.01, 3.0), (-half, half));
        assert_eq!(wave.between(2.0, 2.01), (-half, half), "at any stretch");

        let kept = clip::wave_path(&cache, source).unwrap();
        std::fs::write(&kept, b"wave\0\0\0\0\x81\x7f\xe2").unwrap();
        let read = loudness::at(&cache, source, &|| false).unwrap().unwrap();
        let one = (&read.peaks[..], &read.levels[..]);
        assert_eq!(
            one,
            (&[(-127, 127)][..], &[-30][..]),
            "what is kept is what is read"
        );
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
struct Window<'a> {
    h: Harness<'a, App>,
    root: PathBuf,
    /// The patch's Output and its workspace, and the timeline and its own.
    patch: (NodeId, WorkspaceId),
    timeline: (NodeId, WorkspaceId),
}

impl Window<'_> {
    fn new(name: &str) -> Self {
        let root = scratch(name);
        let mut h = Harness::builder()
            .with_size(vec2(1400.0, 1000.0))
            .build_eframe(|cc| {
                supersilvia::video::ndi::pretend_missing(true);
                supersilvia::platform::syphon::pretend_unavailable(true);
                App::new(cc, supersilvia::preferences::Store::in_memory())
            });
        h.step();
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
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().unwrap();
        let (node, _) = app.graph().timeline_on(on).unwrap();
        app.end_gesture();
        h.run_steps(2);
        h.run_steps(3);
        Self {
            h,
            root,
            patch: (patch, first),
            timeline: (node, on),
        }
    }

    fn timeline(&self) -> &Timeline {
        let node = self.h.state().graph().get(self.timeline.0).unwrap();
        node.timeline().unwrap()
    }

    fn clips(&self) -> Vec<&Clip> {
        self.timeline().clips().collect()
    }

    /// Draw frames until this is so.
    fn until(&mut self, what: &str, so: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !so(self) {
            assert!(Instant::now() < deadline, "never {what}");
            self.h.step();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn there(&self, label: &str) -> bool {
        self.h.query_by_label(label).is_some()
    }

    fn click(&mut self, label: &str) {
        self.h.get_by_label(label).click();
        self.h.run_steps(2);
    }

    fn click_with(&mut self, label: &str, held: egui::Modifiers) {
        self.h.get_by_label(label).click_modifiers(held);
        self.h.run_steps(2);
    }

    fn at(&self, label: &str) -> Pos2 {
        self.h.get_by_label(label).rect().center()
    }

    fn button(&mut self, at: Pos2, button: egui::PointerButton, pressed: bool) {
        self.h.input_mut().events.push(egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }

    fn point(&mut self, at: Pos2) {
        self.h
            .input_mut()
            .events
            .push(egui::Event::PointerMoved(at));
        self.h.step();
    }

    /// Both clicks in one frame, which are then no time apart.
    fn double_click(&mut self, label: &str) {
        let at = self.at(label);
        self.point(at);
        for pressed in [true, false, true, false] {
            self.button(at, egui::PointerButton::Primary, pressed);
        }
        self.h.run_steps(2);
    }

    /// What is on the menu of this.
    fn menu(&mut self, label: &str) {
        let at = self.at(label);
        self.point(at);
        for pressed in [true, false] {
            self.button(at, egui::PointerButton::Secondary, pressed);
            self.h.step();
        }
        self.h.run_steps(2);
    }

    /// Take hold of this and draw it `to`.
    fn drag(&mut self, label: &str, to: Pos2) {
        let at = self.at(label);
        self.point(at);
        self.button(at, egui::PointerButton::Primary, true);
        self.h.step();
        self.point(at + vec2(12.0, 0.0));
        self.point(to);
        self.h.step();
    }

    /// Put the pointer this share of the way across a card's picture.
    fn along(&mut self, card: &str, share: f32) {
        let card = self.h.get_by_label(card).rect();
        self.point(egui::pos2(
            card.min.x + card.width() * share,
            card.min.y + 20.0,
        ));
        self.h.run_steps(2);
    }

    fn key(&mut self, key: egui::Key) {
        self.h.key_press(key);
        self.h.run_steps(2);
    }

    /// What a card says of the part of it that is marked.
    fn uses(&self, card: &str) -> Option<String> {
        self.h.get_by_label(card).accesskit_node().description()
    }

    /// Which part of its pictures a card shows, where it shows one of them and not its own.
    fn shown(&self, card: &str) -> Option<Rect> {
        fn within(shape: &egui::Shape, card: Rect) -> Option<Rect> {
            match shape {
                egui::Shape::Vec(all) => all.iter().find_map(|shape| within(shape, card)),
                egui::Shape::Rect(rect) if card.contains_rect(rect.rect) => {
                    let uv = rect.brush.as_ref()?.uv;
                    (uv.width() < 0.9).then_some(uv)
                }
                _ => None,
            }
        }
        let card = self.h.get_by_label(card).rect().expand(0.5);
        let shapes = &self.h.output().shapes;
        shapes.iter().find_map(|shape| within(&shape.shape, card))
    }

    fn seek(&mut self, seconds: f64) {
        let (node, to) = (self.timeline.0, Transport::Seek(seconds));
        self.h.state_mut().timeline_transport(node, to);
        self.h.run_steps(3);
    }
}

impl Drop for Window<'_> {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).ok();
    }
}

/// A file let go of over the window, as the window system hands one over.
#[derive(Debug)]
struct DroppedPath(PathBuf);

impl egui::DroppedFile for DroppedPath {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

/// **A double click puts a file at the playhead, and so does its menu.** One no row holds opens
/// as it does on a workspace, and has no such menu.
#[test]
fn a_file_of_the_project_is_added_at_the_playhead() {
    let mut w = Window::new("add-file");
    w.seek(1.0);
    let undo = w.h.state().undo_len();
    w.double_click("asset card clip.mkv");
    w.until("added", |w| !w.clips().is_empty());
    assert_eq!(w.h.state().undo_len(), undo + 1, "one step");
    // Its picture and its sound, two seconds at its own rate and in its own frame, from the
    // first second, where the playhead is still.
    let timeline = w.timeline();
    assert_eq!((timeline.frame, timeline.fps.rate()), ((320, 180), 25.0));
    let clip = "assets/clip.mkv".to_owned();
    let mut is: Vec<_> = (w.clips().iter())
        .map(|c| (c.source.clone(), c.start, c.length))
        .collect();
    is.sort_by_key(|(source, ..)| matches!(source, Source::Sound(_)));
    let both = [Source::Video(clip.clone()), Source::Sound(clip)];
    assert_eq!(is, both.map(|source| (source, 25, 50)));

    w.menu("asset card logo.png");
    assert!(w.there("Show its details"));
    w.seek(6.0);
    w.click("Add to Timeline 1");
    let logo = Source::Picture("assets/logo.png".to_owned());
    w.until("added", |w| w.clips().iter().any(|c| c.source == logo));
    let still = w.clips().into_iter().find(|c| c.source == logo).unwrap();
    // Five seconds of 25 frames, from the sixth.
    assert_eq!((still.start, still.length), (150, 125));

    // Where a clip is, the next is after it, and is what the playhead is on.
    w.double_click("asset card logo.png");
    w.until("added", |w| {
        w.clips().iter().filter(|c| c.source == logo).count() == 2
    });
    assert_eq!(w.clips().iter().map(|c| c.start).max(), Some(275));
    w.until("gone to", |w| {
        let head = w.h.state().snapshot().heads[&w.timeline.0];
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

    let before = w.clips().len();
    w.menu("asset card cube.obj");
    assert!(!w.there("Add to Timeline 1"), "no row holds a model");
    w.double_click("asset card cube.obj");
    assert_eq!(w.h.state().active(), Active::Project);
    assert_eq!(w.clips().len(), before);
}

/// **Files clicked twice one quickly after the other are all added**, and one clicked three times
/// is added once.
#[test]
fn files_are_added_as_fast_as_they_are_clicked() {
    let mut w = Window::new("add-fast");
    for file in ["clip.mkv", "logo.png", "clip.mkv"] {
        w.double_click(&format!("asset card {file}"));
    }
    let at = w.at("asset card clip.mkv");
    for pressed in [true, false] {
        w.button(at, egui::PointerButton::Primary, pressed);
    }
    w.until("added", |w| w.clips().len() >= 5);
    w.h.run_steps(20);
    let mut is = w.clips();
    is.retain(|c| !matches!(c.source, Source::Sound(_)));
    is.sort_by_key(|c| c.start);
    let is: Vec<_> = is.iter().map(|c| c.source.asset().unwrap()).collect();
    assert_eq!(
        is,
        ["assets/clip.mkv", "assets/logo.png", "assets/clip.mkv"]
    );
}

/// **A video's card shows the picture where the pointer is**, once its pictures have been made, and
/// its own again when the pointer has left. One the pointer only crosses has none made.
#[test]
fn a_card_shows_the_picture_under_the_pointer() {
    let mut w = Window::new("skim");
    let card = "asset card clip.mkv";
    w.along(card, 0.75);
    w.until("shown", |w| w.shown(card).is_some());
    // 48 along two seconds and 17 to a line, so half past the first second is picture 36, the
    // third of the third line.
    let near = |a: Pos2, b: (f32, f32)| (a.x - b.0).abs() < 1e-4 && (a.y - b.1).abs() < 1e-4;
    assert!(near(w.shown(card).unwrap().min, (2.0 / 17.0, 2.0 / 3.0)));
    // At the start it is the first.
    w.along(card, 0.0);
    assert!(near(w.shown(card).unwrap().min, (0.0, 0.0)));
    w.along("asset card loop.wav", 0.5);
    assert!(w.shown(card).is_none(), "the pointer has left");
}

/// **A part marked on a card is what goes on the timeline**, by a double click and by the hand,
/// with its sound, and the whole of the file is under it to trim out to. The rows' own marks are
/// where they were.
#[test]
fn a_part_marked_on_a_card_is_what_is_added() {
    let mut w = Window::new("part");
    let card = "asset card clip.mkv";
    w.along(card, 0.5);
    w.until("measured", |w| w.shown(card).is_some());
    let before = w.h.state().undo_len();
    // Half a second in is picture 12 of 50, which begins at 0.48, and a second and a half is
    // picture 37, which ends at 1.52.
    w.along(card, 0.25);
    w.key(egui::Key::I);
    w.along(card, 0.75);
    w.key(egui::Key::O);
    assert_eq!(w.uses(card).as_deref(), Some("Uses 0.48 to 1.52 seconds"));
    assert_eq!(w.timeline().range, None, "the rows' own");
    assert_eq!(w.h.state().undo_len(), before, "nothing to undo");

    w.double_click(card);
    w.until("added", |w| w.clips().len() == 2);
    for clip in w.clips() {
        assert_eq!((clip.start, clip.from, clip.length), (0, 0.48, 26));
    }

    // Out of the hand onto the rows, after what is there.
    let rows = w.h.get_by_label("Rows").rect();
    w.drag(card, rows.right_center() - vec2(40.0, 0.0));
    w.button(
        rows.right_center() - vec2(40.0, 0.0),
        egui::PointerButton::Primary,
        false,
    );
    w.until("dropped", |w| w.clips().len() == 4);
    assert!((w.clips().iter()).all(|clip| (clip.from, clip.length) == (0.48, 26)));

    // All of it again, by the key and by the menu.
    w.along(card, 0.5);
    w.key(egui::Key::X);
    assert_eq!(w.uses(card), None);
    w.key(egui::Key::I);
    assert_eq!(w.uses(card).as_deref(), Some("Uses 1.00 to 2.00 seconds"));
    w.menu(card);
    w.h.get_by_label_contains("Use all of it").click();
    w.h.run_steps(2);
    assert_eq!(w.uses(card), None);

    // A sound has no pictures, and is marked where the pointer is.
    w.along("asset card loop.wav", 0.25);
    w.key(egui::Key::O);
    let said = w.uses("asset card loop.wav");
    assert_eq!(said.as_deref(), Some("Uses 0.00 to 0.50 seconds"));
    // A still is all of itself.
    w.along("asset card logo.png", 0.25);
    w.key(egui::Key::O);
    assert_eq!(w.uses("asset card logo.png"), None);
}

/// A part marked on the panel is marked on the project tab, which is the same file.
#[test]
fn a_part_is_the_same_on_the_project_tab() {
    let mut w = Window::new("part-tab");
    let card = "asset card clip.mkv";
    w.along(card, 0.5);
    w.until("measured", |w| w.shown(card).is_some());
    w.key(egui::Key::I);
    // A model is no clip, so it opens there.
    w.double_click("asset card cube.obj");
    assert_eq!(w.h.state().active(), Active::Project);
    w.h.run_steps(5);
    assert_eq!(w.uses(card).as_deref(), Some("Uses 1.00 to 2.00 seconds"));
    w.along(card, 0.75);
    w.until("shown", |w| w.shown(card).is_some());
    w.key(egui::Key::X);
    assert_eq!(w.uses(card), None);
}

/// Where what comes after an edit goes along, a file is added in between two clips, by a double
/// click at the playhead and by hand from outside.
#[test]
fn a_file_is_added_between_two_while_the_timeline_ripples() {
    let mut w = Window::new("add-between");
    for file in ["clip.mkv", "clip.mkv"] {
        w.double_click(&format!("asset card {file}"));
    }
    w.until("added", |w| w.clips().len() == 4);
    let node = w.timeline.0;
    w.h.state_mut().desk_mut(node).ripple(true);
    w.seek(1.0);
    w.double_click("asset card logo.png");
    w.until("added", |w| w.clips().len() == 5);
    let film = |w: &Window<'_>| -> Vec<_> {
        let mut is = w.clips();
        is.retain(|c| !matches!(c.source, Source::Sound(_)));
        is.sort_by_key(|c| c.start);
        is.iter().map(|c| (c.start, c.length)).collect()
    };
    // After the clip the playhead is in, and the second one after that.
    assert_eq!(film(&w), [(0, 50), (50, 125), (175, 50)]);

    let desk = w.h.state_mut().desk_mut(node);
    (desk.first, desk.scale, desk.catching) = (0.0, Some(2.0), false);
    w.h.run_steps(2);
    let path = w.root.join("logo two.png");
    std::fs::copy(w.root.join("project/assets/logo.png"), &path).unwrap();
    let (row, rows) = ["Row Picture 1", "Rows"]
        .map(|name| w.h.get_by_label(name).rect())
        .into();
    w.point(egui::pos2(rows.min.x + 2.0 * 40.0, row.center().y));
    let dropped = std::sync::Arc::new(DroppedPath(path));
    w.h.input_mut().dropped_files.push(dropped);
    w.until("put down", |w| w.clips().len() == 6);
    assert_eq!(film(&w), [(0, 50), (50, 125), (175, 125), (300, 50)]);
}

/// **A file that arrives while a clip is in the hand waits until it is let go of**, and is then
/// there whole, on a row of its own where it needs one, as a step of its own.
#[test]
fn a_file_that_arrives_during_a_drag_is_put_down_after_it() {
    let mut w = Window::new("add-during");
    w.double_click("asset card logo.png");
    w.until("added", |w| w.clips().len() == 1);
    let desk = w.h.state_mut().desk_mut(w.timeline.0);
    (desk.first, desk.scale, desk.catching) = (0.0, Some(2.0), false);
    w.h.run_steps(2);
    let path = w.root.join("logo two.png");
    image::RgbaImage::from_pixel(40, 40, image::Rgba([30, 30, 200, 255]))
        .save(&path)
        .unwrap();
    let [row, rows] = ["Row Picture 1", "Rows"].map(|name| w.h.get_by_label(name).rect());
    let at = |frame: f32| egui::pos2(rows.min.x + 2.0 * frame, row.center().y);
    w.point(at(50.0));
    w.button(at(50.0), egui::PointerButton::Primary, true);
    w.h.step();
    // Over the row, where a clip has a row of its own made for it.
    w.point(at(60.0) - vec2(0.0, row.height()));
    let dropped = std::sync::Arc::new(DroppedPath(path));
    w.h.input_mut().dropped_files.push(dropped);
    w.until("imported", |w| w.there("asset card logo two.png"));
    for i in 0..60 {
        w.point(at(if i % 2 == 0 { 65.0 } else { 60.0 }));
        std::thread::sleep(Duration::from_millis(2));
    }
    w.point(at(70.0));
    w.button(at(70.0), egui::PointerButton::Primary, false);
    w.h.step();
    w.until("put down", |w| w.clips().len() == 2);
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
    let mut w = Window::new("add-patch");
    let (patch, first) = w.patch;
    assert!(w.there("asset card logo.png") && !w.there("patch card Workspace 1"));
    w.click("show Patches 1");
    assert!(w.there("patch card Workspace 1") && !w.there("asset card logo.png"));
    assert!(!w.there("patch card Timeline 1"), "not on its own rows");

    w.seek(2.0);
    w.double_click("patch card Workspace 1");
    w.until("added", |w| !w.clips().is_empty());
    // Five seconds, as a still has, from two.
    let clips = w.clips();
    let is = (&clips[0].source, clips[0].start, clips[0].length);
    assert_eq!(is, (&Source::Output(patch), 60, 150));

    // In the hand it is the patch, and let go of over nothing it is nothing.
    let undo = w.h.state().undo_len();
    let nowhere = w.at("search media");
    w.drag("patch card Workspace 1", nowhere);
    let held = DragAndDrop::payload::<CarriedPatch>(&w.h.ctx);
    assert_eq!(held.as_deref(), Some(&CarriedPatch(patch)));
    w.button(nowhere, egui::PointerButton::Primary, false);
    w.h.run_steps(3);
    assert!(DragAndDrop::payload::<CarriedPatch>(&w.h.ctx).is_none());
    assert_eq!(w.h.state().undo_len(), undo);

    w.menu("patch card Workspace 1");
    w.click("Go to its workspace");
    assert_eq!(w.h.state().active_workspace(), Some(first));
    assert!(
        !w.there("show Patches 1"),
        "a workspace has the files alone"
    );
}

/// A project with patches and no files begins on the patches, and stays on what is chosen.
#[test]
fn a_project_of_patches_alone_shows_them() {
    let mut w = Window::new("patches-alone");
    let app = w.h.state_mut();
    app.new_project(w.root.join("bare"));
    let first = app.graph().default_workspace();
    picture_on(app, first);
    app.add_workspace(WorkspaceKind::Timeline);
    w.h.run_steps(5);
    assert!(w.there("patch card Workspace 1"));
    w.click("show Files 0");
    assert!(!w.there("patch card Workspace 1"));
}

/// **What is let go of over the rows is a clip there, once**: a patch and a file out of the panel,
/// and a file from outside, each at the frame under the pointer and one step.
#[test]
fn what_is_let_go_of_over_the_rows_is_a_clip_there() {
    let mut w = Window::new("rows");
    // Five frames to a point from the start of the rows, and nothing for an edge to catch on.
    let look = |w: &mut Window<'_>| {
        let node = w.timeline.0;
        let desk = w.h.state_mut().desk_mut(node);
        (desk.first, desk.scale, desk.catching) = (0.0, Some(0.2), false);
        w.h.run_steps(2);
    };
    look(&mut w);
    let row = |w: &Window<'_>, name: &str, frame: i64| -> Pos2 {
        let row = w.h.get_by_label(&format!("Row {name}")).rect();
        let rows = w.h.get_by_label("Rows").rect();
        egui::pos2(rows.min.x + frame as f32 * 0.2, row.center().y)
    };

    w.click("show Patches 1");
    let undo = w.h.state().undo_len();
    let to = row(&w, "Picture 1", 1000);
    w.drag("patch card Workspace 1", to);
    w.button(to, egui::PointerButton::Primary, false);
    w.h.run_steps(3);
    let patch = Source::Output(w.patch.0);
    let is: Vec<_> = w
        .clips()
        .iter()
        .map(|c| (c.source.clone(), c.start))
        .collect();
    assert_eq!(is, [(patch, 0)], "the first on a timeline begins it");
    assert_eq!(w.h.state().undo_len(), undo + 1);

    // The first clip on a timeline has the rows fit it.
    look(&mut w);
    w.click("show Files 4");
    let to = row(&w, "Sound 1", 500);
    w.drag("asset card loop.wav", to);
    w.button(to, egui::PointerButton::Primary, false);
    w.h.run_steps(3);
    let sound = Source::Sound("assets/loop.wav".to_owned());
    let clip = w.clips().into_iter().find(|c| c.source == sound).unwrap();
    // Two seconds, which was measured before it was put down.
    assert_eq!((clip.start, clip.length), (500, 60));
    assert_eq!(w.h.state().undo_len(), undo + 2);
    // No row took it and nothing else did: the Main Input plays nothing.
    assert!(w.h.state().project().main_input().is_unset());

    let path = w.root.join("rain.wav");
    wav(&path, 1.0);
    let to = row(&w, "Sound 1", 1500);
    w.point(to);
    let dropped = std::sync::Arc::new(DroppedPath(path));
    w.h.input_mut().dropped_files.push(dropped);
    w.until("put down", |w| w.clips().len() == 3);
    let rain = Source::Sound("assets/rain.wav".to_owned());
    let clip = w.clips().into_iter().find(|c| c.source == rain).unwrap();
    assert_eq!((clip.start, clip.length), (1500, 30));
    assert_eq!(w.h.state().undo_len(), undo + 3);
}

/// **Files that are chosen go on together**, one after another in the order they were chosen in, as
/// one step. A hand on one that is not chosen has that one alone.
#[test]
fn files_chosen_together_go_on_one_after_another() {
    let mut w = Window::new("several");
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
    let more = egui::Modifiers::COMMAND;
    w.click(&card("logo.png"));
    w.click_with(&card("clip.mkv"), more);
    assert_eq!(chosen(&w), ["clip.mkv", "logo.png"]);

    let undo = w.h.state().undo_len();
    let rows = w.h.get_by_label("Rows").rect();
    let to = egui::pos2(rows.center().x, w.at("Row Picture 1").y);
    w.drag(&card("clip.mkv"), to);
    w.button(to, egui::PointerButton::Primary, false);
    w.until("both", |w| w.clips().len() == 3);
    assert_eq!(w.h.state().undo_len(), undo + 1);
    let mut starts: Vec<_> = (w.clips().iter())
        .map(|c| (c.start, c.source.asset().unwrap().to_owned()))
        .collect();
    starts.sort();
    starts.dedup();
    let [logo, clip] = ["assets/logo.png", "assets/clip.mkv"].map(str::to_owned);
    // A still is five seconds of the clip's own 25 frames.
    assert_eq!(starts, [(0, logo), (125, clip)]);

    // From the last one clicked alone to this one, whichever is first.
    w.click(&card("loop.wav"));
    w.click_with(&card("cube.obj"), egui::Modifiers::SHIFT);
    assert_eq!(chosen(&w), ["cube.obj", "logo.png", "loop.wav"]);
    w.click_with(&card("logo.png"), more);
    assert_eq!(chosen(&w), ["cube.obj", "loop.wav"]);
    // What no row holds is not counted.
    w.click_with(&card("clip.mkv"), more);
    w.menu(&card("clip.mkv"));
    assert!(w.there("Add 2 to Timeline 1"));
    w.key(egui::Key::Escape);
    w.menu(&card("logo.png"));
    assert!(w.there("Add to Timeline 1"));
    assert_eq!(chosen(&w), ["logo.png"], "a menu is for what it is on");
    w.key(egui::Key::Escape);

    w.click(&card("loop.wav"));
    w.drag(&card("logo.png"), to);
    assert_eq!(chosen(&w), ["logo.png"]);
    w.button(to, egui::PointerButton::Primary, false);
    w.until("one more", |w| w.clips().len() == 4);
}

/// Several let go of on a canvas are a node each, and a sound among them is none.
#[test]
fn files_chosen_together_are_a_node_each_on_a_canvas() {
    let mut w = Window::new("several-nodes");
    w.h.state_mut().add_workspace(WorkspaceKind::Video);
    let on = w.h.state().active_workspace().unwrap();
    w.h.run_steps(3);
    w.click("Show Main Input");
    let more = egui::Modifiers::COMMAND;
    w.click("asset card clip.mkv");
    for file in ["loop.wav", "logo.png"] {
        w.click_with(&format!("asset card {file}"), more);
    }
    let to = egui::pos2(600.0, 500.0);
    w.drag("asset card logo.png", to);
    w.button(to, egui::PointerButton::Primary, false);
    w.h.run_steps(3);
    let graph = w.h.state().graph();
    let mut nodes: Vec<_> = (graph.on_workspace(on))
        .map(|(_, node)| (node.pos.x, node.def.slug))
        .collect();
    nodes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let slugs: Vec<_> = nodes.iter().map(|n| n.1).collect();
    // Between the two a new workspace has.
    assert_eq!(slugs[1..3], ["video", "imagegif"], "{slugs:?}");
}

/// **What is let go of over the picture goes on as a double click has it**: from the playhead, or
/// after the clips there, with the part of it that is marked.
#[test]
fn what_is_let_go_of_over_the_picture_is_added_at_the_playhead() {
    let mut w = Window::new("picture");
    let rows = w.h.get_by_label("Rows").rect();
    let picture = egui::pos2(rows.center().x, rows.min.y * 0.5);
    let undo = w.h.state().undo_len();
    w.drag("asset card logo.png", picture);
    assert!(w.clips().is_empty(), "still in the hand");
    w.button(picture, egui::PointerButton::Primary, false);
    w.until("the still", |w| w.clips().len() == 1);
    assert_eq!((w.clips()[0].start, w.clips()[0].length), (0, 150));

    let card = "asset card clip.mkv";
    w.along(card, 0.5);
    w.until("measured", |w| w.shown(card).is_some());
    w.key(egui::Key::I);
    w.seek(1.0);
    w.drag(card, picture);
    w.button(picture, egui::PointerButton::Primary, false);
    w.until("its second half", |w| w.clips().len() == 3);
    let clips = w.clips();
    let clips = clips
        .iter()
        .filter(|c| c.source.asset() == Some("assets/clip.mkv"));
    let starts: Vec<_> = clips.map(|c| (c.start, c.from)).collect();
    assert_eq!(starts, [(150, 1.0), (150, 1.0)]);

    w.click("show Patches 1");
    w.drag("patch card Workspace 1", picture);
    w.button(picture, egui::PointerButton::Primary, false);
    w.until("the patch", |w| w.clips().len() == 4);
    assert_eq!(w.h.state().undo_len(), undo + 3);
}

/// A phone's HEIC let go of over a timeline is not brought in, and what to do is said. What is let go
/// of with it is.
#[test]
fn a_picture_nothing_reads_is_refused_and_the_rest_is_added() {
    let mut w = Window::new("heic");
    let [heic, png] = ["IMG_2041.HEIC", "logo two.png"].map(|name| w.root.join(name));
    std::fs::write(&heic, b"any").unwrap();
    std::fs::copy(w.root.join("project/assets/logo.png"), &png).unwrap();
    for path in [heic, png] {
        let dropped = std::sync::Arc::new(DroppedPath(path));
        w.h.input_mut().dropped_files.push(dropped);
    }
    w.until("put down", |w| !w.clips().is_empty());
    assert_eq!(w.clips().len(), 1);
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
    let mut w = Window::new("sound-alone");
    let path = w.root.join("talk.mkv");
    wav(&path, 3.0);
    w.h.state_mut().import_asset(&path).unwrap();
    w.until("listed", |w| w.there("asset card talk.mkv"));
    w.double_click("asset card talk.mkv");
    w.until("measured and added", |w| !w.clips().is_empty());
    assert!(w.h.state_mut().undo());
    w.h.run_steps(2);
    let to = w.at("Row Picture 1") + vec2(200.0, 0.0);
    w.drag("asset card talk.mkv", to);
    w.button(to, egui::PointerButton::Primary, false);
    w.h.run_steps(3);
    let talk = Source::Sound("assets/talk.mkv".to_owned());
    let is: Vec<_> = w.clips().iter().map(|c| (&c.source, c.length)).collect();
    assert_eq!(is, [(&talk, 90)]);
}

/// **A color look let go of on a clip is on that clip**, out of the panel and from outside, one step
/// each. The second is in the place of the first, and one let go of beside every clip is said to
/// go on one.
#[test]
fn a_look_let_go_of_on_a_clip_is_on_it() {
    let mut w = Window::new("looks");
    let cube = |name: &str| {
        let path = w.root.join(name);
        // Two files that hold the same are one in a project.
        std::fs::write(&path, format!("# {name}\nLUT_1D_SIZE 2\n1 1 1\n0 0 0\n")).unwrap();
        path
    };
    let [dusk, dawn] = ["dusk.cube", "dawn.cube"].map(cube);
    w.double_click("asset card logo.png");
    w.until("added", |w| !w.clips().is_empty());
    w.h.state_mut().import_asset(&dusk).unwrap();
    w.h.run_steps(3);
    let looks = |w: &Window<'_>| -> Vec<(String, String)> {
        let graph = w.h.state().graph();
        let Some(output) = w.clips()[0].through else {
            return Vec::new();
        };
        let effects = Chain::of(graph, output).effects.into_iter();
        let nodes = effects.map(|id| graph.get(id).unwrap());
        let said = |n: &Node| (n.option("look").to_owned(), n.option("file").to_owned());
        nodes.map(said).collect()
    };
    let is = |file: &str| vec![("file".to_owned(), format!("assets/{file}"))];

    let undo = w.h.state().undo_len();
    let on =
        w.h.get_by_label_contains("logo.png, Picture 1")
            .rect()
            .center();
    let beside = w.h.get_by_label("Row Sound 1").rect().center();
    w.drag("asset card dusk.cube", beside);
    w.button(beside, egui::PointerButton::Primary, false);
    w.h.run_steps(3);
    assert_eq!((w.h.state().undo_len(), looks(&w)), (undo, Vec::new()));
    w.drag("asset card dusk.cube", on);
    w.button(on, egui::PointerButton::Primary, false);
    w.h.run_steps(3);
    assert_eq!(
        (w.h.state().undo_len(), looks(&w)),
        (undo + 1, is("dusk.cube"))
    );
    assert_eq!(w.clips().len(), 1);

    let held = egui::HoveredFile {
        path: Some(dawn.clone()),
        ..Default::default()
    };
    w.h.input_mut().hovered_files = vec![held];
    w.point(on);
    assert!(w.there("dawn.cube: drop it on a clip"));
    w.h.input_mut().hovered_files.clear();
    let dropped = std::sync::Arc::new(DroppedPath(dawn.clone()));
    w.h.input_mut().dropped_files.push(dropped);
    w.until("on it", |w| looks(w) == is("dawn.cube"));
    assert_eq!(w.h.state().undo_len(), undo + 2);

    w.point(beside);
    let dropped = std::sync::Arc::new(DroppedPath(dawn));
    w.h.input_mut().dropped_files.push(dropped);
    w.h.run_steps(5);
    assert_eq!(
        (w.h.state().undo_len(), looks(&w)),
        (undo + 2, is("dawn.cube"))
    );
    let said = w.h.state().file_status();
    assert!(said.contains("dawn.cube is a color look"), "{said}");
}

/// **A file dropped with no place said goes to the playhead**, copied into the project, as one
/// step; while it is held a line says what letting go does.
#[test]
fn a_file_dropped_from_outside_is_a_clip() {
    let mut w = Window::new("outside");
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
    let input = w.h.input_mut();
    input.hovered_files.clear();
    let dropped = std::sync::Arc::new(DroppedPath(path));
    input.dropped_files.push(dropped);
    w.until("put down", |w| !w.clips().is_empty());
    assert_eq!(w.h.state().undo_len(), undo + 1, "one step");
    assert_eq!(w.timeline().frame, (640, 360));
    let clip = w.clips()[0];
    let source = Source::Video("assets/take two.mkv".to_owned());
    assert_eq!((&clip.source, clip.start), (&source, 0));
    assert!(
        w.h.state()
            .project()
            .resolve("assets/take two.mkv")
            .is_file()
    );
    assert_eq!(w.h.state().graph().on_workspace(w.timeline.1).count(), 1);
}

/// The panel is the media's while a timeline is in front: the Main Input's own controls are
/// folded there, and unfolding one there leaves the workspaces' as they were.
#[test]
fn the_panel_is_folded_to_the_media_on_a_timeline() {
    let mut w = Window::new("folds");
    assert!(!w.there("choose Camera") && w.there("search media"));
    let tall = |w: &Window<'_>| -> Rect { w.h.get_by_label("search media").rect() };
    let folded = tall(&w).min.y;
    let on_workspaces = w.h.state().preferences().main_input_folds;
    assert!(!on_workspaces.video);
    w.click("Video");
    assert!(w.there("choose Camera") && tall(&w).min.y > folded + 40.0);
    let prefs = w.h.state().preferences();
    assert_eq!(prefs.main_input_folds, on_workspaces);
    assert!(!prefs.timeline_input_folds.video);
    w.click("tab Workspace 1");
    w.click("Show Main Input");
    assert!(w.there("choose Camera"));
    w.click("Video");
    w.click("tab Timeline 1");
    assert!(w.there("choose Camera"), "and the other way");
}
