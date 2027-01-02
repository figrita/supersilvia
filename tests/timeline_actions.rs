// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: the rows of a timeline that press, and its marks that a Timeline node goes to.
//!
//! What a counter in a patch comes to is what was pressed. The timeline is of nothing else and its
//! tab is not in front.

mod common;

use common::{add_on, connect};
use supersilvia::graph::{NodeId, PortRef, Value, WorkspaceId};
use supersilvia::nodes::actionrow::{HITS, PRESS};
use supersilvia::nodes::timelineplayer::TIMELINE;
use supersilvia::timeline::edit::{Change, Edit};
use supersilvia::timeline::hits::{Hit, Hits};
use supersilvia::timeline::{Fps, Head};
use supersilvia::{App, Command, transport};

/// A tick, in seconds: a power of two, so that a place it is summed to is exact.
const TICK: f64 = 1.0 / 64.0;

/// A patch in front with a counter on it, and a timeline of two seconds with one row, which goes
/// into it.
struct Show {
    app: App,
    patch: WorkspaceId,
    counter: NodeId,
    timeline: NodeId,
    row: NodeId,
}

impl Show {
    fn new() -> Self {
        Self::of(App::headless())
    }

    fn of(mut app: App) -> Self {
        let patch = app.graph().default_workspace();
        let counter = add_on(&mut app, "counter", patch);
        app.open_workspace(patch);
        app.automate(PortRef::new(counter, "increment"), None);
        let row = actions(&app).pop().unwrap();
        let timeline = app.graph().timeline_of(row).unwrap().0;
        let mut show = Self {
            app,
            patch,
            counter,
            timeline,
            row,
        };
        show.edit(vec![Change::Range(Some((0, 60)))]);
        show
    }

    fn edit(&mut self, changes: Vec<Change>) {
        let node = self.timeline;
        let edit = Edit::new("Edit", changes);
        self.app
            .apply(Command::EditTimeline { node, edit })
            .unwrap();
        self.app.end_gesture();
    }

    fn held(&self, row: NodeId) -> &Hits {
        self.app.graph().get(row).unwrap().hits().unwrap()
    }

    /// Hits of a tenth of a second at these on a row.
    fn strike(&mut self, row: NodeId, at: &[f64]) {
        let mut held = Hits::new(self.held(row).name.clone());
        for at in at {
            held.put(Hit::new(*at, 0.1));
        }
        let value = Value::Hits(held);
        let (node, key) = (row, HITS);
        let set = Command::SetValue { node, key, value };
        self.app.apply(set).unwrap();
        self.app.end_gesture();
    }

    fn set(&mut self, node: NodeId, key: &'static str, value: Value) {
        let set = Command::SetValue { node, key, value };
        self.app.apply(set).unwrap();
        self.app.end_gesture();
    }

    fn name(&mut self, row: NodeId, number: u32, name: &str) {
        let mut held = self.held(row).clone();
        held.rename(number, name);
        self.set(row, HITS, Value::Hits(held));
    }

    fn tick(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.app.push_inputs();
            self.app.publish_plan();
            self.app.tick(TICK as f32);
        }
    }

    fn told(&mut self, command: transport::Command) {
        self.app.timeline_transport(self.timeline, command);
    }

    fn play(&mut self, seconds: f64) {
        self.told(transport::Command::Play);
        self.tick((seconds / TICK).round() as usize);
    }

    fn head(&self) -> Head {
        self.app.timeline_head(self.timeline)
    }

    /// How often this counter was pressed: each is a hundredth of what it goes up to.
    fn count(&self, counter: NodeId) -> f64 {
        let value = self.app.uniform(PortRef::new(counter, "value")).unwrap();
        (value * 100.0).round()
    }

    fn pressed(&self) -> f64 {
        self.count(self.counter)
    }

    fn transport(&mut self) -> NodeId {
        let node = add_on(&mut self.app, "timelineplayer", self.patch);
        let (key, value) = (TIMELINE, Value::Cue(self.timeline));
        let set = Command::SetValue { node, key, value };
        self.app.apply(set).unwrap();
        self.app.end_gesture();
        node
    }

    fn press(&mut self, node: NodeId, key: &'static str) {
        for down in [true, false] {
            self.app.press(PortRef::new(node, key), down);
            self.tick(1);
        }
    }
}

fn actions(app: &App) -> Vec<NodeId> {
    let rows = app.graph().iter().filter(|(_, n)| n.hits().is_some());
    rows.map(|(id, _)| id).collect()
}

/// The menu of a button makes a row of its name with nothing on it, cabled into it, in one step.
#[test]
fn a_row_is_made_for_a_button_in_one_step() {
    let mut show = Show::new();
    assert_eq!(show.held(show.row), &Hits::new("Increment".into()));
    let to = PortRef::new(show.counter, "increment");
    let from = PortRef::new(show.row, PRESS);
    assert!(show.app.graph().targets_of(from).eq([to]));

    let steps = show.app.undo_len();
    let to = PortRef::new(show.counter, "reset");
    show.app.automate(to, Some(show.timeline));
    assert_eq!(show.app.undo_len(), steps + 1);
    let made = actions(&show.app).pop().unwrap();
    assert_eq!(show.held(made).name, "Reset");
    assert_eq!(show.app.graph().timeline_of(made).unwrap().0, show.timeline);

    let (timeline, row) = (show.timeline, Hits::new("Kick".to_owned()));
    show.app
        .apply(Command::AddEventRow { timeline, row })
        .unwrap();
    show.app.end_gesture();
    let kick = actions(&show.app).pop().unwrap();
    assert_eq!(show.held(kick).name, "Kick");
    show.app.undo();
    assert_eq!(actions(&show.app), [show.row, made]);
    let on = show.app.graph().default_workspace();
    let no = Command::AddEventRow {
        timeline: add_on(&mut show.app, "mosaic", on),
        row: Hits::default(),
    };
    assert!(show.app.apply(no).is_err(), "a mosaic has no rows");
}

/// Four rows of a beat into four buttons, for eight bars of a loop.
#[test]
fn four_rows_are_a_drumbeat() {
    let mut show = Show::new();
    show.edit(vec![Change::Looping(true)]);
    let beats: [&[f64]; 4] = [
        &[0.0, 0.5, 1.0, 1.5],
        &[0.5, 1.5],
        &[0.0, 0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75],
        &[1.875],
    ];
    let mut kit = Vec::new();
    for hits in beats {
        let counter = add_on(&mut show.app, "counter", show.patch);
        let to = PortRef::new(counter, "increment");
        show.app.automate(to, Some(show.timeline));
        let row = actions(&show.app).pop().unwrap();
        show.strike(row, hits);
        kit.push((counter, hits.len() as f64));
    }
    show.app.open_workspace(show.patch);
    show.tick(3);
    // To just before the ninth bar, whose first beat is not theirs.
    show.told(transport::Command::Play);
    show.tick(8 * 128 - 1);
    for (counter, hits) in kit {
        assert_eq!(show.count(counter), 8.0 * hits);
    }
}

/// A hit is pressed by playing over it, from wherever the playhead was put, once each time round: not
/// by being passed over, not where nothing plays, and not again when it is gone on from.
#[test]
fn a_hit_is_pressed_by_playing_over_it() {
    let mut show = Show::new();
    show.strike(show.row, &[0.5, 1.0, 1.5]);
    show.tick(4);
    show.told(transport::Command::Seek(1.75));
    show.tick(4);
    assert_eq!(show.pressed(), 0.0, "put past them all");
    show.told(transport::Command::Seek(0.75));
    show.play(0.5);
    assert_eq!(show.pressed(), 1.0, "the one there was from there");
    show.told(transport::Command::Pause);
    show.tick(5);
    show.told(transport::Command::Play);
    show.tick(8);
    assert_eq!(show.pressed(), 1.0, "gone on from after it");

    show.told(transport::Command::Seek(1.5));
    show.tick(1);
    assert_eq!(show.pressed(), 2.0, "put on one, it is played");
    show.told(transport::Command::Pause);
    show.told(transport::Command::Seek(0.5));
    show.tick(5);
    assert_eq!(show.pressed(), 2.0, "stopped on one");
    show.play(TICK);
    assert_eq!(show.pressed(), 3.0);
}

/// A button is held for as long as its hit is, and let go where the timeline is stopped.
#[test]
fn a_hit_holds_what_it_presses() {
    let mut show = Show::new();
    let envelope = add_on(&mut show.app, "adsr", show.patch);
    connect(&mut show.app, (show.row, PRESS), (envelope, "gate"));
    let mut held = Hits::new(String::new());
    held.put(Hit::new(0.5, 1.0));
    let (node, key, value) = (show.row, HITS, Value::Hits(held));
    let set = Command::SetValue { node, key, value };
    show.app.apply(set).unwrap();
    show.app.end_gesture();
    let level = |show: &Show| show.app.uniform(PortRef::new(envelope, "value")).unwrap();
    show.play(0.4);
    assert_eq!(level(&show), 0.0);
    show.tick(32);
    assert!((level(&show) - 0.7).abs() < 0.05, "{}", level(&show));
    show.tick(28);
    assert!(level(&show) > 0.6, "still down");
    show.tick(40);
    assert!(level(&show) < 0.05, "let go: {}", level(&show));

    show.told(transport::Command::Seek(0.5));
    show.tick(32);
    assert!(level(&show) > 0.6);
    show.told(transport::Command::Pause);
    show.tick(32);
    assert!(level(&show) < 0.05, "stopped: {}", level(&show));
}

/// Hits are where they were at another frame rate, and wherever they are between frames.
#[test]
fn a_hit_stays_at_its_moment_when_the_frame_rate_changes() {
    let mut show = Show::new();
    show.strike(show.row, &[0.3141, 1.2345]);
    let was = show.held(show.row).clone();
    show.edit(vec![Change::Fps(Fps::whole(24))]);
    assert_eq!(show.held(show.row), &was);
    show.play(0.3125);
    assert_eq!(show.pressed(), 0.0);
    show.tick(1);
    assert_eq!(show.pressed(), 1.0);
}

/// A row is in the file and in a copy of its timeline. The copy's goes into nothing that plays on
/// from the first one.
#[test]
fn a_row_comes_back_from_its_file_and_goes_with_a_copy() {
    let root = std::env::temp_dir().join(format!("supersilvia-actions-{}", std::process::id()));
    std::fs::remove_dir_all(&root).ok();
    let mut app = App::headless();
    app.new_project(root.clone());
    let mut show = Show::of(app);
    show.strike(show.row, &[0.0, 0.123_456_789, 1.5]);
    show.name(show.row, 2, "Drop");
    let grid = supersilvia::timeline::grid::Grid {
        tempo: 174.5,
        step: supersilvia::timeline::grid::Step::Triplet,
    };
    show.edit(vec![Change::Grid(grid)]);
    show.app.save_project().unwrap();
    let was = show.held(show.row).clone();

    let mut again = App::headless();
    again.open_project(root.clone());
    let show = Show { app: again, ..show };
    assert_eq!(show.held(show.row), &was);
    let (timeline, held) = show.app.graph().timeline_of(show.row).unwrap();
    assert_eq!((timeline, held.grid), (show.timeline, grid));

    let Show { mut app, row, .. } = show;
    let on = app
        .graph()
        .get(timeline)
        .unwrap()
        .workspaces
        .first()
        .copied();
    app.duplicate_workspace(on.unwrap());
    let copy = *actions(&app).last().unwrap();
    assert_ne!(copy, row);
    let graph = app.graph();
    assert_ne!(graph.timeline_of(copy).unwrap().0, timeline);
    assert_eq!(graph.get(copy).unwrap().hits(), Some(&was));
    assert_eq!(graph.targets_of(PortRef::new(copy, PRESS)).count(), 0);
    std::fs::remove_dir_all(root).unwrap();
}

/// What a file says of a row is made what it can be.
#[test]
fn a_row_of_a_file_nobody_should_have_is_mended() {
    let read = |text: &str| serde_json::from_str::<Hits>(text).unwrap();
    let odd = r#"{"name":"a","hits":[{"at":2,"long":9e99},{"at":-1,"long":1},{"at":1,"long":-4},
        {"at":1.001,"long":1},{"at":1e300,"long":1}]}"#;
    let row = read(odd);
    let at: Vec<f64> = row.hits().iter().map(|hit| hit.at).collect();
    assert_eq!(at, [1.0, 2.0]);
    assert!(row.hits().iter().all(|h| h.long > 0.0 && h.long < 1e12));
}

/// **A Timeline node goes to the events of a row by number**, playing on where it played and staying
/// stopped where it was. One that is not there moves nothing.
#[test]
fn a_transport_goes_to_an_event() {
    let mut show = Show::new();
    let node = show.transport();
    show.strike(show.row, &[0.5, 1.0, 1.5]);

    show.press(node, "event2");
    let stopped = Head {
        at: 1.0,
        playing: false,
    };
    assert_eq!(show.head(), stopped);
    show.play(0.25);
    show.press(node, "event1");
    let head = show.head();
    assert!(head.playing && (0.5..0.55).contains(&head.at), "{head:?}");
    let at = head.at;
    show.press(node, "event9");
    assert!((show.head().at - at - 2.0 * TICK).abs() < 1e-6);

    // By a number, whatever comes to be before it.
    let mut held = show.held(show.row).clone();
    held.put(Hit::new(0.0, 0.1).named("Intro"));
    show.set(show.row, HITS, Value::Hits(held));
    show.told(transport::Command::Pause);
    for (number, at) in [(3.0, 1.5), (4.0, 0.0), (2.0, 1.0), (40.0, 1.0)] {
        let (key, value) = ("number", supersilvia::graph::ControlValue::Float(number));
        let set = Command::SetControl { node, key, value };
        show.app.apply(set).unwrap();
        show.app.end_gesture();
        show.press(node, "go");
        assert!(
            (show.head().at - at).abs() < 1e-6,
            "{number}: {:?}",
            show.head()
        );
    }
}

/// **It jumps in one row**: the first, until another is picked, and the first again where that one is gone.
/// Next and Previous go along it, and round it where the timeline goes round.
#[test]
fn a_transport_goes_along_the_row_it_is_given() {
    let mut show = Show::new();
    let node = show.transport();
    show.strike(show.row, &[0.25]);
    let (timeline, row) = (show.timeline, Hits::new("Song".into()));
    let add = Command::AddEventRow { timeline, row };
    show.app.apply(add).unwrap();
    show.app.end_gesture();
    let song = *actions(&show.app).last().unwrap();
    show.strike(song, &[0.5, 1.0, 1.5]);
    show.edit(vec![Change::Looping(false)]);
    let goes = |show: &mut Show, key: &'static str| {
        show.press(node, key);
        show.head().at
    };
    assert_eq!(
        goes(&mut show, "next"),
        0.25,
        "the first row, with none picked"
    );
    show.set(
        node,
        supersilvia::nodes::timelineplayer::LANE,
        Value::Lane(song),
    );
    for at in [0.5, 1.0, 1.5, 1.5] {
        assert_eq!(goes(&mut show, "next"), at);
    }
    for at in [1.0, 0.5, 0.5] {
        assert_eq!(goes(&mut show, "previous"), at);
    }
    show.edit(vec![Change::Looping(true)]);
    for (key, at) in [("previous", 1.5), ("next", 0.5), ("next", 1.0)] {
        assert_eq!(goes(&mut show, key), at, "{key}");
    }
    // Just begun, Previous is the one before; further into it, the one that plays from its start.
    show.play(0.1);
    assert!((0.5..0.55).contains(&goes(&mut show, "previous")));
    show.tick(28);
    assert!((0.5..0.55).contains(&goes(&mut show, "previous")));

    show.told(transport::Command::Pause);
    show.app.apply(Command::RemoveNodes(vec![song])).unwrap();
    show.app.end_gesture();
    assert_eq!(goes(&mut show, "event1"), 0.25);
}

/// **An event goes to an event**: two seconds that come round to the middle every time, with nothing to
/// loop them, and what is between is played once.
#[test]
fn an_event_goes_to_an_event() {
    let mut show = Show::new();
    let node = show.transport();
    show.strike(show.row, &[0.25, 1.0, 1.25]);
    show.app
        .automate(PortRef::new(node, "event2"), Some(show.timeline));
    let back = actions(&show.app).pop().unwrap();
    show.strike(back, &[1.5]);
    show.app.open_workspace(show.patch);
    show.tick(1);
    show.play(1.5);
    // Ten times round the half second after the event.
    show.tick(10 * 32);
    let head = show.head();
    assert!(head.playing && (1.0..=1.52).contains(&head.at), "{head:?}");
    // The one it goes to is played as well.
    assert_eq!(show.pressed(), 2.0 + 2.0 * 10.0 + 1.0);
}

/// **A row says which event it is at and how far it is to the next**, wherever the playhead is put and
/// whether or not it plays.
#[test]
fn a_row_says_where_it_is() {
    use supersilvia::nodes::actionrow::{NAME, PROGRESS};
    let mut show = Show::new();
    show.strike(show.row, &[0.5, 1.5]);
    show.name(show.row, 1, "Am7");
    show.name(show.row, 2, "F");
    let words = add_on(&mut show.app, "textvalue", show.patch);
    connect(&mut show.app, (show.row, NAME), (words, "words"));
    let number = add_on(&mut show.app, "number", show.patch);
    connect(&mut show.app, (show.row, PROGRESS), (number, "value"));
    for (at, name, far) in [
        (0.25, "", 0.0),
        (0.5, "Am7", 0.0),
        (0.75, "Am7", 0.25),
        (1.5, "F", 0.0),
        (1.75, "F", 0.25),
    ] {
        show.told(transport::Command::Seek(at));
        show.tick(3);
        let port = |key| PortRef::new(show.row, key);
        assert_eq!(
            show.app.snapshot().texts.get(&port(NAME)).map(|t| &**t),
            Some(name),
            "{at}"
        );
        let is = show.app.uniform(port(PROGRESS)).unwrap();
        assert!((is - far).abs() < 1e-6, "{at}: {is}");
    }
}
