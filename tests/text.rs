// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: text between nodes. What a text input reads with and without a cable, what may be
//! cabled to what, and that words nobody changed are not published again.

use emath::Pos2;
use std::sync::Arc;
use supersilvia::graph::{ConnectError, NodeId, PortRef, Value};
use supersilvia::nodes;
use supersilvia::{App, Command};

const FRAME: f32 = 1.0 / 60.0;

fn add(app: &mut App, slug: &'static str) -> NodeId {
    let workspace = app.graph().default_workspace();
    app.apply(Command::AddNode {
        slug,
        at: Pos2::ZERO,
        workspace,
    })
    .unwrap();
    app.graph().iter().map(|(id, _)| id).max().unwrap()
}

fn cable(app: &mut App, from: (NodeId, &'static str), to: (NodeId, &'static str)) {
    app.apply(Command::Connect {
        from: PortRef::new(from.0, from.1),
        to: PortRef::new(to.0, to.1),
    })
    .unwrap();
}

fn say(app: &mut App, node: NodeId, key: &'static str, words: &str) {
    app.apply(Command::SetValue {
        node,
        key,
        value: Value::Text(words.to_string()),
    })
    .unwrap();
}

fn text(app: &App, node: NodeId) -> Arc<str> {
    let port = PortRef::new(node, "text");
    Arc::clone(app.snapshot().texts.get(&port).expect("a text output"))
}

/// A text input reads its own box until a cable is plugged in, then the cable, and the box
/// again once it is pulled: the typed words are kept all the while.
#[test]
fn a_cable_stands_in_for_the_typed_words_and_gives_them_back() {
    let mut app = App::headless();
    let (from, to) = (add(&mut app, "textvalue"), add(&mut app, "textvalue"));
    say(&mut app, from, "words", "arriving");
    say(&mut app, to, "words", "typed");
    app.tick(FRAME);
    assert_eq!(*text(&app, to), *"typed");

    cable(&mut app, (from, "text"), (to, "words"));
    app.tick(FRAME);
    assert_eq!(
        *text(&app, to),
        *"arriving",
        "the same frame it is published"
    );

    say(&mut app, from, "words", "");
    app.tick(FRAME);
    assert_eq!(
        *text(&app, to),
        *"",
        "no words is no words, not the typed ones"
    );

    app.apply(Command::Disconnect {
        to: PortRef::new(to, "words"),
    })
    .unwrap();
    app.tick(FRAME);
    assert_eq!(*text(&app, to), *"typed");
}

/// Text goes into text and nowhere else, and nothing else goes into text. A cable on a text
/// input takes the place of the one before it, and a loop of text is refused.
#[test]
fn text_connects_to_text_alone() {
    let mut app = App::headless();
    let words = add(&mut app, "textvalue");
    let into = PortRef::new(words, "words");
    for (slug, key) in [
        ("number", "output"),
        ("color", "output"),
        ("checkerboard", "output"),
        ("range", "list"),
        ("sphere", "solid"),
    ] {
        let node = add(&mut app, slug);
        let from = PortRef::new(node, key);
        assert!(
            matches!(
                app.graph().can_connect(from, into),
                Err(ConnectError::TypeMismatch { .. })
            ),
            "{slug}"
        );
    }
    let button = add(&mut app, "button");
    let event = nodes::find("button").unwrap().outputs[0].key;
    assert!(
        app.graph()
            .can_connect(PortRef::new(button, event), into)
            .is_err()
    );

    let from = PortRef::new(words, "text");
    for (slug, key) in [("number", "value"), ("contrast", "input"), ("get", "list")] {
        let node = add(&mut app, slug);
        assert!(
            matches!(
                app.graph().can_connect(from, PortRef::new(node, key)),
                Err(ConnectError::TypeMismatch { .. })
            ),
            "{slug}"
        );
    }

    let (second, third) = (add(&mut app, "textvalue"), add(&mut app, "textvalue"));
    cable(&mut app, (words, "text"), (third, "words"));
    cable(&mut app, (second, "text"), (third, "words"));
    assert_eq!(
        app.graph().source_of(PortRef::new(third, "words")),
        Some(PortRef::new(second, "text"))
    );
    assert!(matches!(
        app.graph()
            .can_connect(PortRef::new(third, "text"), PortRef::new(second, "words")),
        Err(ConnectError::WouldCycle { .. })
    ));
}

/// The same words published again are the same string, so a still patch makes none.
#[test]
fn words_nobody_changed_are_published_once() {
    let mut app = App::headless();
    let node = add(&mut app, "textvalue");
    say(&mut app, node, "words", "still");
    app.tick(FRAME);
    let first = text(&app, node);
    for _ in 0..5 {
        app.tick(FRAME);
    }
    assert!(Arc::ptr_eq(&first, &text(&app, node)));
}

/// A number let go over a text input is offered Format, which starts as the number alone; its
/// template then says what is written round it, and may itself arrive on a cable.
#[test]
fn a_number_becomes_text_through_format() {
    use supersilvia::graph::{ControlValue, PortDef, PortType};
    let rows = nodes::bridges(PortType::UniformNumber, &PortDef::new("", PortType::Text));
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].label, rows[0].def.slug), ("Format", "format"));

    let mut app = App::headless();
    let (number, format) = (add(&mut app, "number"), add(&mut app, "format"));
    app.apply(Command::SetControl {
        node: number,
        key: "value",
        value: ControlValue::Float(98.5),
    })
    .unwrap();
    cable(&mut app, (number, "output"), (format, "a"));
    app.tick(FRAME);
    assert_eq!(*text(&app, format), *"98.5");

    let template = add(&mut app, "textvalue");
    say(&mut app, template, "words", "{a:0} bpm");
    cable(&mut app, (template, "text"), (format, "template"));
    app.tick(FRAME);
    assert_eq!(*text(&app, format), *"98 bpm");
}

/// Pick Line steps through its lines with a number, and the lines may arrive on a cable too.
#[test]
fn a_number_picks_a_line() {
    use supersilvia::graph::ControlValue;
    let mut app = App::headless();
    let (number, pick) = (add(&mut app, "number"), add(&mut app, "pickline"));
    say(&mut app, pick, "lines", "one\ntwo\nthree");
    cable(&mut app, (number, "output"), (pick, "index"));
    let at = |app: &mut App, index: f32| {
        app.apply(Command::SetControl {
            node: number,
            key: "value",
            value: ControlValue::Float(index),
        })
        .unwrap();
        app.tick(FRAME);
        text(app, pick)
    };
    let said: Vec<_> = [0.0, 1.0, 2.0, 3.0]
        .iter()
        .map(|i| at(&mut app, *i))
        .collect();
    assert_eq!(said, ["one", "two", "three", "one"].map(Arc::from));

    let lines = add(&mut app, "textvalue");
    say(&mut app, lines, "words", "uno\ndos");
    cable(&mut app, (lines, "text"), (pick, "lines"));
    assert_eq!(*at(&mut app, 1.0), *"dos");
}
