// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 2: a timeline rendered, by the whole `App` on the GPU. Its project has never been
//! played, so the film has to wait for the conversion of its video, the words drawn for it, the
//! decode of its sounds and the grains of the one that keeps its pitch.
//!
//! One at a time, since every file being made listens to the one mix the process has.

#[path = "common/gpu.rs"]
mod gpu;

mod common;

use common::{add_on, connect};
use gstreamer as gst;
use gstreamer::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use supersilvia::app::render::{Format, Outcome, RenderSettings};
use supersilvia::audio::tape::Takes;
use supersilvia::clock::Warmup;
use supersilvia::command::Seed;
use supersilvia::graph::{ControlValue, LayoutMode, NodeId, PortRef, Value, WorkspaceKind};
use supersilvia::maininput::AudioSource;
use supersilvia::nodes::automationrow;
use supersilvia::timeline::edit::{Change, Edit};
use supersilvia::timeline::words::Words;
use supersilvia::timeline::{Clip, ClipId, RowId, RowKind, Source};
use supersilvia::ui::maininput::MainInputAction;
use supersilvia::video::clip::Codec;
use supersilvia::{App, Command};

const RATE: usize = 48_000;
const FRAMES: u32 = 30;

/// A project with one timeline, 160x120 at 30, of a video, a patch that builds on its own last
/// frame, words, and two notes, the second at twice its speed.
struct Project {
    app: App,
    timeline: NodeId,
    root: PathBuf,
    _alone: MutexGuard<'static, ()>,
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Project {
    /// `None` where this machine has no codec to convert a video with.
    fn cold(name: &str) -> Option<Self> {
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
        let assets = root.join("assets");
        std::fs::create_dir_all(&assets).unwrap();
        ball(&assets.join("ball.mp4"), &codec);
        note(&assets.join("low.wav"), 300.0);
        note(&assets.join("high.wav"), 500.0);

        let patches = app.active_workspace().expect("a project opens with one");
        let echo = echo(&mut app, patches);
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().expect("a new tab shows");
        let (node, timeline) = app.graph().timeline_on(on).expect("born holding one");
        let row = |kind| timeline.rows.iter().find(|r| r.kind == kind).unwrap().id;
        let (pictures, sounds) = (row(RowKind::Picture), row(RowKind::Sound));
        let mut over = timeline.rows[0].clone();
        (over.id, over.clips) = (RowId(90), Vec::new());
        let video = Source::Video("assets/ball.mp4".into());
        let sound = |name: &str| Source::Sound(format!("assets/{name}.wav"));
        let put = |row, id, source, (start, length), (from, speed): (i64, f64)| {
            let mut clip = Clip::new(ClipId(id), source, start, length);
            (clip.from, clip.speed) = (from as f64 / 30.0, speed);
            Change::Put { row, clip }
        };
        let changes = vec![
            Change::Frame(160, 120),
            Change::AddRow { row: over, at: 0 },
            put(pictures, 100, video.clone(), (0, 8), (10, 1.0)),
            put(pictures, 101, video, (8, 8), (17, -1.0)),
            put(pictures, 102, Source::Output(echo), (16, 14), (0, 1.0)),
            put(
                RowId(90),
                103,
                Source::Text(Words::new("hello")),
                (20, 10),
                (0, 1.0),
            ),
            put(sounds, 104, sound("low"), (0, 15), (0, 1.0)),
            put(sounds, 105, sound("high"), (15, 15), (0, 2.0)),
        ];
        let edit = Edit::new("Edit", changes);
        app.apply(Command::EditTimeline { node, edit }).unwrap();
        Some(Self {
            app,
            timeline: node,
            root,
            _alone: alone,
        })
    }

    /// Play it live for some ticks, which leaves everything it plays somewhere else.
    fn play(&mut self, ticks: u32) {
        self.app.transport(supersilvia::transport::Command::Play);
        for _ in 0..ticks {
            self.app.publish_plan();
            self.app.tick(1.0 / 60.0);
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    fn render(&mut self, name: &str, format: Format, sound: Option<Takes>) -> PathBuf {
        self.render_after(Warmup::Run(10), name, format, sound)
    }

    fn render_after(
        &mut self,
        warmup: Warmup,
        name: &str,
        format: Format,
        sound: Option<Takes>,
    ) -> PathBuf {
        let destination = self.root.join(name);
        let settings = RenderSettings {
            fps: 30.0,
            frames: FRAMES,
            warmup,
            supersample: 1,
            format,
            sound,
            destination: destination.clone(),
        };
        self.app.start_render(self.timeline, &settings).unwrap();
        let deadline = Instant::now() + Duration::from_secs(120);
        while self.app.rendering() {
            let report = || self.app.cpu_report(self.timeline);
            assert!(Instant::now() < deadline, "never finished: {}", report());
            self.app.publish_plan();
            self.app.tick(1.0 / 60.0);
            std::thread::sleep(Duration::from_millis(1));
        }
        let outcome = self.app.render_outcome();
        assert!(
            matches!(outcome, Some(Outcome::Done { frames: FRAMES, .. })),
            "{outcome:?}"
        );
        destination
    }

    fn pictures(&mut self, name: &str) -> Vec<Vec<u8>> {
        self.pictures_after(Warmup::Run(10), name)
    }

    fn pictures_after(&mut self, warmup: Warmup, name: &str) -> Vec<Vec<u8>> {
        let into = self.render_after(warmup, name, Format::PngSequence, None);
        let read = |i| supersilvia::video::png::read(&into.join(format!("{i:05}.png"))).unwrap();
        (0..FRAMES).map(|i| read(i).rgba).collect()
    }
}

/// A patch that mixes a noise into its own last frame, drawn a little larger.
fn echo(app: &mut App, on: supersilvia::graph::WorkspaceId) -> NodeId {
    let [noise, zoom, mix, out] = ["perlin", "zoom", "mix", "output"].map(|s| add_on(app, s, on));
    connect(app, (out, "frame"), (zoom, "input"));
    connect(app, (zoom, "output"), (mix, "a"));
    connect(app, (noise, "color"), (mix, "b"));
    connect(app, (mix, "output"), (out, "input"));
    for (node, key, value) in [(zoom, "zoom", 1.05), (mix, "amount", 0.2)] {
        let value = ControlValue::Float(value);
        app.apply(Command::SetControl { node, key, value }).unwrap();
    }
    out
}

/// A second of a ball that moves, 30 frames.
fn ball(path: &Path, codec: &Codec) {
    let description = format!(
        "videotestsrc pattern=ball num-buffers=30 \
         ! video/x-raw,width=320,height=240,framerate=30/1 ! videoconvert \
         ! {} ! mp4mux ! filesink location=\"{}\"",
        codec.encode_chain(),
        path.display()
    );
    let pipeline = gst::parse::launch(&description).unwrap();
    supersilvia::platform::video::one_display(&pipeline);
    pipeline.set_state(gst::State::Playing).unwrap();
    let end = pipeline.bus().unwrap().timed_pop_filtered(
        gst::ClockTime::from_seconds(30),
        &[gst::MessageType::Eos, gst::MessageType::Error],
    );
    pipeline.set_state(gst::State::Null).unwrap();
    assert!(matches!(end.unwrap().view(), gst::MessageView::Eos(_)));
}

/// Two seconds of one note.
fn note(path: &Path, hertz: f64) {
    let each = |i: usize| {
        let at = std::f64::consts::TAU * hertz * i as f64 / RATE as f64;
        let s = (at.sin() * 12_000.0) as i16;
        [s, s].map(i16::to_le_bytes).concat()
    };
    let data: Vec<u8> = (0..2 * RATE).flat_map(each).collect();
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
    let sink = sink.downcast::<gstreamer_app::AppSink>().unwrap();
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

/// How many times a second `sound` goes from under zero to over it.
fn pitch(sound: &[f32]) -> f64 {
    let ups = sound.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0);
    ups.count() as f64 * RATE as f64 / sound.len() as f64
}

/// **A project that was never played renders whole, and the same every time**: again in the same
/// app, from wherever playing it left things, and again in a new one.
#[test]
fn a_timeline_renders_the_same_from_cold_and_from_anywhere() {
    let Some(mut project) = Project::cold("tl-render") else {
        return;
    };
    let cold = project.pictures("cold");
    for i in 0..8 {
        assert!(cold[i] == cold[15 - i], "frame {i} is there and back");
    }
    for i in (0..29).filter(|i| *i != 7) {
        assert!(cold[i] != cold[i + 1], "nothing stands still at {i}");
    }
    project.play(45);
    let warm = project.pictures("warm");
    drop(project);
    let mut other = Project::cold("tl-render-other").expect("as the first was");
    other.play(3);
    let again = other.pictures("again");
    for i in 0..FRAMES as usize {
        assert!(cold[i] == warm[i], "frame {i} differs once it has played");
        assert!(cold[i] == again[i], "frame {i} differs in another app");
    }
}

/// **A film is the same with a patch made of each of its clips**, to a rounding: a video of another
/// shape than the frame, there and back across a cut, and words. And it is the same film twice.
#[test]
fn a_film_is_the_same_with_patches_made_of_its_clips() {
    let Some(mut project) = Project::cold("tl-patched") else {
        return;
    };
    let node = project.timeline;
    let edit = Edit::new("Edit", vec![Change::Frame(160, 90)]);
    let framed = Command::EditTimeline { node, edit };
    project.app.apply(framed).unwrap();
    let bare = project.pictures("bare");
    for (clip, size) in [(100, (320, 240)), (101, (320, 240)), (103, (160, 90))] {
        let seed = Seed::Clip {
            timeline: node,
            clip: ClipId(clip),
            size,
        };
        let patch = Command::AddWorkspace {
            name: format!("Patch {clip}"),
            kind: WorkspaceKind::Video,
            layout: LayoutMode::Canvas,
            seed,
        };
        project.app.apply(patch).unwrap();
    }
    let patched = project.pictures("patched");
    for (i, (bare, patched)) in bare.iter().zip(&patched).enumerate() {
        let most = bare.iter().zip(patched).map(|(a, b)| a.abs_diff(*b)).max();
        assert!(most <= Some(1), "frame {i} is {most:?} off");
    }
    project.play(20);
    let again = project.pictures("patched again");
    for i in 0..FRAMES as usize {
        assert!(patched[i] == again[i], "frame {i} of a second film");
    }
}

/// **A number a row moves is the same on every frame of a film as its keys have it**, from cold and
/// after it was played: each frame is the one there is with the number put there by hand and no row.
#[test]
fn a_row_moves_its_number_in_a_film_as_its_keys_have_it() {
    let Some(mut project) = Project::cold("tl-automation") else {
        return;
    };
    let node = project.timeline;
    let app = &mut project.app;
    let patches = app.graph().default_workspace();
    let [noise, board, mix, out] =
        ["perlin", "checkerboard", "mix", "output"].map(|s| add_on(app, s, patches));
    connect(app, (noise, "color"), (mix, "a"));
    connect(app, (board, "output"), (mix, "b"));
    connect(app, (mix, "output"), (out, "input"));
    // Over all of the film.
    let mut row = app.graph().get(node).unwrap().timeline().unwrap().rows[0].clone();
    let clip = Clip::new(ClipId(110), Source::Output(out), 0, 30);
    (row.id, row.clips) = (RowId(91), vec![clip]);
    let edit = Edit::new("Edit", vec![Change::AddRow { row, at: 0 }]);
    app.apply(Command::EditTimeline { node, edit }).unwrap();

    let to = PortRef::new(mix, "amount");
    let (timeline, at) = (node, 0);
    let automate = Command::Automate { to, timeline, at };
    app.apply(automate).unwrap();
    let (row, held) = app.graph().automation_of(node).next().unwrap();
    let mut held = held.clone();
    held.keys.put(0, 0.0);
    held.keys.put(29, 1.0);
    let (key, value) = (automationrow::KEYS, Value::Automation(held.clone()));
    let node = row;
    app.apply(Command::SetValue { node, key, value }).unwrap();

    let cold = project.pictures("cold");
    project.play(20);
    let warm = project.pictures("warm");
    for i in 0..FRAMES as usize {
        assert!(cold[i] == warm[i], "frame {i} differs once it has played");
    }
    let nodes = vec![row];
    let app = &mut project.app;
    app.apply(Command::RemoveNodes(nodes)).unwrap();
    for i in [0, 9, 20, 29] {
        let value = ControlValue::Float(held.at(f64::from(i)));
        let (node, key) = (mix, "amount");
        let by_hand = Command::SetControl { node, key, value };
        project.app.apply(by_hand).unwrap();
        let by_hand = project.pictures(&format!("by hand {i}"));
        let i = i as usize;
        assert!(by_hand[i] == cold[i], "frame {i}");
        assert!(by_hand[i] != cold[(i + 5) % 30], "the number is seen");
    }
}

/// **A timeline exported and imported is the same film**, to the byte and to the sample: a patch it
/// plays, a patch a clip is shown through, a video there and back, words over them and two notes, in
/// a project where every node has another number and nothing has been played.
#[test]
fn a_timeline_is_the_same_film_in_another_project() {
    let Some(mut project) = Project::cold("tl-sent") else {
        return;
    };
    let on = project.app.active_workspace().unwrap();
    let plain = project.pictures("plain");
    let seed = Seed::Clip {
        timeline: project.timeline,
        clip: ClipId(100),
        size: (320, 240),
    };
    let glass = Command::AddWorkspace {
        name: "Glass".to_owned(),
        kind: WorkspaceKind::Video,
        layout: LayoutMode::Canvas,
        seed,
    };
    project.app.apply(glass).unwrap();
    let app = &mut project.app;
    let glass = app.graph().workspaces().iter().find(|w| w.name == "Glass");
    let glass = glass.unwrap().id;
    let on_glass = |slug: &str| {
        let mut nodes = app.graph().on_workspace(glass);
        nodes.find(|(_, n)| n.def.slug == slug).unwrap().0
    };
    // What the patch does is seen: it turns its clip over.
    let (clip, output) = (on_glass("clip"), on_glass("output"));
    let invert = add_on(app, "invert", glass);
    connect(app, (clip, "frame"), (invert, "input"));
    connect(app, (invert, "output"), (output, "input"));
    let was = project.pictures("sent");
    let sound = Some(Takes::Timeline(project.timeline));
    let was_heard = heard(&project.render("sent.mp4", Format::Video, sound));
    assert!(
        plain[0] != was[0] && plain[9] == was[9],
        "the patch is seen"
    );

    let out = project.root.join("out");
    let report = project
        .app
        .project()
        .export_workspace(project.app.graph(), on, &out);
    let report = report.unwrap();
    assert_eq!((report.patches, report.assets.len()), (2, 3));

    let mut app = App::headless();
    app.attach_gpu_on(gpu::gpu());
    app.new_project(project.root.join("second"));
    // So that no node has the number it had.
    let first = app.graph().default_workspace();
    echo(&mut app, first);
    app.import_workspace_file(&report.file);
    let on = app.active_workspace().unwrap();
    let (node, _) = app.graph().timeline_on(on).expect("it is in front");
    assert_ne!(node, project.timeline);
    (project.app, project.timeline) = (app, node);
    let is = project.pictures("come");
    for i in 0..FRAMES as usize {
        assert!(was[i] == is[i], "frame {i} is another in another project");
    }
    let sound = Some(Takes::Timeline(node));
    let is_heard = heard(&project.render("come.mp4", Format::Video, sound));
    assert!(was_heard == is_heard && was_heard.iter().any(|s| s.abs() > 0.1));
}

/// **A film has the timeline's sound from its first frame**, a clip at twice its speed at the
/// pitch it was recorded; and the Main Input listening to the timeline has the same.
#[test]
fn a_film_has_the_timelines_sound() {
    let Some(mut project) = Project::cold("tl-film") else {
        return;
    };
    let takes = Some(Takes::Timeline(project.timeline));
    let film = project.render("cold.mp4", Format::Video, takes);
    let sound = heard(&film);
    let length = sound.len() as f64 / RATE as f64;
    assert!((length - 1.0).abs() < 1.0 / 30.0, "{length} s");
    // Half a second of each note, less the edges, where a decoder may be early.
    let halves = [(300.0, 2000..22_000), (500.0, 26_000..46_000)];
    for (hertz, part) in halves {
        let part = &sound[part];
        let got = pitch(part);
        assert!((got - hertz).abs() < 3.0, "{got} for {hertz}");
        // 12000 of 32768 at its top is 0.259 on the whole.
        let power: f32 = part.iter().map(|s| s * s).sum();
        let loud = (power / part.len() as f32).sqrt();
        assert!((loud - 0.259).abs() < 0.03, "{hertz}: {loud}");
    }
    let listen = MainInputAction::SetAudio(AudioSource::Timeline);
    project.app.handle_main_input(listen);
    project.play(10);
    let through = project.render("main.mp4", Format::Video, Some(Takes::Main));
    let through = heard(&through);
    assert_eq!(through.len(), sound.len());
    let apart = through.iter().zip(&sound).map(|(a, b)| (a - b).abs());
    assert!(apart.fold(0.0, f32::max) < 1e-3, "the same sound");
}

/// **A loop begins as it ends**: a patch that remembers has been round once, so the first frame
/// has what the last left it, and the last is what it was. The sound is the same either way.
#[test]
fn a_loop_goes_round_once_before_it_is_kept() {
    let Some(mut project) = Project::cold("tl-round") else {
        return;
    };
    let app = &mut project.app;
    let timeline = app.graph().get(project.timeline).unwrap();
    let timeline = timeline.timeline().unwrap();
    let echo = timeline.clip(ClipId(102)).unwrap().source.clone();
    let clip = Clip::new(ClipId(110), echo, 0, i64::from(FRAMES));
    let row = RowId(90);
    let words = Change::Take(ClipId(103));
    let changes = vec![words, Change::Put { row, clip }, Change::Looping(true)];
    let edit = Edit::new("Edit", changes);
    let node = project.timeline;
    app.apply(Command::EditTimeline { node, edit }).unwrap();
    let asked = project.app.render_settings_of(node).unwrap().warmup;
    assert_eq!(asked, Warmup::Round(300));

    let black = project.pictures_after(Warmup::Black, "black");
    let round = project.pictures_after(asked, "round");
    let light = |picture: &[u8]| {
        let colors = picture.as_chunks::<4>().0.iter().flat_map(|p| &p[..3]);
        colors.map(|c| f64::from(*c)).sum::<f64>() / (picture.len() / 4 * 3) as f64
    };
    let (first, begun) = (light(&round[0]), light(&black[0]));
    assert!(
        first > begun * 3.0,
        "{first} after a round, {begun} from black"
    );
    let last = FRAMES as usize - 1;
    let far = round[last].iter().zip(&black[last]);
    let far = far.map(|(a, b)| a.abs_diff(*b)).max();
    assert!(far <= Some(2), "the last frame is {far:?} away");

    let takes = Some(Takes::Timeline(node));
    let [plain, round] = [(Warmup::Black, "plain.mp4"), (asked, "round.mp4")]
        .map(|(warmup, name)| heard(&project.render_after(warmup, name, Format::Video, takes)));
    assert_eq!(plain.len(), round.len());
    let far = plain.iter().zip(&round).map(|(a, b)| (a - b).abs());
    let far = far.fold(0.0, f32::max);
    assert!(far < 0.01, "a sample is {far} away");
}
