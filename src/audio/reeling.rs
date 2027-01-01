// SPDX-License-Identifier: AGPL-3.0-or-later

//! What recording in a node asks of its tick: [room](Track::ready) on the [reel](super::reel) ahead of
//! where it is written, and what was recorded put together once it is over ([`Keeper`]), for the editor to
//! keep as a file of the project's that the node then names (`app::recorded`).

use super::reel::{LONGEST, Reel};
use super::samples::Samples;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// Why a recording has a hole in it.
pub const LOST: &str = "The computer was too busy and some of this recording is missing.";

/// One reel of a node and the file under it, as its tick has them.
#[derive(Clone, Copy)]
pub struct Track<'a> {
    pub reel: &'a Arc<Reel>,
    pub under: Option<&'a Samples>,
    /// The option that names the file.
    pub option: &'static str,
}

/// What one reel has once its recording is over.
#[derive(Debug, Clone)]
pub struct Take {
    pub reel: Arc<Reel>,
    /// Which recording of that reel it is.
    pub nth: u64,
    pub option: &'static str,
    pub sound: Samples,
}

/// What came of one recording: a take for each track that was armed.
pub type Recorded = Vec<Take>;

impl Track<'_> {
    /// How many samples there are of it now.
    pub fn long(&self) -> usize {
        let samples = self.under.and_then(Samples::landed).and_then(Result::ok);
        samples.map_or(0, <[f32]>::len).max(self.reel.len())
    }

    /// Something may be recorded on it at any moment, where it plays at sample `playing`: have room there.
    /// What comes in was played `late` samples ago, where a device brings it in.
    pub fn ready(&self, playing: usize, late: Option<i64>) {
        let at = [Some(0), Some(playing), self.reel.writing()];
        let at = at.into_iter().flatten();
        // It may begin up to so long before where it is now.
        let at = at.map(|at| at.saturating_sub(late.unwrap_or(0).unsigned_abs() as usize));
        self.reel.make_room(at.filter(|at| *at < LONGEST));
        self.reel.late.store(late.unwrap_or(0), Relaxed);
        self.reel.live.store(late.is_some(), Relaxed);
    }
}

/// What puts together each recording that is over, on a thread of its own, once.
#[derive(Default)]
pub struct Keeper {
    /// The last recording of each reel that was.
    kept: HashMap<&'static str, u64>,
    coming: Option<Receiver<Recorded>>,
    done: Option<Recorded>,
}

impl Keeper {
    /// Look at the reels of a node. Those that end together are one recording, so nothing is begun while
    /// any is written.
    pub fn look(&mut self, tracks: &[Track<'_>]) {
        if let Some(coming) = &self.coming {
            match coming.try_recv() {
                Ok(recorded) => {
                    for take in &recorded {
                        self.kept.insert(take.option, take.nth);
                    }
                    self.done = Some(recorded).filter(|r| !r.is_empty());
                    self.coming = None;
                }
                Err(TryRecvError::Disconnected) => self.coming = None,
                Err(TryRecvError::Empty) => {}
            }
            return;
        }
        if self.done.is_some() || tracks.iter().any(|t| t.reel.writing().is_some()) {
            return;
        }
        let over = tracks.iter().filter_map(|track| {
            let nth = track.reel.done()?;
            let is_new = self.kept.get(track.option) != Some(&nth);
            // What it was laid on is still being read.
            let is_there = track.under.is_none_or(|s| s.landed().is_some());
            (is_new && is_there).then(|| {
                let under = track.under.cloned();
                (Arc::clone(track.reel), nth, track.option, under)
            })
        });
        let over: Vec<_> = over.collect();
        if over.is_empty() {
            return;
        }
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let takes = over.into_iter().filter_map(|(reel, nth, option, under)| {
                let under = under.as_ref().and_then(Samples::landed);
                let sound = reel.whole(nth, under.and_then(Result::ok).unwrap_or(&[]))?;
                Some(Take {
                    reel,
                    nth,
                    option,
                    sound: Samples::of(sound),
                })
            });
            let _ = tx.send(takes.collect());
        });
        self.coming = Some(rx);
    }

    /// The recording that is ready to be kept, once.
    pub fn take(&mut self) -> Option<Recorded> {
        self.done.take()
    }
}
