// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where somebody who talks is quiet.
//!
//! **What is quiet is judged by the recording itself**: by the room between its words and by how loud its
//! voice is. So a noisy room is as good as a silent one, as long as the voice stands out of it, and
//! nobody says how quiet a pause is.

use super::track::{RATE, Track};

/// Levels to a second.
const EACH: f64 = 100.0;

/// The least that is a pause, in levels: shorter than half a second is how people talk.
const LEAST: usize = 50;

/// What is left of a pause after a word, which dies away, and before the next, in seconds.
const AFTER: f64 = 0.15;
const BEFORE: f64 = 0.1;

/// How far over the quietest of it the room is at most, in decibels, and how far under the loudest of
/// it a voice still is. Whichever is louder is where a pause is under, and never nearer to the voice than
/// the last.
const ROOM: f32 = 8.0;
const VOICE: f32 = 30.0;
const NEAR: f32 = 10.0;

/// Nothing was recorded there, which says nothing of the room.
const SILENT: f32 = -90.0;

/// A sound is a word where this many levels of it are loud, with no more than the second between
/// them. Less is a knock or a click, in a pause like any other.
const WORD: usize = 5;
const JOINED: usize = 10;

/// The pauses between two seconds of a recording, each from when to when. None in one that is quiet all
/// through.
pub fn find(track: &Track, (from, to): (f64, f64), stopped: &dyn Fn() -> bool) -> Vec<(f64, f64)> {
    let to = to.min(track.duration());
    let from = from.max(0.0);
    let mut levels = Vec::new();
    let (mut at, mut sound) = (from, Vec::new());
    // A little at a time: it may be hours.
    while at < to && !stopped() {
        let next = (at + 10.0).min(to);
        sound.clear();
        track.read_between(at, next, &mut sound);
        let long = (f64::from(RATE) / EACH) as usize;
        levels.extend(sound.chunks_exact(long).map(level));
        at = next;
    }
    let pauses = quiet(&levels).into_iter();
    let pauses = pauses.map(|(a, b)| (from + a, (from + b).min(to)));
    pauses.filter(|(a, b)| a < b).collect()
}

/// How loud a stretch is, in decibels under full.
fn level(sound: &[f32]) -> f32 {
    let power = sound.iter().map(|s| s * s).sum::<f32>() / sound.len() as f32;
    10.0 * power.max(1e-12).log10()
}

/// The pauses among these levels, in seconds, without what is left of each.
fn quiet(levels: &[f32]) -> Vec<(f64, f64)> {
    let Some(line) = line(levels) else {
        return Vec::new();
    };
    let loud: Vec<usize> = (0..levels.len()).filter(|i| levels[*i] >= line).collect();
    let words = loud.chunk_by(|a, b| b - a <= JOINED);
    let words = words.filter(|word| word.len() >= WORD);
    let words: Vec<(usize, usize)> = words.map(|w| (w[0], w[w.len() - 1] + 1)).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let ends = [0].into_iter().chain(words.iter().map(|w| w.1));
    let starts = words.iter().map(|w| w.0).chain([levels.len()]);
    let pauses = ends.zip(starts).filter(|(a, b)| b - a >= LEAST);
    let at = |i: usize| i as f64 / EACH;
    let pauses = pauses.map(|(a, b)| {
        let after = if a == 0 { 0.0 } else { AFTER };
        let before = if b == levels.len() { 0.0 } else { BEFORE };
        (at(a) + after, at(b) - before)
    });
    pauses.collect()
}

/// The level a pause stays under. The quietest of what is heard is the room, even where nobody
/// pauses: between two syllables there is nothing else.
fn line(levels: &[f32]) -> Option<f32> {
    let mut levels: Vec<f32> = levels.iter().copied().filter(|l| *l > SILENT).collect();
    levels.sort_by(f32::total_cmp);
    let last = levels.len().checked_sub(1)?;
    let (room, voice) = (levels[last / 50], levels[last - last / 50]);
    let line = (room + ROOM).max(voice - VOICE);
    Some(line.min(voice - NEAR).max(SILENT))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A voice over this much of a room: a tone in syllables, from and to these seconds.
    fn talk(words: &[(f64, f64)], room: f32, long: f64) -> Track {
        let mut seed = 1_u32;
        let sound = (0..(long * f64::from(RATE)) as usize).map(|i| {
            let at = i as f64 / f64::from(RATE);
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (seed >> 8) as f32 / 8_388_608.0 - 1.0;
            let on = words.iter().any(|(a, b)| (*a..*b).contains(&at));
            let syllable = (at * 4.0 * std::f64::consts::TAU).sin().abs() as f32;
            let voice = (at * 180.0 * std::f64::consts::TAU).sin() as f32 * syllable;
            noise * room + if on { voice * 0.3 } else { 0.0 }
        });
        Track::from_samples(sound.collect())
    }

    #[test]
    fn a_pause_is_found_in_a_quiet_room_and_a_noisy_one() {
        for room in [0.0, 0.001, 0.03] {
            let track = talk(&[(0.0, 2.0), (3.0, 5.0), (5.3, 7.0)], room, 8.0);
            let found = find(&track, (0.0, 8.0), &|| false);
            assert_eq!(found.len(), 2, "{room}: {found:?}");
            for (is, wants) in found.iter().zip([(2.15, 2.9), (7.15, 8.0)]) {
                let off = (is.0 - wants.0).abs().max((is.1 - wants.1).abs());
                assert!(off < 0.08, "{room}: {found:?}");
            }
        }
    }

    /// Only what is asked for is listened to, and the seconds are the file's.
    #[test]
    fn a_part_is_judged_by_itself() {
        let track = talk(&[(0.0, 2.0), (3.0, 5.0), (7.0, 9.0)], 0.001, 9.0);
        let found = find(&track, (4.0, 8.0), &|| false);
        assert!(matches!(found[..], [(a, b)] if (a - 5.15).abs() < 0.08 && (b - 6.9).abs() < 0.08));
        assert!(find(&talk(&[], 0.01, 4.0), (0.0, 4.0), &|| false).is_empty());
        assert!(find(&talk(&[], 0.0, 4.0), (0.0, 4.0), &|| false).is_empty());
    }
}
