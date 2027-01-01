// SPDX-License-Identifier: AGPL-3.0-or-later

//! Chord Walk: a chord that goes on to its neighbors, one note at a time.
//!
//! A major or minor triad has three neighbors that share two of its notes, and going to one moves
//! the third by a semitone or two: Riemann's *parallel*, *relative* and *leading tone*. All 24 triads are joined
//! that way, so any two are a few steps apart. What was walked is kept as a [`Path`] and not as a chord, so
//! the next chord that is played has gone as far.
//!
//! What is not a triad goes through as it came.

use super::{Heard, INPUT, Made};
use crate::graph::NodeId;
use crate::graph::PortType::Action;
use crate::nodes::action::{Edge, Gate};
use crate::nodes::sound::pitchsnap::KEYS;
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, Family, InputDef, NodeDef, Region, TickContext, noterow,
};

const PARALLEL: &str = "parallel";
const RELATIVE: &str = "relative";
const LEADING: &str = "leading";
const HOME: &str = "home";
const PRESSED: [&str; 4] = [PARALLEL, RELATIVE, LEADING, HOME];

const fn press(key: &'static str, label: &'static str) -> InputDef {
    InputDef {
        key,
        label,
        ty: Action,
        control: Control::Press,
    }
}

pub static DEF: NodeDef = NodeDef {
    slug: "chordwalk",
    category: Category::Sound,
    family: Some(Family::Notes),
    icon: "🐾",
    label: "Chord Walk",
    tooltip: "Walks a chord to the ones next to it. Hold a major or minor triad and press: one note \
              moves and the other two stay. From C major, Parallel is C minor, Relative is A minor and \
              Leading is E minor, and each press again goes back. Press them in turn for the \
              chords of film scores, or cable a sequencer in. Home is the chord you hold.",
    inputs: &[
        INPUT,
        press(PARALLEL, "Parallel"),
        press(RELATIVE, "Relative"),
        press(LEADING, "Leading"),
        press(HOME, "Home"),
    ],
    outputs: noterow::OUTPUTS,
    regions: &[Region::Status],
    cpu: Some(CpuDef {
        create: || Box::new(ChordWalk::default()),
        integrates: false,
        live: false,
    }),
    ..NodeDef::EMPTY
};

/// A triad: how far its root is over C, and whether it is minor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Triad {
    pub root: i64,
    pub is_minor: bool,
}

impl Triad {
    /// Which of its notes one is, the root, the third or the fifth.
    fn part(self, number: f64) -> Option<usize> {
        let over = (number.round() as i64 - self.root).rem_euclid(12);
        let third = if self.is_minor { 3 } else { 4 };
        [0, third, 7].iter().position(|part| *part == over)
    }

    /// The one these notes are, in any octaves.
    pub fn of(numbers: &[f64]) -> Option<Self> {
        let all = (0..12).flat_map(|root| [false, true].map(|is_minor| Self { root, is_minor }));
        all.into_iter().find(|triad| {
            let mut has = [false; 3];
            for number in numbers {
                let Some(part) = triad.part(*number) else {
                    return false;
                };
                has[part] = true;
            }
            has == [true; 3]
        })
    }
}

/// Where a walk has come to from a major chord, or from a minor one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Path {
    is_minor: bool,
    /// Which note of the first chord is the root now, which the third and which the fifth.
    parts: [usize; 3],
    /// How far each note of the first chord has gone.
    moved: [i64; 3],
}

impl Path {
    pub const fn from(is_minor: bool) -> Self {
        Self {
            is_minor,
            parts: [0, 1, 2],
            moved: [0; 3],
        }
    }

    pub fn go(&mut self, way: &str) {
        let [root, third, fifth] = self.parts;
        let (note, by, parts) = match (way, self.is_minor) {
            (PARALLEL, false) => (third, -1, self.parts),
            (PARALLEL, true) => (third, 1, self.parts),
            (RELATIVE, false) => (fifth, 2, [fifth, root, third]),
            (RELATIVE, true) => (root, -2, [third, fifth, root]),
            (LEADING, false) => (root, -1, [third, fifth, root]),
            (LEADING, true) => (fifth, 1, [fifth, root, third]),
            _ => return *self = Self::from(self.is_minor),
        };
        self.moved[note] += by;
        (self.parts, self.is_minor) = (parts, !self.is_minor);
        // A long walk one way stays where it began, by turning the chord over: the note that has gone
        // the furthest comes back an octave.
        let sum: i64 = self.moved.iter().sum();
        let furthest = |up: i64| {
            let far = |i: &usize| self.moved[*i] * up;
            (0..3).max_by_key(far).unwrap_or(0)
        };
        if sum > 18 {
            self.moved[furthest(1)] -= 12;
        } else if sum < -18 {
            self.moved[furthest(-1)] += 12;
        }
    }

    /// Where the note of a chord has gone to.
    pub fn moves(&self, chord: Triad, number: f64) -> f64 {
        let by = chord.part(number).map_or(0, |part| self.moved[part]);
        number + by as f64
    }

    pub fn chord(&self, from: Triad) -> Triad {
        let part = self.parts[0];
        let third = if from.is_minor { 3 } else { 4 };
        let root = from.root + [0, third, 7][part] + self.moved[part];
        Triad {
            root: root.rem_euclid(12),
            is_minor: self.is_minor,
        }
    }
}

struct ChordWalk {
    made: Made,
    /// From a major chord and from a minor one.
    paths: [Path; 2],
    buttons: [Gate; 4],
    /// What it plays now.
    chord: Option<Triad>,
}

impl Default for ChordWalk {
    fn default() -> Self {
        Self {
            made: Made::default(),
            paths: [Path::from(false), Path::from(true)],
            buttons: [Gate::default(); 4],
            chord: None,
        }
    }
}

fn triad(heard: &Heard) -> Option<Triad> {
    let held: Vec<f64> = heard.notes.iter().flatten().map(|n| n.number).collect();
    Triad::of(&held)
}

impl CpuNode for ChordWalk {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let mut ways = Vec::new();
        for (key, button) in PRESSED.into_iter().zip(&mut self.buttons) {
            if button.set(ctx.pressed(id, key)) == Some(Edge::Down) {
                ways.push((key, 0.0));
            }
            let edges = ctx.edges(id, key).into_iter().filter(|e| e.is_down());
            ways.extend(edges.map(|event| (key, event.at)));
        }
        ways.sort_by(|a, b| a.1.total_cmp(&b.1));
        for (way, _) in ways {
            if way == HOME {
                self.paths = [Path::from(false), Path::from(true)];
            } else {
                self.paths.iter_mut().for_each(|path| path.go(way));
            }
        }
        let did = self.made.heard.hear(id, ctx);
        let chord = triad(&self.made.heard);
        let path = chord.map(|chord| (chord, self.paths[usize::from(chord.is_minor)]));
        self.chord = path.map(|(chord, path)| path.chord(chord));
        self.made.give(id, ctx, did, |held| {
            let moved = path.map(|(chord, path)| path.moves(chord, held.number));
            vec![(0, moved.unwrap_or(held.number), held.velocity)]
        });
    }

    fn status(&self) -> Option<String> {
        let Some(chord) = self.chord else {
            return Some("Hold a triad".to_string());
        };
        let name = KEYS[chord.root as usize].1;
        let kind = if chord.is_minor { "minor" } else { "major" };
        Some(format!("{name} {kind}"))
    }
}
