// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: an automation row. It is made of a number of a patch in one step, moves it wherever
//! the timeline is, and is in the project's file, in a copy of its timeline and in what leaves the
//! project.

mod common;

use common::{add_on, connect};
use supersilvia::graph::{ControlRange, ControlValue, NodeId, PortRef, Value};
use supersilvia::graph::{WorkspaceId, WorkspaceKind};
use supersilvia::nodes::automationrow::{KEYS, VALUE};
use supersilvia::project::Active;
use supersilvia::timeline::automation::Automation;
use supersilvia::timeline::curve::{Curve, Ease, Key};
use supersilvia::timeline::edit::{Change, Edit, placing};
use supersilvia::timeline::{Fps, Frames, Shape, Source};
use supersilvia::{App, Command, transport};

/// A patch of a mosaic, and a timeline in front with two seconds of it.
struct Show {
    app: App,
    patch: WorkspaceId,
    mosaic: NodeId,
    on: WorkspaceId,
    timeline: NodeId,
}

impl Show {
    fn new() -> Self {
        Self::of(App::headless())
    }

    fn of(mut app: App) -> Self {
        let patch = app.graph().default_workspace();
        let [mosaic, output] = ["mosaic", "output"].map(|slug| add_on(&mut app, slug, patch));
        connect(&mut app, (mosaic, "color"), (output, "input"));
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().unwrap();
        let (timeline, held) = app.graph().timeline_on(on).unwrap();
        let (changes, _) = placing(held, &[(Source::Output(output), Shape::default())], 0, 0);
        let edit = Edit::new("Add clips", changes);
        let node = timeline;
        app.apply(Command::EditTimeline { node, edit }).unwrap();
        app.end_gesture();
        Self {
            app,
            patch,
            mosaic,
            on,
            timeline,
        }
    }

    fn number(&self) -> PortRef {
        PortRef::new(self.mosaic, "cellSize")
    }

    /// A row for the number, begun on this frame.
    fn automate(&mut self, at: Frames) -> NodeId {
        let (to, timeline) = (self.number(), self.timeline);
        let command = Command::Automate { to, timeline, at };
        self.app.apply(command).unwrap();
        self.rows().last().unwrap().0
    }

    fn rows(&self) -> Vec<(NodeId, Automation)> {
        rows(&self.app, self.on)
    }

    /// Straight from one number to another over two seconds.
    fn sweep(&mut self, row: NodeId, from: f32, to: f32) {
        let held = self.app.graph().get(row).unwrap().automation();
        let mut held = held.unwrap().clone();
        held.keys = straight((0, from), (60, to));
        self.app
            .apply(Command::SetValue {
                node: row,
                key: KEYS,
                value: Value::Automation(held),
            })
            .unwrap();
        self.app.end_gesture();
    }

    fn now(&self, row: NodeId) -> f32 {
        self.app.uniform(PortRef::new(row, VALUE)).unwrap() as f32
    }

    fn goes(&self, row: NodeId) -> Vec<PortRef> {
        let into = self.app.graph().targets_of(PortRef::new(row, VALUE));
        into.collect()
    }
}

fn rows(app: &App, on: WorkspaceId) -> Vec<(NodeId, Automation)> {
    let (timeline, _) = app.graph().timeline_on(on).unwrap();
    let rows = app.graph().automation_of(timeline);
    rows.map(|(id, row)| (id, row.clone())).collect()
}

fn straight((at, value): (Frames, f32), to: (Frames, f32)) -> Curve {
    let ease = Ease::Straight;
    let mut keys = Curve::new(Key { at, value, ease });
    keys.put(to.0, to.1);
    keys.ease(at, ease);
    keys
}

fn dir(name: &str) -> std::path::PathBuf {
    let name = format!("ssv-automation-{}-{name}", std::process::id());
    let dir = std::env::temp_dir().join(name);
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// It has the number's name and its range as it is now, and one key where the number stands.
#[test]
fn a_row_is_made_of_a_number_in_one_step() {
    let mut show = Show::new();
    let range = ControlRange {
        min: 4.0,
        max: 20.0,
        step: 0.5,
    };
    let (node, key) = (show.mosaic, "cellSize");
    let value = ControlValue::Float(12.0);
    let app = &mut show.app;
    app.apply(Command::SetRange { node, key, range }).unwrap();
    app.apply(Command::SetControl { node, key, value }).unwrap();
    app.end_gesture();
    let steps = app.undo_len();

    let row = show.automate(30);
    assert_eq!(show.app.undo_len(), steps + 1);
    let (_, held) = &show.rows()[0];
    assert_eq!((held.name.as_str(), held.log), ("Cell Freq", false));
    assert_eq!(held.range, range);
    let keys: Vec<_> = held.keys.keys().iter().map(|k| (k.at, k.value)).collect();
    assert_eq!(keys, [(30, 12.0)]);
    assert_eq!(show.goes(row), [show.number()]);

    show.app.undo();
    assert!(show.rows().is_empty() && show.app.graph().source_of(show.number()).is_none());
    show.app.redo();
    assert_eq!(show.goes(row), [show.number()]);
}

/// What cannot be a row is refused, and nothing is left of it.
#[test]
fn a_row_is_of_a_number_and_on_a_timeline() {
    let mut show = Show::new();
    let (nodes, steps) = (show.app.graph().len(), show.app.undo_len());
    let color = PortRef::new(show.mosaic, "borderColor");
    let none = PortRef::new(show.mosaic, "nothing");
    let (number, timeline) = (show.number(), show.timeline);
    for (to, timeline) in [(color, timeline), (none, timeline), (number, show.mosaic)] {
        let at = 0;
        let refused = show.app.apply(Command::Automate { to, timeline, at });
        assert!(refused.is_err(), "{to:?}");
    }
    assert_eq!(show.app.graph().len(), nodes);
    assert_eq!(show.app.undo_len(), steps);
}

/// One row goes into as many numbers as there are cables from it.
#[test]
fn a_row_goes_into_more_numbers_by_a_cable() {
    let mut show = Show::new();
    let row = show.automate(0);
    let steps = show.app.undo_len();
    let other = PortRef::new(show.mosaic, "randomness");
    let from = PortRef::new(row, VALUE);
    show.app
        .apply(Command::Connect { from, to: other })
        .unwrap();
    assert_eq!(show.app.undo_len(), steps + 1);
    assert_eq!(show.goes(row), [show.number(), other]);
    assert_eq!(show.rows().len(), 1);
}

/// On every frame the row is where its keys have it: played, from its patch too, and driven to
/// each frame as a film is, twice.
#[test]
fn a_row_is_where_the_timeline_is() {
    let mut show = Show::new();
    let row = show.automate(0);
    show.sweep(row, 2.0, 50.0);
    let held = show.rows()[0].1.clone();
    show.app.tick(0.0);
    show.app
        .timeline_transport(show.timeline, transport::Command::Play);
    let mut last = 0.0;
    for tick in 0..80 {
        if tick == 40 {
            show.app.activate(Active::Workspace(show.patch));
        }
        show.app.publish_plan();
        show.app.tick(1.0 / 60.0);
        let at = show.app.snapshot().heads[&show.timeline].at * 30.0;
        assert!((show.now(row) - held.at(at)).abs() < 1e-3, "tick {tick}");
        assert!(show.now(row) >= last, "tick {tick}");
        last = show.now(row);
    }
    assert!(last > 25.0, "it played on, behind its patch too: {last}");
    for _ in 0..2 {
        show.app
            .timeline_transport(show.timeline, transport::Command::Seek(0.0));
        for frame in 0..=60 {
            show.app.tick_at(f64::from(frame) / 30.0);
            let is = 2.0 + 48.0 * frame as f32 / 60.0;
            assert!((show.now(row) - is).abs() < 1e-3, "frame {frame}");
        }
    }
}

/// A number whose scale is by ratio is half way between 1 and 100 at 10.
#[test]
fn a_number_by_ratio_moves_by_ratio() {
    let mut show = Show::new();
    let fractal = add_on(&mut show.app, "mandelbrot", show.patch);
    let (to, timeline) = (PortRef::new(fractal, "zoom"), show.timeline);
    let command = Command::Automate {
        to,
        timeline,
        at: 0,
    };
    show.app.apply(command).unwrap();
    let mut row = show.rows()[0].1.clone();
    assert!(row.log);
    row.keys = straight((0, 1.0), (60, 100.0));
    assert!((row.at(30.0) - 10.0).abs() < 1e-3, "{}", row.at(30.0));
    assert!((row.at(-5.0) - 1.0).abs() < 1e-3 && (row.at(0.0) - 1.0).abs() < 1e-3);
    assert!((row.at(60.0) - 100.0).abs() < 1e-3 && (row.at(90.0) - 100.0).abs() < 1e-3);
}

/// Without its cable the row is there and drives nothing; without the row there is no cable.
#[test]
fn a_row_and_its_cable_come_off_apart() {
    let mut show = Show::new();
    let row = show.automate(0);
    let to = show.number();
    show.app.apply(Command::Disconnect { to }).unwrap();
    assert_eq!((show.rows().len(), show.goes(row).len()), (1, 0));
    show.app.undo();
    let steps = show.app.undo_len();
    show.app.apply(Command::RemoveNodes(vec![row])).unwrap();
    assert!(show.rows().is_empty() && show.app.graph().source_of(to).is_none());
    assert_eq!(show.app.undo_len(), steps + 1);
    show.app.undo();
    assert_eq!(show.goes(row), [to]);
}

#[test]
fn a_row_comes_back_from_its_file() {
    let root = dir("file");
    let mut app = App::headless();
    app.new_project(root.join("friday"));
    let mut show = Show::of(app);
    let row = show.automate(12);
    show.sweep(row, 3.0, 9.0);
    show.app.save_project().unwrap();
    let mut again = App::headless();
    again.open_project(root.join("friday"));
    assert_eq!(rows(&again, show.on), show.rows());
    let from = again.graph().source_of(show.number());
    assert_eq!(from, Some(PortRef::new(row, VALUE)));
    std::fs::remove_dir_all(root).unwrap();
}

/// Keys are counted in frames, so another rate moves them, as it does the clips, and in one step.
#[test]
fn keys_stay_at_their_moment_when_the_frame_rate_changes() {
    let mut show = Show::new();
    let row = show.automate(0);
    show.sweep(row, 3.0, 9.0);
    let was = show.rows();
    let node = show.timeline;
    let edit = Edit::new("Change frame rate", vec![Change::Fps(Fps::whole(60))]);
    show.app
        .apply(Command::EditTimeline { node, edit })
        .unwrap();
    show.app.end_gesture();
    let at = |rows: &[(NodeId, Automation)]| -> Vec<Frames> {
        rows[0].1.keys.keys().iter().map(|key| key.at).collect()
    };
    assert_eq!((at(&was), at(&show.rows())), (vec![0, 60], vec![0, 120]));
    show.app.undo();
    assert_eq!(show.rows(), was);
}

/// The copy's rows go into a copy of the patch it plays. A number elsewhere takes one cable, and
/// the first timeline's row has it.
#[test]
fn a_copy_of_a_timeline_moves_a_copy_of_its_patch() {
    let mut show = Show::new();
    let row = show.automate(12);
    show.app.add_workspace(WorkspaceKind::Video);
    let elsewhere = show.app.active_workspace().unwrap();
    let zoom = PortRef::new(add_on(&mut show.app, "zoom", elsewhere), "zoom");
    let (timeline, at) = (show.timeline, 0);
    let to = zoom;
    let command = Command::Automate { to, timeline, at };
    show.app.apply(command).unwrap();
    let away = show.rows()[1].0;

    show.app.duplicate_workspace(show.on);
    let copy = show.app.active_workspace().unwrap();
    assert_ne!(copy, show.on);
    let copied = rows(&show.app, copy);
    let keys = |rows: Vec<(NodeId, Automation)>| rows.into_iter().map(|(_, row)| row);
    assert!(keys(copied.clone()).eq(keys(show.rows())));
    let [into] = show.goes(copied[0].0)[..] else {
        panic!("one number");
    };
    let graph = show.app.graph();
    let (_, held) = graph.timeline_on(copy).unwrap();
    let plays: Vec<_> = held.outputs().into_iter().collect();
    let frame = graph.source_of(PortRef::new(plays[0], "input"));
    assert_eq!(frame, Some(PortRef::new(into.node, "color")));
    assert_ne!(into.node, show.mosaic);
    assert!(show.goes(copied[1].0).is_empty());
    assert_eq!(
        (show.goes(row), show.goes(away)),
        (vec![show.number()], vec![zoom])
    );
}

/// A timeline leaves with its rows and their cables into the patches it plays. A patch it does
/// not play stays, and so does the cable into it.
#[test]
fn a_row_leaves_with_its_timeline_and_arrives_with_it() {
    let root = dir("out");
    let mut app = App::headless();
    app.new_project(root.join("friday"));
    let mut show = Show::of(app);
    let row = show.automate(12);
    show.sweep(row, 3.0, 9.0);
    show.app.add_workspace(WorkspaceKind::Video);
    let elsewhere = show.app.active_workspace().unwrap();
    let zoom = add_on(&mut show.app, "zoom", elsewhere);
    connect(&mut show.app, (row, VALUE), (zoom, "zoom"));
    show.app.save_project().unwrap();
    let (project, graph) = (show.app.project(), show.app.graph());
    let out = root.join("out");
    let report = project.export_workspace(graph, show.on, &out).unwrap();

    let mut app = App::headless();
    app.new_project(root.join("saturday"));
    // So that no node has the number it had.
    let first = app.graph().default_workspace();
    add_on(&mut app, "zoom", first);
    app.import_workspace_file(&report.file);
    let on = app.active_workspace().unwrap();
    let come = rows(&app, on);
    assert_eq!(come.len(), 1);
    assert_eq!(come[0].1, show.rows()[0].1);
    let into = app.graph().targets_of(PortRef::new(come[0].0, VALUE));
    let into: Vec<PortRef> = into.collect();
    let slug = |to: &PortRef| app.graph().get(to.node).unwrap().def.slug;
    let into: Vec<_> = into.iter().map(|to| (slug(to), to.key)).collect();
    assert_eq!(into, [("mosaic", "cellSize")]);
    std::fs::remove_dir_all(root).unwrap();
}
