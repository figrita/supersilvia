// SPDX-License-Identifier: AGPL-3.0-or-later

//! The sound of a timeline as it plays: [`crate::audio::cut`], a tick at a time, into its channel
//! of the monitor.
//!
//! The speakers and a file have the same samples. A file that takes the timeline has all of it,
//! and the speakers have it at how loud it is heard: all of it in front, and its share of the
//! fade on a deck.

use super::pictures::Folder;
use crate::audio::cut::{Now, Player, Tracks};
use crate::audio::monitor::{Monitor, Send, Source};
use crate::graph::NodeId;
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
    loud: Loud,
    /// When that was last heard, on the show's clock.
    heard: Option<f64>,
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

    /// Play from where it was to `now`, `volume` loud.
    pub fn play(
        &mut self,
        id: NodeId,
        timeline: &Arc<Timeline>,
        folder: &Folder<'_>,
        (now, volume): (Now, f32),
    ) {
        self.changed |= self.tracks.follow(timeline, folder.resolve, folder.cache);
        if self.tracks.is_empty() {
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
            self.player.play(timeline, now, &self.tracks)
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

    /// How loud a tag of the timeline last played is `at` this second of it.
    pub fn loud_of(&self, timeline: &Timeline, of: &Of, at: f64) -> f32 {
        self.tracks.loud(timeline, of, at)
    }

    pub fn rewind(&mut self) {
        self.player.rewind();
    }

    /// Whether what a film would hear is still being read or worked out.
    pub fn waiting(&self) -> bool {
        self.tracks.waiting()
    }

    /// Whether a file is still being read.
    pub fn loading(&self) -> bool {
        self.tracks.loading()
    }

    /// The files that could not be read, and why.
    pub fn faults(&self) -> impl Iterator<Item = (&str, String)> {
        let faults = self.tracks.faults();
        faults.map(|(file, why)| (file, why.to_owned()))
    }
}
