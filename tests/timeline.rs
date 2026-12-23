// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: a timeline in the document. It is made as a workspace, edited through the bus,
//! undone, saved, opened again, duplicated and renamed under, and nothing but it goes on its
//! workspace.

mod common;

use common::picture_on;
use std::collections::BTreeSet;
use std::sync::Arc;
use supersilvia::graph::{Graph, NodeId, Value, WorkspaceId, WorkspaceKind};
use supersilvia::project::{Active, Project, asset_users, library::repoint};
use supersilvia::timeline::edit::{Change, Edit, cutting, moving, placing, removing};
use supersilvia::timeline::{ClipId, Shape, Source, Timeline};
use supersilvia::{App, Command, CommandError};

/// An app with a patch on its first workspace and a timeline on a second, which is showing.
fn setup() -> (App, NodeId, WorkspaceId, NodeId) {
    let mut app = App::headless();
    let first = app.graph().default_workspace();
    let patch = picture_on(&mut app, first);
    app.add_workspace(WorkspaceKind::Timeline);
    let on = app.active_workspace().expect("a new tab shows");
    let (node, _) = app.graph().timeline_on(on).expect("born holding one");
    (app, patch, on, node)
}

fn timeline(graph: &Graph, node: NodeId) -> &Arc<Timeline> {
    graph.get(node).unwrap().timeline().expect("a timeline")
}

fn edit(app: &mut App, node: NodeId, name: &'static str, changes: Vec<Change>) {
    let edit = Edit::new(name, changes);
    app.apply(Command::EditTimeline { node, edit }).unwrap();
}

/// Put these on one after the other from the start.
fn place(app: &mut App, node: NodeId, sources: &[Source]) -> Vec<ClipId> {
    let of = |s: &Source| (s.clone(), Shape::default());
    let media: Vec<_> = sources.iter().map(of).collect();
    let (changes, ids) = placing(timeline(app.graph(), node), &media, 0, 0);
    edit(app, node, "Add clips", changes);
    ids
}

#[test]
fn a_timeline_is_a_workspace_with_one_node_and_no_canvas() {
    let (mut app, patch, on, node) = setup();
    assert_eq!(app.graph().workspace(on).unwrap().name, "Timeline 1");
    assert_eq!(app.graph().on_workspace(on).count(), 1);
    assert!(app.graph().get(node).unwrap().def.is_output);
    let refused = |r: Result<(), CommandError>| assert_eq!(r, Err(CommandError::NoCanvas(on)));
    refused(app.apply(Command::AddNode {
        slug: "zoom",
        at: emath::Pos2::ZERO,
        workspace: on,
    }));
    let nodes = vec![patch];
    refused(app.apply(Command::ShowOn {
        nodes: nodes.clone(),
        workspace: on,
    }));
    refused(app.apply(Command::MoveTo {
        nodes,
        workspace: on,
    }));
    assert_eq!(app.graph().on_workspace(on).count(), 1);
}

#[test]
fn every_edit_is_one_step_named_for_what_it_did() {
    let (mut app, patch, _, node) = setup();
    let steps = app.undo_len();
    let ids = place(
        &mut app,
        node,
        &[
            Source::Picture("assets/a.png".into()),
            Source::Output(patch),
        ],
    );
    assert_eq!(app.undo_len(), steps + 1);
    assert_eq!(app.undo_name().as_deref(), Some("Add clips"));
    let before = Arc::clone(timeline(app.graph(), node));
    assert_eq!(before.clips().count(), 2);

    let at = before.clip(ids[0]).unwrap().start + 10;
    edit(
        &mut app,
        node,
        "Cut",
        cutting(&before, &BTreeSet::from([ids[0]]), at),
    );
    assert_eq!(timeline(app.graph(), node).clips().count(), 3);
    assert!(app.undo());
    assert_eq!(timeline(app.graph(), node), &before);

    // What changes nothing is no step.
    let steps = app.undo_len();
    edit(&mut app, node, "Take out", Vec::new());
    assert_eq!(app.undo_len(), steps);
}

/// A drag sends an edit a frame, each worked out from where the clips were when it began.
#[test]
fn a_drag_is_one_step() {
    let (mut app, _, _, node) = setup();
    let ids = place(&mut app, node, &[Source::Picture("assets/a.png".into())]);
    app.end_gesture();
    let (steps, began) = (app.undo_len(), Arc::clone(timeline(app.graph(), node)));
    for by in 1..20 {
        let changes = moving(&began, &BTreeSet::from([ids[0]]), ids[0], by, 0);
        let edit = Edit::live("Move", changes);
        app.apply(Command::EditTimeline { node, edit }).unwrap();
    }
    app.end_gesture();
    assert_eq!(app.undo_len(), steps + 1);
    assert_eq!(timeline(app.graph(), node).clip(ids[0]).unwrap().start, 19);
    assert!(app.undo());
    assert_eq!(timeline(app.graph(), node), &began);
}

#[test]
fn an_edit_that_cannot_be_is_refused_whole() {
    let (mut app, _, _, node) = setup();
    let before = Arc::clone(timeline(app.graph(), node));
    let changes = vec![Change::Looping(true), Change::Take(ClipId(999))];
    let refused = app.apply(Command::EditTimeline {
        node,
        edit: Edit::new("Take out", changes),
    });
    assert!(
        matches!(refused, Err(CommandError::Timeline(_))),
        "{refused:?}"
    );
    assert_eq!(timeline(app.graph(), node), &before);
    // Nor is one put on it as a value, past what an edit is held to.
    let value = Value::Timeline(Arc::default());
    let key = supersilvia::nodes::timeline::CLIPS;
    assert!(app.apply(Command::SetValue { node, key, value }).is_err());
}

#[test]
fn a_timeline_comes_back_from_its_file() {
    let (mut app, patch, on, node) = setup();
    place(
        &mut app,
        node,
        &[
            Source::Video("assets/a.mp4".into()),
            Source::Sound("assets/a.wav".into()),
            Source::Output(patch),
        ],
    );
    let root = std::env::temp_dir().join(format!("ssv-timeline-{}", std::process::id()));
    let mut project = Project::new(root.join("friday"));
    project.save(app.graph()).unwrap();
    let (_, graph, warnings) = Project::open(root.join("friday")).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(graph.workspace(on).unwrap().kind, WorkspaceKind::Timeline);
    assert_eq!(timeline(&graph, node), timeline(app.graph(), node));
    std::fs::remove_dir_all(root).unwrap();
}

/// The copy is a timeline of its own, over the same patches and files.
#[test]
fn a_duplicate_is_cut_apart_from_the_original() {
    let (mut app, patch, on, node) = setup();
    let ids = place(&mut app, node, &[Source::Output(patch)]);
    app.duplicate_workspace(on);
    let copied = app.active_workspace().unwrap();
    assert_ne!(copied, on);
    let (copy, held) = app.graph().timeline_on(copied).unwrap();
    assert_eq!(held.outputs(), BTreeSet::from([patch]));
    let changes = removing(held, &BTreeSet::from([ids[0]]));
    edit(&mut app, copy, "Take out", changes);
    assert_eq!(timeline(app.graph(), copy).clips().count(), 0);
    assert_eq!(timeline(app.graph(), node).clips().count(), 1);
}

#[test]
fn a_file_on_a_timeline_is_in_use_and_follows_a_new_name() {
    let (mut app, _, _, node) = setup();
    place(&mut app, node, &[Source::Video("assets/a.mp4".into())]);
    let mut graph = app.graph().clone();
    assert_eq!(asset_users(&graph)["assets/a.mp4"][0].0, node);
    assert!(repoint(&mut graph, "assets/a.mp4", "assets/b.mp4"));
    assert_eq!(
        timeline(&graph, node).assets(),
        BTreeSet::from(["assets/b.mp4"])
    );
}

#[test]
fn a_patch_taken_away_leaves_its_clip() {
    let (mut app, patch, _, node) = setup();
    place(&mut app, node, &[Source::Output(patch)]);
    app.apply(Command::RemoveNodes(vec![patch])).unwrap();
    assert_eq!(
        timeline(app.graph(), node).outputs(),
        BTreeSet::from([patch])
    );
    assert!(app.undo());
    assert!(app.graph().get(patch).is_some());
}

/// It names the patches of its own project, so its file means nothing anywhere else.
#[test]
fn a_timeline_is_not_exported_or_imported_alone() {
    let (app, _, on, _) = setup();
    let root = std::env::temp_dir().join(format!("ssv-timeline-alone-{}", std::process::id()));
    let mut project = Project::new(root.join("friday"));
    project.save(app.graph()).unwrap();
    let refused = project.export_workspace(app.graph(), on, &root.join("out"));
    assert!(refused.is_err());
    let files = std::fs::read_dir(root.join("friday/workspaces")).unwrap();
    let file = files
        .map(|f| f.unwrap().path())
        .find(|p| p.to_string_lossy().contains("Timeline"))
        .expect("saved");
    let text = std::fs::read_to_string(file).unwrap();
    let mut graph = Graph::new();
    let refused = project.import_workspace_text(&text, "x", None, &mut graph);
    assert!(
        refused
            .unwrap_err()
            .to_string()
            .contains("open that project")
    );
    assert_eq!(graph.workspaces().len(), 1);
    std::fs::remove_dir_all(root).unwrap();
}

/// The patches on a timeline are drawn for it with their own tab closed.
#[test]
fn a_closed_patch_is_awake_while_its_timeline_is_open() {
    let (mut app, patch, on, node) = setup();
    place(&mut app, node, &[Source::Output(patch)]);
    let first = app.graph().default_workspace();
    app.close_workspace(first);
    app.activate(Active::Workspace(on));
    let asleep = |app: &mut App, id: NodeId| {
        app.tick(1.0 / 60.0);
        let job = app.build_frame_job();
        let of = job.outputs.iter().find(|o| o.node == id).unwrap();
        of.mode == supersilvia::render::OutputMode::Suspended
    };
    assert!(!asleep(&mut app, patch));
    assert!(!asleep(&mut app, node));
    app.close_workspace(on);
    assert!(asleep(&mut app, patch));
}
