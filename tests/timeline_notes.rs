// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: the rows of a timeline that hold notes, and what they give a patch as it plays.

mod common;

use common::{add_on, connect};
use supersilvia::graph::{NodeId, PortRef, Value, WorkspaceId};
use supersilvia::nodes::noterow::{GATE, NOTES, PITCH, VELOCITY};
use supersilvia::timeline::edit::{Change, Edit};
use supersilvia::timeline::notes::{Note, NoteId, Notes};
use supersilvia::{App, Command, transport};

/// A tick, in seconds: a power of two, so that a place it is summed to is exact.
const TICK: f64 = 1.0 / 64.0;

/// A patch in front with two counters on it, of a row's gates that go down and of its velocities, on a
/// timeline of two seconds.
struct Show {
    app: App,
    patch: WorkspaceId,
    counter: NodeId,
    timeline: NodeId,
    row: NodeId,
}

fn note(at: f64, long: f64, key: u8, velocity: f32) -> Note {
    Note {
        id: NoteId::default(),
        at,
        long,
        key,
        velocity,
    }
}

impl Show {
    fn new(notes: &[(f64, f64, u8)]) -> Self {
        Self::of(App::headless(), notes)
    }

    fn of(mut app: App, notes: &[(f64, f64, u8)]) -> Self {
        let patch = app.graph().default_workspace();
        let counter = add_on(&mut app, "counter", patch);
        app.add_workspace(supersilvia::graph::WorkspaceKind::Timeline);
        let on = app.active_workspace().unwrap();
        let timeline = app.graph().timeline_on(on).unwrap().0;
        let mut row = Notes::new("Keys".to_owned());
        row.put(notes.iter().map(|n| note(n.0, n.1, n.2, 0.5)).collect());
        let add = Command::AddNoteRows {
            timeline,
            rows: vec![row],
            changes: Vec::new(),
        };
        app.apply(add).unwrap();
        app.end_gesture();
        let row = app.graph().notes_of(timeline).next().unwrap().0;
        connect(&mut app, (row, GATE), (counter, "increment"));
        app.open_workspace(patch);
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

    fn held(&self) -> &Notes {
        self.app.graph().get(self.row).unwrap().notes().unwrap()
    }

    fn set(&mut self, notes: Notes) {
        let (node, key, value) = (self.row, NOTES, Value::Notes(notes));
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

    fn told(&mut self, command: transport::Command) {
        self.app.timeline_transport(self.timeline, command);
    }

    fn play(&mut self, seconds: f64) {
        self.told(transport::Command::Play);
        self.tick((seconds / TICK).round() as usize);
    }

    /// How many notes have begun.
    fn begun(&self) -> f64 {
        let port = PortRef::new(self.counter, "value");
        (self.app.uniform(port).unwrap() * 100.0).round()
    }

    fn list(&self, key: &'static str) -> Vec<f64> {
        let port = PortRef::new(self.row, key);
        supersilvia::ui::Uniforms::of(self.app.snapshot())
            .list(port)
            .unwrap_or_default()
            .to_vec()
    }

    /// The voices that are held now, by their pitch in Hz.
    fn sounds(&self) -> Vec<f64> {
        let (pitch, gate) = (self.list(PITCH), self.list(GATE));
        let on = pitch.iter().zip(gate).filter(|(_, gate)| *gate > 0.0);
        on.map(|(pitch, _)| pitch.round()).collect()
    }
}

/// **A chord is a voice a note**: its pitches in Hz, its gates and how hard each is played, side by
/// side, as long as the row has voices.
#[test]
fn a_chord_is_a_voice_a_note() {
    let mut show = Show::new(&[(0.5, 0.5, 69), (0.5, 0.25, 72), (0.5, 0.5, 76)]);
    show.play(0.4);
    assert_eq!((show.begun(), show.sounds()), (0.0, vec![]));
    assert_eq!(show.list(GATE), [0.0; 8]);
    show.tick(9);
    assert_eq!(
        (show.begun(), show.sounds()),
        (3.0, vec![440.0, 523.0, 659.0])
    );
    assert_eq!(show.list(VELOCITY)[..4], [0.5, 0.5, 0.5, 0.0]);
    show.tick(16);
    assert_eq!(show.sounds(), [440.0, 659.0], "the short one is let go");
    assert_eq!(show.list(PITCH)[1].round(), 523.0, "and rings on");

    let mut fewer = show.held().clone();
    fewer.set_voices(2);
    show.set(fewer);
    show.tick(1);
    assert_eq!((show.list(PITCH).len(), show.sounds()), (2, vec![440.0]));
}

/// The same key again with nothing between is let go of and begun again.
#[test]
fn a_note_that_is_repeated_begins_each_time() {
    let notes: Vec<_> = (0..8).map(|i| (f64::from(i) * 0.125, 0.125, 60)).collect();
    let mut show = Show::new(&notes);
    show.play(0.99);
    assert_eq!(show.begun(), 8.0);
    assert_eq!(show.sounds().len(), 1);
    show.tick(2);
    assert_eq!(show.sounds().len(), 0);
}

/// **A note over the end of a loop is cut there**, and begins again when it is come to. What the
/// playhead is put into the middle of begins, and what it leaves is let go.
#[test]
fn a_jump_lets_go_and_begins() {
    let mut show = Show::new(&[(0.0, 0.25, 60), (1.75, 1.0, 69)]);
    show.edit(vec![Change::Looping(true)]);
    show.play(1.9);
    assert_eq!((show.begun(), show.sounds()), (2.0, vec![440.0]));
    show.tick(8);
    assert_eq!((show.begun(), show.sounds()), (3.0, vec![262.0]));
    show.tick(4 * 128);
    assert_eq!(
        (show.begun(), show.sounds()),
        (11.0, vec![262.0]),
        "no more, no less"
    );

    show.told(transport::Command::Seek(1.875));
    show.tick(1);
    assert_eq!(
        (show.begun(), show.sounds()),
        (12.0, vec![440.0]),
        "begun from its middle"
    );
    show.told(transport::Command::Seek(1.0));
    show.tick(1);
    assert!(show.sounds().is_empty());

    // Stopped in a note it is let go of.
    show.told(transport::Command::Seek(1.75));
    show.tick(1);
    show.told(transport::Command::Pause);
    show.tick(2);
    assert_eq!((show.begun(), show.sounds()), (13.0, vec![]));
}

/// The pitch, the gate and the velocity are cables like any, and a row is in its file and in a copy
/// of its timeline, whose own goes into nothing.
#[test]
fn a_row_comes_back_from_its_file_and_goes_with_a_copy() {
    let root = std::env::temp_dir().join(format!("supersilvia-notes-{}", std::process::id()));
    std::fs::remove_dir_all(&root).ok();
    let mut app = App::headless();
    app.new_project(root.clone());
    let mut show = Show::of(app, &[(0.0, 0.25, 60), (0.123_456_789, 1.0, 69)]);
    let mut held = show.held().clone();
    held.set_voices(3);
    show.set(held);
    let sine = add_on(&mut show.app, "tone", show.patch);
    connect(&mut show.app, (show.row, PITCH), (sine, "pitch"));
    show.app.save_project().unwrap();
    let is = |row: &Notes| -> (String, u8, Vec<_>) {
        let notes = row.notes().iter();
        let notes = notes.map(|n| (n.at, n.long, n.key, n.velocity)).collect();
        (row.name.clone(), row.voices(), notes)
    };
    let was = is(show.held());

    let mut again = App::headless();
    again.open_project(root.clone());
    let show = Show { app: again, ..show };
    assert_eq!(is(show.held()), was);
    let graph = show.app.graph();
    let goes = |key| graph.targets_of(PortRef::new(show.row, key)).count();
    assert_eq!((goes(PITCH), goes(GATE), goes(VELOCITY)), (1, 1, 0));

    let Show {
        mut app, timeline, ..
    } = show;
    let on = app
        .graph()
        .get(timeline)
        .unwrap()
        .workspaces
        .first()
        .copied();
    app.duplicate_workspace(on.unwrap());
    let rows = app.graph().iter().filter(|(_, n)| n.notes().is_some());
    let (copy, node) = rows.max_by_key(|(id, _)| *id).unwrap();
    assert_ne!(app.graph().timeline_of(copy).unwrap().0, timeline);
    assert_eq!(is(node.notes().unwrap()), was);
    let from = PortRef::new(copy, PITCH);
    assert_eq!(app.graph().targets_of(from).count(), 0);
    std::fs::remove_dir_all(root).unwrap();
}

/// Rows are added and changed in a step each.
#[test]
fn a_row_is_added_in_one_step() {
    let mut show = Show::new(&[]);
    let steps = show.app.undo_len();
    let rows = ["Bass", "Lead"].map(|name| Notes::new(name.to_owned()));
    let add = Command::AddNoteRows {
        timeline: show.timeline,
        rows: rows.to_vec(),
        changes: vec![Change::Range(Some((0, 90)))],
    };
    show.app.apply(add).unwrap();
    show.app.end_gesture();
    let names = |app: &App| -> Vec<String> {
        let rows = app.graph().notes_of(show.timeline);
        rows.map(|(_, row)| row.name.clone()).collect()
    };
    assert_eq!(names(&show.app), ["Keys", "Bass", "Lead"]);
    assert_eq!(show.app.undo_len(), steps + 1);
    show.app.undo();
    assert_eq!(names(&show.app), ["Keys"]);
    // With a change that cannot be made, no row comes either.
    let gone = Change::RemoveRow(supersilvia::timeline::RowId(9999));
    let add = Command::AddNoteRows {
        timeline: show.timeline,
        rows: rows.to_vec(),
        changes: vec![gone],
    };
    assert!(show.app.apply(add).is_err());
    assert_eq!(names(&show.app), ["Keys"]);
    let (_, timeline) = show.app.graph().timeline_of(show.row).unwrap();
    assert_eq!(timeline.range, Some((0, 60)));
}
