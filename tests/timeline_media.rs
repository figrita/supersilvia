// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a timeline's rows are drawn from, and how media gets onto them: the pictures along a
//! file, its loudness, its shape, and files and patches put down by a hand. Every file is made
//! here, and what is in it is known.

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use std::path::{Path, PathBuf};
use supersilvia::audio::loudness;
use supersilvia::timeline::Shape;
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

/// **Picture `n` of a clip is what it shows at second `n`**, and what is drawn is one image a
/// second tile reads back without the clip being opened again.
#[test]
fn a_strip_has_a_picture_for_every_second() {
    let root = scratch("strip");
    let source = root.join("assets/colors.mkv");
    let how = Making {
        seconds: 20.5,
        ..Making::default()
    };
    make(&source, &how);
    let strip = strip_of(&root, &source, None);
    let plan = strip.0;
    // 160 by 90 is 113.8 wide at 64 tall, and 2048 holds 17 of those.
    assert_eq!((plan.tile, plan.grid), ((114, 64), (17, 2)));
    assert_eq!((plan.count, plan.every), (21, 1.0));
    for n in 0..21 {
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
        seconds: Some(40.0),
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
    for n in 0..12 {
        let was = color(n as usize);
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

/// A long file is one modest image, whatever its shape, and a short one is at least a picture.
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
    assert_eq!(plan(0.2, (1920, 1080)).count, 1);
    assert_eq!(plan(3.0, (1920, 1080)).count, 3, "at 0, 1 and 2");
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
        std::fs::write(&kept, [0x81, 0x7f]).unwrap();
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
