// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: what comes out of the nodes that take notes and give notes, played by a keyboard's own
//! messages. Their arithmetic is tested beside them, in `src/nodes/sound/harmony/tests.rs`.

#[path = "common/mod.rs"]
mod common;

use common::{add_on, connect};
use supersilvia::graph::{ControlValue, NodeId, PortRef, Value};
use supersilvia::midi::{Device, Hand, Kind, Message, Wire};
use supersilvia::nodes::noterow::{GATE, INPUT, NOTES};
use supersilvia::{App, Command};

const FRAME: f64 = 1.0 / 60.0;

struct Show {
    app: App,
    keyboard: NodeId,
    /// The nodes under test, one after another, and what takes the last one's notes apart.
    nodes: Vec<NodeId>,
    gates: NodeId,
    now: f64,
}

/// A press or a release: when, whether it goes down and the number of its key.
type Heard = (f64, bool, f64);

impl Show {
    fn of(slugs: &[&'static str]) -> Self {
        let mut app = App::headless();
        let on = app.graph().default_workspace();
        let keyboard = add_on(&mut app, "notes", on);
        let nodes: Vec<NodeId> = slugs.iter().map(|s| add_on(&mut app, s, on)).collect();
        let gates = add_on(&mut app, "notestogates", on);
        let all: Vec<NodeId> = [&[keyboard], &nodes[..], &[gates]].concat();
        for pair in all.windows(2) {
            let to = if pair[1] == gates { NOTES } else { INPUT };
            connect(&mut app, (pair[0], NOTES), (pair[1], to));
        }
        let mut show = Self {
            app,
            keyboard,
            nodes,
            gates,
            now: 0.0,
        };
        show.play(1);
        show
    }

    fn set(&mut self, key: &'static str, value: f32) {
        let (node, value) = (self.nodes[0], ControlValue::Float(value));
        let set = Command::SetControl { node, key, value };
        self.app.apply(set).unwrap();
    }

    fn option(&mut self, key: &'static str, value: &str) {
        let (node, value) = (self.nodes[0], value.to_string());
        let set = Command::SetOption { node, key, value };
        self.app.apply(set).unwrap();
    }

    /// A key goes down, or up at a velocity of 0.
    fn key(&mut self, note: u8, velocity: u8) {
        let on = velocity > 0;
        let kind = Kind::Note { note, on, velocity };
        let message = Message { channel: 0, kind };
        let wire = Wire::Message(Device(1), message, None);
        self.app.apply_midi_wire(wire);
    }

    fn hold(&mut self, keys: &[u8]) {
        for key in keys {
            self.key(*key, 100);
        }
    }

    fn lift(&mut self, keys: &[u8]) {
        for key in keys {
            self.key(*key, 0);
        }
    }

    fn play(&mut self, ticks: u32) -> Vec<Heard> {
        let mut heard = Vec::new();
        for _ in 0..ticks {
            self.app.tick(FRAME as f32);
            let notes = self.list("note");
            for event in self.app.edges(PortRef::new(self.gates, GATE)) {
                let number = notes[usize::from(event.item.unwrap())];
                heard.push((self.now + f64::from(event.at), event.is_down(), number));
            }
            self.now += FRAME;
        }
        heard
    }

    fn list(&self, key: &'static str) -> Vec<f64> {
        let lists = &self.app.snapshot().lists;
        let list = lists.get(&PortRef::new(self.gates, key));
        list.cloned().unwrap_or_default()
    }

    /// The keys that sound, lowest first.
    fn sounds(&self) -> Vec<f64> {
        let (notes, gates) = (self.list("note"), self.list(GATE));
        let on = notes.iter().zip(&gates).filter(|(_, gate)| **gate > 0.0);
        let mut on: Vec<f64> = on.map(|(note, _)| *note).collect();
        on.sort_by(f64::total_cmp);
        on
    }

    /// Press a button on the first of them, for a tick.
    fn press(&mut self, key: &'static str) {
        let port = PortRef::new(self.nodes[0], key);
        for is_down in [true, false] {
            self.app.press(port, is_down);
            self.play(1);
        }
    }
}

fn downs(heard: &[Heard]) -> Vec<(f64, f64)> {
    let its = heard.iter().filter(|h| h.1);
    its.map(|(at, _, number)| (*at, *number)).collect()
}

#[test]
fn one_key_is_a_chord_of_the_key() {
    let mut show = Show::of(&["harmonize"]);
    show.hold(&[60]);
    show.play(1);
    assert_eq!(show.sounds(), [60.0, 64.0, 67.0]);
    let velocity = show.list("velocity");
    assert!((velocity[1] / velocity[0] - 0.8).abs() < 1e-6);
    show.lift(&[60]);
    show.hold(&[62]);
    show.play(1);
    assert_eq!(show.sounds(), [62.0, 65.0, 69.0], "D minor");
    show.option("counted", "semitones");
    show.set("add1", 4.0);
    show.set("add2", 7.0);
    show.play(1);
    assert_eq!(
        show.sounds(),
        [62.0, 66.0, 69.0],
        "and what is held follows"
    );
    show.set("add2", 0.0);
    show.play(1);
    assert_eq!(show.sounds(), [62.0, 66.0]);
    show.lift(&[62]);
    show.play(1);
    assert!(show.sounds().is_empty());
}

/// What is typed is played: a chord's name into a synth's notes, and what a hand plays follows it where its
/// pitches are the scale.
#[test]
fn a_chord_is_played_by_its_name_and_followed() {
    let mut show = Show::of(&["harmonize"]);
    let on = show.app.graph().default_workspace();
    let chord = add_on(&mut show.app, "chord", on);
    let words = add_on(&mut show.app, "textvalue", on);
    connect(&mut show.app, (words, "text"), (chord, "name"));
    connect(&mut show.app, (chord, "pitches"), (show.nodes[0], "chord"));
    let say = |show: &mut Show, name: &str| {
        let value = Value::Text(name.into());
        let (node, key) = (words, "words");
        let set = Command::SetValue { node, key, value };
        show.app.apply(set).unwrap();
        show.play(2);
    };
    show.set("add1", 1.0);
    show.set("add2", 2.0);
    show.hold(&[60]);
    show.play(1);
    assert_eq!(
        show.sounds(),
        [60.0, 62.0, 64.0],
        "with no chord, of the key"
    );
    say(&mut show, "F");
    assert_eq!(show.sounds(), [60.0, 65.0, 69.0]);
    say(&mut show, "Ab");
    assert_eq!(show.sounds(), [60.0, 63.0, 68.0], "a held note's follow");

    // Its own notes, until the name changes, and while Play is held once it is cabled.
    connect(&mut show.app, (chord, NOTES), (show.gates, NOTES));
    say(&mut show, "Am7");
    assert_eq!(show.sounds(), [55.0, 57.0, 60.0, 64.0]);
    say(&mut show, "nothing");
    assert!(show.sounds().is_empty());
    say(&mut show, "C");
    let button = add_on(&mut show.app, "button", on);
    connect(&mut show.app, (button, "trigger"), (chord, "play"));
    show.play(2);
    assert!(show.sounds().is_empty());
    let port = PortRef::new(button, "press");
    show.app.press(port, true);
    show.play(3);
    assert_eq!(show.sounds(), [55.0, 60.0, 64.0]);
    say(&mut show, "F");
    assert_eq!(show.sounds(), [57.0, 60.0, 65.0]);
    show.app.press(port, false);
    show.play(3);
    assert!(show.sounds().is_empty());
}

#[test]
fn nothing_is_out_of_the_key() {
    let mut show = Show::of(&["keysnap"]);
    show.hold(&[61, 66]);
    let heard = show.play(1);
    assert_eq!(show.sounds(), [60.0, 65.0]);
    assert_eq!(heard.len(), 2);
    show.set("steps", 2.0);
    assert!(show.play(2).is_empty(), "nothing is struck again");
    assert_eq!(show.sounds(), [64.0, 69.0]);
    show.option("others", "drop");
    show.play(1);
    assert!(show.sounds().is_empty());
    show.hold(&[67]);
    show.play(1);
    assert_eq!(show.sounds(), [71.0]);
}

#[test]
fn major_is_minor_in_the_mirror() {
    let mut show = Show::of(&["mirrornotes"]);
    show.hold(&[60, 64, 67]);
    show.play(1);
    assert_eq!(show.sounds(), [60.0, 63.0, 67.0]);
    show.option("where", "flip");
    show.lift(&[60, 64, 67]);
    show.hold(&[48]);
    show.play(1);
    assert_eq!(show.sounds(), [79.0]);
}

#[test]
fn a_held_chord_walks() {
    let mut show = Show::of(&["chordwalk"]);
    show.hold(&[60, 64, 67]);
    show.play(1);
    for (way, want) in [
        ("relative", [60.0, 64.0, 69.0]),
        ("parallel", [61.0, 64.0, 69.0]),
        ("leading", [61.0, 64.0, 68.0]),
        ("home", [60.0, 64.0, 67.0]),
    ] {
        show.press(way);
        assert_eq!(show.sounds(), want, "{way}");
    }
    // What was walked is kept for the next chord.
    show.press("parallel");
    show.lift(&[60, 64, 67]);
    show.hold(&[62, 66, 69]);
    show.play(1);
    assert_eq!(show.sounds(), [62.0, 65.0, 69.0]);
    show.hold(&[71]);
    show.play(1);
    assert_eq!(show.sounds(), [62.0, 66.0, 69.0, 71.0], "no triad");
}

/// Sixteenths at 120 beats a minute are an eighth of a second apart, wherever the frames are.
#[test]
fn an_arpeggio_is_in_time() {
    let mut show = Show::of(&["arpeggiator"]);
    show.set("octaves", 1.0);
    show.hold(&[60, 64, 67]);
    let heard = show.play(60);
    let struck = downs(&heard);
    assert_eq!(struck.len(), 8, "{struck:?}");
    let numbers: Vec<f64> = struck.iter().map(|s| s.1).collect();
    assert_eq!(numbers[..6], [60.0, 64.0, 67.0, 60.0, 64.0, 67.0]);
    for pair in struck.windows(2) {
        assert!((pair[1].0 - pair[0].0 - 0.125).abs() < 1e-3, "{struck:?}");
    }
    let ups: Vec<f64> = heard.iter().filter(|h| !h.1).map(|h| h.0).collect();
    for (up, (down, _)) in ups.iter().zip(&struck) {
        assert!(
            (up - down - 0.0625).abs() < 1e-3,
            "half of a step: {up} {down}"
        );
    }
    show.lift(&[60, 64, 67]);
    show.play(10);
    assert!(show.play(30).is_empty());
    assert!(show.sounds().is_empty());
}

#[test]
fn a_chord_is_strummed() {
    let mut show = Show::of(&["strum"]);
    show.set("time", 0.05);
    show.option("way", "down");
    show.hold(&[60, 64, 67]);
    let mut heard = show.play(1);
    // It is let go of before the last of it has come.
    show.lift(&[60, 64, 67]);
    heard.extend(show.play(20));
    let struck = downs(&heard);
    let numbers: Vec<f64> = struck.iter().map(|s| s.1).collect();
    assert_eq!(numbers, [67.0, 64.0, 60.0]);
    for pair in struck.windows(2) {
        assert!((pair[1].0 - pair[0].0 - 0.05).abs() < 1e-3, "{struck:?}");
    }
    assert_eq!(
        heard.iter().filter(|h| !h.1).count(),
        3,
        "and all are let go of"
    );
    assert!(show.sounds().is_empty());
    // Notes that are far apart are not a chord.
    for key in [60, 62, 64] {
        show.hold(&[key]);
        let heard = downs(&show.play(4));
        assert_eq!(heard.len(), 1);
        assert!(show.now - heard[0].0 > 3.9 * FRAME, "at once");
    }
}

/// One after another they are one instrument, the wheel goes through all of it, and nothing hangs where the
/// cable is taken out.
#[test]
fn they_go_one_after_another() {
    let slugs = [
        "harmonize",
        "chordwalk",
        "mirrornotes",
        "strum",
        "arpeggiator",
    ];
    for slug in slugs {
        let mut show = Show::of(&[slug]);
        show.hold(&[60, 64, 67]);
        show.play(4);
        let to = PortRef::new(show.nodes[0], INPUT);
        show.app.apply(Command::Disconnect { to }).unwrap();
        show.play(30);
        assert!(show.sounds().is_empty(), "{slug}");
    }
    let mut show = Show::of(&["harmonize", "mirrornotes", "strum"]);
    show.hold(&[60]);
    show.play(20);
    assert_eq!(show.sounds(), [60.0, 63.0, 67.0]);
    let (device, channel) = (Device(1), 0);
    let wire = Wire::Bend(Hand { device, channel }, 8191);
    show.app.apply_midi_wire(wire);
    show.play(2);
    let bent = show.sounds();
    // D, F and A, in the mirror.
    assert_eq!(bent, [58.0, 62.0, 65.0]);
    show.lift(&[60]);
    show.play(20);
    assert!(show.sounds().is_empty());
    assert!(show.app.graph().get(show.keyboard).is_some());
}
