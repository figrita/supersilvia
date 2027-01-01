// SPDX-License-Identifier: AGPL-3.0-or-later

//! What was recorded in a node becomes a file of the project's, which the node then names.
//!
//! It is heard from memory all the while ([`crate::audio::reel`]), so nothing waits for the disk. The
//! file is written on a thread of its own, and the option that names it is set once it is whole: one
//! step to undo, for all the tracks of a Four-Track together. A node that is gone by then, or that was
//! given another file, leaves the recording in Media.

use super::App;
use crate::audio::reeling::{Recorded, Take};
use crate::audio::taking;
use crate::command::Command;
use crate::graph::NodeId;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// A recording on its way to the disk.
pub(super) struct Landing {
    node: NodeId,
    tracks: Vec<Landed>,
    written: Receiver<Result<(), String>>,
}

struct Landed {
    take: Take,
    file: String,
    path: PathBuf,
    /// What the node named as it was recorded.
    over: String,
}

impl App {
    /// Write down what was recorded since the last frame, and have its nodes name what is written.
    pub(super) fn collect_recorded(&mut self) {
        let recorded = (self.link.snapshot().events.reels).unseen("recordings");
        let recorded: Vec<(NodeId, Recorded)> = recorded.map(|(_, r)| r.clone()).collect();
        for (node, takes) in recorded {
            match self.write_recorded(node, takes) {
                Ok(landing) => self.recorded.push(landing),
                Err(e) => self.fail(format!("record: no file can be made: {e}")),
            }
        }
        let mut landed = Vec::new();
        self.recorded.retain_mut(|landing| {
            let written = match landing.written.try_recv() {
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => Err("it was not written".to_owned()),
                Ok(written) => written,
            };
            let tracks = std::mem::take(&mut landing.tracks);
            landed.push((landing.node, tracks, written));
            false
        });
        for (node, tracks, written) in landed {
            match written {
                Ok(()) => self.land_recorded(node, tracks),
                Err(why) => {
                    for track in &tracks {
                        if let Err(e) = std::fs::remove_file(&track.path) {
                            log::warn!("{}: {e}", track.path.display());
                        }
                    }
                    self.fail(format!(
                        "record: {why}. It is heard until supersilvia is closed"
                    ));
                }
            }
        }
    }

    fn write_recorded(&self, id: NodeId, takes: Recorded) -> std::io::Result<Landing> {
        let held = self.doc.graph().get(id);
        let label = held.map_or("Sound", |node| node.def.label);
        let many =
            held.is_some_and(|node| node.def.options.iter().filter(|o| o.is_asset()).count() > 1);
        let tracks = takes.into_iter().map(|take| {
            let option = held.and_then(|node| node.def.option(take.option));
            let name = match option {
                Some(option) if many => {
                    let nth = option.label.trim_start_matches("Track ");
                    format!("{label} {nth}.wav")
                }
                _ => format!("{label} take.wav"),
            };
            let (file, path) = self.project.new_asset(&name)?;
            let over = held.map_or("", |node| node.option(take.option)).to_owned();
            Ok(Landed {
                take,
                file,
                path,
                over,
            })
        });
        let tracks: Vec<Landed> = tracks.collect::<std::io::Result<_>>()?;
        let (tx, written) = channel();
        let sounds = tracks
            .iter()
            .map(|t| (t.path.clone(), t.take.sound.clone()));
        let sounds: Vec<_> = sounds.collect();
        std::thread::spawn(move || {
            let mut sounds = sounds.into_iter();
            let done = sounds.try_for_each(|(path, sound)| {
                let samples = sound.landed().and_then(Result::ok).unwrap_or(&[]);
                taking::write_all(&path, samples).map_err(|e| format!("{}: {e}", path.display()))
            });
            let _ = tx.send(done);
        });
        Ok(Landing {
            node: id,
            tracks,
            written,
        })
    }

    fn land_recorded(&mut self, id: NodeId, tracks: Vec<Landed>) {
        let mut options = Vec::new();
        let node = self.doc.graph().get(id);
        for Landed {
            take, file, over, ..
        } in tracks
        {
            if node.is_none_or(|node| node.option(take.option) != over) {
                continue;
            }
            // It is in memory already, so nobody reads it back.
            take.sound.stand_for(&file, &self.project);
            take.reel.keep(take.nth, &file, take.sound);
            options.push((take.option, file));
        }
        self.media.refresh_assets(&self.project);
        if options.is_empty() {
            return self
                .media
                .set_status("the recording is in Media".to_owned());
        }
        let command = Command::SetSettings {
            node: id,
            options,
            controls: Vec::new(),
        };
        if let Err(e) = self.apply(command) {
            self.fail(format!(
                "the recording is in Media and not on its node: {e}"
            ));
        }
    }
}
