// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: a tag. It is a row or some clips of a timeline cabled into a patch in one step, is of
//! every clip made from those, and is there no longer than its cable.

mod common;

use common::{add_on, connect};
use supersilvia::command::CommandError;
use supersilvia::graph::{NodeId, PortRef, WorkspaceId, WorkspaceKind};
use supersilvia::nodes::tag;
use supersilvia::timeline::edit::{Change, Edit, Lifted, covering, cutting, removing};
use supersilvia::timeline::tag::Of;
use supersilvia::timeline::words::{Style, Words};
use supersilvia::timeline::{Clip, ClipId, Frames, Row, RowId, RowKind, Source, Timeline};
use supersilvia::{App, Command, transport};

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

    /// The row of pictures behind every other.
    fn row_at_the_back(&self) -> RowId {
        self.held().outward(RowKind::Picture)[0].id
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

/// **The words of a row of captions go into a patch as text**: the line that is there at the playhead,
/// this tick's, and nothing between two. The row's picture is another tag, and neither the row's eye nor
/// whether anybody looks at the timeline is anything to it.
#[test]
fn captions_go_into_a_patch_as_text() {
    let mut show = Show::new();
    let id = RowId(70);
    let row = Row::new(id, RowKind::Picture);
    let line = |clip, says: &str, start| Change::Put {
        row: id,
        clip: Clip::new(ClipId(clip), Source::Text(Words::new(says)), start, 30),
    };
    show.edit(vec![
        Change::AddRow { row, at: 0 },
        Change::Captions(id, Style::captions()),
        line(80, "Hello", 30),
        line(81, "you two\nthere", 90),
    ]);
    let patch = show.app.graph().default_workspace();
    let [text, format] = ["text", "format"].map(|slug| add_on(&mut show.app, slug, patch));
    let to = PortRef::new(text, "words");
    // It is text and nothing else, and only captions have it.
    let other = show.row_at_the_back();
    assert!(show.tag(Of::Words(id), show.picture()).is_err());
    assert!(show.tag(Of::Words(other), to).is_err());
    assert!(show.tag(Of::Row(id), to).is_err());

    let steps = show.app.undo_len();
    let said = show.tag(Of::Words(id), to).unwrap();
    assert_eq!(show.app.undo_len(), steps + 1);
    let from = PortRef::new(said, tag::SAID);
    assert_eq!(show.app.graph().source_of(to), Some(from));
    let seen = show.tag(Of::Row(id), show.picture()).unwrap();
    assert_ne!(seen, said);
    // A second cable is out of the same one, and a node after it has this tick's.
    let after = PortRef::new(format, "template");
    assert_eq!(show.tag(Of::Words(id), after).unwrap(), said);
    show.app.open_workspace(patch);
    let on = show.on;
    show.app.close_workspace(on);
    let says = |show: &mut Show, frame: Frames| {
        let at = transport::Command::Seek((frame as f64 + 0.5) / 30.0);
        show.app.timeline_transport(show.timeline, at);
        show.app.push_inputs();
        show.app.publish_plan();
        show.app.tick(0.001);
        let texts = &show.app.snapshot().texts;
        let read = |port| texts.get(&port).map(ToString::to_string);
        let after = read(PortRef::new(format, "text"));
        assert_eq!(read(from), after, "on frame {frame}");
        read(from).unwrap()
    };
    let there = [(0, ""), (30, "Hello"), (59, "Hello"), (60, "")];
    for off in [false, true] {
        let name = String::new();
        show.edit(vec![Change::SetRow { id, name, off }]);
        for (frame, words) in there.into_iter().chain([(95, "you two\nthere")]) {
            assert_eq!(
                says(&mut show, frame),
                words,
                "off: {off}, on frame {frame}"
            );
        }
    }
    // Words that are changed are changed there.
    show.edit(vec![line(80, "Goodbye", 30)]);
    assert_eq!(says(&mut show, 40), "Goodbye");

    show.edit(vec![Change::RemoveRow(id)]);
    assert!(show.tags().is_empty() && show.app.graph().source_of(to).is_none());
    show.app.undo();
    assert_eq!(show.tags().len(), 2);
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

/// **The layers under a row are one tag, whatever they go into**, as a row is: a copy of a patch reads the
/// same one. It goes with its row, and with its last cable.
#[test]
fn the_layers_under_a_row_are_one_tag() {
    let mut show = Show::new();
    let to = show.picture();
    let row = Row::new(RowId(70), RowKind::Picture);
    show.edit(vec![Change::AddRow { row, at: 0 }]);
    let under = Of::Under(RowId(70));
    let first = show.tag(under.clone(), to).unwrap();
    let patch = show.app.graph().default_workspace();
    let other = add_on(&mut show.app, "invert", patch);
    let second = show.tag(under, PortRef::new(other, "input")).unwrap();
    assert_eq!(first, second);
    show.app.duplicate_workspace(patch);
    assert_eq!(show.tags().len(), 1);
    let readers = |show: &Show| {
        let from = PortRef::new(first, tag::FRAME);
        show.app.graph().targets_of(from).count()
    };
    assert_eq!(readers(&show), 4);
    show.edit(vec![Change::RemoveRow(RowId(70))]);
    assert_eq!((show.tags().len(), readers(&show)), (0, 0));
    show.app.undo();
    assert_eq!((show.tags().len(), readers(&show)), (1, 4));
}

/// **A patch is laid over the layers under a row in one step**: its workspace, an Output as large as the
/// film with those layers in it, and the clip, whose box is a window. The clip is selected and the patch in
/// front, and one undo takes all of it away.
#[test]
fn a_patch_is_laid_over_what_is_under_a_row_in_one_step() {
    let mut show = Show::new();
    show.edit(vec![Change::Frame(1080, 1920)]);
    let (steps, tabs) = (show.app.undo_len(), show.app.graph().workspaces().len());
    let was = show.held().clone();
    show.app.cover(show.timeline, None, 40);

    let [(tag, Of::Under(row))] = &show.tags()[..] else {
        panic!("{:?}", show.tags());
    };
    let (tag, row) = (*tag, *row);
    assert_eq!(show.held().rows[0].id, row, "in front of them all");
    let [clip] = &show.held().rows[0].clips[..] else {
        panic!("one clip");
    };
    let (id, output) = (clip.id, clip.source.output().unwrap());
    assert_eq!((clip.start, clip.length, clip.window), (40, 150, true));
    let graph = show.app.graph();
    let from = graph.source_of(PortRef::new(output, "input"));
    assert_eq!(from, Some(PortRef::new(tag, tag::FRAME)));
    let made = graph.get(output).unwrap();
    assert_eq!(
        supersilvia::nodes::output::resolution_of(made),
        (1080, 1920)
    );
    assert_eq!(graph.patch_of(output), show.app.active_workspace());
    assert_eq!(graph.workspaces().len(), tabs + 1);
    assert_eq!(show.app.undo_len(), steps + 1);
    let timeline = show.timeline;
    assert_eq!(show.app.desk_mut(timeline).selected, [id].into());

    show.app.undo();
    assert_eq!(show.held().rows, was.rows);
    assert_eq!(show.app.graph().workspaces().len(), tabs);
    assert!(show.tags().is_empty() && show.app.graph().get(output).is_none());
    show.app.redo();
    assert_eq!(show.tags(), [(tag, Of::Under(row))]);

    // Under the row at the back there is nothing, and that leaves all of it as it is.
    let (steps, back) = (show.app.undo_len(), show.row(RowKind::Sound));
    for row in [back, RowId(99)] {
        show.app.cover(show.timeline, Some(row), 0);
    }
    assert_eq!(show.app.undo_len(), steps);
    assert_eq!(show.app.graph().workspaces().len(), tabs + 1);
}

/// **A clip has a copy of its patch in one step**: the copy is beside the patch and has a tab, and the clip
/// plays it with everything else about it as it was, while the timeline stays in front. Any other clip of
/// the patch, and the patch, are left as they are.
#[test]
fn a_clip_has_a_copy_of_its_patch_in_one_step() {
    let mut show = Show::new();
    let output = show.output;
    show.lay(output);
    show.lay(output);
    let [upper, lower] = [0, 1].map(|at| show.held().rows[at].clone());
    let (row, low) = (upper.id, upper.clips[0].id);
    let place = Change::Put {
        row,
        clip: Clip {
            window: true,
            ..Clip::new(low, Source::Output(output), 7, 33)
        },
    };
    show.edit(vec![place]);
    let was = show.held().clip(low).unwrap().clone();
    let patch = show.app.graph().patch_of(output).unwrap();
    let (steps, tabs) = (show.app.undo_len(), show.app.graph().workspaces().len());
    show.app.duplicate_patch(show.timeline, low);

    let graph = show.app.graph();
    let copy = show.held().clip(low).unwrap().source.output().unwrap();
    assert_ne!(copy, output);
    let mut now = was.clone();
    now.source = Source::Output(copy);
    assert_eq!(show.held().clip(low), Some(&now), "only what it plays");
    assert_eq!(show.held().rows[1], lower, "the other clip of it");
    let on = graph.patch_of(copy).unwrap();
    let at = |id| graph.workspaces().iter().position(|w| w.id == id).unwrap();
    assert_eq!(at(on), at(patch) + 1);
    let name = &graph.workspace(patch).unwrap().name;
    assert_eq!(graph.workspace(on).unwrap().name, format!("{name} copy"));
    let from = graph.source_of(PortRef::new(copy, "input")).unwrap().node;
    assert!(from != show.invert && graph.get(from).unwrap().def.slug == "invert");
    assert_eq!(show.app.active_workspace(), Some(show.on));
    assert!(show.app.open_workspaces().contains(&on));
    assert_eq!(show.app.undo_len(), steps + 1);

    show.app.undo();
    assert_eq!(show.held().clip(low), Some(&was));
    assert_eq!(show.app.graph().workspaces().len(), tabs);
    show.app.redo();
    assert_eq!(show.held().clip(low), Some(&now));

    // One that is locked cannot change, and a file is no patch.
    show.edit(vec![Change::Lock(row, true)]);
    let steps = show.app.undo_len();
    for clip in [low, PICTURE, ClipId(999)] {
        show.app.duplicate_patch(show.timeline, clip);
    }
    assert_eq!(show.app.undo_len(), steps);
    assert_eq!(show.app.graph().workspaces().len(), tabs + 1);
}

/// **The copy has the layers under the clip's own row**, where the patch has those under another's: a clip
/// that was copied to the row in front is then of what is under it there. A row by itself stays that row.
#[test]
fn the_copy_of_a_patch_is_of_what_is_under_its_clip() {
    let mut show = Show::new();
    show.app.cover(show.timeline, None, 0);
    let low = show.held().rows[0].clone();
    let output = low.clips[0].source.output().unwrap();
    let patch = show.app.graph().patch_of(output).unwrap();
    let mix = add_on(&mut show.app, "mix", patch);
    let picture = show.row_at_the_back();
    show.tag(Of::Row(picture), PortRef::new(mix, "a")).unwrap();
    show.lay(output);
    let front = show.held().rows[0].clone();
    let clip = front.clips[0].id;
    let into = |show: &Show, node, port| {
        let graph = show.app.graph();
        let from = graph.source_of(PortRef::new(node, port)).unwrap();
        graph.get(from.node).unwrap().tag().cloned().unwrap()
    };
    show.app.duplicate_patch(show.timeline, clip);

    let copy = show.held().clip(clip).unwrap().source.output().unwrap();
    assert_eq!(into(&show, copy, "input"), Of::Under(front.id));
    assert_eq!(into(&show, output, "input"), Of::Under(low.id));
    let on = show.app.graph().patch_of(copy).unwrap();
    let there: Vec<_> = show.app.graph().on_workspace(on).collect();
    let (mix, _) = there.iter().find(|(_, n)| n.def.slug == "mix").unwrap();
    assert_eq!(into(&show, *mix, "a"), Of::Row(picture));

    // Of a clip on the row at the back, with nothing under it, the copy has what the patch has.
    let mut clip = Clip::new(ClipId(900), Source::Output(output), 200, 20);
    clip.window = true;
    let put = Change::Put { row: picture, clip };
    show.edit(vec![put]);
    show.app.duplicate_patch(show.timeline, ClipId(900));
    let back = show.held().clip(ClipId(900)).unwrap();
    let copy = back.source.output().unwrap();
    assert_ne!(copy, output);
    assert_eq!(into(&show, copy, "input"), Of::Under(low.id));
}

/// What a patch is of is the pictures cabled into its Output, whatever they go through: the first and how
/// many more. Of another timeline's it says whose, and a sound is none.
#[test]
fn a_patch_is_said_to_be_of_what_goes_into_it() {
    let mut show = Show::new();
    let of = |show: &Show, here| show.app.graph().fed_by(show.output, here);
    assert_eq!(of(&show, show.timeline), None);
    let row = show.row(RowKind::Picture);
    show.tag(Of::Row(row), show.picture()).unwrap();
    assert_eq!(of(&show, show.timeline).as_deref(), Some("Picture 1"));

    show.app.add_workspace(WorkspaceKind::Timeline);
    let second = show.app.active_workspace().unwrap();
    let other = show.app.graph().timeline_on(second).unwrap().0;
    let name = show.app.graph().workspace(show.on).unwrap().name.clone();
    assert_eq!(of(&show, other), Some(format!("Picture 1 on {name}")));

    let patch = show.app.graph().default_workspace();
    let mix = add_on(&mut show.app, "mix", patch);
    connect(&mut show.app, (show.invert, "output"), (mix, "a"));
    connect(&mut show.app, (mix, "output"), (show.output, "input"));
    let heard = Of::Row(show.row(RowKind::Sound));
    show.tag(heard, PortRef::new(mix, "amount")).unwrap();
    assert_eq!(of(&show, show.timeline).as_deref(), Some("Picture 1"));
    show.tag(Of::clip(PICTURE), PortRef::new(mix, "b")).unwrap();
    let both = of(&show, show.timeline).unwrap();
    assert!(both.ends_with(" +1"), "{both}");
}

/// It goes on the row that was asked for, for as long as a still or up to the next clip there, and nowhere that
/// is locked, for words alone, or on another clip.
#[test]
fn what_is_laid_over_a_row_ends_where_the_next_clip_begins() {
    let mut show = Show::new();
    let (front, patch) = (RowId(70), Source::Output(show.output));
    let row = Row::new(front, RowKind::Picture);
    let clip = Clip::new(ClipId(80), Source::Picture("b.png".into()), 200, 50);
    let put = Change::Put { row: front, clip };
    show.edit(vec![Change::AddRow { row, at: 0 }, put]);
    let lies = |held: &Timeline, row, at| {
        let (changes, on) = covering(held, &patch, row, at)?;
        let Some(Change::Put { clip, .. }) = changes.last() else {
            panic!("{changes:?}");
        };
        Some((on, clip.start, clip.length))
    };
    let held = show.held().clone();
    let on = |at| lies(&held, Some(front), at);
    assert_eq!(on(0), Some((front, 0, 150)));
    assert_eq!(on(120), Some((front, 120, 80)));
    assert_eq!(on(199), Some((front, 199, 1)));
    assert_eq!((on(200), on(249)), (None, None));
    assert_eq!(on(250), Some((front, 250, 150)));
    // The one at the back has none under it, and a new one is in front.
    assert_eq!(lies(&held, Some(show.row_at_the_back()), 200), None);
    let new = lies(&held, None, 200).unwrap();
    assert!(held.row(new.0).is_none() && (new.1, new.2) == (200, 150));

    let mut locked = held.clone();
    locked.rows[0].locked = true;
    assert_eq!(lies(&locked, Some(front), 0), None);
    let mut said = held.clone();
    said.rows[0].captions = Some(Style::default());
    said.rows[0].clips.clear();
    assert_eq!(lies(&said, Some(front), 0), None);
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
    let under = Of::Under(show.row(RowKind::Picture));
    show.tag(under, PortRef::new(over, "input")).unwrap();
    let row = Row {
        captions: Some(Style::captions()),
        ..Row::new(RowId(70), RowKind::Picture)
    };
    show.edit(vec![Change::AddRow { row, at: 0 }]);
    let text = add_on(&mut show.app, "text", patch);
    let words = Of::Words(RowId(70));
    show.tag(words, PortRef::new(text, "words")).unwrap();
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
