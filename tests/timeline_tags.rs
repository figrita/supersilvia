// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: a tag. It is a row or some clips of a timeline cabled into a patch in one step, is of
//! every clip made from those, and is there no longer than its cable.

mod common;

use common::{add_on, connect};
use supersilvia::command::CommandError;
use supersilvia::graph::{NodeId, PortRef, WorkspaceId, WorkspaceKind};
use supersilvia::nodes::tag;
use supersilvia::timeline::edit::{Change, Edit, Lifted, cutting, removing};
use supersilvia::timeline::tag::Of;
use supersilvia::timeline::{Clip, ClipId, Frames, Row, RowId, RowKind, Source, Timeline};
use supersilvia::{App, Command};

/// A patch that inverts, and a timeline in front with a picture on its first row and a sound.
struct Show {
    app: App,
    invert: NodeId,
    output: NodeId,
    on: WorkspaceId,
    timeline: NodeId,
}

const PICTURE: ClipId = ClipId(10);
const SOUND: ClipId = ClipId(11);

impl Show {
    fn new() -> Self {
        Self::of(App::headless())
    }

    fn of(mut app: App) -> Self {
        let patch = app.graph().default_workspace();
        let [invert, output] = ["invert", "output"].map(|slug| add_on(&mut app, slug, patch));
        connect(&mut app, (invert, "output"), (output, "input"));
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().unwrap();
        let timeline = app.graph().timeline_on(on).unwrap().0;
        let mut show = Self {
            app,
            invert,
            output,
            on,
            timeline,
        };
        let put = |kind, id, source| Change::Put {
            row: show.row(kind),
            clip: Clip::new(id, source, 0, 100),
        };
        show.edit(vec![
            put(RowKind::Picture, PICTURE, Source::Picture("a.png".into())),
            put(RowKind::Sound, SOUND, Source::Sound("a.wav".into())),
        ]);
        show
    }

    fn held(&self) -> &Timeline {
        self.app.graph().timeline_on(self.on).unwrap().1
    }

    fn row(&self, kind: RowKind) -> RowId {
        let mut rows = self.held().rows.iter();
        rows.find(|row| row.kind == kind).unwrap().id
    }

    fn edit(&mut self, changes: Vec<Change>) {
        let node = self.timeline;
        let edit = Edit::new("Edit", changes);
        let command = Command::EditTimeline { node, edit };
        self.app.apply(command).unwrap();
        self.app.end_gesture();
    }

    fn picture(&self) -> PortRef {
        PortRef::new(self.invert, "input")
    }

    fn tag(&mut self, of: Of, to: PortRef) -> Result<NodeId, CommandError> {
        let timeline = self.timeline;
        self.app.apply(Command::Tag { timeline, of, to })?;
        Ok(self.app.graph().source_of(to).unwrap().node)
    }

    fn tags(&self) -> Vec<(NodeId, Of)> {
        let tags = self.app.graph().tags_of(self.timeline);
        tags.map(|(id, of)| (id, of.clone())).collect()
    }

    /// The clips the one tag there is is of.
    fn clips(&self) -> Vec<u32> {
        let [(_, Of::Clips(clips))] = &self.tags()[..] else {
            panic!("{:?}", self.tags());
        };
        clips.iter().map(|id| id.0).collect()
    }

    /// Lay an Output over what is there, as a clip on a row of its own.
    fn lay(&mut self, output: NodeId) {
        let id = self.held().next();
        let mut row = Row::new(RowId(id), RowKind::Picture);
        let clip = Clip::new(ClipId(id + 1), Source::Output(output), 0, 50);
        row.clips.push(clip);
        self.edit(vec![Change::AddRow { row, at: 0 }]);
    }

    fn cut(&mut self, id: ClipId, at: Frames) -> ClipId {
        let was = self.held().next();
        self.edit(cutting(self.held(), &[id].into(), at));
        ClipId(was)
    }
}

fn dir(name: &str) -> std::path::PathBuf {
    let name = format!("ssv-tags-{}-{name}", std::process::id());
    let dir = std::env::temp_dir().join(name);
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_row_goes_into_a_patch_in_one_step() {
    let mut show = Show::new();
    let (row, to, steps) = (
        Of::Row(show.row(RowKind::Picture)),
        show.picture(),
        show.app.undo_len(),
    );
    let node = show.tag(row.clone(), to).unwrap();
    assert_eq!(show.app.undo_len(), steps + 1);
    assert_eq!(show.tags(), [(node, row.clone())]);
    let from = show.app.graph().source_of(to);
    assert_eq!(from, Some(PortRef::new(node, tag::FRAME)));
    assert!(show.app.graph().tags_into(show.output).contains(&node));

    // Another cable of the row is another of the node.
    let patch = show.app.graph().default_workspace();
    let second = add_on(&mut show.app, "invert", patch);
    let to = PortRef::new(second, "input");
    assert_eq!(show.tag(row.clone(), to), Ok(node));
    let again = show.tag(row, to);
    assert!(matches!(again, Err(CommandError::AlreadyConnected { .. })));
    assert_eq!(show.tags().len(), 1);

    for _ in 0..3 {
        show.app.undo();
    }
    assert!(show.tags().is_empty() && show.app.graph().get(node).is_none());
    show.app.redo();
    assert_eq!(show.tags().len(), 1);
}

#[test]
fn a_sound_is_a_number_and_a_picture_is_a_picture() {
    let mut show = Show::new();
    let (seen, heard) = (show.row(RowKind::Picture), show.row(RowKind::Sound));
    let patch = show.app.graph().default_workspace();
    let zoom = add_on(&mut show.app, "zoom", patch);
    let (picture, number) = (show.picture(), PortRef::new(zoom, "zoom"));
    let node = show.tag(Of::Row(heard), number).unwrap();
    let from = show.app.graph().source_of(number);
    assert_eq!(from, Some(PortRef::new(node, tag::VOLUME)));
    show.app.undo();

    let refused = [
        (Of::Row(heard), picture),
        (Of::Row(RowId(99)), picture),
        (Of::clip(ClipId(99)), picture),
        (Of::Clips([PICTURE, SOUND].into()), picture),
    ];
    let (steps, nodes) = (show.app.undo_len(), show.app.graph().iter().count());
    for (of, to) in refused {
        assert!(show.tag(of, to).is_err());
    }
    let patch = show.invert;
    let timeline = Command::Tag {
        timeline: patch,
        of: Of::Row(seen),
        to: picture,
    };
    assert!(show.app.apply(timeline).is_err());
    assert_eq!(show.app.undo_len(), steps);
    assert_eq!(show.app.graph().iter().count(), nodes);
}

/// Whatever takes the last cable or the row takes the tag, and an undo brings both back.
#[test]
fn a_tag_is_there_while_it_has_a_cable_and_its_row() {
    let mut show = Show::new();
    let to = show.picture();
    let row = show.row(RowKind::Picture);
    let patch = show.app.graph().default_workspace();
    let front = add_on(&mut show.app, "invert", patch);
    let from = PortRef::new(front, "output");
    let node = show.timeline;
    let edit = |changes| Command::EditTimeline {
        node,
        edit: Edit::new("Edit", changes),
    };
    let ends = [
        (Of::Row(row), Command::Disconnect { to }),
        (Of::Row(row), Command::Connect { from, to }),
        (Of::Row(row), Command::RemoveNodes(vec![show.invert])),
        (Of::Row(row), edit(vec![Change::RemoveRow(row)])),
    ];
    for (of, end) in ends {
        let tag = show.tag(of.clone(), to).unwrap();
        let steps = show.app.undo_len();
        show.app.apply(end.clone()).unwrap();
        show.app.end_gesture();
        assert!(show.app.graph().get(tag).is_none(), "{end:?}");
        assert_eq!(show.app.undo_len(), steps + 1);
        show.app.undo();
        assert_eq!(show.tags(), [(tag, of)]);
        assert_eq!(show.app.graph().source_of(to).map(|p| p.node), Some(tag));
        show.app.undo();
    }
    // A row with nothing on it is a row.
    show.tag(Of::Row(row), to).unwrap();
    show.edit(vec![Change::Take(PICTURE)]);
    assert_eq!(show.tags().len(), 1);
}

#[test]
fn a_clip_is_tagged_with_what_is_made_from_it() {
    let mut show = Show::new();
    let to = show.picture();
    show.tag(Of::clip(PICTURE), to).unwrap();
    let tail = show.cut(PICTURE, 60);
    assert_eq!(show.clips(), [PICTURE.0, tail.0]);
    let end = show.cut(tail, 80);
    assert_eq!(show.clips(), [PICTURE.0, tail.0, end.0], "a part of a part");

    let copied = [PICTURE, tail].map(|id| Lifted::of(show.held(), &[id].into()));
    for (copied, at) in copied.iter().zip([600, 900]) {
        let (changes, pasted) = copied.pasted(show.held(), at);
        show.edit(changes);
        assert!(show.clips().contains(&pasted[0].0));
    }
    assert_eq!(show.clips().len(), 5);
    assert!(show.held().clips().all(|clip| clip.made_from.is_none()));

    // The sound was never one of them.
    show.cut(SOUND, 30);
    assert_eq!(show.clips().len(), 5);
}

/// The cable is there for the clip to come back to.
#[test]
fn a_clip_that_is_cut_out_and_pasted_is_in_its_tag_again() {
    let mut show = Show::new();
    let to = show.picture();
    let tag = show.tag(Of::clip(PICTURE), to).unwrap();
    let lifted = Lifted::of(show.held(), &[PICTURE].into());
    show.edit(removing(show.held(), &[PICTURE].into()));
    assert!(show.held().clip(PICTURE).is_none());
    assert_eq!(show.app.graph().source_of(to).map(|p| p.node), Some(tag));

    let (changes, _) = lifted.clone().elsewhere().pasted(show.held(), 0);
    show.edit(changes);
    assert_eq!(show.clips(), [PICTURE.0], "one of another timeline");
    show.app.undo();
    let (changes, pasted) = lifted.pasted(show.held(), 300);
    show.edit(changes);
    assert_eq!(show.clips(), [PICTURE.0, pasted[0].0]);
}

/// The first part of what was cut goes on having the tag the whole had, and the other gets its
/// own.
#[test]
fn a_part_has_a_tag_of_its_own() {
    let mut show = Show::new();
    let to = show.picture();
    let whole = show.tag(Of::clip(PICTURE), to).unwrap();
    let tail = show.cut(PICTURE, 60);
    let patch = show.app.graph().default_workspace();
    let [a, b] = ["invert"; 2].map(|slug| add_on(&mut show.app, slug, patch));
    assert_eq!(
        show.tag(Of::clip(PICTURE), PortRef::new(a, "input")),
        Ok(whole)
    );
    let own = show.tag(Of::clip(tail), PortRef::new(b, "input")).unwrap();
    assert_ne!(own, whole);
}

/// **Each cable of the layers under a patch has a tag of its own**, however it came to be there: asked
/// for, carried on from another, or copied with its patch. What is under one clip is not what is under
/// another. All of it is the step it was made in.
#[test]
fn each_cable_of_the_layers_under_a_patch_is_a_tag() {
    let mut show = Show::new();
    let to = show.picture();
    let first = show.tag(Of::Under, to).unwrap();
    let patch = show.app.graph().default_workspace();
    let [a, b] = ["invert"; 2].map(|slug| add_on(&mut show.app, slug, patch));
    let [a, b] = [a, b].map(|id| PortRef::new(id, "input"));
    let second = show.tag(Of::Under, a).unwrap();
    assert_ne!(first, second);
    let steps = show.app.undo_len();
    let from = PortRef::new(second, tag::FRAME);
    show.app.apply(Command::Connect { from, to: b }).unwrap();
    let of = |show: &Show, to| show.app.graph().source_of(to).unwrap().node;
    assert_eq!((of(&show, to), of(&show, a)), (first, second));
    assert!(![first, second].contains(&of(&show, b)));
    assert_eq!((show.tags().len(), show.app.undo_len()), (3, steps + 1));

    show.lay(show.output);
    let over = |show: &Show, tag| show.app.graph().clips_over(tag);
    assert_eq!(over(&show, first).len(), 1);
    assert!(over(&show, second).is_empty(), "it goes into no Output");
    show.app.duplicate_workspace(patch);
    assert_eq!(show.tags().len(), 6);
    let graph = show.app.graph();
    let mut into: Vec<_> = (show.tags().iter())
        .map(|(id, _)| graph.targets_of(PortRef::new(*id, tag::FRAME)).count())
        .collect();
    into.dedup();
    assert_eq!(into, [1]);
    show.app.undo();
    assert_eq!(show.tags().len(), 3);
    show.app.apply(Command::Disconnect { to }).unwrap();
    assert_eq!(show.tags().len(), 2);
}

#[test]
fn a_tag_comes_back_from_its_file() {
    let root = dir("file");
    let mut app = App::headless();
    app.new_project(root.join("friday"));
    let mut show = Show::of(app);
    show.tag(Of::clip(PICTURE), show.picture()).unwrap();
    show.cut(PICTURE, 60);
    let patch = show.app.graph().default_workspace();
    let over = add_on(&mut show.app, "invert", patch);
    show.tag(Of::Under, PortRef::new(over, "input")).unwrap();
    show.app.save_project().unwrap();
    let mut again = App::headless();
    again.open_project(root.join("friday"));
    let tags = again.graph().tags_of(show.timeline);
    let tags: Vec<_> = tags.map(|(id, of)| (id, of.clone())).collect();
    assert_eq!(tags, show.tags());
    assert_eq!(
        again.graph().source_of(show.picture()),
        show.app.graph().source_of(show.picture())
    );
    std::fs::remove_dir_all(root).unwrap();
}

/// What the Outputs on a timeline's clips are, and the workspace each is on.
fn plays(app: &App, on: WorkspaceId) -> Vec<(NodeId, WorkspaceId)> {
    let outputs = app.graph().timeline_on(on).unwrap().1.outputs();
    let on = outputs.into_iter();
    on.map(|id| (id, app.graph().patch_of(id).unwrap()))
        .collect()
}

/// Its tags are of its own clips, in a copy of the patch that is a clip on it. A patch that reads
/// nothing of it is on both.
#[test]
fn a_copy_of_a_timeline_has_a_copy_of_each_patch_that_reads_it() {
    let mut show = Show::new();
    show.tag(Of::clip(PICTURE), show.picture()).unwrap();
    show.lay(show.output);
    show.app.add_workspace(WorkspaceKind::Video);
    let plain = show.app.active_workspace().unwrap();
    let plain = add_on(&mut show.app, "output", plain);
    show.lay(plain);
    let names = |app: &App| -> Vec<String> {
        let all = app.graph().workspaces().iter();
        all.map(|w| w.name.clone()).collect()
    };
    let (was, steps, nodes) = (
        names(&show.app),
        show.app.undo_len(),
        show.app.graph().len(),
    );
    let (held, tags) = (show.held().clone(), show.tags());

    show.app.duplicate_workspace(show.on);
    let copy = show.app.active_workspace().unwrap();
    assert_eq!(show.app.undo_len(), steps + 1);
    let [patch, timeline, other] = &was[..] else {
        panic!("{was:?}");
    };
    let now = [
        patch.clone(),
        format!("{patch} copy"),
        timeline.clone(),
        format!("{timeline} copy"),
        other.clone(),
    ];
    assert_eq!(names(&show.app), now);

    // The timeline, the tag, the invert and its Output.
    assert_eq!(show.app.graph().len(), nodes + 4);
    let graph = show.app.graph();
    let theirs = graph.timeline_on(copy).unwrap().0;
    let [(tag, of)] = &graph.tags_of(theirs).collect::<Vec<_>>()[..] else {
        panic!("one tag");
    };
    assert_eq!(**of, tags[0].1);
    let ours: Vec<NodeId> = plays(&show.app, copy).iter().map(|(id, _)| *id).collect();
    assert_eq!(ours.len(), 2);
    assert!(ours.contains(&plain) && !ours.contains(&show.output));
    let output = ours.into_iter().find(|id| *id != plain).unwrap();
    assert_eq!(graph.tags_into(output), [*tag].into());
    assert_eq!((show.held(), show.tags()), (&held, tags));

    show.app.undo();
    assert_eq!((names(&show.app), show.app.graph().len()), (was, nodes));
}

/// A tag that reaches the Output over another workspace has that one copied too, or the copy
/// would show the first timeline's clip.
#[test]
fn a_copy_of_a_timeline_copies_each_workspace_its_tag_goes_over() {
    let mut show = Show::new();
    show.app.add_workspace(WorkspaceKind::Video);
    let between = show.app.active_workspace().unwrap();
    let blur = add_on(&mut show.app, "blur", between);
    connect(&mut show.app, (blur, "output"), (show.invert, "input"));
    let to = PortRef::new(blur, "input");
    show.tag(Of::clip(PICTURE), to).unwrap();
    show.lay(show.output);
    show.app.duplicate_workspace(show.on);
    let copy = show.app.active_workspace().unwrap();
    let theirs = show.app.graph().timeline_on(copy).unwrap().0;
    let tags: Vec<NodeId> = show.app.graph().tags_of(theirs).map(|(id, _)| id).collect();
    let [(output, _)] = plays(&show.app, copy)[..] else {
        panic!("one Output");
    };
    let into: Vec<_> = show.app.graph().tags_into(output).into_iter().collect();
    assert_eq!((tags.len(), into), (1, tags));
}

#[test]
fn a_tag_leaves_with_its_timeline_and_arrives_with_it() {
    let root = dir("out");
    let mut app = App::headless();
    app.new_project(root.join("friday"));
    let mut show = Show::of(app);
    show.tag(Of::clip(PICTURE), show.picture()).unwrap();
    show.lay(show.output);
    show.app.add_workspace(WorkspaceKind::Video);
    let elsewhere = show.app.active_workspace().unwrap();
    let invert = add_on(&mut show.app, "invert", elsewhere);
    // Into a patch the timeline does not play.
    let row = Of::Row(show.row(RowKind::Picture));
    show.tag(row, PortRef::new(invert, "input")).unwrap();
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
    let timeline = app.graph().timeline_on(on).unwrap().0;
    let come: Vec<_> = app.graph().tags_of(timeline).collect();
    assert_eq!(come.len(), 1);
    assert_eq!(*come[0].1, Of::clip(PICTURE));
    let mut into = app.graph().targets_of(PortRef::new(come[0].0, tag::FRAME));
    let into = into.next().unwrap();
    assert_eq!(app.graph().get(into.node).unwrap().def.slug, "invert");
    std::fs::remove_dir_all(root).unwrap();
}
