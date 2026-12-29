// SPDX-License-Identifier: AGPL-3.0-or-later

//! A sound file as a node plays it: every sample of it in memory, both sides as one.
//!
//! A [`Track`] is read from the disk a frame at a time, which is right for a film's soundtrack and
//! too slow for a drum: a sound that is hit is asked for a sample at a time, from anywhere, by a
//! thread that may not wait. So a file is decoded as a track is, into the same cache, and then
//! held. Everyone who plays one file holds the one copy.

use super::track::{RATE, Track};
use crate::nodes::Assets;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

/// The longest that is held: ten minutes, which is 115 MB. What is longer ends there.
const LONGEST: f64 = 600.0;

type Held = Result<Vec<f32>, String>;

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
            let read = Track::decode(&name.0, &name.1).map(|track| {
                let mut all = Vec::new();
                track.read_between(0.0, track.duration().min(LONGEST), &mut all);
                all
            });
            let _ = landing.set(read);
        });
        Self(slot)
    }

    /// Known samples, for tests.
    pub fn of(samples: Vec<f32>) -> Self {
        Self(Arc::new(OnceLock::from(Ok(samples))))
    }

    /// Stand in for the file `reference` names, while this is held.
    #[cfg(test)]
    pub fn pose_as(&self, reference: &str, files: &dyn Assets) {
        let name = (files.resolve(reference), files.cache_dir());
        let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
        held.push((name, Arc::downgrade(&self.0)));
    }

    /// Every sample, 48,000 a second, or why there are none. `None` while it is on its way.
    #[inline]
    pub fn landed(&self) -> Option<Result<&[f32], &str>> {
        let landed = self.0.get()?;
        Some(landed.as_deref().map_err(String::as_str))
    }

    /// How long it is, in seconds, where it has landed.
    pub fn seconds(&self) -> Option<f64> {
        let samples = self.landed()?.ok()?;
        Some(samples.len() as f64 / f64::from(RATE))
    }
}
