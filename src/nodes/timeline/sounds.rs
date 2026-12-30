// SPDX-License-Identifier: AGPL-3.0-or-later

//! The sound of a timeline as it plays: [`crate::audio::cut`], a tick at a time, into its channel
//! of the monitor.
//!
//! The speakers and a file have the same samples. A file that takes the timeline has all of it,
//! and the speakers have it at how loud it is heard: all of it in front, and its share of the
//! fade on a deck.
//!
//! **What goes into the patches is a mix of its own** ([`Sounds::bring`]): the rows and clips of one tag,
//! one side, as they are whether or not they are heard here and how loud the timeline is.
//!
//! **A Sound Out on it plays by itself**, in the engine that makes the patches' sound, and what is worked
//! out here is how loud its clips are, sample for sample ([`Sounds::set`]). So it is in no row's own mix. A
//! Sound File is played here like any other sound ([`Files`]).

use super::files::Files;
use super::pictures::Folder;
use crate::audio::cut::{Now, Patches, Player, Tracks};
use crate::audio::engine::Outside;
use crate::audio::monitor::{Monitor, Send, Source};
use crate::audio::track::middle;
use crate::graph::{NodeId, PortRef};
use crate::nodes::cpu::Brought;
use crate::timeline::Timeline;
use crate::timeline::tag::Of;
use crate::timeline::wave::Loud;
use std::sync::Arc;

#[derive(Default)]
pub struct Sounds {
    tracks: Tracks,
    player: Player,
    /// Its channel, for as long as there is a sound on it.
    send: Option<Send>,
    /// The timeline or its files changed since the last play.
    changed: bool,
    /// And since the last of what goes into the patches.
    tags_changed: bool,
    loud: Loud,
    /// When that was last heard, on the show's clock.
    heard: Option<f64>,
    /// The Sound Files on it.
    pub files: Files,
    /// What says how loud each Sound Out on it is, by its node.
    outs: Vec<(NodeId, Player)>,
    /// What plays each tag that goes into a patch as a sound, by its output.
    tags: Vec<(PortRef, Player)>,
    brought: Vec<Brought>,
    /// Which rows were off as it last played: one that is armed is, with no edit.
    off: Vec<bool>,
    outs_at: Option<f64>,
    outs_changed: bool,
    /// No file at all, for a mix of Sound Outs alone.
    nothing: Tracks,
    /// When those are of, on the show's clock.
    at: f64,
}

impl Sounds {
    /// How loud it is.
    pub fn loud(&self) -> Loud {
        self.loud
    }

    fn hear(&mut self, sound: &[[f32; 2]], elapsed: f64) {
        let gone = elapsed - self.heard.replace(elapsed).unwrap_or(elapsed);
        self.loud.hear(sound, gone);
    }

    /// Have the files that are heard on it.
    pub fn follow(&mut self, timeline: &Arc<Timeline>, folder: &Folder<'_>) {
        let changed = self.tracks.follow(timeline, folder.resolve, folder.cache);
        self.changed |= changed;
        self.tags_changed |= changed;
        self.outs_changed |= changed;
    }

    /// Play from where it was to `now`, `volume` loud.
    pub fn play(&mut self, id: NodeId, timeline: &Timeline, (now, volume): (Now, f32)) {
        let rows = timeline.rows.iter().map(|row| row.off);
        let off: Vec<bool> = rows.collect();
        if std::mem::replace(&mut self.off, off) != self.off {
            (self.changed, self.outs_changed) = (true, true);
        }
        if self.tracks.is_empty() && self.files.is_empty() {
            self.send = None;
            self.player.rewind();
            self.hear(&[], now.elapsed);
            return;
        }
        let send = (self.send).get_or_insert_with(|| Monitor::shared().open(Source::Timeline(id)));
        send.set_volume(volume);
        // A film has every sound from its first frame, so it waits for all of them.
        if now.rendering && self.tracks.waiting() {
            return;
        }
        let now = Now {
            changed: std::mem::take(&mut self.changed),
            ..now
        };
        let wanted = send.wanted();
        let played = if wanted {
            {
                let files = |node, into, len| self.files.read(node, into, len, false);
                self.player
                    .play(timeline, None, now, (&self.tracks, &files))
            }
        } else {
            self.player.pass(now);
            None
        };
        if let Some((at, sound)) = &played {
            send.play(*at, sound);
        }
        let sound = played.map(|(_, sound)| sound).unwrap_or_default();
        self.hear(&sound, now.elapsed);
    }

    /// Play each of these tags of the timeline last played, for the patches.
    pub fn bring<'a>(
        &mut self,
        timeline: &Timeline,
        tags: impl Iterator<Item = (PortRef, &'a Of)>,
        now: Now,
    ) {
        // The same moment again, in a render that waits for a picture, has the same sound.
        if self.at.to_bits() != now.elapsed.to_bits() {
            self.brought.clear();
        }
        self.at = now.elapsed;
        let mut was = std::mem::take(&mut self.tags);
        if now.rendering && self.tracks.waiting() {
            self.tags = was;
            return;
        }
        // A hand on the playhead is heard from the timeline.
        let now = Now {
            scrubs: false,
            changed: std::mem::take(&mut self.tags_changed),
            ..now
        };
        for (port, of) in tags {
            let there = was.iter().position(|(held, _)| *held == port);
            let mut player = there.map_or_else(Player::default, |i| was.swap_remove(i).1);
            let files = |node, into, len| self.files.read(node, into, len, false);
            let from = (&self.tracks, &files as Patches<'_>);
            if let Some((from, sound)) = player.play(timeline, Some(of), now, from) {
                let sound = sound.into_iter().map(middle).collect();
                let of = Outside::Port(port);
                self.brought.push(Brought { of, from, sound });
            }
            self.tags.push((port, player));
        }
    }

    /// How loud each of these Sound Outs is on the timeline `id` last played: 1 for one clip at its own
    /// volume, and the sum of two at once.
    pub fn set(
        &mut self,
        id: NodeId,
        timeline: &Timeline,
        outs: impl Iterator<Item = NodeId>,
        now: Now,
    ) {
        // The same moment again.
        if self.outs_at.replace(now.elapsed) == Some(now.elapsed) {
            return;
        }
        let mut was = std::mem::take(&mut self.outs);
        // One that is put somewhere and stands there is silent: a patch only plays on.
        let now = Now {
            scrubs: false,
            changed: std::mem::take(&mut self.outs_changed),
            ..now
        };
        for out in outs {
            let there = was.iter().position(|(held, _)| *held == out);
            let mut player = there.map_or_else(Player::default, |i| was.swap_remove(i).1);
            let ones = |node, _, len| (node == out).then(|| vec![[1.0f32; 2]; len]);
            let from = (&self.nothing, &ones as Patches<'_>);
            if let Some((from, loud)) = player.play(timeline, None, now, from) {
                let clips = Outside::Clips {
                    timeline: id,
                    of: out,
                };
                self.brought.push(Brought {
                    of: clips,
                    from,
                    sound: loud.into_iter().map(|s| s[0]).collect(),
                });
            }
            self.outs.push((out, player));
        }
    }

    pub fn brought(&self) -> &[Brought] {
        &self.brought
    }

    /// How loud a tag of the timeline last played is `at` this second of it.
    pub fn loud_of(&self, timeline: &Timeline, of: &Of, at: f64) -> f32 {
        let files = |node, into, len| self.files.read(node, into, len, true);
        self.tracks.loud(timeline, of, at, &files)
    }

    pub fn rewind(&mut self) {
        self.player.rewind();
        self.tags.clear();
        self.outs.clear();
        self.outs_at = None;
        self.files.rewind();
        self.brought.clear();
    }

    /// Whether what a film would hear is still being read or worked out.
    pub fn waiting(&self) -> bool {
        self.tracks.waiting() || self.files.waiting()
    }

    /// Whether a file is still being read.
    pub fn loading(&self) -> bool {
        self.tracks.loading()
    }

    /// The files that could not be read, and why.
    pub fn faults(&self) -> impl Iterator<Item = (String, String)> {
        let faults = self.tracks.faults();
        let faults = faults.map(|(file, why)| (file.to_owned(), why.to_owned()));
        faults.chain(self.files.faults())
    }
}
