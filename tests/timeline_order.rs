// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: what is drawn for the tags of a timeline, and before what. It is decided each tick, from
//! the clips on that frame.

mod common;

use common::{add_on, connect, picture_on};
use std::collections::HashSet;
use std::time::{Duration, Instant};
use supersilvia::graph::{NodeId, PortRef, WorkspaceId, WorkspaceKind};
use supersilvia::render::composite::TagView;
use supersilvia::render::{FrameJob, TagJob};
use supersilvia::timeline::edit::{Change, Edit};
use supersilvia::timeline::tag::Of;
use supersilvia::timeline::words::Words;
use supersilvia::timeline::{Clip, ClipId, Frames, RowId, Source, Timeline};
use supersilvia::transport::Command as Transport;
use supersilvia::{App, Command};

/// Two rows of a timeline, and patches that are clips on them or that clips are shown through.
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

    /// A clip of a word, shown through an Output.
    fn word(&mut self, row: RowId, from: Frames, to: Frames, through: NodeId) {
        self.clips += 1;
        let said = Source::Text(Words::new("a word"));
        let mut clip = Clip::new(ClipId(self.clips), said, from, to - from);
        clip.through = Some(through);
        self.edit(vec![Change::Put { row, clip }]);
    }

    /// A patch that inverts what `from` is: an Output.
    fn invert(&mut self) -> (NodeId, NodeId) {
        let tab = self.tab;
        let [invert, output] = ["invert", "output"].map(|slug| add_on(&mut self.app, slug, tab));
        connect(&mut self.app, (invert, "output"), (output, "input"));
        (invert, output)
    }

    fn tag(&mut self, of: Of, to: NodeId) -> PortRef {
        let timeline = self.timeline;
        let to = PortRef::new(to, "input");
        self.app.apply(Command::Tag { timeline, of, to }).unwrap();
        self.app.end_gesture();
        let mut cables = self.app.graph().connections().iter();
        cables.find(|c| c.to == to).unwrap().from
    }

    /// An inverted row, as an Output.
    fn inverted(&mut self, row: RowId) -> (PortRef, NodeId) {
        let (invert, output) = self.invert();
        (self.tag(Of::Row(row), invert), output)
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
        self.app
            .transport(Transport::Seek((frame as f64 + 0.5) / FPS));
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

fn tag(job: &FrameJob, port: PortRef, before: Option<NodeId>) -> &TagJob {
    let view = TagView { port, before };
    let found = job.tags.iter().find(|tag| tag.view == view);
    let views: Vec<_> = job.tags.iter().map(|tag| tag.view).collect();
    found.unwrap_or_else(|| panic!("no {view:?} among {views:?}"))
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
    assert_eq!(tag(&job, port, None).layers.len(), 1);
    let job = film.at(tab, 45);
    assert_eq!(among(&job, &all), [patch]);
    assert_eq!(tag(&job, port, None).layers, [], "off the clip");
    // With the timeline in front it is drawn for nothing: no clip has it and none of it is seen.
    let job = film.shown(10);
    assert_eq!(among(&job, &all), [other, ground, film.timeline]);
    let views: Vec<_> = job.tags.iter().map(|tag| tag.view).collect();
    assert_eq!(views, [], "a tag nobody reads this tick");
}

/// A row that is off is out of the film and still goes into a patch, and a clip that is off does
/// not.
#[test]
fn a_row_that_is_off_still_goes_into_a_patch() {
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
    assert_eq!(tag(&job, port, None).layers.len(), 1);
    let film_layers = job.outputs.iter().find_map(|o| o.layers.clone()).unwrap();
    assert_eq!(film_layers.layers.len(), 1, "of the film's own");

    let mut off = film.held().row(BACK).unwrap().clips[0].clone();
    off.off = true;
    let row = BACK;
    film.edit(vec![Change::Put { row, clip: off }]);
    let job = film.shown(10);
    assert_eq!(among(&job, &all), [patch, film.timeline]);
    assert_eq!(tag(&job, port, None).layers, []);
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

/// An Output on a clip of the tag it reads has that tag with every clip as it is, and one through
/// two Outputs does too. What else reads the tag has it as it is shown.
#[test]
fn an_output_on_a_clip_of_its_tag_has_the_tag_without_itself() {
    let mut film = Film::new();
    let (port, first) = film.inverted(BACK);
    // The second goes on from the first, and is what the clip is shown through.
    let (invert, second) = film.invert();
    connect(&mut film.app, (first, "frame"), (invert, "input"));
    film.word(BACK, 0, 30, second);
    let (_, reader) = film.inverted(BACK);
    film.put(FRONT, 0, 30, reader);

    // Its words are drawn on a thread of their own.
    let deadline = Instant::now() + Duration::from_secs(60);
    let job = loop {
        let job = film.shown(10);
        let there = job.tags.iter().any(|tag| !tag.layers.is_empty());
        if there {
            break job;
        }
        assert!(Instant::now() < deadline, "the words never came");
        std::thread::sleep(Duration::from_millis(2));
    };
    let all = [first, second, reader, film.timeline];
    assert_eq!(among(&job, &all), all);
    let through = |before| tag(&job, port, before).layers[0].shot.through;
    assert_eq!(through(Some(second)), None);
    assert_eq!(through(None), Some(second));
    let of = |node| job.outputs.iter().find(|o| o.node == node).unwrap();
    assert_eq!(of(first).tags[0].before, Some(second));
    assert_eq!(of(reader).tags[0].before, None);
    // No loop, so it all draws while the playhead stands.
    film.tick();
    assert!(film.app.synth_drawing().is_superset(&HashSet::from(all)));
}
