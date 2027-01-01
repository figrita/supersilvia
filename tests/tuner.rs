// SPDX-License-Identifier: AGPL-3.0-or-later

//! A Tuner in a patch: what it says of a sound, and the notes that it gives a synth. How well it hears is
//! in `src/nodes/sound/tuner/tests.rs`.

#[path = "common/mod.rs"]
mod common;

use common::{add_on, connect};
use supersilvia::graph::{ControlValue, NodeId, PortRef};
use supersilvia::nodes::Edge;
use supersilvia::nodes::gear::Reading;
use supersilvia::{App, Command};

/// A saw into a Tuner, whose notes go through a Notes to Gates to what counts them.
struct Show {
    app: App,
    saw: NodeId,
    tuner: NodeId,
    gates: NodeId,
}

impl Show {
    fn new() -> Self {
        let mut app = App::headless();
        let on = app.graph().default_workspace();
        let [saw, tuner, gates] =
            ["tone", "tuner", "notestogates"].map(|slug| add_on(&mut app, slug, on));
        connect(&mut app, (saw, "sound"), (tuner, "input"));
        connect(&mut app, (tuner, "notes"), (gates, "notes"));
        let mut show = Self {
            app,
            saw,
            tuner,
            gates,
        };
        show.option(saw, "waveform", "saw");
        show.set(saw, "level", 0.0);
        show
    }

    fn set(&mut self, node: NodeId, key: &'static str, value: f32) {
        let value = ControlValue::Float(value);
        let set = Command::SetControl { node, key, value };
        self.app.apply(set).unwrap();
    }

    fn option(&mut self, node: NodeId, key: &'static str, value: &str) {
        let value = value.to_owned();
        let set = Command::SetOption { node, key, value };
        self.app.apply(set).unwrap();
    }

    /// So many ticks at 60 a second, and every press and release of a note in them.
    fn play(&mut self, ticks: u32) -> Vec<Edge> {
        let gate = PortRef::new(self.gates, "gate");
        let mut edges = Vec::new();
        for _ in 0..ticks {
            self.app.tick(1.0 / 60.0);
            edges.extend(self.app.edges(gate).iter().map(|e| e.edge));
        }
        edges
    }

    /// The pitch a synth is given.
    fn given(&self) -> f32 {
        let pitch = PortRef::new(self.gates, "pitch");
        self.app.snapshot().lists[&pitch][0] as f32
    }

    fn says(&self, key: &'static str) -> f32 {
        self.app.uniform(PortRef::new(self.tuner, key)).unwrap() as f32
    }
}

const A2: f32 = 110.0;

fn cents(hertz: f32, of: f32) -> f32 {
    1200.0 * (hertz / of).log2()
}

/// A saw 30 cents over an A is that A to a synth, or is 30 cents over it with Follow, and the numbers say
/// so. It is one note, and ends as the sound does.
#[test]
fn a_sound_is_a_note() {
    for (mode, off) in [("nearest", 0.0), ("follow", 30.0)] {
        let mut show = Show::new();
        show.option(show.tuner, "mode", mode);
        show.set(show.saw, "pitch", A2 * (30.0_f32 / 1200.0).exp2());
        assert_eq!(show.play(20), []);
        show.set(show.saw, "level", 0.5);
        assert_eq!(show.play(60), [Edge::Down], "{mode}");
        let given = cents(show.given(), A2);
        assert!((given - off).abs() < 0.5, "{mode}: {given}");
        assert!((show.says("cents") - 30.0).abs() < 0.5);
        assert!((cents(show.says("hertz"), A2) - 30.0).abs() < 0.5);
        show.set(show.saw, "level", 0.0);
        assert_eq!(show.play(60), [Edge::Up], "{mode}");
    }
}

/// A leap is the next note: the one before it ends first. What is heard last stays on the face when it is
/// over, and says that it is.
#[test]
fn one_note_at_a_time() {
    let mut show = Show::new();
    show.set(show.saw, "pitch", A2);
    show.set(show.saw, "level", 0.5);
    assert_eq!(show.play(40), [Edge::Down]);
    show.set(show.saw, "pitch", 2.0 * A2);
    assert_eq!(show.play(40), [Edge::Up, Edge::Down]);
    assert!(cents(show.given(), 2.0 * A2).abs() < 0.01);
    let face = |show: &Show| match show.app.snapshot().gears.get(&show.tuner) {
        Some(&Reading::Note { key, sounds, .. }) => (key, sounds),
        _ => panic!("no note"),
    };
    assert_eq!(face(&show), (57, true));
    show.set(show.saw, "level", 0.0);
    show.play(60);
    assert_eq!(face(&show), (57, false));
}

/// A cable that is taken out takes its note with it.
#[test]
fn no_note_is_left_on() {
    let mut show = Show::new();
    show.set(show.saw, "pitch", A2);
    show.set(show.saw, "level", 0.5);
    assert_eq!(show.play(40), [Edge::Down]);
    let to = PortRef::new(show.tuner, "input");
    show.app.apply(Command::Disconnect { to }).unwrap();
    assert_eq!(show.play(40), [Edge::Up]);
}

/// The A is where it is put, and the gate is how loud a sound is to be.
#[test]
fn it_goes_by_its_knobs() {
    let mut show = Show::new();
    show.set(show.tuner, "reference", 432.0);
    show.set(show.saw, "pitch", 108.0);
    show.set(show.saw, "level", 0.02);
    assert_eq!(show.play(40), [Edge::Down]);
    assert!(show.says("cents").abs() < 0.3);
    assert!((show.given() - 108.0).abs() < 0.01);
    show.set(show.tuner, "threshold", -20.0);
    assert_eq!(show.play(40), [Edge::Up]);
}

/// A Computer Bass as it comes, whose notes are short, die away and close their filter: each is read right to
/// 2 cents as it ends, but for the two that it slides to, which are over before they are there. What is shown
/// is never nearer to another note.
#[test]
fn a_bass_is_in_tune() {
    let mut app = App::headless();
    let on = app.graph().default_workspace();
    let [bass, tuner] = ["computerbass", "tuner"].map(|slug| add_on(&mut app, slug, on));
    connect(&mut app, (bass, "sound"), (tuner, "input"));
    let free = Command::SetOption {
        node: bass,
        key: "clockMode",
        value: "free".to_owned(),
    };
    app.apply(free).unwrap();
    let (mut ends, mut last) = (Vec::new(), None);
    for tick in 0..240 {
        app.tick(1.0 / 60.0);
        let Some(&Reading::Note {
            key,
            cents,
            hertz,
            sounds,
        }) = app.snapshot().gears.get(&tuner)
        else {
            continue;
        };
        assert!(cents.abs() <= 50.0, "{key} {cents}");
        let off = 100.0 * (69.0 + 12.0 * (hertz / 440.0).log2() - key as f32);
        assert!(off.abs() <= 50.01, "{key} {hertz}");
        if let Some(off) = last.take_if(|_| !sounds) {
            // The first of all begins with the patch itself.
            ends.extend((tick > 15).then_some(off));
        }
        if sounds {
            last = Some(off);
        }
    }
    let far = ends.iter().filter(|off: &&f32| off.abs() > 2.0).count();
    assert!(ends.len() >= 14 && far <= 2, "{ends:?}");
}
