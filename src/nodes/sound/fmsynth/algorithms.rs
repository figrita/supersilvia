// SPDX-License-Identifier: AGPL-3.0-or-later

//! The thirty-two ways the operators are wired, numbered as a DX7's are.

use super::OPERATORS;

/// One way of wiring the operators. They are 0 to 5 here and 1 to 6 on the face, and an operator is
/// only ever bent by later ones, its feedback aside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Algorithm {
    /// For each operator, those that bend it, a bit each.
    pub bent_by: [u8; OPERATORS],
    /// Those that are heard, a bit each.
    pub heard: u8,
    /// The operator that is fed back, and the one it is fed to.
    pub feedback: (usize, usize),
}

impl Algorithm {
    pub fn is_heard(&self, op: usize) -> bool {
        self.heard & (1 << op) != 0
    }

    pub fn bends(&self, by: usize, op: usize) -> bool {
        self.bent_by[op] & (1 << by) != 0
    }

    /// Those that `by` bends.
    pub fn targets(&self, by: usize) -> impl Iterator<Item = usize> + '_ {
        (0..OPERATORS).filter(move |op| self.bends(by, *op))
    }
}

/// `pairs` are a modulator and what it bends, `heard` the carriers, `feedback` from and to.
const fn alg(pairs: &str, heard: &str, feedback: &str) -> Algorithm {
    const fn op(letter: u8) -> usize {
        (letter - b'1') as usize
    }
    let (pairs, carriers, around) = (pairs.as_bytes(), heard.as_bytes(), feedback.as_bytes());
    let mut bent_by = [0; OPERATORS];
    let mut i = 0;
    while i < pairs.len() {
        bent_by[op(pairs[i + 1])] |= 1 << op(pairs[i]);
        i += 3;
    }
    let (mut heard, mut i) = (0, 0);
    while i < carriers.len() {
        heard |= 1 << op(carriers[i]);
        i += 2;
    }
    Algorithm {
        bent_by,
        heard,
        feedback: (op(around[0]), op(around[1])),
    }
}

pub static ALGORITHMS: [Algorithm; 32] = [
    alg("21 43 54 65", "1 3", "66"),
    alg("21 43 54 65", "1 3", "22"),
    alg("21 32 54 65", "1 4", "66"),
    alg("21 32 54 65", "1 4", "46"),
    alg("21 43 65", "1 3 5", "66"),
    alg("21 43 65", "1 3 5", "56"),
    alg("21 43 53 65", "1 3", "66"),
    alg("21 43 53 65", "1 3", "44"),
    alg("21 43 53 65", "1 3", "22"),
    alg("21 32 54 64", "1 4", "33"),
    alg("21 32 54 64", "1 4", "66"),
    alg("21 43 53 63", "1 3", "22"),
    alg("21 43 53 63", "1 3", "66"),
    alg("21 43 54 64", "1 3", "66"),
    alg("21 43 54 64", "1 3", "22"),
    alg("21 31 51 43 65", "1", "66"),
    alg("21 31 51 43 65", "1", "22"),
    alg("21 31 41 54 65", "1", "33"),
    alg("21 32 64 65", "1 4 5", "66"),
    alg("31 32 54 64", "1 2 4", "33"),
    alg("31 32 64 65", "1 2 4 5", "33"),
    alg("21 63 64 65", "1 3 4 5", "66"),
    alg("32 64 65", "1 2 4 5", "66"),
    alg("63 64 65", "1 2 3 4 5", "66"),
    alg("64 65", "1 2 3 4 5", "66"),
    alg("32 54 64", "1 2 4", "66"),
    alg("32 54 64", "1 2 4", "33"),
    alg("21 43 54", "1 3 6", "55"),
    alg("43 65", "1 2 3 5", "66"),
    alg("43 54", "1 2 3 6", "55"),
    alg("65", "1 2 3 4 5", "66"),
    alg("", "1 2 3 4 5 6", "66"),
];

/// The one that a control at `number` picks, from 1.
pub fn at(number: f64) -> &'static Algorithm {
    let last = ALGORITHMS.len() as f64;
    &ALGORITHMS[number.round().clamp(1.0, last) as usize - 1]
}
