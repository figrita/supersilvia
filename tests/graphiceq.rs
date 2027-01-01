// SPDX-License-Identifier: AGPL-3.0-or-later

//! A Graphic EQ's face under a hand. What it sounds like is in `src/nodes/sound/graphiceq.rs`.

#[path = "common/window.rs"]
mod window;

use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use supersilvia::graph::{NodeId, PortRef};
use supersilvia::nodes::sound::graphiceq::{BANDS, KEYS};
use supersilvia::{App, Command};

fn add(h: &mut Harness<'_, App>, slug: &'static str, at: Pos2) -> NodeId {
    let workspace = h.state().graph().default_workspace();
    let app = h.state_mut();
    app.apply(Command::AddNode {
        slug,
        at,
        workspace,
    })
    .unwrap();
    app.end_gesture();
    app.graph().iter().map(|(id, _)| id).max().unwrap()
}

fn face<'a>() -> (Harness<'a, App>, NodeId) {
    let mut h = window::open(vec2(1000.0, 760.0));
    let node = add(&mut h, "graphiceq", Pos2::new(40.0, 30.0));
    h.run_steps(3);
    (h, node)
}

fn faders(h: &Harness<'_, App>, node: NodeId) -> [f32; BANDS + 1] {
    let node = h.state().graph().get(node).unwrap();
    KEYS.map(|key| node.number(key))
}

/// The middle of a fader's lane, so far up it: 0 is its foot and 1 its top.
fn on(h: &Harness<'_, App>, node: NodeId, key: &str, up: f32) -> Pos2 {
    let lane = h
        .get_by_label(&format!("graphiceq{node}.fader.{key}"))
        .rect();
    pos2(lane.center().x, lane.max.y - lane.height() * up)
}

fn press(h: &mut Harness<'_, App>, pos: Pos2, pressed: bool) {
    h.input_mut().events.push(Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
    h.step();
}

fn go(h: &mut Harness<'_, App>, pos: Pos2) {
    h.input_mut().events.push(Event::PointerMoved(pos));
    h.step();
}

/// A stroke through these places.
fn stroke(h: &mut Harness<'_, App>, places: &[Pos2]) {
    go(h, places[0]);
    press(h, places[0], true);
    for at in &places[1..] {
        go(h, *at);
    }
    press(h, places[places.len() - 1], false);
    h.run_steps(2);
}

/// One stroke from the first band to the last is a straight line through them all and one step of
/// undo, and the fader for all of it stays out of it.
#[test]
fn a_stroke_draws_across_the_bands() {
    let (mut h, node) = face();
    let steps = h.state().undo_len();
    let (from, to) = (on(&h, node, "b31", 0.9), on(&h, node, "b16k", 0.1));
    stroke(&mut h, &[from, to, to + vec2(60.0, 0.0)]);
    let got = faders(&h, node);
    assert!(got[0] > 9.0 && got[BANDS - 1] < -9.0, "{got:?}");
    let evenly = got[..BANDS].windows(2).map(|w| w[0] - w[1]);
    let each = (got[0] - got[BANDS - 1]) / 9.0;
    for step in evenly {
        assert!((step - each).abs() < 0.5, "{got:?}");
    }
    assert_eq!(got[BANDS], 0.0);
    assert_eq!(h.state().undo_len(), steps + 1);
    h.state_mut().undo();
    assert_eq!(faders(&h, node), [0.0; BANDS + 1]);
}

/// A cap is taken as it is, a second click puts it back to 0, and Escape puts back a stroke.
#[test]
fn a_cap_is_taken_as_it_is() {
    let (mut h, node) = face();
    let cap = on(&h, node, "b1k", 0.5) + vec2(0.0, 3.0);
    stroke(&mut h, &[cap, cap]);
    assert_eq!(faders(&h, node), [0.0; BANDS + 1], "a press alone");
    stroke(&mut h, &[cap, cap - vec2(0.0, 40.0)]);
    let up = faders(&h, node)[5];
    assert!(up > 3.0, "{up}");

    let steps = h.state().undo_len();
    let (at, down) = (on(&h, node, "b125", 0.5), on(&h, node, "b125", 0.2));
    go(&mut h, at);
    press(&mut h, at, true);
    go(&mut h, down);
    h.step();
    assert!(faders(&h, node)[2] < -3.0);
    h.input_mut().events.push(Event::Key {
        key: Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(2);
    press(&mut h, down, false);
    h.run_steps(2);
    assert_eq!(faders(&h, node)[2], 0.0);
    assert_eq!(h.state().undo_len(), steps);

    let top = on(&h, node, "b1k", 0.9);
    go(&mut h, top);
    // All in one frame: two presses a frame apart are too slow to be a double click here.
    for pressed in [true, false, true, false] {
        h.input_mut().events.push(Event::PointerButton {
            pos: top,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    h.run_steps(2);
    assert_eq!(faders(&h, node)[5], 0.0);
}

/// A shape is picked from the list in one step of undo, and its name goes once a fader is moved. The
/// node is as tall through all of it.
#[test]
fn a_shape_is_picked() {
    let (mut h, node) = face();
    let body = |h: &Harness<'_, App>| h.get_by_label(&format!("graphiceq{node} body")).rect();
    let (was, steps) = (body(&h), h.state().undo_len());
    let click = |h: &mut Harness<'_, App>, part: &str| {
        let at = h
            .get_by_label(&format!("graphiceq{node}.{part}"))
            .rect()
            .center();
        stroke(h, &[at]);
    };
    click(&mut h, "preset");
    assert_eq!(body(&h), was);
    click(&mut h, "preset.smile");
    assert_eq!(faders(&h, node)[0], 5.0);
    assert_eq!(h.state().undo_len(), steps + 1);
    assert_eq!(body(&h), was);
}

/// A fader with a cable in it is the cable's: a stroke goes past it.
#[test]
fn a_cable_has_its_fader() {
    let (mut h, node) = face();
    let number = add(&mut h, "number", Pos2::new(600.0, 30.0));
    let out = h.state().graph().get(number).unwrap().outputs[0].key;
    let (from, to) = (PortRef::new(number, out), PortRef::new(node, "b500"));
    h.state_mut().apply(Command::Connect { from, to }).unwrap();
    h.run_steps(3);
    let (from, to) = (on(&h, node, "b31", 0.9), on(&h, node, "b16k", 0.9));
    stroke(&mut h, &[from, to]);
    let got = faders(&h, node);
    assert_eq!(got[4], 0.0, "{got:?}");
    assert!(got[3] > 9.0 && got[5] > 9.0, "{got:?}");
}
