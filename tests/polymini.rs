// SPDX-License-Identifier: AGPL-3.0-or-later

//! A Poly Mini's face: its list of voices, and the handles of its pictures.

#[path = "common/window.rs"]
mod window;

use eframe::egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use supersilvia::graph::NodeId;
use supersilvia::{App, Command};

fn face<'a>() -> (Harness<'a, App>, NodeId) {
    let mut h = window::open(vec2(1500.0, 760.0));
    let on = h.state().graph().default_workspace();
    let app = h.state_mut();
    app.apply(Command::AddNode {
        slug: "polymini",
        at: Pos2::new(40.0, 30.0),
        workspace: on,
    })
    .unwrap();
    app.end_gesture();
    let node = app.graph().iter().map(|(id, _)| id).max().unwrap();
    h.run_steps(3);
    (h, node)
}

fn number(h: &Harness<'_, App>, node: NodeId, key: &str) -> f32 {
    h.state().graph().get(node).unwrap().number(key)
}

fn button(h: &mut Harness<'_, App>, pos: Pos2, pressed: bool) {
    h.input_mut().events.push(Event::PointerMoved(pos));
    h.input_mut().events.push(Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
    h.step();
}

fn click(h: &mut Harness<'_, App>, name: &str) {
    let at = h.get_by_label(name).rect().center();
    button(h, at, true);
    button(h, at, false);
    h.step();
}

/// The list opens over the face and closes as a voice is picked, which is one step of undo; the
/// arrows go round; and the node is as tall through all of it.
#[test]
fn a_voice_is_picked_and_undone() {
    let (mut h, node) = face();
    let name = |part: &str| format!("polymini{node}.{part}");
    let body = |h: &Harness<'_, App>| h.get_by_label(&format!("polymini{node} body")).rect();
    let voice = |h: &Harness<'_, App>| {
        let node = h.state().graph().get(node).unwrap();
        node.option("voice").to_owned()
    };
    let (was, steps) = (body(&h), h.state().undo_len());
    let tuned = number(&h, node, "tuned");
    click(&mut h, &name("voice"));
    assert!(h.query_by_label_contains(&name("tuned")).is_none());
    assert_eq!(body(&h), was);
    click(&mut h, &name("voice.sweepPad"));
    h.run_steps(2);
    assert_eq!(voice(&h), "sweepPad");
    assert_ne!(number(&h, node, "tuned"), tuned);
    assert_eq!(h.state().undo_len(), steps + 1);
    assert!(h.query_by_label_contains(&name("tuned")).is_some());
    assert_eq!(body(&h), was);
    h.state_mut().undo();
    h.run_steps(2);
    assert_eq!(
        (voice(&h).as_str(), number(&h, node, "tuned")),
        ("fatBass", tuned)
    );
    click(&mut h, &name("previousVoice"));
    assert_eq!(voice(&h), "metal");
    click(&mut h, &name("nextVoice"));
    assert_eq!(voice(&h), "fatBass");
}

/// A handle writes its two numbers, a whole drag is one step of undo, and a double click puts back
/// what a new node has.
#[test]
fn the_pictures_are_dragged() {
    let (mut h, node) = face();
    for (part, by, keys) in [
        ("filter", vec2(30.0, -25.0), ["tuned", "resonance"]),
        (
            "loudness sustain",
            vec2(20.0, 30.0),
            ["loudDecay", "loudSustain"],
        ),
        (
            "filter sustain",
            vec2(20.0, -20.0),
            ["filterDecay", "filterSustain"],
        ),
    ] {
        let name = format!("polymini{node}.{part} handle");
        let read = |h: &Harness<'_, App>| keys.map(|key| number(h, node, key));
        let (was, steps) = (read(&h), h.state().undo_len());
        let from = h.get_by_label(&name).rect().center();
        button(&mut h, from, true);
        for i in 1..=5 {
            let to = from + by * (i as f32 / 5.0);
            h.input_mut().events.push(Event::PointerMoved(to));
            h.step();
        }
        button(&mut h, from + by, false);
        h.run_steps(2);
        let now = read(&h);
        assert!(now[0] > was[0], "{part} {was:?} {now:?}");
        assert_eq!(now[1] > was[1], by.y < 0.0, "{part} {was:?} {now:?}");
        assert_eq!(h.state().undo_len(), steps + 1, "{part}");
        let there = h.get_by_label(&name).rect().center();
        assert!(
            (there - from - by).length() < 9.0,
            "{part} follows the hand"
        );
        for pressed in [true, false, true, false] {
            h.input_mut().events.push(Event::PointerButton {
                pos: there,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
        }
        h.run_steps(2);
        assert_eq!(read(&h), was, "{part}");
    }
}
