// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 2: a timeline of files as people have them, rendered by the whole `App` on the GPU:
//! rates that are not the timeline's, a sound that starts late, a picture of an odd size, a file
//! that is broken. What is held is which frame and which sample lands where in the file made.
//!
//! One at a time, since every file being made listens to the one mix the process has.

#[path = "common/gpu.rs"]
mod gpu;

mod common;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use supersilvia::app::render::{Format, Outcome, RenderSettings};
use supersilvia::audio::tape::Takes;
use supersilvia::clock::Warmup;
use supersilvia::graph::{NodeId, WorkspaceKind};
use supersilvia::mixer::Channel;
use supersilvia::nodes::{Layout, Matte, Pixels};
use supersilvia::timeline::curve::{Curve, Ease, Key};
use supersilvia::timeline::edit::{Change, Edit};
use supersilvia::timeline::words::Words;
use supersilvia::timeline::{Clip, ClipId, Fps, Knob, Row, RowId, RowKind, Source, Timeline};
use supersilvia::transport::Command as Transport;
use supersilvia::video::clip::Codec;
use supersilvia::video::look::{self, Kind};
use supersilvia::video::strip;
use supersilvia::{App, Command};

const RATE: usize = 48_000;

/// A frame a test's videos have: eight bars across, one a bit of the frame's number.
const SIZE: (u32, u32) = (320, 240);

/// A project with a timeline in front.
struct Show {
    app: App,
    node: NodeId,
    root: PathBuf,
    codec: Codec,
    _alone: MutexGuard<'static, ()>,
}

impl Drop for Show {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Show {
    /// `None` where this machine has no codec to convert a video with.
    fn new(name: &str) -> Option<Self> {
        static ONE: Mutex<()> = Mutex::new(());
        let Some(codec) = Codec::probe() else {
            eprintln!("no hardware codec pair here; skipping");
            return None;
        };
        let alone = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let root = std::env::temp_dir().join(format!("supersilvia-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut app = App::headless();
        app.attach_gpu_on(gpu::gpu());
        app.new_project(root.clone());
        std::fs::create_dir_all(root.join("assets")).unwrap();
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().expect("a new tab shows");
        let (node, _) = app.graph().timeline_on(on).expect("born holding one");
        let mut show = Self {
            app,
            node,
            root,
            codec,
            _alone: alone,
        };
        show.edit(vec![Change::Frame(SIZE.0, SIZE.1)]);
        Some(show)
    }

    fn timeline(&self) -> Arc<Timeline> {
        let node = self.app.graph().get(self.node).unwrap();
        Arc::clone(node.timeline().unwrap())
    }

    fn edit(&mut self, changes: Vec<Change>) {
        let (node, edit) = (self.node, Edit::new("Edit", changes));
        self.app
            .apply(Command::EditTimeline { node, edit })
            .unwrap();
    }

    /// Put clips on the first row of their kind.
    fn put(&mut self, clips: Vec<Clip>) {
        let timeline = self.timeline();
        let row = |kind| timeline.rows.iter().find(|r| r.kind == kind).unwrap().id;
        let puts = clips.into_iter().map(|clip| Change::Put {
            row: row(clip.source.kind()),
            clip,
        });
        self.edit(puts.collect());
    }

    fn asset(&self, name: &str) -> PathBuf {
        self.root.join("assets").join(name)
    }

    fn tick(&mut self) {
        self.app.push_inputs();
        self.app.publish_plan();
        self.app.tick(1.0 / 60.0);
    }

    fn report(&self) -> String {
        self.app.cpu_report(self.node)
    }

    /// Start a render of all of the timeline, and where it goes.
    fn start(&mut self, name: &str, format: Format) -> PathBuf {
        let destination = self.root.join(name);
        let timeline = self.timeline();
        let (from, to) = timeline.span();
        let settings = RenderSettings {
            fps: timeline.fps.rate(),
            frames: u32::try_from(to - from).unwrap(),
            warmup: Warmup::Run(0),
            supersample: 1,
            format,
            sound: (format == Format::Video).then_some(Takes::Timeline(self.node)),
            destination: destination.clone(),
        };
        self.app.start_render(self.node, &settings).unwrap();
        destination
    }

    /// Tick a render to its end, and how it ended.
    fn finish(&mut self) -> Outcome {
        let deadline = Instant::now() + Duration::from_secs(120);
        while self.app.rendering() {
            assert!(
                Instant::now() < deadline,
                "never finished: {}",
                self.report()
            );
            self.tick();
            std::thread::sleep(Duration::from_micros(300));
        }
        self.app.render_outcome().cloned().expect("it ended")
    }

    /// The frames of a render of all of it.
    fn frames(&mut self, name: &str) -> Vec<supersilvia::video::png::Image> {
        let into = self.start(name, Format::PngSequence);
        let outcome = self.finish();
        let Outcome::Done { frames, .. } = outcome else {
            panic!("{outcome:?}");
        };
        let read = |i| supersilvia::video::png::read(&into.join(format!("{i:05}.png"))).unwrap();
        (0..frames).map(read).collect()
    }

    /// The number each frame of a render has on it.
    fn numbers(&mut self, name: &str) -> Vec<u32> {
        self.frames(name).iter().map(number).collect()
    }

    /// The left of the sound of a video made of it.
    fn sound(&mut self, name: &str) -> Vec<f32> {
        let film = self.start(name, Format::Video);
        let outcome = self.finish();
        assert!(matches!(outcome, Outcome::Done { .. }), "{outcome:?}");
        heard(&film)
    }
}

/// The number on a picture: a bit a bar, the lowest at the left. 999 where there is none.
fn number(image: &supersilvia::video::png::Image) -> u32 {
    let (w, h) = (image.width, image.height);
    let at = |bar: u32| {
        let (x, y) = (w * (2 * bar + 1) / 16, h / 2);
        let i = ((y * w + x) * 4) as usize;
        image.rgba[i..i + 4].to_vec()
    };
    if at(0)[3] < 128 {
        return 999;
    }
    (0..8).map(|bar| u32::from(at(bar)[1] > 128) << bar).sum()
}

/// Play `description` through to its end.
fn made(description: &str) {
    let pipeline = gst::parse::launch(description).unwrap();
    ended(&pipeline);
}

fn ended(pipeline: &gst::Element) {
    supersilvia::platform::video::one_display(pipeline);
    pipeline.set_state(gst::State::Playing).unwrap();
    let end = pipeline.bus().unwrap().timed_pop_filtered(
        gst::ClockTime::from_seconds(60),
        &[gst::MessageType::Eos, gst::MessageType::Error],
    );
    pipeline.set_state(gst::State::Null).unwrap();
    let end = end.expect("it ends");
    assert!(matches!(end.view(), gst::MessageView::Eos(_)), "{end:?}");
}

/// A video whose frame `i` has `i` on it and is shown from `times[i]` nanoseconds, `rate` being
/// what the file says of itself, and `rest` what becomes of the encoded stream.
fn numbered(path: &Path, codec: &Codec, times: &[u64], rate: &str, rest: &str) {
    let (w, h) = SIZE;
    let pipeline = gst::parse::launch(&format!(
        "appsrc name=src format=time caps=video/x-raw,format=RGBA,width={w},height={h},framerate={rate} \
         ! videoconvert ! {} ! {rest} ! filesink location=\"{}\"",
        codec.encode_chain(),
        path.display()
    ))
    .unwrap();
    let bin = pipeline.clone().downcast::<gst::Pipeline>().unwrap();
    let src = bin.by_name("src").unwrap();
    let src = src.downcast::<gst_app::AppSrc>().unwrap();
    src.set_max_bytes(0);
    for (i, at) in times.iter().enumerate() {
        let bytes: Vec<u8> = (0..w * h)
            .flat_map(|p| {
                let bar = (p % w) * 8 / w;
                let level = if (i >> bar) & 1 == 1 { 235 } else { 16 };
                [level, level, level, 255]
            })
            .collect();
        let mut buffer = gst::Buffer::from_mut_slice(bytes);
        let reference = buffer.get_mut().unwrap();
        reference.set_pts(gst::ClockTime::from_nseconds(*at));
        if let Some(next) = times.get(i + 1) {
            reference.set_duration(gst::ClockTime::from_nseconds(next - at));
        }
        src.push_buffer(buffer).unwrap();
    }
    src.end_of_stream().unwrap();
    ended(&pipeline);
}

/// A sound whose sample `i` is what `sample` says it is.
fn wav(path: &Path, samples: impl Iterator<Item = i16>) {
    let data: Vec<u8> = samples
        .flat_map(|s| [s, s])
        .flat_map(i16::to_le_bytes)
        .collect();
    let size = data.len() as u32;
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    wav.extend((RATE as u32).to_le_bytes());
    wav.extend((RATE as u32 * 4).to_le_bytes());
    wav.extend(b"\x04\0\x10\0data");
    wav.extend(size.to_le_bytes());
    wav.extend(data);
    std::fs::write(path, wav).unwrap();
}

/// Sample `i` of a note `loud` of full.
fn note(i: usize, hertz: f64, loud: f64) -> i16 {
    let at = std::f64::consts::TAU * hertz * i as f64 / RATE as f64;
    (at.sin() * loud * 32_767.0) as i16
}

/// The left of `file`'s sound as a player hears it.
fn heard(file: &Path) -> Vec<f32> {
    let pipeline = gst::parse::launch(
        "filesrc name=file ! qtdemux name=demux demux.audio_0 ! queue ! decodebin \
         ! audioconvert ! audioresample \
         ! audio/x-raw,format=F32LE,channels=2,rate=48000,layout=interleaved \
         ! appsink name=sink sync=false",
    )
    .unwrap()
    .downcast::<gst::Pipeline>()
    .unwrap();
    let source = pipeline.by_name("file").unwrap();
    source.set_property("location", file);
    let sink = pipeline.by_name("sink").unwrap();
    let sink = sink.downcast::<gst_app::AppSink>().unwrap();
    supersilvia::platform::video::one_display(&pipeline);
    pipeline.set_state(gst::State::Playing).unwrap();
    let mut left = Vec::new();
    while let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_seconds(10)) {
        let map = sample.buffer().unwrap().map_readable().unwrap();
        let sides = map.as_chunks::<8>().0;
        left.extend(
            sides
                .iter()
                .map(|[a, b, c, d, ..]| f32::from_le_bytes([*a, *b, *c, *d])),
        );
    }
    assert!(sink.is_eos(), "{} has a sound", file.display());
    pipeline.set_state(gst::State::Null).unwrap();
    left
}

fn loudest(sound: &[f32]) -> f32 {
    sound.iter().fold(0.0f32, |most, s| most.max(s.abs()))
}

fn clip(id: u32, source: &Source, start: i64, length: i64) -> Clip {
    Clip::new(ClipId(id), source.clone(), start, length)
}

fn video(name: &str) -> Source {
    Source::Video(format!("assets/{name}"))
}

fn sound(name: &str) -> Source {
    Source::Sound(format!("assets/{name}"))
}

/// The start of every frame of `count` at `num`/`den` a second, in nanoseconds.
fn even(count: u64, num: u64, den: u64) -> Vec<u64> {
    (0..count).map(|i| i * 1_000_000_000 * den / num).collect()
}

/// **A range is exported to its last sample**: a quiet second with a loud one on either side of
/// it is quiet to its end.
#[test]
fn a_range_ends_with_its_own_sound() {
    let Some(mut show) = Show::new("tl-range") else {
        return;
    };
    let loud = |i: usize| {
        if (RATE..2 * RATE).contains(&i) {
            0.05
        } else {
            0.6
        }
    };
    wav(
        &show.asset("range.wav"),
        (0..3 * RATE).map(|i| note(i, 300.0, loud(i))),
    );
    show.put(vec![clip(10, &sound("range.wav"), 0, 90)]);
    show.edit(vec![Change::Range(Some((30, 60)))]);
    let film = show.sound("range.mp4");
    assert!((film.len() as i64 - RATE as i64).abs() < 1600);
    let last = &film[film.len() - 1700..];
    assert!(loudest(&film[4000..40_000]) > 0.03);
    assert!(loudest(last) < 0.1, "{}", loudest(last));
}

/// Two sounds that add up to 1.4 of full make a film that is under it and still a tone: the tenth
/// of a second round any moment is one sine to a hundredth, as an encoder leaves it.
#[test]
fn a_loud_film_is_turned_down_and_not_bent() {
    let Some(mut show) = Show::new("tl-loud") else {
        return;
    };
    let tone = (0..2 * RATE).map(|i| note(i, 300.0, 0.7));
    wav(&show.asset("loud.wav"), tone);
    show.put(vec![clip(10, &sound("loud.wav"), 0, 60)]);
    let (row, over) = (RowId(90), Row::new(RowId(90), RowKind::Sound));
    let clip = clip(11, &sound("loud.wav"), 0, 60);
    show.edit(vec![
        Change::AddRow { row: over, at: 2 },
        Change::Put { row, clip },
    ]);
    let film = show.sound("loud.mp4");
    // Sixteen whole waves of it, a second in.
    let part = &film[RATE..RATE + 2560];
    let (most, turn) = (loudest(part), std::f64::consts::TAU * 300.0 / RATE as f64);
    assert!(most > 0.95 && most < 1.0, "{most}");
    let [mut a, mut b, mut all] = [0.0f64; 3];
    for (i, s) in part.iter().map(|s| f64::from(*s)).enumerate() {
        let (sin, cos) = (turn * i as f64).sin_cos();
        (a, b, all) = (a + s * sin, b + s * cos, all + s * s);
    }
    let bent = (1.0 - (a * a + b * b) * 2.0 / 2560.0 / all).max(0.0).sqrt();
    assert!(bent < 0.01, "{bent}");
}

/// A range that plays round is exported once, from its first frame to its last, whatever is
/// playing: the picture and the sound are the range's own, and neither goes on into its start.
#[test]
fn a_range_that_plays_round_is_exported_once() {
    let Some(mut show) = Show::new("tl-round") else {
        return;
    };
    let path = show.asset("round.mp4");
    numbered(&path, &show.codec, &even(90, 30, 1), "30/1", "mp4mux");
    // Loud for the first half second of the range, and quiet for the rest of it.
    let loud = |i: usize| if i < 3 * RATE / 2 { 0.6 } else { 0.05 };
    wav(
        &show.asset("round.wav"),
        (0..3 * RATE).map(|i| note(i, 300.0, loud(i))),
    );
    show.put(vec![
        clip(10, &video("round.mp4"), 0, 90),
        clip(11, &sound("round.wav"), 0, 90),
    ]);
    show.edit(vec![Change::Range(Some((30, 60))), Change::Looping(true)]);
    show.app.show_on(Channel::A, show.node);
    show.app.transport(Transport::Seek(55.0 / 30.0));
    for _ in 0..40 {
        show.tick();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(show.numbers("round"), (30..60).collect::<Vec<u32>>());
    let film = show.sound("round.mp4");
    assert!(loudest(&film[2000..20_000]) > 0.5);
    let last = &film[film.len() - 1700..];
    assert!(loudest(last) < 0.1, "{}", loudest(last));
}

/// A sound that starts after its picture is heard where the file has it.
#[test]
fn a_sound_that_starts_late_is_late() {
    let Some(mut show) = Show::new("tl-late") else {
        return;
    };
    let path = show.asset("late.mkv");
    made(&format!(
        "videotestsrc num-buffers=90 ! video/x-raw,width=320,height=240,framerate=30/1 \
         ! videoconvert ! {} ! queue max-size-time=0 max-size-buffers=0 ! mux. \
         audiotestsrc num-buffers=94 samplesperbuffer=1024 freq=300 volume=0.4 timestamp-offset=1000000000 \
         ! audio/x-raw,rate=48000,channels=2 ! audioconvert ! opusenc ! queue ! mux. \
         matroskamux name=mux ! filesink location=\"{}\"",
        show.codec.encode_chain(),
        path.display()
    ));
    show.put(vec![clip(10, &sound("late.mkv"), 0, 90)]);
    let film = show.sound("late.mp4");
    let starts = film.iter().position(|s| s.abs() > 0.1).expect("heard");
    assert!(
        (starts as i64 - RATE as i64).abs() < 1000,
        "from sample {starts}"
    );
}

/// A picture that starts after its sound is seen where the file has it, in an MP4 too, whose frames
/// count from nought and which says how long before them there is nothing. Until then it is the
/// first.
#[test]
fn a_picture_that_starts_late_is_late() {
    let Some(mut show) = Show::new("tl-late-picture") else {
        return;
    };
    let times: Vec<u64> = even(30, 30, 1).iter().map(|t| t + 1_000_000_000).collect();
    for (name, muxer) in [("late.mp4", "mp4mux"), ("late.mkv", "matroskamux")] {
        let rest = format!(
            "queue max-size-time=0 max-size-buffers=0 ! mux. \
             audiotestsrc num-buffers=94 samplesperbuffer=1024 \
             ! audio/x-raw,rate=48000,channels=2 ! audioconvert ! opusenc ! queue ! mux. \
             {muxer} name=mux"
        );
        numbered(&show.asset(name), &show.codec, &times, "30/1", &rest);
        let old: Vec<Change> = (show.timeline().clips())
            .map(|c| Change::Take(c.id))
            .collect();
        show.edit(old);
        show.put(vec![clip(10, &video(name), 0, 60)]);
        let want: Vec<u32> = (0..60u32).map(|i| i.saturating_sub(30)).collect();
        assert_eq!(show.numbers(name), want, "{name}");
    }
}

/// **A camcorder's picture in halves is made whole**: what moved between the two is not a comb.
/// A bar steps 12 pixels every half, so a frame left as it lies has it in two places, 12 apart.
#[test]
fn a_picture_in_halves_has_no_combs() {
    let Some(mut show) = Show::new("tl-halves") else {
        return;
    };
    let (w, h) = SIZE;
    let path = show.asset("halves.mkv");
    let pipeline = gst::parse::launch(&format!(
        "appsrc name=src format=time caps=video/x-raw,format=I420,width={w},height={h},\
         framerate=25/1,interlace-mode=interleaved,field-order=top-field-first \
         ! matroskamux ! filesink location=\"{}\"",
        path.display()
    ))
    .unwrap();
    let bin = pipeline.clone().downcast::<gst::Pipeline>().unwrap();
    let src = bin.by_name("src").unwrap();
    let src = src.downcast::<gst_app::AppSrc>().unwrap();
    src.set_max_bytes(0);
    for i in 0..10u32 {
        let mut bytes: Vec<u8> = (0..w * h)
            .map(|p| {
                let bar = 20 + (i * 2 + p / w % 2) * 12;
                if (bar..bar + 40).contains(&(p % w)) {
                    235
                } else {
                    16
                }
            })
            .collect();
        bytes.resize((w * h * 3 / 2) as usize, 128);
        let mut buffer = gst::Buffer::from_mut_slice(bytes);
        let reference = buffer.get_mut().unwrap();
        reference.set_pts(gst::ClockTime::from_mseconds(u64::from(i) * 40));
        reference.set_duration(gst::ClockTime::from_mseconds(40));
        src.push_buffer(buffer).unwrap();
    }
    src.end_of_stream().unwrap();
    ended(&pipeline);

    show.edit(vec![Change::Fps(Fps::whole(25))]);
    show.put(vec![clip(10, &video("halves.mkv"), 0, 10)]);
    for (i, frame) in show.frames("halves").iter().enumerate() {
        let begins = |y: u32| {
            let row = &frame.rgba.as_chunks::<4>().0[(y * w) as usize..][..w as usize];
            row.iter().position(|p| p[0] > 128).expect("the bar")
        };
        for y in 20..h - 20 {
            let off = begins(y).abs_diff(20 + i * 24);
            assert!(off < 4, "frame {i}, row {y} is {off} pixels off");
        }
    }
}

/// Files at other rates than the timeline's: each frame of the film shows the frame of the file
/// that is on at that moment.
#[test]
fn a_file_at_another_rate_shows_the_frame_that_is_on() {
    let Some(mut show) = Show::new("tl-rates") else {
        return;
    };
    let rates: [(&str, u64, u64); 5] = [
        ("cinema", 24_000, 1001),
        ("ntsc", 30_000, 1001),
        ("double", 60_000, 1001),
        ("pal", 25, 1),
        ("fast", 60, 1),
    ];
    for (name, num, den) in rates {
        let path = show.asset(&format!("{name}.mp4"));
        let rate = format!("{num}/{den}");
        numbered(&path, &show.codec, &even(80, num, den), &rate, "mp4mux");
    }
    for (i, fps) in [Fps::whole(30), Fps::whole(25), Fps::ntsc(30)]
        .into_iter()
        .enumerate()
    {
        for (j, (name, num, den)) in rates.into_iter().enumerate() {
            let old: Vec<Change> = show
                .timeline()
                .clips()
                .map(|c| Change::Take(c.id))
                .collect();
            show.edit(old);
            show.edit(vec![Change::Fps(fps)]);
            let mut it = clip(
                (10 + i * 10 + j) as u32,
                &video(&format!("{name}.mp4")),
                0,
                24,
            );
            it.from = 7.0 * den as f64 / num as f64;
            show.put(vec![it]);
            let got = show.numbers(&format!("{i}-{name}"));
            let want: Vec<u32> = (0..24)
                .map(|n| (7.0 + fps.seconds(n) * num as f64 / den as f64 + 1e-6) as u32)
                .collect();
            assert_eq!(got, want, "{name} at {}", fps.label());
        }
    }
}

/// Frames that are not evenly apart are each on for as long as the file has them.
#[test]
fn an_uneven_file_keeps_its_own_times() {
    let Some(mut show) = Show::new("tl-uneven") else {
        return;
    };
    // At 60, frames of 1, 2, 3 and 1 steps by turns.
    let mut at = 0;
    let steps: Vec<u64> = (0..40)
        .map(|i| {
            let now = at;
            at += [1, 2, 3, 1][i % 4];
            now
        })
        .collect();
    let times: Vec<u64> = steps.iter().map(|s| s * 1_000_000_000 / 60).collect();
    let path = show.asset("uneven.mkv");
    numbered(&path, &show.codec, &times, "0/1", "matroskamux");
    show.put(vec![clip(10, &video("uneven.mkv"), 0, 30)]);
    let got = show.numbers("uneven");
    let want: Vec<u32> = (0..30u64)
        .map(|n| steps.partition_point(|s| *s <= n * 2) as u32 - 1)
        .collect();
    assert_eq!(got, want);
}

/// **A picture that stands stays until the next one comes**, as in a recording of a screen, which
/// has no frame where nothing moved.
#[test]
fn a_picture_that_stands_is_on_until_the_next() {
    let Some(mut show) = Show::new("tl-stands") else {
        return;
    };
    // Ten frames at 30, the last for two seconds, and ten more.
    let steps: Vec<u64> = (0..10).chain(70..80).collect();
    let times: Vec<u64> = steps.iter().map(|s| s * 1_000_000_000 / 30).collect();
    let path = show.asset("stands.mkv");
    numbered(&path, &show.codec, &times, "0/1", "matroskamux");
    show.put(vec![clip(10, &video("stands.mkv"), 0, 80)]);
    let got = show.numbers("stands");
    let want: Vec<u32> = (0..80)
        .map(|n| steps.partition_point(|s| *s <= n) as u32 - 1)
        .collect();
    assert_eq!(got, want);
}

/// A camera that writes pixels that are not square is shown as wide as it filmed.
#[test]
fn pixels_that_are_not_square_are_shown_square() {
    let Some(mut show) = Show::new("tl-wide") else {
        return;
    };
    // 1440 by 1080 with pixels a third wider than they are tall is 16:9.
    let path = show.asset("wide.mkv");
    made(&format!(
        "videotestsrc num-buffers=10 pattern=white \
         ! video/x-raw,width=720,height=540,framerate=30/1,pixel-aspect-ratio=4/3 \
         ! videoconvert ! {} ! matroskamux ! filesink location=\"{}\"",
        show.codec.encode_chain(),
        path.display()
    ));
    let shape = supersilvia::video::clip::discover(&path).unwrap();
    assert_eq!((shape.width, shape.height), (960, 540));
    show.edit(vec![Change::Frame(320, 180)]);
    show.put(vec![clip(10, &video("wide.mkv"), 0, 2)]);
    let frame = show.frames("wide").remove(0);
    let clear = frame.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] < 255);
    assert_eq!(clear.count(), 0, "it fills a frame of its shape");
}

/// A video of one frame is that frame for as long as its clip is.
#[test]
fn a_video_of_one_frame_is_shown() {
    let Some(mut show) = Show::new("tl-one") else {
        return;
    };
    let path = show.asset("one.mp4");
    numbered(&path, &show.codec, &[0], "30/1", "mp4mux");
    show.put(vec![clip(10, &video("one.mp4"), 0, 5)]);
    assert_eq!(show.numbers("one"), [0; 5], "{}", show.report());
}

/// A cut on every frame, all over one file, shows each frame that was cut to.
#[test]
fn a_cut_on_every_frame_shows_every_frame() {
    let Some(mut show) = Show::new("tl-cuts") else {
        return;
    };
    let path = show.asset("cuts.mp4");
    numbered(&path, &show.codec, &even(120, 30, 1), "30/1", "mp4mux");
    let from = |i: i64| (i * 37) % 120;
    let clips = (0..30).map(|i| {
        let mut it = clip(10 + i as u32, &video("cuts.mp4"), i, 1);
        it.from = from(i) as f64 / 30.0;
        it
    });
    show.put(clips.collect());
    let want: Vec<u32> = (0..30).map(|i| from(i) as u32).collect();
    assert_eq!(show.numbers("cuts"), want);
}

/// A frame whose sides are odd is written as a video, and as pictures at its own size.
#[test]
fn a_frame_of_an_odd_size_is_exported() {
    let Some(mut show) = Show::new("tl-odd") else {
        return;
    };
    let path = show.asset("odd.mp4");
    numbered(&path, &show.codec, &even(30, 30, 1), "30/1", "mp4mux");
    show.put(vec![clip(10, &video("odd.mp4"), 0, 10)]);
    show.edit(vec![Change::Frame(321, 241)]);
    assert_eq!(show.numbers("odd"), (0..10).collect::<Vec<_>>());
    show.start("odd-film.mp4", Format::Video);
    let outcome = show.finish();
    assert!(matches!(outcome, Outcome::Done { .. }), "{outcome:?}");
}

/// Sounds alone make a film that is black for as long as they are.
#[test]
fn a_timeline_of_sounds_makes_a_film() {
    let Some(mut show) = Show::new("tl-sounds") else {
        return;
    };
    wav(
        &show.asset("a.wav"),
        (0..2 * RATE).map(|i| note(i, 300.0, 0.4)),
    );
    show.put(vec![clip(10, &sound("a.wav"), 0, 60)]);
    let film = show.sound("sounds.mp4");
    assert!(
        (film.len() as i64 - 2 * RATE as i64).abs() < 1600,
        "{}",
        film.len()
    );
    assert!(loudest(&film[90_000..94_000]) > 0.3);
}

/// The converted copy of the one video there is.
fn copy(show: &Show) -> PathBuf {
    let cache = show.app.project().cache_dir();
    let mut copies = std::fs::read_dir(cache)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "mp4"));
    copies.next().expect("it is converted")
}

/// A converted copy that will not open, cut short by a power cut or a disk that filled, is made
/// again, and the film waits for it.
#[test]
fn a_copy_that_will_not_open_is_made_again() {
    let Some(mut show) = Show::new("tl-broken") else {
        return;
    };
    let path = show.asset("a.mp4");
    numbered(&path, &show.codec, &even(30, 30, 1), "30/1", "mp4mux");
    show.put(vec![clip(10, &video("a.mp4"), 0, 10)]);
    let want: Vec<u32> = (0..10).collect();
    assert_eq!(show.numbers("first"), want);
    let copy = copy(&show);
    let whole = std::fs::read(&copy).unwrap();
    for (i, left) in [0, whole.len() / 2].into_iter().enumerate() {
        // Taken off and put back, so nothing of it is open.
        show.edit(vec![Change::Take(ClipId(10))]);
        for _ in 0..5 {
            show.tick();
        }
        std::fs::write(&copy, &whole[..left]).unwrap();
        show.put(vec![clip(10, &video("a.mp4"), 0, 10)]);
        assert_eq!(
            show.numbers(&format!("again{i}")),
            want,
            "{}",
            show.report()
        );
    }
}

/// A converted copy with nothing in the middle of it, as one is whose machine went off before all of
/// it was on the disk, is made again.
#[test]
fn a_copy_with_a_hole_in_it_is_made_again() {
    let Some(mut show) = Show::new("tl-hole") else {
        return;
    };
    let path = show.asset("a.mp4");
    numbered(&path, &show.codec, &even(60, 30, 1), "30/1", "mp4mux");
    show.put(vec![clip(10, &video("a.mp4"), 0, 60)]);
    let want: Vec<u32> = (0..60).collect();
    assert_eq!(show.numbers("first"), want);
    let copy = copy(&show);
    let mut bytes = std::fs::read(&copy).unwrap();
    show.edit(vec![Change::Take(ClipId(10))]);
    for _ in 0..5 {
        show.tick();
    }
    let third = bytes.len() / 3;
    bytes[third..third * 3 / 2].fill(0);
    std::fs::write(&copy, &bytes).unwrap();
    show.put(vec![clip(10, &video("a.mp4"), 0, 60)]);
    assert_eq!(show.numbers("again"), want, "{}", show.report());
}

/// A film stopped half way leaves nothing behind it, and the next is whole.
#[test]
fn a_film_that_was_stopped_is_made_again_whole() {
    let Some(mut show) = Show::new("tl-stopped") else {
        return;
    };
    let path = show.asset("a.mp4");
    numbered(&path, &show.codec, &even(90, 30, 1), "30/1", "mp4mux");
    wav(
        &show.asset("a.wav"),
        (0..3 * RATE).map(|i| note(i, 300.0, 0.4)),
    );
    show.put(vec![
        clip(10, &video("a.mp4"), 0, 90),
        clip(11, &sound("a.wav"), 0, 90),
    ]);
    let whole = show.numbers("whole");
    assert_eq!(whole, (0..90).collect::<Vec<_>>());
    for (i, format) in [Format::PngSequence, Format::Video, Format::Gif]
        .into_iter()
        .enumerate()
    {
        for after in [0, 1, 30] {
            let film = show.start(&format!("stopped{i}-{after}.x"), format);
            while show.app.render_progress().is_none_or(|p| p.written < after)
                && show.app.rendering()
            {
                show.tick();
            }
            show.app.cancel_render();
            let outcome = show.finish();
            assert_eq!(outcome, Outcome::Canceled, "{format:?} after {after}");
            assert!(!film.with_extension("part").exists());
        }
        assert_eq!(show.numbers(&format!("after{i}")), whole);
    }
    let film = show.sound("after.mp4");
    assert!((film.len() as i64 - 3 * RATE as i64).abs() < 1600);
}

/// A file that is not there, one that no decoder reads and a sound that is no sound are left out
/// of the film, which ends.
#[test]
fn a_film_of_files_that_are_gone_ends() {
    let Some(mut show) = Show::new("tl-gone") else {
        return;
    };
    let path = show.asset("a.mp4");
    numbered(&path, &show.codec, &even(30, 30, 1), "30/1", "mp4mux");
    std::fs::write(show.asset("text.mp4"), "this is no video").unwrap();
    std::fs::write(show.asset("text.wav"), "this is no sound").unwrap();
    show.put(vec![
        clip(10, &video("a.mp4"), 0, 5),
        clip(11, &video("gone.mp4"), 5, 5),
        clip(12, &video("text.mp4"), 10, 5),
        clip(13, &sound("gone.wav"), 0, 5),
        clip(14, &sound("text.wav"), 5, 5),
        clip(15, &video("gone too.mp4"), 15, 5),
    ]);
    show.edit(vec![Change::Range(Some((0, 15)))]);
    // It says what is not in it, in the order it would have been, and nothing past its end.
    let without = ["gone.wav", "gone.mp4", "text.wav", "text.mp4"];
    for name in ["gone.mp4", "again.mp4"] {
        let film = show.start(name, Format::Video);
        let done = Outcome::Done {
            frames: 15,
            destination: film.clone(),
            without: without.map(str::to_owned).to_vec(),
        };
        assert_eq!(show.finish(), done);
        assert!(film.exists());
    }
    show.edit(vec![Change::Range(Some((0, 4)))]);
    show.start("less.mp4", Format::Video);
    let outcome = show.finish();
    let Outcome::Done { without, .. } = &outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(*without, ["gone.wav"], "of this film and not the last");
    // The node names them.
    assert!(
        show.report()
            .contains("gone too.mp4: cannot be found, and 4 more")
    );
}

fn picture(name: &str) -> Source {
    Source::Picture(format!("assets/{name}"))
}

/// A picture with `i` on it, as [`numbered`] has.
fn bars(i: u32) -> image::RgbaImage {
    bars_in(i, SIZE)
}

fn bars_in(i: u32, size: (u32, u32)) -> image::RgbaImage {
    image::RgbaImage::from_fn(size.0, size.1, |x, _| {
        let level = if (i >> (x * 8 / size.0)) & 1 == 1 {
            235
        } else {
            16
        };
        image::Rgba([level, level, level, 255])
    })
}

/// A GIF with a number on each picture, from 1 and round again after 255, held for `delays`
/// milliseconds.
fn gif(path: &Path, size: (u32, u32), delays: &[u32]) {
    let file = std::fs::File::create(path).unwrap();
    let mut gif = image::codecs::gif::GifEncoder::new(file);
    gif.set_repeat(image::codecs::gif::Repeat::Infinite)
        .unwrap();
    for (i, ms) in delays.iter().enumerate() {
        let delay = image::Delay::from_numer_denom_ms(*ms, 1);
        let frame = image::Frame::from_parts(bars_in(i as u32 % 255 + 1, size), 0, 0, delay);
        gif.encode_frame(frame).unwrap();
    }
}

/// A GIF's frames are held for as long as each says, from the first of the timeline's frames that
/// is in it, and go round.
#[test]
fn a_gif_keeps_its_delays() {
    let Some(mut show) = Show::new("tl-gif") else {
        return;
    };
    gif(&show.asset("a.gif"), SIZE, &[100, 500, 200]);
    gif(&show.asset("b.gif"), SIZE, &[100; 10]);
    show.put(vec![
        clip(10, &picture("a.gif"), 0, 48),
        clip(11, &picture("b.gif"), 48, 45),
    ]);
    // At 30, a tenth of a second is three frames.
    let once = [vec![1; 3], vec![2; 15], vec![3; 6]].concat();
    let tenths = (0..45).map(|i| i / 3 % 10 + 1);
    let want: Vec<u32> = once.iter().chain(&once).copied().chain(tenths).collect();
    assert_eq!(show.numbers("gif"), want);
}

/// A GIF of two minutes plays to its end and round again, from anywhere in it and backward too.
#[test]
fn a_long_gif_plays_whole() {
    let Some(mut show) = Show::new("tl-long-gif") else {
        return;
    };
    let long = 1200;
    gif(&show.asset("long.gif"), (80, 60), &vec![100; long]);
    let part = |id: u32, start: i64, from: f64, speed: f64| Clip {
        from,
        speed,
        ..clip(id, &picture("long.gif"), start, 30)
    };
    show.put(vec![
        part(10, 0, 119.5, 1.0),
        part(11, 30, 100.0, 1.0),
        part(12, 60, 60.98, -1.0),
    ]);
    let want: Vec<u32> = (long - 5..long + 5)
        .chain(1000..1010)
        .chain((600..610).rev())
        .flat_map(|n| [(n % long % 255 + 1) as u32; 3])
        .collect();
    assert_eq!(show.numbers("long-gif"), want);
}

/// A picture that can be seen through is written to a sequence as it was drawn, and one with
/// nothing on it as nothing.
#[test]
fn a_picture_that_is_seen_through_stays_so() {
    let Some(mut show) = Show::new("tl-alpha") else {
        return;
    };
    let colors = [
        [200, 100, 50, 255],
        [200, 100, 50, 128],
        [10, 240, 90, 200],
        [0; 4],
    ];
    let quarter = |x: u32| colors[(x * 4 / SIZE.0) as usize];
    image::RgbaImage::from_fn(SIZE.0, SIZE.1, |x, _| image::Rgba(quarter(x)))
        .save(show.asset("a.png"))
        .unwrap();
    show.put(vec![clip(10, &picture("a.png"), 0, 2)]);
    show.put(vec![clip(11, &picture("a.png"), 4, 1)]);
    let frames = show.frames("alpha");
    for (i, frame) in frames.iter().enumerate() {
        for (quarter, color) in colors.iter().enumerate() {
            let at = ((120 * SIZE.0 + 40 + 80 * quarter as u32) * 4) as usize;
            let want = if (2..4).contains(&i) { [0; 4] } else { *color };
            for (got, want) in frame.rgba[at..at + 4].iter().zip(want) {
                assert!(
                    got.abs_diff(want) <= 2,
                    "{i} {quarter}: {:?}",
                    &frame.rgba[at..at + 4]
                );
            }
        }
    }
}

/// A clip from the middle of a file at 29.97, forward, backward, slow, fast and held, shows the
/// frame that is on at its second.
#[test]
fn a_clip_shows_its_frames_at_any_speed() {
    let Some(mut show) = Show::new("tl-speeds") else {
        return;
    };
    let path = show.asset("a.mp4");
    let codec = show.codec;
    numbered(
        &path,
        &codec,
        &even(120, 30_000, 1001),
        "30000/1001",
        "mp4mux",
    );
    show.edit(vec![Change::Fps(Fps::ntsc(30))]);
    let speeds = [1.0, -1.0, 0.25, 4.0, -0.5, -2.0, 0.0];
    let clips = speeds.iter().zip(0..).map(|(speed, k)| {
        let mut it = clip(10 + k as u32, &video("a.mp4"), k * 15, 15);
        (it.from, it.speed) = (40.0 * 1001.0 / 30_000.0, *speed);
        it
    });
    show.put(clips.collect());
    let shown = show.numbers("speeds");
    for (k, speed) in speeds.iter().enumerate() {
        for i in 0..15 {
            let on = (40.0 + speed * i as f64).floor() as u32;
            assert_eq!(shown[k * 15 + i], on, "{speed}, {i}");
        }
    }
}

/// `clip` faster and slower: over eight frames from 1 to 3, `n` of them being `n + n² / 8`; two at
/// 3; over four down to a half, `3n - 5n² / 16`; and on at that.
fn ramped(mut clip: Clip) -> Clip {
    let keys = [(0, 1.0), (8, 3.0), (10, 3.0), (14, 0.5)].map(|(at, value)| Key {
        at,
        value,
        ease: Ease::Straight,
    });
    let curve = Curve::try_from(keys.to_vec()).unwrap();
    clip.curves.insert(Knob::Speed, curve);
    clip
}

/// The frames of its file that shows from the fourth on, and from the fortieth back.
const RAMPED: [u32; 20] = [
    4, 5, 6, 8, 10, 12, 14, 17, 20, 23, 26, 28, 30, 32, 33, 33, 34, 34, 35, 35,
];
const BACK: [u32; 20] = [
    40, 38, 37, 35, 34, 31, 29, 26, 24, 21, 18, 15, 13, 11, 11, 10, 10, 9, 9, 8,
];

/// The timeline shows the same: `every_frame_of_a_ramp_shows_its_own_frame_of_the_file`.
#[test]
fn a_film_of_a_ramp_has_the_frames_that_are_shown() {
    let Some(mut show) = Show::new("tl-ramp") else {
        return;
    };
    let path = show.asset("a.mp4");
    numbered(&path, &show.codec, &even(60, 30, 1), "30/1", "mp4mux");
    let clips = [(10, 0, 4.0, 1.0), (11, 20, 40.0, -1.0)].map(|(id, start, from, speed)| {
        let mut it = clip(id, &video("a.mp4"), start, 20);
        (it.from, it.speed) = (from / 30.0, speed);
        ramped(it)
    });
    show.put(clips.to_vec());
    assert_eq!(show.numbers("ramp"), [RAMPED, BACK].concat());
}

/// A picture that starts after its sound is late by as much, and one that ends before it stands to
/// the end of the clip. The copy it plays from is good, and is kept.
#[test]
fn a_picture_shorter_than_its_sound_stands_at_both_ends() {
    let Some(mut show) = Show::new("tl-short") else {
        return;
    };
    let path = show.asset("a.mkv");
    let codec = show.codec;
    let times: Vec<u64> = even(30, 30, 1).iter().map(|t| t + 1_000_000_000).collect();
    let rest = "queue ! matroskamux name=mux \
        audiotestsrc num-buffers=144 samplesperbuffer=1000 ! audio/x-raw,rate=48000 \
        ! audioconvert ! vorbisenc ! queue ! mux. mux.";
    numbered(&path, &codec, &times, "30/1", rest);
    let mut clips = vec![
        clip(10, &video("a.mkv"), 0, 90),
        clip(11, &video("a.mkv"), 90, 60),
    ];
    clips[1].from = 1.5;
    show.put(clips);
    let on = |i: i32| (i - 30).clamp(0, 29) as u32;
    let want: Vec<u32> = (0..90).chain(45..105).map(on).collect();
    assert_eq!(show.numbers("short"), want);
    let made = |show: &Show| std::fs::metadata(copy(show)).unwrap().modified().unwrap();
    let before = made(&show);
    assert_eq!(show.numbers("again"), want);
    assert_eq!(made(&show), before);
}

/// Scrubbed hard, edited as it plays round its loop, left for another tab, and closed with files
/// still opening, over and over: nothing hangs, and nothing that was open for it stays open.
#[cfg(target_os = "linux")]
#[test]
fn a_timeline_that_is_closed_leaves_nothing_open() {
    let Some(mut show) = Show::new("tl-closed") else {
        return;
    };
    let mut seed = 1u64;
    let mut random = move |n: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005) ^ (seed >> 29) ^ 0x5bd1;
        (seed >> 33) as usize % n
    };
    let tick = |show: &mut Show| {
        show.tick();
        std::thread::sleep(Duration::from_micros(500));
    };
    let seek = |show: &mut Show, frame: usize| {
        let at = (frame as f64 + 0.5) / 30.0;
        show.app.transport(Transport::Seek(at));
    };
    let open = || std::fs::read_dir("/proc/self/fd").unwrap().count();
    let home = show.root.clone();
    for k in 0..5 {
        let video = home.join(format!("{k}.mp4"));
        let times = even(60 + k, 30, 1);
        numbered(&video, &show.codec, &times, "30/1", "mp4mux");
        let hertz = 200.0 + 50.0 * k as f64;
        wav(
            &video.with_extension("wav"),
            (0..2 * RATE).map(|i| note(i, hertz, 0.2)),
        );
    }
    let mut closed = Vec::new();
    for round in 0..6 {
        let root = home.join(format!("p{round}"));
        show.app.new_project(root.clone());
        std::fs::create_dir_all(root.join("assets")).unwrap();
        for name in (0..5).flat_map(|k| [format!("{k}.mp4"), format!("{k}.wav")]) {
            std::fs::copy(home.join(&name), root.join("assets").join(name)).unwrap();
        }
        show.app.add_workspace(WorkspaceKind::Timeline);
        let on = show.app.active_workspace().unwrap();
        show.node = show.app.graph().timeline_on(on).unwrap().0;
        show.edit(vec![Change::Frame(SIZE.0, SIZE.1), Change::Looping(true)]);
        let clips = (0..20usize).flat_map(|k| {
            let (id, start) = (10 + k as u32, k as i64 * 10);
            let mut seen = clip(id, &video(&format!("{}.mp4", k % 5)), start, 10);
            seen.from = (k * 7 % 50) as f64 / 30.0;
            seen.speed = [1.0, -1.0, 0.5, 2.0][k % 4];
            let mut heard = clip(id + 20, &sound(&format!("{}.wav", k % 5)), start, 10);
            heard.speed = [1.0, 1.25, 0.8, -1.0][k % 4];
            [seen, heard]
        });
        show.put(clips.collect());
        // Some rounds wait for the conversions and some do not.
        for _ in 0..[0, 40, 300][round % 3] {
            tick(&mut show);
        }
        for _ in 0..60 {
            seek(&mut show, random(200));
            tick(&mut show);
        }
        seek(&mut show, 190);
        for i in 0..60 {
            if i % 10 == 0 {
                let timeline = show.timeline();
                let row = &timeline.rows[random(2)];
                let mut clip = row.clips[random(20)].clone();
                clip.speed = 0.5 + 0.5 * random(4) as f64;
                show.edit(vec![Change::Put { row: row.id, clip }]);
            }
            tick(&mut show);
        }
        show.app.add_workspace(WorkspaceKind::Video);
        tick(&mut show);
        let tab = supersilvia::project::Active::Workspace(on);
        show.app.activate(tab);
        for _ in 0..random(10) {
            tick(&mut show);
        }
        // After the first the libraries have what they keep open.
        if round == 0 || round == 5 {
            show.app.new_project(home.join(format!("after{round}")));
            for _ in 0..200 {
                show.tick();
                std::thread::sleep(Duration::from_millis(5));
            }
            closed.push(open());
        }
    }
    assert!(closed[1] <= closed[0] + 4, "{closed:?}");
}

/// Forty clips over each other, twenty of them videos, each a frame shorter than the one under it:
/// what is seen is the one on top, frame after frame, however many there are.
#[test]
fn forty_clips_over_each_other_show_the_one_on_top() {
    let Some(mut show) = Show::new("tl-forty") else {
        return;
    };
    let one = show.root.join("one.mp4");
    numbered(&one, &show.codec, &even(60, 30, 1), "30/1", "mp4mux");
    for i in 1..=40u32 {
        let (row, length) = (RowId(100 + i), i64::from(42 - i));
        let mut it = if i % 2 == 0 {
            let name = format!("{i}.mp4");
            std::fs::copy(&one, show.asset(&name)).unwrap();
            clip(1000 + i, &video(&name), 0, length)
        } else {
            let name = format!("{i}.png");
            bars(i).save(show.asset(&name)).unwrap();
            clip(1000 + i, &picture(&name), 0, length)
        };
        // Held on the frame of its own number.
        (it.from, it.speed) = (f64::from(i) / 30.0, 0.0);
        let under = Row::new(row, RowKind::Picture);
        show.edit(vec![
            Change::AddRow { row: under, at: 0 },
            Change::Put { row, clip: it },
        ]);
    }
    let want: Vec<u32> = (1..=40).rev().collect();
    assert_eq!(show.numbers("forty")[1..], want);
}

/// A film of clips at all speeds, sounds that overlap and keep their pitch, words and a GIF is the
/// same twice, to the byte, with the timeline scrubbed and played in between and on a deck.
#[test]
fn a_film_is_the_same_however_it_was_played_before() {
    let Some(mut show) = Show::new("tl-same") else {
        return;
    };
    let path = show.asset("a.mp4");
    numbered(&path, &show.codec, &even(90, 30, 1), "30/1", "mp4mux");
    wav(
        &show.asset("a.wav"),
        (0..3 * RATE).map(|i| note(i, 300.0, 0.7)),
    );
    let mut clips = Vec::new();
    for (k, speed) in [1.0, -1.0, 0.37, 2.5, 1.0].into_iter().enumerate() {
        let (id, start) = (10 + k as u32, k as i64 * 12);
        let mut seen = clip(id, &video("a.mp4"), start, 12);
        let mut heard = clip(id + 10, &sound("a.wav"), start, 14);
        (seen.from, seen.speed) = (1.3, speed);
        (heard.from, heard.speed) = (1.3, speed);
        heard.length = if k == 4 { 12 } else { 14 };
        clips.extend([seen, heard]);
    }
    show.put(clips);
    let words = Source::Text(Words::new("one two three"));
    let (row, over) = (RowId(90), Row::new(RowId(90), RowKind::Picture));
    show.edit(vec![
        Change::AddRow { row: over, at: 0 },
        Change::Put {
            row,
            clip: clip(50, &words, 5, 40),
        },
    ]);
    let made = |show: &mut Show, name: &str| {
        let frames: Vec<Vec<u8>> = show.frames(name).into_iter().map(|f| f.rgba).collect();
        (frames, show.sound(&format!("{name}.mp4")))
    };
    let first = made(&mut show, "first");
    assert_eq!(first.0.len(), 60);
    for i in 0..150 {
        if i % 3 == 0 && i < 90 {
            let at = f64::from(i * 7 % 60) / 30.0;
            show.app.transport(Transport::Seek(at));
        }
        show.tick();
        std::thread::sleep(Duration::from_millis(1));
    }
    show.app.show_on(Channel::A, show.node);
    let second = made(&mut show, "second");
    for (i, (one, two)) in first.0.iter().zip(&second.0).enumerate() {
        assert!(one == two, "frame {i}");
    }
    assert_eq!(first.0.len(), second.0.len());
    assert!(first.1 == second.1, "the sound");
}

/// A video that can be seen through: red with a hard edge, blue from clear to solid down the
/// picture, and a yellow disc, over nothing. Every clear pixel is green, which is never to be seen.
fn seen_through((width, height): (u32, u32), (x, y): (u32, u32)) -> [u8; 4] {
    let part = width / 4;
    let (from_middle, down) = (x.abs_diff(part * 7 / 2), y.abs_diff(height / 2));
    match x {
        x if (part + 1..part * 2 - 9).contains(&x) => [255, 0, 0, 255],
        x if (part * 2..part * 3 - 7).contains(&x) => [0, 0, 255, (y * 255 / (height - 1)) as u8],
        _ if from_middle.pow(2) + down.pow(2) < (part * 2 / 5).pow(2) => [255, 255, 0, 255],
        _ => [0, 255, 0, 0],
    }
}

/// Ten frames of it, uncompressed, in a Matroska file.
fn clear_film(path: &Path, size: (u32, u32)) {
    let pipeline = gst::parse::launch(&format!(
        "appsrc name=src format=time caps=video/x-raw,format=RGBA,width={},height={},framerate=30/1 \
         ! videoconvert ! video/x-raw,format=AYUV ! matroskamux ! filesink location=\"{}\"",
        size.0,
        size.1,
        path.display()
    ))
    .unwrap();
    let bin = pipeline.clone().downcast::<gst::Pipeline>().unwrap();
    let src = bin.by_name("src").unwrap();
    let src = src.downcast::<gst_app::AppSrc>().unwrap();
    src.set_max_bytes(0);
    let bytes: Vec<u8> = (0..size.0 * size.1)
        .flat_map(|p| seen_through(size, (p % size.0, p / size.0)))
        .collect();
    for i in 0..10u64 {
        let mut buffer = gst::Buffer::from_slice(bytes.clone());
        let at = |i: u64| gst::ClockTime::from_nseconds(i * 1_000_000_000 / 30);
        let reference = buffer.get_mut().unwrap();
        reference.set_pts(at(i));
        reference.set_duration(at(i + 1) - at(i));
        src.push_buffer(buffer).unwrap();
    }
    src.end_of_stream().unwrap();
    ended(&pipeline);
}

/// How far a picture of it is from what it should be over `under`: the mean of all, and what part
/// of its pixels is more than a tenth off.
fn off(size: (u32, u32), rgba: &[u8], under: [u8; 3]) -> (f64, f64) {
    let over = |pixel: [u8; 4]| {
        let a = f64::from(pixel[3]) / 255.0;
        let mix = |c: usize| f64::from(pixel[c]) * a + f64::from(under[c]) * (1.0 - a);
        [mix(0), mix(1), mix(2)]
    };
    let far: Vec<f64> = (0..)
        .zip(rgba.as_chunks::<4>().0)
        .map(|(p, got)| {
            let want = over(seen_through(size, (p % size.0, p / size.0)));
            let off = over(*got).into_iter().zip(want);
            off.map(|(got, want)| (got - want).abs())
                .fold(0.0, f64::max)
        })
        .collect();
    let mean = far.iter().sum::<f64>() / far.len() as f64;
    let count = far.iter().filter(|off| **off > 25.5).count();
    (mean, count as f64 / far.len() as f64)
}

/// The most of a color that is not there, over black, among the red and the blue shape's pixels and
/// all those about them: what a rim would be.
fn rim(size: (u32, u32), rgba: &[u8]) -> u8 {
    let part = size.0 / 4;
    let of = |p: u32, [r, g, b, _]: [u8; 4]| match p % size.0 {
        x if x < part * 2 - 4 => g.max(b),
        x if (part * 2 - 4..part * 3 - 3).contains(&x) => r.max(g),
        _ => b,
    };
    let each = (0..).zip(rgba.as_chunks::<4>().0);
    each.map(|(p, pixel)| of(p, *pixel)).max().unwrap()
}

/// It is as clear on a timeline and in an export as in its file, whichever way up it is, played
/// either way or held, and over black, white or a strong color has no rim of anything else.
#[test]
fn a_video_that_is_seen_through_stays_so() {
    let Some(mut show) = Show::new("tl-clear-video") else {
        return;
    };
    for (name, size) in [("wide.mkv", (320, 240)), ("tall.mkv", (240, 320))] {
        clear_film(&show.asset(name), size);
        show.edit(vec![Change::Frame(size.0, size.1)]);
        let clips = [1.0, -1.0, 0.0].into_iter().zip(0..).map(|(speed, k)| {
            let mut it = clip(10 + k as u32, &video(name), k * 2, 2);
            (it.from, it.speed) = (0.2, speed);
            it
        });
        show.put(clips.collect());
        for (i, frame) in show.frames(name).iter().enumerate() {
            assert_eq!((frame.width, frame.height), size);
            let rim = rim(size, &frame.rgba);
            assert!(
                rim < 20,
                "{name}, frame {i}: {rim} of a color that is not there"
            );
            for under in [[0; 3], [255; 3], [0, 255, 0], [255, 0, 255]] {
                let (mean, far) = off(size, &frame.rgba, under);
                // The encoder's own loss, which is on the very edge of the matte.
                assert!(
                    mean < 2.5 && far < 0.01,
                    "{name}, frame {i}, over {under:?}: {mean:.2} on average, {far:.4} far off"
                );
            }
        }
    }
}

/// Its card and the pictures along its row are as clear as it is, the latter made with its converted
/// copy at hand, and a Video node hands its matte on with it.
#[test]
fn what_shows_a_video_that_is_seen_through_shows_it_so() {
    let Some(mut show) = Show::new("tl-clear-card") else {
        return;
    };
    let (path, size) = (show.asset("wide.mkv"), (320, 240));
    clear_film(&path, size);
    let video = show.app.apply(Command::AddNode {
        slug: "video",
        at: eframe::egui::Pos2::ZERO,
        workspace: show.app.graph().default_workspace(),
    });
    video.unwrap();
    let nodes = show.app.graph().iter();
    let node = { nodes }.map(|(id, _)| id).max().unwrap();
    show.app
        .apply(Command::SetOption {
            node,
            key: "file",
            value: path.display().to_string(),
        })
        .unwrap();
    let port = supersilvia::graph::PortRef::new(node, "frame");
    let deadline = Instant::now() + Duration::from_secs(60);
    let frame = loop {
        show.app.tick(1.0 / 60.0);
        if let Some(frame) = show.app.frame(port)
            && frame.width > 2
        {
            break Arc::clone(frame);
        }
        assert!(Instant::now() < deadline, "no frame within a minute");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!((frame.width, frame.height), size);
    let Pixels::Mapped(mapped) = &frame.pixels else {
        panic!("its bytes: {:?}", frame.pixels);
    };
    assert_eq!(mapped.layout, Layout::Nv12AndMatte(Matte::Under));

    let cache = show.root.join("cache");
    let copy = std::fs::read_dir(&cache)
        .unwrap()
        .map(|e| e.unwrap().path());
    let copy = { copy }.find(|p| p.extension().is_some_and(|e| e == "mp4"));
    let shape = look::shape(&path, Kind::Clip).unwrap().unwrap();
    assert_eq!(shape.size, Some(size));
    let strip = strip::at(
        &cache,
        &path,
        (Kind::Clip, &shape),
        copy.as_deref(),
        &|| false,
    );
    let card = look::poster(&cache, &path, Kind::Clip).unwrap();
    for (what, image, (width, height)) in [
        ("the strip", &strip.unwrap().1, (85, 64)),
        ("the card", &card, (card.width, card.height)),
    ] {
        // The middle of the red shape, of the blue one a quarter down, and of nothing.
        for ((x, y), want) in [
            ((118, 120), [255, 0, 0, 255]),
            ((196, 60), [0, 0, 255, 64]),
            ((40, 120), [0, 255, 0, 0]),
        ] {
            let at = (y * height / 240 * image.width + x * width / 320) as usize;
            let got = image.rgba.as_chunks::<4>().0[at];
            let near = got
                .iter()
                .zip(want)
                .all(|(got, want)| got.abs_diff(want) < 12);
            assert!(near, "{what} at {x}, {y} is {got:?} and not {want:?}");
        }
    }
}
