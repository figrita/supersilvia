// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: timelines that run by themselves, and the Timeline node that plays them from a canvas: by a
//! button, a note and the end of another timeline, with every tab of theirs put away.

mod common;

use common::{add_on, connect};
use supersilvia::graph::{NodeId, PortRef, Value, WorkspaceId};
use supersilvia::midi::{Kind, Message, Trigger};
use supersilvia::nodes::timelineplayer::TIMELINE;
use supersilvia::timeline::Head;
use supersilvia::timeline::edit::{Change, Edit};
use supersilvia::{App, Command, transport};

/// A tick, in seconds: a power of two, so that a place it is summed to is exact.
const TICK: f64 = 1.0 / 64.0;

/// A patch in front with a mosaic on it, whose numbers timelines of nothing else move.
struct Show {
    app: App,
    patch: WorkspaceId,
    mosaic: NodeId,
}

impl Show {
    fn new() -> Self {
        Self::of(App::headless())
    }

    fn of(mut app: App) -> Self {
        let patch = app.graph().default_workspace();
        let mosaic = add_on(&mut app, "mosaic", patch);
        app.open_workspace(patch);
        Self { app, patch, mosaic }
    }

    /// A timeline for one of the mosaic's numbers, as its menu makes one: 30 frames of a second, once
    /// through where it does not loop.
    fn lane(&mut self, key: &'static str, looping: bool) -> NodeId {
        self.app.automate(PortRef::new(self.mosaic, key), None);
        let node = self.timelines().pop().unwrap();
        let changes = vec![Change::Range(Some((0, 30))), Change::Looping(looping)];
        self.edit(node, changes);
        node
    }

    fn edit(&mut self, node: NodeId, changes: Vec<Change>) {
        let edit = Edit::new("Edit", changes);
        self.app
            .apply(Command::EditTimeline { node, edit })
            .unwrap();
        self.app.end_gesture();
    }

    fn timelines(&self) -> Vec<NodeId> {
        let all = self.app.graph().iter();
        all.filter_map(|(id, n)| n.timeline().map(|_| id)).collect()
    }

    /// A Timeline node of this timeline on the patch.
    fn transport(&mut self, timeline: NodeId) -> NodeId {
        let node = add_on(&mut self.app, "timelineplayer", self.patch);
        self.cue(node, timeline);
        node
    }

    fn cue(&mut self, node: NodeId, timeline: NodeId) {
        let value = Value::Cue(timeline);
        let key = TIMELINE;
        let set = Command::SetValue { node, key, value };
        self.app.apply(set).unwrap();
        self.app.end_gesture();
    }

    fn tick(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.app.push_inputs();
            self.app.publish_plan();
            self.app.tick(TICK as f32);
        }
    }

    /// A press of a button, down for a tick and up for one.
    fn press(&mut self, node: NodeId, key: &'static str) {
        for down in [true, false] {
            self.app.press(PortRef::new(node, key), down);
            self.tick(1);
        }
    }

    fn head(&self, timeline: NodeId) -> Head {
        self.app.timeline_head(timeline)
    }

    fn says(&self, node: NodeId) -> String {
        self.app.cpu_report(node)
    }

    /// Put every tab but one away.
    fn close_all_but(&mut self, one: WorkspaceId) {
        self.app.open_workspace(one);
        for tab in self.app.open_workspaces().clone() {
            if tab != one {
                self.app.close_workspace(tab);
            }
        }
    }
}

fn close(at: f64, want: f64) -> bool {
    (at - want).abs() < 1e-6
}

/// Play, Pause, Restart and Jump, each on the tick after its press. The show's own clock is where it
/// would have been.
#[test]
fn a_transport_plays_stops_and_moves_a_timeline() {
    let mut show = Show::new();
    let lane = show.lane("cellSize", true);
    let node = show.transport(lane);
    show.tick(4);
    assert!(!show.head(lane).playing);
    assert!(
        show.says(node).contains("0:00 / 0:01 · stopped"),
        "{}",
        show.says(node)
    );

    show.press(node, "play");
    show.tick(14);
    let head = show.head(lane);
    assert!(head.playing && (0.2..=0.25).contains(&head.at), "{head:?}");
    let position = |show: &Show| show.app.uniform(PortRef::new(node, "position")).unwrap();
    assert!((position(&show) - head.at).abs() <= TICK + 1e-6);

    show.press(node, "pause");
    let at = show.head(lane);
    show.tick(10);
    assert_eq!(show.head(lane), at);
    assert!(!at.playing);

    let set = Command::SetControl {
        node,
        key: "to",
        value: supersilvia::graph::ControlValue::Float(0.5),
    };
    show.app.apply(set).unwrap();
    show.press(node, "jump");
    let head = show.head(lane);
    assert!(close(head.at, 0.5) && !head.playing, "{head:?}");

    show.press(node, "restart");
    show.tick(2);
    let head = show.head(lane);
    assert!(head.playing && head.at < 0.1, "{head:?}");
    // It loops, and none of it is the show's own clock.
    show.tick(100);
    assert!(show.head(lane).playing);
    let clock = show.app.transport_state();
    let ticks = 4.0 + 2.0 + 14.0 + 2.0 + 10.0 + 2.0 + 2.0 + 2.0 + 100.0;
    assert!(
        clock.playing && close(clock.playhead, ticks * TICK),
        "{clock:?}"
    );
}

/// **A pad plays a timeline with every tab but another patch's put away**, and the number its lane
/// moves is there when the patch is opened again.
#[test]
fn a_note_plays_a_timeline_with_its_tabs_closed() {
    let mut show = Show::new();
    let lane = show.lane("cellSize", false);
    let node = show.transport(lane);
    let pad = Trigger::Note {
        channel: 0,
        note: 36,
    };
    let play = PortRef::new(node, "restart");
    show.app.bind_midi_unchecked(pad, play);
    let other = {
        let app = &mut show.app;
        app.add_workspace(supersilvia::graph::WorkspaceKind::Video);
        app.active_workspace().unwrap()
    };
    show.close_all_but(other);
    show.tick(5);
    assert!(!show.head(lane).playing);
    for time in 0..2 {
        for on in [true, false] {
            let kind = Kind::Note {
                note: 36,
                on,
                velocity: 100,
            };
            show.app.apply_midi(Message { channel: 0, kind });
            show.tick(1);
        }
        show.tick(8);
        let head = show.head(lane);
        assert!(head.playing && head.at < 0.2, "time {time}: {head:?}");
    }
    show.tick(70);
    let head = show.head(lane);
    assert!(!head.playing && close(head.at, 29.0 / 30.0), "{head:?}");
}

/// **One timeline's End into another's Play is the second after the first**, and both are as long as
/// the two: the part of a tick the first ended in is the second's already.
#[test]
fn one_timeline_plays_after_another() {
    let mut show = Show::new();
    let first = show.lane("cellSize", false);
    let second = show.lane("randomness", false);
    let [a, b] = [first, second].map(|lane| show.transport(lane));
    connect(&mut show.app, (a, "end"), (b, "restart"));
    show.tick(1);
    show.press(a, "restart");
    let mut started = None;
    let mut began = 0;
    for tick in 0..300 {
        show.tick(1);
        let (one, two) = (show.head(first), show.head(second));
        if two.playing && started.is_none() {
            assert!(!one.playing, "one at a time");
            started = Some(tick);
            // A second and what is over since.
            began = tick;
            assert!(two.at <= 2.0 * TICK + 1e-6, "{two:?}");
        }
    }
    assert!((60..=66).contains(&began), "{started:?}");
    let over = show.head(second);
    assert!(!over.playing && close(over.at, 29.0 / 30.0), "{over:?}");
}

/// A new one plays the first timeline there is, one of nothing plays nothing, and one whose timeline is
/// deleted says so until it is back.
#[test]
fn a_transport_has_a_timeline_or_says_it_has_none() {
    let mut show = Show::new();
    let bare = add_on(&mut show.app, "timelineplayer", show.patch);
    show.tick(1);
    assert!(show.says(bare).contains("No timeline"));
    show.press(bare, "play");

    let lane = show.lane("cellSize", true);
    let node = add_on(&mut show.app, "timelineplayer", show.patch);
    let cue = |show: &Show, node| show.app.graph().get(node).unwrap().cue();
    assert_eq!((cue(&show, bare), cue(&show, node)), (None, Some(lane)));
    let steps = show.app.undo_len();
    show.app.apply(Command::RemoveNodes(vec![lane])).unwrap();
    show.tick(1);
    show.press(node, "play");
    assert!(show.says(node).contains("No timeline"));
    while show.app.undo_len() > steps {
        show.app.undo();
    }
    show.tick(1);
    assert!(!show.says(node).contains("No timeline"));
}

/// Off its tab a timeline goes on, whichever tab is in front and however many there are. A show that
/// is paused holds them, but the one whose own tab is in front.
#[test]
fn timelines_go_on_by_themselves() {
    let mut show = Show::new();
    let lanes = [show.lane("cellSize", true), show.lane("randomness", true)];
    show.edit(lanes[1], vec![Change::Range(Some((0, 45)))]);
    show.tick(1);
    for lane in lanes {
        show.app.timeline_transport(lane, transport::Command::Play);
    }
    let tabs: Vec<WorkspaceId> = show.app.graph().workspaces().iter().map(|w| w.id).collect();
    for tick in 1..=200 {
        show.app.open_workspace(tabs[tick % tabs.len()]);
        show.tick(1);
    }
    let at = lanes.map(|lane| show.head(lane).at);
    assert!(
        close(at[0], 200.0 * TICK % 1.0) && close(at[1], 200.0 * TICK % 1.5),
        "{at:?}"
    );

    show.app.open_workspace(show.patch);
    show.app.transport(transport::Command::Pause);
    show.tick(1);
    let held = lanes.map(|lane| show.head(lane));
    show.tick(20);
    assert_eq!(lanes.map(|lane| show.head(lane)), held);
    let own = show.app.graph().get(lanes[1]).unwrap().workspaces.first();
    let own = *own.unwrap();
    show.app.open_workspace(own);
    show.tick(20);
    assert_eq!(show.head(lanes[0]), held[0]);
    assert!(close(show.head(lanes[1]).at, held[1].at + 20.0 * TICK));
}

/// **Play on open is in the file**: that one plays from its start as the project is opened, no tab of
/// it open, and the others wait.
#[test]
fn a_timeline_plays_as_its_project_opens() {
    let root = std::env::temp_dir().join(format!("supersilvia-on-open-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut app = App::headless();
    app.new_project(root.clone());
    let mut show = Show::of(app);
    let lanes = [show.lane("cellSize", true), show.lane("randomness", true)];
    show.tick(1);
    let steps = show.app.undo_len();
    show.edit(
        lanes[1],
        vec![Change::OnOpen(true), Change::Range(Some((15, 45)))],
    );
    assert_eq!(show.app.undo_len(), steps + 1);
    show.tick(5);
    assert!(!show.head(lanes[1]).playing, "not where it was turned on");
    let patch = show.patch;
    show.close_all_but(patch);
    let node = show.transport(lanes[1]);
    show.app.save_project().unwrap();

    let mut again = App::headless();
    again.open_project(root.clone());
    let mut show = Show { app: again, ..show };
    assert_eq!(show.app.graph().get(node).unwrap().cue(), Some(lanes[1]));
    show.tick(16);
    let [still, going] = lanes.map(|lane| show.head(lane));
    assert!(!still.playing && still.at == 0.0, "{still:?}");
    assert!(
        going.playing && (going.at - 0.75).abs() <= TICK + 1e-6,
        "{going:?}"
    );
    std::fs::remove_dir_all(root).unwrap();
}

/// A copy of a patch plays the timeline the patch does, and what is brought into another project with
/// its timeline plays that one there.
#[test]
fn a_transport_follows_its_timeline() {
    let mut show = Show::new();
    let _ = show.lane("cellSize", true);
    let lane = show.lane("randomness", true);
    show.transport(lane);
    let copy = Command::DuplicateWorkspace {
        id: show.patch,
        name: "Copy".to_owned(),
    };
    show.app.apply(copy).unwrap();
    let cues = |app: &App| -> Vec<NodeId> {
        let nodes = app.graph().iter();
        nodes.filter_map(|(_, n)| n.cue()).collect()
    };
    let there = cues(&show.app);
    assert_eq!(there.len(), 2);
    let on = |id: NodeId| show.app.graph().get(id).unwrap().timeline().is_some();
    assert!(there.into_iter().all(on));
}

/// **A Master Gear on a Timeline node's Seconds runs with the timeline**: it stands while that stands,
/// counts with it as it plays, starts again as it goes round, and takes no notice of a seek of the
/// show's own.
#[test]
fn a_gear_runs_with_a_timeline() {
    let mut s = Show::new();
    let timeline = s.lane("cellSize", true);
    let transport = s.transport(timeline);
    let gear = add_on(&mut s.app, "mastergear", s.patch);
    let set = Command::SetControl {
        node: gear,
        key: "length",
        value: supersilvia::graph::ControlValue::Float(0.25),
    };
    s.app.apply(set).unwrap();
    connect(&mut s.app, (transport, "seconds"), (gear, "clock"));
    s.app.open_workspace(s.patch);
    s.press(transport, "pause");
    s.press(transport, "restart");
    s.press(transport, "pause");
    let cycles = |s: &Show| s.app.uniform(PortRef::new(gear, "cycles")).unwrap();
    let on = |s: &Show| close(cycles(s), s.head(timeline).at * 4.0);
    s.tick(2);
    let stood = cycles(&s);
    s.tick(32);
    assert_eq!(
        cycles(&s),
        stood,
        "the timeline stands, and the show goes on"
    );

    s.press(transport, "play");
    let mut fell = 0;
    let mut last = cycles(&s);
    let mut beats = 0;
    for _ in 0..192 {
        s.tick(1);
        assert!(on(&s), "{} at {}", cycles(&s), s.head(timeline).at);
        fell += usize::from(cycles(&s) < last);
        last = cycles(&s);
        beats += downs(&s, gear);
    }
    assert_eq!(
        fell, 3,
        "it goes round with the timeline, a second at a time"
    );
    assert_eq!(
        beats, 12,
        "with a beat each cycle and none lost or doubled going round"
    );

    s.app.transport(transport::Command::Seek(100.0));
    s.tick(1);
    assert!(on(&s), "a seek of the show's is not the timeline's");
    s.app.transport(transport::Command::Pause);
    s.app.set_master_clock(false);
    s.tick(2);
    assert!(
        s.app.transport_state().playing,
        "nothing hides a paused show"
    );
}

/// The beats a gear fired on the last tick.
fn downs(s: &Show, gear: NodeId) -> usize {
    let events = s.app.edges(PortRef::new(gear, "trigger"));
    events.iter().filter(|e| e.is_down()).count()
}
