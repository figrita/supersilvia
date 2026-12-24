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
use supersilvia::timeline::{Clip, ClipId, Shape, Source, Timeline};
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

/// On a timeline of one picture, which may loop and may play only a part of itself.
#[test]
fn a_playhead_wound_past_an_end_stops_there_or_goes_round() {
    let (mut app, _, _, node) = setup();
    place(&mut app, node, &[Source::Picture("a.png".into())]);
    let long = timeline(app.graph(), node).end();
    let end = long as f64;
    let on = |looping: bool, range: Option<(i64, i64)>| {
        let changes = [Change::Looping(looping), Change::Range(range)];
        timeline(app.graph(), node).apply(&changes).unwrap()
    };
    let once = on(false, None);
    assert_eq!(once.wound(10.0, 7.5), (17.5, true));
    assert_eq!(once.wound(10.0, -7.5), (2.5, true));
    assert_eq!(once.wound(10.0, 1000.0), (end - 1.0, false));
    assert_eq!(once.wound(10.0, -11.0), (0.0, false));
    assert_eq!(once.wound(end + 50.0, -60.0), (end - 10.0, true));
    let round = on(true, None);
    assert_eq!(round.wound(end - 2.0, 5.0), (3.0, true));
    assert_eq!(round.wound(2.0, -5.0), (end - 3.0, true));
    assert_eq!(round.wound(2.0, -5.0 - 3.0 * end), (end - 3.0, true));
    let part = on(true, Some((20, 50)));
    assert_eq!(part.wound(45.0, 10.0), (25.0, true));
    assert_eq!(part.wound(25.0, -10.0), (45.0, true));
    // Past an end of the range there is still something there, once.
    assert_eq!(part.wound(60.0, 1000.0), (end - 1.0, false));
    assert_eq!(part.wound(10.0, -30.0), (0.0, false));
    assert_eq!(part.wound(60.0, -20.0), (40.0, true));
}

/// Where a film has no picture from, by where its pictures and its sounds end and what of it is
/// exported, at thirty frames a second.
#[test]
fn a_film_says_where_its_pictures_end_before_its_sound() {
    let of = |clips: &[(Source, i64, i64)], range| {
        let mut timeline = Timeline::default();
        let mut changes = vec![Change::Range(range)];
        for (i, (source, start, length)) in clips.iter().enumerate() {
            let row = timeline.outward(source.kind())[0].id;
            let clip = Clip::new(ClipId(10 + i as u32), source.clone(), *start, *length);
            changes.push(Change::Put { row, clip });
        }
        timeline = timeline.apply(&changes).unwrap();
        timeline
    };
    let seen = |start, length| (Source::Video("a.mp4".into()), start, length);
    let heard = |start, length| (Source::Sound("b.wav".into()), start, length);
    for (clips, range, from) in [
        (
            vec![seen(0, 60), seen(60, 40), heard(0, 400)],
            None,
            Some(100),
        ),
        // Half a second is let go.
        (vec![seen(0, 100), heard(0, 115)], None, None),
        (vec![seen(0, 100), heard(0, 116)], None, Some(100)),
        // A sound that begins after them is one that goes on.
        (vec![seen(0, 100), heard(150, 50)], None, Some(100)),
        // A gap between two is not the end of them.
        (vec![seen(0, 50), seen(300, 50), heard(0, 350)], None, None),
        // Nor is it at the end of what is exported.
        (vec![seen(0, 100), heard(0, 400)], Some((0, 110)), None),
        (
            vec![seen(0, 100), heard(0, 400)],
            Some((50, 200)),
            Some(100),
        ),
        // All sound, and none.
        (vec![heard(0, 400)], None, None),
        (vec![seen(0, 100), heard(0, 400)], Some((200, 400)), None),
        (vec![seen(0, 100)], Some((0, 400)), None),
        (vec![], None, None),
    ] {
        assert_eq!(of(&clips, range).unseen_from(), from, "{clips:?} {range:?}");
    }
    // Rows that are off are not there.
    let mut timeline = of(&[seen(0, 100), heard(0, 400)], None);
    timeline.rows[1].off = true;
    assert_eq!(timeline.unseen_from(), None);
}
