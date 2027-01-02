// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is measured of a sound before anything is concluded: where beats may be, what begins, how loud
//! it is, and which notes are in it. It is the slow part, and is done once for a file.

use crate::audio::beat::WEIGHTS;
use crate::audio::beat::net::{LATENCY, Net};
use crate::audio::track::RATE;
use realfft::{RealFftPlanner, RealToComplex};
use std::sync::Arc;

/// Samples from one reading of what begins to the next, and how many each is of.
pub const HOP: usize = 256;
const LONG: usize = 1024;
/// How many of those readings there are in a second.
pub const ONSETS: f64 = RATE as f64 / HOP as f64;

/// The notes are read from a quarter of the samples, which is enough under 2 kHz and tells notes apart
/// an octave lower.
const THIN: usize = 4;
const NOTES: usize = 4096;
const NOTES_HOP: usize = 600;
/// How many readings of the notes there are in a second.
pub const CHROMAS: f64 = RATE as f64 / (THIN * NOTES_HOP) as f64;

/// Seconds the network hears before the first, which are the beginning of the sound itself: it knows
/// nothing at first, and a loop of two bars would be over before it does.
const WARM: usize = 10;

/// How much there is of each of the twelve notes, from C.
pub type Chroma = [f32; 12];

#[derive(Debug, Default)]
pub struct Heard {
    /// How long it is, in samples.
    pub len: usize,
    /// How many of `chance` there are in a second.
    pub rate: f64,
    /// The chance of a beat.
    pub chance: Vec<f32>,
    /// What begins: under 150 Hz, over 2 kHz, and everywhere.
    pub low: Vec<f32>,
    pub high: Vec<f32>,
    pub all: Vec<f32>,
    /// Its level, a mean of squares.
    pub level: Vec<f32>,
    pub notes: Notes,
}

/// What is heard of notes, [`CHROMAS`] times a second.
#[derive(Debug, Default)]
pub struct Notes {
    /// All of them, and those under middle C.
    pub chroma: Vec<Chroma>,
    pub bass: Vec<Chroma>,
    /// Those over the bass, which are what a chord is known by, and those a bass may play, which say what
    /// its root is.
    pub upper: Vec<Chroma>,
    pub lowest: Vec<Chroma>,
    /// How far from 440 Hz its A is, in semitones.
    pub tuning: f32,
}

impl Heard {
    pub fn of(sound: &[f32]) -> Self {
        // None of the three needs another.
        std::thread::scope(|on| {
            let chance = on.spawn(|| chance(sound));
            let notes = on.spawn(|| notes(sound));
            let mut heard = Self {
                len: sound.len(),
                rate: f64::from(RATE) / Net::hop_len(RATE) as f64,
                ..Self::default()
            };
            heard.begins(sound);
            heard.chance = chance.join().unwrap_or_default();
            heard.notes = notes.join().unwrap_or_default();
            heard
        })
    }

    /// What begins where, and how loud it is.
    fn begins(&mut self, sound: &[f32]) {
        let mut spectrum = Spectrum::new(LONG);
        let bin = |hz: f32| (hz * LONG as f32 / RATE as f32).round() as usize;
        let (bass, treble, top) = (bin(150.0).max(2), bin(2000.0), bin(12_000.0));
        // Looked back on, the two before the last: what begins takes longer than one.
        let mut past = vec![vec![0.0_f32; top]; 3];
        for n in 0..sound.len().div_ceil(HOP) {
            let now = spectrum.of(sound, (n * HOP) as i64 - LONG as i64 / 2);
            let now: Vec<f32> = now[..top].iter().map(|v| (1.0 + 50.0 * v).ln()).collect();
            let before = &past[n % 3];
            let rise = |from: usize, to: usize| {
                let bins = now[from..to].iter().zip(&before[from..to]);
                bins.map(|(a, b)| (a - b).max(0.0)).sum::<f32>() / (to - from) as f32
            };
            self.low.push(rise(1, bass));
            self.high.push(rise(treble, top));
            self.all.push(rise(1, top));
            past[n % 3] = now;
            let span = &sound[n * HOP..(n * HOP + HOP).min(sound.len())];
            let power = span.iter().map(|v| v * v).sum::<f32>();
            self.level.push(power / span.len() as f32);
        }
    }
}

/// The chance of a beat at each sixtieth of a second, where it is and not where it was heard.
fn chance(sound: &[f32]) -> Vec<f32> {
    let mut net = Net::new(WEIGHTS, RATE);
    let hop = Net::hop_len(RATE);
    let warm = sound.len().min(WARM * RATE as usize) / hop;
    for block in sound.chunks_exact(hop).take(warm) {
        net.hop(block);
    }
    let mut out = Vec::with_capacity(sound.len() / hop + 1);
    let silence = vec![0.0; hop];
    let mut last = vec![0.0; hop];
    for block in sound.chunks(hop) {
        last.fill(0.0);
        last[..block.len()].copy_from_slice(block);
        out.push(net.hop(&last));
    }
    // What is said of the last of it is said after it. The end of a hop is the next one's place.
    let late = LATENCY - 1;
    out.extend((0..late).map(|_| net.hop(&silence)));
    out.drain(..late);
    out
}

fn notes(sound: &[f32]) -> Notes {
    let thin = thinned(sound);
    let mut spectrum = Spectrum::new(NOTES);
    let rate = RATE as f32 / THIN as f32;
    let key = |bin: f32| 69.0 + 12.0 * (bin * rate / NOTES as f32 / 440.0).log2();
    let bin = |hz: f32| (hz * NOTES as f32 / rate) as usize;
    let (lowest, highest, middle) = (bin(36.0), bin(2000.0), key(bin(260.0) as f32));
    // Lower than this is a bass or a drum, and is heard apart.
    let low = key(bin(55.0) as f32 - 0.5);
    // Each peak of each spectrum: its key, and how tall it is.
    let mut peaks: Vec<Vec<(f32, f32)>> = Vec::new();
    // Where between two keys they are, as the sum of arrows round a circle.
    let (mut x, mut y) = (0.0, 0.0);
    for n in 0..thin.len().div_ceil(NOTES_HOP) {
        let now = spectrum.of(&thin, (n * NOTES_HOP) as i64 - NOTES as i64 / 2);
        let mut found = Vec::new();
        for i in lowest..highest {
            let (before, top, after) = (now[i - 1], now[i], now[i + 1]);
            if top <= before || top < after || top < 1e-5 {
                continue;
            }
            let off = 0.5 * (before - after) / (before - 2.0 * top + after);
            let at = key(i as f32 + off);
            let tall = top.sqrt();
            let turn = at * std::f32::consts::TAU;
            // Low ones are read too coarsely to tune by.
            if at > 57.0 {
                x += tall * turn.cos();
                y += tall * turn.sin();
            }
            found.push((at, tall));
        }
        peaks.push(found);
    }
    let mut notes = Notes {
        tuning: y.atan2(x) / std::f32::consts::TAU,
        ..Notes::default()
    };
    let tuning = notes.tuning;
    for found in peaks {
        let (upper, lowest) = over_and_under(&found, tuning);
        notes.upper.push(upper);
        notes.lowest.push(lowest);
        let (mut all, mut bass) = ([0.0; 12], [0.0; 12]);
        for (at, tall) in found.into_iter().filter(|(at, _)| *at >= low) {
            let note = (at - tuning).round().rem_euclid(12.0) as usize % 12;
            all[note] += tall;
            if at < middle {
                bass[note] += tall;
            }
        }
        notes.chroma.push(all);
        notes.bass.push(bass);
    }
    notes
}

/// The keys a bass plays, from the low E of one, and the lowest of a chord over it.
const BASS: std::ops::Range<usize> = 28..55;
const UPPER: usize = 48;

/// How much there is of each note over the bass, and of each that a bass may play.
fn over_and_under(peaks: &[(f32, f32)], tuning: f32) -> (Chroma, Chroma) {
    let mut keys = [0.0_f32; 128];
    for (at, tall) in peaks {
        if let Some(key) = keys.get_mut((at - tuning).round().max(0.0) as usize) {
            *key = key.max(*tall);
        }
    }
    let (mut upper, mut lowest) = ([0.0; 12], [0.0; 12]);
    for (key, tall) in keys.iter().enumerate().skip(UPPER) {
        upper[key % 12] += tall;
    }
    for key in BASS {
        let own = keys[key] * keys[key];
        // One that is played has what rings over it, which a drum and a hum don't. What is there without it is
        // another note's, so no more than goes with it is counted.
        let mut sum = own;
        for (over, part) in [(12, 0.6), (19, 0.36), (24, 0.216)] {
            sum += part * (keys[key + over] * keys[key + over]).min(3.0 * own);
        }
        lowest[key % 12] += sum.sqrt();
    }
    (upper, lowest)
}

/// A quarter of the samples, with nothing in them from over what they can hold.
fn thinned(sound: &[f32]) -> Vec<f32> {
    const REACH: i64 = 32;
    let taps: Vec<f32> = (-REACH..=REACH)
        .map(|i| {
            let turn = std::f32::consts::PI * i as f32;
            let wave = if i == 0 {
                0.2
            } else {
                (turn * 0.2).sin() / turn
            };
            wave * (0.5 + 0.5 * (turn / (REACH + 1) as f32).cos())
        })
        .collect();
    let at = |i: i64| usize::try_from(i).ok().and_then(|i| sound.get(i).copied());
    (0..sound.len().div_ceil(THIN))
        .map(|n| {
            let from = (n * THIN) as i64 - REACH;
            let near = (from..).zip(&taps);
            near.map(|(i, tap)| at(i).unwrap_or(0.0) * tap).sum()
        })
        .collect()
}

/// How much there is of each frequency in a stretch of a sound.
struct Spectrum {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    from: Vec<f32>,
    bins: Vec<realfft::num_complex::Complex32>,
    sizes: Vec<f32>,
}

impl Spectrum {
    fn new(len: usize) -> Self {
        let fft = RealFftPlanner::new().plan_fft_forward(len);
        let turn = std::f32::consts::TAU / len as f32;
        Self {
            window: (0..len)
                .map(|i| 0.5 - 0.5 * (turn * i as f32).cos())
                .collect(),
            from: fft.make_input_vec(),
            bins: fft.make_output_vec(),
            sizes: vec![0.0; len / 2 + 1],
            fft,
        }
    }

    /// Of the stretch from sample `at` on, which is silent where there is no sound.
    fn of(&mut self, sound: &[f32], at: i64) -> &[f32] {
        for ((to, window), i) in self.from.iter_mut().zip(&self.window).zip(at..) {
            let sample = usize::try_from(i).ok().and_then(|i| sound.get(i));
            *to = sample.map_or(0.0, |s| if s.is_finite() { s * window } else { 0.0 });
        }
        // The lengths are the plan's own, which is all it can refuse.
        let _ = self.fft.process(&mut self.from, &mut self.bins);
        let scale = 2.0 / self.window.len() as f32;
        for (size, bin) in self.sizes.iter_mut().zip(&self.bins) {
            *size = bin.norm() * scale;
        }
        &self.sizes
    }
}
