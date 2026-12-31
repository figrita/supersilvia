// SPDX-License-Identifier: AGPL-3.0-or-later

//! The patterns it comes with. Each is a bar of sixteen steps, and picking one writes its cells, which
//! are the node's own from then on.

use super::circuits::{
    BASS, CLAP, CLAVES, CLOSED_HAT, COWBELL, CYMBAL, MARACAS, OPEN_HAT, RIM, SNARE, TOMS,
};
use super::{LANES, STEPS};
use crate::graph::Value;
use crate::nodes::Choices;

/// Their keys and what they are called.
pub const NAMES: Choices = &[
    ("straight", "Straight Four"),
    ("broken", "Broken Step"),
    ("half", "Half Time"),
    ("boom", "Long Boom"),
    ("congas", "Conga Walk"),
    ("bells", "Bell Line"),
    ("claps", "Clap Stack"),
    ("toms", "Tom Fall"),
];

/// The lane of the accents, and that of a drum.
const ACCENTS: usize = 0;
const fn of(drum: usize) -> usize {
    drum + 1
}
const LOW: usize = TOMS;
const MID: usize = TOMS + 1;
const HIGH: usize = TOMS + 2;
const LOW_CONGA: usize = TOMS + 3;
const MID_CONGA: usize = TOMS + 4;
const HIGH_CONGA: usize = TOMS + 5;

type Lanes = &'static [(usize, &'static str)];

const CELLS: [Lanes; NAMES.len()] = [
    &[
        (ACCENTS, "x...x...x...x..."),
        (of(BASS), "x...x...x...x..."),
        (of(CLAP), "....x.......x..."),
        (of(RIM), "...x......x....."),
        (of(CLOSED_HAT), "xx.xxx.xxx.xxx.x"),
        (of(OPEN_HAT), "..x...x...x...x."),
    ],
    &[
        (ACCENTS, "x...x.......x..."),
        (of(BASS), "x..x..x...x..x.."),
        (of(SNARE), "....x..x....x..."),
        (of(COWBELL), "..x.....x..x...."),
        (of(CLOSED_HAT), "x.x.x.x.x.x.x.xx"),
        (of(MARACAS), ".x.x.x.x.x.x.x.x"),
    ],
    &[
        (ACCENTS, "x.......x......."),
        (of(BASS), "x.....x....x...."),
        (of(SNARE), "........x......."),
        (of(CLAP), "........x......."),
        (of(RIM), "...x.........x.."),
        (of(CLOSED_HAT), "x.x.xxx.x.x.x.x."),
        (of(OPEN_HAT), "...............x"),
    ],
    &[
        (ACCENTS, "x...x.....x.x..."),
        (of(BASS), "x.........x....."),
        (of(SNARE), "....x.......x..."),
        (of(CLOSED_HAT), "x.xxx.x.xxx.x.xx"),
        (of(CLAVES), "......x..x......"),
        (of(CYMBAL), "x..............."),
    ],
    &[
        (ACCENTS, "x.....x.....x..."),
        (of(BASS), "x.....x.x......."),
        (of(RIM), "....x.......x..."),
        (of(HIGH_CONGA), "..xx......x....x"),
        (of(MID_CONGA), ".....x.x....x..."),
        (of(LOW_CONGA), "x.......x....x.."),
        (of(MARACAS), "x.xxx.xxx.xxx.xx"),
    ],
    &[
        (ACCENTS, "x.....x...x....."),
        (of(BASS), "x...x...x...x..."),
        (of(SNARE), "....x.......x.x."),
        (of(COWBELL), "x.xx.x.x.xx.x.x."),
        (of(CLOSED_HAT), "..x...x...x...x."),
    ],
    &[
        (ACCENTS, "....x.......x..."),
        (of(BASS), "x.x....x..x....."),
        (of(SNARE), "....x.......x..."),
        (of(CLAP), "....x.x.....x..x"),
        (of(CLOSED_HAT), "xxxxx.xxxxxxx.xx"),
        (of(OPEN_HAT), ".....x.......x.."),
    ],
    &[
        (ACCENTS, "x.......x..x..x."),
        (of(BASS), "x..x....x......."),
        (of(SNARE), "....x..........."),
        (of(HIGH), "........xx......"),
        (of(MID), "..........xx...."),
        (of(LOW), "............x.xx"),
        (of(CLAVES), "..x..x.........."),
        (of(CLOSED_HAT), "x.x.x.x.x.x.x.x."),
    ],
];

/// The pattern in this place, as the node keeps it.
pub fn value(preset: usize) -> Value {
    let lanes = CELLS[preset % CELLS.len()];
    Value::grid(LANES, STEPS, |lane, step| {
        let own = lanes.iter().find(|(of, _)| *of == lane);
        own.is_some_and(|(_, cells)| cells.as_bytes()[step] == b'x')
    })
}

/// Which of them a node's cells are, or none where a hand has changed them.
pub fn named(cells: Option<&Value>) -> Option<usize> {
    let is_lit = |value: &Value, lane, step| value.lit(lane, step);
    (0..CELLS.len()).find(|&preset| {
        let own = value(preset);
        (0..LANES).all(|lane| {
            (0..STEPS).all(|step| {
                cells.is_some_and(|cells| is_lit(cells, lane, step)) == is_lit(&own, lane, step)
            })
        })
    })
}
