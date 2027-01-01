// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is being recorded in a node, in memory: a Tape's sound, and each track of a Four-Track.
//!
//! **It is played while it is written.** A loop comes round on the sample its recording ended at, which no
//! file could be read back for. So the thread that makes the sound writes each sample here and reads it
//! from here, and the file is written behind it, by the tick's side ([`super::reeling`]).
//!
//! **A reel lies over a file.** Where nothing was recorded since, the file is heard, so a few bars laid on
//! top of ten minutes are a few bars of memory. Once a new file has it all, the node names that one and the
//! reel is blank again. Undo names the old file, and the reel, which was not over that one, is blank too.
//!
//! **Nothing here waits or allocates on the sound's thread.** The tick makes room ahead of where it writes
//! ([`Reel::make_room`]). Blanking is a number: a second of it that was written under an older one is not
//! there. Two banks take turns, so what fades out under a new take is still there to fade.
//!
//! **One writes.** While one program fades into the next both play, and both would lay the same sound on
//! top. The newest takes the reel ([`Side::claim`]), and the one before only reads.

use super::samples::Samples;
use super::track::RATE;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{
    AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed,
};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

/// A second, which is how much room is made at a time.
const PART: usize = RATE as usize;

/// The longest take, in seconds and in samples: ten minutes, as the longest file that is held.
const PARTS: usize = 600;
pub const LONGEST: usize = PARTS * PART;

/// How far ahead of where it is written there is room, in seconds.
const AHEAD: usize = 3;

/// One second of it, and the take it is of.
#[derive(Default)]
struct Part {
    of: AtomicU32,
    samples: OnceLock<Box<[AtomicU32]>>,
}

/// See the module.
pub struct Reel {
    banks: [Box<[Part]>; 2],
    /// The take there is: an even one is in the first bank.
    take: AtomicU32,
    /// It is a take of its own and lies over nothing.
    bare: AtomicBool,
    /// How long that one is.
    len: AtomicUsize,
    /// The file it lies over, and the file that has all of it up to recording [`Self::kept`].
    over: AtomicU64,
    to: AtomicU64,
    kept: AtomicU64,
    /// How many recordings have begun, and how many are over.
    began: AtomicU64,
    ended: AtomicU64,
    /// Which program writes.
    writer: AtomicU64,
    /// Where it is being written. Under 0 while it is not.
    at: AtomicI64,
    /// How many samples ago what comes in now was played ([`super::reeling`]).
    pub late: AtomicI64,
    /// It is a microphone's, or whatever else a device brings in.
    pub live: AtomicBool,
    /// A sample had no room.
    lost: AtomicBool,
    /// What it was last kept as, and the one before, so that an undo is heard at once.
    files: Mutex<[Option<Samples>; 2]>,
}

impl std::fmt::Debug for Reel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reel").finish_non_exhaustive()
    }
}

impl Default for Reel {
    fn default() -> Self {
        let bank = || (0..PARTS).map(|_| Part::default()).collect();
        Self {
            banks: [bank(), bank()],
            // No part is of it yet: each says 0.
            take: AtomicU32::new(1),
            bare: AtomicBool::new(false),
            len: AtomicUsize::new(0),
            over: AtomicU64::new(0),
            to: AtomicU64::new(0),
            kept: AtomicU64::new(0),
            began: AtomicU64::new(0),
            ended: AtomicU64::new(0),
            writer: AtomicU64::new(0),
            at: AtomicI64::new(-1),
            late: AtomicI64::new(0),
            live: AtomicBool::new(false),
            lost: AtomicBool::new(false),
            files: Mutex::default(),
        }
    }
}

/// A file by its name, as a reel knows it. 0 is none.
pub fn name_of(reference: &str) -> u64 {
    if reference.is_empty() {
        return 0;
    }
    let mut hasher = DefaultHasher::new();
    reference.hash(&mut hasher);
    hasher.finish().max(1)
}

/// What a take is, as whoever plays it keeps it: a program that is fading out goes on with its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Side {
    take: u32,
    bare: bool,
    len: usize,
    /// The program that has claimed it.
    by: u64,
}

/// A number for a program that will claim reels, which no other has.
pub fn writer() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Relaxed)
}

impl Side {
    /// At the first sample of a program: take the reel to write, and see what it has for `file`. True
    /// where that is another sound than this one's was.
    #[inline]
    pub fn claim(&mut self, reel: &Reel, by: u64, file: u64) -> bool {
        if self.by == by {
            return false;
        }
        let was = *self;
        reel.writer.store(by, Relaxed);
        // One that stopped being played in the middle of a recording left it at that.
        if was.by == 0 && reel.began.load(Relaxed) != reel.ended.load(Relaxed) {
            reel.at.store(-1, Relaxed);
            reel.ended.store(reel.began.load(Relaxed), Relaxed);
        }
        let (over, to) = (reel.over.load(Relaxed), reel.to.load(Relaxed));
        let mut is_other = was.by != 0;
        if file == over {
            is_other = false;
        } else {
            if to == file {
                is_other = false;
            }
            // The file has all of it, or is none that this was laid on. One that was recorded on since
            // lies over the new file as it did over the old.
            let has_all = reel.kept.load(Relaxed) == reel.began.load(Relaxed);
            if to != file || has_all {
                reel.blank();
            }
            reel.over.store(file, Relaxed);
        }
        *self = reel.side(by);
        is_other
    }

    /// What a reel has for `file`, for one that only reads.
    pub fn look(reel: &Reel, file: u64) -> Self {
        if reel.over.load(Relaxed) == file {
            reel.side(0)
        } else {
            Self::default()
        }
    }

    /// How long the sound is, over a file of `under` samples.
    #[inline]
    pub fn len(&self, under: usize) -> usize {
        if self.bare {
            self.len
        } else {
            under.max(self.len)
        }
    }

    /// Whether there is anything recorded in it.
    pub fn is_blank(&self) -> bool {
        self.len == 0
    }

    /// Whether it lies over nothing.
    pub fn is_bare(&self) -> bool {
        self.bare
    }

    /// Sample `i` of the sound, over the file `under`.
    #[inline]
    pub fn at(&self, reel: &Reel, under: &[f32], i: i64) -> f32 {
        let Ok(i) = usize::try_from(i) else {
            return 0.0;
        };
        if i < self.len
            && let Some(laid) = reel.read(self.take, i)
        {
            return laid;
        }
        if self.bare {
            return 0.0;
        }
        under.get(i).copied().unwrap_or(0.0)
    }

    /// Put a sample there, where this program is the one that writes.
    #[inline]
    pub fn put(&mut self, reel: &Reel, i: i64, sample: f32) {
        let Some(i) = usize::try_from(i).ok().filter(|i| *i < LONGEST) else {
            return;
        };
        if reel.writer.load(Relaxed) != self.by {
            return;
        }
        self.len = self.len.max(i + 1);
        reel.len.store(self.len, Relaxed);
        reel.at.store(i as i64, Relaxed);
        reel.write(self.take, i, sample);
    }

    /// It is this long, with what is still on its way silent until it is there.
    pub fn lengthen(&mut self, reel: &Reel, len: usize) {
        if self.writes(reel) {
            self.len = self.len.max(len.min(LONGEST));
            reel.len.store(self.len, Relaxed);
        }
    }

    /// Whether this program is the one that writes.
    #[inline]
    pub fn writes(&self, reel: &Reel) -> bool {
        reel.writer.load(Relaxed) == self.by
    }

    /// Begin a recording: a take of its own that lies over nothing, or on top of what is there.
    pub fn begin(&mut self, reel: &Reel, is_new: bool) {
        if !self.writes(reel) {
            return;
        }
        if is_new {
            reel.blank();
            reel.bare.store(true, Relaxed);
        }
        reel.began.fetch_add(1, Relaxed);
        reel.lost.store(false, Relaxed);
        reel.at.store(0, Relaxed);
        *self = reel.side(self.by);
    }

    /// It is over, with the last of it written.
    pub fn end(&self, reel: &Reel) {
        if self.writes(reel) {
            reel.at.store(-1, Relaxed);
            reel.ended.store(reel.began.load(Relaxed), Relaxed);
        }
    }

    /// Another program began: one that only reads sees what the writer has made of it.
    #[inline]
    pub fn follow(&mut self, reel: &Reel) {
        *self = reel.side(self.by);
    }
}

impl Reel {
    fn side(&self, by: u64) -> Side {
        Side {
            take: self.take.load(Relaxed),
            bare: self.bare.load(Relaxed),
            len: self.len.load(Relaxed),
            by,
        }
    }

    fn blank(&self) {
        self.take.fetch_add(1, Relaxed);
        self.bare.store(false, Relaxed);
        self.len.store(0, Relaxed);
    }

    fn part(&self, take: u32, i: usize) -> &Part {
        &self.banks[take as usize % 2][i / PART]
    }

    #[inline]
    fn read(&self, take: u32, i: usize) -> Option<f32> {
        let part = self.part(take, i);
        if part.of.load(Relaxed) != take {
            return None;
        }
        let sample = f32::from_bits(part.samples.get()?[i % PART].load(Relaxed));
        // What was not written in it.
        (!sample.is_nan()).then_some(sample)
    }

    fn write(&self, take: u32, i: usize, sample: f32) {
        let part = self.part(take, i);
        let Some(samples) = part.samples.get() else {
            self.lost.store(true, Relaxed);
            return;
        };
        if part.of.load(Relaxed) != take {
            for old in samples {
                old.store(f32::NAN.to_bits(), Relaxed);
            }
            part.of.store(take, Relaxed);
        }
        let sample = if sample.is_finite() { sample } else { 0.0 };
        samples[i % PART].store(sample.to_bits(), Relaxed);
    }

    /// Have room from each of these samples on, and at the beginning of the next take.
    pub fn make_room(&self, from: impl IntoIterator<Item = usize>) {
        let make = |part: &Part| {
            part.samples.get_or_init(|| {
                (0..PART)
                    .map(|_| AtomicU32::new(f32::NAN.to_bits()))
                    .collect()
            });
        };
        let take = self.take.load(Relaxed);
        for from in from {
            let bank = &self.banks[take as usize % 2];
            bank.iter().skip(from / PART).take(AHEAD).for_each(make);
        }
        let next = &self.banks[(take as usize + 1) % 2];
        next.iter().take(AHEAD).for_each(make);
    }

    /// How long what is recorded in it is.
    #[expect(clippy::len_without_is_empty, reason = "`done` is what anyone asks")]
    pub fn len(&self) -> usize {
        self.len.load(Relaxed)
    }

    /// Where it is being written, while it is.
    pub fn writing(&self) -> Option<usize> {
        usize::try_from(self.at.load(Relaxed)).ok()
    }

    /// Whether what is recorded is a take of its own, and how long it is so far.
    pub fn bare(&self) -> Option<usize> {
        let is_bare = self.bare.load(Relaxed);
        is_bare.then(|| self.len.load(Relaxed))
    }

    /// Whether a sample of this recording had nowhere to go.
    pub fn has_lost(&self) -> bool {
        self.lost.load(Relaxed)
    }

    /// The recording that is over and in no file yet.
    pub fn done(&self) -> Option<u64> {
        let (began, ended) = (self.began.load(Relaxed), self.ended.load(Relaxed));
        (began == ended && ended != self.kept.load(Relaxed) && self.len.load(Relaxed) > 0)
            .then_some(ended)
    }

    /// All of the sound after recording `nth`, over the file `under`. `None` where another began.
    pub fn whole(&self, nth: u64, under: &[f32]) -> Option<Vec<f32>> {
        let side = self.side(0);
        let whole = (0..side.len(under.len()) as i64).map(|i| side.at(self, under, i));
        let whole = whole.collect();
        (self.began.load(Relaxed) == nth).then_some(whole)
    }

    /// These samples of what has been recorded so far.
    pub fn between(&self, which: std::ops::Range<usize>) -> Vec<f32> {
        let side = self.side(0);
        which.map(|i| side.at(self, &[], i as i64)).collect()
    }

    /// The file `reference` has all of it, up to and with recording `nth`.
    pub fn keep(&self, nth: u64, reference: &str, sound: Samples) {
        // Until the node that names it has it.
        let mut files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        files.swap(0, 1);
        files[1] = Some(sound);
        drop(files);
        self.to.store(name_of(reference), Relaxed);
        self.kept.store(nth, Relaxed);
    }
}

/// A reel, and what whoever asked for it may do with it.
#[derive(Debug, Clone, Default)]
pub struct Reeled {
    pub reel: Arc<Reel>,
    pub may: May,
}

/// What may be done with the reels of a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum May {
    /// Record into them, and keep what was recorded as files: the show.
    #[default]
    Keep,
    /// Record, and keep nothing: a film, which has reels of its own.
    Record,
    /// Only read: a node that is previewed beside the show.
    Read,
}

/// The reels of a project, each by its node and which of that one's it is. Whoever asks for one that is
/// held is handed it.
#[derive(Debug, Clone, Default)]
pub struct Reels {
    held: Arc<Mutex<Held>>,
    may: May,
}

type Held = HashMap<(crate::graph::NodeId, usize), Weak<Reel>>;

impl Reels {
    /// Those of a film.
    pub fn of_film() -> Self {
        Self {
            may: May::Record,
            ..Self::default()
        }
    }

    /// The same ones, only to be read.
    #[must_use]
    pub fn read(&self) -> Self {
        Self {
            held: Arc::clone(&self.held),
            may: May::Read,
        }
    }

    pub fn of(&self, node: crate::graph::NodeId, nth: usize) -> Reeled {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let there = held.get(&(node, nth)).and_then(Weak::upgrade);
        let reel = there.unwrap_or_else(|| {
            held.retain(|_, reel| reel.strong_count() > 0);
            let reel = Arc::new(Reel::default());
            held.insert((node, nth), Arc::downgrade(&reel));
            reel
        });
        Reeled {
            reel,
            may: self.may,
        }
    }
}

/// The same project's.
impl PartialEq for Reels {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.held, &other.held) && self.may == other.may
    }
}

impl Eq for Reels {}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(side: &Side, reel: &Reel, under: &[f32]) -> Vec<f32> {
        let len = side.len(under.len()) as i64;
        (0..len).map(|i| side.at(reel, under, i)).collect()
    }

    /// What is laid on a file is heard where it is and the file everywhere else, until the file that has
    /// it all is named. Then the reel is blank, and blank too where the old file is named again.
    #[test]
    fn it_lies_over_its_file() {
        let (reel, old) = (Reel::default(), [0.1; 5]);
        reel.make_room([0]);
        let mut side = Side::default();
        side.claim(&reel, 1, name_of("old"));
        side.begin(&reel, false);
        side.put(&reel, 2, 0.5);
        assert!(reel.done().is_none());
        side.end(&reel);
        let laid = [0.1, 0.1, 0.5, 0.1, 0.1];
        assert_eq!(all(&side, &reel, &old), laid);
        let nth = reel.done().unwrap();
        let new = reel.whole(nth, &old).unwrap();
        assert_eq!(new, laid);
        reel.keep(nth, "new", Samples::of(new.clone()));
        assert!(reel.done().is_none());
        let fading = side;
        assert!(!side.claim(&reel, 2, name_of("new")), "the same sound");
        assert!(side.is_blank());
        assert_eq!(all(&side, &reel, &new), laid);
        assert_eq!(all(&fading, &reel, &old), laid, "it fades out as it was");
        assert!(side.claim(&reel, 3, name_of("old")));
        assert_eq!(all(&side, &reel, &old), old);
    }

    /// A take of its own has nothing of the file in it, and one that was begun before the last was in
    /// its file is not blanked with that.
    #[test]
    fn a_new_take_lies_over_nothing() {
        let (reel, old) = (Reel::default(), [0.1; 5]);
        reel.make_room([0]);
        let mut side = Side::default();
        side.claim(&reel, 1, name_of("old"));
        side.begin(&reel, true);
        side.put(&reel, 0, 0.5);
        side.put(&reel, 1, 0.6);
        side.end(&reel);
        assert_eq!(all(&side, &reel, &old), [0.5, 0.6]);
        let nth = reel.done().unwrap();
        side.begin(&reel, false);
        side.put(&reel, 1, 0.7);
        assert!(reel.whole(nth, &old).is_none(), "another began");
        reel.keep(nth, "new", Samples::of(Vec::new()));
        side.claim(&reel, 2, name_of("new"));
        side.put(&reel, 2, 0.8);
        side.end(&reel);
        assert_eq!(all(&side, &reel, &[0.5, 0.6]), [0.5, 0.7, 0.8]);
        assert!(reel.done().is_some());
    }

    /// Only the newest program writes, and what has no room is said to be lost.
    #[test]
    fn one_writes() {
        let reel = Reel::default();
        reel.make_room([0]);
        let mut old = Side::default();
        old.claim(&reel, 1, 0);
        old.begin(&reel, true);
        let mut new = old;
        new.claim(&reel, 2, 0);
        old.put(&reel, 0, 0.5);
        new.put(&reel, 0, 0.25);
        old.put(&reel, 0, 0.5);
        assert_eq!(all(&new, &reel, &[]), [0.25]);
        assert!(!reel.has_lost());
        new.put(&reel, (AHEAD * PART) as i64, 0.5);
        assert!(reel.has_lost());
    }
}
