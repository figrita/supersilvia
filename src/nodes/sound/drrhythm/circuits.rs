// SPDX-License-Identifier: AGPL-3.0-or-later

//! The sixteen drums, each worked out from the circuit that made it: a pulse a millisecond long into
//! what rings, or an envelope over noise or over square waves.
//!
//! **No sound here is a recording.** They are the voices of the Rhythm Composer of 1980, and what each
//! is made of was published:
//!
//! - *The service notes*, June 1981: every part's value on the schematics, how each voice works, and a
//!   table of how high, how loud and how long each is. That table is what a new node has, and
//!   `tests.rs` measures the drums against it.
//! - Kurt James Werner, Jonathan S. Abel and Julius O. Smith III, *A Physically-Informed,
//!   Circuit-Bendable, Digital Model of the Roland TR-808 Bass Drum Circuit*, DAFx-14, 2014: the bass
//!   drum's equations, and the fit of what leaks into it, which makes its pitch sink.
//! - The same, *The TR-808 Cymbal: a Physically-Informed, Circuit-Bendable, Digital Model*, ICMC and
//!   SMC 2014: the six square waves, their pitches and width, the two filters they go through, and the
//!   envelopes.
//!
//! **What rings is a bridged-T network round an amplifier**, in the drums, the rim shot and the
//! claves: `1 + k·s / (s² + 2σs + ω²)`. The notes' table says how high and how long, which are ω
//! and σ, and the parts say `k`, 1 over the resistor to ground times the capacitor at the output,
//! which is how much of the pulse becomes the note. The bass drum's is worked out in volts and
//! amperes, since what bends it is in there.
//!
//! **A length is until a drum is down to a tenth.** The notes do not say what theirs are to, and the
//! parts do: the claves' network is at a tenth in 26 ms, the rim shot's network in 11 and the snare's
//! in 51, where the table has 25, 10 and 60. The cowbell's say 80 for the table's 50, and are followed.
//!
//! **What is by ear and in no paper** is how much of one part there is beside another where the
//! schematic leaves it to a transistor: how loud the snare's noise is and how long, the clap's room
//! beside its hands, the cymbal's three bands beside one another, the noise under the toms, the
//! maracas' rise, and how far the diodes push a tom's pitch up, for which the parts give about a
//! seventh. Each says so.
//!
//! **A drum that is hit while it sounds goes on from where it is**, as a circuit does: the pulse is
//! added to what still rings, so no two hits in a roll are quite alike and none of them clicks. The
//! six square waves never stop either: where each is in its turn is worked out from the clock as a
//! drum of them is hit.

use crate::audio::engine::{SECOND, wave};
use crate::nodes::sound::hiss::Dice;
use crate::nodes::sound::tone::Shape;

/// A drum's numbers, as they are turned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turns {
    /// How many times as high as it was built.
    pub tune: f64,
    /// Seconds until it is down to a tenth.
    pub decay: f64,
    pub tone: f64,
    pub snappy: f64,
}

/// How long the machine's pulse is, in samples: 1 ms.
const PULSE: u32 = 48;

/// How many samples a drum is under [`FAINT`] before it is over.
const RESTS: u32 = 2400;
const FAINT: f64 = 2e-5;

/// What goes down to a tenth in `seconds` is down to this after a second, as a power: ln 10 over it.
fn falls(seconds: f64) -> f64 {
    std::f64::consts::LN_10 / seconds.max(1e-3)
}

/// How much is left after a sample of what goes to 1/e in `seconds`.
fn left(seconds: f64) -> f64 {
    wave::exp(-1.0 / (SECOND * seconds.max(1e-7)))
}

fn hertz(ohms: f64, farads: f64) -> f64 {
    1.0 / (std::f64::consts::TAU * ohms * farads)
}

/// The tangent of half the angle `hz` turns in a sample.
fn tuned(hz: f64) -> f64 {
    let half = hz.clamp(5.0, 21_000.0) / SECOND * 0.5;
    wave::sin(half) / wave::cos(half)
}

/// A state variable filter (Andrew Simper's), which may be tuned as it runs.
#[derive(Clone, Copy, Default)]
struct Filter {
    g: f64,
    /// 1 over its Q.
    damp: f64,
    z: [f64; 2],
}

impl Filter {
    fn at(hz: f64, q: f64) -> Self {
        let mut filter = Self::default();
        filter.tune(hz, q);
        filter
    }

    fn tune(&mut self, hz: f64, q: f64) {
        (self.g, self.damp) = (tuned(hz), 1.0 / q);
    }

    /// What is under it and what is at it. What is over it is `x − damp·band − low`.
    #[inline]
    fn next(&mut self, x: f64) -> (f64, f64) {
        let a = 1.0 / (1.0 + self.g * (self.g + self.damp));
        let rest = x - self.z[1];
        let band = a * (self.z[0] + self.g * rest);
        let low = self.z[1] + self.g * band;
        self.z = [2.0 * band - self.z[0], 2.0 * low - self.z[1]];
        (low, band)
    }

    #[inline]
    fn high(&mut self, x: f64) -> f64 {
        let (low, band) = self.next(x);
        x - self.damp * band - low
    }
}

/// A resistor and a capacitor.
#[derive(Clone, Copy, Default)]
struct Slope {
    g: f64,
    z: f64,
}

impl Slope {
    fn at(hz: f64) -> Self {
        let g = tuned(hz);
        Self {
            g: g / (1.0 + g),
            z: 0.0,
        }
    }

    #[inline]
    fn low(&mut self, x: f64) -> f64 {
        let by = (x - self.z) * self.g;
        let low = self.z + by;
        self.z = low + by;
        low
    }

    #[inline]
    fn high(&mut self, x: f64) -> f64 {
        x - self.low(x)
    }
}

/// The machine's pulse as it comes through a capacitor beside a resistor: `flat` of it as long as it
/// lasts, and the rest of each edge gone in `edge` seconds.
#[derive(Clone, Copy)]
struct Pulse {
    flat: f64,
    /// What is left of an edge after a sample, and the mean of it over one: some are over well
    /// within a sample.
    keeps: f64,
    mean: f64,
    /// A diode lets through no more of the way down than this, of a plain hit's height.
    down: f64,
    volts: f64,
    lasts: u32,
    rest: f64,
}

impl Pulse {
    fn new(flat: f64, edge: f64, down: f64) -> Self {
        let keeps = left(edge);
        Self {
            flat,
            keeps,
            mean: edge * SECOND * (1.0 - keeps),
            down,
            volts: 0.0,
            lasts: 0,
            rest: 0.0,
        }
    }

    fn hit(&mut self, volts: f64) {
        (self.volts, self.lasts) = (volts, PULSE);
        self.rest += volts * (1.0 - self.flat);
    }

    #[inline]
    fn next(&mut self) -> f64 {
        let flat = if self.lasts > 0 {
            self.volts * self.flat
        } else {
            0.0
        };
        if self.lasts == 1 {
            self.rest -= (self.volts * (1.0 - self.flat)).min(self.down);
        }
        self.lasts = self.lasts.saturating_sub(1);
        let out = flat + self.rest * self.mean;
        self.rest *= self.keeps;
        out
    }
}

/// A bridged-T network: the pulse, and the note it becomes.
#[derive(Clone, Copy)]
struct Ring {
    filter: Filter,
    /// How much of the pulse becomes the note: `k`, a second.
    takes: f64,
    /// That over ω.
    gain: f64,
}

impl Ring {
    /// The one with `ground` ohms to ground and `farads` at the output.
    fn new(ground: f64, farads: f64) -> Self {
        Self {
            filter: Filter::default(),
            takes: 1.0 / (ground * farads),
            gain: 0.0,
        }
    }

    /// `up` is how many times as high as it was built it is.
    fn tune(&mut self, hz: f64, up: f64, seconds: f64) {
        let turns = std::f64::consts::TAU * hz;
        self.filter.tune(hz, turns / (2.0 * falls(seconds)));
        self.gain = self.takes * up / turns;
    }

    #[inline]
    fn next(&mut self, x: f64) -> f64 {
        let (_, band) = self.filter.next(x);
        x + self.gain * band
    }
}

/// Something that goes down to a tenth over and over.
#[derive(Clone, Copy, Default)]
struct Fall {
    now: f64,
    keeps: f64,
}

impl Fall {
    fn over(seconds: f64) -> Self {
        Self {
            now: 0.0,
            keeps: left(1.0 / falls(seconds)),
        }
    }

    fn lasts(&mut self, seconds: f64) {
        self.keeps = left(1.0 / falls(seconds));
    }

    #[inline]
    fn next(&mut self) -> f64 {
        let now = self.now;
        self.now *= self.keeps;
        now
    }
}

/// A transistor whose envelope is its supply: what goes in throws it from one end to the other, which
/// is where the high harmonics come from. Worked out between two samples and not at them (Bilbao,
/// Esqueda, Parker and Välimäki), so that they do not fold back.
#[derive(Clone, Copy, Default)]
struct Swing {
    was: f64,
    root: f64,
}

/// The volts that throw it: a few times the 26 mV of a transistor.
const THROWS: f64 = 0.05;

impl Swing {
    #[inline]
    fn next(&mut self, volts: f64) -> f64 {
        let x = volts / THROWS;
        let root = (1.0 + x * x).sqrt();
        let out = (x + self.was) / (root + self.root.max(1.0));
        (self.was, self.root) = (x, root);
        out
    }
}

/// The bass drum's parts, in ohms and farads.
const R_167: f64 = 1e6;
const R_166: f64 = 6.8e3;
const R_165: f64 = 47e3;
const R_161: f64 = 1e6;
const R_170: f64 = 470e3;
const C_41: f64 = 15e-9;
/// The volts of a plain hit.
const PLAIN: f64 = 4.0;
/// A diode's drop.
const DIODE: f64 = 0.71;

/// The paper's equation 8: what leaks into the transistor, in amperes.
const KNEE: f64 = 14.315;
const LEAKS_FROM: f64 = -0.556;
const SLOPE: f64 = 1.4765e-5;
/// C40 beside R163, into R162: how much of the pulse comes through as long as it lasts, and how much of
/// the rest is left after a sample.
const FLAT: f64 = 4.7 / 104.7;
const KEEPS: f64 = 0.733_9;
/// What R160 and R159 leave of 15 V, which C39 has charged to and lets go through R161, and how much of
/// it is left after a sample.
const HELD: f64 = 12.4 - DIODE;
const AGAIN: f64 = 0.999_369;

/// The bass drum: one bridged-T network with its own output fed back into it, which is Decay.
///
/// For the first 6 ms a transistor takes a resistor out of the way to ground, so it rings more than
/// an octave up. As that lets go, a second pulse comes in through R161 so that the note is not lost
/// in the change. And while the network swings far under ground the same transistor leaks, so a
/// loud note is higher than a quiet one, and sinks as it dies.
#[derive(Clone, Copy)]
pub struct Bass {
    /// The volts over the network's two capacitors.
    caps: [f64; 2],
    /// Over the one the pulse comes through.
    comes: f64,
    volts: f64,
    lasts: u32,
    /// How long it is still up.
    up: u32,
    /// The second pulse.
    again: f64,
    farads: f64,
    /// How much of what comes out goes in again.
    back: f64,
    tone: Slope,
}

/// How long the transistor is held after the pulse: C38 through R156 to a diode's drop of 15 V.
const UP: u32 = PULSE + 197;

impl Bass {
    fn new() -> Self {
        Self {
            caps: [0.0; 2],
            comes: 0.0,
            volts: 0.0,
            lasts: 0,
            up: 0,
            again: 0.0,
            farads: C_41,
            back: 0.0,
            tone: Slope::default(),
        }
    }

    fn turn(&mut self, turns: &Turns) {
        // With less in both capacitors it is higher, and the feedback has the length.
        self.farads = C_41 / turns.tune;
        // σ = (2·R170 − back·R167) / (2·R167·R170·C), turned about.
        let open = 2.0 * R_170 / R_167;
        self.back = open - falls(turns.decay) * 2.0 * R_170 * self.farads;
        // C45 with R171 and the Tone pot, which stands beside R172.
        let pot = 10e3 * (1.0 - turns.tone.clamp(0.0, 1.0));
        let ohms = 220.0 + 10e3 * pot / (10e3 + pot);
        self.tone.g = Slope::at(hertz(ohms, 0.1e-6)).g;
    }

    fn hit(&mut self, volts: f64) {
        (self.volts, self.lasts, self.up) = (PLAIN * volts, PULSE, UP);
        self.again = 0.0;
    }

    /// How quickly both capacitors charge with `caps` over them, and what comes out.
    #[inline]
    fn flows(&self, caps: [f64; 2], x: f64) -> ([f64; 2], f64) {
        let middle = x - caps[0];
        let out = caps[1] + middle;
        let y = -KNEE * (middle - LEAKS_FROM);
        let leaks = if y < -20.0 {
            0.0
        } else {
            let soft = wave::log2(1.0 + wave::exp(y)) * std::f64::consts::LN_2;
            -soft * SLOPE / KNEE
        };
        let to_ground = if self.up > 0 {
            middle / R_166
        } else {
            let at = (middle / R_166 - leaks) / (1.0 / R_166 + 1.0 / R_165);
            (middle - at) / R_166
        };
        let over = (out - x) / R_167;
        let fed = (-self.back * out - middle) / R_170;
        let again = (self.again - middle) / R_161;
        let charge = to_ground - fed - again - over;
        ([over / self.farads, charge / self.farads], out)
    }

    fn next(&mut self) -> f64 {
        let on = if self.lasts > 0 { self.volts } else { 0.0 };
        self.lasts = self.lasts.saturating_sub(1);
        // A diode lets it go no further down than its drop.
        let x = (on - self.comes).max(-DIODE);
        let to = on * (1.0 - FLAT);
        let from = on - x;
        self.comes = to + (from - to) * KEEPS;

        let step = 1.0 / SECOND;
        let (first, _) = self.flows(self.caps, x);
        let half = [0, 1].map(|i| self.caps[i] + first[i] * step * 0.5);
        let (by, _) = self.flows(half, x);
        self.caps = [0, 1].map(|i| self.caps[i] + by[i] * step);
        let (_, out) = self.flows(self.caps, x);

        if self.up == 1 {
            self.again = -HELD;
        }
        self.up = self.up.saturating_sub(1);
        self.again *= AGAIN;
        self.tone.low(out)
    }
}

/// The snare drum: two networks, and noise over 2.7 kHz.
#[derive(Clone)]
pub struct Snare {
    pulses: [Pulse; 2],
    rings: [Ring; 2],
    parts: [f64; 2],
    noise: Dice,
    snaps: Fall,
    snappy: f64,
    high: Filter,
    out: Slope,
}

impl Snare {
    /// As the notes have them, low and high.
    pub const HERTZ: [f64; 2] = [238.0, 476.0];

    fn new(seed: u64) -> Self {
        Self {
            pulses: [
                // R189 beside C57 into R190; R191 into R192.
                Pulse::new(0.68 / 100.68, 4.6e-6, 1e9),
                Pulse::new(1.0, 1e-6, 1e9),
            ],
            rings: [Ring::new(680.0, 27e-9), Ring::new(2.2e3, 6.8e-9)],
            parts: [0.0; 2],
            noise: Dice::new(seed),
            snaps: Fall::default(),
            snappy: 0.0,
            // C66, C67, R201 and R202, then C69 and R205.
            high: Filter::at(2750.0, 0.73),
            out: Slope::at(589.0),
        }
    }

    fn turn(&mut self, turns: &Turns) {
        // The high one is as long beside the low one as R198·C60 is beside R197·C58.
        for (i, long) in [1.0, 0.307].into_iter().enumerate() {
            let hz = Self::HERTZ[i] * turns.tune;
            self.rings[i].tune(hz, turns.tune, turns.decay * long);
        }
        let tone = turns.tone.clamp(0.0, 1.0);
        self.parts = [1.0 - tone, tone];
        self.snappy = turns.snappy;
        // By ear: a quarter longer than the note.
        self.snaps.lasts(turns.decay * 1.25);
    }

    fn hit(&mut self, volts: f64) {
        self.pulses[0].hit(volts);
        // R192 has 26 thousandths of it.
        self.pulses[1].hit(volts * 0.026);
        self.snaps.now = volts;
    }

    fn next(&mut self) -> f64 {
        let mut out = 0.0;
        for i in 0..2 {
            out += self.rings[i].next(self.pulses[i].next()) * self.parts[i];
        }
        let noise = self.noise.roll() * self.snaps.next() * self.snappy;
        // By ear: how loud beside the note.
        out + 1.3 * self.out.high(self.high.high(noise))
    }
}

/// How a tom or a conga was built.
pub struct Skin {
    pub hertz: f64,
    /// The capacitor at the output, over which [`Ring`] says how much of the pulse is the note.
    farads: f64,
    /// The seconds an edge of the pulse lasts, and of the noise there is under a tom.
    edge: f64,
    noise: f64,
}

/// The three toms and the three congas. A tom has a second capacitor beside the first, and noise.
pub const SKINS: [Skin; 6] = [
    skin(90.0, 59e-9, 1.8e-4, 1.0),
    skin(135.0, 40e-9, 1.8e-4, 1.0),
    skin(185.0, 29e-9, 1.8e-4, 1.0),
    skin(185.0, 12e-9, 1.57e-4, 0.0),
    skin(280.0, 8.2e-9, 1.57e-4, 0.0),
    skin(400.0, 5.6e-9, 1.57e-4, 0.0),
];

const fn skin(hertz: f64, farads: f64, edge: f64, noise: f64) -> Skin {
    Skin {
        hertz,
        farads,
        edge,
        noise,
    }
}

/// A tom or a conga: one network, higher while it is loud by two diodes beside its resistor.
#[derive(Clone)]
pub struct Tom {
    skin: usize,
    pulse: Pulse,
    ring: Ring,
    /// How loud the note is, a plain hit being 1.
    loud: Fall,
    turns: Turns,
    noise: Dice,
    pink: [f64; 3],
    room: Fall,
    dull: Slope,
    thin: Slope,
}

impl Tom {
    fn new(skin: usize, seed: u64) -> Self {
        let of = &SKINS[skin];
        Self {
            skin,
            pulse: Pulse::new(0.0, of.edge, 0.18),
            ring: Ring::new(1250.0, of.farads),
            loud: Fall::default(),
            turns: Turns {
                tune: 1.0,
                decay: 0.1,
                tone: 0.0,
                snappy: 0.0,
            },
            noise: Dice::new(seed),
            pink: [0.0; 3],
            room: Fall::default(),
            // C75 with R222, and C74 with R223.
            dull: Slope::at(hertz(22e3, 18e-9)),
            thin: Slope::at(hertz(27e3, 47e-9)),
        }
    }

    fn turn(&mut self, turns: &Turns) {
        self.turns = *turns;
        self.loud.lasts(turns.decay);
        // The notes have it slightly longer than the note.
        self.room.lasts(turns.decay * 1.3);
        // The diodes begin to let go at once, and are out of the way at a third as loud. The parts give
        // about a seventh for a plain hit.
        let loud = self.loud.now;
        let bend = 1.0 + (0.15 * loud * loud).min(0.4);
        let hz = SKINS[self.skin].hertz * turns.tune * bend;
        self.ring.tune(hz, turns.tune, turns.decay);
    }

    fn hit(&mut self, volts: f64) {
        self.pulse.hit(volts);
        self.loud.now = volts;
        self.room.now = volts;
    }

    fn next(&mut self) -> f64 {
        self.loud.next();
        let note = self.ring.next(self.pulse.next());
        let amount = SKINS[self.skin].noise;
        if amount == 0.0 {
            return note;
        }
        // Pink, by Paul Kellet's three filters.
        let white = self.noise.roll();
        let [a, b, c] = &mut self.pink;
        *a = 0.997_65 * *a + white * 0.099_046;
        *b = 0.963 * *b + white * 0.296_516_4;
        *c = 0.57 * *c + white * 1.052_691_3;
        let pink = (*a + *b + *c + white * 0.1848) * 0.11;
        // By ear: how loud beside the note.
        let room = self.thin.high(self.dull.low(pink * self.room.next()));
        note + 0.9 * amount * room
    }
}

/// The rim shot: two networks into a [`Swing`].
#[derive(Clone, Copy)]
pub struct Rim {
    pulses: [Pulse; 2],
    rings: [Ring; 2],
    swing: Swing,
    env: Fall,
    high: Filter,
    out: Slope,
}

impl Rim {
    pub const HERTZ: [f64; 2] = [455.0, 1667.0];

    fn new() -> Self {
        Self {
            // C111 and C114, each through a diode that lets nothing back.
            pulses: [Pulse::new(0.0, 3.6e-4, 0.0), Pulse::new(0.0, 1.45e-5, 0.0)],
            rings: [Ring::new(5.6e3, 4.7e-9), Ring::new(1e3, 4.4e-9)],
            swing: Swing::default(),
            env: Fall::default(),
            // C121, C122, R322 and R325, then C125 and R326.
            high: Filter::at(589.0, 2.87),
            out: Slope::at(1592.0),
        }
    }

    fn turn(&mut self, turns: &Turns) {
        // Each as long as its own parts have it, beside the envelope.
        for (i, long) in [1.08, 0.55].into_iter().enumerate() {
            let hz = Self::HERTZ[i] * turns.tune;
            self.rings[i].tune(hz, turns.tune, turns.decay * long);
        }
        self.env.lasts(turns.decay * 2.0);
    }

    fn hit(&mut self, volts: f64) {
        self.pulses[0].hit(0.7 * volts);
        self.pulses[1].hit(0.93 * volts);
        self.env.now = volts;
    }

    fn next(&mut self) -> f64 {
        let low = self.rings[0].next(self.pulses[0].next());
        let high = self.rings[1].next(self.pulses[1].next());
        // R318 into R317, and R320.
        let swung = self.swing.next(0.043 * low + 0.3 * high);
        self.out.high(self.high.high(swung * self.env.next()))
    }
}

/// The claves: one network, with no envelope but its own.
#[derive(Clone, Copy)]
pub struct Claves {
    pulse: Pulse,
    ring: Ring,
}

impl Claves {
    pub const HERTZ: f64 = 2500.0;

    fn new() -> Self {
        Self {
            pulse: Pulse::new(0.0, 1.45e-5, 0.0),
            ring: Ring::new(1e3, 2.2e-9),
        }
    }
}

/// The hand clap: noise through a band, by two envelopes. One is four hands over 30 ms, each louder
/// than what is left of the last, and the other is the room.
#[derive(Clone)]
pub struct Clap {
    noise: Dice,
    band: Filter,
    thin: Slope,
    hands: f64,
    room: Fall,
    dull: Slope,
    far: Slope,
    volts: f64,
    age: u32,
}

impl Clap {
    /// When each hand is, in samples, measured off the notes' figure 13, whose fourth is at 30 ms.
    pub const HANDS: [u32; 4] = [0, 534, 1068, 1440];
    /// C128, C129, R334 and R333 beside R332.
    pub const HERTZ: f64 = 1253.0;
    /// What is left of a hand after a sample: it is at a seventh as the next one comes.
    const KEEPS: f64 = 0.996_35;

    fn new(seed: u64) -> Self {
        Self {
            noise: Dice::new(seed),
            band: Filter::at(Self::HERTZ, 1.85),
            // C150 and R378.
            thin: Slope::at(1592.0),
            hands: 0.0,
            room: Fall::default(),
            // C146 with R363, and C152 with R376.
            dull: Slope::at(884.0),
            far: Slope::at(720.0),
            volts: 0.0,
            age: u32::MAX,
        }
    }

    fn turn(&mut self, turns: &Turns) {
        self.band.tune(Self::HERTZ * turns.tune, 1.85);
        self.room.lasts(turns.decay);
    }

    fn hit(&mut self, volts: f64) {
        (self.volts, self.age) = (volts, 0);
        self.room.now = volts;
    }

    fn next(&mut self) -> f64 {
        if Self::HANDS.contains(&self.age) {
            self.hands = self.volts;
        }
        self.age = self.age.saturating_add(1);
        let (_, band) = self.band.next(self.noise.roll());
        let hands = self.thin.high(band * self.hands);
        self.hands *= Self::KEEPS;
        let room = self.far.high(self.dull.low(band * self.room.next()));
        // By ear: how loud the room is beside the hands.
        hands + 1.5 * room
    }
}

/// The maracas: noise over 10 kHz that comes up before it goes.
#[derive(Clone)]
pub struct Maracas {
    noise: Dice,
    high: Filter,
    volts: f64,
    age: u32,
    env: Fall,
}

impl Maracas {
    /// C132, C133, R339 and R340.
    pub const HERTZ: f64 = 10_625.0;
    /// By ear: how long it comes up for, in samples.
    const RISES: u32 = 240;

    fn new(seed: u64) -> Self {
        Self {
            noise: Dice::new(seed),
            high: Filter::at(Self::HERTZ, 2.27),
            volts: 0.0,
            age: Self::RISES,
            env: Fall::default(),
        }
    }

    fn hit(&mut self, volts: f64) {
        (self.volts, self.age) = (volts, 0);
    }

    fn next(&mut self) -> f64 {
        let env = if self.age < Self::RISES {
            self.age += 1;
            self.env.now += (self.volts - self.env.now) / f64::from(Self::RISES + 1 - self.age);
            self.env.now
        } else {
            self.env.next()
        };
        self.high.high(self.noise.roll() * env)
    }
}

/// The machine's six square waves, which every drum of metal is made of: what each is tuned to, in Hz.
pub const SQUARES: [f64; 6] = [205.3, 304.4, 369.6, 522.7, 540.0, 800.0];

/// How much of a turn each is up.
const WIDE: f64 = 0.4798;

/// Some of them.
#[derive(Clone, Copy)]
struct Squares<const N: usize> {
    at: [f64; N],
    go: [f64; N],
}

impl<const N: usize> Squares<N> {
    /// The last of them.
    fn new() -> Self {
        Self {
            at: [0.0; N],
            go: std::array::from_fn(|i| SQUARES[6 - N + i] / SECOND),
        }
    }

    fn tune(&mut self, up: f64) {
        for (go, hz) in self.go.iter_mut().zip(&SQUARES[6 - N..]) {
            *go = (hz * up / SECOND).min(0.25);
        }
    }

    /// Where they are at sample `now`, having never stopped.
    fn meet(&mut self, now: i64) {
        for (at, go) in self.at.iter_mut().zip(self.go) {
            let turns = now as f64 * go;
            *at = turns - turns.floor();
        }
    }

    #[inline]
    fn each(&mut self) -> [f64; N] {
        std::array::from_fn(|i| {
            let now = Shape::Pulse(WIDE).at(self.at[i], self.go[i]);
            let next = self.at[i] + self.go[i];
            self.at[i] = next - next.floor();
            now
        })
    }
}

/// All six through one of the two filters that make metal of them.
#[derive(Clone, Copy)]
struct Metal {
    slope: Slope,
    /// R59 over R55, or R57 over R52.
    gain: f64,
    band: Filter,
}

impl Metal {
    pub const LOW: f64 = 3454.0;
    pub const HIGH: f64 = 7117.0;

    fn low() -> Self {
        Self {
            slope: Slope::at(1461.0),
            gain: 82.0 / 33.0,
            band: Filter::at(Self::LOW, 6.05),
        }
    }

    fn high() -> Self {
        Self {
            slope: Slope::at(7234.0),
            gain: 82.0 / 22.0,
            band: Filter::at(Self::HIGH, 6.05),
        }
    }

    #[inline]
    fn next(&mut self, volts: f64) -> f64 {
        let x = self.gain * self.slope.high(volts);
        let (low, band) = self.band.next(x);
        low + self.band.damp * band
    }
}

/// The volts of one square where all six meet: 5 through 120 kΩ into R53, either side of the middle.
const MEET: f64 = 0.0198;

fn meet(squares: &mut Squares<6>) -> f64 {
    squares.each().iter().sum::<f64>() * MEET
}

/// The cowbell: the two highest squares, each let through by the same envelope, into a filter that
/// rings at 861 Hz.
#[derive(Clone, Copy)]
pub struct Cowbell {
    squares: Squares<2>,
    /// The capacitor that is charged at once, and the one behind R82 it goes into.
    envs: [Fall; 2],
    high: Filter,
    dull: Slope,
}

impl Cowbell {
    fn new() -> Self {
        Self {
            squares: Squares::new(),
            envs: [Fall::default(); 2],
            high: Filter::default(),
            // C30 and R26.
            dull: Slope::at(7234.0),
        }
    }

    fn turn(&mut self, turns: &Turns) {
        self.squares.tune(turns.tune);
        // C28, C29, R24 and R25, with C30 and C31 on them.
        self.high.tune(861.0 * turns.tune, 4.7);
        // C9 with R82, C34, R28 and R29: 0.83 of it goes in 7.9 ms and the rest in 99, which has
        // what comes out at a tenth in 80.
        for (env, long) in self.envs.iter_mut().zip([0.228, 2.85]) {
            env.lasts(turns.decay * long);
        }
    }

    fn hit(&mut self, volts: f64, now: i64) {
        self.squares.meet(now);
        self.envs[0].now = 0.828 * volts;
        self.envs[1].now = 0.172 * volts;
    }

    fn next(&mut self) -> f64 {
        let both: f64 = self.squares.each().iter().sum();
        let env = self.envs[0].next() + self.envs[1].next();
        self.dull.low(self.high.high(both * env))
    }
}

/// The cymbal: metal in three bands, each with an envelope of its own. The highest is over first, the
/// middle one comes up in 8 ms, and the lowest comes up in 29 and is what Decay has.
#[derive(Clone, Copy)]
pub struct Cymbal {
    squares: Squares<6>,
    low: Metal,
    high: Metal,
    swings: [Swing; 3],
    /// C38 and what C37 has behind it.
    first: [Fall; 2],
    /// C40, and how far C39 has come after it.
    middle: Fall,
    comes: f64,
    /// C41, and how far C45 has come after it.
    long: Fall,
    rises: f64,
    outs: [Filter; 3],
    edge: Slope,
    dull: Slope,
    parts: [f64; 3],
}

impl Cymbal {
    fn new() -> Self {
        Self {
            squares: Squares::new(),
            low: Metal::low(),
            high: Metal::high(),
            swings: [Swing::default(); 3],
            first: [Fall::over(0.027), Fall::over(0.371)],
            middle: Fall::over(0.23),
            comes: 0.0,
            long: Fall::default(),
            rises: 0.0,
            outs: [
                // C48, C59, R124 and R127; C51, C52, R107 and R113; C53, C54, R108 and R109, with C49
                // and R106 before it.
                Filter::at(2498.0, 0.965),
                Filter::at(8842.0, 1.0),
                Filter::at(8842.0, 2.0),
            ],
            edge: Slope::at(7092.0),
            // C57 with R123 beside R121.
            dull: Slope::at(5300.0),
            parts: [0.0; 3],
        }
    }

    fn turn(&mut self, turns: &Turns) {
        self.squares.tune(turns.tune);
        // The others are louder at first, so the whole is over sooner than this one.
        self.long.lasts(turns.decay * 1.15);
        // The Tone pot: 20 kΩ with its middle to ground, one end at the highest band and the other at
        // the lower two.
        let beside = |a: f64, b: f64| a * b / (a + b);
        let tone = turns.tone.clamp(0.0, 1.0);
        let up = beside(20.0 * tone + 1e-3, 22.0);
        let down = beside(2.2 + 20.0 * (1.0 - tone), 15.0);
        self.parts = [
            down / (down + 110.0) / 15.0,
            2.0 * down / (down + 10.0) / 15.0,
            2.77 * up / (up + 22.0) / 22.0,
        ];
    }

    fn hit(&mut self, volts: f64, now: i64) {
        self.squares.meet(now);
        self.first[0].now = 0.817 * volts;
        self.first[1].now = 0.183 * volts;
        self.middle.now = volts;
        self.long.now = volts;
    }

    fn next(&mut self) -> f64 {
        let metal = meet(&mut self.squares);
        let (low, high) = (self.low.next(metal), self.high.next(metal));
        let long = self.long.next();
        self.comes += (self.middle.next() - self.comes) * 0.002_67;
        self.rises += (long - self.rises) * 0.000_72;
        // By ear: how loud each is beside the others, which has the whole nearly as long as the
        // notes do.
        let envs = [
            1.6 * self.rises,
            0.3 * self.comes + 0.6 * long,
            0.4 * (self.first[0].next() + self.first[1].next()),
        ];
        let [a, b, c] = std::array::from_fn(|i| {
            let x = if i == 0 { low } else { high };
            self.swings[i].next(x) * envs[i]
        });
        let bands = [
            self.dull.low(self.outs[0].high(a)),
            self.outs[1].high(b),
            self.outs[2].high(self.edge.high(c)),
        ];
        bands.iter().zip(self.parts).map(|(v, part)| v * part).sum()
    }
}

/// A hi-hat: the high metal, let through by an envelope and over a high pass.
#[derive(Clone, Copy)]
pub struct Hat {
    squares: Squares<6>,
    metal: Metal,
    swing: Swing,
    env: f64,
    /// What it keeps in a sample while it is let ring, and then as it is let out.
    keeps: [f64; 2],
    /// How long it is let ring, and how much of that is left.
    rings: u32,
    age: u32,
    high: Filter,
    out: Slope,
}

/// C62 with R139, and with R134 beside it: what an open hat goes by, and what lets it out.
const OPEN: f64 = 0.47;
const SHUTS: f64 = 0.0427;

impl Hat {
    /// `corners` are of the filter after it: Q26's or Q31's, and of the capacitor after that.
    fn new(corners: [f64; 2]) -> Self {
        Self {
            squares: Squares::new(),
            metal: Metal::high(),
            swing: Swing::default(),
            env: 0.0,
            keeps: [1.0; 2],
            rings: 0,
            age: u32::MAX,
            high: Filter::at(corners[0], 2.51),
            out: Slope::at(corners[1]),
        }
    }

    /// The open one rings by one resistor until another is put beside it, which is what Decay moves.
    /// Where that is not enough it is the one or the other alone.
    fn turn_open(&mut self, turns: &Turns) {
        self.squares.tune(turns.tune);
        let own = left(1.0 / falls(turns.decay));
        // ln 10 = rings / OPEN + (decay − rings) / SHUTS.
        let ln = std::f64::consts::LN_10;
        let rings = (turns.decay / SHUTS - ln) / (1.0 / SHUTS - 1.0 / OPEN);
        if rings <= 0.0 {
            self.keeps = [own; 2];
            self.rings = 0;
        } else if rings >= turns.decay {
            self.keeps = [own, left(SHUTS)];
            self.rings = u32::MAX;
        } else {
            self.keeps = [left(OPEN), left(SHUTS)];
            self.rings = (rings * SECOND) as u32;
        }
    }

    fn turn_closed(&mut self, turns: &Turns) {
        self.squares.tune(turns.tune);
        self.keeps = [left(1.0 / falls(turns.decay)); 2];
    }

    fn hit(&mut self, volts: f64, now: i64) {
        self.squares.meet(now);
        (self.env, self.age) = (volts, 0);
    }

    /// The closed one was hit: this one is let out.
    fn shut(&mut self) {
        self.age = u32::MAX;
    }

    fn next(&mut self) -> f64 {
        let metal = self.metal.next(meet(&mut self.squares));
        let out = self.swing.next(metal) * self.env;
        let is_out = self.age == u32::MAX || self.age >= self.rings;
        self.env *= self.keeps[usize::from(is_out)];
        self.age = self.age.saturating_add(1);
        self.out.high(self.high.high(out))
    }
}

/// How many drums there are, and the place of each.
pub const DRUMS: usize = 16;
pub const BASS: usize = 0;
pub const SNARE: usize = 1;
/// The first of the three toms, and of the three congas after them.
pub const TOMS: usize = 2;
pub const RIM: usize = 8;
pub const CLAVES: usize = 9;
pub const CLAP: usize = 10;
pub const MARACAS: usize = 11;
pub const COWBELL: usize = 12;
pub const CYMBAL: usize = 13;
pub const OPEN_HAT: usize = 14;
pub const CLOSED_HAT: usize = 15;

/// How loud the notes have each drum, plain and with a full accent, in volts from top to bottom. The
/// clap's two are printed the other way round there.
pub const VOLTS: [(f64, f64); DRUMS] = [
    (3.5, 10.0),
    (3.0, 10.0),
    (3.5, 12.0),
    (3.0, 11.0),
    (3.5, 12.0),
    (3.5, 12.0),
    (3.0, 10.0),
    (3.5, 12.0),
    (3.0, 10.0),
    (2.5, 8.0),
    (2.0, 6.0),
    (3.0, 5.0),
    (3.5, 12.0),
    (3.5, 7.0),
    (3.5, 7.0),
    (3.0, 6.0),
];

/// What brings each circuit to those volts, 3.5 of them being 1 from top to bottom, so that a plain bass
/// drum comes to a half.
const TRIMS: [f64; DRUMS] = [
    0.1254, 0.3493, 0.2312, 0.1360, 0.1134, 0.0521, 0.0282, 0.0219, 0.2737, 0.0583, 0.5784, 0.2761,
    0.1237, 12.92, 0.3622, 0.9936,
];

#[derive(Clone)]
enum Kind {
    Bass(Bass),
    Snare(Snare),
    Tom(Tom),
    Rim(Rim),
    Claves(Claves),
    Clap(Clap),
    Maracas(Maracas),
    Cowbell(Cowbell),
    Cymbal(Cymbal),
    Open(Hat),
    Closed(Hat),
}

impl Kind {
    fn new(place: usize, seed: u64) -> Self {
        let seed = seed.wrapping_mul(DRUMS as u64) + place as u64;
        match place {
            BASS => Self::Bass(Bass::new()),
            SNARE => Self::Snare(Snare::new(seed)),
            RIM => Self::Rim(Rim::new()),
            CLAVES => Self::Claves(Claves::new()),
            CLAP => Self::Clap(Clap::new(seed)),
            MARACAS => Self::Maracas(Maracas::new(seed)),
            COWBELL => Self::Cowbell(Cowbell::new()),
            CYMBAL => Self::Cymbal(Cymbal::new()),
            // C66, C68, R146 and R147, then C80 and R160.
            OPEN_HAT => Self::Open(Hat::new([7831.0, 8683.0])),
            // C72, C73, R153 and R155, then C74 and R162.
            CLOSED_HAT => Self::Closed(Hat::new([11_746.0, 10_261.0])),
            tom => Self::Tom(Tom::new(tom - TOMS, seed)),
        }
    }
}

/// One drum, which is nothing to work out while it is silent.
#[derive(Clone)]
pub struct Drum {
    place: usize,
    seed: u64,
    kind: Kind,
    turned: Option<Turns>,
    sounds: bool,
    faint: u32,
}

impl Drum {
    pub fn new(place: usize, seed: u64) -> Self {
        Self {
            place,
            seed,
            kind: Kind::new(place, seed),
            turned: None,
            sounds: false,
            faint: 0,
        }
    }

    pub fn sounds(&self) -> bool {
        self.sounds
    }

    /// Hit at sample `now`, `accent` of the way from a plain hit to a full accent.
    pub fn hit(&mut self, accent: f64, turns: &Turns, now: i64) {
        // The squares are where they have come to at the pitch it is hit at.
        self.turn(turns);
        let (plain, full) = VOLTS[self.place];
        let volts = 1.0 + (full / plain - 1.0) * accent;
        (self.sounds, self.faint) = (true, 0);
        match &mut self.kind {
            Kind::Bass(drum) => drum.hit(volts),
            Kind::Snare(drum) => drum.hit(volts),
            Kind::Tom(drum) => drum.hit(volts),
            Kind::Rim(drum) => drum.hit(volts),
            Kind::Claves(drum) => drum.pulse.hit(volts),
            Kind::Clap(drum) => drum.hit(volts),
            Kind::Maracas(drum) => drum.hit(volts),
            Kind::Cowbell(drum) => drum.hit(volts, now),
            Kind::Cymbal(drum) => drum.hit(volts, now),
            Kind::Open(drum) | Kind::Closed(drum) => drum.hit(volts, now),
        }
    }

    /// An open hat is let out.
    pub fn shut(&mut self) {
        if let Kind::Open(hat) = &mut self.kind {
            hat.shut();
        }
    }

    /// Turned to these. A tom is asked over and over, since it bends as it dies.
    pub fn turn(&mut self, turns: &Turns) {
        if self.turned.replace(*turns) == Some(*turns) && !matches!(self.kind, Kind::Tom(_)) {
            return;
        }
        match &mut self.kind {
            Kind::Bass(drum) => drum.turn(turns),
            Kind::Snare(drum) => drum.turn(turns),
            Kind::Tom(drum) => drum.turn(turns),
            Kind::Rim(drum) => drum.turn(turns),
            Kind::Claves(drum) => {
                let hz = Claves::HERTZ * turns.tune;
                drum.ring.tune(hz, turns.tune, turns.decay);
            }
            Kind::Clap(drum) => drum.turn(turns),
            Kind::Maracas(drum) => {
                drum.high.tune(Maracas::HERTZ * turns.tune, 2.27);
                drum.env.lasts(turns.decay);
            }
            Kind::Cowbell(drum) => drum.turn(turns),
            Kind::Cymbal(drum) => drum.turn(turns),
            Kind::Open(drum) => drum.turn_open(turns),
            Kind::Closed(drum) => drum.turn_closed(turns),
        }
    }

    /// The next sample of a drum that sounds.
    #[inline]
    pub fn sample(&mut self) -> f64 {
        let out = match &mut self.kind {
            Kind::Bass(drum) => drum.next(),
            Kind::Snare(drum) => drum.next(),
            Kind::Tom(drum) => drum.next(),
            Kind::Rim(drum) => drum.next(),
            Kind::Claves(drum) => drum.ring.next(drum.pulse.next()),
            Kind::Clap(drum) => drum.next(),
            Kind::Maracas(drum) => drum.next(),
            Kind::Cowbell(drum) => drum.next(),
            Kind::Cymbal(drum) => drum.next(),
            Kind::Open(drum) | Kind::Closed(drum) => drum.next(),
        } * TRIMS[self.place];
        if out.abs() > FAINT {
            self.faint = 0;
        } else {
            self.faint += 1;
            if self.faint > RESTS {
                self.rest();
            }
        }
        out
    }

    /// It is over, and what it was made of is as new. Its noise goes on from where it was.
    fn rest(&mut self) {
        self.seed = self
            .seed
            .wrapping_mul(0x5851_F42D_4C95_7F2D)
            .wrapping_add(1)
            >> 8;
        *self = Self::new(self.place, self.seed);
    }
}
