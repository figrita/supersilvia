// SPDX-License-Identifier: AGPL-3.0-or-later

//! How loud a file is along its length and where its beats are: what its clip on a timeline is
//! drawn from, what others catch on, and where somebody talking in it pauses.
//!
//! It is measured from the soundtrack the player reads ([`Track`]), so what is drawn is what is
//! heard, and kept beside it in the project's `cache/`: three bytes for every hundredth of a
//! second, which is two megabytes for two hours, after four for each beat.

use super::Track;
use super::beats::Listener;
use super::clean::Meter;
use super::track::RATE;
use crate::timeline::wave::Wave;
use std::path::Path;

/// Stretches to a second.
pub const STRETCHES: u32 = 100;

/// Samples to a stretch.
pub(super) const EACH: usize = (RATE / STRETCHES) as usize;

/// What a kept file begins with, before how many beats it has.
const KEPT: [u8; 4] = *b"wave";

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
    bytes.extend((wave.beats.len() as u32).to_le_bytes());
    bytes.extend(wave.beats.iter().flat_map(|beat| beat.to_le_bytes()));
    let stretches = wave.peaks.iter().zip(&wave.levels);
    bytes.extend(
        stretches.flat_map(|((low, high), level)| [*low, *high, *level].map(i8::cast_unsigned)),
    );
    bytes
}

/// What was kept, or `None` for a file that is not one of these.
fn read(bytes: &[u8]) -> Option<Wave> {
    let (beats, rest) = bytes.strip_prefix(&KEPT)?.split_first_chunk::<4>()?;
    let beats = (u32::from_le_bytes(*beats) as usize).checked_mul(4)?;
    let (beats, stretches) = rest.split_at_checked(beats)?;
    let (stretches, rest) = stretches.as_chunks::<3>();
    (rest.is_empty() && !stretches.is_empty()).then(|| Wave {
        rate: f64::from(STRETCHES),
        peaks: (stretches.iter())
            .map(|[low, high, _]| (low.cast_signed(), high.cast_signed()))
            .collect(),
        levels: stretches.iter().map(|[.., l]| l.cast_signed()).collect(),
        beats: (beats.as_chunks::<4>().0.iter())
            .map(|beat| f32::from_le_bytes(*beat))
            .collect(),
    })
}

/// The quietest and the loudest of these samples, at 127 to full.
pub(super) fn peak(samples: impl Iterator<Item = f32> + Clone) -> (i8, i8) {
    let part = |sample: f32| (sample * 127.0).round().clamp(-127.0, 127.0) as i8;
    (
        part(samples.clone().fold(f32::INFINITY, f32::min)),
        part(samples.fold(f32::NEG_INFINITY, f32::max)),
    )
}

/// A whole track, measured a second at a time.
fn of(track: &Track, stopped: &dyn Fn() -> bool) -> Result<Wave, String> {
    let second = EACH * STRETCHES as usize;
    let mut peaks = Vec::with_capacity(track.len() / EACH + 1);
    let mut levels = Vec::with_capacity(peaks.capacity());
    let (mut listener, mut meter) = (Listener::new(RATE / 2), Meter::new());
    for from in (0..track.len()).step_by(second) {
        if stopped() {
            return Err("stopped".to_string());
        }
        let len = second.min(track.len() - from);
        let samples = track.stretch(from as i64, len, None);
        let pairs = samples.chunks(2).map(|pair| {
            let sum: f32 = pair.iter().flatten().sum();
            sum / (2 * pair.len()) as f32
        });
        listener.hear(&pairs.collect::<Vec<f32>>());
        let stretches = samples.chunks(EACH);
        peaks.extend(stretches.map(|stretch| peak(stretch.iter().flatten().copied())));
        levels.extend(meter.hear(samples).into_iter().map(|l| l.round() as i8));
    }
    Ok(Wave {
        rate: f64::from(STRETCHES),
        peaks,
        levels,
        beats: listener.beats().into_iter().map(|b| b as f32).collect(),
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
        assert_eq!((wave.levels.len(), wave.levels[99]), (201, -120));
        assert!(of(&Track::from_samples(vec![0.1; 9]), &|| true).is_err());
    }

    #[test]
    fn what_was_kept_is_read_back_and_anything_else_is_not() {
        let wave = Wave {
            rate: f64::from(STRETCHES),
            peaks: vec![(-127, 127), (0, 1)],
            levels: vec![-3, -120],
            beats: vec![0.5, 1.0, 1.5],
        };
        let kept = written(&wave);
        assert_eq!(read(&kept), Some(wave));
        for not in [
            &kept[..kept.len() - 1],
            &kept[4..],
            &kept[..12],
            b"wave",
            b"",
        ] {
            assert!(read(not).is_none(), "{not:?}");
        }
    }

    /// A click every half second is a beat every half second, to within a frame of video.
    #[test]
    fn music_has_its_beats() {
        let half = RATE as usize / 2;
        let click = |i: usize| (1.0 - i as f32 / 2000.0).max(0.0) * (i as f32 * 0.05).sin();
        let samples = (0..half * 24).map(|i| [click(i % half); 2]).collect();
        let wave = of(&Track::from_stereo(samples), &|| false).unwrap();
        assert!(wave.beats.len() > 18, "{:?}", wave.beats);
        for beat in &wave.beats {
            let off = (beat * 2.0 - (beat * 2.0).round()) / 2.0;
            assert!(off.abs() < 0.033, "{beat}");
        }
    }
}
