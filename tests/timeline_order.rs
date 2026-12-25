// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: what is drawn for the tags of a timeline, and before what. It is decided each tick, from
//! the clips on that frame.

mod common;

use common::{add_on, connect, picture_on};
use supersilvia::graph::{NodeId, PortRef, WorkspaceId, WorkspaceKind};
use supersilvia::render::{FrameJob, TagJob};
use supersilvia::timeline::edit::{Change, Edit};
use supersilvia::timeline::tag::Of;
use supersilvia::timeline::{Clip, ClipId, Frames, RowId, Source, Timeline};
use supersilvia::transport::Command as Transport;
use supersilvia::{App, Command};

/// Two rows of a timeline, and patches that are clips on them.
struct Film {
    app: App,
    timeline: NodeId,
    on: WorkspaceId,
    /// Where a patch is made.
    tab: WorkspaceId,
    clips: u32,
}

const BACK: RowId = RowId(80);
const FRONT: RowId = RowId(90);

/// The timeline's own 30 frames a second.
const FPS: f64 = 30.0;

impl Film {
    fn new() -> Self {
        let mut app = App::headless();
        let tab = app.graph().default_workspace();
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().unwrap();
        let (timeline, held) = app.graph().timeline_on(on).unwrap();
        let rows = [(FRONT, 1), (BACK, 0)].map(|(id, at)| {
            let mut row = held.rows[0].clone();
            row.id = id;
            Change::AddRow { row, at }
        });
        let mut film = Self {
            app,
            timeline,
            on,
            tab,
            clips: 100,
        };
        film.edit(rows.to_vec());
        film
    }

    fn edit(&mut self, changes: Vec<Change>) {
        let node = self.timeline;
        let edit = Edit::new("Edit", changes);
        self.app
            .apply(Command::EditTimeline { node, edit })
            .unwrap();
        self.app.end_gesture();
    }

    fn held(&self) -> &Timeline {
        self.app.graph().timeline_on(self.on).unwrap().1
    }

    /// A clip of a checkerboard of its own.
    fn clip(&mut self, row: RowId, from: Frames, to: Frames) -> NodeId {
        let of = picture_on(&mut self.app, self.tab);
        self.put(row, from, to, of);
        of
    }

    fn put(&mut self, row: RowId, from: Frames, to: Frames, of: NodeId) {
        self.clips += 1;
        let clip = Clip::new(ClipId(self.clips), Source::Output(of), from, to - from);
        self.edit(vec![Change::Put { row, clip }]);
    }

    fn tag(&mut self, of: Of, to: NodeId) -> PortRef {
        let timeline = self.timeline;
        let to = PortRef::new(to, "input");
        self.app.apply(Command::Tag { timeline, of, to }).unwrap();
        self.app.end_gesture();
        let mut cables = self.app.graph().connections().iter();
        cables.find(|c| c.to == to).unwrap().from
    }

    /// An Output of a tag, inverted.
    fn inverted_of(&mut self, of: Of) -> (PortRef, NodeId) {
        let tab = self.tab;
        let [invert, output] = ["invert", "output"].map(|slug| add_on(&mut self.app, slug, tab));
        connect(&mut self.app, (invert, "output"), (output, "input"));
        (self.tag(of, invert), output)
    }

    fn inverted(&mut self, row: RowId) -> (PortRef, NodeId) {
        self.inverted_of(Of::Row(row))
    }

    fn tick(&mut self) {
        self.app.push_inputs();
        self.app.publish_plan();
        self.app.tick(0.0);
    }

    /// The tick on which the playhead comes to `frame` with this tab in front.
    fn at(&mut self, tab: WorkspaceId, frame: Frames) -> FrameJob {
        self.app.open_workspace(tab);
        self.tick();
        let seek = Transport::Seek((frame as f64 + 0.5) / FPS);
        self.app.timeline_transport(self.timeline, seek);
        self.tick();
        self.app.build_frame_job()
    }

    /// The same with the timeline in front.
    fn shown(&mut self, frame: Frames) -> FrameJob {
        self.at(self.on, frame)
    }
}

/// The Outputs that draw, in the order they do.
fn drawn(job: &FrameJob) -> Vec<NodeId> {
    let outputs = job.outputs.iter().filter(|o| o.mode.draws());
    outputs.map(|o| o.node).collect()
}

/// The order these draw in.
fn among(job: &FrameJob, these: &[NodeId]) -> Vec<NodeId> {
    let drawn = drawn(job).into_iter();
    drawn.filter(|node| these.contains(node)).collect()
}

fn tag(job: &FrameJob, port: PortRef) -> &TagJob {
    let found = job.tags.iter().find(|tag| tag.port == port);
    found.unwrap_or_else(|| panic!("no {port:?} among {} tags", job.tags.len()))
}

/// What reads a row's tag has the clips on that row and frame, and draws after the Outputs on them.
/// Off them it draws alone, and the timeline itself is not drawn for it.
#[test]
fn a_patch_in_front_has_the_clips_its_tag_has_on_the_frame() {
    let mut film = Film::new();
    let other = film.clip(FRONT, 0, 60);
    let ground = film.clip(BACK, 0, 30);
    film.app.add_workspace(WorkspaceKind::Video);
    let tab = film.app.active_workspace().unwrap();
    film.tab = tab;
    let (port, patch) = film.inverted(BACK);

    let all = [ground, other, patch, film.timeline];
    let job = film.at(tab, 10);
    assert_eq!(among(&job, &all), [ground, patch]);
    assert_eq!(tag(&job, port).layers.len(), 1);
    let job = film.at(tab, 45);
    assert_eq!(among(&job, &all), [patch]);
    assert_eq!(tag(&job, port).layers, [], "off the clip");
    // With the timeline in front it is drawn for nothing: no clip has it and none of it is seen.
    let job = film.shown(10);
    assert_eq!(among(&job, &all), [other, ground, film.timeline]);
    assert!(job.tags.is_empty(), "a tag nobody reads this tick");
}

/// **What is off is out of the film, and its own cable carries it still**: a row's its clips that are
/// on, and a clip's the clip.
#[test]
fn what_is_off_still_goes_into_a_patch() {
    let mut film = Film::new();
    let ground = film.clip(BACK, 0, 30);
    let (port, patch) = film.inverted(BACK);
    film.put(FRONT, 0, 30, patch);
    film.edit(vec![Change::SetRow {
        id: BACK,
        name: String::new(),
        off: true,
    }]);
    let job = film.shown(10);
    let all = [ground, patch, film.timeline];
    assert_eq!(among(&job, &all), all);
    assert_eq!(tag(&job, port).layers.len(), 1);
    let film_layers = job.outputs.iter().find_map(|o| o.layers.clone()).unwrap();
    assert_eq!(film_layers.layers.len(), 1, "of the film's own");

    let mut off = film.held().row(BACK).unwrap().clips[0].clone();
    off.off = true;
    let row = BACK;
    film.edit(vec![Change::Put { row, clip: off }]);
    let job = film.shown(10);
    assert_eq!(among(&job, &all), [patch, film.timeline]);
    assert_eq!(tag(&job, port).layers, []);

    let clip = film.held().row(BACK).unwrap().clips[0].id;
    let (port, own) = film.inverted_of(Of::clip(clip));
    film.put(FRONT, 30, 60, own);
    let mut stays = film.held().clip(clip).unwrap().clone();
    stays.length = 60;
    film.edit(vec![Change::Put { row, clip: stays }]);
    let job = film.shown(40);
    let all = [ground, patch, own, film.timeline];
    assert_eq!(among(&job, &all), [ground, own, film.timeline]);
    assert_eq!(tag(&job, port).layers.len(), 1);
}

/// Two patches, each on a clip of the row the other reads: whichever is on the frame draws first,
/// and there is no loop but where they are on one frame. There it reads the last frame, and stands
/// while the playhead does.
#[test]
fn the_order_is_of_the_clips_on_the_frame() {
    let mut film = Film::new();
    let (_, of_back) = film.inverted(BACK);
    let (_, of_front) = film.inverted(FRONT);
    film.put(BACK, 0, 40, of_front);
    film.put(FRONT, 30, 60, of_back);

    let both = [of_back, of_front];
    // One clip on, whose patch reads a row with nothing on it.
    assert_eq!(among(&film.shown(10), &both), [of_front]);
    assert_eq!(among(&film.shown(50), &both), [of_back]);
    // Neither of those is a loop, so both draw on a tick the playhead stands still.
    for (at, patch) in [(10, of_front), (50, of_back)] {
        film.shown(at);
        film.tick();
        assert!(film.app.synth_drawing().contains(&patch), "at {at}");
    }
    let job = film.shown(35);
    assert_eq!(among(&job, &both).len(), 2, "each once");
    film.tick();
    let still = film.app.synth_drawing();
    assert!(!both.iter().any(|patch| still.contains(patch)), "a loop");
}

/// The Outputs on a tag's clips draw before what reads the tag, whichever was made first.
#[test]
fn what_is_on_a_tag_draws_before_what_reads_it() {
    let mut film = Film::new();
    let (_, reader) = film.inverted(BACK);
    let ground = film.clip(BACK, 0, 30);
    film.put(FRONT, 0, 30, reader);
    assert!(ground > reader);
    let all = [ground, reader, film.timeline];
    assert_eq!(among(&film.shown(10), &all), all);
}

/// **A tag is one picture for all that read it.** An Output that is a clip on the row it reads is a
/// loop, as any Output that reads itself is: it stands while the playhead does. What else reads the
/// row is none.
#[test]
fn every_reader_of_a_row_has_the_same_of_it() {
    let mut film = Film::new();
    let (port, itself) = film.inverted(BACK);
    film.put(BACK, 0, 30, itself);
    let (same, reader) = film.inverted(BACK);
    assert_eq!(same, port);
    film.put(FRONT, 0, 30, reader);

    let all = [itself, reader, film.timeline];
    let job = film.shown(10);
    assert_eq!(among(&job, &all), all);
    assert_eq!(job.tags.len(), 1);
    assert_eq!(tag(&job, port).layers[0].shot.output(), Some(itself));
    for node in [itself, reader] {
        let of = job.outputs.iter().find(|o| o.node == node).unwrap();
        assert_eq!(of.tags, [port]);
    }
    film.tick();
    let still = film.app.synth_drawing();
    assert!(!still.contains(&itself) && still.contains(&reader));
}
