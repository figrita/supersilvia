// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 2: the menu bar's own help — undo by name, the Undo History, the keyboard shortcuts
//! window, a greyed entry's reason, the editor's zoom, the Nodes button's keys and the Example
//! Library, and the windows `Escape` closes — driven
//! headless through the accessibility tree, as `tests/ui.rs` drives the rest.
//!
//! No test here takes a snapshot, so no harness reaches the GPU: kittest's lazy renderer is
//! never asked for a frame. `step()` only, never `run()`, for the reason `tests/ui.rs` gives.

use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use emath::Pos2;
use supersilvia::graph::{ControlValue, WorkspaceKind};
use supersilvia::project::Active;
use supersilvia::{App, Command};

fn app(cc: &mut eframe::CreationContext<'_>) -> App {
    supersilvia::video::ndi::pretend_missing(true);
    supersilvia::platform::syphon::pretend_unavailable(true);
    supersilvia::video::hardware::pretend(Some(supersilvia::video::hardware::StandIn::Works));
    App::new(cc, supersilvia::preferences::Store::in_memory())
}

fn harness<'a>() -> Harness<'a, App> {
    let mut h = Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .build_eframe(app);
    h.step();
    h
}

/// Open a menu on the bar, past its sizing pass.
fn open(h: &mut Harness<'_, App>, menu: &str) {
    h.get_by_label(menu).click();
    h.run_steps(2);
}

/// A key with these modifiers held, and a frame to answer it.
fn chord(h: &mut Harness<'_, App>, modifiers: egui::Modifiers, key: egui::Key) {
    h.input_mut().events.push(egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    });
    h.run_steps(2);
}

/// A checkerboard on the workspace showing, through the bus.
fn checkerboard(h: &mut Harness<'_, App>) -> supersilvia::graph::NodeId {
    let workspace = h
        .state()
        .active_workspace()
        .expect("a workspace is showing");
    h.state_mut()
        .apply(Command::AddNode {
            slug: "checkerboard",
            at: Pos2::new(40.0, 40.0),
            workspace,
        })
        .unwrap();
    h.run_steps(2);
    h.state()
        .graph()
        .iter()
        .map(|(id, _)| id)
        .max()
        .expect("just added")
}

/// The project tab wears a dot while there is something to save, in room the tab has without
/// it, and a Save says it saved, by the project's name, and takes the dot away.
#[test]
fn a_save_says_so_and_unsaved_work_wears_a_dot() {
    let mut h = harness();
    let base = std::env::temp_dir().join(format!("ssv-menus-{}-friday", std::process::id()));
    std::fs::remove_dir_all(&base).ok();
    h.state_mut().new_project(base.clone());
    h.run_steps(2);
    let mark = supersilvia::ui::tabs::UNSAVED;
    let tab = h.get_by_label("tab project").rect();
    assert!(h.query_by_label(mark).is_none());

    checkerboard(&mut h);
    assert!(
        h.query_by_label(mark).is_some(),
        "nothing says it is unsaved"
    );
    assert_eq!(h.get_by_label("tab project").rect(), tab, "the tab moved");

    chord(&mut h, egui::Modifiers::COMMAND, egui::Key::S);
    let name = base.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(h.state().toast(), Some(&*format!("Saved {name}")));
    assert!(h.query_by_label(mark).is_none());
    std::fs::remove_dir_all(&base).ok();
}

/// `Escape` closes the front one of Shortcuts, Preferences, Undo History, About and Licences, one a
/// press, and leaves the selection until they are gone; a menu open over them takes the key first.
#[test]
fn escape_closes_the_front_window_before_it_clears_the_selection() {
    use supersilvia::ui::placed::{ABOUT, LICENCES, PREFERENCES, SHORTCUTS, UNDO_HISTORY};

    let mut h = harness();
    let node = checkerboard(&mut h);
    h.state_mut().select_only(&[node]);
    let escape = |h: &mut Harness<'_, App>| {
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
    };
    let up = |h: &Harness<'_, App>, title: &str| {
        h.ctx.memory(|m| {
            m.areas().is_visible(&egui::LayerId::new(
                egui::Order::Middle,
                egui::Id::new(title),
            ))
        })
    };
    open(&mut h, "Edit");
    h.get_by_label("Undo History…").click();
    h.run_steps(3);
    open(&mut h, "Help");
    h.get_by_label_contains("Keyboard shortcuts…").click();
    h.run_steps(3);
    assert!(up(&h, UNDO_HISTORY) && up(&h, SHORTCUTS));

    open(&mut h, "Edit");
    escape(&mut h);
    assert!(up(&h, UNDO_HISTORY) && up(&h, SHORTCUTS), "the menu's key");

    escape(&mut h);
    assert!(!up(&h, SHORTCUTS), "the front one");
    assert!(up(&h, UNDO_HISTORY), "and only that one");
    escape(&mut h);
    assert!(!up(&h, UNDO_HISTORY));
    assert_eq!(h.state().canvas_selection(), [node]);
    escape(&mut h);
    assert!(h.state().canvas_selection().is_empty());

    chord(&mut h, egui::Modifiers::COMMAND, egui::Key::Comma);
    if !up(&h, PREFERENCES) {
        open(&mut h, "Edit");
        h.get_by_label("Preferences…").click();
        h.run_steps(3);
    }
    assert!(up(&h, PREFERENCES));
    escape(&mut h);
    assert!(!up(&h, PREFERENCES));

    for (item, title) in [("About supersilvia", ABOUT), ("Licences", LICENCES)] {
        open(&mut h, "Help");
        h.get_by_label_contains(item).click();
        h.run_steps(3);
        assert!(up(&h, title), "{title}");
        escape(&mut h);
        assert!(!up(&h, title), "{title}");
    }
}

/// The crossfader is under the pointer for the whole of a drag, from anywhere on its track to
/// past its ends, and `Escape` puts it back.
#[test]
fn the_crossfader_follows_the_pointer() {
    let mut h = harness();
    let fade = h.get_by_label("A / B balance -1.00").rect();
    // The track is what lies between the two caps.
    let cap = supersilvia::ui::number::BUTTON_WIDTH;
    let (left, width) = (fade.left() + cap, fade.width() - cap * 2.0);
    let at = |share: f32| Pos2::new(left + width * share, fade.center().y);
    let event = |h: &mut Harness<'_, App>, pos, pressed| {
        h.input_mut().events.push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    };
    let travel = |h: &mut Harness<'_, App>, pos| {
        h.input_mut().events.push(egui::Event::PointerMoved(pos));
        h.run_steps(2);
    };
    travel(&mut h, at(0.1));
    event(&mut h, at(0.1), true);
    for share in [0.3, 0.75, 0.5, 0.9] {
        travel(&mut h, at(share));
        let want = share * 2.0 - 1.0;
        let is = h.state().mixer().balance;
        assert!((is - want).abs() < 0.02, "at {share}: {is}, not {want}");
    }
    travel(&mut h, at(1.2));
    assert_eq!(h.state().mixer().balance, 1.0);
    travel(&mut h, at(0.95));
    assert!(
        h.state().mixer().balance < 0.95,
        "it leaves the end at once"
    );
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert_eq!(h.state().mixer().balance, -1.0, "put back");
    event(&mut h, at(0.95), false);
}

/// The place of an example in the list by its title.
fn example(title: &str) -> usize {
    supersilvia::examples::EXAMPLES
        .iter()
        .position(|e| e.title == title)
        .expect("an example of that title")
}

/// An example's Output is in view as it opens, however long its strip is, and is on deck A
/// where A is free. Where an example has an Output that another node reads and one that
/// nothing does, it is the last.
#[test]
fn an_example_opens_on_its_output_and_shows_it() {
    use supersilvia::ui::canvas::Layouts;
    for title in ["Your first patch", "Render once, read twice"] {
        let mut h = harness();
        h.state_mut().add_example(example(title));
        h.run_steps(3);
        let app = h.state();
        let output = app.mixer().a.expect("its Output is on A");
        assert!(
            !app.graph()
                .connections()
                .iter()
                .any(|c| c.from.node == output)
        );
        let (view, origin) = (app.canvas_transform(), app.canvas_origin());
        let node = Layouts::one(app.graph(), output).find(output).unwrap().rect;
        let left = view.to_screen(origin, node.min).x;
        let right = view.to_screen(origin, node.max).x;
        assert!(
            left >= origin.x && right <= origin.x + app.canvas_width(),
            "{title}: {left}..{right} of {}",
            app.canvas_width()
        );
        assert_eq!(app.toast(), Some(&*format!("Added {title}, showing on A")));
    }
}

/// An example that arrives while deck A is in use leaves the mix as it is and offers itself
/// in its toast.
#[test]
fn an_example_leaves_a_mix_in_use_alone_and_offers_show_on_a() {
    let mut h = harness();
    h.state_mut().add_example(example("Your first patch"));
    h.run_steps(2);
    let playing = h.state().mixer().a.expect("on A");
    h.state_mut().add_example(example("A second Output"));
    h.run_steps(3);
    assert_eq!(h.state().mixer().a, Some(playing), "the mix is untouched");
    assert_eq!(h.state().toast(), Some("Added A second Output"));

    h.get_by_label(supersilvia::app::SHOW_ON_A).click();
    h.run_steps(2);
    let here = h.state().active_workspace().unwrap();
    assert_eq!(h.state().mixer().a, h.state().graph().shown_output(here));
    assert_ne!(h.state().mixer().a, Some(playing));
    assert!(
        h.query_by_label(supersilvia::app::SHOW_ON_A).is_none(),
        "the offer is taken"
    );
}

/// Edit's Undo says what it would take back, and `Ctrl+Z` says what it took back in a toast
/// with nothing to go to when the change is in view.
#[test]
fn undo_says_what_it_takes_back() {
    let mut h = harness();
    checkerboard(&mut h);
    open(&mut h, "Edit");
    assert!(
        h.query_by_label_contains("Undo Add Checkerboard").is_some(),
        "Edit ▸ Undo names the step"
    );
    h.key_press(egui::Key::Escape);
    h.run_steps(2);

    chord(&mut h, egui::Modifiers::COMMAND, egui::Key::Z);
    assert!(h.state().graph().is_empty());
    assert_eq!(h.state().toast(), Some("Undid Add Checkerboard"));
    assert_eq!(
        h.state().toast_goes(),
        None,
        "the workspace is the one showing"
    );
    assert!(h.query_by_label("go").is_none());

    chord(
        &mut h,
        egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
        egui::Key::Z,
    );
    assert_eq!(h.state().graph().len(), 1);
    assert_eq!(h.state().toast(), Some("Redid Add Checkerboard"));
}

/// An undo whose change is on another workspace says so with a ▸ go, and the go opens that
/// workspace on the node.
#[test]
fn an_undo_on_another_workspace_goes_there() {
    let mut h = harness();
    let node = checkerboard(&mut h);
    let home = h.state().active_workspace().unwrap();
    h.state_mut()
        .apply(Command::SetControl {
            node,
            key: "frequency",
            value: ControlValue::Float(4.0),
        })
        .unwrap();
    h.state_mut().end_gesture();
    h.state_mut()
        .apply(Command::AddWorkspace {
            name: "Elsewhere".to_owned(),
            kind: WorkspaceKind::Video,
            layout: supersilvia::graph::LayoutMode::default(),
            seed: supersilvia::command::Seed::Empty,
        })
        .unwrap();
    let elsewhere = h.state().graph().workspaces().last().unwrap().id;
    h.state_mut().open_workspace(elsewhere);
    h.run_steps(2);
    // Undo the new workspace, then the knob on the one left behind.
    chord(&mut h, egui::Modifiers::COMMAND, egui::Key::Z);
    h.state_mut().activate(Active::Project);
    h.run_steps(2);
    chord(&mut h, egui::Modifiers::COMMAND, egui::Key::Z);
    assert_eq!(
        h.state().toast(),
        Some("Undid Change Checkerboard Frequency")
    );
    h.run_steps(2);
    h.get_by_label("go").click();
    h.run_steps(2);
    assert_eq!(h.state().active(), Active::Workspace(home));
    assert_eq!(
        h.state().toasts(),
        ["Undid New workspace Elsewhere"],
        "the toast went with the go, and the undo before it still stands"
    );
}

/// Edit ▸ Undo History… lists the steps by name, and a click on one walks the ring to it.
#[test]
fn the_undo_history_goes_to_a_step() {
    let mut h = harness();
    let node = checkerboard(&mut h);
    h.state_mut()
        .apply(Command::RemoveNodes(vec![node]))
        .unwrap();
    h.run_steps(2);
    open(&mut h, "Edit");
    h.get_by_label_contains("Undo History").click();
    h.run_steps(3);
    assert!(h.query_by_label("Undo History").is_some(), "the window");
    assert!(h.query_by_label_contains("1  Add Checkerboard").is_some());
    assert!(
        h.query_by_label_contains("2  Delete Checkerboard")
            .is_some()
    );

    h.get_by_label_contains("0  Start").click();
    h.run_steps(2);
    assert!(h.state().graph().is_empty(), "back before the add");
    assert_eq!(h.state().undo_len(), 0);
    assert_eq!(
        h.state().toast(),
        Some("Undid 2 steps, through Add Checkerboard")
    );

    h.get_by_label_contains("1  Add Checkerboard").click();
    h.run_steps(2);
    assert_eq!(h.state().graph().len(), 1, "forward to the add");
    assert_eq!(h.state().undo_len(), 1);
}

/// Help ▸ Keyboard shortcuts… and `F1` open the one window, grouped where the keys are
/// answered, and its ✕ closes it.
#[test]
fn the_shortcuts_window_opens_from_help_and_f1() {
    let mut h = harness();
    open(&mut h, "Help");
    h.get_by_label_contains("Keyboard shortcuts…").click();
    h.run_steps(3);
    assert!(h.query_by_label("Keyboard shortcuts").is_some());
    for group in supersilvia::ui::shortcuts::TABLE {
        assert!(
            h.query_by_label(group.title).is_some(),
            "{} is a group in the window",
            group.title
        );
    }
    assert!(
        h.query_by_label("Hide the editor, leaving the mix")
            .is_some()
    );
    h.get_by_label("Close window").click();
    h.run_steps(2);
    assert!(h.query_by_label("Keyboard shortcuts").is_none(), "closed");

    chord(&mut h, egui::Modifiers::NONE, egui::Key::F1);
    h.step();
    assert!(
        h.query_by_label("Keyboard shortcuts").is_some(),
        "F1 opens it"
    );
}

/// A greyed-out entry says why on its hover.
#[test]
fn a_greyed_entry_says_why_on_hover() {
    let mut h = harness();
    open(&mut h, "Edit");
    h.get_by_label_contains("Paste").hover();
    h.run_steps(4);
    assert!(
        h.query_by_label_contains(supersilvia::ui::menu::why::EMPTY_CLIPBOARD)
            .is_some(),
        "Paste says the clipboard is empty"
    );
}

/// View's zoom entries zoom the canvas and leave the editor's own size, egui's zoom factor,
/// alone: that is the interface size's.
#[test]
fn view_zooms_the_canvas() {
    let mut h = harness();
    open(&mut h, "View");
    h.get_by_label_contains("Zoom in").click();
    h.run_steps(2);
    let zoom = h.state().canvas_transform().zoom;
    assert!((zoom - 1.25).abs() < 1e-3, "{zoom}");
    assert!((h.ctx.zoom_factor() - 1.0).abs() < 1e-3);
    open(&mut h, "View");
    h.get_by_label_contains("Actual size").click();
    h.run_steps(2);
    assert!((h.state().canvas_transform().zoom - 1.0).abs() < 1e-3);
}

/// The Nodes button's hover gives the two keys that reach the library without it.
#[test]
fn the_nodes_button_names_its_keys() {
    let mut h = harness();
    h.get_by_label("Nodes").hover();
    h.run_steps(4);
    assert!(
        h.query_by_label_contains("N opens this menu; / searches it")
            .is_some()
    );
}

/// Help ▸ Example Library ▸ Getting started ▸ Your first patch adds that example to the
/// project on screen as a tab of its own, and shows it: a strip, arranged for the strip this
/// window has.
#[test]
fn an_example_from_help_is_a_tab_of_its_own_and_showing() {
    let mut h = harness();
    let root = h.state().project().root().to_path_buf();
    let before = h.state().graph().workspaces().len();
    open(&mut h, "Help");
    h.get_by_label("Example Library").click();
    h.run_steps(2);
    h.get_by_label("Getting started").click();
    h.run_steps(2);
    h.get_by_label("Your first patch").click();
    h.run_steps(2);

    let id = h
        .state()
        .active_workspace()
        .expect("a workspace is showing");
    assert_eq!(
        h.state().graph().workspace(id).map(|w| w.name.as_str()),
        Some("Your first patch"),
        "the example is the tab showing"
    );
    assert_eq!(h.state().graph().workspaces().len(), before + 1);
    assert_eq!(
        h.state().project().root(),
        root,
        "in the project that was open"
    );
    assert!(
        h.query_by_label("tab Your first patch").is_some(),
        "its tab is on the bar"
    );

    let graph = h.state().graph();
    assert_eq!(graph.layout_of(id), supersilvia::graph::LayoutMode::Linear);
    let Some(Command::AddExample { height, .. }) = h.state().history().last().cloned() else {
        panic!("the last step adds the example: {:?}", h.state().history());
    };
    assert!(
        height > 0.0 && height < 900.0,
        "the strip's height in this window, under the rail: {height}"
    );
    let placed = supersilvia::ui::layout::arrange(graph, id, height);
    assert!(
        placed
            .iter()
            .all(|(node, at)| graph.get(*node).map(|n| n.pos) == Some(*at)),
        "where Auto-arrange puts it"
    );
}
