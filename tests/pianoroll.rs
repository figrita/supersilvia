// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 2: the Piano Roll's face under a hand, and what a synth on its one cable plays. What it
//! plays and when is `tests/pianoroll_plays.rs`.

#[path = "common/window.rs"]
mod window;

use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use supersilvia::audio::Monitor;
use supersilvia::audio::tape::{Takes, Tape};
use supersilvia::graph::{ControlValue, NodeId, PortRef, Value};
use supersilvia::nodes::noterow::{GATE, NOTES, PITCH};
use supersilvia::nodes::sound::pianoroll::{GRID, LENGTH, MODE, SNIPPET};
use supersilvia::timeline::notes::{Note, NoteId, Notes};
use supersilvia::{App, Command, transport};

struct Face<'a> {
    h: Harness<'a, App>,
    node: NodeId,
    held: Modifiers,
}

/// When, how long, which key and how hard.
type Is = (f64, f64, u8, f32);

fn notes(of: &[Is]) -> Notes {
    let mut notes = Notes::new(String::new());
    let all = of.iter().map(|&(at, long, key, velocity)| Note {
        id: NoteId::default(),
        at,
        long,
        key,
        velocity,
    });
    notes.put(all.collect());
    notes
}

impl Face<'_> {
    /// A roll of eight beats that stands still, with these on it.
    fn new(of: &[Is]) -> Self {
        let mut h = window::open(vec2(1100.0, 900.0));
        let on = h.state().graph().default_workspace();
        let app = h.state_mut();
        app.apply(Command::AddNode {
            slug: "pianoroll",
            at: Pos2::new(60.0, 40.0),
            workspace: on,
        })
        .unwrap();
        let node = app.graph().iter().map(|(id, _)| id).max().unwrap();
        for (key, value) in [("speed", 0.0), (LENGTH, 8.0)] {
            let value = ControlValue::Float(value);
            app.apply(Command::SetControl { node, key, value }).unwrap();
        }
        let value = Value::Notes(notes(of));
        let key = SNIPPET;
        app.apply(Command::SetValue { node, key, value }).unwrap();
        app.end_gesture();
        h.run_steps(3);
        Self {
            h,
            node,
            held: Modifiers::NONE,
        }
    }

    fn name(&self, part: &str) -> String {
        format!("pianoroll{}.{part}", self.node)
    }

    fn rect(&self, part: &str) -> Rect {
        self.h.get_by_label(&self.name(part)).rect()
    }

    /// Where a beat is across, and a key up, by where the keyboard and the strip under the notes are.
    /// With notes from 60 to 63 the middle of the 26 keys in sight is 62.
    fn at(&self, beat: f64, key: u8) -> Pos2 {
        let (keys, along) = (self.rect("keys"), self.rect("along"));
        let x = along.min.x + beat as f32 / 8.0 * along.width();
        let tall = keys.height() / 26.0;
        Pos2::new(x, keys.min.y + (75.0 - f32::from(key) - 0.5) * tall)
    }

    fn point(&mut self, at: Pos2) {
        self.h.input_mut().events.push(Event::PointerMoved(at));
        self.h.step();
    }

    fn button(&mut self, pos: Pos2, button: PointerButton, pressed: bool) {
        let held = Event::ModifiersChanged(self.held);
        self.h.input_mut().events.push(held);
        self.h.input_mut().events.push(Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: self.held,
        });
        self.h.step();
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.point(from);
        self.button(from, PointerButton::Primary, true);
        for i in 1..=4 {
            self.point(from + (to - from) * i as f32 / 4.0);
        }
        self.button(to, PointerButton::Primary, false);
        self.h.run_steps(2);
    }

    fn click(&mut self, at: Pos2) {
        self.click_with(PointerButton::Primary, at);
    }

    fn click_with(&mut self, button: PointerButton, at: Pos2) {
        self.point(at);
        self.button(at, button, true);
        self.button(at, button, false);
        self.h.run_steps(2);
    }

    fn press(&mut self, part: &str) {
        let at = self.rect(part).center();
        self.click(at);
    }

    fn notes(&self) -> Vec<Is> {
        let node = self.h.state().graph().get(self.node).unwrap();
        let notes = node.values[SNIPPET].notes().unwrap().notes();
        let is = notes.iter();
        let near = |v: f64| (v * 1e4).round() / 1e4;
        is.map(|n| (near(n.at), near(n.long), n.key, n.velocity))
            .collect()
    }

    fn steps(&self) -> usize {
        self.h.state().undo_len()
    }
}

const TWO: &[Is] = &[(1.0, 1.0, 60, 0.8), (3.0, 1.0, 63, 0.8)];

/// **A press where there is nothing puts a note down on the grid, as long as the drag goes on**, and
/// each is one step of undo.
#[test]
fn a_hand_draws_notes() {
    let mut face = Face::new(TWO);
    let steps = face.steps();
    let at = face.at(5.1, 67);
    face.click(at);
    assert_eq!(face.notes()[2], (5.0, 0.25, 67, 0.8));
    assert_eq!(face.steps(), steps + 1);
    let (from, to) = (face.at(6.05, 65), face.at(7.4, 65));
    face.drag(from, to);
    assert_eq!(face.notes()[3], (6.0, 1.5, 65, 0.8));
    assert_eq!(face.steps(), steps + 2);
    face.h.state_mut().undo();
    face.h.state_mut().undo();
    face.h.run_steps(2);
    assert_eq!(face.notes(), TWO);
    // Of another grid, by its button.
    face.press("grid.4");
    let node = face.h.state().graph().get(face.node).unwrap();
    assert_eq!(node.option(GRID), "4");
    let at = face.at(5.7, 67);
    face.click(at);
    assert_eq!(face.notes()[2], (5.0, 1.0, 67, 0.8));
}

/// A note goes along and to another key by its middle and is stretched by its ends. Alt takes a copy,
/// and those chosen together go together.
#[test]
fn a_hand_moves_and_stretches_notes() {
    let mut face = Face::new(TWO);
    let steps = face.steps();
    let (from, to) = (face.at(1.5, 60), face.at(2.0, 65));
    face.drag(from, to);
    assert_eq!(face.notes()[0], (1.5, 1.0, 65, 0.8));
    assert_eq!(face.steps(), steps + 1);
    // Straight up, it keeps its moment.
    let (from, to) = (face.at(2.0, 65), face.at(2.0, 60));
    face.drag(from, to);
    let (from, to) = (face.at(2.47, 60), face.at(2.97, 60));
    face.drag(from, to);
    assert_eq!(face.notes()[0], (1.5, 1.5, 60, 0.8));
    let (from, to) = (face.at(1.53, 60), face.at(1.03, 60));
    face.drag(from, to);
    assert_eq!(face.notes()[0], (1.0, 2.0, 60, 0.8));

    face.held = Modifiers::SHIFT;
    let at = face.at(3.5, 63);
    face.click(at);
    face.held = Modifiers::NONE;
    let (from, to) = (face.at(3.5, 63), face.at(4.5, 64));
    face.drag(from, to);
    assert_eq!(face.notes(), [(2.0, 2.0, 61, 0.8), (4.0, 1.0, 64, 0.8)]);
    face.held = Modifiers::ALT;
    let (from, to) = (face.at(4.5, 64), face.at(6.5, 64));
    face.drag(from, to);
    assert_eq!(face.notes().len(), 4, "copies of both");
    // None goes past the end.
    face.held = Modifiers::NONE;
    let (from, to) = (face.at(6.5, 64), face.at(9.5, 64));
    face.drag(from, to);
    assert!(face.notes().iter().all(|note| note.0 < 8.0));
}

/// A stem is dragged for how hard its note is, and those chosen by a box go with it.
#[test]
fn a_hand_says_how_hard_notes_are() {
    let mut face = Face::new(TWO);
    let foot = |face: &Face<'_>, beat: f64| {
        let (keys, along) = (face.rect("keys"), face.rect("along"));
        let y = keys.max.y + (along.min.y - keys.max.y) * 0.4;
        Pos2::new(face.at(beat, 60).x + 4.0, y)
    };
    let steps = face.steps();
    let from = foot(&face, 1.0);
    face.drag(from, from + vec2(0.0, 8.0));
    let is = face.notes();
    assert!(is[0].3 < 0.6, "{is:?}");
    assert_eq!(is[1].3, 0.8);
    assert_eq!(face.steps(), steps + 1);
    face.held = Modifiers::COMMAND;
    let (from, to) = (face.at(0.5, 66), face.at(5.0, 58));
    face.drag(from, to);
    assert_eq!(face.steps(), steps + 1, "what is chosen is no step");
    face.held = Modifiers::NONE;
    let from = foot(&face, 3.0);
    face.drag(from, from - vec2(0.0, 40.0));
    assert!(face.notes().iter().all(|note| note.3 == 1.0));
}

/// A right-click takes one out and Delete what is chosen, and the node stays whatever is pressed.
#[test]
fn a_hand_takes_notes_out() {
    let mut face = Face::new(TWO);
    let at = face.at(1.5, 60);
    face.click_with(PointerButton::Secondary, at);
    assert_eq!(face.notes(), &TWO[1..]);
    let at = face.at(3.5, 63);
    face.click(at);
    for _ in 0..2 {
        face.h.key_press(Key::Delete);
        face.h.run_steps(2);
        assert!(face.notes().is_empty(), "and the node is there");
    }
}

/// A key is heard for as long as a hand is on it, and one it slides to after it. An octave up has it
/// an octave higher, and the node is as tall and where it was whatever is done on its face.
#[test]
fn a_key_is_played() {
    let mut face = Face::new(TWO);
    let body = format!("pianoroll{} body", face.node);
    let was = face.h.get_by_label(&body).rect();
    let sounds = |face: &Face<'_>| -> Vec<u8> {
        let lists = &face.h.state().snapshot().lists;
        let list = |key| &lists[&PortRef::new(face.node, key)];
        let voices = list(GATE).iter().zip(list(PITCH));
        let down = voices.filter(|(gate, _)| **gate > 0.5);
        down.map(|(_, hz)| (69.0 + 12.0 * (hz / 440.0).log2()).round() as u8)
            .collect()
    };
    let x = face.rect("keys").min.x + 5.0;
    let on = |face: &Face<'_>, key: u8| Pos2::new(x, face.at(0.0, key).y);
    let at = on(&face, 60);
    face.point(at);
    face.button(at, PointerButton::Primary, true);
    face.h.run_steps(3);
    assert_eq!(sounds(&face), [60]);
    let at = on(&face, 61);
    face.point(at);
    face.h.run_steps(3);
    assert_eq!(sounds(&face), [61]);
    face.button(at, PointerButton::Primary, false);
    face.h.run_steps(40);
    assert!(sounds(&face).is_empty());
    face.press("octaveUp");
    face.point(at);
    face.button(at, PointerButton::Primary, true);
    face.h.run_steps(3);
    assert_eq!(sounds(&face), [73]);
    face.button(at, PointerButton::Primary, false);
    face.press("mode.once");
    let node = face.h.state().graph().get(face.node).unwrap();
    assert_eq!(node.option(MODE), "once");
    assert_eq!(face.h.get_by_label(&body).rect(), was);
    assert_eq!(face.notes(), TWO);
}

/// A MIDI file let go of over it is its notes, in one step.
#[test]
fn a_midi_file_is_its_notes() {
    let mut face = Face::new(TWO);
    let name = format!("supersilvia-pianoroll-{}.mid", std::process::id());
    let file = std::env::temp_dir().join(name);
    // Format 0, 96 to a beat: key 64 for a beat, and key 67 for half of one after it.
    let track = [
        0, 0x90, 64, 127, 96, 0x80, 64, 0, 0, 0x90, 67, 127, 48, 0x80, 67, 0, 0, 0xff, 0x2f, 0,
    ];
    let mut bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0".to_vec();
    bytes.push(track.len() as u8);
    bytes.extend(track);
    std::fs::write(&file, bytes).unwrap();
    let steps = face.steps();
    let at = face.at(5.0, 70);
    face.point(at);
    let dropped = std::sync::Arc::new(window::DroppedPath(file.clone())) as _;
    face.h.input_mut().dropped_files = vec![dropped];
    face.h.run_steps(3);
    std::fs::remove_file(file).unwrap();
    assert_eq!(face.notes(), [(0.0, 1.0, 64, 1.0), (1.0, 0.5, 67, 1.0)]);
    assert_eq!(face.steps(), steps + 1);
}

/// **One cable from a new Piano Roll plays a synth**: it is heard, and heard no more once the roll
/// has played to its end.
#[test]
fn one_cable_plays_a_synth() {
    let mut app = App::headless();
    let workspace = app.graph().default_workspace();
    let add = |app: &mut App, slug| {
        let at = Pos2::ZERO;
        let new = Command::AddNode {
            slug,
            at,
            workspace,
        };
        app.apply(new).unwrap();
        app.graph().iter().map(|(id, _)| id).max().unwrap()
    };
    let (roll, synth) = (add(&mut app, "pianoroll"), add(&mut app, "fmsynth"));
    let end = add(&mut app, "soundout");
    for (from, to) in [
        ((roll, NOTES), (synth, "notes")),
        ((synth, "sound"), (end, "left")),
    ] {
        let (from, to) = (PortRef::new(from.0, from.1), PortRef::new(to.0, to.1));
        app.apply(Command::Connect { from, to }).unwrap();
    }
    let tape = Monitor::shared().listen(Tape::new(Takes::Heard, 0.0, 0.0));
    let mut now = 0.0;
    app.transport(transport::Command::Play);
    let mut hear = |app: &mut App, seconds: f64| {
        for _ in 0..(seconds * 60.0) as usize {
            app.push_inputs();
            app.publish_plan();
            app.tick(1.0 / 60.0);
            now += 1.0 / 60.0;
        }
        let heard = tape.take(now);
        heard.iter().map(|s| s[0].abs()).fold(0.0, f32::max)
    };
    assert!(hear(&mut app, 1.0) > 0.02);
    let once = "once".to_owned();
    let set = Command::SetOption {
        node: roll,
        key: MODE,
        value: once,
    };
    app.apply(set).unwrap();
    hear(&mut app, 6.0);
    assert!(hear(&mut app, 0.5) < 1e-3, "nothing plays it");
    app.press(PortRef::new(roll, "play"), true);
    assert!(hear(&mut app, 1.0) > 0.02);
}

/// Where a hand is part of the way through a drag of the first of [`TWO`].
fn in_hand<'a>() -> (Face<'a>, usize) {
    let mut face = Face::new(TWO);
    let steps = face.steps();
    let (from, to) = (face.at(1.5, 60), face.at(4.5, 66));
    face.point(from);
    face.button(from, PointerButton::Primary, true);
    face.point(to);
    assert_eq!(face.notes()[1], (4.0, 1.0, 66, 0.8));
    (face, steps)
}

/// `Escape` puts a drag back, and what was chosen, and so does going back to where it began. Neither
/// leaves a step of undo.
#[test]
fn a_drag_is_put_back() {
    let (mut face, steps) = in_hand();
    face.h.key_press(Key::Escape);
    face.h.run_steps(2);
    assert_eq!(face.notes(), TWO);
    let to = face.at(6.0, 66);
    face.point(to);
    face.button(to, PointerButton::Primary, false);
    face.h.run_steps(2);
    assert_eq!((face.notes(), face.steps()), (TWO.to_vec(), steps));

    let (mut face, steps) = in_hand();
    let from = face.at(1.5, 60);
    face.point(from);
    face.button(from, PointerButton::Primary, false);
    face.h.run_steps(2);
    assert_eq!((face.notes(), face.steps()), (TWO.to_vec(), steps));

    // What an arrow did before it is a step of its own.
    face.h.key_press(Key::ArrowUp);
    face.h.run_steps(2);
    let was = face.notes();
    let (from, to) = (face.at(1.5, 61), face.at(4.5, 66));
    face.point(from);
    face.button(from, PointerButton::Primary, true);
    face.point(to);
    assert_ne!(face.notes(), was);
    face.h.key_press(Key::Escape);
    face.h.run_steps(2);
    assert_eq!((face.notes(), face.steps()), (was, steps + 1));
    // The one that was chosen is, and the keys are its.
    face.h.key_press(Key::Delete);
    face.h.run_steps(2);
    assert_eq!(face.notes(), &TWO[1..]);
}

/// The keyboard is the notes' while the rest of the face is pressed, and `Delete` is the node's only
/// once no note is seen to be chosen.
#[test]
fn delete_takes_what_is_chosen() {
    for part in ["octaveUp", "grid.4", "mode.once", "along"] {
        let mut face = Face::new(TWO);
        let node = face.node;
        face.h.state_mut().select_only(&[node]);
        let at = face.at(1.5, 60);
        face.click(at);
        face.press(part);
        face.h.key_press(Key::Delete);
        face.h.run_steps(2);
        assert!(face.h.state().graph().get(node).is_some(), "{part}");
        assert_eq!(face.notes(), &TWO[1..], "{part}");
    }
    // Escape leaves the notes, and coming back to them by a key chooses none.
    let mut face = Face::new(TWO);
    let at = face.at(1.5, 60);
    face.click(at);
    face.h.key_press(Key::Escape);
    face.h.run_steps(2);
    let to = face.at(6.0, 70);
    face.held = Modifiers::COMMAND;
    face.click(to);
    face.held = Modifiers::NONE;
    face.h.key_press(Key::Delete);
    face.h.run_steps(2);
    assert_eq!(face.notes(), TWO, "nothing is chosen");
}

/// **A drag let go of while the roll is on no screen is over**, so it writes nothing over what was made
/// of the notes since.
#[test]
fn a_drag_ends_out_of_sight() {
    let mut face = Face::new(TWO);
    let home = face.h.state().active_workspace().unwrap();
    let app = face.h.state_mut();
    app.add_workspace(supersilvia::graph::WorkspaceKind::Sound);
    let go = |face: &mut Face<'_>, is_home: bool| {
        for _ in 0..6 {
            if (face.h.state().active_workspace() == Some(home)) == is_home {
                break;
            }
            face.h.key_press_modifiers(Modifiers::CTRL, Key::Tab);
            face.h.run_steps(3);
        }
        let on = face.h.state().active_workspace();
        assert_eq!(on == Some(home), is_home);
    };
    go(&mut face, true);
    let (from, to) = (face.at(1.5, 60), face.at(2.5, 61));
    face.point(from);
    face.button(from, PointerButton::Primary, true);
    face.point(to);
    go(&mut face, false);
    face.button(to, PointerButton::Primary, false);
    let since: &[Is] = &[(0.0, 1.0, 70, 0.5)];
    let set = Command::SetValue {
        node: face.node,
        key: SNIPPET,
        value: Value::Notes(notes(since)),
    };
    face.h.state_mut().apply(set).unwrap();
    face.h.state_mut().end_gesture();
    face.point(to + vec2(60.0, 30.0));
    go(&mut face, true);
    face.h.run_steps(3);
    assert_eq!(face.notes(), since);
}

/// A note past the end of what plays is out of sight, so no hand and no key takes it.
#[test]
fn what_is_past_the_end_is_left() {
    let past = (12.0, 1.0, 62, 0.8);
    let mut face = Face::new(&[TWO[0], TWO[1], past]);
    let at = face.at(1.5, 60);
    face.click(at);
    face.h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    face.h.run_steps(2);
    let (from, to) = (face.at(1.5, 60), face.at(2.5, 60));
    face.drag(from, to);
    let moved = [(2.0, 1.0, 60, 0.8), (4.0, 1.0, 63, 0.8), past];
    assert_eq!(face.notes(), moved);
    face.h.key_press(Key::Delete);
    face.h.run_steps(2);
    assert_eq!(face.notes(), [past]);
}

/// Copies of many go no further than the last of them has room for.
#[test]
fn copies_stay_before_the_end() {
    let mut face = Face::new(TWO);
    let at = face.at(1.5, 60);
    face.click(at);
    face.h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    face.h.run_steps(2);
    face.held = Modifiers::ALT;
    let (from, to) = (face.at(1.5, 60), face.at(7.4, 60));
    face.drag(from, to);
    let is = face.notes();
    assert_eq!(is.len(), 4);
    assert!(is.iter().all(|note| note.0 < 8.0), "{is:?}");
    // One that was not chosen goes alone, however near the end those are that were.
    let mut face = Face::new(&[(1.0, 1.0, 60, 0.8), (7.75, 0.25, 63, 0.8)]);
    let at = face.at(7.87, 63);
    face.click(at);
    face.held = Modifiers::NONE;
    let (from, to) = (face.at(1.5, 60), face.at(3.5, 60));
    face.drag(from, to);
    assert_eq!(face.notes()[0].0, 3.0);
}

/// The arrows take what is chosen to other keys, and with `Alt` along the grid, as many presses as
/// there are in one step of undo.
#[test]
fn the_arrows_take_notes_along() {
    let mut face = Face::new(TWO);
    let at = face.at(1.5, 60);
    face.click(at);
    let steps = face.steps();
    let (alt, shift) = (Modifiers::ALT, Modifiers::SHIFT);
    for (held, key, is) in [
        (Modifiers::NONE, Key::ArrowUp, (1.0, 61)),
        (Modifiers::NONE, Key::ArrowUp, (1.0, 62)),
        (Modifiers::NONE, Key::ArrowDown, (1.0, 61)),
        (shift, Key::ArrowDown, (1.0, 49)),
        (shift, Key::ArrowUp, (1.0, 61)),
        (Modifiers::NONE, Key::ArrowRight, (1.0, 61)),
        (alt, Key::ArrowRight, (1.25, 61)),
        (Modifiers::NONE, Key::Period, (1.5, 61)),
        (Modifiers::NONE, Key::Comma, (1.25, 61)),
        (alt | shift, Key::ArrowLeft, (0.0, 61)),
    ] {
        face.h.key_press_modifiers(held, key);
        face.h.run_steps(2);
        let one = face.notes()[0];
        assert_eq!((one.0, one.2), is, "{held:?} {key:?}");
    }
    assert_eq!(face.steps(), steps + 1);
    for _ in 0..4 {
        face.h.key_press_modifiers(alt | shift, Key::ArrowRight);
        face.h.run_steps(2);
    }
    assert!(face.notes().iter().all(|note| note.0 < 8.0));
}

fn send(face: &mut Face<'_>, event: Event) {
    face.h.input_mut().events.push(event);
    face.h.run_steps(2);
}

/// What is copied goes after what is chosen, again and again, each a step of undo, and never past the
/// end. The nodes' own clipboard is left alone.
#[test]
fn notes_are_copied_and_pasted() {
    let mut face = Face::new(TWO);
    let (node, count) = (face.node, face.h.state().graph().iter().count());
    face.h.state_mut().select_only(&[node]);
    let at = face.at(1.5, 60);
    face.click(at);
    send(&mut face, Event::Copy);
    let steps = face.steps();
    for _ in 0..8 {
        send(&mut face, Event::Paste("C4".into()));
    }
    let notes = face.notes().into_iter().filter(|n| n.2 == 60);
    let at: Vec<f64> = notes.map(|n| n.0).collect();
    assert_eq!(at, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]);
    assert_eq!(face.steps(), steps + 6);
    send(&mut face, Event::Cut);
    assert_eq!((face.notes().len(), face.steps()), (7, steps + 7));
    assert_eq!(face.h.state().graph().iter().count(), count, "no node came");
}

/// A right-click where there is no note is a menu, which pastes at the place that was clicked.
#[test]
fn an_empty_place_has_a_menu() {
    let mut face = Face::new(TWO);
    let at = face.at(5.1, 62);
    face.click_with(PointerButton::Secondary, at);
    assert_eq!(face.notes(), TWO);
    face.h.get_by_label_contains("Select all notes").click();
    face.h.run_steps(3);
    send(&mut face, Event::Copy);
    let at = face.at(5.1, 62);
    face.click_with(PointerButton::Secondary, at);
    face.h.get_by_label_contains("Paste notes").click();
    face.h.run_steps(3);
    let notes = face.notes();
    assert_eq!(notes.len(), 4);
    assert_eq!((notes[2].0, notes[2].2), (5.0, 60));
    assert!(face.h.query_by_label_contains("Paste notes").is_none());
}

/// `Shift` in a drag passes the grid by, and a click with it does not.
#[test]
fn shift_passes_the_grid_by() {
    let mut face = Face::new(TWO);
    let (from, to) = (face.at(1.5, 60), face.at(2.6, 60));
    face.held = Modifiers::SHIFT;
    face.drag(from, to);
    let at = face.notes()[0].0;
    assert!((at - 2.1).abs() < 0.03, "{at}");
    let empty = face.at(6.1, 62);
    face.click(empty);
    assert_eq!(face.notes()[2].0, 6.0);
}
