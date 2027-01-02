// SPDX-License-Identifier: AGPL-3.0-or-later

//! Chord: the notes of a chord that is written down, as `Am7` or `F/A`.
//!
//! The words come from anywhere words do: a box, a list, or the names on a row of a timeline's events. Out of them
//! come notes for a synth, the same as a list of pitches for what is played in them, and the lowest for a
//! bass.

use super::publish;
use crate::graph::NodeId;
use crate::graph::PortType::{Action, ListNumber, Text, UniformNumber};
use crate::nodes::action::{Edge, Event};
use crate::nodes::voices::{Note, Voices};
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, Family, InputDef, NodeDef, OptionDef, OptionKind,
    OutputDef, OutputKind, Region, TickContext, ValueDef, ValueKind, noterow,
};

const NAME: &str = "name";
const PLAY: &str = "play";
const OCTAVE: &str = "octave";
const VELOCITY: &str = "hard";
const VOICING: &str = "voicing";
const BASS: &str = "bass";
const PITCHES: &str = "pitches";
const LOW: &str = "low";

pub static DEF: NodeDef = NodeDef {
    slug: "chord",
    category: Category::Sound,
    family: Some(Family::Notes),
    icon: "🍨",
    label: "Chord",
    tooltip: "Plays a chord by its name: C, Am7, F#m7b5, Gsus4, Bb9 or D/F#. Type it, or cable in the \
              Name of a timeline's event row, and the row is your chord chart. Cable its Press into \
              Play and each chord sounds for as long as its event. With nothing in Play it sounds \
              until the name changes. Notes go into a synth, and Bass, a pitch in Hz, into a bass. \
              Pitches go into Chord on Key Snap or Harmonize, and what you play there follows the \
              chords.",
    inputs: &[
        InputDef {
            key: NAME,
            label: "Name",
            ty: Text,
            control: Control::None,
        },
        InputDef {
            key: PLAY,
            label: "Play",
            ty: Action,
            control: Control::None,
        },
        InputDef {
            key: OCTAVE,
            label: "Octave",
            ty: UniformNumber,
            control: Control::num(4.0, 0.0, 8.0, 1.0, ""),
        },
        InputDef {
            key: VELOCITY,
            label: "Velocity",
            ty: UniformNumber,
            control: Control::num(0.8, 0.0, 1.0, 0.01, ""),
        },
    ],
    options: &[
        OptionDef {
            key: VOICING,
            label: "Voicing",
            default: "near",
            choices: &[("near", "Near"), ("root", "Root First"), ("open", "Open")],
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: BASS,
            label: "Bass Note",
            default: "written",
            choices: &[
                ("written", "As Written"),
                ("always", "Always"),
                ("never", "Never"),
            ],
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
    ],
    outputs: &[
        noterow::OUTPUT,
        OutputDef {
            key: PITCHES,
            label: "Pitches",
            ty: ListNumber,
            kind: OutputKind::List,
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: LOW,
            label: "Bass",
            ty: UniformNumber,
            kind: OutputKind::Uniform,
            ..OutputDef::EMPTY
        },
    ],
    values: &[ValueDef {
        key: NAME,
        label: "",
        kind: ValueKind::Text {
            rows: 1,
            placeholder: "Am7",
            default: "",
        },
    }],
    regions: &[Region::Status],
    cpu: Some(CpuDef {
        create: || Box::new(Player::default()),
        integrates: false,
        live: false,
    }),
    ..NodeDef::EMPTY
};

/// A chord as it is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Chord {
    /// Semitones over C, 0 to 11.
    root: u8,
    /// Semitones over the root, in order. A ninth is 14.
    over: Vec<u8>,
    /// What is under it, where that is written: semitones over C.
    bass: Option<u8>,
}

/// A note's name at the start of some words, as semitones over C, and what is left of them.
fn note(words: &str) -> Option<(u8, &str)> {
    let mut left = words.chars();
    let at = match left.next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest = left.as_str();
    for (signs, by) in [(['#', '♯'], 1), (['b', '♭'], 11)] {
        if let Some(rest) = rest.strip_prefix(signs) {
            return Some(((at + by) % 12, rest));
        }
    }
    Some((at, rest))
}

impl Chord {
    /// The one that is written, or none where these are not a chord's name.
    pub fn read(words: &str) -> Option<Self> {
        let plain = |c: &char| !c.is_whitespace() && !matches!(c, '(' | ')' | ',');
        let words: String = words.chars().filter(plain).collect();
        let (root, mut left) = note(&words)?;
        // A slash before a note is its bass. That of 6/9 is not.
        let mut bass = None;
        if let Some((before, after)) = left.rsplit_once('/')
            && let Some((under, "")) = note(after)
        {
            (left, bass) = (before, Some(under));
        }
        let over = kind(left)?;
        Some(Self { root, over, bass })
    }

    /// Its notes as key numbers, the lowest first, 60 being middle C and the C of octave 4.
    pub fn voiced(&self, octave: f64, voicing: &str, bass: &str) -> Vec<f64> {
        let c = 12.0 * (octave + 1.0);
        let root = c + f64::from(self.root);
        let mut all: Vec<f64> = self.over.iter().map(|o| root + f64::from(*o)).collect();
        match voicing {
            // All in the octave from G to G about the C, so that each chord is beside the last
            // whichever they are.
            "near" => {
                for number in &mut all {
                    *number = c - 5.0 + (*number - (c - 5.0)).rem_euclid(12.0);
                }
            }
            // The second from the top an octave down.
            "open" if all.len() > 2 => {
                let second = all.len() - 2;
                all[second] -= 12.0;
            }
            _ => {}
        }
        let under = match bass {
            "never" => None,
            "always" => Some(self.bass.unwrap_or(self.root)),
            _ => self.bass,
        };
        all.sort_by(f64::total_cmp);
        if let Some(under) = under {
            let lowest = all.first().copied().unwrap_or(c);
            let mut under = c - 12.0 + f64::from(under);
            while under >= lowest {
                under -= 12.0;
            }
            all.insert(0, under);
        }
        all.dedup();
        all
    }

    fn bass_class(&self) -> u8 {
        self.bass.unwrap_or(self.root)
    }
}

/// The notes of a kind of chord over its root, from what is written after that.
fn kind(words: &str) -> Option<Vec<u8>> {
    // The third, the fifth and the seventh, and what is over them.
    let (mut third, mut fifth, mut seventh) = (Some(4), Some(7), None);
    let mut more: Vec<u8> = Vec::new();
    let mut left = words;
    let take = |left: &mut &str, names: &[&str]| {
        let found = names.iter().find_map(|name| left.strip_prefix(name));
        found.map(|rest| *left = rest).is_some()
    };
    // What the seventh is where there is one.
    let mut flat = 10;
    if take(&mut left, &["major", "maj", "Maj", "ma", "M", "Δ", "△"]) {
        flat = 11;
        // The sign alone is a major seventh.
        if left.is_empty() && !words.starts_with(['m', 'M']) {
            seventh = Some(11);
        }
    } else if take(&mut left, &["minor", "min", "mi", "m", "-"]) {
        third = Some(3);
        if take(&mut left, &["maj", "Maj", "M", "Δ"]) {
            flat = 11;
        }
    } else if take(&mut left, &["dim", "°", "o"]) {
        (third, fifth, flat) = (Some(3), Some(6), 9);
    } else if take(&mut left, &["ø"]) {
        (third, fifth, seventh) = (Some(3), Some(6), Some(10));
        take(&mut left, &["7"]);
    } else if take(&mut left, &["aug", "+"]) {
        fifth = Some(8);
    }
    if take(&mut left, &["13"]) {
        seventh = Some(flat);
        more.extend([14, 21]);
    } else if take(&mut left, &["11"]) {
        seventh = Some(flat);
        more.extend([14, 17]);
    } else if take(&mut left, &["6/9", "69"]) {
        more.extend([9, 14]);
    } else if take(&mut left, &["9"]) {
        seventh = Some(flat);
        more.push(14);
    } else if take(&mut left, &["7"]) {
        seventh = Some(flat);
    } else if take(&mut left, &["6"]) {
        more.push(9);
    } else if take(&mut left, &["5"]) {
        third = None;
    }
    while !left.is_empty() {
        let was = left;
        if take(&mut left, &["sus2"]) {
            third = Some(2);
        } else if take(&mut left, &["sus4", "sus"]) {
            third = Some(5);
        } else if take(&mut left, &["maj7", "M7"]) {
            seventh = Some(11);
        } else if take(&mut left, &["add9", "add2"]) {
            more.push(14);
        } else if take(&mut left, &["add11", "add4"]) {
            more.push(17);
        } else if take(&mut left, &["add13", "add6"]) {
            more.push(21);
        } else if take(&mut left, &["no3"]) {
            third = None;
        } else if take(&mut left, &["no5"]) {
            fifth = None;
        } else if take(&mut left, &["b5", "♭5", "-5"]) {
            fifth = Some(6);
        } else if take(&mut left, &["#5", "♯5", "+5"]) {
            fifth = Some(8);
        } else if take(&mut left, &["b9", "♭9"]) {
            more.retain(|o| *o != 14);
            more.push(13);
        } else if take(&mut left, &["#9", "♯9"]) {
            more.retain(|o| *o != 14);
            more.push(15);
        } else if take(&mut left, &["#11", "♯11"]) {
            more.retain(|o| *o != 17);
            more.push(18);
        } else if take(&mut left, &["b13", "♭13"]) {
            more.retain(|o| *o != 21);
            more.push(20);
        }
        if left == was {
            return None;
        }
    }
    let mut over: Vec<u8> = [Some(0), third, fifth, seventh]
        .into_iter()
        .flatten()
        .collect();
    over.extend(more);
    over.sort_unstable();
    over.dedup();
    Some(over)
}

#[derive(Default)]
struct Player {
    voices: Voices<(u64, u8)>,
    /// The name as it was last read, and the chord it is.
    words: String,
    chord: Option<Chord>,
    /// What is held down, and which strike it was.
    holds: bool,
    strikes: u64,
    /// How many notes the last strike had.
    many: usize,
    was_cabled: bool,
}

impl Player {
    fn strike(&mut self, numbers: &[f64], velocity: f64, at: f32, out: &mut Vec<Event>) {
        self.voices.release_where(|_| true, at, out);
        self.strikes += 1;
        self.many = numbers.len();
        for (which, number) in (0..).zip(numbers) {
            let note = Note::numbered(*number, velocity);
            self.voices.press((self.strikes, which), note, at, out);
        }
    }
}

impl CpuNode for Player {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let words = ctx.text(id, NAME);
        let is_new = words != self.words;
        if is_new {
            self.words = words.to_owned();
            self.chord = Chord::read(words);
        }
        let octave = ctx.input(id, OCTAVE).round();
        let velocity = ctx.input(id, VELOCITY).clamp(0.0, 1.0);
        let (voicing, bass) = (ctx.option(id, VOICING), ctx.option(id, BASS));
        let chord = self.chord.as_ref();
        let numbers = chord.map_or_else(Vec::new, |c| c.voiced(octave, voicing, bass));

        let mut out = Vec::new();
        let is_cabled = ctx.is_cabled(id, PLAY);
        if is_cabled != self.was_cabled {
            (self.was_cabled, self.holds) = (is_cabled, false);
            self.voices.release_where(|_| true, 0.0, &mut out);
        }
        let edges = ctx.edges(id, PLAY);
        // Another name under a held one is the next chord, and so is a note more or less.
        let is_next = is_new || self.many != numbers.len();
        if is_cabled && self.holds && is_next && edges.is_empty() {
            self.strike(&numbers, velocity, 0.0, &mut out);
        } else if !is_cabled && (is_next || !self.holds) {
            self.holds = true;
            self.strike(&numbers, velocity, 0.0, &mut out);
        }
        for event in edges {
            self.holds = event.edge == Edge::Down;
            if self.holds {
                self.strike(&numbers, velocity, event.at, &mut out);
            } else {
                self.voices.release_where(|_| true, event.at, &mut out);
            }
        }
        // Another voicing of what sounds is gone to without a strike.
        let now = self.strikes;
        self.voices.retune(|(strike, which)| {
            let its = numbers.get(usize::from(which)).copied();
            its.filter(|_| strike == now)
        });
        publish(id, ctx, &self.voices, out);
        let hz = |number: f64| Note::numbered(number, 1.0).pitch;
        ctx.publish_list(id, PITCHES, numbers.iter().map(|number| hz(*number)));
        let root = self.chord.as_ref().map(|c| f64::from(c.bass_class()));
        let root = root.map_or(0.0, |class| hz(12.0 * (octave - 1.0) + class));
        ctx.publish(id, LOW, root);
    }

    fn status(&self) -> Option<String> {
        // As a chart says it where none is played.
        if matches!(self.words.trim(), "" | "NC" | "N.C." | "N.C") {
            return Some("No chord".to_owned());
        }
        let Some(chord) = &self.chord else {
            return Some("Not a chord's name".to_owned());
        };
        let name = |class: u8| super::KEYS[usize::from(class % 12)].1;
        let bass = chord.bass.map(name);
        let over = chord.over.iter().map(|over| name(chord.root + over));
        let all: Vec<&str> = bass.into_iter().chain(over).collect();
        Some(all.join(" "))
    }
}
