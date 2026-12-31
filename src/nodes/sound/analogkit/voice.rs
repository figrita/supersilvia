// SPDX-License-Identifier: AGPL-3.0-or-later

//! What an Analog Kit sounds like: the drums of [`circuits`](super::circuits), what each is turned to, and
//! the mix, with its Drive.
//!
//! **Each output is worked out by itself**, from the drums that are on it. All of them hear every
//! drum's action, since a closed hat shuts an open one wherever that is.
//!
//! **A drum's numbers are taken every 16 samples of a hit**, counted from the hit, and its level goes
//! in a straight line between. So a hit is alike wherever it falls, and Level, Pitch and Decay, where
//! each drum has its own of a list, are taken there too. Where the node has one Level it is read at
//! every sample.

use super::circuits::{CLOSED_HAT, DRUMS, Drum, OPEN_HAT, Turns};
use super::{ACCENT, AMOUNT, DECAY, KEYS, LEVEL, NUMBERS, TUNE};
use crate::audio::engine::{In, Io, Setup, Unit, wave};
use crate::nodes::action::Edge;

/// How many samples a drum's numbers are good for.
const EVERY: u32 = 16;

pub struct AnalogKit {
    parts: [Part; DRUMS],
    accent: In,
    amount: In,
    level: In,
    pitch: In,
    decay: In,
    drive: In,
    seed: u64,
}

struct Part {
    play: In,
    numbers: [In; NUMBERS],
    tone: Option<In>,
    snappy: Option<In>,
    /// It is on this output.
    is_here: bool,
}

/// A drum, how loud it is, and how long it is since its last hit.
#[derive(Clone)]
struct Playing {
    drum: Drum,
    loud: f64,
    by: f64,
    age: u32,
}

#[derive(Clone)]
pub struct State {
    drums: [Playing; DRUMS],
    /// Which of them sound, a bit each.
    sounding: u16,
    /// Accent is down.
    is_accented: bool,
    /// Drive as it was last read, and what that makes of a sample.
    driven: (f64, f64),
}

impl AnalogKit {
    pub fn new(s: &Setup<'_>) -> Self {
        let hidden = |key: &str| {
            let place = super::DEF.hidden.iter().position(|input| input.key == key);
            place.map(|place| s.hidden(place))
        };
        let parts = std::array::from_fn(|i| {
            let keys = &KEYS[i];
            Part {
                play: s.input(keys.play),
                numbers: std::array::from_fn(|n| s.hidden(i * NUMBERS + n)),
                tone: keys.tone.and_then(hidden),
                snappy: keys.snappy.and_then(hidden),
                is_here: super::heard_on(s.option(keys.out)) == s.output(),
            }
        });
        Self {
            parts,
            accent: s.input(ACCENT),
            amount: s.input(AMOUNT),
            level: s.input("level"),
            pitch: s.input("pitch"),
            decay: s.input("decay"),
            drive: s.input("drive"),
            // Two of them differ, and each is the same in every render.
            seed: u64::from(s.id().0),
        }
    }

    /// What one of the node's inputs has for drum `i`, where it has several: its item of a list, or
    /// `past` where that is shorter.
    fn item(io: &Io<'_>, input: In, i: usize, past: f64) -> Option<f64> {
        (io.is_several(input)).then(|| io.item(input, i).unwrap_or(past))
    }

    fn turns(&self, i: usize, io: &Io<'_>) -> Turns {
        let part = &self.parts[i];
        let own = |input: In, past| Self::item(io, input, i, past).unwrap_or_else(|| io.get(input));
        let up = io.get(part.numbers[TUNE]) + own(self.pitch, 0.0);
        Turns {
            tune: if up == 0.0 {
                1.0
            } else {
                wave::exp2(up.clamp(-60.0, 60.0) / 12.0)
            },
            decay: (io.get(part.numbers[DECAY]) * own(self.decay, 1.0)).clamp(1e-3, 20.0),
            tone: part.tone.map_or(0.5, |input| io.get(input)),
            snappy: part.snappy.map_or(0.0, |input| io.get(input)),
        }
    }

    fn loud(&self, i: usize, io: &Io<'_>) -> f64 {
        let all = Self::item(io, self.level, i, 0.5).unwrap_or(1.0);
        io.get(self.parts[i].numbers[LEVEL]) * all
    }

    /// What is on every action at this sample.
    fn hits(&self, s: &mut State, io: &Io<'_>) {
        if let Some(edge) = io.edge(self.accent) {
            s.is_accented = edge == Edge::Down;
        }
        let is_down = |i: usize| io.edge(self.parts[i].play) == Some(Edge::Down);
        for (i, part) in self.parts.iter().enumerate() {
            if !part.is_here || !is_down(i) {
                continue;
            }
            let accent = if s.is_accented {
                io.get(self.amount).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let turns = self.turns(i, io);
            let playing = &mut s.drums[i];
            if !playing.drum.sounds() {
                (playing.loud, playing.by) = (self.loud(i, io), 0.0);
            }
            playing.drum.hit(accent, &turns, io.now());
            playing.age = 0;
            s.sounding |= 1 << i;
        }
        // Of two at one sample it is the closed one that is heard.
        if is_down(CLOSED_HAT) {
            s.drums[OPEN_HAT].drum.shut();
        }
    }
}

impl Unit for AnalogKit {
    type State = State;

    fn start(&self) -> State {
        State {
            drums: std::array::from_fn(|i| Playing {
                drum: Drum::new(i, self.seed),
                loud: 0.0,
                by: 0.0,
                age: 0,
            }),
            sounding: 0,
            is_accented: false,
            driven: (0.0, 0.0),
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        if io.may_be_pressed() {
            self.hits(s, io);
        }
        let mut out = 0.0;
        let mut left = s.sounding;
        while left != 0 {
            let i = left.trailing_zeros() as usize;
            left &= left - 1;
            let playing = &mut s.drums[i];
            if playing.age.is_multiple_of(EVERY) {
                playing.drum.turn(&self.turns(i, io));
                playing.by = (self.loud(i, io) - playing.loud) / f64::from(EVERY);
            }
            playing.age = playing.age.wrapping_add(1);
            out += playing.drum.sample() * playing.loud;
            playing.loud += playing.by;
            if !playing.drum.sounds() {
                s.sounding &= !(1 << i);
            }
        }
        if out == 0.0 {
            return 0.0;
        }
        let drive = io.get(self.drive).clamp(0.0, 1.0);
        if drive.to_bits() != s.driven.0.to_bits() {
            s.driven = (drive, wave::exp2(5.0 * drive) - 1.0);
        }
        let hard = s.driven.1;
        if hard > 0.0 {
            // As loud at full as it was, and louder under it.
            out *= (1.0 + hard) / (1.0 + hard * out.abs());
        }
        if !io.is_several(self.level) {
            out *= io.get(self.level);
        }
        out
    }
}
