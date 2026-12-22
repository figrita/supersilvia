// SPDX-License-Identifier: AGPL-3.0-or-later

//! Formula and Color Formula as nodes: what a formula does to the node's own ports, what an
//! edit rebuilds, and that the text survives a file, an undo and a copy. The language's own
//! rules are `src/formula/tests.rs`, and that both sides mean one thing by it is
//! `tests/gpu_nodes.rs`.

use emath::Pos2;
use supersilvia::graph::{ControlValue, Graph, NodeId, PortRef, PortType};
use supersilvia::{App, Command, CommandError, nodes, workspace};

fn shader(app: &App, out: NodeId) -> String {
    let shader =
        supersilvia::compile::wgsl::build(app.graph(), out).expect("the Output is connected");
    assert!(shader.diagnostics.is_empty(), "{:?}", shader.diagnostics);
    shader.source()
}

const KEY: &str = nodes::formula::FORMULA_KEY;

fn added(app: &mut App, slug: &'static str) -> NodeId {
    let workspace = app.graph().default_workspace();
    app.apply(Command::AddNode {
        slug,
        at: Pos2::ZERO,
        workspace,
    })
    .expect("slug is in the registry");
    app.graph().iter().map(|(id, _)| id).max().unwrap()
}

fn write(app: &mut App, node: NodeId, text: &str) {
    app.apply(Command::SetFormula {
        node,
        key: KEY,
        text: text.to_string(),
    })
    .expect("a formula node");
}

fn cable(app: &mut App, from: (NodeId, &'static str), to: (NodeId, &'static str)) {
    app.apply(Command::Connect {
        from: PortRef::new(from.0, from.1),
        to: PortRef::new(to.0, to.1),
    })
    .expect("a cable that fits");
}

fn set(app: &mut App, node: NodeId, key: &'static str, value: f32) {
    app.apply(Command::SetControl {
        node,
        key,
        value: ControlValue::Float(value),
    })
    .unwrap();
}

fn runs(g: &Graph, id: NodeId) -> String {
    let formula = g.get(id).unwrap().formula().expect("a formula node");
    formula.program().source().to_string()
}

fn says(app: &App, id: NodeId) -> Option<String> {
    let formula = app.graph().get(id).unwrap().formula().unwrap();
    formula.fault().map(|f| f.says.clone())
}

fn rate(app: &App, id: NodeId) -> PortType {
    let node = app.graph().get(id).unwrap();
    node.output("output").unwrap().ty
}

/// One number a frame from knobs, exact, and a field as soon as the text asks where it is.
#[test]
fn a_formula_is_a_number_until_it_asks_where_the_pixel_is() {
    let mut app = App::headless();
    let f = added(&mut app, "formula");
    set(&mut app, f, "a", 0.5);
    write(&mut app, f, "r = a * 3\nout2 = r + 1\nr");
    app.tick(1.0 / 60.0);
    assert_eq!(app.uniform(PortRef::new(f, "output")), Some(1.5));
    assert_eq!(app.uniform(PortRef::new(f, "out2")), Some(2.5));
    assert_eq!(app.uniform(PortRef::new(f, "out3")), Some(0.0));
    assert_eq!(rate(&app, f), PortType::UniformNumber);

    write(&mut app, f, "length(x, y) * a");
    assert_eq!(rate(&app, f), PortType::VaryingNumber);
    write(&mut app, f, "a");
    assert_eq!(rate(&app, f), PortType::UniformNumber);
}

/// A list in is a list out, an item at a time, with `item` and `items` its own and `before` the
/// item before's.
#[test]
fn a_list_in_is_a_list_out() {
    let mut app = App::headless();
    let range = added(&mut app, "range");
    let f = added(&mut app, "formula");
    cable(&mut app, (range, "list"), (f, "a"));
    write(
        &mut app,
        f,
        "r = before(r, 0) + 1\nout2 = item\nout3 = items\nout4 = a * 2\nr",
    );
    app.tick(1.0 / 60.0);
    assert_eq!(rate(&app, f), PortType::ListNumber);
    let of = |id, key| app.snapshot().lists[&PortRef::new(id, key)].clone();
    let source = of(range, "list");
    let count = source.len();
    assert!(count > 1);
    let counted: Vec<f64> = (0..count).map(|k| k as f64).collect();
    assert_eq!(of(f, "out2"), counted);
    assert_eq!(
        of(f, "output"),
        counted.iter().map(|k| k + 1.0).collect::<Vec<_>>()
    );
    assert_eq!(of(f, "out3"), vec![count as f64; count]);
    assert_eq!(
        of(f, "out4"),
        source.iter().map(|v| v * 2.0).collect::<Vec<_>>()
    );
}

/// A formula whose node cannot be a field where it stands keeps the last that ran, says why,
/// and takes over once the cable is gone. An undo of the unplugging puts it back to waiting.
#[test]
fn a_formula_waits_for_its_cables() {
    for list in [true, false] {
        let mut app = App::headless();
        let other = added(&mut app, if list { "range" } else { "slew" });
        let f = added(&mut app, "formula");
        write(&mut app, f, "a * 2");
        let to = if list {
            cable(&mut app, (other, "list"), (f, "a"));
            PortRef::new(f, "a")
        } else {
            cable(&mut app, (f, "output"), (other, "input"));
            PortRef::new(other, "input")
        };
        let was = rate(&app, f);
        write(&mut app, f, "a * x");
        assert_eq!(runs(app.graph(), f), "a * 2");
        assert_eq!(rate(&app, f), was);
        assert!(says(&app, f).is_some());

        app.apply(Command::Disconnect { to }).unwrap();
        assert_eq!(runs(app.graph(), f), "a * x");
        assert_eq!(says(&app, f), None);
        assert_eq!(rate(&app, f), PortType::VaryingNumber);

        assert!(app.undo());
        assert_eq!(runs(app.graph(), f), "a * 2");
        assert!(says(&app, f).is_some());
    }
}

/// A cable that would make a field or a list of what cannot be one is refused as it is for any
/// other number node.
#[test]
fn a_field_formula_refuses_a_list() {
    let mut app = App::headless();
    let range = added(&mut app, "range");
    let add = added(&mut app, "add");
    let f = added(&mut app, "formula");
    write(&mut app, f, "a * x");
    cable(&mut app, (add, "output"), (f, "a"));
    for to in [PortRef::new(f, "b"), PortRef::new(add, "a")] {
        let from = PortRef::new(range, "list");
        assert!(app.apply(Command::Connect { from, to }).is_err(), "{to:?}");
    }
}

#[test]
fn a_mistake_keeps_the_last_formula_and_a_file_keeps_both() {
    let mut app = App::headless();
    let f = added(&mut app, "formula");
    let c = added(&mut app, "colorformula");
    write(&mut app, f, "a * 2 + x");
    write(&mut app, f, "a * 2 + ");
    write(&mut app, c, "pic1(x, y) * 0.5 // half");
    assert_eq!(runs(app.graph(), f), "a * 2 + x");
    assert_eq!(says(&app, f).as_deref(), Some("The line stops too soon"));

    let g = app.graph();
    let file = workspace::WorkspaceFile::of(g, &g.workspaces()[0], &[f, c].into());
    let text = serde_json::to_string_pretty(&file).unwrap();
    let (back, warnings) = workspace::from_str(&text).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    for id in [f, c] {
        assert_eq!(
            back.get(id).unwrap().formula(),
            app.graph().get(id).unwrap().formula()
        );
    }
    assert_eq!(
        back.get(f).unwrap().output("output").unwrap().ty,
        PortType::VaryingNumber
    );
}

/// Typing is one step: every pause of it goes back together.
#[test]
fn an_edit_is_one_undo_step_and_copies_whole() {
    let mut app = App::headless();
    let f = added(&mut app, "formula");
    let steps = app.undo_len();
    for text in ["a", "a *", "a * 2", "a * 2 + x"] {
        write(&mut app, f, text);
    }
    assert_eq!(app.undo_len(), steps + 1);
    app.apply(Command::Duplicate {
        nodes: vec![f],
        offset: emath::Vec2::ZERO,
    })
    .unwrap();
    let copy = app.graph().iter().map(|(id, _)| id).max().unwrap();
    assert_ne!(copy, f);
    assert_eq!(runs(app.graph(), copy), "a * 2 + x");
    assert_eq!(rate(&app, copy), PortType::VaryingNumber);
    assert!(app.undo());
    assert!(app.undo());
    assert_eq!(runs(app.graph(), f), "a + b");
}

/// A formula goes in by its own command, which checks it; a value of another kind does not go
/// in at all.
#[test]
fn a_formula_is_not_a_plain_value() {
    let mut app = App::headless();
    let f = added(&mut app, "formula");
    let note = added(&mut app, "note");
    let text = supersilvia::graph::Value::Text("a".into());
    let refused =
        |r: Result<(), CommandError>| assert!(matches!(r, Err(CommandError::NoSuchKey(..))));
    refused(app.apply(Command::SetValue {
        node: f,
        key: KEY,
        value: text,
    }));
    refused(app.apply(Command::SetFormula {
        node: note,
        key: "text",
        text: "a".into(),
    }));
}

/// The numbers typed are uniforms, so changing one is the same shader to the letter; changing
/// anything else is another.
#[test]
fn a_number_changed_is_the_same_shader() {
    let mut app = App::headless();
    let c = added(&mut app, "colorformula");
    let out = added(&mut app, "output");
    cable(&mut app, (c, "output"), (out, "input"));
    let mut source = |text: &str| {
        write(&mut app, c, text);
        shader(&app, out)
    };
    let first = source("rgb(sin(x * 3), 0.5, 1)");
    assert_eq!(first, source("rgb(sin(x * 7.25), 0.1, 0) // quicker"));
    assert_ne!(first, source("rgb(cos(x * 3), 0.5, 1)"));
}

/// A picture with no pixels of its own is read at the place asked for, `pixel1` as `pic1`, and
/// one with them through any node that leaves it where it was.
#[test]
fn a_picture_with_no_pixels_is_read_at_the_place() {
    let mut app = App::headless();
    let c = added(&mut app, "colorformula");
    let out = added(&mut app, "output");
    let edge = added(&mut app, "edgedetection");
    let board = added(&mut app, "checkerboard");
    cable(&mut app, (c, "output"), (out, "input"));
    let snaps = |app: &mut App| {
        write(app, c, "pixel1(x + px1, y)");
        let source = shader(app, out);
        (
            source.contains("formulaPixel("),
            source.contains("= 2.0 / f32(textureDimensions("),
        )
    };
    assert_eq!(snaps(&mut app), (false, false), "nothing cabled in");
    cable(&mut app, (board, "output"), (c, "pic1"));
    assert_eq!(snaps(&mut app), (false, false), "a pattern");
    cable(&mut app, (out, "frame"), (c, "pic1"));
    assert_eq!(snaps(&mut app), (true, true), "an Output's frame");
    cable(&mut app, (edge, "output"), (c, "pic1"));
    cable(&mut app, (out, "frame"), (edge, "input"));
    assert_eq!(snaps(&mut app), (true, true), "through Edge Detection");
}

/// Nothing typed reaches the shader: not a name, not a remark, not a string that would close
/// the function it lands in.
#[test]
fn nothing_typed_reaches_the_shader() {
    let mut app = App::headless();
    let c = added(&mut app, "colorformula");
    let out = added(&mut app, "output");
    cable(&mut app, (c, "output"), (out, "input"));
    write(
        &mut app,
        c,
        "zebra = x // } fn main() { loop {} }\nrgb(zebra, 0, 0)",
    );
    let source = shader(&app, out);
    assert!(!source.contains("zebra") && !source.contains("loop {}"));
    write(&mut app, c, "x; } fn f() -> f32 { return 1.0; }");
    assert!(says(&app, c).is_some());
    assert_eq!(shader(&app, out), source);
}

/// A shader that links whatever the box holds: a file can bring a formula that never worked,
/// and one node that cannot compile would take its whole picture with it.
#[test]
fn an_empty_or_broken_formula_still_draws() {
    for (slug, text) in [
        ("formula", ""),
        ("formula", "// nothing"),
        ("formula", "a +"),
        ("colorformula", ""),
        ("colorformula", "pic1("),
        ("colorformula", "(a, 0.2, 0)"),
    ] {
        let mut app = App::headless();
        let f = added(&mut app, slug);
        let ramp = added(&mut app, "cosinegradient");
        let out = added(&mut app, "output");
        if slug == "formula" {
            cable(&mut app, (f, "output"), (ramp, "t"));
            cable(&mut app, (ramp, "output"), (out, "input"));
        } else {
            cable(&mut app, (f, "output"), (out, "input"));
        }
        write(&mut app, f, "0.125");
        let g = app.graph();
        let all = g.iter().map(|(id, _)| id).collect();
        let file = workspace::WorkspaceFile::of(g, &g.workspaces()[0], &all);
        let saved = serde_json::to_string(&file).unwrap();
        let typed = saved.replace("\"0.125\"", &serde_json::to_string(text).unwrap());
        assert_ne!(saved, typed);
        let (back, _) = workspace::from_str(&typed).unwrap();
        let shader = supersilvia::compile::wgsl::build(&back, out).unwrap();
        let module = naga::front::wgsl::parse_str(&shader.source()).expect(text);
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::default(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("{text}: {e:?}"));
    }
}
