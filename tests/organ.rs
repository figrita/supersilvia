// SPDX-License-Identifier: AGPL-3.0-or-later

//! A Drawbar Organ's face under a hand, and a Rotary that is pressed. What they sound like is in
//! `src/nodes/sound/organ/tests.rs` and `src/nodes/sound/rotary.rs`.

#[path = "common/window.rs"]
mod window;

use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use supersilvia::graph::{NodeId, PortRef};
use supersilvia::nodes::sound::organ::{BARS, KEYS, presets};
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
    let mut h = window::open(vec2(1000.0, 860.0));
    let node = add(&mut h, "organ", Pos2::new(40.0, 30.0));
    h.run_steps(3);
    (h, node)
}

fn faders(h: &Harness<'_, App>, node: NodeId) -> [f32; BARS] {
    let node = h.state().graph().get(node).unwrap();
    KEYS.map(|key| node.number(key))
}

/// The middle of a fader's lane, so far down it: 0 is its top and 1 its foot.
fn on(h: &Harness<'_, App>, node: NodeId, key: &str, down: f32) -> Pos2 {
    let lane = h.get_by_label(&format!("organ{node}.fader.{key}")).rect();
    pos2(lane.center().x, lane.min.y + lane.height() * down)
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

/// Drawbars are pulled down. One stroke across them is a line through them all and one step of undo, and Escape
/// puts one back.
#[test]
fn a_stroke_pulls_them_down() {
    let (mut h, node) = face();
    let (was, steps) = (faders(&h, node), h.state().undo_len());
    assert_eq!(was, [8.0, 8.0, 8.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    let (from, to) = (on(&h, node, "bar16", 0.98), on(&h, node, "bar1", 0.05));
    stroke(&mut h, &[from, to]);
    let got = faders(&h, node);
    assert_eq!((got[0], got[BARS - 1]), (8.0, 0.0), "{got:?}");
    for pair in got.windows(2) {
        assert!(pair[0] >= pair[1], "{got:?}");
    }
    assert!((got[4] - 4.0).abs() < 1.0, "{got:?}");
    assert_eq!(h.state().undo_len(), steps + 1);
    h.state_mut().undo();
    assert_eq!(faders(&h, node), was);

    let steps = h.state().undo_len();
    let (at, down) = (on(&h, node, "bar4", 0.18), on(&h, node, "bar4", 0.7));
    go(&mut h, at);
    press(&mut h, at, true);
    go(&mut h, down);
    h.step();
    assert!(faders(&h, node)[3] > 3.0);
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
    assert_eq!(faders(&h, node), was);
    assert_eq!(h.state().undo_len(), steps);
}

/// A drawbar with a cable in it is the cable's: a stroke goes past it.
#[test]
fn a_cable_has_its_drawbar() {
    let (mut h, node) = face();
    let number = add(&mut h, "number", Pos2::new(600.0, 30.0));
    let out = h.state().graph().get(number).unwrap().outputs[0].key;
    let (from, to) = (PortRef::new(number, out), PortRef::new(node, "bar2"));
    h.state_mut().apply(Command::Connect { from, to }).unwrap();
    h.run_steps(3);
    let (from, to) = (on(&h, node, "bar16", 0.97), on(&h, node, "bar1", 0.97));
    stroke(&mut h, &[from, to]);
    let mut all = [8.0; BARS];
    all[5] = 0.0;
    assert_eq!(faders(&h, node), all);
}

/// Every organ, the list of presets and back: the node is as tall through all of it, and a preset is one step of undo.
#[test]
fn the_face_keeps_its_height() {
    let (mut h, node) = face();
    let body = |h: &Harness<'_, App>| h.get_by_label(&format!("organ{node} body")).rect();
    let was = body(&h);
    let click = |h: &mut Harness<'_, App>, part: &str| {
        let name = format!("organ{node}.{part}");
        let at = h.get_by_label(&name).rect().center();
        stroke(h, &[at]);
    };
    let option = |h: &Harness<'_, App>, key: &str| {
        let node = h.state().graph().get(node).unwrap();
        node.option(key).to_owned()
    };
    for kind in ["transistor", "combo"] {
        h.state_mut()
            .apply(Command::SetOption {
                node,
                key: "type",
                value: kind.into(),
            })
            .unwrap();
        h.run_steps(2);
        assert_eq!(body(&h), was, "{kind}");
    }
    h.state_mut().end_gesture();
    let steps = h.state().undo_len();
    click(&mut h, "preset");
    assert_eq!(body(&h), was);
    click(&mut h, "preset.gospel");
    assert_eq!(faders(&h, node), [8.0; BARS]);
    assert_eq!(option(&h, "type"), "tonewheel");
    assert_eq!(h.state().undo_len(), steps + 1);
    let is = presets::of(h.state().graph().get(node).unwrap());
    assert_eq!(is.map(|place| presets::NAMES[place].0), Some("gospel"));
}

/// Switch goes to Fast and from there to Slow, and Stop stops: by a hand or down a cable, and the row says so.
#[test]
fn a_rotary_is_switched_by_a_press() {
    let mut app = App::headless();
    let workspace = app.graph().default_workspace();
    let mut add = |slug| {
        app.apply(Command::AddNode {
            slug,
            at: Pos2::ZERO,
            workspace,
        })
        .unwrap();
        app.graph().iter().map(|(id, _)| id).max().unwrap()
    };
    let (rotary, button) = (add("rotary"), add("button"));
    let (from, to) = (
        PortRef::new(button, "trigger"),
        PortRef::new(rotary, "switch"),
    );
    app.apply(Command::Connect { from, to }).unwrap();
    let mut press = |port: PortRef| {
        for is_down in [true, false] {
            app.press(port, is_down);
            for _ in 0..4 {
                app.push_inputs();
                app.publish_plan();
                app.tick(1.0 / 60.0);
            }
        }
        let node = app.graph().get(rotary).unwrap();
        node.option("speed").to_owned()
    };
    let (cabled, halt) = (PortRef::new(button, "press"), PortRef::new(rotary, "halt"));
    assert_eq!(press(cabled), "fast");
    assert_eq!(press(cabled), "slow");
    assert_eq!(press(halt), "stop");
    assert_eq!(press(to), "fast");
}
