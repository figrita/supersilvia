// SPDX-License-Identifier: AGPL-3.0-or-later

//! Rows of notes from a MIDI file.

use crate::app::App;
use crate::app::files::name_of;
use crate::command::Command;
use crate::graph::NodeId;
use crate::timeline::Frames;
use crate::timeline::edit::Change;
use crate::timeline::grid::{BAR, Grid};
use crate::timeline::midifile;
use crate::timeline::notes::{Note, Notes};
use std::path::Path;

/// The most of a file that is read: hours of an orchestra are a tenth of it.
const MOST: u64 = 16 << 20;

/// Whether a file is notes, by its name.
pub(super) fn is_song(path: &Path) -> bool {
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
}
