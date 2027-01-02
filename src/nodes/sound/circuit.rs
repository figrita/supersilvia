// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a [`dirt`](super::dirt) and an [`amp`](super::amp) are worked out with: circuits, from the parts on their
//! schematics, four times as often as a sound is heard.
//!
//! - [`Over`] runs what bends a sound at [`RATE`]. What is bent has tones over what was there, and those over
//!   half the rate come back as tones that belong to nothing. At four times the rate most of them are where the
//!   way back down takes them out.
//! - [`Net`] is a circuit of resistors, capacitors and op-amps, as a few sums a sample.
//! - [`Diodes`] are two diodes head to tail, which are what clips in most pedals.
//!
//! A capacitor is the trapezoid rule's: a resistor and what it holds.

use super::ladder::hushed;
use crate::audio::engine::{SECOND, wave};
use std::sync::LazyLock;

/// How many times as often.
pub const TIMES: usize = 4;
pub const RATE: f64 = SECOND * TIMES as f64;

/// e to the `x`, to some 8 digits, and quick.
#[inline]
pub fn exp(x: f64) -> f64 {
    use std::f64::consts::{LN_2, LOG2_E};
    // Adding this leaves only the whole part, rounded, and taking it away gives that back.
    const WHOLE: f64 = 6_755_399_441_055_744.0;
    let x = x.clamp(-600.0, 600.0);
    let whole = (x * LOG2_E + WHOLE) - WHOLE;
    let a = x - whole * LN_2;
    let series = [
        1.0 / 5040.0,
        1.0 / 720.0,
        1.0 / 120.0,
        1.0 / 24.0,
        1.0 / 6.0,
        0.5,
        1.0,
        1.0,
    ];
    let sum = series.iter().fold(0.0, |sum, c| sum * a + c);
    sum * f64::from_bits(((1023 + whole as i64) as u64) << 52)
}

/// A filter that leaves the lower half and is flat in it, as the half of its steps that are not nought: `T` of
/// them, every second one of `2 T - 1`.
type Taps<const T: usize> = [f64; T];

fn half<const T: usize>() -> Taps<T> {
    /// What holds the ends of it down by 80 dB.
    const BETA: f64 = 7.86;
    let bessel = |x: f64| {
        let (mut term, mut sum) = (1.0, 1.0);
        for n in 1..40 {
            term *= (x / (2.0 * f64::from(n))).powi(2);
            sum += term;
        }
        sum
    };
    let middle = (T - 1) as f64;
    let mut taps = std::array::from_fn(|i| {
        let off = 2.0 * i as f64 - middle;
        let window = bessel(BETA * (1.0 - (off / (middle + 1.0)).powi(2)).sqrt()) / bessel(BETA);
        wave::sin(off / 4.0) / (std::f64::consts::PI * off) * window
    });
    // All of them and the middle one, which is a half, are 1.
    let sum: f64 = taps.iter().sum();
    for tap in &mut taps {
        *tap *= 0.5 / sum;
    }
    taps
}

/// From 48 to 96 thousand a second, flat to 20 kHz, and from there to twice that.
static FIRST: LazyLock<Taps<32>> = LazyLock::new(half);
static SECOND_HALF: LazyLock<Taps<10>> = LazyLock::new(half);

/// The last `T` samples, in a row, each written twice.
#[derive(Clone)]
struct Row<const T: usize> {
    samples: [[f64; T]; 2],
    at: usize,
}

impl<const T: usize> Row<T> {
    const NEW: Self = Self {
        samples: [[0.0; T]; 2],
        at: 0,
    };

    #[inline]
    fn write(&mut self, x: f64) {
        self.at = if self.at == 0 { T - 1 } else { self.at - 1 };
        self.samples[0][self.at] = x;
        self.samples[1][self.at] = x;
    }

    /// `back` samples ago, 0 being the last.
    #[inline]
    fn read(&self, back: usize) -> f64 {
        self.samples.as_flattened()[self.at + back]
    }

    #[inline]
    fn through(&self, taps: &Taps<T>) -> f64 {
        let row = &self.samples.as_flattened()[self.at..self.at + T];
        row.iter().zip(taps).map(|(x, tap)| x * tap).sum()
    }
}

/// One doubling, up and down again.
#[derive(Clone)]
struct Twice<const T: usize> {
    up: Row<T>,
    even: Row<T>,
    odd: Row<T>,
}

impl<const T: usize> Twice<T> {
    const NEW: Self = Self {
        up: Row::NEW,
        even: Row::NEW,
        odd: Row::NEW,
    };

    #[inline]
    fn up(&mut self, taps: &Taps<T>, x: f64) -> [f64; 2] {
        self.up.write(x);
        [2.0 * self.up.through(taps), self.up.read(T / 2 - 1)]
    }

    #[inline]
    fn down(&mut self, taps: &Taps<T>, [even, odd]: [f64; 2]) -> f64 {
        let middle = self.odd.read(T / 2 - 1);
        self.even.write(even);
        self.odd.write(odd);
        0.5 * middle + self.even.through(taps)
    }
}

/// How late [`Over`] is, in samples: three quarters of a millisecond.
pub const LATE: usize = 36;

/// Something done to a sound at [`RATE`].
#[derive(Clone)]
pub struct Over {
    first: Twice<32>,
    second: Twice<10>,
    /// One more at twice the rate, so that all of it is late by whole samples.
    held: f64,
}

impl Over {
    pub fn new() -> Self {
        Self {
            first: Twice::NEW,
            second: Twice::NEW,
            held: 0.0,
        }
    }

    #[inline]
    pub fn step(&mut self, x: f64, mut bends: impl FnMut(f64) -> f64) -> f64 {
        let (first, second) = (&*FIRST, &*SECOND_HALF);
        let two = self.first.up(first, x).map(|x| {
            let four = self.second.up(second, x).map(&mut bends);
            self.second.down(second, four)
        });
        let was = std::mem::replace(&mut self.held, two[1]);
        self.first.down(first, [was, two[0]])
    }
}

/// A part, between the nodes it is soldered to. Node 0 is ground and node 1 is where the sound comes in.
#[derive(Clone, Copy)]
pub enum Part {
    Ohms(usize, usize, f64),
    Farads(usize, usize, f64),
    /// An op-amp that holds its two inputs level: in, the other in, and out.
    Op(usize, usize, usize),
    /// One that is only so quick: a gain of 1 at this many Hz, 10 at a tenth of it. It is a capacitor too, after
    /// those before it.
    Slow(usize, usize, usize, f64),
}

/// The most nodes past ground and the way in, op-amps counted as one each, and so the most sums at once.
const MOST: usize = 8;

/// A circuit with `C` capacitors, as worked out for where its knobs are.
#[derive(Clone, Copy)]
pub struct Net<const C: usize> {
    /// What each capacitor has across it, from what each holds and from what comes in.
    across: [[f64; C]; C],
    from: [f64; C],
    /// What goes out, from the same.
    out: [f64; C],
    straight: f64,
    /// What a capacitor is as a resistor, in parts of an ohm.
    goes: [f64; C],
}

/// The capacitor in a slow op-amp, in farads.
const LARGE: f64 = 1e-3;

/// A resistor of none at all is a wire, and this is near enough.
const WIRE: f64 = 1.0;

impl<const C: usize> Net<C> {
    /// The circuit of these parts, heard at node `out`.
    pub fn new(parts: &[Part], out: usize) -> Self {
        // A row a node: what flows out of it by each other, and what flows in from each source, which are what the
        // capacitors hold and, last, the sound.
        let mut rows = [[0.0; MOST]; MOST];
        let mut flows = [[0.0; MOST + 1]; MOST];
        let (mut goes, mut ends) = ([0.0; C], [(0, 0); C]);
        let (mut caps, mut size) = (0, 0);
        let nodes = parts.iter().map(|part| match *part {
            Part::Ohms(a, b, _) | Part::Farads(a, b, _) => a.max(b),
            Part::Op(a, b, c) | Part::Slow(a, b, c, _) => a.max(b).max(c),
        });
        let nodes = nodes.max().unwrap_or(1);
        size += nodes - 1;
        for part in parts {
            let part = match *part {
                Part::Slow(plus, minus, out, hertz) => {
                    // What is between its inputs fills a capacitor, one so large that nothing else does.
                    let by = std::f64::consts::TAU * hertz * LARGE;
                    for (node, sign) in [(plus, -by), (minus, by)] {
                        match node {
                            0 => {}
                            1 => flows[out - 2][MOST] -= sign,
                            _ => rows[out - 2][node - 2] += sign,
                        }
                    }
                    Part::Farads(out, 0, LARGE)
                }
                part => part,
            };
            let (a, b, by) = match part {
                Part::Ohms(a, b, ohms) => (a, b, 1.0 / ohms.max(WIRE)),
                Part::Farads(a, b, farads) => {
                    let by = 2.0 * farads * RATE;
                    (goes[caps], ends[caps]) = (by, (a, b));
                    for (node, sign) in [(a, 1.0), (b, -1.0)] {
                        if node > 1 {
                            flows[node - 2][caps] += sign;
                        }
                    }
                    caps += 1;
                    (a, b, by)
                }
                Part::Op(plus, minus, out) => {
                    // What it gives is whatever it takes to hold the two level.
                    for (node, sign) in [(plus, 1.0), (minus, -1.0)] {
                        match node {
                            0 => {}
                            1 => flows[size][MOST] -= sign,
                            _ => rows[size][node - 2] += sign,
                        }
                    }
                    rows[out - 2][size] = 1.0;
                    size += 1;
                    continue;
                }
                Part::Slow(..) => continue,
            };
            for (here, there) in [(a, b), (b, a)] {
                if here < 2 {
                    continue;
                }
                rows[here - 2][here - 2] += by;
                match there {
                    0 => {}
                    1 => flows[here - 2][MOST] += by,
                    _ => rows[here - 2][there - 2] -= by,
                }
            }
        }
        assert!(caps == C && size <= MOST, "{caps} capacitors, {size} nodes");
        solved(&mut rows, &mut flows, size);
        let node = |node: usize, source: usize| match node {
            0 => 0.0,
            1 => f64::from(u8::from(source == MOST)),
            _ => flows[node - 2][source],
        };
        let between = |(a, b): (usize, usize), source| node(a, source) - node(b, source);
        Self {
            across: std::array::from_fn(|i| std::array::from_fn(|j| between(ends[i], j))),
            from: std::array::from_fn(|i| between(ends[i], MOST)),
            out: std::array::from_fn(|i| node(out, i)),
            straight: node(out, MOST),
            goes,
        }
    }

    #[inline]
    pub fn step(&self, held: &mut [f64; C], x: f64) -> f64 {
        let sum = |by: &[f64; C], straight: f64| {
            let all = by.iter().zip(&*held).map(|(by, held)| by * held);
            x * straight + all.sum::<f64>()
        };
        let out = sum(&self.out, self.straight);
        let across: [f64; C] = std::array::from_fn(|i| sum(&self.across[i], self.from[i]));
        for i in 0..C {
            held[i] = hushed(2.0 * self.goes[i] * across[i] - held[i]);
        }
        out
    }
}

/// Every source's share at every node, in place, by elimination with the largest first.
fn solved(rows: &mut [[f64; MOST]; MOST], flows: &mut [[f64; MOST + 1]; MOST], size: usize) {
    for at in 0..size {
        let largest = (at..size).max_by(|a, b| rows[*a][at].abs().total_cmp(&rows[*b][at].abs()));
        let largest = largest.unwrap_or(at);
        rows.swap(at, largest);
        flows.swap(at, largest);
        let (row, flow) = (rows[at], flows[at]);
        for other in (0..size).filter(|other| *other != at) {
            let by = rows[other][at] / row[at];
            if by != 0.0 {
                for (v, of) in rows[other].iter_mut().zip(row) {
                    *v -= by * of;
                }
                for (v, of) in flows[other].iter_mut().zip(flow) {
                    *v -= by * of;
                }
            }
        }
    }
    for at in 0..size {
        let by = rows[at][at];
        for v in &mut flows[at] {
            *v /= by;
        }
    }
}

/// Two diodes head to tail: how much leaks through one, in amperes, and how many volts it takes to let e times as
/// much through.
#[derive(Clone, Copy)]
pub struct Diodes {
    pub leaks: f64,
    pub volts: f64,
}

/// A small silicon one, 1N4148 or 1N914.
pub const SILICON: Diodes = Diodes {
    leaks: 2.52e-9,
    volts: 0.0453,
};

impl Diodes {
    /// The volts over them beside a resistor, `by` amperes a volt, where `flows` amperes go through the two. `was`
    /// is what it last was.
    #[inline]
    pub fn across(self, flows: f64, by: f64, was: f64) -> f64 {
        let Self { leaks, volts } = self;
        let mut at = was;
        for _ in 0..12 {
            let up = exp(at / volts);
            let (over, slope) = (leaks * (up - 1.0 / up), leaks / volts * (up + 1.0 / up));
            let mut to = at + (flows - by * at - over) / (by + slope);
            if (to - at).abs() > 0.5 * volts {
                // From far off it would be long on its way, and no further than all of it through the one is.
                let most = volts * wave::log2(1.0 + flows.abs() / leaks) * std::f64::consts::LN_2;
                to = to.clamp(-most, most);
            }
            let moved = (to - at).abs();
            at = to;
            if moved < 1e-7 {
                break;
            }
        }
        at
    }
}

/// An op-amp or a transistor with two diodes from its out to its in: what comes in goes by a resistor and a
/// capacitor, and back by a resistor, a capacitor and the diodes.
#[derive(Clone, Copy)]
pub struct Stage {
    pub ohms: f64,
    pub farads: f64,
    pub back: f64,
    pub back_farads: f64,
    pub diodes: Diodes,
}

#[derive(Clone, Copy, Default)]
pub struct Staged {
    into: f64,
    back: f64,
    volts: f64,
}

impl Stage {
    /// The volts over the diodes.
    #[inline]
    pub fn step(&self, s: &mut Staged, x: f64) -> f64 {
        let slow = 1.0 / (2.0 * self.farads * RATE);
        let flows = (x - s.into) / (self.ohms + slow);
        s.into = hushed(s.into + 2.0 * slow * flows);
        let goes = 2.0 * self.back_farads * RATE;
        let volts = self
            .diodes
            .across(flows + s.back, goes + 1.0 / self.back, s.volts);
        s.back = hushed(2.0 * goes * volts - s.back);
        s.volts = volts;
        volts
    }
}

/// How much of the way what is under a corner goes in a sample at [`RATE`].
pub fn corner(hertz: f64) -> f64 {
    1.0 - wave::exp(-std::f64::consts::TAU * hertz / RATE)
}

/// What is under a corner, 6 dB an octave.
#[derive(Clone, Copy, Default)]
pub struct Under(pub f64);

impl Under {
    #[inline]
    pub fn step(&mut self, by: f64, x: f64) -> f64 {
        self.0 = hushed(self.0 + (x - self.0) * by);
        self.0
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// How much louder or quieter a net is at a pitch, in dB, by playing it a sine.
    pub fn at<const C: usize>(net: &Net<C>, pitch: f64) -> f64 {
        let (mut held, mut a, mut b) = ([0.0; C], 0.0, 0.0);
        // Whole waves of it, once it has settled.
        let long = (RATE / pitch * (pitch / 10.0).ceil()).round() as usize;
        let settles = (RATE * 0.5) as usize;
        for i in 0..settles + long {
            let turns = i as f64 * pitch / RATE;
            let y = net.step(&mut held, wave::sin(turns));
            if i >= settles {
                a += y * wave::sin(turns);
                b += y * wave::cos(turns);
            }
        }
        20.0 * (2.0 * a.hypot(b) / long as f64).log10()
    }

    #[test]
    fn exp_is_exp() {
        for i in -3000..3000 {
            let x = f64::from(i) * 0.01;
            assert!((exp(x) / x.exp() - 1.0).abs() < 2e-8, "{x}");
        }
    }

    /// Up and down again is the sound itself, as late as it says, and flat to 20 kHz.
    #[test]
    fn over_leaves_a_sound_alone() {
        for pitch in [50.0, 1000.0, 10_000.0, 19_000.0] {
            let mut over = Over::new();
            for i in 0..4000 {
                let sine = |i: usize| wave::sin(i as f64 * pitch / SECOND);
                let y = over.step(sine(i), |x| x);
                if i > 200 {
                    assert!((y - sine(i - LATE)).abs() < 2e-3, "{pitch} {i}");
                }
            }
        }
    }

    /// What is made over the half of the rate is gone on the way down.
    #[test]
    fn over_takes_out_what_would_come_back() {
        for pitch in [30_000.0, 50_000.0, 70_000.0, 90_000.0] {
            let (mut over, mut i, mut most) = (Over::new(), 0, 0.0f64);
            for n in 0..4000 {
                let y = over.step(0.0, |_| {
                    i += 1;
                    wave::sin(f64::from(i) * pitch / RATE)
                });
                if n > 200 {
                    most = most.max(y.abs());
                }
            }
            assert!(most < 2e-3, "{pitch}: {most}");
        }
    }

    /// A resistor and a capacitor are 3 dB down at their corner, and an op-amp with two resistors is their ratio.
    #[test]
    fn a_net_is_its_parts() {
        let ohms = 1.0 / (std::f64::consts::TAU * 1000.0 * 1e-8);
        let low = Net::<1>::new(&[Part::Ohms(1, 2, ohms), Part::Farads(2, 0, 1e-8)], 2);
        assert!((at(&low, 1000.0) + 3.01).abs() < 0.02);
        assert!((at(&low, 10_000.0) + 20.04).abs() < 0.3);
        let parts = [
            Part::Op(1, 2, 3),
            Part::Ohms(2, 0, 1000.0),
            Part::Ohms(3, 2, 9000.0),
        ];
        let loud = Net::<0>::new(&parts, 3);
        assert!((loud.step(&mut [], 0.1) - 1.0).abs() < 1e-9);
    }

    /// Diodes stand where what goes in goes out again, from wherever they were.
    #[test]
    fn diodes_balance() {
        for flows in [-1e-2, -1e-5, 0.0, 1e-9, 1e-6, 1e-3, 1e-1] {
            for by in [1e-6, 1e-3] {
                for was in [-0.7, 0.0, 0.7] {
                    let v = SILICON.across(flows, by, was);
                    let out = by * v + 2.0 * SILICON.leaks * (v / SILICON.volts).sinh();
                    assert!(
                        (out - flows).abs() < 1e-9 + 1e-4 * flows.abs(),
                        "{flows} {by} {was}: {v}"
                    );
                }
            }
        }
    }
}
