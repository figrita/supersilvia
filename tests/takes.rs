// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: recording into the rows of a timeline, from the row's input to the samples of its take.
//! Time is stepped and no device is opened: what is played live is held by the tests of
//! `audio::ear` and `audio::taking`.
//!
//! One at a time, since every file being made listens to the one mix the process has.

#[path = "common/media.rs"]
mod media;

mod common;

use common::{add_on, connect};
use media::wav;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use supersilvia::audio::Monitor;
use supersilvia::audio::tape::{Takes, Tape};
use supersilvia::command::RowSource;
use supersilvia::graph::{ControlValue, NodeId, PortRef, Value, WorkspaceKind};
use supersilvia::nodes::noterow;
use supersilvia::timeline::edit::{Change, Edit};
use supersilvia::timeline::hits::{Hit, Hits};
use supersilvia::timeline::notes::{Note, NoteId, Notes};
use supersilvia::timeline::{Clip, ClipId, Row, RowId, RowKind, Source, Timeline};
use supersilvia::transport::Command as Transport;
use supersilvia::{App, Command};

const ONE: RowId = RowId(2);
const TWO: RowId = RowId(50);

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
    /// A timeline in front with two sound rows, in a project of its own.
    fn new(name: &str) -> Self {
        static ALONE: Mutex<()> = Mutex::new(());
        let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        let name = format!("supersilvia-takes-{name}-{}", std::process::id());
        let root = std::env::temp_dir().join(name);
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
        let row = Row::new(TWO, RowKind::Sound);
        let at = show.timeline().rows.len();
        show.edit(vec![Change::AddRow { row, at }]);
        show.tick(0.0);
        show
    }

    fn timeline(&self) -> Arc<Timeline> {
        let node = self.app.graph().get(self.node).unwrap();
        Arc::clone(node.timeline().unwrap())
    }

    fn edit(&mut self, changes: Vec<Change>) {
        let (node, edit) = (self.node, Edit::new("Edit", changes));
        let edit = Command::EditTimeline { node, edit };
        self.app.apply(edit).unwrap();
    }

    fn tick(&mut self, dt: f64) {
        self.app.push_inputs();
        self.app.publish_plan();
        self.app.tick(dt as f32);
    }

    fn run(&mut self, seconds: f64) {
        for _ in 0..(seconds * 60.0).round() as usize {
            self.tick(1.0 / 60.0);
        }
    }

    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            self.tick(0.0);
            if done(self) {
                return;
            }
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Whether every file on it has been read.
    fn is_read(&self) -> bool {
        !self.app.cpu_report(self.node).contains("Reading")
    }

    fn seek(&mut self, seconds: f64) {
        self.app
            .timeline_transport(self.node, Transport::Seek(seconds));
    }

    fn input(&mut self, row: RowId, from: RowSource) {
        let timeline = self.node;
        let set = Command::RowInput {
            timeline,
            row,
            from,
        };
        self.app.apply(set).unwrap();
        self.tick(0.0);
    }

    fn arm(&mut self, row: RowId) {
        self.app.arm(self.node, row, true);
        self.tick(0.0);
    }

    fn record(&mut self) {
        self.app.toggle_take(self.node);
        assert!(self.app.taking(), "{}", self.app.file_status());
    }

    fn landed(&mut self) {
        self.until("the take lands", |s| !s.app.taking());
    }

    fn clips(&self, row: RowId) -> Vec<Clip> {
        self.timeline().row(row).unwrap().clips.clone()
    }

    /// What is heard over the next so many seconds of the timeline from here, one side.
    fn heard(&mut self, from: f64, seconds: f64) -> Vec<f32> {
        self.until("read", Self::is_read);
        self.seek(from);
        self.tick(0.0);
        self.app.timeline_transport(self.node, Transport::Play);
        let start = self.app.clock().elapsed();
        let tape = Monitor::shared().listen(Tape::new(Takes::Heard, start, 0.0));
        self.run(seconds);
        let sound = tape.take(start + seconds);
        self.app.timeline_transport(self.node, Transport::Pause);
        self.tick(1.0 / 60.0);
        sound.iter().map(|s| s[0]).collect()
    }

    fn set(&mut self, node: NodeId, key: &'static str, value: f32) {
        let value = ControlValue::Float(value);
        self.app
            .apply(Command::SetControl { node, key, value })
            .unwrap();
    }

    fn off(&mut self, row: RowId, off: bool) {
        let name = String::new();
        self.edit(vec![Change::SetRow { id: row, name, off }]);
    }

    /// A file of clicks in the project, none as far from the last as another, on the first row.
    fn clicks(&mut self, seconds: usize) -> Vec<i16> {
        let mut clicks = vec![0; seconds * 48_000];
        let (mut at, mut step) = (311, 1009);
        while at < clicks.len() {
            clicks[at] = 9000 + (step % 7000) as i16;
            (at, step) = (at + step, step + 97);
        }
        let path = self.root.join("assets/clicks.wav");
        wav(&path, clicks.iter().map(|v| [*v; 2]));
        let source = Source::Sound("assets/clicks.wav".into());
        let clip = Clip::new(ClipId(40), source, 0, seconds as i64 * 30);
        self.edit(vec![Change::Put { row: ONE, clip }]);
        self.until("read", Self::is_read);
        clicks
    }

    fn file(&self, clip: &Clip) -> Vec<f32> {
        let Source::Sound(name) = &clip.source else {
            panic!("a take is a sound");
        };
        let bytes = std::fs::read(self.root.join(name)).unwrap();
        let sides = usize::from(bytes[22]);
        let samples = bytes[44..].chunks_exact(4 * sides);
        samples
            .map(|b| f32::from_le_bytes(b[..4].try_into().unwrap()))
            .collect()
    }
}

/// Where in `sound` there is a click.
fn clicks_in(sound: &[f32]) -> Vec<usize> {
    let loud = sound.iter().enumerate().filter(|(_, v)| v.abs() > 0.1);
    loud.map(|(i, _)| i).collect()
}

/// **A take lies on the very samples it was played on.** The clicks of one row are recorded into
/// another, from the middle of a frame rate and of a second, and the take has each where the first
/// has it: in its file, and as it is heard.
#[test]
fn a_take_of_a_row_is_on_the_rows_own_samples() {
    let mut show = Show::new("clicks");
    let clicks = show.clicks(4);
    show.input(TWO, RowSource::Row(show.node, ONE));
    show.arm(TWO);
    show.seek(17.0 / 30.0);
    show.tick(1.0 / 60.0);
    let undo = show.app.undo_len();
    show.record();
    // Ticks as uneven as a show's.
    for i in 0..140 {
        show.tick(0.007 + f64::from(i % 7) * 0.0031);
    }
    show.app.toggle_take(show.node);
    show.landed();
    assert_eq!(show.app.undo_len(), undo + 1);
    let takes = show.clips(TWO);
    let [take] = takes.as_slice() else {
        panic!("one clip: {takes:?}");
    };
    assert_eq!((take.start, take.from), (17, 0.0));
    assert!(take.length > 60, "{}", take.length);
    let file = show.file(take);
    let first = 17 * 1600;
    let long = take.length as usize * 1600;
    let want: Vec<f32> = clicks[first..first + long]
        .iter()
        .map(|v| f32::from(*v) / 32_768.0)
        .collect();
    assert_eq!(clicks_in(&file[..long]), clicks_in(&want));
    for (i, v) in file[..long].iter().enumerate() {
        let want = f32::from(clicks[first + i]) / 32_768.0;
        assert!((v - want).abs() < 1e-4, "{i}: {v} for {want}");
    }
    // One row and then the other.
    let seconds = (long / 1600) as f64 / 30.0 - 0.1;
    show.off(TWO, true);
    let one = show.heard(17.0 / 30.0, seconds);
    show.off(TWO, false);
    show.off(ONE, true);
    let two = show.heard(17.0 / 30.0, seconds);
    assert!(clicks_in(&one).len() > 20);
    assert_eq!(clicks_in(&one), clicks_in(&two));
}

/// A patch that a row of actions plays is recorded where it played: the envelope of each hit begins
/// on the hit's own sample.
#[test]
fn a_take_of_a_patch_is_where_it_was_played() {
    let mut show = Show::new("patch");
    let (timeline, name) = (show.node, "Hits".to_owned());
    show.app
        .apply(Command::AddActionRow { timeline, name })
        .unwrap();
    let graph = show.app.graph();
    let hits = graph.hits_of(timeline).next().unwrap().0;
    let on = graph.default_workspace();
    let [tone, envelope, out] =
        ["tone", "envelope", "soundout"].map(|slug| add_on(&mut show.app, slug, on));
    let frames = [3, 11, 24, 40];
    let mut held = Hits::new("Hits".into());
    for at in frames {
        held.put(Hit {
            at: f64::from(at) / 30.0,
            long: 0.05,
        });
    }
    let value = Value::Hits(held);
    let key = supersilvia::nodes::actionrow::HITS;
    let node = hits;
    show.app
        .apply(Command::SetValue { node, key, value })
        .unwrap();
    show.set(envelope, "attack", 0.0);
    show.set(envelope, "release", 0.02);
    show.set(out, "level", 1.0);
    connect(&mut show.app, (hits, "press"), (envelope, "gate"));
    connect(&mut show.app, (envelope, "sound"), (tone, "level"));
    connect(&mut show.app, (tone, "sound"), (out, "left"));
    show.input(ONE, RowSource::Port(PortRef::new(out, "leftOut")));
    show.arm(ONE);
    show.record();
    show.run(2.0);
    show.app.toggle_take(show.node);
    show.landed();
    let take = &show.clips(ONE)[0];
    let file = show.file(take);
    for at in frames {
        let hit = at as usize * 1600;
        let quiet = file[hit - 200..hit].iter();
        assert!(quiet.fold(0.0f32, |m, v| m.max(v.abs())) < 0.02, "{at}");
        let loud = file[hit..hit + 200].iter();
        assert!(loud.fold(0.0f32, |m, v| m.max(v.abs())) > 0.05, "{at}");
    }
}

fn loudest(sound: &[f32]) -> f32 {
    sound.iter().fold(0.0, |most, v| most.max(v.abs()))
}

/// **Between its marks and nowhere else**, on every armed row at once and in one step. What was on a
/// row is untouched: the take goes on the next one with the room, by the rule for a clip let go of
/// there.
#[test]
fn a_punch_records_between_the_marks() {
    let mut show = Show::new("punch");
    let clicks = show.clicks(4);
    let three = RowId(51);
    let row = Row::new(three, RowKind::Sound);
    let at = show.timeline().rows.len();
    let was = Clip::new(ClipId(41), Source::Sound("assets/clicks.wav".into()), 40, 5);
    show.edit(vec![
        Change::AddRow { row, at },
        Change::Range(Some((31, 47))),
        Change::Looping(true),
        Change::Put {
            row: TWO,
            clip: was.clone(),
        },
    ]);
    let from = RowSource::Row(show.node, ONE);
    show.input(TWO, from.clone());
    show.input(three, from);
    show.arm(TWO);
    show.arm(three);
    show.seek(0.5);
    let undo = show.app.undo_len();
    show.record();
    show.run(0.4);
    let head = show.app.snapshot().heads[&show.node];
    assert!(head.playing && (0.85..0.95).contains(&head.at), "{head:?}");
    // It stops by itself a little after, whatever the loop says.
    show.run(2.0);
    show.landed();
    let head = show.app.snapshot().heads[&show.node];
    assert!(!head.playing && head.at > 47.0 / 30.0, "{head:?}");
    assert_eq!(show.app.undo_len(), undo + 1);
    assert_eq!(show.clips(TWO), [was]);
    let timeline = show.timeline();
    let sounds = timeline.rows.iter().filter(|r| r.kind == RowKind::Sound);
    let takes: Vec<&Clip> = sounds
        .flat_map(|row| &row.clips)
        .filter(|clip| clip.id.0 > 51)
        .collect();
    assert_eq!(takes.len(), 2, "{timeline:?}");
    for take in takes {
        assert_eq!((take.start, take.length, take.from), (31, 16, 0.0));
        let long = 16 * 1600;
        let want = clicks[31 * 1600..][..long].iter();
        let want: Vec<f32> = want.map(|v| f32::from(*v) / 32_768.0).collect();
        assert_eq!(clicks_in(&show.file(take)[..long]), clicks_in(&want));
    }
    // Nothing is armed for the next.
    show.app.toggle_take(show.node);
    assert!(!show.app.taking());
    assert!(show.app.undo());
    assert_eq!(show.timeline().clips().count(), 2);
}

/// A take that has no room on its own row does not take the room of another that has.
#[test]
fn a_take_with_no_room_moves_no_other() {
    let mut show = Show::new("room");
    show.clicks(4);
    let source = Source::Sound("assets/clicks.wav".into());
    let (id, three) = (ClipId(41), RowId(51));
    let clip = Clip::new(id, source, 0, 90);
    let row = Row::new(three, RowKind::Sound);
    let at = show.timeline().rows.len();
    show.edit(vec![
        Change::AddRow { row, at },
        Change::Put { row: TWO, clip },
    ]);
    let from = RowSource::Row(show.node, ONE);
    for row in [TWO, three] {
        show.input(row, from.clone());
        show.arm(row);
    }
    let three_file = |s: &Show| s.clips(three)[0].source.clone();
    show.record();
    show.run(1.0);
    show.app.toggle_take(show.node);
    show.landed();
    assert_eq!(show.clips(TWO).len(), 1);
    assert_eq!(show.clips(three).len(), 1);
    let named = show.timeline().row_name(three);
    let file = format!("assets/{named} take.wav");
    assert_eq!(three_file(&show), Source::Sound(file));
    let last = show.timeline().rows.last().unwrap().clone();
    assert_eq!(last.clips.len(), 1, "and the other has a row of its own");
}

/// **An armed row lets its input through once**, whichever way it is heard already, and not its clips;
/// one that is not armed plays them.
#[test]
fn an_armed_row_lets_its_input_through() {
    let mut show = Show::new("through");
    let on = show.app.graph().default_workspace();
    let [tone, out] = ["tone", "soundout"].map(|slug| add_on(&mut show.app, slug, on));
    show.set(tone, "level", 0.2);
    show.set(out, "level", 1.0);
    connect(&mut show.app, (tone, "sound"), (out, "left"));
    show.clicks(2);
    show.input(ONE, RowSource::Port(PortRef::new(out, "leftOut")));
    let near = |a: f32, b: f32| assert!((a - b).abs() < 5e-3, "{a} for {b}");
    // By its Speakers, armed or not, and never twice.
    let both = show.heard(0.0, 0.5);
    assert!(loudest(&both) > 0.3, "and the clicks");
    show.arm(ONE);
    show.run(0.1);
    near(loudest(&show.heard(0.0, 0.5)), 0.2);
    let (node, key) = (out, "speakers");
    let value = "off".to_owned();
    show.app
        .apply(Command::SetOption { node, key, value })
        .unwrap();
    show.run(0.1);
    near(loudest(&show.heard(0.0, 0.5)), 0.2);
    // It is heard where the timeline stands, too.
    let start = show.app.clock().elapsed();
    let tape = Monitor::shared().listen(Tape::new(Takes::Heard, start, 0.0));
    show.run(0.5);
    let sound: Vec<f32> = tape.take(start + 0.5).iter().map(|s| s[0]).collect();
    near(loudest(&sound), 0.2);
    drop(tape);
    show.app.arm(show.node, ONE, false);
    show.run(0.1);
    let clicks = show.heard(0.0, 0.5);
    let quiet = clicks.iter().filter(|v| v.abs() < 1e-6).count();
    assert!(quiet > clicks.len() - 60 && loudest(&clicks) > 0.2);
}

/// A row's input is a cable, there while what it is of is, and in the step that changed it.
#[test]
fn a_rows_input_is_a_cable_and_goes_with_its_row() {
    let mut show = Show::new("cable");
    let on = show.app.graph().default_workspace();
    let [tone, out, other] =
        ["tone", "soundout", "soundout"].map(|slug| add_on(&mut show.app, slug, on));
    connect(&mut show.app, (tone, "sound"), (out, "left"));
    connect(&mut show.app, (tone, "sound"), (other, "left"));
    connect(&mut show.app, (tone, "sound"), (other, "right"));
    let undo = show.app.undo_len();
    show.input(TWO, RowSource::Port(PortRef::new(out, "leftOut")));
    let graph = show.app.graph();
    let input = graph.input_of(show.node, TWO).expect("it has one");
    let [left, right] = ["left", "right"].map(|key| PortRef::new(input, key));
    assert_eq!(graph.source_of(left), Some(PortRef::new(out, "leftOut")));
    assert_eq!(graph.source_of(right), None);
    // Another takes its place, and one with two sides brings both.
    show.input(TWO, RowSource::Port(PortRef::new(other, "leftOut")));
    let graph = show.app.graph();
    assert_eq!(graph.input_of(show.node, TWO), Some(input));
    assert_eq!(graph.source_of(left), Some(PortRef::new(other, "leftOut")));
    assert_eq!(
        graph.source_of(right),
        Some(PortRef::new(other, "rightOut"))
    );
    assert_eq!(show.app.undo_len(), undo + 2);
    // With the node it came from.
    show.app.apply(Command::RemoveNodes(vec![other])).unwrap();
    assert_eq!(show.app.graph().input_of(show.node, TWO), None);
    assert!(show.app.undo());
    assert!(show.app.graph().input_of(show.node, TWO).is_some());
    // And with its row.
    show.edit(vec![Change::RemoveRow(TWO)]);
    assert!(show.app.graph().get(input).is_none());
    // A new patch for one, in one step.
    let undo = show.app.undo_len();
    let new = RowSource::New {
        slug: "audioin",
        name: "Voice".into(),
        layout: supersilvia::graph::LayoutMode::Canvas,
    };
    show.input(ONE, new);
    assert_eq!(show.app.undo_len(), undo + 1);
    let graph = show.app.graph();
    let input = graph.input_of(show.node, ONE).unwrap();
    let from = graph.source_of(PortRef::new(input, "left")).unwrap();
    assert_eq!(graph.get(from.node).unwrap().def.slug, "audioin");
    // Nothing listens until the row is armed, by anything but its own tab.
    let picture = Command::RowInput {
        timeline: show.node,
        row: RowId(1),
        from: RowSource::Nothing,
    };
    assert!(show.app.apply(picture).is_err());
}

/// Tick as a show does, by the clock on the wall, for so many seconds, and say when the last was.
fn live(show: &mut Show, started: Instant, seconds: f64) -> f64 {
    let until = started.elapsed().as_secs_f64() + seconds;
    let (mut i, mut last) = (0, 0.0);
    loop {
        let now = started.elapsed().as_secs_f64();
        if now >= until {
            return last;
        }
        last = now;
        show.app.push_inputs();
        show.app.publish_plan();
        show.app.tick_live(now);
        // Unevenly.
        i += 1;
        std::thread::sleep(Duration::from_millis(11 + i % 9));
    }
}

/// The same where the sound is made on a thread of its own, behind ticks that come as they come: what
/// there is of the take is on its own samples.
#[test]
fn a_take_of_a_show_that_plays_live_is_on_its_samples() {
    let mut show = Show::new("live");
    let clicks = show.clicks(4);
    show.input(TWO, RowSource::Row(show.node, ONE));
    let started = Instant::now();
    show.app.arm(show.node, TWO, true);
    live(&mut show, started, 0.5);
    show.seek(0.5);
    live(&mut show, started, 0.1);
    show.record();
    live(&mut show, started, 2.2);
    show.app.toggle_take(show.node);
    while show.app.taking() {
        live(&mut show, started, 0.1);
    }
    let take = &show.clips(TWO)[0];
    assert_eq!((take.start, take.from), (15, 0.0));
    let long = take.length as usize * 1600;
    let there = clicks_in(&show.file(take)[..long]);
    let want: Vec<f32> = clicks[15 * 1600..][..long]
        .iter()
        .map(|v| f32::from(*v) / 32_768.0)
        .collect();
    let want = clicks_in(&want);
    // How exact it is with ticks that come late is held where the ticks are not the machine's
    // (`synth::sound`). What is here is that it is this take, from this frame.
    let exact = want.iter().filter(|at| there.contains(at)).count();
    assert!(exact * 2 > want.len(), "{there:?} {want:?}");
}

/// **What is played live is put where it was played to**: a microphone's sound comes late by its own
/// buffers and by what the patches keep in hand, and the clip begins that much into its file.
#[test]
fn a_take_of_a_microphone_is_put_back_by_as_much_as_it_came_late() {
    use supersilvia::audio::ear::{self, Whose};
    let mut show = Show::new("microphone");
    let new = RowSource::New {
        slug: "maininput",
        name: "Voice".into(),
        layout: supersilvia::graph::LayoutMode::Canvas,
    };
    show.input(ONE, new);
    show.app.arm(show.node, ONE, true);
    let started = Instant::now();
    let over = Arc::new(std::sync::atomic::AtomicBool::new(false));
    // A device that gives 10 ms at a time, each 30 ms after the last of it was heard, with a click at
    // every quarter of a second of the wall's.
    let device = {
        let over = Arc::clone(&over);
        std::thread::spawn(move || {
            let ear = ear::of(Whose::Main);
            let mut sent = 0;
            while !over.load(std::sync::atomic::Ordering::Relaxed) {
                let heard = (started.elapsed().as_secs_f64() - 0.03) * 48_000.0;
                while f64::from(sent + 480) <= heard {
                    let at = |i: i32| if i % 12_000 == 0 { 0.8 } else { 0.0 };
                    let sound: Vec<_> = (sent..sent + 480).map(|i| [at(i); 2]).collect();
                    let late = (heard - f64::from(sent + 480)) / 48_000.0 + 0.03;
                    ear.push(&sound, 48_000, late);
                    sent += 480;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        })
    };
    live(&mut show, started, 1.0);
    show.record();
    let ticked = live(&mut show, started, 0.1);
    // Where the timeline is, on the wall's clock.
    let head = show.app.snapshot().heads[&show.node];
    let ahead = head.at - show.app.clock().elapsed();
    let shown = show.app.clock().elapsed() - ticked;
    live(&mut show, started, 2.0);
    show.app.toggle_take(show.node);
    while show.app.taking() {
        live(&mut show, started, 0.1);
    }
    over.store(true, std::sync::atomic::Ordering::Relaxed);
    device.join().unwrap();
    let take = &show.clips(ONE)[0];
    let file = show.file(take);
    let begins = take.start as f64 / 30.0 - take.from;
    let clicks = clicks_in(&file);
    assert!(clicks.len() >= 7, "{clicks:?}");
    for click in clicks {
        // The wall's second it was made at.
        let wall = begins + click as f64 / 48_000.0 - ahead - shown;
        let off = (wall * 4.0).round() / 4.0 - wall;
        // With no speakers it is played to the picture, which is as late as a tick takes to make.
        assert!(off.abs() < 0.03, "{off} at {wall}");
    }
}

impl Show {
    /// The takes there are files of in the project.
    fn there(&self) -> Vec<PathBuf> {
        let files = std::fs::read_dir(self.root.join("assets")).unwrap();
        let files = files.map(|file| file.unwrap().path());
        files
            .filter(|path| path.to_string_lossy().ends_with("take.wav"))
            .collect()
    }
}

/// **A microphone that is gone puts nothing back**: what else goes into the row is where it was played,
/// however long ago the last of the microphone was heard.
#[test]
fn a_microphone_that_is_gone_moves_no_take() {
    use supersilvia::audio::ear::{self, Whose};
    let mut show = Show::new("gone");
    let on = show.app.graph().default_workspace();
    let [tone, voice, out] =
        ["tone", "maininput", "soundout"].map(|slug| add_on(&mut show.app, slug, on));
    connect(&mut show.app, (tone, "sound"), (out, "left"));
    connect(&mut show.app, (voice, "sound"), (out, "right"));
    show.input(ONE, RowSource::Port(PortRef::new(out, "leftOut")));
    let ear = ear::of(Whose::Main);
    ear.push(&[[0.1; 2]; 480], 48_000, 0.0);
    std::thread::sleep(Duration::from_millis(700));
    show.arm(ONE);
    show.record();
    show.run(0.5);
    show.app.toggle_take(show.node);
    show.landed();
    let clips = show.clips(ONE);
    let [take] = &clips[..] else {
        panic!("{clips:?}: {}", show.app.file_status());
    };
    assert_eq!((take.start, take.from), (0, 0.25));
    assert!(take.length >= 14, "{take:?}");
}

/// What is too short for a clip stays in Media, and that is said.
#[test]
fn a_take_that_makes_no_clip_is_kept() {
    let mut show = Show::new("short");
    show.clicks(1);
    show.input(TWO, RowSource::Row(show.node, ONE));
    show.arm(TWO);
    show.record();
    show.tick(1.0 / 60.0);
    show.app.toggle_take(show.node);
    show.landed();
    assert!(show.clips(TWO).is_empty());
    assert_eq!(show.there().len(), 1);
    let said = show.app.file_status();
    assert!(said.contains("is in Media"), "{said}");
}

/// A take that is stopped before its range has nothing in it: no file is left of it, and that is said.
#[test]
fn a_take_of_nothing_says_so() {
    let mut show = Show::new("nothing");
    show.clicks(2);
    show.edit(vec![Change::Range(Some((31, 47)))]);
    show.input(TWO, RowSource::Row(show.node, ONE));
    show.arm(TWO);
    show.record();
    show.run(0.1);
    show.app.toggle_take(show.node);
    show.landed();
    assert!(show.clips(TWO).is_empty() && show.there().is_empty());
    let said = show.app.file_status();
    assert!(said.contains("nothing was recorded"), "{said}");
}

/// **What cannot be written is said while it is played**, and once.
#[test]
fn a_take_that_cannot_be_written_is_said_at_once() {
    let mut show = Show::new("full");
    show.clicks(2);
    show.input(TWO, RowSource::Row(show.node, ONE));
    show.arm(TWO);
    show.record();
    // As a drive that is pulled out: there is nowhere to write to.
    std::fs::remove_dir_all(show.root.join("assets")).unwrap();
    let says = |show: &Show| {
        let problems = show.app.problems();
        let said = problems
            .iter()
            .filter(|p| format!("{p:?}").contains("not recorded any more"));
        said.count()
    };
    show.until("it is said", |s| says(s) == 1);
    show.run(0.2);
    assert!(show.app.taking());
    show.app.toggle_take(show.node);
    show.landed();
    assert_eq!(says(&show), 1);
}

/// A copy of the project would have a part of the take, so there is none until it is over.
#[test]
fn a_project_is_not_copied_while_a_take_is_written() {
    let mut show = Show::new("copy");
    show.clicks(2);
    show.input(TWO, RowSource::Row(show.node, ONE));
    show.arm(TWO);
    show.record();
    show.run(0.2);
    let copy = show.root.with_extension("copy");
    let _ = std::fs::remove_dir_all(&copy);
    show.app.save_project_as(copy.clone());
    let said = show.app.file_status().to_owned();
    assert!(said.contains("a take is being recorded"), "{said}");
    assert!(!copy.exists() && show.app.taking());
    show.run(0.2);
    show.app.toggle_take(show.node);
    show.landed();
    show.app.save_project_as(copy.clone());
    let take = &show.clips(TWO)[0];
    let Source::Sound(name) = &take.source else {
        panic!("a take is a sound");
    };
    let sizes = [&show.root, &copy].map(|root| std::fs::metadata(root.join(name)).unwrap().len());
    std::fs::remove_dir_all(&copy).unwrap();
    assert_eq!(sizes[0], sizes[1]);
}

/// A row of notes with `notes` on it.
fn note_row(show: &mut Show, name: &str, notes: Vec<Note>) -> NodeId {
    let mut row = Notes::new(name.to_owned());
    row.put(notes);
    let before: Vec<NodeId> = (show.app.graph().notes_of(show.node))
        .map(|(id, _)| id)
        .collect();
    let add = Command::AddNoteRows {
        timeline: show.node,
        rows: vec![row],
        changes: Vec::new(),
    };
    show.app.apply(add).unwrap();
    let mut rows = show.app.graph().notes_of(show.node);
    let new = rows.find(|(id, _)| !before.contains(id));
    new.expect("the row is there").0
}

fn note(at: f64, long: f64, key: u8, velocity: f32) -> Note {
    Note {
        id: NoteId::default(),
        at,
        long,
        key,
        velocity,
    }
}

fn notes(show: &Show, row: NodeId) -> Vec<Note> {
    let node = show.app.graph().get(row).unwrap();
    node.notes().unwrap().notes().to_vec()
}

/// What comes into an armed row of notes is on it once it is recorded, each where it was played and as
/// long and as hard, beside what was there. One undo takes it back.
#[test]
fn a_row_of_notes_records_what_comes_into_it() {
    let mut show = Show::new("notes");
    let played = vec![
        note(0.503, 0.25, 60, 0.5),
        note(0.503, 0.4, 64, 0.9),
        note(1.211, 0.1, 67, 0.7),
        // Held as it is stopped.
        note(1.8, 3.0, 72, 0.6),
    ];
    let from = note_row(&mut show, "Played", played.clone());
    let into = note_row(&mut show, "Take", vec![note(0.1, 0.1, 40, 0.8)]);
    show.app.arm_notes(into, true);
    assert!(show.app.file_status().contains("choose its input"));
    let (out, to) = ((from, noterow::NOTES), (into, noterow::INPUT));
    connect(&mut show.app, out, to);
    show.app.arm_notes(into, true);
    show.tick(0.0);
    show.record();
    show.run(2.0);
    show.app.toggle_take(show.node);
    show.landed();

    let there = notes(&show, into);
    assert_eq!(there.len(), 5, "{there:?}");
    assert_eq!(there[0].key, 40);
    for (is, was) in there[1..].iter().zip(&played) {
        assert_eq!(is.key, was.key);
        assert!((is.at - was.at).abs() < 1e-3, "{is:?} {was:?}");
        assert!((is.velocity - was.velocity).abs() < 1e-3);
        if was.key != 72 {
            assert!((is.long - was.long).abs() < 1e-3, "{is:?} {was:?}");
        }
    }
    assert!((there[4].end() - 2.0).abs() < 0.05, "{:?}", there[4]);
    show.app.undo();
    assert_eq!(notes(&show, into).len(), 1);
}

/// With a range only that is recorded, and a note that goes over either end of it is cut there.
#[test]
fn a_row_of_notes_records_between_the_marks() {
    let mut show = Show::new("notes-range");
    let played = vec![
        note(0.2, 0.2, 60, 0.8),
        note(0.8, 0.5, 62, 0.8),
        note(1.8, 0.9, 64, 0.8),
        note(2.2, 0.1, 65, 0.8),
    ];
    let from = note_row(&mut show, "Played", played);
    let into = note_row(&mut show, "Take", Vec::new());
    let (out, to) = ((from, noterow::NOTES), (into, noterow::INPUT));
    connect(&mut show.app, out, to);
    show.edit(vec![Change::Range(Some((30, 60)))]);
    show.app.arm_notes(into, true);
    show.tick(0.0);
    show.record();
    show.run(3.0);
    show.landed();
    let there: Vec<_> = notes(&show, into)
        .iter()
        .map(|n| (n.key, (n.at * 100.0).round(), (n.end() * 100.0).round()))
        .collect();
    assert_eq!(there, [(62, 100.0, 130.0), (64, 180.0, 200.0)]);
}

/// An armed row plays what comes into it, and one that is not does not.
#[test]
fn an_armed_row_of_notes_plays_its_input() {
    let mut show = Show::new("notes-through");
    let from = note_row(&mut show, "Played", vec![note(0.0, 5.0, 69, 0.8)]);
    let into = note_row(&mut show, "Take", Vec::new());
    let (out, to) = ((from, noterow::NOTES), (into, noterow::INPUT));
    connect(&mut show.app, out, to);
    let sounds = |show: &Show| {
        let gate = PortRef::new(into, noterow::GATE);
        let list = show.app.snapshot().lists.get(&gate);
        list.is_some_and(|gates| gates.iter().any(|gate| *gate > 0.0))
    };
    show.app.timeline_transport(show.node, Transport::Play);
    show.run(0.5);
    assert!(!sounds(&show));
    show.app.timeline_transport(show.node, Transport::Pause);
    show.run(0.1);
    show.app.arm_notes(into, true);
    show.seek(0.0);
    show.app.timeline_transport(show.node, Transport::Play);
    show.run(0.5);
    assert!(sounds(&show));
    show.app.arm_notes(into, false);
    show.run(0.1);
    assert!(!sounds(&show));
}
