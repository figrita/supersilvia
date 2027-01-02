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
    for (chroma, bass) in heard.chroma.iter().zip(&heard.bass) {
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

/// The chord that `beats` are played over, and how well it fits. `None` where they are hardly any.
pub fn chord(beats: &[Like], key: Option<Root>) -> Option<(Root, f32)> {
    let (mut all, mut bass) = ([0.0_f32; 12], [0.0_f32; 12]);
    for beat in beats {
        for i in 0..12 {
            all[i] += beat.chroma[i];
            bass[i] += beat.bass[i];
        }
    }
    let whole = all.iter().map(|v| v * v).sum::<f32>().sqrt();
    let deep = bass.iter().copied().fold(0.0, f32::max).max(1e-9);
    if whole < 1e-6 {
        return None;
    }
    let fits = |root: Root| {
        let at = |up: u8| all[usize::from((root.note + up) % 12)] / whole;
        let third = if root.minor { 3 } else { 4 };
        let notes = (at(0) + at(third) + at(7)) / 3.0_f32.sqrt();
        let under = bass[usize::from(root.note)] / deep;
        // A chord of the key before one that is not.
        let own = key.map_or(0.0, |key| if is_in(root, key) { 0.03 } else { 0.0 });
        notes + 0.15 * under + own
    };
    let best = Root::all().max_by(|a, b| fits(*a).total_cmp(&fits(*b)))?;
    let fit = fits(best);
    (fit > 0.62).then_some((best, fit))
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
