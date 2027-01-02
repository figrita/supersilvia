// SPDX-License-Identifier: AGPL-3.0-or-later

//! The key of a sound, and the chord of each part of it.

use super::bars::Like;
use super::hear::{Chroma, Heard};

const NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

/// How much each note of a key is heard in it, from its root: Krumhansl and Kessler's measure.
const MAJOR: Chroma = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const MINOR: Chroma = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];

/// A root and whether it is minor: a key's or a chord's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Root {
    pub note: u8,
    pub minor: bool,
}

impl Root {
    /// As a key is said, `A minor`.
    pub fn key(self) -> String {
        let kind = if self.minor { "minor" } else { "major" };
        format!("{} {kind}", NAMES[usize::from(self.note)])
    }

    /// As a chord is written, `Am`.
    pub fn chord(self) -> String {
        let kind = if self.minor { "m" } else { "" };
        format!("{}{kind}", NAMES[usize::from(self.note)])
    }

    fn all() -> impl Iterator<Item = Self> {
        (0..24).map(|i| Self {
            note: i % 12,
            minor: i >= 12,
        })
    }
}

/// The key, and how sure it is, 0 to 1. `None` where there are no notes to speak of.
pub fn key(heard: &Heard) -> Option<(Root, f32)> {
    let mut sum = [0.0_f32; 12];
    for (chroma, bass) in heard.notes.chroma.iter().zip(&heard.notes.bass) {
        for i in 0..12 {
            sum[i] += chroma[i] + bass[i];
        }
    }
    let mut said: Vec<(f32, Root)> = Root::all()
        .map(|root| {
            let of = if root.minor { &MINOR } else { &MAJOR };
            let turned = std::array::from_fn(|i| of[(i + 12 - usize::from(root.note)) % 12]);
            (together(&sum, &turned), root)
        })
        .collect();
    said.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (first, second) = (said[0], said[1]);
    (first.0 > 0.35).then(|| (first.1, ((first.0 - second.0) * 8.0).clamp(0.0, 1.0)))
}

/// How two go up and down together, 1 for exactly.
fn together(a: &Chroma, b: &Chroma) -> f32 {
    let (ma, mb) = (a.iter().sum::<f32>() / 12.0, b.iter().sum::<f32>() / 12.0);
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for (a, b) in a.iter().zip(b) {
        ab += (a - ma) * (b - mb);
        aa += (a - ma).powi(2);
        bb += (b - mb).powi(2);
    }
    ab / (aa * bb).sqrt().max(1e-9)
}

/// The chords that are told apart: whether it is minor, and its seventh where it has one.
///
/// **A seventh is listened for and not said.** Fm7 has all of G# major in it, and Cmaj7 all of E minor,
/// so whoever knows triads alone hears the wrong one.
const KINDS: [(bool, Option<usize>); 5] = [
    (false, None),
    (true, None),
    (false, Some(10)),
    (false, Some(11)),
    (true, Some(10)),
];
const CHORDS: usize = KINDS.len() * 12;

/// How much the bass says, against the notes over it: its root, its fifth and its third.
const UNDER: [f32; 3] = [0.3, 0.15, 0.12];
/// How well the notes of the best have to fit for there to be one: what is struck and has no pitch fits all of
/// them, about 0.58.
const CLEAR: f32 = 0.68;
/// For a chord of the key before one that is not, and for one with no seventh.
const OWN: f32 = 0.02;
const PLAIN: f32 = 0.03;
/// What another chord costs where a bar begins, and in the middle of one.
const AT_BAR: f32 = 0.03;
const WITHIN: f32 = 0.15;

fn triad(chord: usize) -> Root {
    Root {
        note: (chord % 12) as u8,
        minor: KINDS[chord / 12].0,
    }
}

/// How well each chord fits what is played in some beats. `None` where that is no chord.
fn fits(beats: &[Like], key: Option<Root>) -> Option<[f32; CHORDS]> {
    let (mut upper, mut lowest) = ([0.0_f32; 12], [0.0_f32; 12]);
    for beat in beats {
        for i in 0..12 {
            upper[i] += beat.upper[i];
            lowest[i] += beat.lowest[i];
        }
    }
    let size = |of: &Chroma| of.iter().map(|v| v * v).sum::<f32>().sqrt();
    let (whole, deep) = (size(&upper), size(&lowest).max(1e-9));
    if whole < 1e-6 {
        return None;
    }
    let mut clear = 0.0_f32;
    let fits = std::array::from_fn(|chord| {
        let (root, (is_minor, seventh)) = (chord % 12, KINDS[chord / 12]);
        let third = if is_minor { 3 } else { 4 };
        let at = |up: usize| upper[(root + up) % 12] / whole;
        let low = |up: usize| lowest[(root + up) % 12] / deep;
        let notes = at(0) + at(third) + at(7) + seventh.map_or(0.0, at);
        let many: f32 = if seventh.is_some() { 4.0 } else { 3.0 };
        let under = UNDER[0] * low(0) + UNDER[1] * low(7) + UNDER[2] * low(third);
        let is_own = key.is_some_and(|key| is_in(triad(chord), key));
        let own = if is_own { OWN } else { 0.0 };
        let plain = if seventh.is_none() { PLAIN } else { 0.0 };
        let notes = notes / many.sqrt();
        clear = clear.max(notes);
        notes + under + own + plain
    });
    (clear > CLEAR).then_some(fits)
}

/// The chord of each of these parts of a song, one after another, each with whether a bar begins with it.
/// It is the way through all of them that fits best, where every change has its price, so one that fits
/// hardly better for a moment is none. `None` where there are no notes.
pub fn chords(parts: &[(&[Like], bool)], key: Option<Root>) -> Vec<Option<Root>> {
    let best_of = |score: &[f32; CHORDS]| {
        let all = 0..CHORDS;
        let best = all.max_by(|a, b| score[*a].total_cmp(&score[*b]));
        best.unwrap_or(0)
    };
    let mut score = [0.0_f32; CHORDS];
    let mut came = Vec::with_capacity(parts.len());
    for (beats, is_bar) in parts {
        let fit = fits(beats, key);
        let change = if *is_bar { AT_BAR } else { WITHIN };
        let best = best_of(&score);
        let mut from = [best; CHORDS];
        let next = std::array::from_fn(|to| {
            let mut most = score[best] - change;
            // The same with another seventh is no change.
            for other in (to % 12..CHORDS).step_by(12) {
                if triad(other) == triad(to) && score[other] > most {
                    (most, from[to]) = (score[other], other);
                }
            }
            most + fit.map_or(0.0, |fit| fit[to])
        });
        score = next;
        came.push((from, fit.is_some()));
    }
    let mut chord = best_of(&score);
    let mut said = Vec::with_capacity(parts.len());
    for (from, is_heard) in came.iter().rev() {
        said.push(is_heard.then(|| triad(chord)));
        chord = from[chord];
    }
    said.reverse();
    said
}

/// Whether all three notes of a chord are in the key.
fn is_in(chord: Root, key: Root) -> bool {
    // The major key with the same notes.
    let home = if key.minor { key.note + 3 } else { key.note };
    let up = (chord.note + 24 - home) % 12;
    if chord.minor {
        matches!(up, 2 | 4 | 9)
    } else {
        // And a minor key's own fifth, which is major.
        matches!(up, 0 | 5 | 7) || (key.minor && up == 4)
    }
}
