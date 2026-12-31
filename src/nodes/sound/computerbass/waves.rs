// SPDX-License-Identifier: AGPL-3.0-or-later

//! The oscillator, at [`RATE`]: a saw, and the square one transistor makes of it.
//!
//! **The saw falls** in a straight line and jumps back. What droops in it is the bass that the
//! capacitors after it take, which are the [filter's](super::diode).
//!
//! **The square is the saw through a transistor** that opens once the saw has fallen far enough under
//! its emitter, and is shut at once as the saw jumps back. So one edge of it is sharp and the other
//! round, and the round one is a part of the turn: longer in time the lower the note. The emitter
//! stands on a 1 µF capacitor, charged through 22 kΩ and emptied through 10 kΩ while the transistor is
//! open. That gives the top of the wave a slope, and makes the first turns of a note another width than
//! the ones after.
//!
//! **From the circuit** as it is written down (the service notes' parts, as aciddose's netlist on the
//! KVR forum has them, 2019): the saw is 6.5 V from end to end, the shaper stands on 5.333 V, and those
//! three parts. Solved with its transistor, that circuit is open for 55 % of the turn at 33 Hz and less
//! by 5 to 7 % every octave up. Where that begins hangs on the transistor and is trimmed by ear in
//! every copy, so machines differ.
//!
//! **Chosen here**: [`open`], 71 % at the lowest C and 45 % four octaves over it, which is that slope and
//! the width the machine is known by; and how round the round edge is.

use super::super::tone::bend;
use super::diode::{RATE, tanh};
use crate::audio::engine::wave;

/// The note [`open`] begins at, a C, in octaves over 1 Hz.
const LOWEST: f64 = 5.031_4;

/// How much of a turn the transistor is open for, at a pitch in octaves over 1 Hz.
pub fn open(note: f64) -> f64 {
    0.71 - 0.065 * (note - LOWEST).clamp(0.0, 4.0)
}

/// How much of a turn the round edge is, most of the way.
const ROUND: f64 = 0.03;

/// What the emitter's capacitor is charged to and emptied to, in volts, and how long either takes.
const FULL: f64 = 12.0;
const FOOT: f64 = 5.333;
const CHARGES: f64 = 0.022;
const EMPTIES: f64 = 0.010;

/// About how far it stands over its foot.
const STANDS: f64 = 3.0;

/// The saw from its middle to an end, in volts.
const SAW: f64 = 3.25;

/// Where the oscillator is.
#[derive(Clone, Copy)]
pub struct Waves {
    /// 0 as the saw jumps back, up to 1.
    at: f64,
    /// The volts on the emitter's capacitor, and how far the shaper stood up at the last look.
    emitter: f64,
    stood: f64,
}

impl Default for Waves {
    fn default() -> Self {
        Self {
            // Halfway down, so that a first note does not begin with a jump.
            at: 0.5,
            emitter: 8.5,
            stood: 0.0,
        }
    }
}

impl Waves {
    /// The next sample of the saw, going `go` of a turn in it.
    #[inline]
    pub fn saw(&mut self, go: f64) -> f64 {
        let at = self.at;
        self.on(go);
        1.0 - 2.0 * at + bend(at, go)
    }

    /// The next sample of the square that is `open` for so much of a turn.
    #[inline]
    pub fn square(&mut self, go: f64, open: f64) -> f64 {
        let at = self.at;
        let far = (at - (1.0 - open)) / ROUND;
        let part = 0.5 + 0.5 * tanh(far * 2.2);
        let over = self.emitter - FOOT;
        self.emitter += ((FULL - self.emitter) / CHARGES - part * over / EMPTIES) / RATE;
        if at > 0.5 {
            self.stood = over;
        }
        self.on(go);
        // The jump down as the saw goes back, which is as high as it stood.
        let jump = bend(at, go) * self.stood * 0.5;
        // About its middle, as the capacitors after it have it before long.
        (part * over - jump - STANDS * open) / SAW
    }

    #[inline]
    fn on(&mut self, go: f64) {
        let next = self.at + go;
        self.at = next - next.floor();
    }
}

/// How much of a turn a sample is, for a pitch in octaves over 1 Hz.
#[inline]
pub fn part_of_a_turn(note: f64) -> f64 {
    (wave::exp2(note) / RATE).min(0.2)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A turn of the square at `hertz` once it has settled.
    fn turn(hertz: f64) -> Vec<f64> {
        let mut waves = Waves::default();
        let note = hertz.log2();
        let (go, open) = (part_of_a_turn(note), open(note));
        for _ in 0..RATE as usize {
            waves.square(go, open);
        }
        while waves.at > go {
            waves.square(go, open);
        }
        let long = (1.0 / go) as usize;
        (0..long).map(|_| waves.square(go, open)).collect()
    }

    /// How much of a turn it is up, by the middle between its two ends.
    fn duty(hertz: f64) -> f64 {
        let turn = turn(hertz);
        let top = turn.iter().copied().fold(f64::MIN, f64::max);
        let foot = turn.iter().copied().fold(f64::MAX, f64::min);
        let up = turn
            .iter()
            .filter(|v| **v > f64::midpoint(top, foot))
            .count();
        up as f64 / turn.len() as f64
    }

    /// The width goes with the pitch: 71 % at the lowest C, 45 % four octaves up.
    #[test]
    fn the_square_narrows_as_it_goes_up() {
        for (hertz, want) in [(32.7, 0.71), (65.4, 0.645), (130.8, 0.58), (523.3, 0.45)] {
            let is = duty(hertz);
            assert!((is - want).abs() < 0.015, "{is} at {hertz} Hz");
        }
    }

    /// It comes up round and goes down in a sample or two, and its top falls while it is open.
    #[test]
    fn one_edge_is_round_and_one_is_sharp() {
        let turn = turn(65.4);
        let top = turn.iter().copied().fold(f64::MIN, f64::max);
        let foot = turn.iter().copied().fold(f64::MAX, f64::min);
        let between = |v: &f64| {
            let part = (v - foot) / (top - foot);
            (0.1..0.6).contains(&part)
        };
        let half = turn.len() / 2;
        let rises = turn[..half].iter().filter(|v| between(v)).count();
        let falls = turn[turn.len() - 40..].iter().chain(&turn[..4]);
        let falls = falls.filter(|v| between(v)).count();
        assert!(rises > 20, "{rises} samples of {}", turn.len());
        assert!(falls <= 3, "{falls} samples");
        let end = turn[turn.len() - 8];
        assert!((end - foot) / (top - foot) < 0.9, "the top slopes");
    }

    /// The first turns after a rest are another width of a top than those after.
    #[test]
    fn it_settles_as_its_capacitor_does() {
        let mut waves = Waves {
            emitter: 10.0,
            ..Waves::default()
        };
        let go = part_of_a_turn(7.0);
        let tops: Vec<f64> = (0..20)
            .map(|_| {
                let long = (1.0 / go) as usize;
                let turn = (0..long).map(|_| waves.square(go, open(7.0)));
                turn.fold(f64::MIN, f64::max)
            })
            .collect();
        assert!(tops[1] > tops[19] * 1.1, "{tops:?}");
        assert!((tops[18] / tops[19] - 1.0).abs() < 0.01, "{tops:?}");
    }
}
