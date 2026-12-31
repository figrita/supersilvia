// SPDX-License-Identifier: AGPL-3.0-or-later

//! The twenty tones a Cozy Tones has, as numbers: two waves of sixteen steps, how each comes and
//! goes, and the filter they go through.
//!
//! They were worked out from what a keyboard of 1981 sounds like and no sound of it is in here. The
//! numbers are the chip's own ([`super::chip`]).

use super::chip::{Last, Mode, Set, Trick, Turns};
use super::circuit::Shape;
use crate::nodes::Choices;

/// One tone.
pub struct Tone {
    pub filter: Shape,
    /// How loud it is beside the others.
    pub loud: f64,
    /// It is struck again and again for as long as it is held.
    pub strikes: bool,
    pub trick: Trick,
    /// Which turns of four each wave is heard in.
    pub turns: [Turns; 2],
    /// How far each wave goes up or down at each of its steps.
    pub waves: [[i8; 16]; 2],
    /// How it comes and goes in No Mod, I, II, and both.
    pub mods: [Mod; 4],
}

/// How a tone comes and goes in one of its four settings.
pub struct Mod {
    pub set: Set,
    /// The turns its waves are heard in, where those are not the tone's.
    pub turns: Option<[Turns; 2]>,
}

const fn set(mode: Mode, [first, second, third]: [usize; 3], last: Last) -> Mod {
    Mod {
        set: Set {
            mode,
            first,
            second,
            third,
            last,
        },
        turns: None,
    }
}

impl Mod {
    const fn parts(self, a: Turns, b: Turns) -> Self {
        Self {
            set: self.set,
            turns: Some([a, b]),
        }
    }
}

const fn shape(gain: f64, low: f64, high: f64, (hertz, q): (f64, f64)) -> Shape {
    Shape {
        gain,
        low,
        high,
        second: (hertz, q),
    }
}

// Each the keyboard's own filter for those tones and its output together.
const DARK: Shape = shape(1.14, 44.0, 1237.0, (872.0, 1.39));
const NASAL: Shape = shape(0.96, 29.0, 6182.0, (1982.0, 1.26));
const SOFT: Shape = shape(1.22, 63.0, 747.0, (2627.0, 1.21));
const BRASS: Shape = shape(1.23, 53.0, 9192.0, (1023.0, 0.51));
const BOWED: Shape = shape(1.22, 115.0, 20_000.0, (1402.0, 0.5));
const PLUCKED: Shape = shape(1.2, 74.0, 1214.0, (5018.0, 0.39));
const OPEN: Shape = shape(0.97, 33.0, 2666.0, (7643.0, 0.67));

/// Their names, in the order of [`TONES`].
pub const NAMES: Choices = &[
    ("piano", "Piano"),
    ("electricPiano", "Electric Piano"),
    ("harpsichord", "Harpsichord"),
    ("electricGuitar", "Electric Guitar"),
    ("mandolin", "Mandolin"),
    ("harp", "Harp"),
    ("vibraphone", "Vibraphone"),
    ("celesta", "Celesta"),
    ("organ", "Organ"),
    ("pipeOrgan", "Pipe Organ"),
    ("accordion", "Accordion"),
    ("flute", "Flute"),
    ("clarinet", "Clarinet"),
    ("oboe", "Oboe"),
    ("trumpet", "Trumpet"),
    ("horn", "Horn"),
    ("violin", "Violin"),
    ("cello", "Cello"),
    ("funny", "Funny"),
    ("cosmicTone", "Cosmic Tone"),
];

/// What [`Tone::mods`] is, by place.
pub const MODS: Choices = &[
    ("none", "No Mod"),
    ("one", "I"),
    ("two", "II"),
    ("both", "I + II"),
];

pub static TONES: [Tone; 20] = [
    Tone {
        filter: DARK,
        loud: 0.75,
        strikes: false,
        trick: Trick::None,
        turns: [Turns::Halves, Turns::Halves],
        waves: [
            [-2, -4, -4, 0, 0, 0, 0, 0, 0, 4, 4, 2, 0, 0, 0, 0],
            [0, -2, -2, 0, 0, 0, 0, 4, 0, 2, 2, 0, 1, 0, -4, -1],
        ],
        mods: [
            set(Mode::Leaves, [0, 3, 4], Last::SlowHalf),
            set(Mode::Crosses, [0, 6, 4], Last::SlowHalf),
            set(Mode::Leaves, [6, 7, 4], Last::SlowHalf),
            set(Mode::Crosses, [6, 6, 4], Last::SlowHalf),
        ],
    },
    Tone {
        filter: NASAL,
        loud: 0.76,
        strikes: false,
        trick: Trick::BackOver,
        turns: [Turns::All, Turns::All],
        waves: [
            [0, 0, 0, 2, 2, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            [0, 0, 0, 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        ],
        mods: [
            set(Mode::Leaves, [0, 3, 4], Last::SlowHalf),
            set(Mode::Crosses, [2, 3, 4], Last::SlowHalf),
            set(Mode::Leaves, [6, 7, 4], Last::SlowHalf),
            set(Mode::Crosses, [5, 5, 4], Last::SlowHalf),
        ],
    },
    Tone {
        filter: OPEN,
        loud: 0.93,
        strikes: false,
        trick: Trick::None,
        turns: [Turns::Halves, Turns::All],
        waves: [
            [1, 0, 0, 0, 1, -1, 0, 0, 1, 0, -1, -1, 1, -1, 0, 0],
            [4, 0, 2, -2, 2, -2, 0, -2, 2, 0, -2, -2, 4, -2, 0, -2],
        ],
        mods: [
            set(Mode::Both, [0, 0, 3], Last::Half),
            set(Mode::Crosses, [0, 1, 3], Last::Half),
            set(Mode::Comes, [3, 0, 3], Last::Half),
            set(Mode::Crosses, [3, 0, 3], Last::Half),
        ],
    },
    Tone {
        filter: NASAL,
        loud: 0.73,
        strikes: false,
        trick: Trick::Back,
        turns: [Turns::Halves, Turns::All],
        waves: [
            [0, 0, 0, 0, 0, 0, 0, 4, 4, 0, 0, 0, 0, -4, -4, 0],
            [0, 0, 0, 0, 0, 8, -8, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        ],
        mods: [
            set(Mode::Leaves, [0, 3, 5], Last::SlowQuarter),
            set(Mode::Crosses, [0, 5, 5], Last::SlowQuarter),
            set(Mode::Leaves, [5, 3, 5], Last::SlowQuarter),
            set(Mode::Crosses, [5, 5, 5], Last::SlowQuarter),
        ],
    },
    Tone {
        filter: PLUCKED,
        loud: 0.75,
        strikes: true,
        trick: Trick::BackOver,
        turns: [Turns::All, Turns::All],
        waves: [
            [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 2, 4],
            [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 2],
        ],
        mods: [
            set(Mode::Leaves, [0, 2, 2], Last::SlowQuarter),
            set(Mode::Crosses, [0, 3, 2], Last::SlowQuarter),
            set(Mode::Leaves, [1, 2, 2], Last::SlowQuarter),
            set(Mode::Crosses, [1, 2, 2], Last::SlowQuarter),
        ],
    },
    Tone {
        filter: SOFT,
        loud: 0.75,
        strikes: false,
        trick: Trick::None,
        turns: [Turns::Halves, Turns::Halves],
        waves: [
            [0, 0, 0, 1, 2, 2, 4, 4, 8, -8, -4, -4, -2, -2, -1, 0],
            [0, -1, -8, -8, -1, 0, 0, 0, 0, 8, 8, 2, 0, 0, 0, 0],
        ],
        mods: [
            set(Mode::Leaves, [0, 2, 0], Last::SlowHalf),
            set(Mode::Crosses, [1, 5, 0], Last::SlowHalf),
            set(Mode::Leaves, [2, 1, 0], Last::SlowHalf),
            set(Mode::Crosses, [2, 5, 0], Last::SlowHalf),
        ],
    },
    Tone {
        filter: DARK,
        loud: 0.71,
        strikes: false,
        trick: Trick::Over,
        turns: [Turns::All, Turns::All],
        waves: [
            [0, 0, 0, -1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, -1],
            [0, 0, 8, 1, 0, -8, 0, 0, -8, 0, 0, 0, 0, 0, 0, -8],
        ],
        mods: [
            set(Mode::Both, [0, 2, 3], Last::SlowQuarter),
            set(Mode::Crosses, [0, 2, 3], Last::SlowQuarter),
            set(Mode::Both, [6, 1, 3], Last::SlowQuarter),
            set(Mode::Crosses, [6, 2, 3], Last::SlowQuarter),
        ],
    },
    Tone {
        filter: OPEN,
        loud: 0.75,
        strikes: false,
        trick: Trick::None,
        turns: [Turns::All, Turns::All],
        waves: [
            [2, 2, 2, 0, 0, 2, 2, 2, -2, -2, -2, 0, 0, -2, -2, -2],
            [0, 0, 0, 0, 0, 1, 1, 1, 0, 0, 0, 0, 0, -1, -1, -1],
        ],
        mods: [
            set(Mode::Both, [0, 1, 4], Last::Never),
            set(Mode::Crosses, [1, 1, 4], Last::Never),
            set(Mode::Both, [4, 6, 4], Last::Never),
            set(Mode::Crosses, [3, 1, 4], Last::Never),
        ],
    },
    Tone {
        filter: NASAL,
        loud: 0.81,
        strikes: false,
        trick: Trick::BackOver,
        turns: [Turns::All, Turns::All],
        waves: [
            [4, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, -2, -4],
            [0, 0, 0, 0, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        ],
        mods: [
            set(Mode::Both, [2, 1, 7], Last::Never),
            set(Mode::Crosses, [2, 4, 7], Last::Never),
            set(Mode::Both, [6, 2, 7], Last::Never),
            set(Mode::Crosses, [5, 5, 7], Last::Never),
        ],
    },
    Tone {
        filter: OPEN,
        loud: 0.94,
        strikes: false,
        trick: Trick::None,
        turns: [Turns::Halves, Turns::All],
        waves: [
            [2, 0, 1, -1, 2, -2, 0, -1, 2, 0, -1, -1, 2, -2, 0, -1],
            [2, 0, 1, -1, 2, -2, 0, -1, 2, 0, -1, -1, 2, -2, 0, -1],
        ],
        mods: [
            set(Mode::Both, [1, 1, 7], Last::Never),
            set(Mode::Crosses, [1, 5, 7], Last::Never),
            set(Mode::Both, [7, 1, 7], Last::Never),
            set(Mode::Crosses, [7, 5, 7], Last::Never),
        ],
    },
    Tone {
        filter: OPEN,
        loud: 0.9,
        strikes: false,
        trick: Trick::None,
        turns: [Turns::All, Turns::Halves],
        waves: [
            [0, 4, 0, -2, 0, -4, 0, -2, 0, 0, 0, -1, 0, 0, 4, 1],
            [-1, -2, -1, 1, -2, 4, 1, 1, 1, 0, 1, 0, 1, 0, -4, 0],
        ],
        mods: [
            set(Mode::Both, [2, 0, 7], Last::Never),
            set(Mode::Crosses, [3, 4, 7], Last::Never),
            set(Mode::Both, [6, 0, 7], Last::Never),
            set(Mode::Crosses, [6, 4, 7], Last::Never),
        ],
    },
    Tone {
        filter: SOFT,
        loud: 0.75,
        strikes: false,
        trick: Trick::None,
        turns: [Turns::All, Turns::All],
        waves: [
            [0, 0, 0, -2, -2, 0, 0, 0, 0, 0, 0, 2, 2, 0, 0, 0],
            [-1, 0, -1, -2, -2, -1, 0, -1, 1, 0, 1, 2, 2, 1, 0, 1],
        ],
        mods: [
            set(Mode::Both, [4, 0, 7], Last::Never),
            set(Mode::Crosses, [2, 3, 7], Last::Never),
            set(Mode::Both, [0, 0, 7], Last::Never),
            set(Mode::Crosses, [0, 3, 7], Last::Never),
        ],
    },
    Tone {
        filter: NASAL,
        loud: 1.12,
        strikes: false,
        trick: Trick::Over,
        turns: [Turns::All, Turns::All],
        waves: [
            [0, 0, -2, -4, 4, 0, 0, 0, 0, 0, 4, -4, 0, 0, 2, 0],
            [0, -1, 0, 4, -4, -1, 0, 0, 0, 1, -4, 4, 0, 1, 0, 0],
        ],
        mods: [
            set(Mode::Both, [3, 0, 7], Last::Never),
            set(Mode::Crosses, [2, 4, 7], Last::Never),
            set(Mode::Both, [0, 0, 7], Last::Never),
            set(Mode::Crosses, [0, 4, 7], Last::Never),
        ],
    },
    Tone {
        filter: SOFT,
        loud: 0.75,
        strikes: false,
        trick: Trick::None,
        turns: [Turns::All, Turns::Halves],
        waves: [
            [0, 0, 0, 0, -4, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0],
            [-8, 8, 8, -8, 0, -8, 8, 0, 8, -8, -2, -4, -8, 8, 4, 2],
        ],
        mods: [
            set(Mode::Both, [1, 0, 7], Last::Never),
            set(Mode::Crosses, [1, 4, 7], Last::Never),
            set(Mode::Both, [6, 0, 7], Last::Never),
            set(Mode::Crosses, [6, 4, 7], Last::Never),
        ],
    },
    Tone {
        filter: BRASS,
        loud: 0.73,
        strikes: false,
        trick: Trick::BackOver,
        turns: [Turns::All, Turns::Halves],
        waves: [
            [-8, -4, -2, -1, -1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            [0, -1, -1, 0, 0, 0, 1, 1, 1, 1, 0, 0, 0, -1, -1, 0],
        ],
        mods: [
            set(Mode::Both, [0, 2, 7], Last::Never),
            set(Mode::Crosses, [1, 5, 7], Last::Never),
            set(Mode::Both, [6, 0, 7], Last::Never),
            set(Mode::Crosses, [6, 4, 7], Last::Never),
        ],
    },
    Tone {
        filter: DARK,
        loud: 0.83,
        strikes: false,
        trick: Trick::None,
        turns: [Turns::Halves, Turns::Halves],
        waves: [
            [0, 0, 0, -4, 0, -4, 0, 0, 0, 0, 0, 4, 0, 4, 0, 0],
            [0, 0, 0, 8, 0, 8, 0, 8, 0, -8, 0, -8, 0, -8, 0, 0],
        ],
        mods: [
            set(Mode::Both, [5, 0, 7], Last::Never),
            set(Mode::Crosses, [3, 3, 7], Last::Never),
            set(Mode::Both, [0, 0, 7], Last::Never),
            set(Mode::Crosses, [1, 3, 7], Last::Never),
        ],
    },
    Tone {
        filter: BOWED,
        loud: 0.88,
        strikes: false,
        trick: Trick::None,
        turns: [Turns::All, Turns::All],
        waves: [
            [-4, -2, 0, 2, 4, 0, 0, 0, -2, 0, 2, 0, 0, 0, -1, 1],
            [0, 0, -4, 1, 0, 1, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0],
        ],
        mods: [
            set(Mode::Leaves, [4, 7, 7], Last::Never),
            set(Mode::Crosses, [1, 4, 7], Last::Never),
            set(Mode::Leaves, [6, 7, 7], Last::Never),
            set(Mode::Crosses, [5, 5, 7], Last::Never),
        ],
    },
    Tone {
        filter: BRASS,
        loud: 0.8,
        strikes: false,
        trick: Trick::Back,
        turns: [Turns::Halves, Turns::All],
        waves: [
            [-1, 0, 0, -1, 0, 0, -1, 0, -1, 0, -1, -1, 4, 2, 0, 0],
            [8, 0, 1, -1, -1, 0, -1, -1, -1, 0, -1, -1, 0, -1, -1, 0],
        ],
        mods: [
            set(Mode::Both, [5, 0, 7], Last::Never),
            set(Mode::Crosses, [4, 1, 7], Last::Never),
            set(Mode::Both, [1, 1, 7], Last::Never),
            set(Mode::Crosses, [1, 1, 7], Last::Never),
        ],
    },
    Tone {
        filter: OPEN,
        loud: 0.78,
        strikes: false,
        trick: Trick::Back,
        turns: [Turns::All, Turns::All],
        waves: [
            [0, 0, 0, 0, 0, 0, 0, 2, 2, 0, 0, 0, 0, -2, -2, 0],
            [8, -8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        ],
        mods: [
            set(Mode::Crosses, [0, 4, 5], Last::SlowQuarter),
            set(Mode::Crosses, [0, 1, 5], Last::SlowQuarter).parts(Turns::All, Turns::Quarter),
            set(Mode::Crosses, [6, 7, 5], Last::SlowQuarter),
            set(Mode::Crosses, [6, 1, 5], Last::SlowQuarter),
        ],
    },
    Tone {
        filter: OPEN,
        loud: 1.0,
        strikes: false,
        trick: Trick::None,
        turns: [Turns::Halves, Turns::All],
        waves: [
            [0, 2, -4, 2, 0, 0, 0, 0, 0, 2, 2, 0, 0, -2, -2, 0],
            [0, 0, 0, 0, 0, 8, -8, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        ],
        mods: [
            set(Mode::Crosses, [0, 1, 7], Last::Never),
            set(Mode::Crosses, [5, 5, 7], Last::Never),
            set(Mode::Crosses, [1, 7, 7], Last::Never),
            set(Mode::Crosses, [0, 4, 7], Last::Never),
        ],
    },
];
