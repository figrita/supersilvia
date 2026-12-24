// SPDX-License-Identifier: AGPL-3.0-or-later

//! A film of two minutes made from nothing by hand, and what is on the disk at each stage: files
//! let go of over the window, the pointer, the keys and the panel, saved, closed, opened again
//! and gone on with, and every step of it undone and redone.
//!
//! What each stage is checked against is what a hand meant by it, worked out from where the
//! pointer went, and never what the edit says of itself.

mod common;

use common::picture_on;
use eframe::egui::{self, Key, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use gstreamer as gst;
use gstreamer::prelude::*;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use supersilvia::App;
use supersilvia::graph::{NodeId, WorkspaceId, WorkspaceKind};
use supersilvia::timeline::{Clip, Knob, RowKind, Source, Timeline};

/// Frames in a second of the film, which are those of the first video put on it.
const FPS: i64 = 25;

/// A clip with a tone under it, where it is to have sound.
fn film(path: &Path, seconds: i64, fps: i64, sound: bool) {
    let voice = if sound {
        let buffers = seconds * 50;
        format!(
            "audiotestsrc num-buffers={buffers} samplesperbuffer=960 ! \
             audio/x-raw,rate=48000,channels=1 ! queue ! mux."
        )
    } else {
        String::new()
    };
    make(&format!(
        "matroskamux name=mux ! filesink location=\"{}\" \
         videotestsrc num-buffers={} pattern=smpte ! \
         video/x-raw,width=320,height=180,framerate={fps}/1 ! jpegenc ! queue ! mux. {voice}",
        path.display(),
        seconds * fps,
    ));
}

fn folder_is_media(path: &Path) -> bool {
    path.parent().is_some_and(|dir| dir.ends_with("assets"))
}

fn tune(path: &Path, seconds: i64, pitch: u32) {
    make(&format!(
        "audiotestsrc num-buffers={} samplesperbuffer=480 freq={pitch} ! \
         audio/x-raw,format=S16LE,rate=48000,channels=1 ! wavenc ! filesink location=\"{}\"",
        seconds * 100,
        path.display(),
    ));
}

fn make(pipeline: &str) {
    gst::init().unwrap();
    let pipeline = gst::parse::launch(pipeline).unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
    let ends = [gst::MessageType::Eos, gst::MessageType::Error];
    let bus = pipeline.bus().unwrap();
    let end = bus.timed_pop_filtered(gst::ClockTime::from_seconds(120), &ends);
    pipeline.set_state(gst::State::Null).unwrap();
    let end = end.expect("made in time");
    assert!(matches!(end.view(), gst::MessageView::Eos(_)), "{end:?}");
}

const TALK: &str = "1\n00:00:01,000 --> 00:00:04,000\nThis is the harbor.\n\n\
                    2\n00:00:05,500 --> 00:00:08,000\nWe left at six.\n\n\
                    3\n00:01:10,000 --> 00:01:13,500\nAnd came back at night.\n";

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

/// What a stage left.
struct Stage {
    name: &'static str,
    steps: usize,
    timeline: Timeline,
}

/// The window, the hand on it and what has been done.
struct Desk<'a> {
    h: Harness<'a, App>,
    root: PathBuf,
    node: NodeId,
    on: WorkspaceId,
    stages: Vec<Stage>,
}

fn window<'a>() -> Harness<'a, App> {
    let mut h = Harness::builder()
        .with_size(vec2(1500.0, 1100.0))
        .build_eframe(|cc| {
            supersilvia::video::ndi::pretend_missing(true);
            supersilvia::platform::syphon::pretend_unavailable(true);
            App::new(cc, supersilvia::preferences::Store::in_memory())
        });
    h.step();
    h
}

impl Desk<'_> {
    fn timeline(&self) -> &Timeline {
        let node = self.h.state().graph().get(self.node).unwrap();
        node.timeline().unwrap()
    }

    fn until(&mut self, what: &str, so: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !so(self) {
            let said = self.h.state().file_status();
            assert!(Instant::now() < deadline, "never {what}: {said}");
            self.h.step();
            std::thread::sleep(Duration::from_millis(1));
        }
        self.h.run_steps(2);
    }

    /// A stage is done, in this many steps to undo.
    fn done(&mut self, name: &'static str, steps: usize) {
        self.h.run_steps(2);
        let app = self.h.state();
        let was = self.stages.last().map_or(0, |s| s.steps);
        let names = app.step_names().0;
        assert_eq!(app.undo_len(), was + steps, "{name}: {names:?}");
        let timeline = self.timeline().clone();
        timeline.check().unwrap_or_else(|e| panic!("{name}: {e}"));
        for file in timeline.assets() {
            assert!(app.project().resolve(file).is_file(), "{name}: {file}");
        }
        let steps = app.undo_len();
        self.stages.push(Stage {
            name,
            steps,
            timeline,
        });
    }

    fn key(&mut self, modifiers: Modifiers, key: Key) {
        self.h.key_press_modifiers(modifiers, key);
        self.h.run_steps(2);
    }

    fn press(&mut self, key: Key) {
        self.key(Modifiers::NONE, key);
    }

    fn point(&mut self, at: Pos2) {
        let moved = egui::Event::PointerMoved(at);
        self.h.input_mut().events.push(moved);
        self.h.step();
    }

    fn button(&mut self, at: Pos2, pressed: bool) {
        let event = egui::Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.h.input_mut().events.push(event);
        self.h.step();
    }

    fn click(&mut self, at: Pos2) {
        self.point(at);
        self.button(at, true);
        self.button(at, false);
        self.h.run_steps(2);
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.point(from);
        self.button(from, true);
        for part in [0.1, 0.5, 1.0] {
            self.point(from + (to - from) * part);
        }
        self.button(to, false);
        self.h.run_steps(2);
    }

    fn at(&self, label: &str) -> Pos2 {
        self.h.get_by_label(label).rect().center()
    }

    fn press_on(&mut self, label: &str) {
        let at = self.at(label);
        self.click(at);
    }

    /// Where a frame is on the rows, at the height of this one.
    fn place(&mut self, row: &str, frame: i64) -> Pos2 {
        let node = self.node;
        let desk = self.h.state_mut().desk_mut(node);
        let (first, scale) = (desk.first, desk.scale.unwrap());
        let rows = self.h.get_by_label("Rows").rect();
        let head = self.h.get_by_label(&format!("Row {row}")).rect();
        pos2(
            rows.min.x + (frame as f64 - first) as f32 * scale,
            head.center().y,
        )
    }

    /// The playhead put on a frame by its ruler, with nothing for it to catch on.
    fn go(&mut self, frame: i64) {
        let node = self.node;
        let at = frame as f64 / FPS as f64;
        let to = supersilvia::transport::Command::Seek(at);
        self.h.state_mut().timeline_transport(node, to);
        self.until("there", |d| {
            let heads = &d.h.state().snapshot().heads;
            heads.get(&d.node).is_some_and(|h| (h.at - at).abs() < 1e-6)
        });
    }

    /// Every file let go of at once.
    fn drop_files(&mut self, at: Pos2, files: &[&str]) {
        self.point(at);
        for file in files {
            let path = self.root.join("from").join(file);
            let dropped = Arc::new(DroppedPath(path));
            self.h.input_mut().dropped_files.push(dropped);
        }
        self.h.run_steps(2);
    }

    fn type_into(&mut self, number: &str, text: &str) {
        let at = self.h.get_by_label_contains(number).rect().center();
        self.click(at);
        self.typed(text);
        self.press(Key::Enter);
    }

    fn typed(&mut self, text: &str) {
        let text = egui::Event::Text(text.into());
        self.h.input_mut().events.push(text);
        self.h.run_steps(2);
    }

    fn pick(&mut self, list: &str, entry: &str) {
        self.h.get_by_label_contains(list).click();
        self.h.run_steps(3);
        self.h.get_by_label(entry).click();
        self.h.run_steps(2);
    }

    fn of(&self, file: &str, kind: RowKind) -> Vec<Clip> {
        let named = |c: &&Clip| c.source.asset().is_some_and(|a| a.ends_with(file));
        let clips = self.timeline().clips().filter(named);
        let mut clips: Vec<Clip> = clips.filter(|c| c.source.kind() == kind).cloned().collect();
        clips.sort_by_key(|c| c.start);
        clips
    }

    /// The files of the project, by their names under this folder.
    fn files(&self, folder: &str) -> BTreeMap<String, Vec<u8>> {
        let folder = self.h.state().project().root().join(folder);
        let files = std::fs::read_dir(folder)
            .unwrap()
            .map(|f| f.unwrap().path());
        files
            .filter(|path| {
                path.extension()
                    .is_some_and(|e| e != "png" || folder_is_media(path))
            })
            .map(|path| {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                (name, std::fs::read(path).unwrap())
            })
            .collect()
    }

    fn workspaces(&self) -> BTreeMap<String, Vec<u8>> {
        self.files("workspaces")
    }

    fn media(&self) -> BTreeMap<String, Vec<u8>> {
        self.files("assets")
    }

    /// Save, by its key, and read back what that wrote.
    fn save(&mut self) {
        self.key(Modifiers::COMMAND, Key::S);
        let app = self.h.state();
        assert!(!app.dirty(), "{}", app.file_status());
        let file = app.project().root().join("workspaces/Timeline 1.ssw");
        let file = supersilvia::workspace::read(&file).unwrap();
        let mut values = file.nodes.iter().flat_map(|n| n.values.values());
        let timeline = values.find_map(|v| v.timeline()).unwrap();
        assert_eq!(**timeline, *self.timeline());
        for file in timeline.assets() {
            let there = app.project().resolve(file);
            assert!(there.is_file(), "{}", there.display());
        }
    }

    /// Undo or redo to the stage with this many steps under it, or to the last one, with each on
    /// the way as it was left.
    fn back_to(&mut self, stage: usize) {
        let stage = stage.min(self.stages.len() - 1);
        let stages = std::mem::take(&mut self.stages);
        let to = stages[stage].steps;
        loop {
            let steps = self.h.state().undo_len();
            for was in stages.iter().filter(|s| s.steps == steps) {
                assert_eq!(*self.timeline(), was.timeline, "{}", was.name);
            }
            if steps == to {
                break;
            }
            let shift = if steps < to {
                Modifiers::COMMAND | Modifiers::SHIFT
            } else {
                Modifiers::COMMAND
            };
            self.key(shift, Key::Z);
            assert_ne!(self.h.state().undo_len(), steps, "a step");
        }
        self.stages = stages;
    }

    /// Everything undone, and everything redone.
    fn walk(&mut self) {
        self.back_to(0);
        self.back_to(usize::MAX);
    }

    /// The program closed, and the project opened in another run of it.
    fn closed_and_opened(self) -> Self {
        let Self {
            h, root, node, on, ..
        } = self;
        let project = h.state().project().root().to_path_buf();
        drop(h);
        let mut h = window();
        h.state_mut().open_project(project);
        h.run_steps(3);
        Self {
            h,
            root,
            node,
            on,
            stages: Vec::new(),
        }
    }

    /// What is on one row.
    fn on_row(&self, row: &str) -> String {
        let laid = self.laid();
        let mut rows = laid.lines().filter_map(|line| line.split_once(": "));
        rows.find(|(name, _)| *name == row).unwrap().1.to_owned()
    }

    /// The rows from the front to the back and what is on each: from which frame to which, and
    /// from which second of its file where that is not the first.
    fn laid(&self) -> String {
        let rows = self.timeline().rows.iter().map(|row| {
            let clips = row.clips.iter().map(|c| {
                let what = match &c.source {
                    Source::Text(words) => words.text.as_str(),
                    Source::Output(_) => "patch",
                    _ => c
                        .source
                        .asset()
                        .and_then(|a| a.split(['/', '.']).nth(1))
                        .unwrap(),
                };
                let from = match c.from {
                    0.0 => String::new(),
                    from => format!(" from {from:.2}"),
                };
                format!("{what} {}..{}{from}", c.start, c.end())
            });
            let clips: Vec<String> = clips.collect();
            format!("{}: {}", self.timeline().row_name(row.id), clips.join(", "))
        });
        rows.collect::<Vec<_>>().join("\n")
    }
}

#[test]
fn a_film_is_made_saved_opened_again_and_undone() {
    let root = std::env::temp_dir().join(format!("ssv-stranger-{}", std::process::id()));
    std::fs::remove_dir_all(&root).ok();
    let from = root.join("from");
    std::fs::create_dir_all(&from).unwrap();
    film(&from.join("harbor.mkv"), 45, 25, true);
    film(&from.join("crossing.mkv"), 40, 30, true);
    film(&from.join("night.mkv"), 30, 25, false);
    for (name, size) in [("map.png", (640, 360)), ("ticket.png", (300, 500))] {
        let color = image::Rgba([200, 160, 40, 255]);
        let picture = image::RgbaImage::from_pixel(size.0, size.1, color);
        picture.save(from.join(name)).unwrap();
    }
    tune(&from.join("song.wav"), 120, 220);
    tune(&from.join("voice.wav"), 12, 440);
    std::fs::write(from.join("talk.srt"), TALK).unwrap();

    let mut h = window();
    let app = h.state_mut();
    app.new_project(root.join("film"));
    let first = app.graph().default_workspace();
    let patch = picture_on(app, first);
    app.add_workspace(WorkspaceKind::Timeline);
    app.end_gesture();
    let on = app.active_workspace().unwrap();
    let (node, _) = app.graph().timeline_on(on).unwrap();
    h.run_steps(3);
    let mut d = Desk {
        h,
        root,
        node,
        on,
        stages: Vec::new(),
    };
    let steps = d.h.state().undo_len();
    d.done("nothing", steps);

    let at = d.h.get_by_label("Row Picture 1").rect().center() + vec2(200.0, 0.0);
    let pictures = [
        "harbor.mkv",
        "crossing.mkv",
        "night.mkv",
        "map.png",
        "ticket.png",
    ];
    let left = d.h.get_by_label("Rows").rect().min.x;
    d.drop_files(pos2(left, at.y), &pictures);
    d.until("down", |d| d.timeline().clips().next().is_some());
    d.done("five files", 1);
    // One after another from the start: 45, 40 and 30 seconds, and five for each still. The first
    // two have a sound.
    let laid = "Picture 1: harbor 0..1125, crossing 1125..2125, night 2125..2875, \
                map 2875..3000, ticket 3000..3125\n\
                Sound 1: harbor 0..1125, crossing 1125..2125";
    assert_eq!(d.laid(), laid);
    assert_eq!(
        (d.timeline().fps.rate(), d.timeline().frame),
        (25.0, (320, 180))
    );

    let at = d.place("Sound 1", 0) + vec2(0.0, 40.0);
    d.drop_files(at, &["song.wav"]);
    d.until("down", |d| !d.of("song.wav", RowKind::Sound).is_empty());
    d.done("a song", 1);

    // Under the last row, over fifty seconds.
    let at = d.place("Sound 2", 50 * FPS) + vec2(0.0, 40.0);
    d.drop_files(at, &["voice.wav"]);
    d.until("down", |d| !d.of("voice.wav", RowKind::Sound).is_empty());
    d.done("a voice", 1);
    let sounds = "Sound 2: song 0..3000\nSound 3: voice 1250..1550";
    assert_eq!(d.laid(), format!("{laid}\n{sounds}"));

    let nowhere = d.at("search media");
    d.drop_files(nowhere, &["talk.srt"]);
    d.done("captions", 1);

    // The first video chosen, cut at twenty seconds and at thirty, and what is between taken out
    // with its gap.
    let at = d.place("Picture 1", 10 * FPS);
    d.click(at);
    d.go(20 * FPS);
    d.press(Key::S);
    d.done("a cut", 1);
    d.go(30 * FPS);
    let at = d.place("Picture 1", 25 * FPS);
    d.click(at);
    d.press(Key::S);
    d.done("another", 1);
    d.click(at);
    d.key(Modifiers::SHIFT, Key::Delete);
    d.done("closed up", 1);
    // Everything after the ten seconds is ten seconds earlier, and the captions, the song and the
    // voice stand where they stood.
    let laid = "Captions: This is the harbor. 25..100, We left at six. 138..200, \
                And came back at night. 1750..1838\n\
                Picture 1: harbor 0..500, harbor 500..875 from 30.00, crossing 875..1875, \
                night 1875..2625, map 2625..2750, ticket 2750..2875\n\
                Sound 1: harbor 0..500, harbor 500..875 from 30.00, crossing 875..1875";
    assert_eq!(d.laid(), format!("{laid}\n{sounds}"));

    // The end of the second video, drawn in by two seconds.
    let end = d.of("crossing.mkv", RowKind::Picture)[0].end();
    let at = d.place("Picture 1", end) - vec2(3.0, 0.0);
    let to = d.place("Picture 1", end - 2 * FPS) - vec2(3.0, 0.0);
    d.drag(at, to);
    d.done("trimmed", 1);
    // Let go of by the end of the last caption, it is drawn to it.
    assert_eq!(
        d.on_row("Sound 1"),
        "harbor 0..500, harbor 500..875 from 30.00, crossing 875..1838"
    );

    // A transition where the first video meets the second.
    let second = d.of("crossing.mkv", RowKind::Picture)[0].clone();
    let at = d.place("Picture 1", second.start + 5 * FPS);
    d.click(at);
    d.pick("choose method", "Radial wipe");
    d.done("a transition", 1);
    // Half a second about the cut, and what is heard goes on as it was: the picture of the second
    // begins that much before its sound does.
    let film = "harbor 0..500, harbor 500..882 from 30.00, crossing 869..1838 from -0.24, \
                night 1875..2625, map 2625..2750, ticket 2750..2875";
    assert_eq!(d.on_row("Picture 1"), film);
    assert_eq!(
        d.on_row("Sound 1"),
        "harbor 0..500, harbor 500..875 from 30.00, crossing 875..1838"
    );

    // A title, typed.
    d.press(Key::Escape);
    d.go(12 * FPS);
    d.press(Key::T);
    d.done("a title", 1);
    d.typed("The harbor");
    d.press(Key::Escape);
    d.done("typed", 1);

    d.press_on("show Patches 1");
    d.go(60 * FPS);
    let at = d.at("patch card Workspace 1");
    d.point(at);
    for pressed in [true, false, true, false] {
        let event = egui::Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        d.h.input_mut().events.push(event);
    }
    d.until("down", |d| {
        d.timeline()
            .clips()
            .any(|c| c.source == Source::Output(patch))
    });
    d.done("a patch", 1);
    assert_eq!(
        d.on_row("Picture 2"),
        "The harbor 300..425, patch 1500..1625"
    );
    assert_eq!(d.on_row("Picture 1"), film);

    // The patch in a corner and small, grown to the whole frame in two seconds.
    d.type_into("clip x ", "0.5");
    d.done("aside", 1);
    d.type_into("clip scale ", "0.25");
    d.done("small", 1);
    d.press_on("scale key");
    d.done("a key", 1);
    d.go(62 * FPS);
    d.type_into("clip scale ", "1");
    d.done("another key", 1);
    let node = d.node;
    let shown = d.h.state_mut().desk_mut(node).selected.clone();
    let [shown] = shown.into_iter().collect::<Vec<_>>()[..] else {
        panic!("the patch alone")
    };
    let knob = |d: &Desk<'_>, knob, at| {
        let clip = d.timeline().clip(shown).unwrap();
        clip.knob(knob, at * FPS)
    };
    let scale = [60, 61, 62, 64].map(|at| knob(&d, Knob::Scale, at));
    assert_eq!(scale, [0.25, 0.625, 1.0, 1.0]);
    assert_eq!(knob(&d, Knob::X, 61), 0.5);

    // The song comes in over two seconds, typed, and goes over the last ten, by its corner.
    let at = d.place("Sound 2", 80 * FPS);
    d.click(at);
    d.type_into("clip fade in ", "2");
    d.done("fade in", 1);
    let end = d.of("song.wav", RowKind::Sound)[0].end();
    let row = d.h.get_by_label("Row Sound 2").rect();
    let corner = pos2(d.place("Sound 2", end).x, row.min.y + 5.0);
    let to = pos2(d.place("Sound 2", end - 10 * FPS).x, corner.y);
    d.drag(corner, to);
    d.done("fade out", 1);
    assert_eq!(d.of("song.wav", RowKind::Sound)[0].fade, (50, 250));

    // Saved, what is on the disk is what is on the screen.
    d.save();
    let first_save = d.workspaces();
    // All of it undone and redone is what it was, and is saved as it was.
    d.walk();
    d.save();
    assert_eq!(d.workspaces(), first_save);
    // Undone to the start and saved, the timeline there is an empty one, and its files stay.
    let media = d.media();
    d.back_to(0);
    d.save();
    assert_eq!(d.media(), media);
    d.back_to(usize::MAX);
    d.save();
    assert_eq!(d.workspaces(), first_save);

    // Closed, and opened again another day.
    let made = d.timeline().clone();
    let mut d = d.closed_and_opened();
    assert_eq!(*d.timeline(), made);
    assert_eq!(
        d.h.state().active_workspace(),
        Some(d.on),
        "the tab that was in front"
    );
    assert!(
        !d.h.state_mut().undo(),
        "a day later there is nothing to undo"
    );

    // A file has a better name.
    d.h.state_mut().rename_file("assets/crossing.mkv", "ferry");
    d.done("renamed", 0);
    assert_eq!(d.of("ferry.mkv", RowKind::Picture).len(), 1);
    // The title again near the end, by copy and paste.
    let at = d.place("Picture 2", 14 * FPS);
    d.click(at);
    d.h.input_mut().events.push(egui::Event::Copy);
    d.h.run_steps(2);
    d.go(100 * FPS);
    d.h.input_mut()
        .events
        .push(egui::Event::Paste("The harbor".into()));
    d.done("pasted", 1);
    assert_eq!(
        d.on_row("Picture 2"),
        "The harbor 300..425, patch 1500..1625, The harbor 2500..2625"
    );
    // The night twice as fast, and what comes after it left where it is.
    let night = d.of("night.mkv", RowKind::Picture)[0].clone();
    let at = d.place("Picture 1", night.start + 10 * FPS);
    d.click(at);
    d.press_on("speed 2x");
    d.done("faster", 1);
    // The still after it ten frames earlier, a key at a time.
    let still = d.of("map.png", RowKind::Picture)[0].clone();
    let at = d.place("Picture 1", still.start + 2 * FPS);
    d.click(at);
    for _ in 0..10 {
        d.press(Key::Comma);
    }
    d.done("nudged", 1);
    d.key(Modifiers::COMMAND, Key::D);
    d.done("twice", 1);
    d.press(Key::Delete);
    d.done("once", 1);
    assert_eq!(
        d.on_row("Picture 1"),
        "harbor 0..500, harbor 500..882 from 30.00, ferry 869..1838 from -0.24, \
         night 1875..2250, map 2615..2740, ticket 2750..2875"
    );
    // The film ends where its pictures do.
    let end = d.of("ticket.png", RowKind::Picture)[0].end();
    d.go(end - 1);
    d.press(Key::O);
    d.done("the end", 1);
    d.press(Key::M);
    d.done("a mark", 1);
    assert_eq!(d.timeline().span(), (0, 2875));
    assert_eq!(d.timeline().marks[0].at, 2874);
    d.walk();
    d.save();
    let made = d.timeline().clone();
    let d = d.closed_and_opened();
    assert_eq!(*d.timeline(), made);
    std::fs::remove_dir_all(&d.root).ok();
}
