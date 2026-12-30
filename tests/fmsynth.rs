// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 2: the FM Synth's face under a hand. What it plays is tested beside it, in
//! `src/nodes/sound/fmsynth/tests.rs`.

#[path = "common/window.rs"]
mod window;

use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use supersilvia::graph::NodeId;
use supersilvia::nodes::sound::fmsynth::presets::PRESETS;
use supersilvia::nodes::sound::fmsynth::{ALGORITHM, KEYS, LEVEL_AT, PRESET, RATE, WHOLE};
use supersilvia::{App, Command};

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

fn window<'a>() -> (Harness<'a, App>, NodeId) {
    let mut h = window::open(vec2(1100.0, 1000.0));
    let on = h.state().graph().default_workspace();
    let app = h.state_mut();
    app.apply(Command::AddNode {
        slug: "fmsynth",
        at: Pos2::new(60.0, 40.0),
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

fn preset(h: &Harness<'_, App>, node: NodeId) -> String {
    let node = h.state().graph().get(node).unwrap();
    node.option(PRESET).to_owned()
}

/// A preset is picked from the list or by the arrows, writes every number in one step of undo, and
/// the node is as tall whatever its face shows.
#[test]
fn a_preset_is_picked() {
    let (mut h, node) = window();
    let name = |part: &str| format!("fmsynth{node}.{part}");
    let height = |h: &Harness<'_, App>| {
        let body = format!("fmsynth{node} body");
        h.get_by_label(&body).rect().height()
    };
    let tall = height(&h);
    let steps = h.state().undo_len();
    let brass = PRESETS.iter().find(|preset| preset.key == "brass").unwrap();
    click(&mut h, &name("preset"));
    assert_eq!(height(&h), tall);
    assert!(
        h.query_by_label(&name("op1Tab")).is_none(),
        "the list is over it"
    );
    click(&mut h, &name("preset.brass"));
    assert_eq!(h.state().undo_len(), steps + 1);
    assert_eq!(preset(&h, node), "brass");
    for (keys, operator) in KEYS.iter().zip(&brass.patch.operators) {
        for (key, set) in keys.numbers.iter().zip(operator.numbers) {
            assert_eq!(number(&h, node, key), f32::from(set), "{key}");
        }
    }
    click(&mut h, &name("nextPreset"));
    assert_eq!(preset(&h, node), "strings");
    click(&mut h, &name("previousPreset"));
    click(&mut h, &name("pitchTab"));
    assert_eq!(height(&h), tall);
    for _ in 0..3 {
        h.state_mut().undo();
    }
    h.run_steps(2);
    assert_eq!(preset(&h, node), PRESETS[0].key);
    let first = f32::from(PRESETS[0].patch.whole[ALGORITHM]);
    assert_eq!(number(&h, node, WHOLE[ALGORITHM]), first);
}

/// The controls are the picked operator's, picked in the wiring too, and dragging a corner of its
/// envelope moves that one's Rate and Level alone, in one step of undo.
#[test]
fn a_corner_is_dragged() {
    let (mut h, node) = window();
    let name = |part: &str| format!("fmsynth{node}.{part}");
    click(&mut h, &name("wiring3"));
    assert!(h.query_by_label_contains(&name("op3Coarse")).is_some());
    assert!(h.query_by_label_contains(&name("op1Coarse")).is_none());
    let keys = &KEYS[2].numbers;
    let (rate, level) = (keys[RATE + 1], keys[LEVEL_AT + 1]);
    let was = [rate, level].map(|key| number(&h, node, key));
    let others = keys.map(|key| number(&h, node, key));
    let steps = h.state().undo_len();
    let at = h.get_by_label(&name("op3Level2 corner")).rect().center();
    button(&mut h, at, true);
    for i in 1..=6 {
        let to = at + vec2(-2.0, 7.0) * i as f32;
        h.input_mut().events.push(Event::PointerMoved(to));
        h.step();
    }
    button(&mut h, at + vec2(-12.0, 42.0), false);
    h.run_steps(2);
    let now = [rate, level].map(|key| number(&h, node, key));
    assert!(now[0] > was[0], "quicker: {was:?} {now:?}");
    assert!(now[1] < was[1] - 20.0, "lower: {was:?} {now:?}");
    for (key, was) in keys.iter().zip(others) {
        assert!(
            [rate, level].contains(key) || number(&h, node, key) == was,
            "{key}"
        );
    }
    assert_eq!(h.state().undo_len(), steps + 1);
    h.state_mut().undo();
    assert_eq!([rate, level].map(|key| number(&h, node, key)), was);
}

/// However it goes, a drag of a corner is one step of undo, and `Escape` puts it back and leaves none.
#[test]
fn a_corner_is_one_step_or_none() {
    let (mut h, node) = window();
    let [rate, level] = ["op1Rate2", "op1Level2"];
    let is = |h: &Harness<'_, App>| [rate, level].map(|key| number(h, node, key));
    let (was, steps) = (is(&h), h.state().undo_len());
    let corner = format!("fmsynth{node}.{level} corner");
    let at = h.get_by_label(&corner).rect().center();
    // Slowly enough that a pass moves one of the two and not the other.
    let drag = |h: &mut Harness<'_, App>, escapes: bool| {
        button(h, at, true);
        for i in 1..=60 {
            let to = at + vec2(0.7, 0.9) * i as f32;
            h.input_mut().events.push(Event::PointerMoved(to));
            h.step();
        }
        assert_ne!(is(h), was);
        if escapes {
            h.key_press(Key::Escape);
            h.run_steps(2);
            let to = at + vec2(80.0, 70.0);
            h.input_mut().events.push(Event::PointerMoved(to));
            h.step();
        }
        button(h, at + vec2(42.0, 54.0), false);
        h.run_steps(2);
    };
    drag(&mut h, true);
    assert_eq!((is(&h), h.state().undo_len()), (was, steps));
    drag(&mut h, false);
    assert_eq!(h.state().undo_len(), steps + 1);
    h.state_mut().undo();
    assert_eq!(is(&h), was);
}
