// SPDX-License-Identifier: AGPL-3.0-or-later

//! Captions from a `.srt` or a `.vtt` file, and to a `.srt`.

use crate::app::App;
use crate::app::files::{FileAsk, name_of};
use crate::command::Command;
use crate::graph::NodeId;
use crate::timeline::RowId;
use crate::timeline::edit::Edit;
use crate::timeline::words::{self, captioning};
use crate::ui::timeline::CaptionFile;
use std::path::{Path, PathBuf};

/// The most of a file that is read: a day of talk is a tenth of it.
const MOST: u64 = 8 << 20;

/// Whether a file is captions, by its name.
pub(super) fn is_captions(path: &Path) -> bool {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    words::FILES
        .iter()
        .any(|e| e.eq_ignore_ascii_case(extension))
}

/// What a file says, line by line.
fn read(path: &Path) -> Result<Vec<words::Caption>, String> {
    let name = name_of(path);
    let long = std::fs::metadata(path).map_err(|e| format!("{name}: {e}"))?;
    if long.len() > MOST {
        return Err(format!("{name} is too large to be captions"));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{name}: {e}"))?;
    let captions = words::read(&words::decoded(&bytes));
    if captions.is_empty() {
        return Err(format!("{name} has no captions in it"));
    }
    Ok(captions)
}

fn lines(count: usize) -> String {
    match count {
        1 => "1 line of captions".to_owned(),
        n => format!("{n} lines of captions"),
    }
}

impl App {
    /// What the tab this timeline is on is called.
    fn timeline_name(&self, timeline: NodeId) -> &str {
        let graph = self.doc.graph();
        let on = graph.get(timeline).and_then(|n| n.workspaces.first());
        let on = on.and_then(|id| graph.workspace(*id));
        on.map_or("Captions", |on| &on.name)
    }

    /// Put up the dialog for a file of captions.
    pub(super) fn ask_captions(&mut self, timeline: NodeId, file: CaptionFile) {
        let ask = match file {
            CaptionFile::Read => FileAsk::Captions(timeline),
            CaptionFile::Write(row) => FileAsk::SaveCaptions {
                timeline,
                row,
                name: format!("{}.srt", self.timeline_name(timeline)),
            },
        };
        self.ask_for_file(ask);
    }

    /// Put a file of captions on a row of its own, in front of every other.
    pub(in crate::app) fn read_captions(&mut self, node: NodeId, path: &Path) {
        if self.refuse_while_rendering() {
            return;
        }
        let captions = match read(path) {
            Ok(captions) => captions,
            Err(why) => return self.fail(why),
        };
        let Some(timeline) = self.doc.graph().get(node).and_then(|n| n.timeline()) else {
            return;
        };
        let (changes, _) = captioning(timeline, &captions);
        let edit = Edit::new("Import captions", changes);
        match self.apply(Command::EditTimeline { node, edit }) {
            Ok(()) => {
                let (lines, name) = (lines(captions.len()), name_of(path));
                self.media.set_status(format!("{lines} from {name}"));
            }
            Err(e) => self.fail(format!("not added: {e}")),
        }
    }

    /// Write what a row of captions says to a `.srt`.
    pub(in crate::app) fn write_captions(&mut self, node: NodeId, row: RowId, mut path: PathBuf) {
        let timeline = self.doc.graph().get(node).and_then(|n| n.timeline());
        let captions = timeline.map_or_else(Vec::new, |t| t.captions(row));
        // A dialog may leave off what its filter says, and the words are never a `.vtt`'s.
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("srt"))
        {
            path.as_mut_os_string().push(".srt");
        }
        match std::fs::write(&path, words::written(&captions)) {
            Ok(()) => {
                let (lines, name) = (lines(captions.len()), name_of(&path));
                self.media.set_status(format!("{lines} to {name}"));
            }
            Err(e) => self.fail(format!("could not write {}: {e}", name_of(&path))),
        }
    }
}
