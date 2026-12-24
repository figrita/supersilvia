// SPDX-License-Identifier: AGPL-3.0-or-later

//! Media on its way onto a timeline and what is known of it there, on an app with no window:
//! the frame is [`App::land_on_timeline`] and [`App::keep_media`], which is all of it that this
//! is about.

use super::arrivals::refusal;
use crate::app::App;
use crate::app::render::{Format, RenderSettings};
use crate::command::Command;
use crate::graph::{NodeId, PortRef, WorkspaceId, WorkspaceKind};
use crate::timeline::edit::{Change, Edit, placing};
use crate::timeline::words::Words;
use crate::timeline::{Clip, ClipId, RowKind, Shape, Source, Timeline};
use crate::ui::timeline::{LetGo, Media as _, On, State};
use crate::video::clip::{self, Codec, Settings, Transcode};
use eframe::egui;
use gstreamer as gst;
use gstreamer::prelude::*;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

mod voice;

/// A project in a folder of its own with a timeline in front, and a folder beside it for files
/// that are not in it yet.
struct Bench {
    app: App,
    ctx: egui::Context,
    dir: PathBuf,
    node: NodeId,
    on: WorkspaceId,
}

impl Bench {
    fn new(name: &str) -> Self {
        let name = format!("supersilvia-on-timeline-{}-{name}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("elsewhere")).unwrap();
        let mut app = App::headless();
        app.new_project(dir.join("project"));
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().unwrap();
        let (node, _) = app.graph().timeline_on(on).unwrap();
        app.end_gesture();
        Self {
            app,
            ctx: egui::Context::default(),
            dir,
            node,
            on,
        }
    }

    /// Where a file that is not in the project is.
    fn outside(&self, name: &str) -> PathBuf {
        self.dir.join("elsewhere").join(name)
    }

    fn frame(&mut self) {
        self.app.land_on_timeline();
        self.app.keep_media(&self.ctx);
    }

    /// Draw frames until this is so.
    fn until(&mut self, what: &str, so: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !so(self) {
            assert!(Instant::now() < deadline, "never {what}");
            self.frame();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn timeline(&self) -> &Timeline {
        let node = self.app.graph().get(self.node).unwrap();
        node.timeline().unwrap()
    }

    fn clips(&self, kind: RowKind) -> Vec<&Clip> {
        let rows = self.timeline().rows.iter().filter(|r| r.kind == kind);
        rows.flat_map(|r| &r.clips).collect()
    }

    /// Put files of the project on at the start, as they would be placed.
    fn place(&mut self, sources: &[Source]) {
        let media: Vec<_> = (sources.iter().cloned())
            .map(|source| (source, Shape::default()))
            .collect();
        let (changes, _) = placing(self.timeline(), &media, 0, 0);
        let edit = Command::EditTimeline {
            node: self.node,
            edit: Edit::new("Add clips", changes),
        };
        self.app.apply(edit).unwrap();
        self.app.end_gesture();
    }

    fn import(&mut self, name: &str) -> String {
        let path = self.outside(name);
        self.app.import_asset(&path).unwrap()
    }

    fn state(&self, source: &Source) -> State {
        super::Known { app: &self.app }.state(source)
    }

    fn cached(&self) -> usize {
        let cache = self.app.project().cache_dir();
        std::fs::read_dir(cache).map_or(0, Iterator::count)
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

/// A silent mono WAV this many seconds long.
fn wav(path: &Path, seconds: u32) {
    let data = seconds * 48_000 * 2;
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((36 + data).to_le_bytes());
    bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    bytes.extend(48_000_u32.to_le_bytes());
    bytes.extend(96_000_u32.to_le_bytes());
    bytes.extend(b"\x02\0\x10\0data");
    bytes.extend(data.to_le_bytes());
    bytes.resize(bytes.len() + data as usize, 0);
    std::fs::write(path, bytes).unwrap();
}

fn picture(path: &Path) {
    image::RgbaImage::from_pixel(80, 40, image::Rgba([200, 30, 30, 255]))
        .save(path)
        .unwrap();
}

/// A silent clip of two seconds at 25 frames a second, this large.
fn film(path: &Path, (width, height): (u32, u32)) {
    gst::init().unwrap();
    let pipeline = gst::parse::launch(&format!(
        "videotestsrc num-buffers=50 ! video/x-raw,width={width},height={height},framerate=25/1 \
         ! jpegenc ! matroskamux ! filesink location=\"{}\"",
        path.display()
    ))
    .unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
    let ends = [gst::MessageType::Eos, gst::MessageType::Error];
    let bus = pipeline.bus().unwrap();
    let end = bus.timed_pop_filtered(gst::ClockTime::from_seconds(60), &ends);
    pipeline.set_state(gst::State::Null).unwrap();
    let end = end.expect("made in time");
    assert!(matches!(end.view(), gst::MessageView::Eos(_)), "{end:?}");
}

/// **Files let go of over the rows are clips where the rows say**, one after another, as one
/// step, and they are what is selected. The name of the step counts them.
#[test]
fn files_from_outside_go_where_they_are_let_go_in_one_step() {
    let mut b = Bench::new("drop");
    let files = [("one.wav", 1), ("two.wav", 2)].map(|(name, seconds)| {
        let path = b.outside(name);
        wav(&path, seconds);
        path
    });
    let undo = b.app.undo_len();
    b.app.hold_for_timeline(b.node, files.to_vec());
    b.app.backstage.dropped = vec![(files.to_vec(), LetGo::At(48, 0))];
    b.until("put down", |b| !b.clips(RowKind::Sound).is_empty());

    let clips = b.clips(RowKind::Sound);
    let is: Vec<_> = (clips.iter())
        .map(|c| (c.source.asset().unwrap(), c.start, c.length))
        .collect();
    // Thirty frames a second.
    let one = ("assets/one.wav", 48, 30);
    assert_eq!(is, [one, ("assets/two.wav", 78, 60)]);
    assert_eq!(b.app.undo_len(), undo + 1);
    let selected = &b.app.desks[&b.node].selected;
    assert!(selected.len() == 2 && clips.iter().all(|c| selected.contains(&c.id)));
    assert!(b.app.undo());
    assert!(b.timeline().clips().next().is_none(), "one undo is both");
    assert!(b.app.project().resolve("assets/one.wav").is_file());

    // With no place given, it is the playhead's, which is at the start.
    b.app.hold_for_timeline(b.node, vec![files[1].clone()]);
    b.until("put down", |b| !b.clips(RowKind::Sound).is_empty());
    assert_eq!(b.clips(RowKind::Sound)[0].start, 0);
}

/// A video of a second whose picture is in a codec nobody has, and with a sound: a MOV of JPEGs
/// whose codec is renamed.
fn strange(path: &Path) {
    let pipeline = gst::parse::launch(&format!(
        "videotestsrc num-buffers=30 ! video/x-raw,width=64,height=64,framerate=30/1 ! jpegenc \
         ! queue ! mux. audiotestsrc num-buffers=47 ! audio/x-raw,rate=48000,channels=2 \
         ! audioconvert ! opusenc ! queue ! mux. \
         qtmux name=mux ! filesink location=\"{}\"",
        path.display()
    ))
    .unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
    let ends = [gst::MessageType::Eos, gst::MessageType::Error];
    let bus = pipeline.bus().unwrap();
    let end = bus.timed_pop_filtered(gst::ClockTime::from_seconds(60), &ends);
    pipeline.set_state(gst::State::Null).unwrap();
    let end = end.expect("made in time");
    assert!(matches!(end.view(), gst::MessageView::Eos(_)), "{end:?}");
    let mut bytes = std::fs::read(path).unwrap();
    let is = |at: &usize| bytes[*at..].starts_with(b"jpeg");
    let named: Vec<usize> = (0..bytes.len()).filter(is).collect();
    assert!(!named.is_empty());
    for at in named {
        bytes[at..at + 4].copy_from_slice(b"zzzz");
    }
    std::fs::write(path, bytes).unwrap();
}

/// **A video whose picture no decoder reads goes on as its sound, and says so**, naming what is
/// missing. Media says it of the file as well, under another name too.
#[test]
fn a_video_whose_picture_cannot_be_read_says_only_its_sound_was_added() {
    let mut b = Bench::new("strange");
    let path = b.outside("strange.mov");
    strange(&path);
    b.app.hold_for_timeline(b.node, vec![path]);
    b.until("put down", |b| !b.clips(RowKind::Sound).is_empty());
    assert!(b.clips(RowKind::Picture).is_empty());
    let said = b.app.file_status().to_owned();
    assert!(
        said.starts_with("strange.mov needs a decoder that is not installed: ")
            && said.ends_with(". Only its sound was added"),
        "{said}"
    );
    let trouble = |b: &Bench, file: &str| b.app.media.trouble(file).cloned();
    let why = trouble(&b, "assets/strange.mov").expect("Media says why");
    assert_eq!(said, format!("{why}. Only its sound was added"));
    b.app.rename_file("assets/strange.mov", "odd");
    assert_eq!(trouble(&b, "assets/odd.mov"), Some(why));

    // One that is a sound and nothing else is no trouble.
    wav(&b.outside("talk.wav"), 1);
    b.import("talk.wav");
    b.until("measured", |b| b.app.media.shapes().len() == 2);
    assert_eq!(trouble(&b, "assets/talk.wav"), None);
}

/// A phone's picture that nothing here reads is not brought in, and what to do is said.
#[test]
fn a_picture_nothing_reads_is_not_brought_in() {
    let mut b = Bench::new("heic");
    let path = b.outside("IMG_2041.HEIC");
    std::fs::write(&path, b"any").unwrap();
    b.app
        .take_answer(crate::app::files::FileAsk::ImportAsset, path);
    assert_eq!(
        b.app.file_status(),
        "IMG_2041.HEIC was not added: HEIC pictures can't be read here. Export it as a JPEG."
    );
    assert!(!b.app.project().resolve("assets/IMG_2041.HEIC").exists());
}

/// **The first video sets the frame and the rate**, which waits for the file to be measured: no
/// frame before it is has a clip on it.
#[test]
fn the_first_video_gives_a_timeline_its_frame_and_its_rate() {
    let mut b = Bench::new("first");
    let path = b.outside("first.mkv");
    film(&path, (320, 180));
    b.app.hold_for_timeline(b.node, vec![path.clone()]);
    b.app.backstage.dropped = vec![(vec![path], LetGo::At(0, 0))];
    let new = Timeline::default();
    assert_ne!((new.frame, new.fps.rate()), ((320, 180), 25.0));
    let put = |b: &Bench| b.timeline().clips().next().is_some();
    b.until("put down", |b| {
        assert!(put(b) || b.timeline().frame == new.frame);
        put(b)
    });
    let timeline = b.timeline();
    assert_eq!((timeline.frame, timeline.fps.rate()), ((320, 180), 25.0));
    assert_eq!(b.clips(RowKind::Picture)[0].length, 50);
    assert!(b.app.undo());
    assert_eq!((b.timeline().frame, b.timeline().fps), (new.frame, new.fps));
}

/// A save asks each open workspace's Output for a picture where it has anything to draw, and a
/// timeline has: it is laid together, and has no shader of its own.
#[test]
fn a_timeline_is_asked_for_a_picture_when_it_is_saved() {
    let b = Bench::new("pictured");
    assert!(b.app.link.shader(b.node).is_none());
    assert!(b.app.link.draws(b.app.graph(), b.node));
}

/// A file that gets here while a render reads the timeline goes on it once the render is over.
#[test]
fn what_arrives_during_a_render_waits_for_its_end() {
    let mut b = Bench::new("render");
    picture(&b.outside("logo.png"));
    let logo = Source::Picture(b.import("logo.png"));
    b.place(std::slice::from_ref(&logo));
    b.app.add_to_timeline(vec![(logo, None)]);
    let settings = RenderSettings {
        format: Format::PngSequence,
        ..b.app.render_settings_of(b.node).unwrap()
    };
    b.app.start_render(b.node, &settings).unwrap();
    let known = |b: &Bench| b.app.media.shapes().contains_key("assets/logo.png");
    b.until("measured", known);
    b.frame();
    assert!(b.app.rendering());
    assert_eq!(b.clips(RowKind::Picture).len(), 1);
    b.app.cancel_render();
    while b.app.rendering() {
        b.app.tick(0.02);
    }
    b.until("put down", |b| b.clips(RowKind::Picture).len() == 2);
}

/// **A file renamed or removed before its clip is down** is a clip of its new name, or is not
/// waited for: what was let go of with it goes down.
#[test]
fn a_file_on_its_way_can_be_renamed_or_removed() {
    let mut b = Bench::new("on-its-way");
    let files = ["one.wav", "two.wav", "three.wav"].map(|name| b.outside(name));
    for (file, seconds) in files.iter().zip(1..) {
        wav(file, seconds);
    }
    b.app.hold_for_timeline(b.node, files.to_vec());
    b.app.land_on_timeline();
    assert!(b.app.project().resolve("assets/three.wav").is_file());
    b.app.rename_file("assets/one.wav", "first");
    b.app.remove_file("assets/two.wav");
    b.until("put down", |b| !b.clips(RowKind::Sound).is_empty());
    let clips = b.clips(RowKind::Sound);
    let on: Vec<_> = clips
        .iter()
        .map(|c| (c.source.asset().unwrap(), c.length))
        .collect();
    assert_eq!(on, [("assets/first.wav", 30), ("assets/three.wav", 90)]);
    assert_eq!(b.app.file_status(), "removed assets/two.wav");
}

/// **A file let go of for a clip is what that clip plays**, once it is here and measured. One
/// that does not fit there is in the project and says so.
#[test]
fn a_file_from_outside_takes_a_clips_place() {
    let mut b = Bench::new("replace");
    wav(&b.outside("one.wav"), 3);
    wav(&b.outside("two.wav"), 2);
    let one = b.import("one.wav");
    b.place(&[Source::Sound(one)]);
    let was = b.clips(RowKind::Sound)[0].clone();
    let undo = b.app.undo_len();
    let two = b.outside("two.wav");
    let plays = |b: &Bench, file: &str| b.clips(RowKind::Sound)[0].source.asset() == Some(file);
    b.app.hold_for_timeline(b.node, vec![two.clone()]);
    b.app.backstage.dropped = vec![(vec![two.clone()], LetGo::On(was.id))];
    b.until("replaced", |b| plays(b, "assets/two.wav"));
    let now = b.clips(RowKind::Sound);
    assert_eq!((now.len(), now[0].id, now[0].start), (1, was.id, was.start));
    // Two seconds, at thirty frames a second: no longer than the file.
    assert_eq!(now[0].length, 60);
    assert_eq!(b.app.undo_len(), undo + 1);
    assert!(b.app.undo());

    let logo = b.outside("logo.png");
    picture(&logo);
    b.app.hold_for_timeline(b.node, vec![logo.clone()]);
    b.app.backstage.dropped = vec![(vec![logo], LetGo::On(was.id))];
    b.until("said", |b| {
        b.app.file_status().contains("not replaced: logo.png")
    });
    assert!(plays(&b, "assets/one.wav"));
    assert!(b.app.project().resolve("assets/logo.png").is_file());
}

/// **An edit a timeline refuses says why**: nothing else on screen would, since nothing moved.
#[test]
fn a_refused_edit_says_why() {
    let mut b = Bench::new("not-done");
    let words = Source::Text(Words::new("Hello"));
    b.place(std::slice::from_ref(&words));
    let there = b.clips(RowKind::Picture)[0].clone();
    let row = b.timeline().find(there.id).unwrap().0.id;
    let clip = Clip::new(ClipId(90), words, there.start, there.length);
    let edit = Edit::new("Add text", vec![Change::Put { row, clip }]);
    let mut out = crate::ui::Effects::default();
    let node = b.node;
    out.commands.push(Command::EditTimeline { node, edit });
    let mut out = Some(out);
    let mut drawn = b.ctx.clone().run_ui(egui::RawInput::default(), |ui| {
        if let Some(out) = out.take() {
            b.app.apply_canvas(ui, out);
        }
    });
    drawn.textures_delta.clear();
    assert_eq!(b.clips(RowKind::Picture).len(), 1);
    assert_eq!(
        b.app.file_status(),
        "not done: there is no room for the clip there"
    );
}

/// **A range with no clip in it exports nothing**, and that is what is said: not a film of black.
#[test]
fn a_range_past_the_clips_is_not_exported() {
    let mut b = Bench::new("range");
    b.place(&[Source::Text(Words::new("Hello"))]);
    let end = b.timeline().end();
    let range = |from, to| vec![Change::Range(Some((from, to)))];
    let node = b.node;
    let mut set = |changes| {
        let edit = Edit::new("Set range", changes);
        b.app.apply(Command::EditTimeline { node, edit }).unwrap();
        b.app.render_settings_of(node).unwrap()
    };
    assert_eq!(i64::from(set(range(10, end + 60)).frames), end - 10);
    let settings = set(range(end + 30, end + 60));
    assert_eq!(
        b.app.start_render(node, &settings).unwrap_err(),
        "there is nothing on the timeline inside its range"
    );
}

/// What a timeline does not take is said, and what was let go of with it still goes on.
#[test]
fn what_no_row_holds_is_refused_in_words() {
    let mut b = Bench::new("refused");
    let folder = b.outside("holiday");
    std::fs::create_dir_all(&folder).unwrap();
    let notes = b.outside("notes.txt");
    std::fs::write(&notes, "milk").unwrap();
    let logo = b.outside("logo.png");
    picture(&logo);
    assert_eq!(
        refusal(&folder).unwrap(),
        "holiday is a folder: drop the files in it instead"
    );
    assert_eq!(
        refusal(&notes).unwrap(),
        "notes.txt does not go on a timeline, which takes videos, pictures, sounds and captions"
    );
    assert_eq!(refusal(&logo), None);

    // The rows name what they take; the rest is still this drop's.
    let files = vec![folder, notes, logo.clone()];
    b.app.hold_for_timeline(b.node, files);
    b.app.backstage.dropped = vec![(vec![logo], LetGo::At(10, 0))];
    b.frame();
    let said = b.app.file_status().to_owned();
    assert!(said.contains("holiday is a folder"), "{said}");
    assert!(said.contains("notes.txt does not go"), "{said}");
    b.until("put down", |b| !b.clips(RowKind::Picture).is_empty());
    assert_eq!(b.clips(RowKind::Picture)[0].start, 10);
    assert!(!b.app.project().resolve("assets/notes.txt").exists());

    // A file that says it is a video and is none has nothing to put down.
    let words = b.outside("words.mp4");
    std::fs::write(&words, "not a video").unwrap();
    let clips = b.timeline().clips().count();
    b.app.hold_for_timeline(b.node, vec![words]);
    b.until("said", |b| b.app.file_status().contains("words.mp4"));
    b.frame();
    assert_eq!(b.timeline().clips().count(), clips);
    assert!(
        b.app.backstage.arrivals.files().next().is_none(),
        "none waits"
    );
}

/// **A file has its pictures and its loudness while a timeline it is on is open**, and is not
/// made again when the tab is opened again. One on no timeline has neither.
#[test]
fn a_file_is_drawn_from_while_its_timeline_is_open() {
    let mut b = Bench::new("open");
    picture(&b.outside("logo.png"));
    picture(&b.outside("spare.png"));
    wav(&b.outside("loop.wav"), 1);
    let [logo, _, sound] = ["logo.png", "spare.png", "loop.wav"].map(|name| b.import(name));
    b.place(&[Source::Picture(logo.clone()), Source::Sound(sound.clone())]);
    let known = |b: &Bench| {
        let known = super::Known { app: &b.app };
        let film = known.film(&Source::Picture(logo.clone()));
        film.zip(known.wave(&Source::Sound(sound.clone())))
    };
    b.until("drawn from", |b| known(b).is_some());
    let (film, wave) = known(&b).unwrap();
    assert_eq!((film.grid, film.count, film.aspect), ((1, 1), 1, 2.0));
    assert_eq!(wave.peaks.len(), 100);
    // The still, the soundtrack, and how loud that is: nothing of the one nobody placed.
    assert_eq!(b.cached(), 3);

    b.app.close_workspace(b.on);
    b.frame();
    assert!(known(&b).is_none(), "nothing is held for a closed tab");
    b.app.open_workspace(b.on);
    b.until("drawn from again", |b| known(b).is_some());
    assert_eq!(b.cached(), 3);
}

/// What was made of a file follows it to another name, and is gone with it.
#[test]
fn what_is_made_of_a_file_follows_its_name_and_goes_with_it() {
    let mut b = Bench::new("names");
    picture(&b.outside("logo.png"));
    let logo = b.import("logo.png");
    b.place(&[Source::Picture(logo.clone())]);
    let film = |b: &Bench, file: &str| {
        let known = super::Known { app: &b.app };
        known.film(&Source::Picture(file.to_owned()))
    };
    b.until("drawn from", |b| film(b, &logo).is_some());
    let was = film(&b, &logo).unwrap().texture;

    b.app.rename_file(&logo, "mark");
    let mark = "assets/mark.png";
    assert_eq!(b.clips(RowKind::Picture)[0].source.asset(), Some(mark));
    b.frame();
    assert_eq!(film(&b, mark).map(|f| f.texture), Some(was), "the same one");
    assert_eq!(b.state(&Source::Picture(mark.to_owned())), State::Ready);

    b.app.remove_file(mark);
    assert_eq!(b.cached(), 1, "a file on a timeline is in use");
    let taken = b.clips(RowKind::Picture)[0].id;
    let edit = Command::EditTimeline {
        node: b.node,
        edit: Edit::new("Remove", vec![crate::timeline::edit::Change::Take(taken)]),
    };
    b.app.apply(edit).unwrap();
    b.app.remove_file(mark);
    assert_eq!(b.cached(), 0);
}

/// A file that is not where the project says is missing, until it is there again.
#[test]
fn a_file_that_is_gone_is_missing_until_it_is_back() {
    let mut b = Bench::new("missing");
    picture(&b.outside("logo.png"));
    let logo = Source::Picture(b.import("logo.png"));
    b.place(std::slice::from_ref(&logo));
    let path = b.app.project().resolve("assets/logo.png");
    let away = b.outside("away.png");
    std::fs::rename(&path, &away).unwrap();
    b.until("missing", |b| b.state(&logo) == State::Missing);
    std::fs::rename(&away, &path).unwrap();
    b.until("back", |b| b.state(&logo) == State::Ready);

    // One that is there and is no picture can no more be shown.
    std::fs::write(b.outside("text.png"), "this is no picture").unwrap();
    let text = Source::Picture(b.import("text.png"));
    b.place(std::slice::from_ref(&text));
    b.until("read", |b| b.state(&text) == State::Unreadable);
    // Until there is a picture in its place.
    picture(&b.app.project().resolve("assets/text.png"));
    b.until("another", |b| b.state(&text) == State::Ready);

    // A patch is missing once its Output is gone.
    let gone = Source::Output(NodeId(9999));
    assert_eq!(b.state(&gone), State::Missing);
    // Nor is a timeline a patch, itself least of all.
    assert_eq!(b.state(&Source::Output(b.node)), State::Missing);
}

/// **A clip whose file is on its way is being prepared**, and not missing for a moment as it lands.
#[test]
fn a_clip_of_an_import_is_prepared_until_its_file_is_here() {
    let mut b = Bench::new("coming");
    let logo = b.outside("logo.png");
    picture(&logo);
    // A picture with much behind it, which nobody reads.
    let file = std::fs::File::options().write(true).open(&logo).unwrap();
    file.set_len(crate::project::copying::BIG).unwrap();
    let logo = Source::Picture(b.import("logo.png"));
    b.place(std::slice::from_ref(&logo));
    let out = b.outside("out");
    let on = b.app.active_workspace().unwrap();
    let (project, graph) = (b.app.project(), b.app.graph());
    let file = project.export_workspace(graph, on, &out).unwrap().file;

    let next = b.outside("next");
    b.app.new_project(next);
    b.app.import_workspace_file(&file);
    // Longer than between two looks at the disk.
    let since = Instant::now();
    while since.elapsed() < Duration::from_millis(1500) {
        b.app.keep_media(&b.ctx);
        assert_eq!(b.state(&logo), State::Preparing(None));
        std::thread::sleep(Duration::from_millis(5));
    }
    while b.app.poll_files() {}
    let since = Instant::now();
    while since.elapsed() < Duration::from_millis(1500) {
        b.app.keep_media(&b.ctx);
        assert_eq!(b.state(&logo), State::Ready);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// **A clip says how far its conversion is, whoever asked for it**: here nobody does until this
/// does, and what the timeline waits for is what a Video node would have made.
#[test]
fn a_video_is_being_prepared_until_it_is_converted() {
    let Some(codec) = Codec::probe() else {
        eprintln!("no hardware codec pair here; skipping");
        return;
    };
    let mut b = Bench::new("converted");
    film(&b.outside("clip.mkv"), (1280, 720));
    let file = b.import("clip.mkv");
    let video = Source::Video(file.clone());
    b.place(std::slice::from_ref(&video));
    b.until("looked for", |b| b.state(&video) == State::Preparing(None));
    let sound = Source::Sound(file.clone());
    assert_eq!(b.state(&sound), State::Ready, "a sound is not converted");

    let source = b.app.project().resolve(&file);
    let settings = Settings {
        short_side: 1080,
        codec,
    };
    let cache = b.app.project().cache_dir();
    let copy = clip::cache_path(&cache, &source, settings).unwrap();
    let job = Transcode::start(source, copy.clone(), settings);
    b.frame();
    let State::Preparing(Some(far)) = b.state(&video) else {
        panic!("{:?} while it is converted", b.state(&video));
    };
    assert!((0.0..=1.0).contains(&far), "{far}");
    b.until("ready", |b| b.state(&video) == State::Ready);
    assert!(job.result().unwrap().is_ok() && copy.is_file());
}

/// Every Output is offered under its workspace's name, a second one on a workspace counted, and
/// a timeline is not.
#[test]
fn the_patches_are_every_output_that_is_no_timeline() {
    let mut b = Bench::new("patches");
    let first = b.app.graph().default_workspace();
    for _ in 0..2 {
        let add = Command::AddNode {
            slug: "output",
            at: emath::Pos2::ZERO,
            workspace: first,
        };
        b.app.apply(add).unwrap();
    }
    b.app.add_workspace(WorkspaceKind::Timeline);
    let is: Vec<_> = b.app.patches().iter().map(|p| p.name.clone()).collect();
    assert_eq!(is, ["Workspace 1", "Workspace 1 · 2"]);

    let patch = b.app.patches()[0].node;
    let size = Command::SetOption {
        node: patch,
        key: "resolution",
        value: "640x480".to_owned(),
    };
    b.app.apply(size).unwrap();
    let shape = b.app.patch_shape(&Source::Output(patch)).unwrap();
    assert_eq!((shape.size, shape.seconds), (Some((640, 480)), None));

    // At the playhead of the one in front, as a clip of a patch.
    let (node, _) = b.app.timeline_here().unwrap();
    assert_ne!(node, b.node);
    b.app.add_to_timeline(vec![(Source::Output(patch), None)]);
    b.frame();
    let timeline = b.app.graph().get(node).unwrap().timeline().unwrap();
    let clips: Vec<_> = timeline.clips().map(|c| (&c.source, c.start)).collect();
    assert_eq!(clips, [(&Source::Output(patch), 0)]);
}

/// **A timeline is in front where its own tab is, and where a patch made of it is**: one a clip of
/// it is shown through, or one of its clips that is made of what is beneath it. Of two, the one
/// that was in front last.
#[test]
fn a_patch_in_front_is_of_its_timeline() {
    let mut b = Bench::new("facing");
    let (first, on) = (b.app.graph().default_workspace(), b.on);
    let words = || Source::Text(crate::timeline::words::Words::new("a word"));
    b.place(&[words()]);
    let clip = b.timeline().clips().next().unwrap().id;
    b.app.make_patch_of(b.node, clip);
    let patch = b.app.active_workspace().unwrap();
    assert_ne!(patch, on);
    let through = b.timeline().clip(clip).unwrap().through.unwrap();
    let front = |b: &mut Bench, on: WorkspaceId| {
        b.app.open_workspace(on);
        b.app.face();
        b.app.timeline_in_front()
    };
    assert_eq!(front(&mut b, patch), Some(b.node));
    assert_eq!(front(&mut b, first), None);

    // Another that shows the same patch, as a clip of its own, is not one it is of: nothing in
    // the patch comes from there.
    b.app.add_workspace(WorkspaceKind::Timeline);
    let other_on = b.app.active_workspace().unwrap();
    let (other, _) = b.app.graph().timeline_on(other_on).unwrap();
    b.app.add_to_timeline(vec![(Source::Output(through), None)]);
    b.frame();
    assert_eq!(front(&mut b, other_on), Some(other));
    assert_eq!(front(&mut b, patch), Some(b.node));

    // With what is beneath a clip in it as well it is of both.
    let add = Command::AddNode {
        slug: "lens",
        at: emath::Pos2::ZERO,
        workspace: patch,
    };
    b.app.apply(add).unwrap();
    let lens = b.app.graph().iter().map(|(id, _)| id).max().unwrap();
    let cable = Command::Connect {
        from: PortRef::new(lens, "frame"),
        to: PortRef::new(through, "input"),
    };
    b.app.apply(cable).unwrap();
    assert_eq!(front(&mut b, other_on), Some(other));
    assert_eq!(front(&mut b, first), None);
    assert_eq!(front(&mut b, patch), Some(other), "the last in front");
    assert_eq!(front(&mut b, on), Some(b.node));
    assert_eq!(front(&mut b, patch), Some(b.node));

    // With the last in front gone it is of the one that is left.
    assert_eq!(front(&mut b, other_on), Some(other));
    b.app.apply(Command::RemoveNodes(vec![other])).unwrap();
    assert_eq!(front(&mut b, patch), Some(b.node));
}

/// **A file of captions is a row of its own**, in one step, whether it is let go of over the
/// window or asked for, and what a row says is written as it was read.
#[test]
fn a_file_of_captions_is_a_row_and_a_row_is_a_file() {
    let mut b = Bench::new("captions");
    let file = b.outside("talk.srt");
    let said = "1\n00:00:01,000 --> 00:00:02,500\nHello\n\n\
                2\n00:00:03,000 --> 00:00:04,000\nyou two\nthere\n\n";
    std::fs::write(&file, said).unwrap();
    let undo = b.app.undo_len();
    b.app.hold_for_timeline(b.node, vec![file.clone()]);
    b.app.land_on_timeline();
    let row = b.timeline().rows[0].clone();
    assert!(row.captions.is_some(), "in front of the rest");
    let at: Vec<_> = row.clips.iter().map(|c| (c.start, c.end())).collect();
    assert_eq!(at, [(30, 75), (90, 120)]);
    assert_eq!(b.app.undo_len(), undo + 1);

    let to = b.outside("written");
    b.app.write_captions(b.node, row.id, to.clone());
    let written = std::fs::read_to_string(to.with_extension("srt")).unwrap();
    assert_eq!(written, said);
    // Whatever it is asked to be called, it is a `.srt`.
    b.app.write_captions(b.node, row.id, b.outside("web.vtt"));
    assert!(b.outside("web.vtt.srt").is_file());

    // Nothing is put down for a file with nothing in it to say.
    std::fs::write(&file, "not captions").unwrap();
    b.app.read_captions(b.node, &file);
    assert_eq!(b.app.undo_len(), undo + 1);
}

/// **A patch of a clip is one step**: a workspace called what the clip is, holding the clip and
/// an Output as large as its picture, open, with the clip shown through it. Undone, the clip is
/// bare and the workspace is gone.
#[test]
fn a_patch_is_made_of_a_clip_in_one_step() {
    let mut b = Bench::new("patch");
    picture(&b.outside("logo.png"));
    let file = b.import("logo.png");
    b.place(&[Source::Picture(file), Source::Text(Words::new("Hello"))]);
    b.until("measured", |b| {
        b.app.media.shapes().contains_key("assets/logo.png")
    });
    let clips: Vec<ClipId> = b.clips(RowKind::Picture).iter().map(|c| c.id).collect();
    let before = b.timeline().clone();
    let (undo, spaces) = (b.app.undo_len(), b.app.graph().workspaces().len());

    b.app.make_patch_of(b.node, clips[0]);
    assert_eq!(b.app.undo_len(), undo + 1);
    let made = b.app.graph().workspaces().last().unwrap().clone();
    assert_eq!(made.name, "logo");
    assert_eq!(b.app.active_workspace(), Some(made.id));
    let on: Vec<_> = b.app.graph().on_workspace(made.id).collect();
    let slugs: Vec<_> = on.iter().map(|(_, n)| n.def.slug).collect();
    assert_eq!(slugs, ["clip", "output"]);
    let (output, node) = on[1];
    assert_eq!(crate::nodes::output::resolution_of(node), (80, 40));
    let cabled = b
        .app
        .graph()
        .source_of(PortRef::new(output, "input"))
        .is_some();
    assert!(cabled, "the clip into the Output");
    let clip = b.timeline().clip(clips[0]).unwrap();
    assert_eq!((clip.through, clip.patch()), (Some(output), Some(output)));
    assert_eq!(b.timeline().clip(clips[1]).unwrap().through, None);

    // Words have the whole frame, and a second patch of one name is counted.
    b.app.make_patch_of(b.node, clips[1]);
    let words = b.timeline().clip(clips[1]).unwrap().through.unwrap();
    let node = b.app.graph().get(words).unwrap();
    assert_eq!(crate::nodes::output::resolution_of(node), (1920, 1080));
    b.app.make_patch_of(b.node, clips[0]);
    let names: Vec<_> = b
        .app
        .graph()
        .workspaces()
        .iter()
        .map(|w| w.name.clone())
        .collect();
    assert_eq!(names[spaces..], ["logo", "Hello", "logo 2"]);

    for _ in 0..3 {
        assert!(b.app.undo());
    }
    assert_eq!(*b.timeline(), before);
    assert_eq!(b.app.graph().workspaces().len(), spaces);
}

/// **Clips given one effect together share a patch where their pictures are of one size**, since an
/// Output has one, and those of another size have one of their own, all in one step.
#[test]
fn clips_of_two_sizes_have_a_patch_for_each() {
    let mut b = Bench::new("sizes");
    let names = ["wide.png", "same.png", "tall.png"];
    picture(&b.outside(names[0]));
    for (name, wide, high) in [(names[1], 80, 40), (names[2], 40, 80)] {
        let picture = image::RgbaImage::new(wide, high);
        picture.save(b.outside(name)).unwrap();
    }
    let files = names.map(|name| Source::Picture(b.import(name)));
    b.place(&files);
    b.until("measured", |b| b.app.media.shapes().len() == 3);
    let ids: Vec<ClipId> = b.clips(RowKind::Picture).iter().map(|c| c.id).collect();
    let (undo, spaces) = (b.app.undo_len(), b.app.graph().workspaces().len());

    b.app
        .add_effect(b.node, "blur", On::Clips(ids.iter().copied().collect()));
    assert_eq!(b.app.undo_len(), undo + 1);
    let through = |b: &Bench| {
        let of = |id: &ClipId| b.timeline().clip(*id).unwrap().through;
        ids.iter().map(of).collect::<Vec<_>>()
    };
    let on = through(&b);
    assert_eq!(on[0], on[1]);
    let size = |id: Option<NodeId>| {
        let node = b.app.graph().get(id.unwrap()).unwrap();
        crate::nodes::output::resolution_of(node)
    };
    assert_eq!((size(on[0]), size(on[2])), ((80, 40), (40, 80)));
    let made = &b.app.graph().workspaces()[spaces..];
    let made: Vec<_> = made.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(made, ["wide", "tall"]);
    // Where patches are listed, each says what it does to a clip.
    let listed = b.app.patches();
    let does = |name: &str| {
        listed
            .iter()
            .find(|p| p.name == name)
            .unwrap()
            .effects
            .clone()
    };
    assert_eq!((does("wide"), does("tall")), (vec!["Blur"], vec!["Blur"]));

    assert!(b.app.undo());
    assert_eq!(through(&b), [None; 3]);
    assert_eq!(b.app.graph().workspaces().len(), spaces);
}

/// A clip on a locked row gets no patch and no effect, alone or with others.
#[test]
fn a_clip_on_a_locked_row_is_not_patched() {
    let mut b = Bench::new("locked");
    picture(&b.outside("still.png"));
    let still = Source::Picture(b.import("still.png"));
    b.place(std::slice::from_ref(&still));
    b.until("measured", |b| b.app.media.shapes().len() == 1);
    let id = b.clips(RowKind::Picture)[0].id;
    let row = b.timeline().find(id).unwrap().0.id;
    let lock = Command::EditTimeline {
        node: b.node,
        edit: Edit::new("Lock row", vec![Change::Lock(row, true)]),
    };
    b.app.apply(lock).unwrap();
    let before = b.timeline().clone();
    let undo = b.app.undo_len();
    b.app.make_patch_of(b.node, id);
    b.app
        .add_effect(b.node, "blur", On::Clips(BTreeSet::from([id])));
    assert_eq!((b.timeline(), b.app.undo_len()), (&before, undo));

    // What is open is beside it, and has the effect alone.
    b.place(&[still]);
    let ids: BTreeSet<ClipId> = b.clips(RowKind::Picture).iter().map(|c| c.id).collect();
    assert_eq!(ids.len(), 2);
    b.app.add_effect(b.node, "blur", On::Clips(ids));
    let clips = b.timeline().clips();
    let patched: Vec<bool> = clips.map(|c| c.through.is_some()).collect();
    assert_eq!(patched.iter().filter(|p| **p).count(), 1);
    assert!(b.timeline().clip(id).unwrap().through.is_none());
}
