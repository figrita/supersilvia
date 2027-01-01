// SPDX-License-Identifier: AGPL-3.0-or-later

//! Vocoder: a synth that says what a voice says.
//!
//! Both are cut into the same bands, as wide as the ear's own are. How loud each band of the voice is, is laid
//! on that band of the synth, and the bands are added up again (Homer Dudley, *Remaking Speech*, 1939). What is
//! left of the voice is the shape of the mouth and what it does, which is what words are. The pitch is the
//! synth's.
//!
//! **A band is steep**, 18 dB an octave to either side, and all of them together are what
//! went in to 2.5 dB ([`Bank`]). So a vowel is not smeared over the bands beside it, and no pitch falls between two.
//!
//! **A saw sounds with the voice's own balance.** A band of a saw is quieter the higher it is, so as much is put
//! back in each ([`Band::loud`]). Without that it mumbles.
//!
//! **An *s* has no pitch to lend.** A synth has little up there to make one of, so where the voice hisses
//! its own highs go through, as loud as the synth is.

use super::filter::Tuned;
use super::ladder::hushed;
use super::{OUTPUT, Role, input, knob};
use crate::audio::engine::{EACH, In, Io, Told, Unit, unit, wave};
use crate::graph::NodeId;
use crate::graph::PortType::Action;
use crate::nodes::action::Edge;
use crate::nodes::cpu::Levels;
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, Family, InputDef, NodeDef, OptionDef, OptionKind, Region,
    TickContext,
};

/// The option that says how many bands there are.
pub const BANDS: &str = "bands";

pub static DEF: NodeDef = NodeDef {
    slug: "vocoder",
    category: Category::Sound,
    family: Some(Family::Effects),
    icon: "👄",
    label: "Vocoder",
    tooltip: "Makes a synth talk. Cable a microphone or a sound of speech into Voice, and a chord into \
              Synth: something bright that holds on, like a saw, since it can only say what it has \
              the highs for. With nothing in Synth it is silent. Shift makes the mouth smaller or \
              bigger, Sibilance lets each s and t through, and Freeze holds the vowel for as long as \
              it is down. Fewer Bands is more of a robot.",
    inputs: &[
        input("voice", "Voice"),
        input("synth", "Synth"),
        knob(
            "attack",
            "Attack",
            Control::num_log(0.003, 0.0005, 0.5, 0.0001, "s"),
        ),
        knob(
            "release",
            "Release",
            Control::num_log(0.03, 0.005, 5.0, 0.001, "s"),
        ),
        knob("shift", "Shift", Control::num(0.0, -12.0, 12.0, 0.01, "st")),
        knob(
            "sibilance",
            "Sibilance",
            Control::num(0.7, 0.0, 1.0, 0.01, ""),
        ),
        InputDef {
            key: "freeze",
            label: "Freeze",
            ty: Action,
            control: Control::Press,
        },
        knob("mix", "Mix", Control::num(1.0, 0.0, 1.0, 0.01, "")),
        knob("level", "Level", Control::num(0.0, -24.0, 24.0, 0.1, "dB")),
    ],
    options: &[OptionDef {
        key: BANDS,
        label: "Bands",
        default: "16",
        choices: &[("16", "16"), ("12", "12"), ("8", "8")],
        kind: OptionKind::Runtime,
        ..OptionDef::EMPTY
    }],
    outputs: &[OUTPUT],
    regions: &[Region::Vocoder],
    cpu: Some(CpuDef {
        create: || Box::new(Lights::default()),
        integrates: false,
        live: false,
    }),
    sound: Some(Role::Adds(|s| {
        let many = s.option(BANDS).parse().unwrap_or(MOST).clamp(1, MOST);
        let bands = bands(many);
        unit(Vocoder {
            voice: s.input("voice"),
            synth: s.input("synth"),
            attack: s.input("attack"),
            release: s.input("release"),
            shift: s.input("shift"),
            sibilance: s.input("sibilance"),
            freeze: s.input("freeze"),
            mix: s.input("mix"),
            level: s.input("level"),
            many,
            bands,
            bank: Bank::of(&bands),
            low: Tuned::new(900.0, FLAT),
            high: Tuned::new(3500.0, FLAT),
            evens: wave::toward(0.005),
            slow: wave::toward(0.02),
        })
    })),
    ..NodeDef::EMPTY
};

/// The most bands.
const MOST: usize = EACH;

/// From where to where they go, in Hz.
const FROM: f64 = 80.0;
const TO: f64 = 11_000.0;

/// What twice as loud is, in dB.
const TWICE: f64 = 6.020_599_913_279_624;

/// The Q of a filter with no peak.
const FLAT: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// How loud a voice is taken to be that leaves the synth as loud as it came: 20 dB under full.
const SPEECH: f64 = 0.1;

/// The pitch of the saw that the balance is made for, in Hz, and what of its power is at its pitch.
const SAW: f64 = 150.0;
const FIRST: f64 = 0.608;

/// From where up, and fully from where, a band lets the voice's own hiss through, in Hz.
const HISSES: [f64; 2] = [2000.0, 3000.0];

/// One band: what it lets through, and how much louder it is made.
#[derive(Clone, Copy, Default)]
struct Band {
    from: f64,
    to: f64,
    loud: f64,
    /// How much of the voice's own hiss it has.
    hiss: f64,
}

/// So many bands, each as wide for the ear as the next (Brian Glasberg and Brian Moore, *Derivation of Auditory
/// Filter Shapes from Notched-Noise Data*, 1990).
fn bands(many: usize) -> [Band; MOST] {
    const WIDE: f64 = 0.004_37;
    let place = |hertz: f64| wave::log2(1.0 + WIDE * hertz);
    let (low, high) = (place(FROM), place(TO));
    let edge = |i: usize| {
        let at = low + (high - low) * i as f64 / many as f64;
        (wave::exp2(at) - 1.0) / WIDE
    };
    std::array::from_fn(|i| {
        if i >= many {
            return Band::default();
        }
        let (from, to) = (edge(i), edge(i + 1));
        let middle = (from * to).sqrt();
        Band {
            from,
            to,
            // One over how much of a saw is in it, as an amplitude.
            loud: middle / ((to - from) * SAW * FIRST).sqrt(),
            hiss: ((middle - HISSES[0]) / (HISSES[1] - HISSES[0])).clamp(0.0, 1.0),
        }
    })
}

type Each = [f64; MOST];

/// A filter for each band: three in a row each, which together are a Butterworth of the third order to
/// either side. Two of those that meet at one pitch add up to all of the sound there,
/// but for what the others have of it: 2.5 dB at the most.
#[derive(Clone)]
struct Bank {
    /// What each of the three is set to, as [`Tuned`] has it, for every band side by side.
    go: [Each; 3],
    damp: [Each; 3],
    by: [Each; 3],
    gain: Each,
}

impl Bank {
    fn of(bands: &[Band; MOST]) -> Self {
        let mut bank = Self {
            go: [[0.0; MOST]; 3],
            damp: [[0.0; MOST]; 3],
            by: [[0.0; MOST]; 3],
            gain: [0.0; MOST],
        };
        for (i, band) in bands.iter().enumerate().filter(|(_, band)| band.to > 0.0) {
            bank.tune(i, band.from, band.to);
        }
        bank
    }

    /// Set band `i` to go from one pitch to another.
    fn tune(&mut self, i: usize, from: f64, to: f64) {
        let (from, to) = (Tuned::slope(from), Tuned::slope(to));
        let (middle, wide) = (from * to, to - from);
        // The one pole on the line, and the pair to either side of it, each of which comes out as two.
        let root = 0.75_f64.sqrt();
        let (re, im) = (-0.5 * wide * wide - 4.0 * middle, -root * wide * wide);
        let long = (re * re + im * im).sqrt();
        let (half_re, half_im) = (
            ((long + re).max(0.0) / 2.0).sqrt(),
            -((long - re).max(0.0) / 2.0).sqrt(),
        );
        let pole = |way: f64| {
            let re = f64::midpoint(-0.5 * wide, way * half_re);
            let im = f64::midpoint(root * wide, way * half_im);
            let go = (re * re + im * im).sqrt();
            (go, -2.0 * re / go)
        };
        let center = middle.sqrt();
        let each = [(center, wide / center), pole(1.0), pole(-1.0)];
        for (k, (go, damp)) in each.into_iter().enumerate() {
            self.go[k][i] = go;
            self.damp[k][i] = damp;
            self.by[k][i] = 1.0 / (1.0 + go * (go + damp));
        }
        let [_, (a, b), (c, d)] = each;
        self.gain[i] = wide * wide / (a * b * c * d);
    }

    /// One sample into every band.
    #[inline]
    fn step(&self, z: &mut Held, x: f64) -> Each {
        let mut out = self.gain.map(|gain| gain * x);
        for k in 0..3 {
            let (go, damp, by) = (&self.go[k], &self.damp[k], &self.by[k]);
            let [z1, z2] = &mut z.0[k];
            for i in 0..MOST {
                let band = by[i] * (z1[i] + go[i] * (out[i] - z2[i]));
                let low = z2[i] + go[i] * band;
                z1[i] = hushed(2.0 * band - z1[i]);
                z2[i] = hushed(2.0 * low - z2[i]);
                out[i] = damp[i] * band;
            }
        }
        out
    }
}

/// What a [`Bank`] holds.
#[derive(Clone)]
struct Held([[Each; 2]; 3]);

const EMPTY: Held = Held([[[0.0; MOST]; 2]; 3]);

struct Vocoder {
    voice: In,
    synth: In,
    attack: In,
    release: In,
    shift: In,
    sibilance: In,
    freeze: In,
    mix: In,
    level: In,
    many: usize,
    bands: [Band; MOST],
    /// The synth's filters. The voice's are where Shift has them.
    bank: Bank,
    /// What of the voice is under its vowels' second ring, and what is over them all.
    low: Tuned,
    high: Tuned,
    /// How much of the way a loudness goes in a sample, and a slow one.
    evens: f64,
    slow: f64,
}

#[derive(Clone)]
struct State {
    many: usize,
    bank: Bank,
    /// How far each band of the voice is moved.
    at: Each,
    next: usize,
    voice: Held,
    synth: Held,
    /// How loud each band of the voice is: evened out, as a power, and by Attack and Release.
    power: Each,
    follows: Each,
    /// How loud the synth is, as a power.
    loud: f64,
    /// The filters that tell a hiss, how loud what comes of each is, and how much of a hiss it is.
    lows: [f64; 2],
    highs: [f64; 2],
    sides: [f64; 2],
    hiss: f64,
    is_frozen: bool,
    /// Two times, and how much of the way a sample goes in each.
    attack: (f64, f64),
    release: (f64, f64),
}

fn pace(held: &mut (f64, f64), time: f64) -> f64 {
    if time.to_bits() != held.0.to_bits() {
        *held = (time, wave::toward(time));
    }
    held.1
}

impl Vocoder {
    /// Go on with another number of bands than there were: each is as loud as what was there.
    fn recut(&self, s: &mut State) {
        let was = bands(s.many);
        let (power, follows) = (s.power, s.follows);
        for i in 0..MOST {
            let band = &self.bands[i];
            let middle = (band.from * band.to).sqrt();
            let old = was[..s.many].iter().position(|b| b.to >= middle);
            let old = old.unwrap_or(s.many - 1);
            // As much of it as there is room for.
            let share = (band.to - band.from) / (was[old].to - was[old].from);
            s.power[i] = power[old] * share;
            s.follows[i] = follows[old] * share.sqrt();
        }
        (s.many, s.bank, s.at) = (self.many, self.bank.clone(), [0.0; MOST]);
        (s.voice, s.synth) = (EMPTY, EMPTY);
    }
}

impl Unit for Vocoder {
    type State = State;

    fn start(&self) -> State {
        State {
            many: self.many,
            bank: self.bank.clone(),
            at: [0.0; MOST],
            next: 0,
            voice: EMPTY,
            synth: EMPTY,
            power: [0.0; MOST],
            follows: [0.0; MOST],
            loud: 0.0,
            lows: [0.0; 2],
            highs: [0.0; 2],
            sides: [0.0; 2],
            hiss: 0.0,
            is_frozen: false,
            attack: (f64::NAN, 0.0),
            release: (f64::NAN, 0.0),
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        if s.many != self.many {
            self.recut(s);
        }
        if let Some(edge) = io.edge(self.freeze) {
            s.is_frozen = edge == Edge::Down;
        }
        let (voice, synth) = (io.get(self.voice), io.get(self.synth));
        // Where the voice's bands are, one of them at a sample.
        let (i, shift) = (s.next, io.get(self.shift).clamp(-24.0, 24.0));
        s.next = (i + 1) % self.many;
        if s.at[i].to_bits() != shift.to_bits() {
            s.at[i] = shift;
            let by = wave::exp2(-shift / 12.0);
            let band = &self.bands[i];
            let to = (band.to * by).min(21_000.0);
            s.bank.tune(i, (band.from * by).min(0.9 * to), to);
        }

        let own = s.bank.step(&mut s.voice, voice);
        let low = self.low.step(&mut s.lows, voice).0;
        let (under, near) = self.high.step(&mut s.highs, voice);
        let high = voice - under - near;
        let attack = pace(&mut s.attack, io.get(self.attack).max(0.000_1));
        let release = pace(&mut s.release, io.get(self.release).max(0.001));
        if s.is_frozen {
            s.hiss -= s.hiss * self.evens;
        } else {
            for (i, own) in own.iter().enumerate() {
                s.power[i] = hushed(s.power[i] + (own * own - s.power[i]) * self.evens);
                let off = s.power[i].sqrt() - s.follows[i];
                s.follows[i] += off * if off > 0.0 { attack } else { release };
            }
            for (side, x) in s.sides.iter_mut().zip([low, high]) {
                *side = hushed(*side + (x * x - *side) * self.evens);
            }
            // From 9 dB less over the vowels than under them, up to as much.
            let over = wave::log2((s.sides[1] / (s.sides[0] + 1e-6)).max(1e-9));
            let is_hiss = (1.0 + over / 3.0).clamp(0.0, 1.0);
            s.hiss += (is_hiss - s.hiss) * self.evens;
        }

        let bands = self.bank.step(&mut s.synth, synth);
        s.loud = hushed(s.loud + (synth * synth - s.loud) * self.slow);
        let hiss = s.hiss * io.get(self.sibilance).clamp(0.0, 1.0);
        let lent = s.loud.sqrt() * hiss;
        let mut sum = 0.0;
        for i in 0..MOST {
            let band = &self.bands[i];
            let said = bands[i] * s.follows[i] * band.loud;
            sum += said + (own[i] * lent - said * hiss) * band.hiss;
        }
        let wet = sum * wave::exp2(io.get(self.level) / TWICE) / SPEECH;
        let mix = io.get(self.mix).clamp(0.0, 1.0);
        voice * (1.0 - mix) + wet * mix
    }

    fn tells(&self, s: &State) -> Option<Told> {
        // From 60 dB under a full one up to it.
        let height = |loud: f64| 1.0 + wave::log2(loud.max(1e-9)) * TWICE / 60.0;
        let each = s.follows.map(|loud| height(loud).clamp(0.0, 1.0) as f32);
        Some(Told {
            each: Some(each),
            ..Told::default()
        })
    }
}

/// The half that knows how loud each band of the voice is.
#[derive(Default)]
struct Lights(Option<Told>);

impl CpuNode for Lights {
    fn reset(&mut self) {
        self.0 = None;
    }

    fn reset_in_place(&self) -> bool {
        true
    }

    fn tick(&mut self, _: NodeId, ctx: &mut TickContext<'_>) {
        self.0 = ctx.told();
    }

    fn levels(&self) -> Option<Levels> {
        self.0?.each
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::engine::SECOND;
    use crate::audio::samples::Samples;
    use crate::graph::NodeId;
    use crate::nodes::sound::bench::{Bench, level, peak, power_at};
    use crate::nodes::sound::voice::throat::Sung;

    const AH: [f64; 4] = [730.0, 1090.0, 2440.0, 3400.0];
    const EE: [f64; 4] = [270.0, 2290.0, 3010.0, 3600.0];
    const OH: [f64; 4] = [570.0, 840.0, 2410.0, 3300.0];

    fn db(level: f64) -> f64 {
        20.0 * level.max(1e-12).log10()
    }

    /// Every band of 16 at a pitch, in dB, and all of them together.
    fn at(bank: &Bank, hertz: f64) -> ([f64; MOST], f64) {
        let mut z = EMPTY;
        let (mut each, mut all) = ([0.0; MOST], 0.0);
        for i in 0..24_000 {
            let x = (std::f64::consts::TAU * hertz * f64::from(i) / SECOND).sin();
            let out = bank.step(&mut z, x);
            if i >= 12_000 {
                all += out.iter().sum::<f64>().powi(2) / 6000.0;
                each.iter_mut()
                    .zip(out)
                    .for_each(|(e, v)| *e += v * v / 6000.0);
            }
        }
        (each.map(|e| db(e.sqrt())), db(all.sqrt()))
    }

    /// What goes in comes out of all the bands together to 2.5 dB. In the middle of one it is as it was, and a
    /// fifth as loud in the next, and a fortieth in the one after.
    #[test]
    fn the_bands_keep_to_themselves() {
        for many in [8, 12, MOST] {
            let bands = bands(many);
            let bank = Bank::of(&bands);
            for i in 0..=78 {
                let hertz = 100.0 * (f64::from(i) / 12.0).exp2();
                let sum = at(&bank, hertz).1;
                assert!((-2.6..0.7).contains(&sum), "{many} {hertz}: {sum}");
            }
            for (i, band) in bands[..many].iter().enumerate() {
                let each = at(&bank, (band.from * band.to).sqrt()).0;
                for (k, loud) in each[..many].iter().enumerate() {
                    let most = [0.1, -14.5, -32.0][i.abs_diff(k).min(2)];
                    assert!(*loud < most, "{many}: {i} in {k}: {loud}");
                }
                assert!(each[i] > -0.5, "{many} {i}: {}", each[i]);
            }
        }
    }

    /// Something said, or sung, into Voice.
    fn speaks(bench: &mut Bench, sound: &[f64]) {
        let file = bench.add("tape");
        bench.set_of(file, "level", 1.0);
        bench.file_of(file, Samples::of(sound.iter().map(|v| *v as f32).collect()));
        bench.press_of(file, "play", 0, Edge::Down);
        bench.cable(file, "sound", bench.under, "voice");
    }

    /// A saw into Synth.
    fn saw(bench: &mut Bench, pitch: f64) -> NodeId {
        let saw = bench.add("tone");
        bench.option_of(saw, "waveform", "saw");
        bench.set_of(saw, "pitch", pitch);
        bench.set_of(saw, "level", 0.3);
        bench.cable(saw, "sound", bench.under, "synth");
        saw
    }

    fn vowel(mouth: [f64; 4], hertz: f64) -> Vec<f64> {
        let sung = Sung {
            hertz,
            mouth,
            ..Sung::default()
        };
        sung.sing(1.5)
    }

    /// How loud a sound of this pitch is in each band that has an overtone of it, in dB round their middle.
    fn shape(sound: &[f32], hertz: f64) -> Vec<f64> {
        let overtones = |band: &Band| {
            let (from, to) = ((band.from / hertz).ceil(), (band.to / hertz).floor());
            (from as u32..=to as u32).map(|k| power_at(sound, hertz * f64::from(k)))
        };
        let bands = bands(MOST);
        // From 250 Hz to 4 kHz, where a vowel is.
        let each = bands[3..12].iter().map(|band| {
            let sum: f64 = overtones(band).sum();
            10.0 * (sum + 1e-12).log10()
        });
        let each: Vec<f64> = each.collect();
        let middle = each.iter().sum::<f64>() / each.len() as f64;
        each.iter().map(|v| v - middle).collect()
    }

    /// A saw says the vowel that is sung to it, at its own pitch: the rings of the mouth are where they were to a
    /// few dB, and nearer to that vowel than to any other.
    #[test]
    fn a_saw_says_the_vowel() {
        let apart = |a: &[f64], b: &[f64]| {
            let sum: f64 = a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum();
            (sum / a.len() as f64).sqrt()
        };
        let sung = [AH, EE, OH].map(|mouth| {
            let sound: Vec<f32> = vowel(mouth, 90.0).iter().map(|v| *v as f32).collect();
            shape(&sound[24_000..], 90.0)
        });
        for (i, mouth) in [AH, EE, OH].into_iter().enumerate() {
            let mut bench = Bench::new("vocoder");
            speaks(&mut bench, &vowel(mouth, 90.0));
            saw(&mut bench, 73.0);
            let said = shape(&bench.play(1.5)[24_000..], 73.0);
            let each: Vec<f64> = sung.iter().map(|sung| apart(&said, sung)).collect();
            assert!(each[i] < 5.0, "{i}: {each:?}");
            for (k, other) in each.iter().enumerate().filter(|(k, _)| *k != i) {
                assert!(*other > 1.3 * each[i], "{i} {k}: {each:?}");
            }
        }
    }

    /// A voice of 20 dB under full leaves a saw about as loud as it came.
    #[test]
    fn it_is_as_loud_as_the_synth() {
        for bands in ["8", "12", "16"] {
            let mut voice = vowel(AH, 120.0);
            let loud: Vec<f32> = voice.iter().map(|v| *v as f32).collect();
            let by = 0.1 / level(&loud[24_000..]);
            for v in &mut voice {
                *v *= by;
            }
            let mut bench = Bench::new("vocoder");
            bench.option(BANDS, bands);
            speaks(&mut bench, &voice);
            saw(&mut bench, 110.0);
            let got = level(&bench.play(1.5)[24_000..]);
            let off = db(got / (0.3 / 3f64.sqrt()));
            assert!(off.abs() < 3.0, "{bands}: {off}");
        }
    }

    /// Nothing in Synth or nothing in Voice is silence, and at a Mix of 0 it is the voice.
    #[test]
    fn it_takes_two() {
        let mut bench = Bench::new("vocoder");
        speaks(&mut bench, &vowel(AH, 120.0));
        assert_eq!(peak(&bench.play(1.0)), 0.0);
        bench.sounds(bench.under, "synth");
        assert_eq!(peak(&bench.play(1.0)), 0.0);
        bench.set("mix", 0.0);
        assert!(level(&bench.play(1.0)[24_000..]) > 0.05);
        let mut bench = Bench::new("vocoder");
        saw(&mut bench, 110.0);
        assert_eq!(peak(&bench.play(1.0)), 0.0);
    }

    /// An *s* goes through by itself where the synth has nothing up there, as far as Sibilance lets it, and a vowel
    /// does not.
    #[test]
    fn an_s_goes_through() {
        let mut seed = 3u32;
        let mut hiss = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            0.1 * (f64::from(seed >> 8) / f64::from(1 << 23) - 1.0)
        };
        let white: Vec<f64> = (0..72_001).map(|_| hiss()).collect();
        let ess: Vec<f64> = white.windows(2).map(|w| w[1] - w[0]).collect();
        let said = |voice: &[f64], sibilance: f64| {
            let mut bench = Bench::new("vocoder");
            bench.set("sibilance", sibilance);
            speaks(&mut bench, voice);
            let low = bench.add("tone");
            bench.set_of(low, "pitch", 200.0);
            bench.set_of(low, "level", 0.3);
            bench.cable(low, "sound", bench.under, "synth");
            let sound = bench.play(1.5);
            // What is over all of the sine: one sample less the one before.
            let high: Vec<f32> = sound[24_000..].windows(2).map(|w| w[1] - w[0]).collect();
            level(&high)
        };
        let (without, with) = (said(&ess, 0.0), said(&ess, 1.0));
        assert!(with > 10.0 * without, "{without} {with}");
        let ah = vowel(AH, 120.0);
        let (without, with) = (said(&ah, 0.0), said(&ah, 1.0));
        assert!((with / without - 1.0).abs() < 0.05, "{without} {with}");
    }

    /// A voice at 1 kHz is heard at 2 kHz of the synth with Shift an octave up, and at 500 Hz an octave down.
    #[test]
    fn shift_moves_the_mouth() {
        for (shift, heard) in [(0.0, 1000.0), (12.0, 2000.0), (-12.0, 500.0)] {
            let mut bench = Bench::new("vocoder");
            bench.set("shift", shift);
            let tone = bench.add("tone");
            bench.set_of(tone, "pitch", 1000.0);
            bench.cable(tone, "sound", bench.under, "voice");
            saw(&mut bench, 50.0);
            let sound = bench.play(1.5);
            let round = |hertz: f64| -> f64 {
                let near =
                    (-2..=2).map(|k| power_at(&sound[24_000..], hertz + 50.0 * f64::from(k)));
                near.sum()
            };
            for other in [500.0, 1000.0, 2000.0] {
                let under = 10.0 * (round(heard) / round(other)).log10();
                assert!(other == heard || under > 25.0, "{shift} {other}: {under}");
            }
        }
    }

    /// While Freeze is down the vowel goes on, though nobody sings any more, and it ends as Freeze comes up.
    #[test]
    fn freeze_holds_the_vowel() {
        let mut bench = Bench::new("vocoder");
        speaks(&mut bench, &vowel(EE, 120.0)[..48_000]);
        saw(&mut bench, 110.0);
        bench.press("freeze", 36_000, Edge::Down);
        bench.press("freeze", 120_000, Edge::Up);
        let sound = bench.play(3.5);
        let (sung, held) = (
            level(&sound[24_000..36_000]),
            level(&sound[96_000..120_000]),
        );
        assert!(db(held / sung).abs() < 1.0, "{sung} {held}");
        assert!(level(&sound[150_000..]) < 1e-3 * sung);
        let steps = sound.windows(2).map(|w| (w[1] - w[0]).abs());
        let before = sound[..36_000].windows(2).map(|w| (w[1] - w[0]).abs());
        let (most, sung) = (steps.fold(0.0, f32::max), before.fold(0.0, f32::max));
        assert!(most <= 1.05 * sung, "{most} {sung}");
    }

    /// Everything thrown about at its worst, with a noise in both.
    #[test]
    fn it_holds_whatever_is_done_to_it() {
        let mut bench = Bench::new("vocoder");
        bench.set("attack", 0.0005);
        bench.set("release", 0.005);
        for i in 0..60 {
            let up = i % 2 == 0;
            bench.turn("shift", i * 1600, if up { 12.0 } else { -12.0 });
            bench.turn("sibilance", i * 1700, if up { 1.0 } else { 0.0 });
        }
        for input in ["voice", "synth"] {
            let hiss = bench.add("hiss");
            bench.set_of(hiss, "level", 1.0);
            bench.cable(hiss, "sound", bench.under, input);
        }
        let most = peak(&bench.play(3.0));
        assert!(most < 120.0, "{most}");
    }

    /// Another number of bands goes on from what there was: as loud as it is going to be, and with no leap in it.
    #[test]
    fn another_number_of_bands_goes_on() {
        let of = |many: usize| Vocoder {
            voice: In::at(0),
            synth: In::at(1),
            attack: In::at(2),
            release: In::at(3),
            shift: In::at(4),
            sibilance: In::at(5),
            freeze: In::at(6),
            mix: In::at(7),
            level: In::at(8),
            many,
            bands: bands(many),
            bank: Bank::of(&bands(many)),
            low: Tuned::new(900.0, FLAT),
            high: Tuned::new(3500.0, FLAT),
            evens: wave::toward(0.005),
            slow: wave::toward(0.02),
        };
        let voice = vowel(AH, 120.0);
        let plays = |was: usize, is: usize| -> Vec<f32> {
            let (one, other) = (of(was), of(is));
            let mut s = one.start();
            let each = voice[..48_000].iter().enumerate().map(|(i, v)| {
                let unit = if i < 24_000 { &one } else { &other };
                let mut ins = [0.0, 0.0, 0.003, 0.03, 0.0, 0.7, 0.0, 1.0, 0.0];
                let turn = (i as f64 * 110.0 / SECOND).fract();
                (ins[0], ins[1]) = (*v, 0.3 * (2.0 * turn - 1.0));
                Io::standing(&ins, |io| unit.step(&mut s, io)) as f32
            });
            each.collect()
        };
        let leap = |s: &[f32]| {
            s.windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0.0, f32::max)
        };
        for (was, is) in [(MOST, 8), (8, MOST), (12, MOST)] {
            let (out, before, after) = (plays(was, is), plays(was, was), plays(is, is));
            let off = db(level(&out[24_500..28_000]) / level(&after[24_500..28_000]));
            assert!(off.abs() < 1.5, "{was} {is}: {off}");
            let most = leap(&before[20_000..]).max(leap(&after[20_000..]));
            let there = leap(&out[23_990..26_000]);
            assert!(there < 1.3 * most, "{was} {is}: {there} {most}");
        }
    }
}
