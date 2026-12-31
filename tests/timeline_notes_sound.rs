// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: a note row of a timeline to the samples that are heard of it. Time is stepped, and no
//! speakers are opened.

mod common;

use common::{add_on, connect};
use std::sync::{Mutex, MutexGuard, PoisonError};
use supersilvia::audio::Monitor;
use supersilvia::audio::monitor::Listening;
use supersilvia::audio::tape::{Takes, Tape};
use supersilvia::graph::{ControlValue, NodeId, PortRef, Value, WorkspaceKind};
use supersilvia::nodes::noterow::{GATE, NOTES, PITCH, VELOCITY};
use supersilvia::timeline::edit::{Change, Edit};
use supersilvia::timeline::notes::{Note, NoteId, Notes};
use supersilvia::{App, Command, transport};

const RATE: f64 = 48_000.0;

/// How long a note takes to die away here, and more than that.
const RELEASE: f32 = 0.02;
const GONE: f64 = 0.06;
/// The Sound Out's Level.
const HALF: f32 = 0.5;

/// A row of notes taken apart into a Tone with an Envelope, as loud as its Velocity, on a timeline of six
/// seconds.
struct Show {
    app: App,
    tape: Listening,
    now: f64,
    timeline: NodeId,
    row: NodeId,
    envelope: NodeId,
    _alone: MutexGuard<'static, ()>,
}

/// When, how long, which key and how hard.
type Is = (f64, f64, u8, f32);

fn row_of(notes: &[Is]) -> Notes {
    let mut row = Notes::new("Keys".to_owned());
    let notes = notes.iter().map(|&(at, long, key, velocity)| Note {
        id: NoteId::default(),
        at,
        long,
        key,
        velocity,
    });
    row.put(notes.collect());
    row
}

impl Show {
    fn new(notes: &[Is]) -> Self {
        static ONE: Mutex<()> = Mutex::new(());
        let alone = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let mut app = App::headless();
        let patch = app.graph().default_workspace();
        let mut add = |slug| add_on(&mut app, slug, patch);
        let (gates, tone, envelope) = (add("notestogates"), add("tone"), add("envelope"));
        let (loud, end) = (add("multiply"), add("soundout"));
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().unwrap();
        let timeline = app.graph().timeline_on(on).unwrap().0;
        app.apply(Command::AddNoteRows {
            timeline,
            rows: vec![row_of(notes)],
            changes: vec![Change::Range(Some((0, 180)))],
        })
        .unwrap();
        let row = app.graph().notes_of(timeline).next().unwrap().0;
        for (from, to) in [
            ((row, NOTES), (gates, NOTES)),
            ((gates, PITCH), (tone, "pitch")),
            ((gates, GATE), (envelope, "gate")),
            ((envelope, "sound"), (tone, "level")),
            ((tone, "sound"), (loud, "a")),
            ((gates, VELOCITY), (loud, "b")),
            ((loud, "output"), (end, "left")),
        ] {
            connect(&mut app, from, to);
        }
        app.open_workspace(patch);
        let mut show = Self {
            app,
            tape: Monitor::shared().listen(Tape::new(Takes::Heard, 0.0, 0.0)),
            now: 0.0,
            timeline,
            row,
            envelope,
            _alone: alone,
        };
        // Two notes at once are under full there, so the limiter leaves them alone.
        show.set(end, "level", HALF);
        show.set(envelope, "attack", 0.0);
        show.set(envelope, "sustain", 1.0);
        show.set(envelope, "release", RELEASE);
        show
    }

    fn set(&mut self, node: NodeId, key: &'static str, value: f32) {
        let value = ControlValue::Float(value);
        let set = Command::SetControl { node, key, value };
        self.app.apply(set).unwrap();
    }

    fn told(&mut self, command: transport::Command) {
        self.app.timeline_transport(self.timeline, command);
    }

    /// The left of the next `seconds`, at 60 ticks a second.
    fn hear(&mut self, seconds: f64) -> Vec<f32> {
        for _ in 0..(seconds * 60.0).round() as usize {
            self.app.push_inputs();
            self.app.publish_plan();
            self.app.tick(1.0 / 60.0);
            self.now += 1.0 / 60.0;
        }
        self.tape.take(self.now).iter().map(|s| s[0]).collect()
    }

    fn play(&mut self, seconds: f64) -> Vec<f32> {
        self.told(transport::Command::Play);
        self.hear(seconds)
    }

    /// How many voices are held.
    fn down(&self) -> usize {
        let gate = PortRef::new(self.row, GATE);
        let gates = &self.app.snapshot().lists[&gate];
        gates.iter().filter(|down| **down > 0.0).count()
    }
}

fn part(sound: &[f32], from: f64, to: f64) -> &[f32] {
    &sound[(from * RATE) as usize..(to * RATE) as usize]
}

fn peak(sound: &[f32]) -> f32 {
    sound.iter().map(|v| v.abs()).fold(0.0, f32::max)
}

fn hertz(key: u8) -> f64 {
    440.0 * ((f64::from(key) - 69.0) / 12.0).exp2()
}

/// How much of a stretch is at `hz`, through a window that keeps what is beside it out.
fn power_at(sound: &[f32], hz: f64) -> f64 {
    let tau = std::f64::consts::TAU;
    let (mut s, mut c) = (0.0, 0.0);
    for (i, v) in sound.iter().enumerate() {
        let window = 1.0 - (i as f64 / sound.len() as f64 * tau).cos();
        let (sin, cos) = (i as f64 * hz / RATE * tau).sin_cos();
        s += f64::from(*v) * window * sin;
        c += f64::from(*v) * window * cos;
    }
    s.hypot(c) * 2.0 / sound.len() as f64
}

/// The second the first sound after `from` is at.
fn begins(sound: &[f32], from: f64) -> f64 {
    let first = (from * RATE) as usize;
    let at = sound[first..].iter().position(|v| v.abs() > 1e-5);
    (first + at.expect("a sound")) as f64 / RATE
}

/// **What is heard of a note is its key, for as long as it is, as loud as it is played**, whatever
/// sounds beside it. It begins and ends between two ticks where the row says so.
#[test]
fn a_note_is_heard_as_the_row_has_it() {
    let notes = [
        (0.507, 1.0, 69, 1.0),
        (1.003, 1.0, 76, 0.5),
        (1.251, 0.15, 57, 0.25),
    ];
    let mut show = Show::new(&notes);
    let sound = show.play(2.6);
    assert_eq!(peak(part(&sound, 0.0, 0.5)), 0.0);
    let at = begins(&sound, 0.0);
    assert!((at - 0.507).abs() < 0.001, "begins at {at}");

    let is = |from: f64, to: f64, wanted: [f64; 3]| {
        for ((_, _, key, _), wanted) in notes.iter().zip(wanted) {
            let heard = power_at(part(&sound, from, to), hertz(*key)) / f64::from(HALF);
            assert!(
                (heard - wanted).abs() < 0.02,
                "key {key} from {from} to {to}: {heard}, not {wanted}"
            );
        }
    };
    is(0.6, 1.0, [1.0, 0.0, 0.0]);
    is(1.05, 1.25, [1.0, 0.5, 0.0]);
    is(1.27, 1.4, [1.0, 0.5, 0.25]);
    is(1.401 + GONE, 1.507, [1.0, 0.5, 0.0]);
    is(1.507 + GONE, 2.0, [0.0, 0.5, 0.0]);
    assert!(peak(part(&sound, 1.99, 2.003)) > 0.1, "to its very end");
    assert!(peak(part(&sound, 2.003 + GONE, 2.5)) < 1e-3);
    assert_eq!(show.down(), 0);
}

/// The same key with nothing between is struck each time, and so is one that is let go of first.
#[test]
fn the_same_note_again_begins_again() {
    let starts = [0.25, 0.505, 0.76, 1.1];
    let notes = [0.255, 0.255, 0.2, 0.2];
    let notes: Vec<Is> = (starts.iter().zip(notes))
        .map(|(at, long)| (*at, long, 69, 1.0))
        .collect();
    let mut show = Show::new(&notes);
    // Struck and gone, so whatever is heard later is another stroke.
    show.set(show.envelope, "decay", 0.05);
    show.set(show.envelope, "sustain", 0.0);
    let sound = show.play(1.5);
    for at in starts {
        let before = peak(part(&sound, at - 0.05, at - 0.001));
        let after = peak(part(&sound, at, at + 0.02));
        assert!(before < 0.02 && after > 0.2, "{at}: {before} and {after}");
    }
}

/// **No note hangs**: not where the playhead is put elsewhere, comes round, is stopped, or where the
/// note is taken away while it sounds.
#[test]
fn a_jump_leaves_no_note_hanging() {
    let long = [
        (0.75, 2.7, 57, 1.0),
        (0.75, 2.7, 64, 1.0),
        (1.0, 2.5, 69, 1.0),
    ];
    let mut show = Show::new(&long);
    let silent = |show: &mut Show, why: &str| {
        let sound = show.hear(0.5);
        let left = peak(part(&sound, GONE, 0.5));
        assert!(left < 1e-3, "{why}: {left}");
        assert_eq!(show.down(), 0, "{why}");
    };
    show.play(1.5);
    assert_eq!(show.down(), 3);
    show.told(transport::Command::Seek(3.5));
    silent(&mut show, "put past them");

    show.told(transport::Command::Seek(2.0));
    let sound = show.hear(0.25);
    assert_eq!(show.down(), 3, "put into the middle of them");
    assert!(power_at(part(&sound, 0.05, 0.25), 440.0) > 0.2);
    show.told(transport::Command::Seek(0.0));
    silent(&mut show, "put before them");

    show.told(transport::Command::Seek(2.0));
    show.hear(0.25);
    show.told(transport::Command::Pause);
    silent(&mut show, "stopped");

    show.play(0.25);
    assert_eq!(show.down(), 3, "gone on from the middle of them");
    let (node, key) = (show.row, NOTES);
    let value = Value::Notes(row_of(&[]));
    let set = Command::SetValue { node, key, value };
    show.app.apply(set).unwrap();
    silent(&mut show, "taken away");
}

/// A note that is held over the end of a loop is cut there each time round, and what begins the loop
/// is heard by itself.
#[test]
fn a_loop_cuts_what_is_held_over_its_end() {
    let mut show = Show::new(&[(0.0, 0.25, 57, 1.0), (1.5, 2.0, 69, 1.0)]);
    let changes = vec![Change::Range(Some((0, 60))), Change::Looping(true)];
    let (node, edit) = (show.timeline, Edit::new("Edit", changes));
    show.app
        .apply(Command::EditTimeline { node, edit })
        .unwrap();
    let sound = show.play(8.0);
    for turn in 0..4 {
        let from = f64::from(turn) * 2.0;
        let (first, held) = (hertz(57), hertz(69));
        let start = part(&sound, from + GONE, from + 0.25);
        assert!(power_at(start, first) > 0.3, "turn {turn}");
        assert!(power_at(start, held) < 0.01, "turn {turn}");
        assert!(peak(part(&sound, from + 0.25 + GONE, from + 1.49)) < 1e-3);
        assert!(power_at(part(&sound, from + 1.55, from + 1.95), held) > 0.3);
    }
}

/// A row that is taken away while it sounds is let go of.
#[test]
fn a_row_that_goes_lets_go() {
    let mut show = Show::new(&[(0.1, 5.0, 69, 1.0)]);
    assert!(peak(part(&show.play(0.5), 0.2, 0.4)) > 0.1);
    let gone = Command::RemoveNodes(vec![show.row]);
    show.app.apply(gone).unwrap();
    // As loud as whatever Velocity's own knob says.
    let node = show
        .app
        .graph()
        .iter()
        .find(|(_, n)| n.def.slug == "multiply");
    let loud = node.unwrap().0;
    show.set(loud, "b", 1.0);
    show.hear(0.5);
    assert!(peak(&show.hear(0.2)) < 1e-3);
}

/// **One cable from a row of notes plays a synth**: every note at its pitch, as long as it is held and
/// as hard as it was struck, and two at once are two.
#[test]
fn one_cable_plays_a_synth() {
    for slug in ["fmsynth", "polymini", "cozytones"] {
        one_cable_plays(slug);
    }
}

/// A Computer Bass has the same cable instead of its own line, and plays one note at a time.
#[test]
fn a_row_of_notes_plays_a_computer_bass() {
    let mut show = Show::new(&[(0.5, 0.4, 45, 1.0), (1.2, 0.4, 57, 0.5)]);
    let patch = show.app.graph().default_workspace();
    let bass = add_on(&mut show.app, "computerbass", patch);
    let end = add_on(&mut show.app, "soundout", patch);
    let quiet = show.app.graph().iter();
    let first = quiet.filter(|(id, n)| n.def.slug == "soundout" && *id != end);
    let first = first.map(|(id, _)| id).next().unwrap();
    show.set(first, "level", 0.0);
    connect(&mut show.app, (show.row, NOTES), (bass, "notes"));
    connect(&mut show.app, (bass, "sound"), (end, "left"));
    for key in [PITCH, GATE, VELOCITY] {
        let from = show.app.graph().source_of(PortRef::new(bass, key));
        assert_eq!(from, Some(PortRef::new(show.row, key)));
    }
    let heard = show.play(2.0);
    assert!(peak(part(&heard, 0.0, 0.49)) < 1e-4, "before the first");
    for (from, key) in [(0.55, 45), (1.25, 57)] {
        let sound = part(&heard, from, from + 0.3);
        assert!(power_at(sound, hertz(key)) > 0.005, "{key}");
        assert!(power_at(sound, hertz(key) * 1.5) < 0.002, "{key}");
    }
}

fn one_cable_plays(slug: &'static str) {
    let mut show = Show::new(&[
        (0.1, 0.4, 69, 1.0),
        (1.2, 0.4, 69, 1.0),
        (1.2, 0.4, 76, 1.0),
    ]);
    let patch = show.app.graph().default_workspace();
    let synth = add_on(&mut show.app, slug, patch);
    let end = add_on(&mut show.app, "soundout", patch);
    let quiet = show.app.graph().iter();
    let first = quiet.filter(|(id, n)| n.def.slug == "soundout" && *id != end);
    let first = first.map(|(id, _)| id).next().unwrap();
    show.set(first, "level", 0.0);
    connect(&mut show.app, (show.row, NOTES), (synth, "notes"));
    connect(&mut show.app, (synth, "sound"), (end, "left"));
    let graph = show.app.graph();
    for key in [PITCH, GATE, VELOCITY] {
        let from = graph.source_of(PortRef::new(synth, key));
        assert_eq!(from, Some(PortRef::new(show.row, key)));
        assert_eq!(graph.cabled_into(PortRef::new(synth, key)), None);
    }
    let heard = show.play(2.0);
    assert!(peak(part(&heard, 0.0, 0.09)) < 1e-4, "before the first");
    let one = peak(part(&heard, 0.12, 0.45));
    let two = peak(part(&heard, 1.22, 1.55));
    assert!(one > 0.02, "{one}");
    assert!(two > one * 1.3, "{two} of two, {one} of one");
    // A button hears its own cable and the notes, and a number its own cable in place of them.
    let hand = add_on(&mut show.app, "button", patch);
    let own = PortRef::new(hand, "trigger");
    connect(&mut show.app, (hand, own.key), (synth, GATE));
    let gate = PortRef::new(synth, GATE);
    assert_eq!(show.app.graph().sources_of(gate).count(), 2);
    let own = add_on(&mut show.app, "add", patch);
    connect(&mut show.app, (own, "output"), (synth, PITCH));
    let pitch = show.app.graph().source_of(PortRef::new(synth, PITCH));
    assert_eq!(pitch, Some(PortRef::new(own, "output")));
}
