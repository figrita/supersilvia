// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 2: the sound in a file. A Main Input plays a track of clicks, each on a moment of its
//! own and louder on the left; an Output is rendered and recorded; and the file is read back as
//! any player reads it. What is held is where the clicks land, which side they are on, and that
//! the sound is as long as the picture.
//!
//! One at a time, since every file being made listens to the one mix the process has.

#[path = "common/gpu.rs"]
mod gpu;
#[path = "common/media.rs"]
mod media;

mod common;

use emath::Pos2;
use media::{RATE, heard, loudest, wav};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use supersilvia::app::render::{Format, Outcome, RenderSettings};
use supersilvia::audio::Track;
use supersilvia::audio::tape::Takes;
use supersilvia::clock::Warmup;
use supersilvia::graph::{ControlValue, NodeId, PortRef, Value, WorkspaceKind};
use supersilvia::maininput::AudioSource;
use supersilvia::timeline::edit::{Change, Edit};
use supersilvia::timeline::{Clip, ClipId, RowKind, Source};
use supersilvia::ui::maininput::MainInputAction;
use supersilvia::{App, Command};

fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Six seconds of stereo with a click every half second from the first quarter on, half as loud on
/// the right.
fn clicks(path: &Path) {
    let samples = (0..RATE * 6).map(|i| {
        let into = (i + RATE / 4) % (RATE / 2);
        let swing = if into % 8 < 4 { 1.0 } else { -1.0 };
        let left = if into < 240 { 24_000.0 * swing } else { 0.0 };
        [left as i16, (left * 0.5) as i16]
    });
    wav(path, samples);
}

/// A checkerboard into an Output, with the clicks on the Main Input, its sound read.
fn patch(name: &str) -> (App, NodeId, PathBuf) {
    let root = std::env::temp_dir().join(format!("supersilvia-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut app = App::headless();
    app.attach_gpu_on(gpu::gpu());
    app.new_project(root.clone());
    std::fs::create_dir_all(root.join("assets")).unwrap();
    clicks(&root.join("assets/clicks.wav"));
    let mut add = |slug| {
        app.apply(Command::AddNode {
            slug,
            at: Pos2::ZERO,
            workspace: app.graph().default_workspace(),
        })
        .unwrap();
        app.graph().iter().map(|(id, _)| id).max().unwrap()
    };
    let (from, out) = (add("checkerboard"), add("output"));
    app.apply(Command::Connect {
        from: PortRef::new(from, "output"),
        to: PortRef::new(out, "input"),
    })
    .unwrap();
    app.handle_main_input(MainInputAction::SetAudio(AudioSource::File {
        asset: "assets/clicks.wav".to_string(),
    }));
    app.push_inputs();
    for _ in 0..60 {
        app.publish_plan();
        app.tick(1.0 / 60.0);
        std::thread::sleep(Duration::from_millis(5));
    }
    (app, out, root)
}

/// How much sooner this machine's decoder has a sound than the file does. FAAD drops the first
/// 1024 samples of any AAC, a film's or anyone's; libav's, where it is, is taken before it.
fn early() -> usize {
    let has = |name| gstreamer::ElementFactory::find(name).is_some();
    if !has("avdec_aac") && has("faad") {
        1024
    } else {
        0
    }
}

/// Where each click starts in `sound`.
fn starts(sound: &[f32]) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    for (i, _) in sound.iter().enumerate().filter(|(_, s)| s.abs() > 0.25) {
        if out.last().is_none_or(|last| i - last > RATE / 4) {
            out.push(i);
        }
    }
    out
}

fn has_codec() -> bool {
    let here = supersilvia::video::clip::Codec::probe().is_some();
    if !here {
        eprintln!("no hardware codec pair here; skipping");
    }
    here
}

fn render(app: &mut App, out: NodeId, root: &Path, fps: f64, frames: u32) -> PathBuf {
    render_with(app, out, root, (fps, frames), Takes::Main)
}

fn render_with(
    app: &mut App,
    out: NodeId,
    root: &Path,
    (fps, frames): (f64, u32),
    sound: Takes,
) -> PathBuf {
    let warmup = Warmup::Run(7);
    render_after(app, out, root, (fps, frames), sound, warmup)
}

fn render_after(
    app: &mut App,
    out: NodeId,
    root: &Path,
    (fps, frames): (f64, u32),
    sound: Takes,
    warmup: Warmup,
) -> PathBuf {
    let destination = root.join(format!("renders/{fps}.mp4"));
    let settings = RenderSettings {
        fps,
        frames,
        warmup,
        supersample: 1,
        format: Format::Video,
        sound: Some(sound),
        destination: destination.clone(),
    };
    app.start_render(out, &settings).unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while app.rendering() {
        assert!(Instant::now() < deadline, "never finished");
        app.publish_plan();
        app.tick(1.0 / 60.0);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        matches!(app.render_outcome(), Some(Outcome::Done { .. })),
        "{:?}",
        app.render_outcome()
    );
    destination
}

/// **A click on a moment is in the film on that moment**, counted from the first
/// sample of the first frame, at a frame rate that divides the sound's and at one that does not; and the sound
/// ends with the picture.
#[test]
fn a_rendered_film_has_its_sound_where_it_plays() {
    if !has_codec() {
        return;
    }
    let _alone = alone();
    let (mut app, out, root) = patch("film-sound");
    for (fps, frames) in [(30.0, 60), (29.97, 60), (24.0, 37)] {
        let film = render(&mut app, out, &root, fps, frames);
        let [left, right] = heard(&film);
        let length = f64::from(frames) / fps;
        let want: Vec<usize> = (0..frames as usize)
            .map(|i| RATE / 4 + i * RATE / 2)
            .take_while(|at| ((at + 240) as f64) < length * RATE as f64)
            .collect();
        let got = starts(&left);
        assert_eq!(got.len(), want.len(), "{fps} fps: {got:?}");
        for (got, want) in got.iter().zip(&want) {
            assert!(
                (got + early()).abs_diff(*want) <= 48,
                "{fps} fps: {got} for {want}"
            );
        }
        let short = ((left.len() + early()) as f64 / RATE as f64 - length).abs();
        assert!(short < 1.0 / fps, "{fps} fps: {short} s from its length");
        let info = supersilvia::video::clip::discover(&film).unwrap();
        assert_eq!(
            info.frames,
            u64::from(frames),
            "no longer than its pictures"
        );
        let sides = loudest(&left) / loudest(&right);
        assert!((1.6..2.4).contains(&sides), "left is left: {sides}");

        // The film is a clip in its turn, and its sound is where it was.
        let again = Track::decode(&film, &root.join("again")).unwrap();
        let mut sound = Vec::new();
        again.read_between(0.0, again.duration(), &mut sound);
        // Heard as one, the clicks are three quarters as high as on the left.
        let louder: Vec<f32> = sound.iter().map(|s| s * 4.0 / 3.0).collect();
        let got = starts(&louder);
        assert_eq!(got.len(), want.len(), "{fps} fps, again: {got:?}");
        for (got, want) in got.iter().zip(&want) {
            assert!(
                got.abs_diff(*want) <= 48,
                "{fps} fps, again: {got} for {want}"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// **A film of a sound that nodes make has the same sound every time**, however long its frames took:
/// a tone, noise, a loop and a step on its own sample, after a warm-up that ran the patch.
#[test]
fn a_film_of_a_sound_patch_is_the_same_twice() {
    if !has_codec() {
        return;
    }
    let _alone = alone();
    let (mut app, out, root) = patch("sound-patch");
    app.handle_main_input(MainInputAction::SetAudio(AudioSource::None));
    let mut add = |slug| {
        app.apply(Command::AddNode {
            slug,
            at: Pos2::ZERO,
            workspace: app.graph().default_workspace(),
        })
        .unwrap();
        app.graph().iter().map(|(id, _)| id).max().unwrap()
    };
    let (steps, gate, tone) = (add("stepsequencer"), add("envelope"), add("tone"));
    let (hiss, both, echo, end) = (add("hiss"), add("add"), add("echo"), add("soundout"));
    for (from, key, to, input) in [
        (steps, "lane1", gate, "gate"),
        (gate, "sound", tone, "level"),
        (tone, "sound", both, "a"),
        (hiss, "sound", both, "b"),
        (both, "output", echo, "input"),
        (echo, "sound", end, "left"),
    ] {
        let (from, to) = (PortRef::new(from, key), PortRef::new(to, input));
        app.apply(Command::Connect { from, to }).unwrap();
    }
    app.apply(Command::SetControl {
        node: steps,
        key: "speed",
        value: ControlValue::Float(1.0),
    })
    .unwrap();
    app.apply(Command::SetValue {
        node: steps,
        key: "pattern",
        value: Value::Cells(vec!["x..x..x..x..x...".into()]),
    })
    .unwrap();
    let film = |app: &mut App| {
        let film = render_with(app, out, &root, (30.0, 60), Takes::Heard);
        let [left, _] = heard(&film);
        left
    };
    let once = film(&mut app);
    assert!(loudest(&once) > 0.1, "{}", loudest(&once));
    let again = film(&mut app);
    assert!(once == again, "a film is not itself twice");
    let _ = std::fs::remove_dir_all(&root);
}

/// **A film of a drum machine begins on its first beat**, held, black or run up to, and has every
/// other one on its moment.
#[test]
fn a_film_of_a_drum_machine_begins_on_its_first_beat() {
    if !has_codec() {
        return;
    }
    let _alone = alone();
    let (mut app, out, root) = patch("drum-film");
    app.handle_main_input(MainInputAction::SetAudio(AudioSource::None));
    let mut add = |slug| {
        app.apply(Command::AddNode {
            slug,
            at: Pos2::ZERO,
            workspace: app.graph().default_workspace(),
        })
        .unwrap();
        app.graph().iter().map(|(id, _)| id).max().unwrap()
    };
    let (drums, end) = (add("analogkit"), add("soundout"));
    let (from, to) = (PortRef::new(drums, "sound"), PortRef::new(end, "left"));
    app.apply(Command::Connect { from, to }).unwrap();
    app.apply(Command::SetControl {
        node: end,
        key: "level",
        value: ControlValue::Float(1.0),
    })
    .unwrap();
    // The bass drum, a beat apart, each gone before the next.
    let value = Value::grid(17, 16, |lane, step| lane == 1 && step % 4 == 0);
    app.apply(Command::SetValue {
        node: drums,
        key: "pattern",
        value,
    })
    .unwrap();
    for warmup in [Warmup::Hold(7), Warmup::Black, Warmup::Run(7)] {
        let film = render_after(&mut app, out, &root, (30.0, 58), Takes::Heard, warmup);
        let [left, _] = heard(&film);
        // The decoder may have dropped where the first begins, and the rest of it is as every other.
        let beat = |i: usize| &left[i * RATE / 2..][..RATE / 3];
        let level = |sound: &[f32]| sound.iter().map(|v| v * v).sum::<f32>().sqrt();
        for i in 1..3 {
            let off: Vec<f32> = beat(0).iter().zip(beat(i)).map(|(a, b)| a - b).collect();
            let (off, on) = (level(&off), level(beat(i)));
            assert!(
                on > 1.0 && off < on * 0.05,
                "{warmup:?}, {i}: {off} of {on}"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// **A film of a timeline has its Sound Out clips in it**, where they are and the same every time,
/// whichever of its sounds the film takes: the patch has Speakers off, so a clip is all there is of it.
#[test]
fn a_film_of_a_timeline_has_the_patches_it_hears() {
    if !has_codec() {
        return;
    }
    let _alone = alone();
    let (mut app, _, root) = patch("clip-sound");
    app.handle_main_input(MainInputAction::SetAudio(AudioSource::None));
    let on = app.graph().default_workspace();
    let [tone, end] = ["tone", "soundout"].map(|slug| common::add_on(&mut app, slug, on));
    common::connect(&mut app, (tone, "sound"), (end, "left"));
    app.add_workspace(WorkspaceKind::Timeline);
    let film = app.active_workspace().unwrap();
    let (node, timeline) = app.graph().timeline_on(film).unwrap();
    let row = timeline.rows.iter().find(|r| r.kind == RowKind::Sound);
    let row = row.unwrap().id;
    let clip = Clip::new(ClipId(20), Source::Heard(end), 15, 30);
    let edit = Edit::new("Add clip", vec![Change::Put { row, clip }]);
    app.apply(Command::EditTimeline { node, edit }).unwrap();
    app.push_inputs();
    let film = |app: &mut App, takes| {
        let film = render_with(app, node, &root, (30.0, 60), takes);
        let [left, _] = heard(&film);
        left
    };
    let once = film(&mut app, Takes::Timeline(node));
    assert!(loudest(&once[..RATE * 45 / 100]) < 0.01);
    let inside = loudest(&once[RATE * 55 / 100..RATE * 145 / 100]);
    assert!((0.12..0.18).contains(&inside), "{inside}");
    assert!(loudest(&once[RATE * 155 / 100..]) < 0.01);
    assert!(
        once == film(&mut app, Takes::Timeline(node)),
        "a film is not itself twice"
    );
    assert!(
        once == film(&mut app, Takes::Heard),
        "nothing else is heard"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// **A film with a Sound File clip has all of it from the first sample**, exported before the file is
/// read, and one whose file is not there is made without it and says so. Neither waits for good.
#[test]
fn a_film_of_a_timeline_waits_for_its_sound_files_and_no_longer() {
    if !has_codec() {
        return;
    }
    let _alone = alone();
    for (file, is_there) in [("assets/clicks.wav", true), ("assets/gone.wav", false)] {
        let (mut app, _, root) = patch("file-clip");
        app.handle_main_input(MainInputAction::SetAudio(AudioSource::None));
        let on = app.graph().default_workspace();
        let sound = common::add_on(&mut app, "soundfile", on);
        app.apply(Command::SetOption {
            node: sound,
            key: "file",
            value: file.to_string(),
        })
        .unwrap();
        app.add_workspace(WorkspaceKind::Timeline);
        let film = app.active_workspace().unwrap();
        let (node, timeline) = app.graph().timeline_on(film).unwrap();
        let row = timeline.rows.iter().find(|r| r.kind == RowKind::Sound);
        let row = row.unwrap().id;
        let clip = Clip::new(ClipId(20), Source::Heard(sound), 0, 60);
        let edit = Edit::new("Add clip", vec![Change::Put { row, clip }]);
        app.apply(Command::EditTimeline { node, edit }).unwrap();
        app.push_inputs();
        let film = render_with(&mut app, node, &root, (30.0, 60), Takes::Timeline(node));
        let [left, _] = heard(&film);
        assert_eq!(starts(&left).len() >= 3, is_there, "{:?}", starts(&left));
        let Some(Outcome::Done { without, .. }) = app.render_outcome() else {
            unreachable!();
        };
        let gone: &[&str] = if is_there { &[] } else { &["gone.wav"] };
        assert_eq!(without, gone);
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// A live recording has what played while it ran, from its first picture on: the clicks half a
/// second apart, and as much sound as picture.
#[test]
fn a_recording_has_the_sound_of_the_show() {
    if !has_codec() {
        return;
    }
    let _alone = alone();
    let (mut app, out, root) = patch("show-sound");
    app.apply(Command::SetOption {
        node: out,
        key: supersilvia::nodes::output::RECORD_SOUND,
        value: "main".to_string(),
    })
    .unwrap();
    app.start_recording(out).unwrap();
    for _ in 0..150 {
        app.publish_plan();
        app.tick(1.0 / 60.0);
        std::thread::sleep(Duration::from_millis(2));
    }
    app.stop_recording(out);
    let deadline = Instant::now() + Duration::from_secs(60);
    let ended = loop {
        app.publish_plan();
        app.tick(1.0 / 60.0);
        if let Some(end) = app.record_outcome(out) {
            break end.clone().unwrap();
        }
        assert!(Instant::now() < deadline, "never ended");
        std::thread::sleep(Duration::from_millis(1));
    };
    let [left, _] = heard(&ended.destination);
    let got = starts(&left);
    assert!(got.len() >= 4, "{got:?}");
    for pair in got.windows(2) {
        assert!((pair[1] - pair[0]).abs_diff(RATE / 2) <= 48, "{got:?}");
    }
    let length = ended.frames as f64 / 30.0;
    let sound = (left.len() + early()) as f64 / RATE as f64;
    assert!((sound - length).abs() < 1.0 / 30.0, "{sound} for {length}");
    let _ = std::fs::remove_dir_all(&root);
}
