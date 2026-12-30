// SPDX-License-Identifier: AGPL-3.0-or-later

//! A Poly Mini's face: its list of presets, and the handles of its pictures.

#[path = "common/window.rs"]
mod window;

use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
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

/// The list opens over the face and closes as a preset is picked, which is one step of undo; the
/// arrows go round; and the node is as tall through all of it.
#[test]
fn a_preset_is_picked_and_undone() {
    let (mut h, node) = face();
    let name = |part: &str| format!("polymini{node}.{part}");
    let body = |h: &Harness<'_, App>| h.get_by_label(&format!("polymini{node} body")).rect();
    let preset = |h: &Harness<'_, App>| {
        let node = h.state().graph().get(node).unwrap();
        node.option("preset").to_owned()
    };
    let (was, steps) = (body(&h), h.state().undo_len());
    let tuned = number(&h, node, "tuned");
    click(&mut h, &name("preset"));
    assert!(h.query_by_label_contains(&name("tuned")).is_none());
    assert_eq!(body(&h), was);
    click(&mut h, &name("preset.sweepPad"));
    h.run_steps(2);
    assert_eq!(preset(&h), "sweepPad");
    assert_ne!(number(&h, node, "tuned"), tuned);
    assert_eq!(h.state().undo_len(), steps + 1);
    assert!(h.query_by_label_contains(&name("tuned")).is_some());
    assert_eq!(body(&h), was);
    h.state_mut().undo();
    h.run_steps(2);
    assert_eq!(
        (preset(&h).as_str(), number(&h, node, "tuned")),
        ("fatBass", tuned)
    );
    click(&mut h, &name("previousPreset"));
    assert_eq!(preset(&h), "metal");
    click(&mut h, &name("nextPreset"));
    assert_eq!(preset(&h), "fatBass");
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

/// `Escape` puts a handle back where the drag found it, and leaves no step of undo.
#[test]
fn escape_puts_a_handle_back() {
    let (mut h, node) = face();
    let steps = h.state().undo_len();
    for (part, keys) in [
        ("filter", ["tuned", "resonance"]),
        ("loudness sustain", ["loudDecay", "loudSustain"]),
    ] {
        let read = |h: &Harness<'_, App>| keys.map(|key| number(h, node, key));
        let was = read(&h);
        let name = format!("polymini{node}.{part} handle");
        let from = h.get_by_label(&name).rect().center();
        button(&mut h, from, true);
        for i in 1..=4 {
            let to = from + vec2(8.0, 6.0) * i as f32;
            h.input_mut().events.push(Event::PointerMoved(to));
            h.step();
        }
        assert_ne!(read(&h), was, "{part}");
        h.key_press(Key::Escape);
        h.run_steps(2);
        assert_eq!(read(&h), was, "{part}");
        let to = from + vec2(50.0, 20.0);
        h.input_mut().events.push(Event::PointerMoved(to));
        h.step();
        button(&mut h, to, false);
        h.run_steps(2);
        assert_eq!(read(&h), was, "{part}: the rest of the press moves nothing");
        assert_eq!(h.state().undo_len(), steps, "{part}");
    }
}

/// Handles in one place are each to be had: the Filter's from above and Loudness' from below, and of
/// one envelope's own the peak from the left.
#[test]
fn handles_in_one_place_are_both_dragged() {
    use supersilvia::graph::ControlValue::Float;
    let (mut h, node) = face();
    let set = |h: &mut Harness<'_, App>, all: &[(&'static str, f32)]| {
        for (key, value) in all {
            let value = Float(*value);
            let set = Command::SetControl { node, key, value };
            h.state_mut().apply(set).unwrap();
        }
        h.state_mut().end_gesture();
        h.run_steps(2);
    };
    let near = [
        ("filterAttack", 0.2),
        ("loudAttack", 0.2),
        ("filterDecay", 0.0),
        ("loudDecay", 0.0),
        ("filterSustain", 1.0),
        ("loudSustain", 1.0),
    ];
    // Where all four are, between the filter's peak and what is under and beside it.
    set(&mut h, &near);
    let name = format!("polymini{node}.filter peak handle");
    let at = h.get_by_label(&name).rect().right_bottom();
    for (off, key, by) in [
        (vec2(-3.0, -3.0), "filterAttack", vec2(20.0, 0.0)),
        (vec2(-3.0, 3.0), "loudAttack", vec2(20.0, 0.0)),
        (vec2(3.0, -3.0), "filterDecay", vec2(20.0, 0.0)),
        (vec2(3.0, 3.0), "loudDecay", vec2(20.0, 0.0)),
    ] {
        set(&mut h, &near);
        let all = near.map(|(key, _)| number(&h, node, key));
        button(&mut h, at + off, true);
        h.input_mut()
            .events
            .push(Event::PointerMoved(at + off + by));
        h.step();
        button(&mut h, at + off + by, false);
        h.run_steps(2);
        for ((one, _), was) in near.into_iter().zip(all) {
            assert_eq!(number(&h, node, one) != was, one == key, "{key}: {one}");
        }
    }
}

/// The widest value of every number is clear of the two buttons at its ends.
#[test]
fn every_number_has_room() {
    use egui_kittest::kittest::NodeT as _;
    use supersilvia::nodes::{declared_range, sound::polymini::NUMBERS};
    use supersilvia::ui::{number::BUTTON_WIDTH, theme};
    let (mut h, node) = face();
    let mut tight = Vec::new();
    for of in NUMBERS {
        // As many digits as it has, on both sides of the point.
        for part in [0.0, 0.52, 0.999, 1.0] {
            let range = declared_range(h.state().graph().get(node).unwrap().def, of.key).unwrap();
            let value = range.min + (range.max - range.min) * part;
            let value = supersilvia::graph::ControlValue::Float(value);
            let set = Command::SetControl {
                node,
                key: of.key,
                value,
            };
            h.state_mut().apply(set).unwrap();
            h.step();
            let name = format!("polymini{node}.{} ", of.key);
            let cell = h.get_by_label_contains(&name);
            let words = cell.accesskit_node().label().unwrap();
            let shown = words[name.len()..].to_owned();
            let room = cell.rect().width() - 2.0 * BUTTON_WIDTH;
            let font = theme::ui_font(theme::FONT_BASE * 0.9);
            let wide = h.ctx.fonts_mut(|fonts| {
                let words = fonts.layout_no_wrap(shown.clone(), font, eframe::egui::Color32::WHITE);
                words.size().x
            });
            if wide > room {
                tight.push(format!("{}: {shown} is {wide} in {room}", of.key));
            }
        }
    }
    assert!(tight.is_empty(), "{tight:#?}");
}
