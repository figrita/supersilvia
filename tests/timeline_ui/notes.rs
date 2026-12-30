// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rows of notes, by hand.

use super::*;
use supersilvia::nodes::cpu::Touch;
use supersilvia::nodes::noterow::{GATE, NOTES, PITCH, VELOCITY};
use supersilvia::timeline::notes::{NoteId, Notes, VELOCITY as PLAYED};

/// How tall a key is, a row that is closed, and the part with how hard the notes are.
const KEY: f32 = 10.0;
const CLOSED: f32 = 42.0;
const FOOT: f32 = 44.0;

fn note(at: f64, long: f64, key: u8) -> Note {
    Note {
        id: NoteId::default(),
        at,
        long,
        key,
        velocity: PLAYED,
    }
}

fn play(stage: &mut Stage, name: &str, notes: Vec<Note>) -> NodeId {
    let mut row = Notes::new(name.to_owned());
    row.put(notes);
    let add = Command::AddNoteRows {
        timeline: stage.node,
        rows: vec![row],
        changes: Vec::new(),
    };
    stage.app.apply(add).unwrap();
    stage.app.end_gesture();
    let rows = stage.app.graph().notes_of(stage.node);
    rows.map(|(id, _)| id).max().unwrap()
}

/// A timeline of nothing but a row of these notes, open.
fn open<'a>(notes: Vec<Note>) -> (Tab<'a>, NodeId) {
    let mut row = NodeId(0);
    let mut h = tab(|stage| {
        lanes_alone(stage);
        row = play(stage, "Keys", notes);
    });
    h.state_mut().desk.catching = true;
    h.set_size(vec2(1016.0, 600.0));
    h.run_steps(2);
    press_named(&mut h, "Open Keys");
    h.run_steps(2);
    (h, row)
}

fn lanes_alone(stage: &mut Stage) {
    let rows = stage.timeline().rows.iter();
    let gone: Vec<Change> = rows.map(|row| Change::RemoveRow(row.id)).collect();
    stage.edit(gone);
}

/// Its notes: when, how long, and which key.
fn held(h: &Tab<'_>, row: NodeId) -> Vec<(f64, f64, u8)> {
    let near = |x: f64| (x * 1e3).round() / 1e3;
    let row = h.state().app.graph().get(row).unwrap().notes().unwrap();
    let notes = row.notes().iter();
    notes.map(|n| (near(n.at), near(n.long), n.key)).collect()
}

fn hard(h: &Tab<'_>, row: NodeId) -> Vec<f32> {
    let row = h.state().app.graph().get(row).unwrap().notes().unwrap();
    let notes = row.notes().iter();
    notes
        .map(|n| (n.velocity * 100.0).round() / 100.0)
        .collect()
}

/// Where a second is on a key: the keyboard in sight is centered on what was there as it opened.
fn on(h: &Tab<'_>, second: f32, key: u8, middle: f32) -> Pos2 {
    let head = h.get_by_label_contains("Row Keys").rect();
    let top = head.min.y + CLOSED;
    let y = top + (middle + 10.0 - f32::from(key) - 0.5) * KEY;
    pos2(x(h, second * 30.0), y)
}

/// Where a note's velocity has its knob.
fn knob(h: &Tab<'_>, second: f32, velocity: f32) -> Pos2 {
    let foot = h.get_by_label_contains("Height of Keys").rect().center().y;
    let room = FOOT - 10.0;
    pos2(x(h, second * 30.0), foot - 5.0 - velocity * room)
}

/// A button by the beginning of its name, which ends in the node's number.
fn press_named(h: &mut Tab<'_>, name: &str) {
    h.get_by_label_contains(name).click();
    h.run_steps(3);
}

const C: f32 = 60.0;

/// **A press where there is nothing puts a note down**, as long as a step or as the drag goes on.
#[test]
fn a_press_puts_a_note_down() {
    let (mut h, row) = open(vec![]);
    let place = on(&h, 0.3, 60, C);
    click(&mut h, place);
    assert_eq!(held(&h, row), [(0.25, 0.125, 60)]);
    let (from, to) = (on(&h, 1.05, 64, C), on(&h, 1.45, 66, C));
    press(&mut h, from, Modifiers::NONE);
    assert_eq!(held(&h, row)[1], (1.0, 0.125, 64), "there as it is pressed");
    go(&mut h, to);
    let_go(&mut h, to);
    assert_eq!(held(&h, row)[1], (1.0, 0.5, 64));
    assert_eq!(steps(&h), 2);

    let place = on(&h, 2.05, 62, C);
    press(&mut h, place, Modifiers::NONE);
    bare(&mut h, Key::Escape);
    let_go(&mut h, place);
    assert_eq!((held(&h, row).len(), steps(&h)), (2, 2), "put back");
    h.state_mut().app.undo();
    undo(&mut h, "Draw note");
    assert_eq!(held(&h, row), []);
}

/// A note goes to other moments by the grid and to other keys, and stays at its moment where the hand
/// goes no more than up. `Shift` passes the grid by and `Alt` takes a copy.
#[test]
fn a_note_is_moved_and_copied() {
    let (mut h, row) = open(vec![note(0.55, 0.3, 60)]);
    let from = on(&h, 0.7, 60, C + 0.5);
    drag(&mut h, from, from + vec2(2.0, -4.0 * KEY));
    assert_eq!(held(&h, row), [(0.55, 0.3, 64)]);
    undo(&mut h, "Move notes");
    drag(&mut h, from, from + vec2(60.0, 2.0 * KEY));
    assert_eq!(held(&h, row), [(1.0, 0.3, 58)]);
    undo(&mut h, "Move notes");
    drag_with(&mut h, from, from + vec2(60.0, 0.0), Modifiers::SHIFT);
    assert_eq!(held(&h, row), [(1.05, 0.3, 60)]);
    undo(&mut h, "Move notes");
    drag_with(&mut h, from, from + vec2(60.0, -7.0 * KEY), Modifiers::ALT);
    assert_eq!(held(&h, row), [(0.55, 0.3, 60), (1.0, 0.3, 67)]);
    undo(&mut h, "Copy notes");
    // Back where it was, it was never away.
    press(&mut h, from, Modifiers::NONE);
    go(&mut h, from + vec2(60.0, 0.0));
    go(&mut h, from);
    let_go(&mut h, from);
    assert_eq!((held(&h, row), steps(&h)), (vec![(0.55, 0.3, 60)], 0));
}

/// Either end makes a note longer or shorter, and no shorter than a step. Those chosen go with it.
#[test]
fn an_end_makes_a_note_longer() {
    let (mut h, row) = open(vec![note(0.5, 0.25, 60), note(0.5, 0.5, 64)]);
    let middle = 62.5;
    let end = on(&h, 0.75, 60, middle) - vec2(2.0, 0.0);
    drag(&mut h, end, end + vec2(30.0, 0.0));
    assert_eq!(held(&h, row), [(0.5, 0.5, 60), (0.5, 0.5, 64)]);
    undo(&mut h, "Change note length");
    let start = on(&h, 0.5, 60, middle) + vec2(2.0, 0.0);
    drag(&mut h, start, start + vec2(300.0, 0.0));
    assert_eq!(held(&h, row), [(0.5, 0.5, 64), (0.625, 0.125, 60)]);
    undo(&mut h, "Change note length");
    key(&mut h, Modifiers::COMMAND, Key::A);
    drag(&mut h, end, end + vec2(30.0, 0.0));
    assert_eq!(held(&h, row), [(0.5, 0.5, 60), (0.5, 0.75, 64)]);
    undo(&mut h, "Change note length");
}

fn chord() -> Vec<Note> {
    vec![note(0.5, 0.5, 60), note(0.5, 0.5, 64), note(0.5, 0.5, 67)]
}

/// A box chooses what it touches, and the keys are for what is chosen: a semitone, an octave, a step.
#[test]
fn a_box_chooses_and_the_keys_move() {
    let (mut h, row) = open(chord());
    let middle = 64.0;
    let (from, to) = (on(&h, 0.3, 65, middle), on(&h, 0.7, 60, middle));
    drag_with(&mut h, from, to, Modifiers::COMMAND);
    assert_eq!(steps(&h), 0, "choosing is no step");
    bare(&mut h, Key::ArrowUp);
    bare(&mut h, Key::ArrowUp);
    assert_eq!(
        held(&h, row),
        [(0.5, 0.5, 62), (0.5, 0.5, 66), (0.5, 0.5, 67)]
    );
    undo(&mut h, "Nudge notes");
    key(&mut h, Modifiers::SHIFT, Key::ArrowDown);
    assert_eq!(
        held(&h, row),
        [(0.5, 0.5, 48), (0.5, 0.5, 52), (0.5, 0.5, 67)]
    );
    undo(&mut h, "Nudge notes");
    key(&mut h, Modifiers::ALT, Key::ArrowRight);
    assert_eq!(held(&h, row)[1], (0.625, 0.5, 60));
    undo(&mut h, "Nudge notes");
    bare(&mut h, Key::Delete);
    assert_eq!(held(&h, row), [(0.5, 0.5, 67)]);
    undo(&mut h, "Delete notes");
    // With none chosen the keys are the playhead's.
    bare(&mut h, Key::Escape);
    bare(&mut h, Key::ArrowUp);
    assert_eq!((held(&h, row).len(), steps(&h)), (3, 0));
}

fn send(h: &mut Tab<'_>, event: Event) {
    h.input_mut().events.push(event);
    h.run_steps(2);
}

/// Notes are copied, and pasted where the playhead is with their distances kept.
#[test]
fn notes_are_copied_and_pasted() {
    let (mut h, row) = open(chord());
    key(&mut h, Modifiers::COMMAND, Key::A);
    send(&mut h, Event::Copy);
    h.state_mut().head.at = 2.0;
    h.run_steps(1);
    send(&mut h, Event::Paste("C4 E4 G4".into()));
    assert_eq!(held(&h, row).len(), 6);
    assert_eq!(held(&h, row)[3], (2.0, 0.5, 60));
    assert_eq!(head(&h), 75, "after them, for the next");
    undo(&mut h, "Paste notes");
    key(&mut h, Modifiers::COMMAND, Key::A);
    key(&mut h, Modifiers::COMMAND, Key::D);
    assert_eq!(held(&h, row)[3], (1.0, 0.5, 60));
    undo(&mut h, "Duplicate notes");
    key(&mut h, Modifiers::COMMAND, Key::A);
    send(&mut h, Event::Cut);
    assert_eq!(held(&h, row), []);
    undo(&mut h, "Cut notes");
}

/// How hard a note is played is drawn along the foot and dragged there, with all that are chosen.
#[test]
fn velocity_is_dragged() {
    let (mut h, row) = open(vec![note(0.5, 0.25, 60), note(1.0, 0.25, 62)]);
    let from = knob(&h, 1.0, PLAYED);
    drag(&mut h, from, from + vec2(0.0, 17.0));
    assert_eq!(hard(&h, row), [0.8, 0.3]);
    undo(&mut h, "Change velocity");
    key(&mut h, Modifiers::COMMAND, Key::A);
    drag(&mut h, from, from + vec2(0.0, 17.0));
    assert_eq!(hard(&h, row), [0.3, 0.3]);
    undo(&mut h, "Change velocity");
}

/// **How tall a row is changes by a hand alone**: its fold, its foot, and no note that comes.
#[test]
fn a_row_opens_and_its_foot_is_dragged() {
    let (mut h, row) = open(vec![]);
    let foot = |h: &Tab<'_>| h.get_by_label_contains("Height of Keys").rect().center();
    let top = h.get_by_label_contains("Row Keys").rect().min.y;
    assert_eq!(foot(&h).y - top, CLOSED + 200.0 + FOOT);
    let was = foot(&h);
    drag(&mut h, was, was - vec2(0.0, 60.0));
    assert_eq!(foot(&h).y, was.y - 60.0);
    for (at, key) in [(0.5, 3), (1.0, 120)] {
        let mut notes = h
            .state()
            .app
            .graph()
            .get(row)
            .unwrap()
            .notes()
            .unwrap()
            .clone();
        notes.put(vec![note(at, 0.25, key)]);
        let value = supersilvia::graph::Value::Notes(notes);
        let set = Command::SetValue {
            node: row,
            key: NOTES,
            value,
        };
        h.state_mut().app.apply(set).unwrap();
        h.run_steps(2);
        assert_eq!(foot(&h).y, was.y - 60.0);
    }
    press_named(&mut h, "Close Keys");
    assert!(h.query_by_label_contains("Height of Keys").is_none());
    press_named(&mut h, "Open Keys");
    assert_eq!(foot(&h).y, was.y - 60.0, "as it was left");
}

/// The wheel over the keys goes up and down them, and the rows stay.
#[test]
fn the_wheel_goes_up_the_keys() {
    let (mut h, row) = open(vec![]);
    let over = on(&h, 0.3, 60, C);
    h.hover_at(over);
    h.step();
    h.input_mut().events.push(Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, 5.0 * KEY),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    });
    let first = h.state().desk.first;
    h.run_steps(30);
    click(&mut h, over);
    assert_eq!(held(&h, row), [(0.25, 0.125, 65)]);
    assert_eq!(h.state().desk.first, first);
}

/// A key that is pressed is down for as long as it is held, and a note in the hand is heard while the
/// timeline stands still.
#[test]
fn a_key_is_heard_while_it_is_held() {
    let (mut h, row) = open(vec![]);
    let down = |h: &Tab<'_>| -> Vec<(NodeId, Touch)> { h.state().touches.clone() };
    let mut key = on(&h, 0.0, 62, C);
    key.x = h.get_by_label("Rows").rect().min.x - 20.0;
    press(&mut h, key, Modifiers::NONE);
    h.run_steps(3);
    assert_eq!(down(&h), [(row, Touch::Key(62))]);
    let to = key - vec2(0.0, 2.0 * KEY);
    go(&mut h, to);
    assert_eq!(down(&h), [(row, Touch::Key(64))]);
    let_go(&mut h, to);
    h.run_steps(1);
    assert_eq!((down(&h), steps(&h)), (vec![], 0));

    for playing in [false, true] {
        h.state_mut().head.playing = playing;
        let place = on(&h, 0.3, 60, C);
        press(&mut h, place, Modifiers::NONE);
        assert_eq!(down(&h).len(), usize::from(!playing));
        let_go(&mut h, place);
    }
}

/// Its first dot gives all of it to a synth, pitches to a number and gates to a button, and its second how hard they are.
#[test]
fn its_dots_give_what_an_input_takes() {
    let (h, row) = open(vec![]);
    let graph = h.state().app.graph();
    let ways: Vec<_> = graph
        .get(row)
        .unwrap()
        .def
        .outputs
        .iter()
        .map(|o| o.key)
        .collect();
    assert_eq!(ways, [NOTES, PITCH, GATE, VELOCITY]);
    let label = |name| h.query_by_label_contains(name).is_some();
    assert!(label("velocity of Keys"));
}

/// Closed, the two dots are close by each other: each is hit up to where the other begins, and says
/// which it is.
#[test]
fn each_dot_says_which_it_is() {
    let mut h = tab(|stage| {
        lanes_alone(stage);
        play(stage, "Keys", vec![]);
    });
    let dots = ["Drag Keys", "Drag velocity of Keys"].map(|n| h.get_by_label_contains(n).rect());
    assert!(dots[0].max.y <= dots[1].min.y + 0.01, "{dots:?}");
    for (dot, says) in dots.into_iter().zip(["Notes\n", "Velocity\n"]) {
        assert!(dot.width() >= 16.0 && dot.height() >= 16.0, "{dot}");
        for at in [
            dot.center_top() + vec2(0.0, 1.0),
            dot.center_bottom() - vec2(0.0, 1.0),
        ] {
            h.hover_at(pos2(300.0, 400.0));
            h.run_steps(3);
            h.hover_at(at);
            h.run_steps(60);
            assert!(h.query_by_label_contains(says).is_some(), "{says} at {at}");
        }
    }
}

/// One is added from the bar, open, and named and removed as any row is.
#[test]
fn a_row_of_notes_is_added() {
    let mut h = tab(|_| ());
    h.set_size(vec2(1016.0, 800.0));
    h.run_steps(2);
    choose(&mut h, "A row of notes that play a patch");
    h.run_steps(2);
    assert_eq!(steps(&h), 1);
    assert!(
        h.query_by_label_contains("Height of Notes 1").is_some(),
        "open"
    );
    let head = h.get_by_label_contains("Row Notes 1").rect();
    let name = head.left_center() + vec2(40.0, 0.0);
    double_click(&mut h, name);
    key(&mut h, Modifiers::COMMAND, Key::A);
    h.input_mut().events.push(Event::Text("Bass".into()));
    h.step();
    bare(&mut h, Key::Enter);
    assert!(h.query_by_label_contains("Row Bass").is_some());
    right_click(&mut h, name);
    choose(&mut h, "Remove row");
    assert!(h.query_by_label_contains("Row Bass").is_none());
}

/// Four chords and a bass under them.
fn piece() -> Vec<Note> {
    let chords = [
        [57, 60, 64, 67],
        [53, 57, 60, 64],
        [48, 55, 60, 64],
        [55, 59, 62, 69],
    ];
    let mut notes = Vec::new();
    for (bar, chord) in chords.iter().enumerate() {
        let at = bar as f64;
        for (nth, key) in chord.iter().enumerate() {
            let mut one = note(at, 0.875, *key);
            one.velocity = 0.45 + 0.12 * nth as f32;
            notes.push(one);
        }
        for step in 0..4 {
            let mut one = note(
                at + f64::from(step) * 0.25,
                0.125,
                chord[step as usize] + 12,
            );
            one.velocity = [0.95, 0.4, 0.7, 0.55][step as usize];
            notes.push(one);
        }
    }
    notes
}

fn drawn<'a>(theme: Theme, is_open: bool) -> Tab<'a> {
    let mut h = picture(vec2(1100.0, 460.0), theme, |stage| {
        lanes_alone(stage);
        play(stage, "Keys", piece());
        stage.edit(vec![Change::Range(Some((0, 120)))]);
        strikes(stage, "Kick", &[(0.0, 0.125), (1.0, 0.125), (2.0, 0.125)]);
        play(stage, "Bass", vec![]);
        (stage.head.at, stage.head.playing) = (1.3, true);
    });
    if is_open {
        press_named(&mut h, "Open Keys");
        h.run_steps(2);
    }
    h
}

#[test]
fn rows_of_notes_closed() {
    drawn(Theme::default(), false).snapshot("timeline_notes_closed");
}

#[test]
fn a_row_of_notes_open() {
    let mut h = drawn(Theme::default(), true);
    let from = h.get_by_label("Rows").rect().min.x;
    let keys = h.get_by_label_contains("Row Keys").rect();
    let from = pos2(from + 230.0, keys.max.y + 6.0);
    drag_with(&mut h, from, from + vec2(190.0, 110.0), Modifiers::COMMAND);
    h.snapshot("timeline_notes_open");
}

#[test]
fn a_row_of_notes_in_a_light_look() {
    drawn(preset("polar"), true).snapshot("timeline_notes_polar");
}
