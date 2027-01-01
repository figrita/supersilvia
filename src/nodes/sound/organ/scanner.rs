// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Tonewheel's vibrato: a line that a sound takes most of a millisecond to get along, and a scanner that goes from
//! one end of it to the other and back.
//!
//! The line is eighteen coils of 500 mH with 4 nF each. Nine wires go from it to the scanner, further along the
//! further the vibrato is turned up. The scanner turns from one wire into the next, so halfway it hears both,
//! and what is high is a little less there, as it is on the real one. The settings that begin with a C have the
//! sound itself beside it.

use crate::audio::engine::wave;
use crate::nodes::Choices;
use crate::nodes::sound::line::{Line, Round};

pub const SETTINGS: Choices = &[
    ("off", "Off"),
    ("v1", "V1"),
    ("v2", "V2"),
    ("v3", "V3"),
    ("c1", "C1"),
    ("c2", "C2"),
    ("c3", "C3"),
];

/// How many samples a coil takes: the root of 0.5 H times 4 nF.
const COIL: f64 = 2.146_625_258_399_799;
/// After which coil each of the nine wires is.
const WIRES: [[f64; 9]; 3] = [
    [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0],
    [0.0, 1.0, 2.0, 4.0, 6.0, 8.0, 10.0, 11.0, 12.0],
    [0.0, 1.0, 3.0, 6.0, 9.0, 12.0, 15.0, 17.0, 18.0],
];
/// How often a second the scanner turns round.
const TURNS: f64 = 6.87;

/// What a setting is: its wires, and how much there is of the sound itself and of the scanner's.
#[derive(Clone, Copy)]
pub struct Setting {
    wires: [f64; 9],
    much: [f64; 2],
}

impl Setting {
    pub fn of(key: &str) -> Self {
        let place = SETTINGS.iter().position(|(k, _)| *k == key).unwrap_or(0);
        if place == 0 {
            return Self {
                wires: WIRES[0],
                much: [1.0, 0.0],
            };
        }
        Self {
            wires: WIRES[(place - 1) % 3],
            much: if place < 4 { [0.0, 1.0] } else { [0.5, 0.5] },
        }
    }
}

#[derive(Clone)]
pub struct Scanner {
    line: Line,
    round: Round,
    /// Where the setting is, which goes to another one without a jump.
    now: Setting,
    quick: f64,
}

impl Scanner {
    pub fn new(setting: Setting) -> Self {
        Self {
            line: Line::new(64),
            round: Round::default(),
            now: setting,
            quick: wave::toward(0.008),
        }
    }

    #[inline]
    pub fn step(&mut self, to: &Setting, x: f64) -> f64 {
        let goes = |now: &mut f64, to: f64| {
            *now += (to - *now) * self.quick;
            if (to - *now).abs() < 1e-7 {
                *now = to;
            }
        };
        for (now, to) in self.now.much.iter_mut().zip(to.much) {
            goes(now, to);
        }
        for (now, to) in self.now.wires.iter_mut().zip(to.wires) {
            goes(now, to);
        }
        self.line.write(x);
        let turn = self.round.turns(TURNS);
        let [dry, wet] = self.now.much;
        if wet == 0.0 {
            return x * dry;
        }
        let at = 8.0 * (1.0 - (turn * 2.0 - 1.0).abs());
        let wire = (at as usize).min(7);
        let [a, b] =
            [wire, wire + 1].map(|i| self.line.read_smooth(2.0 + self.now.wires[i] * COIL));
        x * dry + (a + (b - a) * (at - wire as f64)) * wet
    }
}
