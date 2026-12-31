// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a Computer Bass sounds like: one oscillator, the [diode ladder](super::diode), two envelopes,
//! and what an accent does to them.
//!
//! **Published**, and kept to:
//!
//! - *Robin Whittle*, notes on the machine and his modification of it (firstpr.com.au): the amplifier
//!   has an envelope of its own, a quick attack and a long fall that the end of the gate cuts off. The
//!   filter's falls by the Decay knob, 0.2 to 2 s, and on an accented note as fast as that goes. Env
//!   Mod turned all the way down still moves the filter. An accent sends the filter's envelope on into
//!   the amplifier, through 47 kΩ and 33 nF, and into the filter by a diode, 47 kΩ, a potentiometer on
//!   the Resonance shaft and a 1 µF capacitor ([`Sweep`]). That has not emptied by the next note, so
//!   accents one after another climb.
//! - *Slide*, on the synth-diy list (May 2012): the pitch goes through 100 kΩ into 220 nF, 22 ms. So
//!   any interval takes as long, and it is there in about 60 ms. The gate stays down, so no envelope
//!   begins again.
//! - *Robin Schmidt*, measurements for his Open303: an attack of 3 ms, a fall of the amplifier of
//!   1.23 s, Cutoff from 314 to 2394 Hz, and how many octaves the envelope is at each Env Mod
//!   ([`Contour`]). The figures are his and the code is not.
//!
//! **By ear here**: how Resonance goes with its knob, how loud and how far an accent is at the top of
//! its knob, how fast the gate cuts off, how much of the bass that Resonance takes is made up for, and
//! all of Drive, which the machine did not have.
//!
//! The oscillator, the ladder and Drive run at four times the rate, since those bend; the envelopes
//! at the sample.

use super::diode::{self, Diodes, OVER, tanh};
use super::waves::{Waves, open, part_of_a_turn};
use super::{
    ACCENT, CUTOFF, DECAY, DRIVE, ENV_MOD, LOUD, NUMBERS, PLACE, RESONANCE, SWEPT, TUNE, VOLUME,
};
use crate::audio::engine::{EACH, In, Io, SECOND, Setup, Told, Unit, wave};
use crate::nodes::action::Edge;

/// How hard a note is struck to be an accent.
pub const ACCENTED: f64 = 0.85;

/// How long a slide is on its way, in seconds: 100 kΩ into 220 nF.
const SLIDE: f64 = 0.022;

const ATTACK: f64 = 0.001;
const FALL: f64 = 1.23;
const CUTS: f64 = 0.004;
/// The shortest Decay, which an accent has.
const SHORT: f64 = 0.2;

/// 47 kΩ into 33 nF, which an accent goes into the amplifier by.
const THUMP: f64 = 0.001_55;
/// How loud that is at the top of the knob, where 1 is a note without.
const LOUDER: f64 = 1.1;

/// How quiet it is when it is over: 90 dB down. And how long it goes on after that, so that what the
/// capacitors hold is there for the next note.
const OVER_AT: f64 = 3e-5;
const RESTS: u32 = 24_000;

/// How many samples after a strike it takes the note's numbers as they come.
const COMES: u32 = 128;

/// How loud the saw is at the diodes, and how loud it leaves.
const INTO: f64 = 0.5;
const FULL: f64 = 1.4;

pub struct ComputerBass {
    pitch: In,
    gate: In,
    velocity: In,
    cutoff: In,
    level: In,
    numbers: [In; NUMBERS.len()],
    is_square: bool,
}

/// How many octaves over Cutoff the filter's envelope is, from its foot to its top, as Schmidt measured
/// it: at a low Cutoff and at a high one, each with Env Mod at 0 and what the whole knob adds. It
/// goes a part under Cutoff as well as over it.
pub struct Contour {
    by: f64,
    under: f64,
}

impl Contour {
    /// At a `cutoff` in octaves over 1 Hz.
    pub fn new(cutoff: f64, env_mod: f64) -> Self {
        // Where that is between the ends of the machine's knob, 314 and 2394 Hz.
        const ENDS: [f64; 2] = [8.294_6, 11.225_2];
        let along = ((cutoff - ENDS[0]) / (ENDS[1] - ENDS[0])).clamp(0.0, 1.0);
        let low = 0.737 + 3.774 * env_mod;
        let high = 0.864 + 4.195 * env_mod;
        Self {
            by: low + (high - low) * along,
            under: 0.294 + 0.048 * along,
        }
    }

    pub fn octaves(&self, envelope: f64) -> f64 {
        self.by * (envelope - self.under)
    }
}

/// The accent's own way into the filter. A diode and 47 kΩ go to one end of a 100 kΩ potentiometer on
/// the shaft of Resonance, the other end is on 1 µF, and 100 kΩ go from its slider to the filter. With
/// Resonance down, the envelope goes straight through; up, the filter has what the capacitor has.
#[derive(Clone, Copy, Default)]
pub struct Sweep {
    /// The volts on the capacitor.
    held: f64,
}

impl Sweep {
    /// The volts at the slider, with `volts` before the diode, for a sample.
    pub fn step(&mut self, volts: f64, resonance: f64) -> f64 {
        const DROPS: f64 = 0.6;
        const OUT: f64 = 1.0 / 100.0;
        // In kΩ and 1/kΩ, and so in ms.
        let to_held = 1.0 / (1.0 + 99.0 * (1.0 - resonance));
        let into = 1.0 / (47.0 + 1.0 + 99.0 * resonance);
        let shut = self.held * to_held / (to_held + OUT);
        let comes = volts - DROPS;
        let at = if comes > shut {
            (comes * into + self.held * to_held) / (into + to_held + OUT)
        } else {
            shut
        };
        self.held += (at - self.held) * to_held * (1000.0 / SECOND);
        self.held = super::super::ladder::hushed(self.held);
        at
    }
}

/// The volts at the top of the filter's envelope, and how many octaves a volt at the slider is.
const TOP: f64 = 10.0;
const SWEEPS: f64 = 0.55;

/// An envelope that is up at once, falls, and is heard over the time it takes to rise.
#[derive(Clone, Copy, Default)]
struct Falls {
    to: f64,
    at: f64,
}

impl Falls {
    #[inline]
    fn step(&mut self, falls: f64, rises: f64) -> f64 {
        self.at += (self.to - self.at) * rises;
        self.to -= self.to * falls;
        self.at
    }
}

/// How much of the way each goes in a sample.
#[derive(Clone, Copy)]
struct Goes {
    rises: f64,
    falls: f64,
    cuts: f64,
    thumps: f64,
    slides: f64,
    widens: f64,
    /// The filter's Decay, and how much of the way that is.
    decay: (f64, f64),
    short: f64,
}

#[derive(Clone)]
pub struct State {
    waves: Waves,
    diodes: Diodes,
    drains: Drains,
    down: Halves,
    filter: Falls,
    loud: Falls,
    sweep: Sweep,
    thump: f64,
    /// How accented the note is, 0 or 1, and on the way between.
    accent: f64,
    is_down: bool,
    /// Samples since it was struck.
    since: u32,
    /// Samples it has been silent for.
    silent: u32,
    /// The note in octaves over 1 Hz, where a slide has it.
    note: f64,
    /// How much of a turn the square is open for.
    open: f64,
    is_new: bool,
    goes: Goes,
    set: diode::Set,
    /// How loud it was a sample ago.
    gain: f64,
    /// Where the filter is, in Hz.
    hertz: f64,
}

/// The volume is after a capacitor: what Drive makes that stands off the middle is taken out.
#[derive(Clone, Copy, Default)]
struct Drains(f64);

impl Drains {
    #[inline]
    fn step(&mut self, x: f64) -> f64 {
        const GO: f64 = std::f64::consts::TAU * 8.0 / SECOND;
        let y = x - self.0;
        self.0 = super::super::ladder::hushed(self.0 + y * GO);
        y
    }
}

/// How much is fed back at a place of the knob: finer toward the top, where it sings.
pub fn fed_back(resonance: f64) -> f64 {
    let left = (1.0 - resonance).clamp(0.0, 1.0);
    1.0 - left * left.sqrt()
}

/// What makes up for the bass that Resonance takes: half of it, in dB.
fn made_up(back: f64) -> f64 {
    (1.0 + 18.7 * back).sqrt()
}

impl ComputerBass {
    pub fn new(s: &Setup<'_>) -> Self {
        let [pitch, gate, velocity] = [0, 1, 2].map(|i| s.own(i));
        Self {
            pitch,
            gate,
            velocity,
            cutoff: s.input("cutoff"),
            level: s.input("level"),
            numbers: std::array::from_fn(|i| s.hidden(i)),
            is_square: s.option("waveform") == "square",
        }
    }

    fn hear(&self, s: &mut State, io: &Io<'_>) {
        match io.edge(self.gate) {
            // One that comes while another is down slides to it, and begins nothing.
            Some(Edge::Down) if !s.is_down => {
                (s.is_down, s.since, s.silent) = (true, 0, 0);
                (s.filter.to, s.loud.to) = (1.0, 1.0);
            }
            Some(Edge::Up) => s.is_down = false,
            _ => {}
        }
    }
}

impl Goes {
    fn new() -> Self {
        Self {
            rises: wave::toward(ATTACK),
            falls: wave::toward(FALL),
            cuts: wave::toward(CUTS),
            thumps: wave::toward(THUMP),
            slides: wave::toward(SLIDE),
            widens: wave::toward(0.022),
            decay: (SHORT, wave::toward(SHORT)),
            short: wave::toward(SHORT),
        }
    }
}

impl Unit for ComputerBass {
    type State = State;

    fn start(&self) -> State {
        State {
            waves: Waves::default(),
            diodes: Diodes::default(),
            drains: Drains::default(),
            down: Halves::default(),
            filter: Falls::default(),
            loud: Falls::default(),
            sweep: Sweep::default(),
            thump: 0.0,
            accent: 0.0,
            is_down: false,
            since: 0,
            silent: RESTS,
            note: 0.0,
            open: 0.6,
            is_new: true,
            goes: Goes::new(),
            set: diode::Set::default(),
            gain: 0.0,
            hertz: 0.0,
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        if io.may_be_pressed() {
            self.hear(s, io);
        }
        if s.silent >= RESTS {
            return 0.0;
        }
        let get = |i: usize| io.get(self.numbers[i]);
        let part = |i: usize| get(i).clamp(0.0, 1.0);
        let is_first = std::mem::take(&mut s.is_new);
        let decay = get(DECAY).max(SHORT);
        if s.goes.decay.0.to_bits() != decay.to_bits() {
            s.goes.decay = (decay, wave::toward(decay));
        }
        let goes = s.goes;

        // The note as it comes, and by a slide from one that is down to the next.
        let to = wave::log2(io.get(self.pitch).clamp(1.0, 20_000.0)) + get(TUNE) / 12.0;
        let comes = s.since < COMES;
        s.note += (to - s.note) * if comes { 1.0 } else { goes.slides };
        let is_accent = io.get(self.velocity) >= ACCENTED;
        if s.is_down {
            let accent = f64::from(u8::from(is_accent));
            s.accent = if comes {
                accent
            } else {
                s.accent + (accent - s.accent) * goes.rises
            };
        }
        s.since = s.since.saturating_add(1);

        let decay = if s.accent > 0.5 {
            goes.short
        } else {
            goes.decay.1
        };
        let filter = s.filter.step(decay, goes.rises);
        let falls = if s.is_down { goes.falls } else { goes.cuts };
        let loud = s.loud.step(falls, goes.rises);
        let accent = part(ACCENT) * s.accent;
        let resonance = part(RESONANCE);
        s.thump += (accent * filter - s.thump) * goes.thumps;
        let sweep = s.sweep.step(TOP * accent * filter, resonance);

        let cutoff = wave::log2(get(CUTOFF).max(1.0));
        let contour = Contour::new(cutoff, part(ENV_MOD)).octaves(filter);
        let octaves = cutoff + io.get(self.cutoff) + contour + SWEEPS * sweep;
        s.hertz = wave::exp2(octaves).clamp(diode::LOWEST, diode::HIGHEST);
        let back = fed_back(resonance);
        let set = diode::Set::new(s.hertz, back);
        let was = if is_first { set } else { s.set };
        s.set = set;

        // The thump is through the amplifier too, so it goes out with it.
        let gain = loud * (1.0 + LOUDER * s.thump);
        let gain_was = std::mem::replace(&mut s.gain, gain);

        let go = part_of_a_turn(s.note);
        let width = open(s.note);
        s.open += (width - s.open) * if s.since == 1 { 1.0 } else { goes.widens };

        let dirt = Dirt::new(part(DRIVE));
        let makes_up = FULL * made_up(back) / INTO;
        let mut four = [0.0; OVER];
        for (i, out) in four.iter_mut().enumerate() {
            let come = (i + 1) as f64 / OVER as f64;
            let x = if self.is_square {
                s.waves.square(go, s.open)
            } else {
                s.waves.saw(go)
            };
            let x = s.diodes.step(was.toward(set, come), x * INTO * dirt.push);
            let gain = gain_was + (gain - gain_was) * come;
            *out = dirt.step(x * makes_up * gain);
        }
        let sound = s.drains.step(s.down.step(four));

        let is_over = !s.is_down && s.loud.at < OVER_AT;
        s.silent = if is_over { s.silent + 1 } else { 0 };
        if s.silent >= RESTS {
            // A note after so long a rest begins from nothing.
            *s = self.start();
        }
        sound * get(VOLUME) * io.get(self.level)
    }

    fn tells(&self, s: &State) -> Option<Told> {
        let mut each = [0.0; EACH];
        if s.loud.at > OVER_AT {
            each[LOUD] = s.loud.at as f32;
            let place = wave::log2(s.hertz.max(20.0) / 20.0) / wave::log2(1000.0);
            each[PLACE] = place.clamp(0.001, 1.0) as f32;
            each[SWEPT] = (s.sweep.held / TOP).clamp(0.0, 1.0) as f32;
        }
        Some(Told {
            each: Some(each),
            ..Told::default()
        })
    }
}

/// What Drive does: the oscillator harder into the ladder, and what comes out of the amplifier into a
/// stage that bends, a little more to one side. At 0 it is as good as straight.
struct Dirt {
    push: f64,
    bends: f64,
    leans: f64,
    /// What it stands at with nothing in, and how loud it then is.
    stands: f64,
    loud: f64,
}

impl Dirt {
    #[inline]
    fn new(drive: f64) -> Self {
        let by = drive * drive;
        let (bends, leans) = (0.35 + 7.0 * by, 0.35 * drive);
        Self {
            push: 1.0 + 2.0 * by,
            bends,
            leans,
            stands: tanh(leans),
            // As loud as it was, for a sound of about half of full.
            loud: 1.0 / (0.35 + 2.6 * drive),
        }
    }

    #[inline]
    fn step(&self, x: f64) -> f64 {
        (tanh(x * self.bends + self.leans) - self.stands) * self.loud
    }
}

/// From [`diode::RATE`] to the sample, a half and a half again, each through a filter that is flat to
/// 20 kHz and lets through nothing that would fold under that: 79 dB down and more.
#[derive(Default, Clone)]
struct Halves {
    first: Half<16>,
    second: Half<64>,
}

/// The outer halves of the two filters, from the middle out. Every other of their numbers is 0, and the
/// middle is a half.
const FIRST: [f64; 4] = [
    0.303_502_312_517_67,
    -0.068_359_135_707_193_07,
    0.017_460_692_642_297_66,
    -0.002_627_715_626_143_007_3,
];
const SECOND_HALF: [f64; 14] = [
    0.316_990_471_102_548_24,
    -0.102_201_625_972_459_08,
    0.057_343_245_006_033_66,
    -0.036_997_187_654_068_58,
    0.025_069_421_731_031_237,
    -0.017_198_910_732_542_62,
    0.011_709_809_494_408_079,
    -0.007_803_709_896_707_135,
    0.005_030_675_763_995_76,
    -0.003_098_244_798_422_466_6,
    0.001_794_933_631_712_957_6,
    -0.000_956_032_719_241_804_7,
    0.000_449_887_566_000_641_75,
    -0.000_186_863_846_750_419_95,
];

/// The last `N` samples, `N` a power of two.
#[derive(Clone)]
struct Half<const N: usize> {
    held: [f64; N],
    at: usize,
}

impl<const N: usize> Default for Half<N> {
    fn default() -> Self {
        Self {
            held: [0.0; N],
            at: 0,
        }
    }
}

impl<const N: usize> Half<N> {
    #[inline]
    fn put(&mut self, x: f64) {
        self.held[self.at] = x;
        self.at = (self.at + 1) % N;
    }

    /// The one in the middle of what `sides` reach over.
    #[inline]
    fn middle(&self, sides: &[f64]) -> f64 {
        let ago = |n: usize| self.held[(self.at + N - 1 - n) % N];
        let reach = 2 * sides.len() - 1;
        let mut sum = 0.5 * ago(reach);
        for (i, by) in sides.iter().enumerate() {
            let off = 2 * i + 1;
            sum += by * (ago(reach - off) + ago(reach + off));
        }
        sum
    }
}

impl Halves {
    #[inline]
    fn step(&mut self, four: [f64; OVER]) -> f64 {
        for pair in four.as_chunks::<2>().0 {
            self.first.put(pair[0]);
            self.first.put(pair[1]);
            self.second.put(self.first.middle(&FIRST));
        }
        self.second.middle(&SECOND_HALF)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The highest the slider is in each of so many accented notes, `apart` seconds one from the next.
    fn climbs(resonance: f64, apart: f64) -> Vec<f64> {
        let (mut filter, mut sweep) = (Falls::default(), Sweep::default());
        let goes = Goes::new();
        let step = (apart * SECOND) as usize;
        let notes = (0..6).map(|_| {
            filter.to = 1.0;
            let one = (0..step).map(|_| {
                let filter = filter.step(goes.short, goes.rises);
                sweep.step(TOP * filter, resonance)
            });
            one.fold(0.0, f64::max)
        });
        notes.collect()
    }

    /// Three accented sixteenths at 125 beats a minute climb by a tenth with Resonance down and by a third
    /// with it up, where the capacitor has more of a say, and come to rest. A second apart they are all
    /// alike.
    #[test]
    fn accents_climb_on_the_capacitor() {
        for (resonance, third) in [(0.0, 1.1), (0.5, 1.3), (0.95, 1.3)] {
            let all = climbs(resonance, 0.12);
            assert!(all.windows(2).all(|two| two[1] > two[0]), "{all:?}");
            assert!(all[2] > all[0] * third, "{resonance}: {all:?}");
            assert!(all[5] < all[4] * 1.02, "{resonance}: {all:?}");
            let far = climbs(resonance, 1.0);
            assert!(far[5] < far[0] * 1.02, "{resonance}: {far:?}");
        }
    }

    /// The envelope is where Schmidt measured it: how many octaves it goes over at the
    /// ends of Env Mod and of Cutoff.
    #[test]
    fn env_mod_is_as_it_was_measured() {
        let spans = |cutoff: f64, env_mod| {
            let contour = Contour::new(wave::log2(cutoff), env_mod);
            contour.octaves(1.0) - contour.octaves(0.0)
        };
        for (cutoff, env_mod, want) in [
            (314.0, 0.0, 0.737),
            (314.0, 1.0, 4.511),
            (2394.0, 0.0, 0.864),
            (2394.0, 1.0, 5.059),
        ] {
            assert!((spans(cutoff, env_mod) - want).abs() < 1e-3);
        }
        assert!(
            Contour::new(9.0, 0.5).octaves(0.0) < -0.5,
            "it goes under as well"
        );
    }

    /// What comes down from four times the rate is what it was up to 20 kHz.
    #[test]
    fn it_comes_down_to_the_sample() {
        for (hertz, is_heard) in [
            (1000.0, true),
            (19_000.0, true),
            (30_000.0, false),
            (90_000.0, false),
        ] {
            let mut down = Halves::default();
            let mut loud: f64 = 0.0;
            for i in 0..4800 {
                let at = |k: usize| wave::sin(hertz * (i * OVER + k) as f64 / diode::RATE);
                let out = down.step(std::array::from_fn(at));
                if i > 100 {
                    loud = loud.max(out.abs());
                }
            }
            assert!(
                if is_heard {
                    (loud - 1.0).abs() < 0.01
                } else {
                    loud < 2e-4
                },
                "{hertz}: {loud}"
            );
        }
    }
}
