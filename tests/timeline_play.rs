// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: a timeline playing. Its clips are real files, converted and decoded as in the app;
//! what is held is the frame of the file each frame of the timeline shows, when a decoder is
//! opened and closed, and the samples of its sound.
//!
//! One at a time, since every file being made listens to the one mix the process has.

#[path = "common/media.rs"]
mod media;

mod common;

use common::{add_on, picture_on};
use media::{RATE, film, wav};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use supersilvia::audio::Monitor;
use supersilvia::audio::monitor::Listening;
use supersilvia::audio::tape::{Stereo, Takes, Tape};
use supersilvia::graph::{ControlValue, NodeId, PortRef, WorkspaceId, WorkspaceKind};
use supersilvia::maininput::AudioSource;
use supersilvia::mixer::Channel;
use supersilvia::timeline::edit::{Change, Edit, cutting};
use supersilvia::timeline::tag::Of;
use supersilvia::timeline::words::Words;
use supersilvia::timeline::{
    Clip, ClipId, Knob, Layers, Picture, Row, RowId, RowKind, Source, Timeline,
};
use supersilvia::transport::Command as Transport;
use supersilvia::ui::maininput::MainInputAction;
use supersilvia::video::clip::{Codec, poster_path};
use supersilvia::{App, Command};

const FRAME: f64 = 1.0 / 30.0;

/// A timeline in front, in a project of its own.
struct Show {
    app: App,
    node: NodeId,
    root: PathBuf,
    _alone: MutexGuard<'static, ()>,
}

impl Drop for Show {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Show {
    fn new(name: &str) -> Self {
        static ONE: Mutex<()> = Mutex::new(());
        let alone = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let root = std::env::temp_dir().join(format!("supersilvia-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut app = App::headless();
        app.new_project(root.clone());
        std::fs::create_dir_all(root.join("assets")).unwrap();
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().expect("a new tab shows");
        let (node, _) = app.graph().timeline_on(on).expect("born holding one");
        let mut show = Self {
            app,
            node,
            root,
            _alone: alone,
        };
        // It has the playhead from the first tick it is on screen for.
        show.tick(0.0);
        show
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

    fn tick(&mut self, dt: f64) {
        self.app.push_inputs();
        self.app.publish_plan();
        self.app.tick(dt as f32);
    }

    /// A hand on the timeline's own transport.
    fn transport(&mut self, command: Transport) {
        self.app.timeline_transport(self.node, command);
    }

    /// Put the playhead at the middle of a frame.
    fn seek(&mut self, frame: i64) {
        let at = (frame as f64 + 0.5) * FRAME;
        self.transport(Transport::Seek(at));
    }

    /// Tick where it stands until `done`.
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            self.tick(0.0);
            if done(self) {
                return;
            }
            assert!(Instant::now() < deadline, "{what}: {}", self.report());
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn report(&self) -> String {
        self.app.cpu_report(self.node)
    }

    /// Cable a clip into a patch of its own, which is in front.
    fn patch_of(&mut self, id: u32) -> WorkspaceId {
        self.app.add_workspace(WorkspaceKind::Video);
        let on = self.app.active_workspace().unwrap();
        let output = self.app.graph().shown_output(on).unwrap();
        let (timeline, of) = (self.node, Of::clip(ClipId(id)));
        let to = PortRef::new(output, "input");
        self.app.apply(Command::Tag { timeline, of, to }).unwrap();
        on
    }

    fn layers(&self) -> Arc<Layers> {
        let synth = self.app.ticked().expect("inline");
        synth.layers(self.node).cloned().unwrap_or_default()
    }

    /// The slot each picture on screen is in, back first.
    fn slots(&self) -> Vec<&'static str> {
        let layers = self.layers();
        let slot = |picture| match picture {
            Picture::Source(port) => port.key,
            Picture::Output(_) => "output",
        };
        layers.layers.iter().map(|l| slot(l.shot.picture)).collect()
    }

    /// What is open: each slot, its file, and the frame of it that is in.
    fn open(&self) -> Vec<(String, String, Option<u64>)> {
        let report = self.report();
        let open = report.split("debug ").nth(1).unwrap_or_default();
        let open = open.trim_start_matches("Some(\"").trim_end_matches("\")");
        let slots = open.split(", ").filter(|s| s.starts_with("clip"));
        slots
            .map(|slot| {
                let mut words = slot.split(' ');
                let mut next = || words.next().unwrap_or_default().to_string();
                (next(), next(), next().parse().ok())
            })
            .collect()
    }

    /// The frame of its file the picture at the back is.
    fn shows(&self) -> Option<u64> {
        let slot = *self.slots().first()?;
        self.open().into_iter().find(|(s, _, _)| s == slot)?.2
    }

    /// A video of 60 frames at 30, and what a clip of it plays.
    fn video(&self, name: &str) -> Option<Source> {
        self.filmed(name, 60, (320, 240))
    }

    /// The same of so many frames, this large.
    fn filmed(&self, name: &str, frames: u32, size: (u32, u32)) -> Option<Source> {
        let Some(codec) = Codec::probe() else {
            eprintln!("no hardware codec pair here; skipping");
            return None;
        };
        let path = self.root.join(format!("assets/{name}.mp4"));
        film(&path, &codec, frames, size);
        Some(Source::Video(format!("assets/{name}.mp4")))
    }

    /// A sound whose sample `i` is what `sample` says it is, and what a clip of it plays.
    fn sound(&self, name: &str, seconds: usize, sample: impl Fn(usize) -> [i16; 2]) -> Source {
        let path = self.root.join(format!("assets/{name}.wav"));
        wav(&path, (0..RATE * seconds).map(sample));
        Source::Sound(format!("assets/{name}.wav"))
    }

    /// Play the timeline from its start in ticks of a sixtieth, and what a file of it hears in
    /// `seconds`.
    fn heard(&mut self, takes: Takes, seconds: f64) -> Vec<Stereo> {
        self.transport(Transport::Seek(0.0));
        self.tick(0.0);
        let start = self.app.clock().elapsed();
        let tape: Listening = Monitor::shared().listen(Tape::new(takes, start, 0.0));
        self.transport(Transport::Play);
        for _ in 0..(seconds * 60.0).round() as usize {
            self.tick(1.0 / 60.0);
        }
        self.transport(Transport::Pause);
        tape.rest(start + seconds - 0.01)
    }
}

fn clip(id: u32, source: &Source, start: i64, length: i64) -> Clip {
    Clip::new(ClipId(id), source.clone(), start, length)
}

/// The same with the frame of its file it starts on, and its speed.
fn piece(clip: Clip, from: f64, speed: f64) -> Clip {
    Clip {
        from: from * FRAME,
        speed,
        ..clip
    }
}

/// **Every frame of the timeline shows its own frame of the file**, forward, backward, held and
/// at twice the speed, wherever the playhead is put and in whatever order.
#[test]
fn every_frame_shows_its_own_frame_of_the_file() {
    let mut show = Show::new("tl-frames");
    let Some(video) = show.video("a") else { return };
    show.put(vec![
        piece(clip(10, &video, 0, 6), 5.0, 1.0),
        piece(clip(11, &video, 6, 6), 20.0, -1.0),
        piece(clip(12, &video, 12, 4), 33.0, 0.0),
        piece(clip(13, &video, 16, 6), 40.0, 2.0),
        // Past the end of the file, its last frame is held.
        piece(clip(14, &video, 24, 4), 58.0, 1.0),
    ]);
    let want: Vec<Option<u64>> = [
        vec![5, 6, 7, 8, 9, 10],
        vec![20, 19, 18, 17, 16, 15],
        vec![33, 33, 33, 33],
        vec![40, 42, 44, 46, 48, 50],
        vec![99, 99],
        vec![58, 59, 59, 59],
    ]
    .concat()
    .into_iter()
    .map(|n| (n != 99).then_some(n))
    .collect();
    let order = (0..28).chain([20, 3, 14, 27, 9, 25, 0]);
    for frame in order {
        show.seek(frame);
        let want = want[frame as usize];
        show.until("the frame", |s| s.shows() == want);
    }
    // And played, a frame a tick, with a moment for the decoder.
    show.seek(0);
    show.until("the first", |s| s.shows() == Some(5));
    show.transport(Transport::Play);
    for frame in 1..28 {
        show.tick(FRAME);
        show.transport(Transport::Pause);
        let want = want[frame];
        show.until("the frame played to", |s| s.shows() == want);
        show.transport(Transport::Play);
    }
}

/// A clip is open before it is on, on its first frame, and closed once it is behind.
#[test]
fn the_next_clip_is_open_before_its_cut_and_closed_after() {
    let mut show = Show::new("tl-ahead");
    let Some(first) = show.video("a") else { return };
    let second = show.video("b").unwrap();
    show.put(vec![
        clip(10, &first, 0, 60),
        piece(clip(11, &second, 60, 60), 7.0, 1.0),
    ]);
    let files = |s: &Show| -> Vec<String> { s.open().into_iter().map(|o| o.1).collect() };
    show.seek(10);
    show.until("the first", |s| s.shows() == Some(10));
    // Both are converted by then, and the second is not wanted yet.
    show.until("the second converted", |s| {
        !s.report().contains("Preparing")
    });
    for _ in 0..20 {
        show.tick(0.0);
    }
    assert_eq!(files(&show), ["assets/a.mp4"]);
    show.seek(35);
    show.until("the second open on its first frame", |s| {
        s.open()
            .iter()
            .any(|o| o.1 == "assets/b.mp4" && o.2 == Some(7))
    });
    assert_eq!(show.slots().len(), 1, "and not on screen");
    // Its frame is in its slot already, so the cut shows it on its own tick.
    let slot = show.open().into_iter().find(|o| o.1 == "assets/b.mp4");
    let slot = slot.unwrap().0;
    show.seek(60);
    show.tick(0.0);
    assert_eq!(show.slots(), [slot.as_str()]);
    show.until("the first closed", |s| files(s) == ["assets/b.mp4"]);
}

/// Cut in two and left where it was, a clip plays through the cut on one decoder; and two clips
/// of one file on screen at once have one each.
#[test]
fn a_decoder_plays_through_a_cut_that_shows_no_cut() {
    let mut show = Show::new("tl-through");
    let Some(video) = show.video("a") else { return };
    show.put(vec![clip(10, &video, 0, 60)]);
    let cut = cutting(&show.timeline(), &[ClipId(10)].into(), 20);
    show.edit(cut);
    assert_eq!(show.timeline().clips().count(), 2);
    show.seek(19);
    show.until("the frame before", |s| s.shows() == Some(19));
    let slot = show.slots();
    show.seek(20);
    show.until("the frame after", |s| s.shows() == Some(20));
    assert_eq!(show.slots(), slot);
    assert_eq!(show.open().len(), 1);

    let mut row = supersilvia::timeline::Row::new(RowId(50), RowKind::Picture);
    row.clips = vec![piece(clip(51, &video, 0, 60), 3.0, 1.0)];
    show.edit(vec![Change::AddRow { row, at: 0 }]);
    show.until("both", |s| {
        let mut at: Vec<_> = s.open().into_iter().map(|o| o.2).collect();
        at.sort_unstable();
        at == [Some(20), Some(23)]
    });
    assert_eq!(show.slots().len(), 2);
}

/// Dragged across cuts between files, the picture is always something: what was there stays until
/// what is wanted is in.
#[test]
fn a_scrub_never_shows_a_hole() {
    let mut show = Show::new("tl-scrub");
    let Some(first) = show.video("a") else { return };
    let second = show.video("b").unwrap();
    show.put(vec![clip(10, &first, 0, 50), clip(11, &second, 50, 50)]);
    show.until("both converted", |s| {
        s.shows() == Some(0) && !s.report().contains("Preparing")
    });
    for frame in [90, 10, 70, 95, 3, 49, 50, 20] {
        show.seek(frame);
        for _ in 0..5 {
            show.tick(0.0);
            assert_eq!(show.slots().len(), 1, "at frame {frame}");
            std::thread::sleep(Duration::from_millis(3));
        }
    }
}

/// How far behind the playhead the picture is when it is moved sixty times a second, in as long as
/// that takes: by a hand, which is `0x`, and at the rates of the keys. Run it by its name, with
/// `--nocapture`.
#[test]
#[ignore = "prints a measurement"]
fn how_well_the_picture_keeps_up() {
    let mut show = Show::new("tl-wound");
    let Some(film) = show.filmed("film", 1200, (1920, 1080)) else {
        return;
    };
    show.put(vec![clip(10, &film, 0, 1200)]);
    show.until("converted", |s| {
        s.shows() == Some(0) && !s.report().contains("Preparing")
    });
    for rate in [0, 1, 2, 4, 8, -1, -2, -4] {
        let place = |t: f64| match rate {
            // A hand, back and forth over two hundred frames, about as fast as twice.
            0 => 600.0 + 100.0 * (t * 0.6).sin(),
            rate => 600.0 + f64::from(rate) * 30.0 * t,
        };
        show.seek(600);
        show.until("there", |s| s.shows() == Some(600));
        let (from, mut behind, mut seen) = (Instant::now(), Vec::new(), Vec::new());
        for pass in 1..=140_u32 {
            let next = Duration::from_secs_f64(f64::from(pass) / 60.0);
            std::thread::sleep(next.saturating_sub(from.elapsed()));
            let want = place(from.elapsed().as_secs_f64()).floor() as i64;
            show.seek(want);
            show.tick(0.0);
            let shown = show.shows().expect("a picture") as i64;
            behind.push((want - shown).abs());
            seen.push(shown);
        }
        seen.dedup();
        behind.sort_unstable();
        let (middle, most) = (behind[70], behind[139]);
        let rate = seen.len() as f64 / from.elapsed().as_secs_f64();
        println!(
            "{rate}x: {middle} frames behind, {most} at the most, {rate:.0} pictures a second"
        );
    }
}

/// Until a video is converted the picture the project keeps of it stands in.
#[test]
fn a_poster_stands_in_until_a_clip_is_converted() {
    let mut show = Show::new("tl-poster");
    let Some(video) = show.video("a") else { return };
    let cache = show.app.project().cache_dir();
    let poster = poster_path(&cache, &show.root.join("assets/a.mp4")).unwrap();
    std::fs::create_dir_all(&cache).unwrap();
    let image = supersilvia::video::png::Image::new(64, 36);
    supersilvia::video::png::write(&poster, &image).unwrap();
    show.put(vec![clip(10, &video, 0, 60)]);
    let node = show.node;
    let width = move |s: &Show| {
        let slot = *s.slots().first()?;
        Some(s.app.frame(PortRef::new(node, slot))?.width)
    };
    show.until("the poster", |s| width(s) == Some(64));
    show.until("the clip", |s| width(s) == Some(320));
}

/// A still stands, and a GIF plays by its own delays, sped up where its clip is.
#[test]
fn a_still_and_a_gif_are_at_their_own_time() {
    let mut show = Show::new("tl-stills");
    let mut still = supersilvia::video::png::Image::new(2, 1);
    still.rgba = [[9, 9, 9, 255]; 2].concat();
    supersilvia::video::png::write(&show.root.join("assets/still.png"), &still).unwrap();
    // Four frames of a tenth of a second, each a gray of its own.
    let file = std::fs::File::create(show.root.join("assets/four.gif")).unwrap();
    let mut encoder = image::codecs::gif::GifEncoder::new(file);
    for gray in [0u8, 80, 160, 240] {
        let picture = image::RgbaImage::from_pixel(2, 2, image::Rgba([gray, gray, gray, 255]));
        let delay = image::Delay::from_numer_denom_ms(100, 1);
        encoder
            .encode_frame(image::Frame::from_parts(picture, 0, 0, delay))
            .unwrap();
    }
    drop(encoder);
    let picture = |name: &str| Source::Picture(format!("assets/{name}"));
    show.put(vec![
        clip(10, &picture("still.png"), 0, 30),
        clip(11, &picture("four.gif"), 30, 12),
        piece(clip(12, &picture("four.gif"), 42, 6), 0.0, 2.0),
    ]);
    let node = show.node;
    let gray = move |s: &Show| {
        let slot = *s.slots().first()?;
        let frame = s.app.frame(PortRef::new(node, slot))?;
        frame.bytes()?.first().copied()
    };
    // At 30, three frames of the timeline to one of the GIF's, and at twice the speed half that.
    for (frame, want) in [
        (0, 9),
        (29, 9),
        (30, 0),
        (32, 0),
        (33, 80),
        (41, 240),
        (42, 0),
        (44, 80),
        (47, 240),
    ] {
        show.seek(frame);
        show.until(&format!("the picture at {frame}"), |s| {
            gray(s).is_some_and(|got| got.abs_diff(want) < 3)
        });
    }
}

/// What is not there shows nothing, is said, and holds up nothing else.
#[test]
fn a_missing_file_and_a_patch_that_is_gone_are_said() {
    let mut show = Show::new("tl-missing");
    if show.video("a").is_none() {
        return;
    }
    let gone = |file: &str| format!("assets/{file}");
    show.put(vec![
        clip(10, &Source::Video(gone("lost.mp4")), 0, 30),
        clip(11, &Source::Output(NodeId(900)), 30, 30),
        clip(12, &Source::Sound(gone("lost.wav")), 0, 30),
    ]);
    show.until("said", |s| {
        s.report().contains("lost.mp4: cannot be found, and 1 more")
    });
    assert!(show.slots().is_empty());
    show.seek(40);
    show.until("the patch", |s| s.report().contains("and 2 more"));
    assert!(show.slots().is_empty());
}

/// **A file on its way into the project is not missing.** Nothing is said of it, and what plays it
/// has it as soon as it is whole: a still, a sound, and an Image/GIF node, which looks for a file
/// once.
#[test]
fn a_file_on_its_way_is_not_missing() {
    let mut show = Show::new("tl-coming");
    let still = show.root.join("assets/still.png");
    let mut gray = supersilvia::video::png::Image::new(2, 1);
    gray.rgba = [[90, 90, 90, 255]; 2].concat();
    supersilvia::video::png::write(&still, &gray).unwrap();
    // As large as what is copied on a thread.
    let file = std::fs::File::options().write(true).open(&still).unwrap();
    file.set_len(supersilvia::project::copying::BIG).unwrap();
    let tone = show.sound("tone", 2, |i| [(i % 100) as i16 * 100; 2]);
    let still = Source::Picture("assets/still.png".to_owned());
    show.put(vec![clip(10, &still, 0, 60), clip(11, &tone, 0, 60)]);
    let patch = show.app.graph().default_workspace();
    let picture = add_on(&mut show.app, "imagegif", patch);
    let (key, value) = ("file", "assets/still.png".to_owned());
    let node = picture;
    let set = Command::SetOption { node, key, value };
    show.app.apply(set).unwrap();
    let out = show.root.join("out");
    let export = |on| {
        let (project, graph) = (show.app.project(), show.app.graph());
        project.export_workspace(graph, on, &out).unwrap().file
    };
    let film = export(show.app.active_workspace().unwrap());
    let patch = export(patch);

    for (next, file) in [("next", film), ("last", patch)] {
        show.app.new_project(show.root.join(next));
        show.app.import_workspace_file(&file);
        let is = |n: &supersilvia::graph::Node| n.timeline().is_some() || n.def.slug == "imagegif";
        let node = show.app.graph().iter().find(|(_, n)| is(n)).unwrap().0;
        show.node = node;
        let said = |show: &Show| {
            let report = show.report();
            assert!(
                !report.contains("found") && !report.contains("No such"),
                "{report}"
            );
        };
        let since = Instant::now();
        while since.elapsed() < Duration::from_millis(300) {
            show.tick(0.0);
            said(&show);
            std::thread::sleep(Duration::from_millis(2));
        }
        while show.app.poll_files() {}
        show.until("the still", |s| {
            said(s);
            let slot = s.slots().first().copied().unwrap_or("output");
            let frame = s.app.frame(PortRef::new(node, slot));
            let byte = frame.and_then(|f| f.bytes()?.first().copied());
            byte.is_some_and(|gray| gray.abs_diff(90) < 3)
        });
        if show.app.graph().get(node).unwrap().timeline().is_some() {
            show.until("the sound", |s| !s.report().contains("Reading"));
            let heard = show.heard(Takes::Timeline(node), 0.5);
            assert!(
                heard.iter().any(|[l, _]| l.abs() > 0.1),
                "the sound is here"
            );
        }
    }
}

/// Patches are warmed up before their clips, while it plays.
#[test]
fn a_patch_is_warming_before_its_clip() {
    let mut show = Show::new("tl-warming");
    let on = show.app.graph().default_workspace();
    let patch = picture_on(&mut show.app, on);
    show.put(vec![clip(10, &Source::Output(patch), 60, 30)]);
    show.seek(35);
    show.tick(0.0);
    assert_eq!(show.layers().warming, [], "it stands still");
    show.transport(Transport::Play);
    show.tick(0.001);
    assert_eq!(show.layers().warming, [patch]);
    assert!(show.slots().is_empty());
    show.seek(60);
    show.tick(0.001);
    assert_eq!(show.slots(), ["output"]);
    assert_eq!(show.layers().warming, []);
}

/// **A patch of a clip has it as its timeline plays**: the clip runs through it, and the timeline is in
/// one place whichever tab is in front. A timeline of videos leaves the show's own playhead alone.
#[test]
fn a_patch_of_a_clip_plays_it() {
    let mut show = Show::new("tl-patch");
    let Some(video) = show.video("a") else { return };
    show.put(vec![piece(clip(10, &video, 0, 40), 5.0, 1.0)]);
    let patches = show.app.graph().default_workspace();
    show.app.open_workspace(patches);
    show.tick(0.0);
    show.app.transport(Transport::Seek(100.0));
    show.tick(0.0);
    let tab = {
        let node = show.app.graph().get(show.node).unwrap();
        *node.workspaces.iter().next().unwrap()
    };
    show.app.open_workspace(tab);
    show.tick(0.0);
    show.seek(0);
    show.until("the clip", |s| s.shows() == Some(5));

    let patch = show.patch_of(10);
    // The frame of the file that its tag has.
    let tag = show.app.graph().tags_of(show.node).next().unwrap().0;
    let has = |s: &Show| {
        let layers = s.layers();
        let Picture::Source(slot) = layers.of(tag).first()?.shot.picture else {
            return None;
        };
        let mut open = s.open().into_iter();
        open.find(|(open, _, _)| open == slot.key)?.2
    };
    show.until("the clip in it", |s| has(s) == Some(5));

    show.transport(Transport::Play);
    for next in 6..21 {
        show.tick(FRAME);
        show.transport(Transport::Pause);
        show.until("the next frame", |s| has(s) == Some(next));
        show.transport(Transport::Play);
    }
    show.tick(0.0);
    let head = show.app.timeline_head(show.node);
    assert!(head.playing);
    assert!((head.at - 15.5 * FRAME).abs() < 0.01, "{}", head.at);
    for tab in [tab, patch, patches] {
        show.app.open_workspace(tab);
        show.tick(0.0);
        assert_eq!(show.app.timeline_head(show.node), head);
    }
    let own = show.app.transport_state();
    assert!(
        own.playing && (own.playhead - 100.5).abs() < 0.01,
        "{own:?}"
    );
}

/// **A timeline nobody sees plays on and reads nothing**, and is where it should be as its tab is opened
/// again. Its lanes go on moving what they move.
#[test]
fn a_timeline_nobody_sees_reads_no_file() {
    let mut show = Show::new("tl-unseen");
    let Some(video) = show.video("a") else { return };
    show.put(vec![clip(10, &video, 0, 60)]);
    let patches = show.app.graph().default_workspace();
    let tab = show.app.active_workspace().unwrap();
    let mosaic = add_on(&mut show.app, "mosaic", patches);
    let (to, timeline) = (PortRef::new(mosaic, "cellSize"), show.node);
    let automate = Command::Automate {
        to,
        timeline,
        at: 0,
    };
    show.app.apply(automate).unwrap();
    show.app.open_workspace(tab);
    show.seek(0);
    show.until("the first frame", |s| s.shows() == Some(0));
    show.transport(Transport::Play);
    show.app.open_workspace(patches);
    let mut open = Vec::new();
    for _ in 0..30 {
        show.tick(FRAME);
        std::thread::sleep(Duration::from_millis(2));
        open.push(show.open());
    }
    open.dedup();
    assert_eq!(open.len(), 1, "{open:?}");
    let head = show.app.timeline_head(show.node);
    assert!(
        head.playing && (head.at - 30.5 * FRAME).abs() < 0.01,
        "{head:?}"
    );
    show.transport(Transport::Pause);
    show.app.open_workspace(tab);
    show.until("where it is", |s| s.shows() == Some(30));
}

/// Off its clip a patch has nothing of it, and it is not kept open for the patch.
#[test]
fn a_patch_has_nothing_of_a_clip_that_is_not_there() {
    let mut show = Show::new("tl-nothing");
    let Some(video) = show.video("a") else { return };
    show.put(vec![piece(clip(10, &video, 600, 10), 20.0, 1.0)]);
    show.patch_of(10);
    let tag = show.app.graph().tags_of(show.node).next().unwrap().0;
    show.seek(604);
    show.until("the clip", |s| s.layers().of(tag).len() == 1);
    for at in [0, 599, 610, 900] {
        show.seek(at);
        show.tick(0.0);
        assert!(show.layers().of(tag).is_empty(), "at {at}");
    }
    show.seek(0);
    show.until("it closed", |s| s.open().is_empty());
}

/// **A sound's tag is how loud it is at the playhead**, with its Volume and its fades, on the scale
/// of a sound that is heard: the same however the playhead came there, and with its row off.
#[test]
fn a_row_of_sounds_is_a_number() {
    let mut show = Show::new("tl-loud");
    // As far from nothing at every sample, so its mean over any stretch is a half.
    let sound = show.sound("a", 4, |i| [if i % 2 == 0 { 16384 } else { -16384 }; 2]);
    let mut quiet = clip(11, &sound, 60, 60);
    quiet.set(Knob::Volume, 0.5);
    show.put(vec![clip(10, &sound, 0, 60), quiet]);
    let patch = show.app.graph().default_workspace();
    let board = add_on(&mut show.app, "checkerboard", patch);
    let row = show
        .timeline()
        .rows
        .iter()
        .find(|r| r.kind == RowKind::Sound)
        .unwrap()
        .id;
    let tag = Command::Tag {
        timeline: show.node,
        of: Of::Row(row),
        to: PortRef::new(board, "frequency"),
    };
    show.app.apply(tag).unwrap();
    let port = {
        let graph = show.app.graph();
        let (id, _) = graph.tags_of(show.node).next().unwrap();
        PortRef::new(id, "volume")
    };
    let loud = |s: &Show| s.app.uniform(port).unwrap_or_default();
    show.seek(30);
    show.until("the sound", |s| loud(s) > 0.0);
    let at = |show: &mut Show, frame| {
        show.seek(frame);
        show.tick(0.0);
        loud(show)
    };
    for (frame, is) in [(30, 0.5), (90, 0.25), (200, 0.0)] {
        let loud = at(&mut show, frame);
        assert!((loud - is).abs() < 1e-3, "{loud} at {frame}");
    }

    // Played to a place it is what it is there with the playhead put down.
    at(&mut show, 85);
    show.transport(Transport::Play);
    let mut played = Vec::new();
    for _ in 0..12 {
        show.tick(FRAME);
        played.push((show.app.timeline_head(show.node).at, loud(&show)));
    }
    show.transport(Transport::Pause);
    for (at, was) in played {
        show.transport(Transport::Seek(at));
        show.tick(0.0);
        assert_eq!(loud(&show).to_bits(), was.to_bits(), "at {at}");
    }

    // Nothing of the row is heard, and the patch has it all the same.
    show.edit(vec![Change::SetRow {
        id: row,
        name: String::new(),
        off: true,
    }]);
    let muted = at(&mut show, 30);
    assert!((muted - 0.5).abs() < 1e-3, "{muted}");
}

/// Words are drawn for the clip that shows them, and the next clip's are ready before it.
#[test]
fn words_are_shown_in_their_turn() {
    let mut show = Show::new("tl-words");
    let words = |text: &str| Source::Text(Words::new(text));
    show.put(vec![
        clip(10, &words("one two"), 0, 40),
        clip(11, &words("three"), 40, 40),
    ]);
    let node = show.node;
    let picture = move |s: &Show, slot: &str| {
        let key = supersilvia::graph::PortRef::new(node, slot_key(slot));
        s.app.frame(key).cloned()
    };
    show.seek(5);
    show.until("the first", |s| s.slots().len() == 1);
    let slot = show.slots()[0];
    show.seek(30);
    show.until("the next clip's", |s| {
        let open = s.open();
        open.len() == 2 && open.iter().all(|o| picture(s, &o.0).is_some())
    });
    show.seek(45);
    show.tick(0.0);
    assert_eq!(show.slots().len(), 1);
    assert_ne!(show.slots(), [slot], "in the slot that was waiting");
}

/// A caption every half second, for a minute, and the one on `frame`.
fn captions(show: &mut Show) -> impl Fn(i64) -> Option<u32> + use<> {
    let said = |i: u32| {
        let words = Source::Text(Words::new(format!("this is what line {i} says")));
        clip(10 + i, &words, i64::from(i) * 15, 15)
    };
    show.put((0..120).map(said).collect());
    |frame| Some(10 + frame as u32 / 15)
}

/// The clip at the back.
fn at_the_back(show: &Show) -> Option<u32> {
    show.layers().layers.first().map(|layer| layer.clip.0)
}

/// **Captions are never late as they play**: each is drawn by the first frame it is on. After
/// going far, only the one gone to takes the moment it takes to draw.
#[test]
fn captions_are_drawn_before_they_are_on() {
    let mut show = Show::new("tl-captions");
    let said = captions(&mut show);
    show.seek(0);
    show.until("the first", |s| at_the_back(s) == said(0));
    let mut late = |frames: std::ops::Range<i64>| -> Vec<i64> {
        show.seek(frames.start);
        show.transport(Transport::Play);
        let began = Instant::now();
        let mut late = Vec::new();
        for frame in frames.clone() {
            show.tick(if frame == frames.start { 0.0 } else { FRAME });
            if at_the_back(&show) != said(frame) {
                late.push(frame);
            }
            let next = (frame + 1 - frames.start) as f64 * FRAME;
            std::thread::sleep(Duration::from_secs_f64(next).saturating_sub(began.elapsed()));
        }
        show.transport(Transport::Pause);
        late
    };
    let near = late(0..90);
    assert!(near.is_empty(), "{near:?}");
    let far = late(900..960);
    assert!(far.iter().all(|frame| *frame < 915), "{far:?}");
}

/// **A hand that goes over captions finds them drawn**, ten seconds to either side of where it
/// was.
#[test]
fn captions_about_the_playhead_are_drawn() {
    let mut show = Show::new("tl-about");
    let said = captions(&mut show);
    show.seek(907);
    // Twenty to either side, and the one that is on.
    show.until("those about it", |s| s.report().contains("41 words drawn"));
    for by in [-150, 20, 299, -300, 90, -15] {
        show.seek(907 + by);
        show.tick(0.0);
        assert_eq!(at_the_back(&show), said(907 + by), "{by}");
    }
}

fn slot_key(slot: &str) -> &'static str {
    Box::leak(slot.to_string().into_boxed_str())
}

/// Sample `i` of the test's sound: its own number, as far as 16 bits go, and quiet enough that
/// nothing holds it under full.
fn counted(i: usize) -> [i16; 2] {
    let n = (i % 8000) as i16;
    [n, -n]
}

/// **A cut is no cut in the sound**: a clip in two pieces plays every sample of the file, once.
#[test]
fn the_sound_is_sample_for_sample_across_a_cut() {
    let mut show = Show::new("tl-samples");
    let sound = show.sound("count", 3, counted);
    show.put(vec![piece(clip(10, &sound, 0, 60), 3.0, 1.0)]);
    let cut = cutting(&show.timeline(), &[ClipId(10)].into(), 25);
    show.edit(cut);
    show.until("read", |s| !s.report().contains("Reading"));
    let heard = show.heard(Takes::Timeline(show.node), 1.5);
    assert!(heard.len() > RATE);
    // It starts from a stop, so its first two milliseconds rise from nothing.
    for (i, got) in heard.iter().enumerate().skip(96) {
        // 3 frames into the file is sample 4800.
        let want = counted(4800 + i).map(|s| f32::from(s) / 32_768.0);
        assert_eq!(*got, want, "sample {i}");
    }
}

/// **A row of sounds is that sound in an input for one**, sample for sample, and how loud it is in one
/// for a number: one tag, whichever is asked for. It goes round a loop as the timeline
/// does, lands where the playhead is put without a click, and is in the patch with its row off.
#[test]
fn a_row_of_sounds_goes_into_a_patch_as_its_sound() {
    let mut show = Show::new("tl-patch");
    let note = |i: usize| (i as f64 * 0.05).sin() * 12_000.0;
    let sound = show.sound("a", 4, |i| [note(i) as i16; 2]);
    show.put(vec![clip(10, &sound, 0, 60)]);
    let rows = show.timeline();
    let row = rows.rows.iter().find(|r| r.kind == RowKind::Sound);
    let row = row.unwrap().id;
    let patch = show.app.graph().default_workspace();
    let [out, board] = ["soundout", "checkerboard"].map(|slug| add_on(&mut show.app, slug, patch));
    show.app
        .apply(Command::SetControl {
            node: out,
            key: "level",
            value: ControlValue::Float(1.0),
        })
        .unwrap();
    let into = [(out, "left"), (board, "frequency")].map(|(node, key)| PortRef::new(node, key));
    for to in into {
        let (timeline, of) = (show.node, Of::Row(row));
        show.app.apply(Command::Tag { timeline, of, to }).unwrap();
    }
    let graph = show.app.graph();
    let from = into.map(|to| graph.source_of(to).unwrap());
    assert_eq!(from[0].node, from[1].node, "one tag");
    assert_eq!(from.map(|port| port.key), ["sound", "volume"]);
    // The timeline itself is silent, so what is heard is the patch.
    show.edit(vec![Change::SetRow {
        id: row,
        name: String::new(),
        off: true,
    }]);
    show.until("read", |s| !s.report().contains("Reading"));
    let heard = show.heard(Takes::Heard, 1.0);
    let far = |heard: &[Stereo], from: usize| {
        let off = heard.iter().enumerate().map(|(i, s)| {
            let want = (note(from + i) as i16) as f32 / 32_768.0;
            (s[0] - want).abs()
        });
        off.fold(0.0, f32::max)
    };
    assert!(heard.len() > 47_000);
    assert!(
        far(&heard[200..47_000], 200) < 1e-4,
        "{}",
        far(&heard[200..47_000], 200)
    );
    assert!(show.app.uniform(from[1]).unwrap() > 0.1);

    // Round a second of it, over and over.
    show.edit(vec![Change::Range(Some((0, 30))), Change::Looping(true)]);
    let heard = show.heard(Takes::Heard, 2.5);
    // A round is a second to the sample or one off it, by where the clock's samples fall.
    for round in [RATE, 2 * RATE] {
        let inside = &heard[round + 500..round + 20_000];
        assert!((499..=501).any(|at| far(inside, at) < 1e-4), "{round}");
    }
    // Put somewhere else as it plays.
    show.edit(vec![Change::Range(None), Change::Looping(false)]);
    show.transport(Transport::Play);
    let start = show.app.clock().elapsed();
    let tape = Monitor::shared().listen(Tape::new(Takes::Heard, start, 0.0));
    for tick in 0..60 {
        if tick % 7 == 3 {
            show.transport(Transport::Seek(f64::from(tick) * 0.0171));
        }
        show.tick(1.0 / 60.0);
    }
    let heard = tape.take(start + 1.0);
    let leaps = heard.windows(2).map(|w| (w[1][0] - w[0][0]).abs());
    let leap = leaps.fold(0.0, f32::max);
    // The note itself goes 0.018 in a sample, and a break in it is mended over 2 ms.
    assert!(leap < 0.04, "{leap}");
    assert!(heard.iter().any(|s| s[0] > 0.3));
}

/// How loud a stretch gets.
fn loudest(heard: &[Stereo]) -> f32 {
    heard.iter().fold(0.0, |most, s| most.max(s[0].abs()))
}

fn leap(heard: &[Stereo]) -> f32 {
    let leaps = heard.windows(2).map(|w| (w[1][0] - w[0][0]).abs());
    leaps.fold(0.0, f32::max)
}

fn turn(show: &mut Show, node: NodeId, key: &'static str, to: f32) {
    let value = ControlValue::Float(to);
    let turn = Command::SetControl { node, key, value };
    show.app.apply(turn).unwrap();
}

/// A Tone at 0.2 into a Sound Out at full.
fn tone(show: &mut Show) -> NodeId {
    let on = show.app.graph().default_workspace();
    let [tone, out] = ["tone", "soundout"].map(|slug| add_on(&mut show.app, slug, on));
    turn(show, tone, "level", 0.2);
    turn(show, out, "level", 1.0);
    common::connect(&mut show.app, (tone, "sound"), (out, "left"));
    show.tick(0.0);
    out
}

fn speakers(show: &Show, out: NodeId) -> &str {
    show.app.graph().get(out).unwrap().option("speakers")
}

/// **A Sound Out on a timeline is as loud as its clips are**, and is heard there alone from the
/// moment it is put there. It has a clip's volume and fades, and two at once add up.
#[test]
fn a_sound_out_is_as_loud_as_its_clips() {
    let mut show = Show::new("tl-out");
    let out = tone(&mut show);
    assert_eq!(speakers(&show, out), "on");
    let source = Source::Heard(out);
    show.put(vec![clip(10, &source, 15, 30)]);
    assert_eq!(speakers(&show, out), "off");
    show.tick(0.02);
    show.tick(0.02);
    assert_eq!(show.app.node_status(out), Some("On a timeline only"));
    let heard = show.heard(Takes::Heard, 2.0);
    // On the samples of its first frame and its last, but for the few a clip comes in by.
    assert_eq!(loudest(&heard[..23_900]), 0.0);
    let inside = loudest(&heard[24_500..71_500]);
    assert!((inside - 0.2).abs() < 1e-3, "{inside}");
    assert!(loudest(&heard[72_500..]) < 1e-6);
    assert!(leap(&heard) < 0.02, "{}", leap(&heard));

    let half = Clip {
        knobs: [(Knob::Volume, 0.5)].into(),
        fade: (15, 0),
        ..clip(10, &source, 15, 30)
    };
    show.put(vec![half]);
    let heard = show.heard(Takes::Heard, 2.0);
    let coming = loudest(&heard[24_000..28_000]);
    assert!(coming > 0.001 && coming < 0.06, "{coming}");
    let inside = loudest(&heard[49_000..71_000]);
    assert!((inside - 0.1).abs() < 1e-3, "{inside}");

    // A second over it on a row of its own, and then far more than there is room for.
    let row = |clips| Row {
        clips,
        ..Row::new(RowId(77), RowKind::Sound)
    };
    let at = show.timeline().rows.len();
    let second = row(vec![clip(11, &source, 15, 30)]);
    show.put(vec![clip(10, &source, 15, 30)]);
    show.edit(vec![Change::AddRow { row: second, at }]);
    let heard = show.heard(Takes::Heard, 2.0);
    let inside = loudest(&heard[26_000..71_000]);
    assert!((inside - 0.4).abs() < 2e-3, "{inside}");
    let loud = |id| Clip {
        knobs: [(Knob::Volume, 2.0)].into(),
        ..clip(id, &source, 15, 30)
    };
    turn(&mut show, out, "level", 1.0);
    let tone = show.app.graph().source_of(PortRef::new(out, "left"));
    turn(&mut show, tone.unwrap().node, "level", 1.0);
    show.put(vec![loud(10)]);
    let heard = show.heard(Takes::Heard, 2.0);
    let inside = loudest(&heard[26_000..71_000]);
    assert!((0.9..=1.0).contains(&inside), "the limiter holds: {inside}");
}

/// Where the timeline stands still, its row is off, or nobody hears it, the patch is silent, and it
/// is on the speakers beside the timeline where Speakers is on. Taking the clip away does not turn
/// that on again, and undoing it does.
#[test]
fn a_sound_out_with_speakers_off_is_heard_by_its_clip_alone() {
    let mut show = Show::new("tl-out-off");
    let out = tone(&mut show);
    let undo = show.app.undo_len();
    show.put(vec![clip(10, &Source::Heard(out), 0, 90)]);
    assert_eq!(show.app.undo_len(), undo + 1);
    assert!(show.app.undo());
    assert_eq!(speakers(&show, out), "on");
    assert!(show.app.redo());
    assert_eq!(speakers(&show, out), "off");
    let listen = |show: &mut Show, seconds: f64| {
        let start = show.app.clock().elapsed();
        let tape = Monitor::shared().listen(Tape::new(Takes::Heard, start, 0.0));
        for _ in 0..(seconds * 60.0) as usize {
            show.tick(1.0 / 60.0);
        }
        tape.take(start + seconds)
    };
    show.tick(0.1);
    assert_eq!(loudest(&listen(&mut show, 0.2)), 0.0, "it stands");
    show.transport(Transport::Play);
    show.tick(0.1);
    assert!(loudest(&listen(&mut show, 0.2)) > 0.19);
    let rows = show.timeline();
    let row = rows.rows.iter().find(|r| r.kind == RowKind::Sound).unwrap();
    let set = |off| Change::SetRow {
        id: row.id,
        name: String::new(),
        off,
    };
    show.edit(vec![set(true)]);
    show.tick(0.1);
    assert!(loudest(&listen(&mut show, 0.2)) < 1e-6, "its row is off");
    show.edit(vec![set(false)]);
    show.edit(vec![Change::Take(ClipId(10))]);
    show.tick(0.1);
    assert!(loudest(&listen(&mut show, 0.2)) < 1e-6, "its clip is gone");
    assert_eq!(speakers(&show, out), "off");
    let said = show.app.node_status(out);
    assert_eq!(said, Some("Not heard: Speakers is off"));
    // It has gone on by itself the whole time.
    let (key, value) = ("speakers", "on".to_owned());
    let on = Command::SetOption {
        node: out,
        key,
        value,
    };
    show.app.apply(on).unwrap();
    show.tick(0.1);
    assert!(loudest(&listen(&mut show, 0.2)) > 0.19);
}

/// **A Sound File on a timeline is played from where the clip is in it**: at its beginning, after a
/// jump, a trim and a cut, round a loop, and by its own Speed. Two clips of it are two sounds.
#[test]
fn a_sound_file_is_played_from_where_its_clip_is_in_it() {
    let mut show = Show::new("tl-file");
    let note = |i: usize| (i as f64 * 0.05).sin() * 12_000.0 * (0.2 + 0.2 * i as f64 / 48_000.0);
    let made = show.sound("a", 4, |i| [note(i) as i16; 2]);
    let on = show.app.graph().default_workspace();
    let node = add_on(&mut show.app, "soundfile", on);
    let file = made.asset().unwrap().to_owned();
    let (key, value) = ("file", file);
    show.app
        .apply(Command::SetOption { node, key, value })
        .unwrap();
    turn(&mut show, node, "level", 1.0);
    let source = Source::Heard(node);
    show.put(vec![clip(10, &source, 15, 60)]);
    show.until("read", |s| {
        let read = s.app.snapshot().samples.get(&node);
        read.is_some_and(|read| matches!(read.wave, Some(Ok(_))))
    });
    // To the sample, or one off it by where the clock's samples fall.
    let far = |heard: &[Stereo], from: usize, speed: usize| {
        let at = |from: usize| {
            let off = heard.iter().enumerate().map(|(i, s)| {
                let want = f32::from(note(from + i * speed) as i16) / 32_768.0;
                (s[0] - want).abs()
            });
            off.fold(0.0, f32::max)
        };
        (from - speed..=from + speed).map(at).fold(1.0, f32::min)
    };
    let heard = show.heard(Takes::Heard, 2.0);
    assert_eq!(loudest(&heard[..23_900]), 0.0);
    let off = far(&heard[24_400..90_000], 400, 1);
    assert!(off < 1e-3, "{off}");

    // Trimmed by half a second at its front, and cut: the two are one sound.
    let two = [(10, 30, 15), (11, 45, 30)].map(|(id, start, length)| {
        piece(clip(id, &source, start, length), (start - 15) as f64, 1.0)
    });
    show.put(two.to_vec());
    let heard = show.heard(Takes::Heard, 2.0);
    // What it was stopped in the middle of is eased out first.
    assert_eq!(loudest(&heard[100..47_900]), 0.0);
    let off = far(&heard[48_400..90_000], 24_400, 1);
    assert!(off < 1e-3, "{off}");

    // Jumps, each a break that is mended.
    show.transport(Transport::Play);
    let start = show.app.clock().elapsed();
    let tape = Monitor::shared().listen(Tape::new(Takes::Heard, start, 0.0));
    for tick in 0..60 {
        if tick % 7 == 3 {
            show.transport(Transport::Seek(1.0 + f64::from(tick) * 0.0171));
        }
        show.tick(1.0 / 60.0);
    }
    let heard = tape.take(start + 1.0);
    assert!(leap(&heard) < 0.04, "{}", leap(&heard));
    assert!(loudest(&heard) > 0.05);

    // At twice its speed, by the node's own number.
    turn(&mut show, node, "speed", 2.0);
    show.put(vec![clip(10, &source, 0, 30)]);
    let heard = show.heard(Takes::Heard, 0.9);
    let off = far(&heard[400..40_000], 800, 2);
    assert!(off < 1e-3, "{off}");
}

/// A timeline that stands still is silent, and so is one nobody sees.
#[test]
fn a_timeline_is_heard_where_it_is_seen() {
    let mut show = Show::new("tl-heard");
    let sound = show.sound("loud", 3, |_| [8000, 8000]);
    show.put(vec![clip(10, &sound, 0, 60)]);
    show.until("read", |s| !s.report().contains("Reading"));
    let loudest = |heard: &[Stereo]| heard.iter().fold(0.0f32, |most, s| most.max(s[0]));
    let heard = show.heard(Takes::Heard, 0.5);
    assert!((loudest(&heard) - 8000.0 / 32_768.0).abs() < 1e-4);
    // Its meter is at the same, and falls once it is paused.
    let node = show.node;
    let level = |show: &Show| show.app.snapshot().loud[&node].sides[1];
    assert!((level(&show) - 8000.0 / 32_768.0).abs() < 0.02);
    let start = show.app.clock().elapsed();
    show.tick(0.1);
    let tape = Monitor::shared().listen(Tape::new(Takes::Heard, start + 0.1, 0.0));
    for _ in 0..10 {
        show.tick(0.02);
    }
    assert_eq!(loudest(&tape.take(start + 0.3)), 0.0, "paused");
    let fallen = level(&show);
    assert!(fallen > 0.0 && fallen < 0.18, "{fallen}");
}

/// **A playhead that is put somewhere while it stands plays the frame it is on**, once, on the
/// speakers as in a file. One in a show, behind another tab, is put somewhere without a sound.
#[test]
fn a_hand_on_the_playhead_hears_what_is_there() {
    let mut show = Show::new("tl-scrub");
    let sound = show.sound("count", 3, counted);
    show.put(vec![clip(10, &sound, 0, 60)]);
    show.until("read", |s| !s.report().contains("Reading"));
    let put = |show: &mut Show, frame: i64| {
        let start = show.app.clock().elapsed();
        let tape = Monitor::shared().listen(Tape::new(Takes::Heard, start, 0.0));
        let at = frame as f64 * FRAME;
        show.app.timeline_transport(show.node, Transport::Seek(at));
        for _ in 0..6 {
            show.tick(1.0 / 60.0);
        }
        tape.take(start + 0.1)
    };
    for frame in [20, 21, 7] {
        let heard = put(&mut show, frame);
        // A hundredth of a second to come in, the frame, and as long to go.
        let first = frame as usize * 1600;
        for (i, got) in heard[480..2080].iter().enumerate() {
            let want = counted(first + i).map(|s| f32::from(s) / 32_768.0);
            assert_eq!(*got, want, "sample {i} of frame {frame}");
        }
        assert!(heard[2560..].iter().all(|s| *s == [0.0; 2]));
    }
    show.app.show_on(Channel::B, show.node);
    show.app.set_balance(1.0);
    let patches = show.app.graph().default_workspace();
    show.app.open_workspace(patches);
    show.tick(1.0 / 60.0);
    assert!(put(&mut show, 30).iter().all(|s| *s == [0.0; 2]));
}

/// On a deck, behind another tab, it has the deck's share of the fade, and none on neither.
#[test]
fn on_a_deck_it_is_as_loud_as_the_fade_has_it() {
    let mut show = Show::new("tl-deck");
    let sound = show.sound("loud", 3, |_| [16_000, 16_000]);
    show.put(vec![clip(10, &sound, 0, 90)]);
    show.until("read", |s| !s.report().contains("Reading"));
    let patches = show.app.graph().default_workspace();
    show.app.open_workspace(patches);
    show.app.show_on(Channel::B, show.node);
    show.tick(0.0);
    show.app.timeline_transport(show.node, Transport::Play);
    let mut loud = |balance: f32| {
        show.app.set_balance(balance);
        show.tick(0.02);
        show.tick(0.02);
        let start = show.app.clock().elapsed();
        let tape = Monitor::shared().listen(Tape::new(Takes::Heard, start, 0.0));
        for _ in 0..10 {
            show.tick(0.02);
        }
        let heard = tape.take(start + 0.2);
        heard[2000..8000].iter().fold(0.0f32, |m, s| m.max(s[0]))
    };
    let whole = 16_000.0 / 32_768.0;
    assert!((loud(1.0) - whole).abs() < 1e-3);
    // Half way each deck has the root of a half.
    assert!((loud(0.0) - whole * std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-3);
    assert!(loud(-1.0) < 1e-3);
}

/// **A patch hears the soundtrack**: the Main Input reads the mix of the timeline in front.
#[test]
fn the_main_input_hears_the_timeline() {
    let mut show = Show::new("tl-reacts");
    // A second of silence, and then a low tone.
    let sound = show.sound("tone", 3, |i| {
        let t = i as f64 / RATE as f64;
        let swing = (t * 80.0 * std::f64::consts::TAU).sin();
        [if i < RATE {
            0
        } else {
            (swing * 20_000.0) as i16
        }; 2]
    });
    show.put(vec![clip(10, &sound, 0, 90)]);
    let on = show.app.graph().default_workspace();
    let input = add_on(&mut show.app, "maininput", on);
    show.app
        .handle_main_input(MainInputAction::SetAudio(AudioSource::Timeline));
    show.until("read", |s| !s.report().contains("Reading"));
    let bass = |s: &Show| s.app.uniform(PortRef::new(input, "bass")).unwrap_or(-1.0);
    show.transport(Transport::Play);
    for _ in 0..50 {
        show.tick(1.0 / 60.0);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(bass(&show) < 0.01, "silence: {}", bass(&show));
    for _ in 0..50 {
        show.tick(1.0 / 60.0);
    }
    assert!(bass(&show) > 0.3, "the tone: {}", bass(&show));
    // The same place is the same sound, however it was reached, for the picture under it.
    show.transport(Transport::Seek(0.5));
    show.tick(1.0 / 60.0);
    assert!(bass(&show) < 0.01, "back in the silence");
}
