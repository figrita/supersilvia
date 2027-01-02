// SPDX-License-Identifier: AGPL-3.0-or-later

//! What takes notes and gives notes: harmony, a scale, a mirror, a walk from chord to chord, an
//! arpeggio and a strum. Each is one cable in and one out, so they go one after another in any order.
//!
//! **A held note follows.** What a note is moved by is worked out on every tick and not only as it is
//! struck, so a number that moves, or a chord that walks on, moves the notes that sound, and none of them is
//! struck again.
//!
//! **Nothing hangs**: what comes in is let go of where its cable is taken out ([`Heard`]), and so
//! is all that was made of it.

pub mod arpeggiator;
pub mod chord;
pub mod chordwalk;
pub mod harmonize;
pub mod keysnap;
pub mod mirrornotes;
pub mod strum;

#[cfg(test)]
mod tests;

use super::pitchsnap::KEYS;
use crate::graph::NodeId;
use crate::graph::PortType::ListNumber;
use crate::nodes::action::{Edge, Event};
use crate::nodes::noterow::{GATE, PITCH, VELOCITY};
use crate::nodes::voices::{MOST, Note, Voices};
use crate::nodes::{Choices, Control, InputDef, OptionDef, OptionKind, TickContext, noterow};

/// The notes that come in. What goes out has the key that notes have elsewhere.
pub(super) const INPUT: InputDef = InputDef {
    key: noterow::INPUT,
    ..super::NOTES
};

/// A note that is held.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Held {
    /// The number of its key, or between two where it is bent, as it is now.
    pub number: f64,
    pub velocity: f64,
    /// Which strike it was, counted from the first.
    pub struck: u64,
}

/// What happened to a voice of what comes in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Did {
    Down(Held),
    Up,
}

/// The notes that come into a node.
#[derive(Debug, Default)]
pub(super) struct Heard {
    pub notes: [Option<Held>; MOST],
    strikes: u64,
}

impl Heard {
    /// What came since the last tick: which voice, what, and how many seconds in.
    pub fn hear(&mut self, id: NodeId, ctx: &TickContext<'_>) -> Vec<(usize, Did, f32)> {
        let pitches = ctx.list(id, PITCH);
        let velocities = ctx.list(id, VELOCITY);
        let gates = ctx.list(id, GATE);
        let mut did = Vec::new();
        for event in ctx.edges(id, GATE) {
            // Notes always say whose they are.
            let Some(voice) = event.item.map(usize::from).filter(|i| *i < MOST) else {
                continue;
            };
            if self.notes[voice].take().is_some() {
                did.push((voice, Did::Up, event.at));
            }
            if let (Edge::Down, Some(pitch)) = (event.edge, pitches.get(voice)) {
                self.strikes += 1;
                let held = Held {
                    number: super::notestogates::key(*pitch),
                    velocity: velocities.get(voice).copied().unwrap_or(1.0),
                    struck: self.strikes,
                };
                self.notes[voice] = Some(held);
                did.push((voice, Did::Down(held), event.at));
            }
        }
        for (voice, note) in self.notes.iter_mut().enumerate() {
            // With its cable out nothing is down, and nobody said so.
            if note.is_some() && gates.get(voice).is_none_or(|gate| *gate <= 0.0) {
                *note = None;
                did.push((voice, Did::Up, 0.0));
            }
            if let (Some(note), Some(pitch)) = (note, pitches.get(voice)) {
                note.number = super::notestogates::key(*pitch);
            }
        }
        did
    }
}

/// Give the graph what the voices have, and what happened to them.
pub(super) fn publish<K: Copy + PartialEq>(
    id: NodeId,
    ctx: &mut TickContext<'_>,
    voices: &Voices<K>,
    out: Vec<Event>,
) {
    for event in out {
        ctx.fire_event(id, GATE, event);
    }
    ctx.publish_events(id, GATE, voices.down());
    ctx.publish_list(id, PITCH, voices.notes().map(|note| note.pitch));
    ctx.publish_list(id, VELOCITY, voices.notes().map(|note| note.velocity));
}

/// The notes a node makes of each that comes in, by what came and which of them it is.
#[derive(Default)]
pub(super) struct Made {
    pub heard: Heard,
    voices: Voices<(u8, u8)>,
}

impl Made {
    /// Pass on what `of` makes of each note: which of them, its number and how hard it is.
    pub fn pass(
        &mut self,
        id: NodeId,
        ctx: &mut TickContext<'_>,
        of: impl Fn(Held) -> Vec<(u8, f64, f64)>,
    ) {
        let did = self.heard.hear(id, ctx);
        self.give(id, ctx, did, of);
    }

    /// The same of what was heard already.
    pub fn give(
        &mut self,
        id: NodeId,
        ctx: &mut TickContext<'_>,
        did: Vec<(usize, Did, f32)>,
        of: impl Fn(Held) -> Vec<(u8, f64, f64)>,
    ) {
        let mut out = Vec::new();
        for (voice, did, at) in did {
            let voice = voice as u8;
            match did {
                Did::Down(held) => {
                    for (which, number, velocity) in of(held) {
                        let note = Note::numbered(number, velocity);
                        self.voices.press((voice, which), note, at, &mut out);
                    }
                }
                Did::Up => self.voices.release_where(|(v, _)| v == voice, at, &mut out),
            }
        }
        let now = self.heard.notes.map(|note| note.map(&of));
        let number = |(voice, which): (u8, u8)| {
            let made = now[usize::from(voice)].as_ref()?;
            let its = made.iter().find(|(i, ..)| *i == which);
            its.map(|(_, number, _)| *number)
        };
        self.voices
            .release_where(|key| number(key).is_none(), 0.0, &mut out);
        self.voices.retune(number);
        publish(id, ctx, &self.voices, out);
    }
}

/// The scales there are, as steps over the key in semitones.
const STEPS: [(&str, &[u8]); 20] = [
    ("chromatic", &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]),
    ("major", &[0, 2, 4, 5, 7, 9, 11]),
    ("minor", &[0, 2, 3, 5, 7, 8, 10]),
    ("harmonic", &[0, 2, 3, 5, 7, 8, 11]),
    ("melodic", &[0, 2, 3, 5, 7, 9, 11]),
    ("dorian", &[0, 2, 3, 5, 7, 9, 10]),
    ("phrygian", &[0, 1, 3, 5, 7, 8, 10]),
    ("lydian", &[0, 2, 4, 6, 7, 9, 11]),
    ("mixolydian", &[0, 2, 4, 5, 7, 9, 10]),
    ("locrian", &[0, 1, 3, 5, 6, 8, 10]),
    ("phrygiandominant", &[0, 1, 4, 5, 7, 8, 10]),
    ("doubleharmonic", &[0, 1, 4, 5, 7, 8, 11]),
    ("hungarianminor", &[0, 2, 3, 6, 7, 8, 11]),
    ("pentatonic", &[0, 2, 4, 7, 9]),
    ("minorpentatonic", &[0, 3, 5, 7, 10]),
    ("blues", &[0, 3, 5, 6, 7, 10]),
    ("hirajoshi", &[0, 2, 3, 7, 8]),
    ("insen", &[0, 1, 5, 7, 10]),
    ("wholetone", &[0, 2, 4, 6, 8, 10]),
    ("diminished", &[0, 2, 3, 5, 6, 8, 9, 11]),
];

const SCALES: Choices = &[
    ("chromatic", "Chromatic"),
    ("major", "Major"),
    ("minor", "Minor"),
    ("harmonic", "Harmonic Minor"),
    ("melodic", "Melodic Minor"),
    ("dorian", "Dorian"),
    ("phrygian", "Phrygian"),
    ("lydian", "Lydian"),
    ("mixolydian", "Mixolydian"),
    ("locrian", "Locrian"),
    ("phrygiandominant", "Phrygian Dominant"),
    ("doubleharmonic", "Double Harmonic"),
    ("hungarianminor", "Hungarian Minor"),
    ("pentatonic", "Pentatonic"),
    ("minorpentatonic", "Minor Pentatonic"),
    ("blues", "Blues"),
    ("hirajoshi", "Hirajoshi"),
    ("insen", "In Sen"),
    ("wholetone", "Whole Tone"),
    ("diminished", "Diminished"),
];

pub(super) const KEY: OptionDef = OptionDef {
    key: "key",
    label: "Key",
    default: "c",
    choices: KEYS,
    kind: OptionKind::Runtime,
    ..OptionDef::EMPTY
};

pub(super) const SCALE: OptionDef = OptionDef {
    key: "scale",
    label: "Scale",
    default: "major",
    choices: SCALES,
    kind: OptionKind::Runtime,
    ..OptionDef::EMPTY
};

/// The notes of a chord, in place of the key's and scale's: [`Scale::of`].
pub(super) const CHORD: InputDef = InputDef {
    key: "chord",
    label: "Chord",
    ty: ListNumber,
    control: Control::None,
};

/// How many semitones the key a node is set to is over C.
pub(super) fn key(id: NodeId, ctx: &TickContext<'_>) -> f64 {
    let is = ctx.option(id, KEY.key);
    let place = KEYS.iter().position(|(key, _)| *key == is);
    place.unwrap_or(0) as f64
}

/// The notes of a scale in a key, 60 being middle C.
#[derive(Debug, Clone)]
pub(super) struct Scale {
    key: f64,
    steps: std::borrow::Cow<'static, [u8]>,
    /// It is the notes of a chord, which are cabled in.
    pub is_chord: bool,
}

impl Scale {
    /// The notes at [`CHORD`], in every octave, or those of the key and scale a node is set to where there
    /// are none.
    pub fn of(id: NodeId, ctx: &TickContext<'_>) -> Self {
        if ctx.is_cabled(id, CHORD.key)
            && let Some(chord) = Self::chord(&ctx.list(id, CHORD.key))
        {
            return chord;
        }
        Self::named(key(id, ctx), ctx.option(id, SCALE.key))
    }

    /// The one these pitches are of, in Hz.
    fn chord(pitches: &[f64]) -> Option<Self> {
        let heard = pitches.iter().filter(|hz| hz.is_finite() && **hz > 0.0);
        let class = |hz: &f64| super::notestogates::key(*hz).round().rem_euclid(12.0) as u8;
        let mut steps: Vec<u8> = heard.map(class).collect();
        steps.sort_unstable();
        steps.dedup();
        (!steps.is_empty()).then(|| Self {
            key: 0.0,
            steps: steps.into(),
            is_chord: true,
        })
    }

    fn named(key: f64, name: &str) -> Self {
        let steps = STEPS.iter().find(|(is, _)| *is == name);
        Self {
            key,
            steps: steps.unwrap_or(&STEPS[0]).1.into(),
            is_chord: false,
        }
    }

    /// The note at a place in the scale, counted from the key at the very bottom.
    fn at(&self, place: i64) -> f64 {
        let many = self.steps.len() as i64;
        let step = self.steps[place.rem_euclid(many) as usize];
        self.key + 12.0 * place.div_euclid(many) as f64 + f64::from(step)
    }

    /// The place of the nearest note, the lower of two that are as near.
    fn place(&self, number: f64) -> i64 {
        let octave = ((number - self.key) / 12.0).floor() as i64;
        let from = octave * self.steps.len() as i64;
        let near = from..=from + self.steps.len() as i64;
        let far = |place: &i64| (self.at(*place) - number).abs();
        near.min_by(|a, b| far(a).total_cmp(&far(b)))
            .unwrap_or(from)
    }

    pub fn nearest(&self, number: f64) -> f64 {
        self.at(self.place(number))
    }

    pub fn has(&self, number: f64) -> bool {
        (self.nearest(number) - number).abs() < 0.5
    }

    /// The so-manieth note of it over a note, or under it, whether that is of it or not.
    pub fn beside(&self, number: f64, by: i64) -> f64 {
        let place = self.place(number);
        let near = self.at(place);
        // One that is beside the note already is the first.
        let first = match by.signum() {
            1 => i64::from(near > number + 1e-6),
            -1 => -i64::from(near < number - 1e-6),
            _ => return number,
        };
        self.at(place + by - first)
    }

    /// So many steps of the scale from a note. One that is not of the scale stays as far off it.
    pub fn step(&self, number: f64, by: i64) -> f64 {
        let place = self.place(number);
        self.at(place + by) + (number - self.at(place))
    }
}
