// SPDX-License-Identifier: AGPL-3.0-or-later

//! A sound file as a node plays it: every sample of it in memory, both sides as one.
//!
//! A [`Track`] is read from the disk a frame at a time, which is right for a film's soundtrack and
//! too slow for a drum: a sound that is hit is asked for a sample at a time, from anywhere, by a
//! thread that may not wait. So a file is decoded as a track is, into the same cache, and then
//! held. Everyone who plays one file holds the one copy.

use super::track::{RATE, Track};
use crate::nodes::Assets;
use crate::timeline::wave::Wave;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

/// The longest that is held, in samples: ten minutes, which is 115 MB. What is longer ends there.
pub const LONGEST: usize = RATE as usize * 600;

/// What a node says of a file that is longer.
pub const CUT: &str = "the first 10 minutes of its file";

type Held = Result<Sound, String>;

/// Every sample, and the shape of them all.
#[derive(Debug)]
struct Sound {
    samples: Vec<f32>,
    wave: Arc<Wave>,
    /// There is more in the file.
    is_cut: bool,
}

impl Sound {
    /// As much of `track` as is held, or why it could not be read.
    fn of(track: &Track, longest: usize) -> Held {
        let samples = track.middles(longest)?;
        Ok(Self {
            is_cut: samples.len() < track.len(),
            ..samples.into()
        })
    }
}

impl From<Vec<f32>> for Sound {
    fn from(samples: Vec<f32>) -> Self {
        let wave = Arc::new(super::loudness::drawn(&samples));
        Self {
            samples,
            wave,
            is_cut: false,
        }
    }
}

/// The sounds something holds, by the file and the cache, which the next to ask is handed.
type Named = ((PathBuf, PathBuf), Weak<OnceLock<Held>>);
static HELD: Mutex<Vec<Named>> = Mutex::new(Vec::new());

/// A file's sound, which may still be on its way.
#[derive(Clone, Debug)]
pub struct Samples(Arc<OnceLock<Held>>);

impl Samples {
    /// The file `reference` names. `None` where it names none, or one still being copied into the
    /// project.
    pub fn named(reference: &str, files: &dyn Assets) -> Option<Self> {
        let there = !reference.is_empty() && !files.is_coming(reference);
        there.then(|| Self::start(files.resolve(reference), files.cache_dir()))
    }

    /// Start reading `source` on a thread of its own, or join whoever has. Never waits. One that
    /// failed is tried again.
    fn start(source: PathBuf, cache: PathBuf) -> Self {
        let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
        let failed = |sound: &OnceLock<Held>| matches!(sound.get(), Some(Err(_)));
        held.retain(|(_, sound)| sound.upgrade().is_some_and(|s| !failed(&s)));
        let name = (source, cache);
        let there = held.iter().find(|(of, _)| *of == name);
        if let Some(there) = there.and_then(|(_, sound)| sound.upgrade()) {
            return Self(there);
        }
        let slot = Arc::new(OnceLock::new());
        held.push((name.clone(), Arc::downgrade(&slot)));
        let landing = Arc::clone(&slot);
        std::thread::spawn(move || {
            let track = Track::decode(&name.0, &name.1);
            let _ = landing.set(track.and_then(|track| Sound::of(&track, LONGEST)));
        });
        Self(slot)
    }

    /// Known samples, for tests.
    pub fn of(samples: Vec<f32>) -> Self {
        Self(Arc::new(OnceLock::from(Ok(samples.into()))))
    }

    /// Be the file `reference` names to whoever asks for it, while this is held: one that was written
    /// from these samples.
    pub fn stand_for(&self, reference: &str, files: &dyn Assets) {
        let name = (files.resolve(reference), files.cache_dir());
        let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
        held.retain(|(of, _)| *of != name);
        held.push((name, Arc::downgrade(&self.0)));
    }

    /// Every sample, 48,000 a second, or why there are none. `None` while it is on its way.
    #[inline]
    pub fn landed(&self) -> Option<Result<&[f32], &str>> {
        let landed = self.0.get()?;
        let samples = landed.as_ref().map(|sound| sound.samples.as_slice());
        Some(samples.map_err(String::as_str))
    }

    /// The shape of it, to be drawn, where it has landed.
    pub fn wave(&self) -> Option<&Arc<Wave>> {
        Some(&self.0.get()?.as_ref().ok()?.wave)
    }

    /// Whether the file is longer than what is held of it.
    pub fn is_cut(&self) -> bool {
        matches!(self.0.get(), Some(Ok(sound)) if sound.is_cut)
    }

    /// How long it is, in seconds, where it has landed.
    pub fn seconds(&self) -> Option<f64> {
        let samples = self.landed()?.ok()?;
        Some(samples.len() as f64 / f64::from(RATE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every sample of a file is held, however long it is, and what is past the longest is said to be
    /// left out.
    #[test]
    fn a_file_is_held_to_its_last_sample() {
        // Lengths that a second of 48,000 does not divide.
        for len in (1..60_000).step_by(911) {
            let track = Track::from_samples(vec![0.5; len]);
            let sound = Sound::of(&track, LONGEST).unwrap();
            assert_eq!((sound.samples.len(), sound.is_cut), (len, false));
        }
        let track = Track::from_samples(vec![0.5; 1001]);
        let sound = Sound::of(&track, 1000).unwrap();
        assert_eq!((sound.samples.len(), sound.is_cut), (1000, true));
    }
}
