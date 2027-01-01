// SPDX-License-Identifier: AGPL-3.0-or-later

//! The springs of a guitar amplifier's reverb.
//!
//! A wave runs along a coil and back, and its high part is slower than its low, so a click comes back as
//! a drop: *pyoo*. Each time round it is drawn out more. Here the coil is a line with a row of
//! filters in it that only delay, the high more than the low (Vesa Välimäki, Julian Parker and Jonathan
//! Abel, *Parametric Spring Reverberation Effect*, 2010). Two springs of unlike lengths, and nothing
//! over 4 kHz or so gets through either. The numbers were picked by ear and not measured off a tank.

use super::filter::Tuned;
use super::ladder::hushed;
use super::line::Line;

/// How long each spring is, in samples: 33 and 41 ms.
const SPRINGS: [usize; 2] = [1583, 1987];

/// How many filters are in each, how far apart in samples each one's memory is, which puts the
/// slowest at 4.8 kHz, and how much later that is than the low.
const ROW: usize = 64;
const APART: usize = 5;
const BEND: f64 = 0.62;

/// What is under and over what a spring carries, in Hz.
const UNDER: f64 = 110.0;
const OVER: f64 = 4000.0;

#[derive(Clone)]
struct Coil {
    line: Line,
    row: Box<[[f64; ROW]; APART]>,
    dull: f64,
}

#[derive(Clone)]
pub struct Springs {
    coils: [Coil; 2],
    /// Which of the five memories of the rows is the oldest.
    at: usize,
    tuned: [Tuned; 3],
    z: [[f64; 2]; 3],
}

/// How long a turn of each is on the average of all it carries, by which its loss is worked out.
pub const TURNS: [f64; 2] = {
    let row = (ROW * APART) as f64;
    [SPRINGS[0] as f64 + row, SPRINGS[1] as f64 + row]
};

impl Springs {
    pub fn new() -> Self {
        Self {
            coils: SPRINGS.map(|long| Coil {
                line: Line::new(long),
                row: Box::new([[0.0; ROW]; APART]),
                dull: 0.0,
            }),
            at: 0,
            // Two that are one of 24 dB an octave, and one for the low end.
            tuned: [
                Tuned::new(OVER, 0.541),
                Tuned::new(OVER, 1.307),
                Tuned::new(UNDER, 0.707),
            ],
            z: [[0.0; 2]; 3],
        }
    }

    /// At rest.
    pub fn clear(&mut self) {
        for coil in &mut self.coils {
            coil.line.clear();
            coil.row.as_flattened_mut().fill(0.0);
            coil.dull = 0.0;
        }
        self.z = [[0.0; 2]; 3];
    }

    /// One sample into them, and what comes back: each keeps so much a turn, and so much of what is
    /// bright.
    pub fn step(&mut self, x: f64, keeps: [f64; 2], bright: f64) -> f64 {
        let [z1, z2, z3] = &mut self.z;
        let x = self.tuned[0].step(z1, x).0;
        let x = self.tuned[1].step(z2, x).0;
        let (low, band) = self.tuned[2].step(z3, x);
        let x = x - low - band;
        let mut all = 0.0;
        for ((coil, long), keep) in self.coils.iter_mut().zip(SPRINGS).zip(keeps) {
            coil.dull = hushed(coil.dull + (coil.line.read(long) - coil.dull) * bright);
            let back = coil.dull;
            all += back;
            let mut v = x - back * keep;
            for z in &mut coil.row[self.at] {
                let held = hushed(v - BEND * *z);
                v = BEND * held + *z;
                *z = held;
            }
            coil.line.write(v);
        }
        self.at = (self.at + 1) % APART;
        all
    }
}
