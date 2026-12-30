// SPDX-License-Identifier: AGPL-3.0-or-later

//! Rows of notes from a MIDI file.

use crate::app::App;
use crate::app::files::name_of;
use crate::command::Command;
use crate::graph::{NodeId, Value};
use crate::nodes::sound::pianoroll;
use crate::timeline::Frames;
use crate::timeline::edit::Change;
use crate::timeline::grid::{BAR, Grid};
use crate::timeline::midifile;
use crate::timeline::notes::{Note, NoteId, Notes};
use std::path::Path;

/// The most of a file that is read: hours of an orchestra are a tenth of it.
const MOST: u64 = 16 << 20;

/// Whether a file is notes, by its name.
pub(in crate::app) fn is_song(path: &Path) -> bool {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let mut is = midifile::FILES.iter();
    is.any(|e| e.eq_ignore_ascii_case(extension))
}

fn read(path: &Path) -> Result<midifile::Song, String> {
    let name = name_of(path);
    let long = std::fs::metadata(path).map_err(|e| format!("{name}: {e}"))?;
    if long.len() > MOST {
        return Err(format!("{name} is too large to be a MIDI file"));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{name}: {e}"))?;
    midifile::read(&bytes).map_err(|why| format!("{name} {why}"))
}

impl App {
    /// Put the notes of a MIDI file on rows of their own, one for each of its tracks, from the start.
    ///
    /// The first notes or hits on a timeline bring their tempo, and where it has no clips either it
    /// plays to the end of their last bar. What is there already keeps its own.
    pub(super) fn read_song(&mut self, node: NodeId, path: &Path) {
        if self.refuse_while_rendering() {
            return;
        }
        let song = match read(path) {
            Ok(song) => song,
            Err(why) => return self.fail(why),
        };
        let graph = self.doc.graph();
        let Some(timeline) = graph.get(node).and_then(|n| n.timeline()) else {
            return;
        };
        let first = graph.notes_of(node).next().is_none() && graph.hits_of(node).next().is_none();
        let tempo = song.tempo.filter(|_| first);
        let grid = Grid {
            tempo: tempo.unwrap_or(timeline.grid.tempo),
            ..timeline.grid
        };
        let rows = song.rows(grid.beat());
        let mut changes = Vec::new();
        if grid != timeline.grid {
            changes.push(Change::Grid(grid));
        }
        let is_bare = graph.node_rows(node).next().is_none() && timeline.clips().next().is_none();
        if is_bare && timeline.range.is_none() {
            let notes = rows.iter().flat_map(Notes::notes);
            let end = notes.map(Note::end).fold(0.0, f64::max);
            let bar = grid.beat() * f64::from(BAR);
            let end = timeline
                .fps
                .frames((end / bar - 1e-6).ceil().max(1.0) * bar);
            changes.push(Change::Range(Some((0, end.round() as Frames))));
        }
        let many = rows.len();
        let add = Command::AddNoteRows {
            timeline: node,
            rows,
            changes,
        };
        match self.apply(add) {
            Ok(()) => {
                let rows = if many == 1 { "row" } else { "rows" };
                let name = name_of(path);
                (self.media).set_status(format!("{many} {rows} of notes from {name}"));
            }
            Err(e) => self.fail(format!("not added: {e}")),
        }
    }

    /// Put the notes of every track of a MIDI file on a Piano Roll, in place of what it has. Its
    /// Length and its tempo stay as they are.
    pub(in crate::app) fn read_onto(&mut self, node: NodeId, path: &Path) {
        if self.refuse_while_rendering() {
            return;
        }
        let song = match read(path) {
            Ok(song) => song,
            Err(why) => return self.fail(why),
        };
        let mut notes = Notes::new(String::new());
        let rows = song.rows(1.0);
        let all = rows.iter().flat_map(Notes::notes).map(|note| Note {
            id: NoteId::default(),
            ..*note
        });
        notes.put(all.collect());
        let (many, name) = (notes.notes().len(), name_of(path));
        let ends = notes.notes().iter().map(Note::end).fold(0.0, f64::max);
        let set = Command::SetValue {
            node,
            key: pianoroll::SNIPPET,
            value: Value::Notes(notes),
        };
        match self.apply(set) {
            Ok(()) => {
                self.end_gesture();
                let beats = (ends - 1e-6).ceil();
                let said = format!("{many} notes from {name}, {beats} beats of them");
                self.media.set_status(said);
            }
            Err(e) => self.fail(format!("not added: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{PortRef, WorkspaceKind};
    use crate::nodes::cpu::Touch;
    use crate::nodes::noterow::{GATE, NOTES, PITCH};
    use crate::synth::Msg;

    /// A file of one track: a tempo, and a C and an E of a beat each.
    fn song(per_minute: u32) -> Vec<u8> {
        let tempo = (60_000_000 / per_minute).to_be_bytes();
        let mut track = vec![0, 0xff, 0x51, 3, tempo[1], tempo[2], tempo[3]];
        for key in [60, 64] {
            track.extend([0, 0x90, key, 100, 96, 0x80, key, 0]);
        }
        track.extend([0, 0xff, 0x2f, 0]);
        let mut file = b"MThd\0\0\0\x06\0\x01\0\x01\0\x60MTrk".to_vec();
        file.extend((track.len() as u32).to_be_bytes());
        file.extend(track);
        file
    }

    /// **A MIDI file let go of over a timeline is a row a track**, in one step. The first brings its
    /// tempo and how long it is, and one that comes after it keeps to what is there.
    #[test]
    fn a_midi_file_is_rows_of_notes() {
        let dir = std::env::temp_dir().join(format!("supersilvia-song-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = App::headless();
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().unwrap();
        let node = app.graph().timeline_on(on).unwrap().0;
        app.end_gesture();
        let steps = app.undo_len();
        for (nth, tempo) in [100, 150].into_iter().enumerate() {
            let path = dir.join(format!("{tempo}.MID"));
            std::fs::write(&path, song(tempo)).unwrap();
            app.read_song(node, &path);
            app.end_gesture();
            assert_eq!(app.undo_len(), steps + nth + 1);
            let (graph, beat) = (app.graph(), 0.6);
            let timeline = graph.get(node).unwrap().timeline().unwrap();
            assert_eq!((timeline.grid.tempo * 100.0).round(), 10_000.0);
            assert_eq!(timeline.range, Some((0, 72)), "one bar");
            let row = graph.notes_of(node).nth(nth).unwrap().1;
            let notes: Vec<_> = row.notes().iter().map(|n| (n.at, n.key)).collect();
            assert_eq!(notes.len(), 2);
            assert!(notes[0] == (0.0, 60) && notes[1].1 == 64);
            assert!((notes[1].0 - beat).abs() < 1e-4, "{notes:?}");
        }
        let path = dir.join("odd.mid");
        std::fs::write(&path, b"not this").unwrap();
        app.read_song(node, &path);
        assert_eq!(app.graph().notes_of(node).count(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A key of a row's keyboard has a voice for as long as it goes on being said.
    #[test]
    fn a_key_sounds_while_it_is_held() {
        let mut app = App::headless();
        let patch = app.graph().default_workspace();
        let at = eframe::egui::Pos2::ZERO;
        let add = Command::AddNode {
            slug: "polymini",
            at,
            workspace: patch,
        };
        app.apply(add).unwrap();
        let synth = app.graph().iter().map(|(id, _)| id).max().unwrap();
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().unwrap();
        let timeline = app.graph().timeline_on(on).unwrap().0;
        let rows = vec![Notes::new("Keys".to_owned())];
        app.apply(Command::AddNoteRows {
            timeline,
            rows,
            changes: Vec::new(),
        })
        .unwrap();
        let row = app.graph().notes_of(timeline).next().unwrap().0;
        let (from, to) = (PortRef::new(row, NOTES), PortRef::new(synth, NOTES));
        app.apply(Command::Connect { from, to }).unwrap();
        app.open_workspace(patch);
        let mut held = |keys: &[u8]| {
            let touches = keys.iter().map(|key| (row, Touch::Key(*key))).collect();
            app.link.send(Msg::Touches(touches));
            app.push_inputs();
            app.publish_plan();
            app.tick(1.0 / 32.0);
            let lists = &app.snapshot().lists;
            let list = |key| lists[&PortRef::new(row, key)].clone();
            let pitch: Vec<f64> = list(PITCH).iter().map(|hz| hz.round()).collect();
            let on = list(GATE).into_iter().zip(pitch);
            on.filter(|(on, _)| *on > 0.0)
                .map(|(_, hz)| hz)
                .collect::<Vec<_>>()
        };
        assert!(held(&[]).is_empty());
        assert_eq!(held(&[69]), [440.0]);
        assert_eq!(held(&[69]), [440.0]);
        assert_eq!(held(&[81]), [880.0], "one at a time");
        for _ in 0..8 {
            assert_eq!(held(&[]), [880.0]);
        }
        assert!(held(&[]).is_empty(), "nobody says so any more");
    }
}
