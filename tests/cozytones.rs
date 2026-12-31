// SPDX-License-Identifier: AGPL-3.0-or-later

//! A Cozy Tones' face: its list of tones, and what is set under its pictures. What it sounds like is
//! `src/nodes/sound/cozytones/tests.rs`.

#[path = "common/window.rs"]
mod window;

use eframe::egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use supersilvia::graph::NodeId;
use supersilvia::{App, Command};

fn face<'a>() -> (Harness<'a, App>, NodeId) {
    let mut h = window::open(vec2(900.0, 760.0));
    let on = h.state().graph().default_workspace();
    let app = h.state_mut();
    app.apply(Command::AddNode {
        slug: "cozytones",
        at: Pos2::new(40.0, 30.0),
        workspace: on,
    })
    .unwrap();
    app.end_gesture();
    let node = app.graph().iter().map(|(id, _)| id).max().unwrap();
    h.run_steps(3);
    (h, node)
}

fn click(h: &mut Harness<'_, App>, name: &str) {
    let pos = h.get_by_label(name).rect().center();
    h.input_mut().events.push(Event::PointerMoved(pos));
    for pressed in [true, false] {
        h.input_mut().events.push(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    h.run_steps(2);
}

/// A tone is picked from the list or by the arrows, each one step of undo, and keeps the setting and
/// the faults the node has. The node is as tall through all of it.
#[test]
fn a_tone_is_picked_and_undone() {
    let (mut h, node) = face();
    let name = |part: &str| format!("cozytones{node}.{part}");
    let body = |h: &Harness<'_, App>| h.get_by_label(&format!("cozytones{node} body")).rect();
    let option = |h: &Harness<'_, App>, key: &str| {
        let node = h.state().graph().get(node).unwrap();
        node.option(key).to_owned()
    };
    let (was, steps) = (body(&h), h.state().undo_len());
    click(&mut h, &name("preset"));
    assert!(h.query_by_label_contains(&name("battery")).is_none());
    assert_eq!(body(&h), was);
    click(&mut h, &name("preset.vibraphone"));
    assert_eq!(option(&h, "tone"), "vibraphone");
    assert_eq!(h.state().undo_len(), steps + 1);
    assert!(h.query_by_label_contains(&name("battery")).is_some());
    assert_eq!(body(&h), was);
    h.state_mut().undo();
    h.run_steps(2);
    assert_eq!(option(&h, "tone"), "piano");
    click(&mut h, &name("previousPreset"));
    assert_eq!(option(&h, "tone"), "cosmicTone");
    click(&mut h, &name("nextPreset"));
    assert_eq!(option(&h, "tone"), "piano");
}

/// Everything on the face is inside the node, and no two things are over one another.
#[test]
fn it_all_fits() {
    let (h, node) = face();
    let body = h.get_by_label(&format!("cozytones{node} body")).rect();
    let mut all = Vec::new();
    for part in ["touch", "battery", "speaker", "crosstalk"] {
        let name = format!("cozytones{node}.{part} ");
        let rect = h.get_by_label_contains(&name).rect();
        assert!(body.contains_rect(rect), "{part}");
        all.push(rect);
    }
    for (i, a) in all.iter().enumerate() {
        assert!(all[..i].iter().all(|b| !a.intersects(*b)), "{i}");
    }
}
