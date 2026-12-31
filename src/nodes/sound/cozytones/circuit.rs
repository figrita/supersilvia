// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a Cozy Tones' chip plays through: the filter and the output it always had, and what is wrong
//! with an old one, which is a flat battery, a torn speaker and a dirty board.
//!
//! The filter is fitted to how the keyboard sounds. The three faults are made up, by ear, and each is
//! nothing at all at 0.

use super::super::hiss::Dice;
use super::super::ladder::hushed;
use super::chip::Waves;
use crate::audio::engine::{SECOND, wave};

/// How much of what is over and under a few Hz comes through: a high pass, a low pass, and a second
/// one of 12 dB with a peak.
#[derive(Debug, Clone, Copy)]
pub struct Shape {
    pub gain: f64,
    pub low: f64,
    pub high: f64,
    pub second: (f64, f64),
}

/// A filter of 12 dB as Andrew Simper solves it, by the trapezoid rule.
#[derive(Clone, Copy, Default)]
struct Pair([f64; 2]);

/// How it is set: how far it goes, and how much it is held back.
#[derive(Clone, Copy)]
struct Tuned {
    g: f64,
    k: f64,
}

impl Tuned {
    fn new(hertz: f64, q: f64) -> Self {
        let turn = hertz.min(0.45 * SECOND) / SECOND / 2.0;
        Self {
            g: wave::sin(turn) / wave::cos(turn),
            k: 1.0 / q,
        }
    }
}

impl Pair {
    /// What is under, about and over where it is tuned.
    #[inline]
    fn step(&mut self, set: Tuned, x: f64) -> [f64; 3] {
        let Tuned { g, k } = set;
        let [a, b] = self.0;
        let c = 1.0 / (1.0 + g * (g + k));
        let v = x - b;
        let band = c * (a + g * v);
        let low = b + g * band;
        self.0 = [hushed(2.0 * band - a), hushed(2.0 * low - b)];
        [low, band, x - k * band - low]
    }
}

/// How much of the way a filter of 6 dB goes in a sample.
fn goes(hertz: f64) -> f64 {
    wave::toward(1.0 / (std::f64::consts::TAU * hertz))
}

/// [`Shape`] as it is worked out.
pub struct Filter {
    gain: f64,
    low: f64,
    high: f64,
    second: Tuned,
}

#[derive(Clone, Copy, Default)]
pub struct Filtered {
    low: f64,
    high: f64,
    second: Pair,
}

impl Filter {
    pub fn new(shape: &Shape) -> Self {
        Self {
            gain: shape.gain,
            low: goes(shape.low),
            high: goes(shape.high),
            second: Tuned::new(shape.second.0, shape.second.1),
        }
    }

    #[inline]
    pub fn step(&self, s: &mut Filtered, x: f64) -> f64 {
        s.low = hushed(s.low + (x - s.low) * self.low);
        s.high = hushed(s.high + (x - s.low - s.high) * self.high);
        s.second.step(self.second, s.high)[0] * self.gain
    }
}

/// A battery that is nearly out, as the amplifier feels it. What it plays pulls the voltage down, and with
/// it how loud it can be and where it is flat against its rails. So a note comes out whole, the
/// battery gives way under it, and it swells back as the note goes.
///
/// The chip and its clock are not on it: they need so little that they run as ever, so **the pitch
/// does not move**.
#[derive(Clone, Copy)]
pub struct Battery {
    /// 1 is a new one, or one that nothing pulls on.
    pub volts: f64,
}

impl Battery {
    pub const NEW: Self = Self { volts: 1.0 };

    /// How long it takes to give way and to come back, in seconds.
    const GIVES: f64 = 0.045;
    const BACK: f64 = 0.35;
    /// How loud a sound is that pulls as far as it goes, and how far that is.
    const PULLS: f64 = 0.45;
    const DOWN: f64 = 0.7;
    /// Where the rails of a flat one are while nothing pulls on it.
    const RAIL: f64 = 0.55;

    /// `x` through the amplifier, and what that took out of the battery.
    #[inline]
    pub fn step(&mut self, flat: f64, x: f64) -> f64 {
        if flat <= 0.0 {
            *self = Self::NEW;
            return x;
        }
        let loud = x * self.volts;
        // The fuller it is the further off its rails are.
        let bent = loud * flat / (Self::RAIL * self.volts);
        let out = loud / (1.0 + bent * bent).sqrt();
        let pulls = (x.abs() / Self::PULLS).min(1.0);
        let to = 1.0 - flat * Self::DOWN * pulls;
        let by = if to < self.volts {
            1.0 / (Self::GIVES * SECOND)
        } else {
            1.0 / (Self::BACK * SECOND)
        };
        self.volts += (to - self.volts) * by;
        out
    }
}

/// A small speaker in a plastic case, with a cone that has come loose.
#[derive(Clone, Copy, Default)]
pub struct Speaker {
    under: Pair,
    over: Pair,
    case: Pair,
    cone: f64,
    buzz: Pair,
}

/// How a [`Speaker`] is set, which is worked out again as its knob moves.
#[derive(Clone, Copy)]
pub struct Torn {
    bad: f64,
    /// How hard the cone is driven, and what brings it back to about as loud as it went in.
    push: f64,
    back: f64,
    under: Tuned,
    over: Tuned,
    case: Tuned,
    buzz: Tuned,
    cone: f64,
}

impl Torn {
    pub fn new(bad: f64) -> Self {
        let bad = bad.clamp(0.0, 1.0);
        let push = 1.0 + 7.0 * bad * bad;
        Self {
            bad,
            push,
            back: wave::exp2(-0.75 * wave::log2(push)),
            under: Tuned::new(120.0 + 200.0 * bad, 0.8),
            over: Tuned::new(8000.0 - 4800.0 * bad, 0.8),
            case: Tuned::new(620.0, 3.0),
            buzz: Tuned::new(2300.0, 4.0),
            cone: goes(350.0),
        }
    }

    pub fn bad(&self) -> f64 {
        self.bad
    }
}

impl Speaker {
    #[inline]
    pub fn step(&mut self, set: &Torn, x: f64) -> f64 {
        if set.bad <= 0.0 {
            return x;
        }
        let y = self.under.step(set.under, x)[2] * set.push;
        // The cone goes out further than it goes in.
        let y = if y > 0.0 {
            y / (1.0 + 0.7 * y)
        } else {
            y / (1.0 - 1.6 * y)
        };
        // It slaps against its rim where it goes far, and that rattles.
        self.cone = hushed(self.cone + (y - self.cone) * set.cone);
        let slaps = (self.cone.abs() - 0.16).max(0.0) * 6.0 * set.bad;
        let buzz = self.buzz.step(set.buzz, slaps * y.signum())[1];
        let y = y + 0.35 * self.case.step(set.case, y)[1] + buzz;
        let y = self.over.step(set.over, y)[0];
        let y = y * set.back;
        // The first of the knob goes over to it.
        let much = (set.bad * 5.0).min(1.0);
        x + (y - x) * much
    }
}

/// What gets into the sound from the rest of the board.
#[derive(Clone)]
pub struct Board {
    dice: Dice,
    /// The adapter's hum, in turns, and the scan of the keys, in steps.
    hum: f64,
    scan: f64,
}

impl Board {
    pub fn new(seed: u64) -> Self {
        Self {
            dice: Dice::new(seed),
            hum: 0.0,
            scan: 1000.0,
        }
    }

    /// `raw` is the waves of every key that sounds as the chip has them, before any envelope: what is
    /// left of a note in it is as loud at its end as it was at its beginning.
    #[inline]
    pub fn step(&mut self, dirt: f64, raw: f64) -> f64 {
        if dirt <= 0.0 {
            return 0.0;
        }
        self.hum += 60.0 / SECOND;
        self.hum -= self.hum.floor();
        let hum = wave::sin(self.hum)
            + 0.6 * wave::sin(2.0 * self.hum)
            + 0.35 * wave::sin(5.0 * self.hum);
        // The keys are looked at in eight rows, 151 times a second.
        let go = 64.0 * 151.0 / SECOND;
        self.scan += go;
        if self.scan > 64_000.0 {
            self.scan -= 63_040.0;
        }
        let scan = scan().read(self.scan, go)[0];
        let hiss = self.dice.roll();
        dirt * dirt * (0.035 * hum + 0.012 * scan + 0.016 * hiss + 0.09 * raw)
    }
}

/// A row after a row of keys, as it is on the board's wires.
fn scan() -> &'static Waves {
    static SCAN: std::sync::OnceLock<Waves> = std::sync::OnceLock::new();
    SCAN.get_or_init(|| {
        let steps = [4, -4, 0, 2, -2, 0, 8, -8, 0, 0, 1, -1, 0, 4, 0, -4];
        Waves::new(
            &[steps, steps],
            super::chip::Trick::Back,
            [super::chip::Turns::All; 2],
        )
    })
}
