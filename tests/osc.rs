// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: the OSC In node. What comes out of it for what arrives, by packets handed to the
//! listener with no socket open; the socket is `src/osc/mod.rs`'s own tests'.
//!
//! The listener is the process's, so each test has an address of its own and one test alone
//! presses Learn.

use emath::Pos2;
use supersilvia::graph::{NodeId, PortRef, Value};
use supersilvia::nodes::Edge;
use supersilvia::{App, Command, osc};

const FRAME: f32 = 1.0 / 60.0;

fn node(app: &mut App, address: &str) -> NodeId {
    let workspace = app.graph().default_workspace();
    app.apply(Command::AddNode {
        slug: "oscin",
        at: Pos2::ZERO,
        workspace,
    })
    .unwrap();
    let node = app.graph().iter().map(|(id, _)| id).max().unwrap();
    say(app, node, "address", address);
    app.tick(FRAME);
    node
}

fn say(app: &mut App, node: NodeId, key: &'static str, words: &str) {
    app.apply(Command::SetValue {
        node,
        key,
        value: Value::Text(words.to_string()),
    })
    .unwrap();
}

fn padded(text: &str) -> Vec<u8> {
    let mut out = text.as_bytes().to_vec();
    out.resize((out.len() / 4 + 1) * 4, 0);
    out
}

fn floats(address: &str, values: &[f32]) -> Vec<u8> {
    let mut out = padded(address);
    out.extend(padded(&format!(",{}", "f".repeat(values.len()))));
    out.extend(values.iter().flat_map(|v| v.to_be_bytes()));
    out
}

fn words(address: &str, text: &str) -> Vec<u8> {
    [padded(address), padded(",s"), padded(text)].concat()
}

fn value(app: &App, node: NodeId) -> Option<f64> {
    app.uniform(PortRef::new(node, "value"))
}

fn text(app: &App, node: NodeId) -> String {
    let port = PortRef::new(node, "text");
    app.snapshot().texts.get(&port).expect("text").to_string()
}

fn edges(app: &App, node: NodeId) -> Vec<Edge> {
    app.edges(PortRef::new(node, "event"))
        .iter()
        .map(|e| e.edge)
        .collect()
}

fn press(app: &mut App, node: NodeId, key: &'static str) {
    app.press(PortRef::new(node, key), true);
    app.tick(FRAME);
    app.press(PortRef::new(node, key), false);
}

#[test]
fn a_message_is_a_number_a_list_and_an_event_and_the_last_one_stands() {
    let mut app = App::headless();
    let node = node(&mut app, "test/pad");
    assert_eq!(value(&app, node), Some(0.0));
    osc::arrive(&floats("/test/pad", &[0.25, 0.75]));
    osc::arrive(&floats("/test/other", &[9.0]));
    app.tick(FRAME);
    assert_eq!(value(&app, node), Some(0.25));
    let list = PortRef::new(node, "list");
    assert_eq!(app.snapshot().lists.get(&list), Some(&vec![0.25, 0.75]));
    assert_eq!(edges(&app, node), [Edge::Down, Edge::Up]);

    app.tick(FRAME);
    assert_eq!(value(&app, node), Some(0.25), "it stands");
    assert!(edges(&app, node).is_empty(), "and the event does not");
}

/// A title leaves the number and a number leaves the title.
#[test]
fn words_and_numbers_at_one_address_leave_each_other_alone() {
    let mut app = App::headless();
    let node = node(&mut app, "/test/title");
    osc::arrive(&words("/test/title", "Blue Monday"));
    app.tick(FRAME);
    assert_eq!(text(&app, node), "Blue Monday");
    assert_eq!(edges(&app, node), [Edge::Down, Edge::Up]);
    osc::arrive(&floats("/test/title", &[0.5]));
    app.tick(FRAME);
    assert_eq!(
        (text(&app, node).as_str(), value(&app, node)),
        ("Blue Monday", Some(0.5))
    );
    osc::arrive(&words("/test/title", ""));
    app.tick(FRAME);
    assert_eq!(text(&app, node), "", "no words is no words");
}

/// Every message fires but a 0, which is a button let go. Held, the event is down until the 0,
/// and a pad that only says 1 plays each time.
#[test]
fn a_held_event_is_down_until_a_zero() {
    let mut app = App::headless();
    let node = node(&mut app, "/test/key");
    let at = |app: &mut App, v: f32| {
        osc::arrive(&floats("/test/key", &[v]));
        app.tick(FRAME);
        edges(app, node)
    };
    assert_eq!(at(&mut app, 1.0), [Edge::Down, Edge::Up]);
    assert!(at(&mut app, 0.0).is_empty());

    app.apply(Command::SetOption {
        node,
        key: "fires",
        value: "held".into(),
    })
    .unwrap();
    assert_eq!(at(&mut app, 1.0), [Edge::Down]);
    assert_eq!(at(&mut app, 1.0), [Edge::Up, Edge::Down]);
    assert_eq!(at(&mut app, 0.0), [Edge::Up]);
    assert_eq!(at(&mut app, 1.0), [Edge::Down]);
    say(&mut app, node, "address", "/test/elsewhere");
    app.tick(FRAME);
    assert_eq!(edges(&app, node), [Edge::Up], "nothing is left held");
}

/// Test does what is in its box with nothing sent, and with no address.
#[test]
fn test_says_what_is_in_its_box() {
    let mut app = App::headless();
    let node = node(&mut app, "");
    say(&mut app, node, "message", "0.5");
    press(&mut app, node, "test");
    assert_eq!(value(&app, node), Some(0.5));
    assert_eq!(edges(&app, node), [Edge::Down, Edge::Up]);
    app.tick(FRAME);
    say(&mut app, node, "message", "7 Seconds");
    press(&mut app, node, "test");
    assert_eq!(text(&app, node), "7 Seconds");
    assert_eq!(value(&app, node), Some(0.5));
}

/// Learn writes the address it took into the box, as one step of the undo history.
#[test]
fn learn_writes_the_address_that_moves() {
    let mut app = App::headless();
    let node = node(&mut app, "/test/before");
    app.end_gesture();
    press(&mut app, node, "learn");
    // Another test's messages may be going by: this one's is the last word until it is learned.
    osc::arrive(&floats("/test/learned", &[0.1]));
    app.tick(FRAME);
    app.tick(FRAME);
    let address = app.graph().get(node).unwrap().values.get("address");
    let learned = address.and_then(Value::text).unwrap().to_string();
    assert_ne!(learned, "/test/before");
    app.undo();
    let address = app.graph().get(node).unwrap().values.get("address");
    assert_eq!(address.and_then(Value::text), Some("/test/before"));
}
