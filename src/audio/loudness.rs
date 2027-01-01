// SPDX-License-Identifier: AGPL-3.0-or-later

//! How loud a file is along its length: what its clip on a timeline is drawn from.
//!
//! It is measured from the soundtrack the player reads ([`Track`]), so what is drawn is what is
//! heard, and kept beside it in the project's `cache/`: a pair of bytes for every hundredth of a
//! second, which is a megabyte and a half for two hours.

use super::Track;
use super::track::RATE;
use crate::timeline::wave::Wave;
use std::path::Path;

/// Stretches to a second.
const STRETCHES: u32 = 100;

/// Samples to a stretch.
const EACH: usize = (RATE / STRETCHES) as usize;

/// What a kept file begins with.
const KEPT: [u8; 4] = *b"peak";

/// How loud the sound of `source` is along its length: read from `cache`, or measured and kept
/// there. `None` for a file with no sound. Blocks for as long as decoding takes: **call this on
/// a worker.** `stopped` gives it up between the decoding and the measuring.
///
/// # Errors
/// It could not be decoded, or it was stopped.
pub fn at(cache: &Path, source: &Path, stopped: &dyn Fn() -> bool) -> Result<Option<Wave>, String> {
    let kept = crate::video::clip::wave_path(cache, source)
        .ok_or_else(|| format!("{}: cannot read", source.display()))?;
    if let Some(peaks) = std::fs::read(&kept).ok().and_then(|bytes| read(&bytes)) {
        return Ok(Some(peaks));
    }
    let track = Track::decode(source, cache)?;
    if track.is_empty() {
        return Ok(None);
    }
    let wave = of(&track, stopped)?;
    // Beside its place until it is whole, so one cut short is never read back.
    let partial = kept.with_extension(format!("wave.{}.part", std::process::id()));
    std::fs::write(&partial, written(&wave))
        .and_then(|()| std::fs::rename(&partial, &kept))
        .map_err(|e| format!("{}: {e}", kept.display()))?;
    Ok(Some(wave))
}

fn written(wave: &Wave) -> Vec<u8> {
    let mut bytes = KEPT.to_vec();
    let peaks = wave.peaks.iter();
    bytes.extend(peaks.flat_map(|(low, high)| [low.cast_unsigned(), high.cast_unsigned()]));
    bytes
}

/// What was kept, or `None` for a file that is not one of these.
fn read(bytes: &[u8]) -> Option<Wave> {
    let (pairs, rest) = bytes.strip_prefix(&KEPT)?.as_chunks::<2>();
    (rest.is_empty() && !pairs.is_empty()).then(|| Wave {
        rate: f64::from(STRETCHES),
        peaks: (pairs.iter())
            .map(|[low, high]| (low.cast_signed(), high.cast_signed()))
            .collect(),
    })
}

/// The quietest and the loudest of these samples, at 127 to full.
fn peak(samples: impl Iterator<Item = f32> + Clone) -> (i8, i8) {
    let part = |sample: f32| (sample * 127.0).round().clamp(-127.0, 127.0) as i8;
    (
        part(samples.clone().fold(f32::INFINITY, f32::min)),
        part(samples.fold(f32::NEG_INFINITY, f32::max)),
    )
}

/// Samples held in memory, measured finely enough to be drawn across a node however short they are.
pub(super) fn drawn(samples: &[f32]) -> Wave {
    const ACROSS: usize = 2400;
    let each = samples.len().div_ceil(ACROSS).max(1);
    let stretches = samples.chunks(each);
    Wave {
        rate: f64::from(RATE) / each as f64,
        peaks: stretches.map(|s| peak(s.iter().copied())).collect(),
    }
}

/// The wave of a take of its own while it is recorded, which is measured as it comes.
#[derive(Default)]
pub struct Growing {
    wave: Option<std::sync::Arc<Wave>>,
    drawn: usize,
}

impl Growing {
    /// Go on with what `reel` has now. There is none once it is kept, or lies over a file.
    pub fn follow(&mut self, reel: &super::reel::Reel) {
        let Some(len) = reel.bare().filter(|len| *len > 0) else {
            *self = Self::default();
            return;
        };
        if len < self.drawn {
            *self = Self::default();
        }
        let whole = len - len % EACH;
        if whole > self.drawn {
            let wave = self.wave.get_or_insert_with(|| {
                std::sync::Arc::new(Wave {
                    rate: f64::from(STRETCHES),
                    peaks: Vec::new(),
                })
            });
            let new = reel.between(self.drawn..whole);
            let peaks = new.chunks(EACH).map(|s| peak(s.iter().copied()));
            std::sync::Arc::make_mut(wave).peaks.extend(peaks);
            self.drawn = whole;
        }
    }

    pub fn wave(&self) -> Option<std::sync::Arc<Wave>> {
        self.wave.clone()
    }
}

/// A whole track, measured a second at a time.
fn of(track: &Track, stopped: &dyn Fn() -> bool) -> Result<Wave, String> {
    let second = EACH * STRETCHES as usize;
    let mut peaks = Vec::with_capacity(track.len() / EACH + 1);
    for from in (0..track.len()).step_by(second) {
        if stopped() {
            return Err("stopped".to_string());
        }
        let len = second.min(track.len() - from);
        let samples = track.stretch(from as i64, len, None);
        let stretches = samples.chunks(EACH);
        peaks.extend(stretches.map(|stretch| peak(stretch.iter().flatten().copied())));
    }
    Ok(Wave {
        rate: f64::from(STRETCHES),
        peaks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A second of silence, then one with the left side at half up and the right at a quarter
    /// down: both sides count, and each stretch is a hundredth of a second.
    #[test]
    fn a_stretch_is_the_furthest_either_side_goes() {
        let mut samples = vec![[0.0; 2]; RATE as usize];
        samples.extend(vec![[0.5, -0.25]; RATE as usize + 1]);
        let wave = of(&Track::from_stereo(samples), &|| false).unwrap();
        assert_eq!(wave.peaks.len(), 201, "and what is left over is one more");
        assert_eq!(wave.peaks[99], (0, 0));
        // 0.5 and 0.25 of 127 are 63.5 and 31.75.
        assert_eq!(wave.peaks[100], (-32, 64));
        assert_eq!(wave.peaks[200], (-32, 64));
        assert!(of(&Track::from_samples(vec![0.1; 9]), &|| true).is_err());
    }

    #[test]
    fn what_was_kept_is_read_back_and_anything_else_is_not() {
        let wave = Wave {
            rate: f64::from(STRETCHES),
            peaks: vec![(-127, 127), (0, 1)],
        };
        let kept = written(&wave);
        assert_eq!(read(&kept), Some(wave));
        for not in [&kept[..kept.len() - 1], &kept[4..], b"peak", b""] {
            assert!(read(not).is_none(), "{not:?}");
        }
    }
}
