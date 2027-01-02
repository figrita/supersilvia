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

/// A key.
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

/// The kinds of chord that are told apart. Fm7 has all of G# major in it, and Cmaj7 all of E minor, so whoever
/// knows triads alone hears the wrong one. A sixth is none of them: C6 has the notes of Am7.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Major,
    Minor,
    Seventh,
    MajorSeventh,
    MinorSeventh,
    Sus4,
    Sus2,
    Fifth,
    Diminished,
    HalfDiminished,
}

impl Kind {
    const ALL: [Self; 10] = [
        Self::Major,
        Self::Minor,
        Self::Seventh,
        Self::MajorSeventh,
        Self::MinorSeventh,
        Self::Sus4,
        Self::Sus2,
        Self::Fifth,
        Self::Diminished,
        Self::HalfDiminished,
    ];

    /// What is written after the root.
    fn name(self) -> &'static str {
        match self {
            Self::Major => "",
            Self::Minor => "m",
            Self::Seventh => "7",
            Self::MajorSeventh => "maj7",
            Self::MinorSeventh => "m7",
            Self::Sus4 => "sus4",
            Self::Sus2 => "sus2",
            Self::Fifth => "5",
            Self::Diminished => "dim",
            Self::HalfDiminished => "m7b5",
        }
    }

    /// Semitones over the root, in order.
    const fn over(self) -> &'static [usize] {
        match self {
            Self::Major => &[0, 4, 7],
            Self::Minor => &[0, 3, 7],
            Self::Seventh => &[0, 4, 7, 10],
            Self::MajorSeventh => &[0, 4, 7, 11],
            Self::MinorSeventh => &[0, 3, 7, 10],
            Self::Sus4 => &[0, 5, 7],
            Self::Sus2 => &[0, 2, 7],
            Self::Fifth => &[0, 7],
            Self::Diminished => &[0, 3, 6],
            Self::HalfDiminished => &[0, 3, 6, 10],
        }
    }

    /// Whether it is built on a minor triad, or on a major one. `None` for what is neither.
    pub fn third(self) -> Option<bool> {
        match self {
            Self::Major | Self::Seventh | Self::MajorSeventh => Some(false),
            Self::Minor | Self::MinorSeventh => Some(true),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    pub root: u8,
    pub kind: Kind,
}

impl Chord {
    /// As it is written, `Am7`.
    pub fn name(self) -> String {
        format!("{}{}", NAMES[usize::from(self.root)], self.kind.name())
    }
}

/// How much the bass says, against the notes over it: its root, its fifth and its third.
const UNDER: [f32; 3] = [0.2, 0.15, 0.12];
/// How well the notes of the best have to fit for there to be one: what is struck and has no pitch fits all of
/// them, about 0.58.
const CLEAR: f32 = 0.66;
/// What a beat without one is worth.
const NONE: f32 = 0.8;
/// And a beat that is next to silent, beside what is played: one chord lasts over a short rest and not a long one.
const REST: f32 = 0.7;
const SILENT: f32 = 0.05;
/// For a chord of the key before one that is not, and for a triad before what has the same notes and more.
const OWN: f32 = 0.02;
const PLAIN: f32 = 0.06;
/// Two notes are in many chords, and what is suspended or diminished is seldom played.
const BARE: f32 = 0.02;
const RARE: f32 = -0.06;
/// What another chord costs where a bar begins, and on any other beat, and what the same one costs when it is
/// looked at anew.
const AT_BAR: f32 = 0.05;
const WITHIN: f32 = 0.1;
const AGAIN: f32 = 0.01;
/// The most beats that are looked at as one.
const LONGEST: usize = 4;
/// How loud a seventh is, against the notes of its triad, for it to be said. What rings over the third of a major
/// triad is its major seventh, so that has to be nearly as loud as they are.
const FLAT: f32 = 0.7;
const SHARP: f32 = 0.9;
const MINORS: f32 = 0.8;

const CHORDS: usize = Kind::ALL.len() * 12;

fn chord_of(at: usize) -> Chord {
    Chord {
        root: (at % 12) as u8,
        kind: Kind::ALL[at / 12],
    }
}

fn size(of: &Chroma) -> f32 {
    of.iter().map(|v| v * v).sum::<f32>().sqrt()
}

/// How well each chord fits what is played in some beats: not at all where that is no chord.
fn fits(upper: &Chroma, lowest: &Chroma, favors: &[f32; CHORDS]) -> [f32; CHORDS] {
    let (whole, deep) = (size(upper), size(lowest).max(1e-9));
    if whole < 1e-6 {
        return [0.0; CHORDS];
    }
    let mut clear = 0.0_f32;
    let fits = std::array::from_fn(|chord| {
        let (root, over) = (chord % 12, Kind::ALL[chord / 12].over());
        let low = |up: usize| lowest[(root + up) % 12] / deep;
        let notes = over.iter().map(|up| upper[(root + up) % 12]).sum::<f32>();
        let notes = notes / whole / (over.len() as f32).sqrt();
        clear = clear.max(notes);
        let under = match over {
            [_, third, fifth, ..] => UNDER[1] * low(*fifth) + UNDER[2] * low(*third),
            _ => UNDER[1] * low(7),
        };
        notes + UNDER[0] * low(0) + under + favors[chord]
    });
    if clear > CLEAR { fits } else { [0.0; CHORDS] }
}

/// What speaks for each chord before anything is heard.
fn favors(key: Option<Root>) -> [f32; CHORDS] {
    std::array::from_fn(|at| {
        let Chord { root, kind } = chord_of(at);
        let triad = kind.third().map(|minor| Root { note: root, minor });
        let is_own = triad.zip(key).is_some_and(|(triad, key)| is_in(triad, key));
        let own = if is_own { OWN } else { 0.0 };
        own + match kind {
            Kind::Major | Kind::Minor => PLAIN,
            Kind::Seventh | Kind::MajorSeventh | Kind::MinorSeventh => 0.0,
            Kind::Fifth => BARE,
            _ => RARE,
        }
    })
}

/// The chords of a song, each from which beat to which. `places` are those of the beats in their bars.
///
/// It is the way through all of it that fits best: each few beats are looked at as one, every change has its
/// price, so one that fits hardly better for a moment is none, and it may be on any beat. The
/// price is less where a bar begins, and no more than that, since the bars are often in the wrong place.
pub fn chords(likes: &[Like], places: &[usize], key: Option<Root>) -> Vec<(usize, usize, Chord)> {
    let favors = favors(key);
    // The best way to each beat that ends with each chord, and with none, which is the last of them; and the beat and
    // the chord it came from.
    let mut best = vec![[0.0_f32; CHORDS + 1]; likes.len() + 1];
    let mut came = vec![[(0, CHORDS); CHORDS + 1]; likes.len() + 1];
    let top = |of: &[f32; CHORDS + 1]| {
        let all = 0..=CHORDS;
        all.max_by(|a, b| of[*a].total_cmp(&of[*b]))
            .unwrap_or(CHORDS)
    };
    let sizes: Vec<f32> = likes.iter().map(|like| size(&like.upper)).collect();
    for to in 1..=likes.len() {
        let mut here = [f32::MIN; CHORDS + 1];
        let (mut upper, mut lowest) = ([0.0; 12], [0.0; 12]);
        for from in (to.saturating_sub(LONGEST)..to).rev() {
            add(&mut upper, &likes[from].upper);
            add(&mut lowest, &likes[from].lowest);
            let fits = fits(&upper, &lowest, &favors);
            let most = sizes[from..to].iter().copied().fold(0.0, f32::max);
            let rests = sizes[from..to].iter().filter(|v| **v < SILENT * most);
            let (long, rests) = ((to - from) as f32, rests.count() as f32);
            let change = if places[from] == 0 { AT_BAR } else { WITHIN };
            let (before, first) = (&best[from], top(&best[from]));
            for (chord, score) in here.iter_mut().enumerate() {
                let fit = match fits.get(chord) {
                    Some(fit) => fit * (long - rests) + REST * rests,
                    None => NONE * long,
                };
                let (mut way, mut by) = (before[first] - change, first);
                let same = (chord % 12..CHORDS).step_by(12);
                let same = same.filter(|other| chord < CHORDS && is_same(chord, *other));
                for other in same.chain((chord == CHORDS).then_some(CHORDS)) {
                    if before[other] - AGAIN > way {
                        (way, by) = (before[other] - AGAIN, other);
                    }
                }
                way += fit;
                if way > *score {
                    (*score, came[to][chord]) = (way, (from, by));
                }
            }
        }
        best[to] = here;
    }
    let mut found: Vec<(usize, usize, usize)> = Vec::new();
    let (mut to, mut chord) = (likes.len(), top(&best[likes.len()]));
    while to > 0 {
        let (from, before) = came[to][chord];
        match found.last_mut() {
            _ if chord == CHORDS => {}
            Some((start, _, next)) if *start == to && is_same(*next, chord) => *start = from,
            _ => found.push((from, to, chord)),
        }
        (to, chord) = (from, before);
    }
    let found = found.into_iter().rev();
    found
        .map(|(from, to, chord)| (from, to, said(&likes[from..to], chord_of(chord))))
        .collect()
}

/// Whether two are the same but for a seventh.
fn is_same(a: usize, b: usize) -> bool {
    if a % 12 != b % 12 {
        return false;
    }
    let (a, b) = (Kind::ALL[a / 12], Kind::ALL[b / 12]);
    let dim = |kind| matches!(kind, Kind::Diminished | Kind::HalfDiminished);
    a == b || a.third().is_some() && a.third() == b.third() || dim(a) && dim(b)
}

/// A chord with the seventh that is heard over all of it, or none.
fn said(likes: &[Like], chord: Chord) -> Chord {
    let Some(is_minor) = chord.kind.third() else {
        return chord;
    };
    let mut upper = [0.0; 12];
    for like in likes {
        add(&mut upper, &like.upper);
    }
    let at = |up: usize| upper[(usize::from(chord.root) + up) % 12];
    let triad = (at(0) + at(if is_minor { 3 } else { 4 }) + at(7)) / 3.0;
    let flat = at(10) / triad.max(1e-9) / if is_minor { MINORS } else { FLAT };
    let sharp = at(11) / triad.max(1e-9) / SHARP;
    let kind = match is_minor {
        true if flat > 1.0 => Kind::MinorSeventh,
        true => Kind::Minor,
        false if flat.max(sharp) <= 1.0 => Kind::Major,
        false if flat > sharp => Kind::Seventh,
        false => Kind::MajorSeventh,
    };
    Chord { kind, ..chord }
}

fn add(sum: &mut Chroma, of: &Chroma) {
    for (sum, v) in sum.iter_mut().zip(of) {
        *sum += v;
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Beats that a bass and a hand play one chord over, a note as loud as another.
    fn played(chord: Chord, beats: usize) -> Vec<Like> {
        let mut like = Like::default();
        for up in chord.kind.over() {
            like.upper[(usize::from(chord.root) + up) % 12] = 1.0;
        }
        like.lowest[usize::from(chord.root)] = 1.0;
        vec![like; beats]
    }

    /// On the last beat of a bar and over a bar line, where the bars are as good as guessed.
    #[test]
    fn a_chord_may_change_on_any_beat() {
        use Kind::*;
        let song = [
            (0, Major, 3),
            (10, Major, 1),
            (9, MinorSeventh, 6),
            (2, Major, 3),
            (5, MajorSeventh, 7),
            (6, Fifth, 2),
            (11, HalfDiminished, 3),
        ];
        for late in 0..4 {
            let (mut likes, mut wants) = (Vec::new(), Vec::new());
            for (root, kind, beats) in song {
                let chord = Chord { root, kind };
                wants.push((likes.len(), likes.len() + beats, chord));
                likes.extend(played(chord, beats));
            }
            let places: Vec<usize> = (late..late + likes.len()).map(|i| i % 4).collect();
            let found = chords(&likes, &places, None);
            assert_eq!(found[..2], wants[..2], "{late}");
            // Where two have a note in common, the edge is a beat off at most.
            assert_eq!(found.len(), wants.len(), "{late}");
            for (is, want) in found.iter().zip(&wants) {
                assert_eq!(is.2, want.2, "{late}");
                assert!(is.0.abs_diff(want.0) <= 1, "{late}: {is:?}");
            }
        }
    }

    #[test]
    fn what_has_no_chord_is_between_two() {
        let am = Chord {
            root: 9,
            kind: Kind::Minor,
        };
        let mut drum = Like::default();
        (drum.upper, drum.lowest) = ([1.0; 12], [1.0; 12]);
        for none in [drum, Like::default()] {
            let likes = [played(am, 4), vec![none; 8], played(am, 4)].concat();
            let places: Vec<usize> = (0..16).map(|i| i % 4).collect();
            // One may take in the beat beside it.
            let found = chords(&likes, &places, None);
            assert!(
                matches!(found[..], [(0, 4..=5, a), (11..=12, 16, b)] if a == am && b == am),
                "{found:?}"
            );
        }
    }

    #[test]
    fn every_name_is_told_from_the_others() {
        let mut names: Vec<String> = (0..CHORDS).map(|at| chord_of(at).name()).collect();
        assert!(names.contains(&"F#m7b5".to_owned()));
        names.sort();
        names.dedup();
        assert_eq!(names.len(), CHORDS);
    }
}
