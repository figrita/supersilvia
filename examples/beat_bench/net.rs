// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 the aubio-ledfx contributors
//
// Ported to Rust from aubio-ledfx (https://github.com/LedFx/aubio-ledfx) at 6b9c844:
// src/tempo/beatnn.c and src/nn/nn.c. aubio is free software: you can redistribute it and/or
// modify it under the terms of the GNU General Public License as published by the Free Software
// Foundation, either version 3 of the License, or (at your option) any later version. It is
// distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the
// implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the GNU General
// Public License for more details: it is in COPYING, beside this file.

//! The network that hears beats: a sixtieth of a second of mono sound in, the chance of a beat
//! and of a downbeat out.
//!
//! aubio's `beatnn`: 48 mel bands of a 34 ms spectrum, how far each is over its running mean and
//! how far it rose, through seven causal convolutions and a GRU. It hears no future sample, so
//! what it answers is about [`LATENCY`] hops before the end of the hop it was given.
//!
//! The FFT's length follows the sample rate and is not a power of two, where aubio's is. Its
//! bins then stand at the frequencies the network was trained on, whatever the rate, and no
//! resampler is needed.

use half::f16;
use realfft::num_complex::Complex32;
use realfft::{RealFftPlanner, RealToComplex};
use std::sync::Arc;

/// Hops to a second.
pub const HOPS: u32 = 60;

/// How many hops before the end of the newest one an answer is about.
pub const LATENCY: usize = 2;

/// Numbers in the weights.
pub const WEIGHTS: usize = 124_434;

const BANDS: usize = 48;
const INPUTS: usize = 2 * BANDS;
const CHANNELS: usize = 48;
const HIDDEN: usize = 128;
const KERNEL: usize = 3;
const DILATIONS: [usize; 7] = [1, 2, 4, 8, 16, 32, 64];

/// The spectrum's window, in seconds, and the mel bands' ends, in Hz.
const WINDOW: f64 = 1024.0 / 30_000.0;
const LOW: f64 = 30.0;
const HIGH: f64 = 15_000.0;

/// The time constant of a band's running mean, in seconds, and what keeps silence off `ln(0)`.
const MEAN: f64 = 3.0;
const FLOOR: f32 = 1e-5;

/// The loudest sample let in. Full scale is 1.
const LOUDEST: f32 = 16.0;

/// The chance, 0 to 1, that a beat and that a downbeat fell [`LATENCY`] hops before the end of
/// the hop.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Heard {
    pub beat: f32,
    pub downbeat: f32,
}

/// Rows of weights, each with its bias.
struct Layer {
    weights: Vec<f32>,
    bias: Vec<f32>,
}

impl Layer {
    /// Output `row`: its bias and its weights' product with `x`.
    fn row(&self, row: usize, x: &[f32]) -> f32 {
        self.bias[row] + dot(&self.weights[row * x.len()..][..x.len()], x)
    }
}

/// One dilated causal convolution, and the inputs it still looks back on.
struct Conv {
    layer: Layer,
    inputs: usize,
    dilation: usize,
    /// The last `span` inputs, a ring. `next` is where the newest goes.
    past: Vec<f32>,
    span: usize,
    next: usize,
}

impl Conv {
    /// Takes `x` in, and writes what comes out, floored at zero.
    fn step(&mut self, x: &[f32], out: &mut [f32; CHANNELS]) {
        let n = self.inputs;
        self.past[self.next * n..][..n].copy_from_slice(x);
        // The slot after the newest is the oldest, which the kernel's first tap reads.
        self.next = (self.next + 1) % self.span;
        for (row, out) in out.iter_mut().enumerate() {
            let sum: f32 = (0..KERNEL)
                .map(|tap| {
                    let slot = (self.next + tap * self.dilation) % self.span;
                    dot(
                        &self.layer.weights[(row * KERNEL + tap) * n..][..n],
                        &self.past[slot * n..][..n],
                    )
                })
                .sum();
            *out = (self.layer.bias[row] + sum).max(0.0);
        }
    }
}

/// A mel band: the first bin under its triangle, and the triangle.
struct Band {
    first: usize,
    weights: Vec<f32>,
}

/// The network and all it remembers. It allocates in [`Net::new`] and nowhere else.
pub struct Net {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    /// The newest samples, a window's worth, oldest first.
    sound: Vec<f32>,
    windowed: Vec<f32>,
    spectrum: Vec<Complex32>,
    scratch: Vec<Complex32>,
    bands: Vec<Band>,
    /// What the features are standardized by.
    mean: Vec<f32>,
    scale: Vec<f32>,
    convs: Vec<Conv>,
    from_input: Layer,
    from_hidden: Layer,
    out: Layer,
    /// How much of a running mean a hop keeps.
    keep: f32,
    started: bool,
    level: [f32; BANDS],
    running: [f32; BANDS],
    hidden: [f32; HIDDEN],
}

impl Net {
    /// Samples to a hop at `rate`.
    pub fn hop_len(rate: u32) -> usize {
        (rate / HOPS) as usize
    }

    /// The network on its weights, [`WEIGHTS`] little-endian `f16`s, for sound at `rate`.
    ///
    /// # Panics
    /// `weights` is another length.
    pub fn new(weights: &[u8], rate: u32) -> Self {
        let (halves, _) = weights.as_chunks::<2>();
        assert_eq!(halves.len(), WEIGHTS, "the weights are another network's");
        let mut rest = halves.iter().map(|b| f16::from_le_bytes(*b).to_f32());
        let mut take = |n: usize| rest.by_ref().take(n).collect::<Vec<f32>>();

        let mean = take(INPUTS);
        let scale = take(INPUTS);
        let convs = DILATIONS
            .iter()
            .enumerate()
            .map(|(i, &dilation)| {
                let inputs = if i == 0 { INPUTS } else { CHANNELS };
                let span = (KERNEL - 1) * dilation + 1;
                Conv {
                    layer: Layer {
                        weights: take(CHANNELS * KERNEL * inputs),
                        bias: take(CHANNELS),
                    },
                    inputs,
                    dilation,
                    past: vec![0.0; span * inputs],
                    span,
                    next: 0,
                }
            })
            .collect();
        // Both of the GRU's weights come before both of its biases.
        let (input, hidden) = (take(3 * HIDDEN * CHANNELS), take(3 * HIDDEN * HIDDEN));
        let from_input = Layer {
            weights: input,
            bias: take(3 * HIDDEN),
        };
        let from_hidden = Layer {
            weights: hidden,
            bias: take(3 * HIDDEN),
        };
        let out = Layer {
            weights: take(2 * HIDDEN),
            bias: take(2),
        };

        let hz = f64::from(rate);
        let len = (WINDOW * hz).round() as usize;
        let fft = RealFftPlanner::new().plan_fft_forward(len);
        // A Hann window, scaled so that a tone reads the same through a window of any length.
        let window = (0..len)
            .map(|i| {
                let turn = std::f64::consts::TAU * i as f64 / len as f64;
                (0.5 * (1.0 - turn.cos()) * 1024.0 / len as f64) as f32
            })
            .collect();
        Self {
            window,
            sound: vec![0.0; len],
            windowed: fft.make_input_vec(),
            spectrum: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            bands: bands(hz, len),
            mean,
            scale,
            convs,
            from_input,
            from_hidden,
            out,
            keep: (-(Self::hop_len(rate) as f64) / (MEAN * hz)).exp() as f32,
            started: false,
            level: [0.0; BANDS],
            running: [0.0; BANDS],
            hidden: [0.0; HIDDEN],
        }
    }

    /// Forgets everything heard.
    pub fn reset(&mut self) {
        self.sound.fill(0.0);
        for conv in &mut self.convs {
            conv.past.fill(0.0);
            conv.next = 0;
        }
        self.started = false;
        self.hidden = [0.0; HIDDEN];
    }

    /// Takes in the next [`Net::hop_len`] samples. A sample that is not a number is silence.
    pub fn hop(&mut self, samples: &[f32]) -> Heard {
        let len = self.sound.len();
        self.sound.copy_within(samples.len().., 0);
        for (kept, &sample) in self.sound[len - samples.len()..].iter_mut().zip(samples) {
            *kept = if sample.is_finite() {
                sample.clamp(-LOUDEST, LOUDEST)
            } else {
                0.0
            };
        }

        let mut features = self.features();
        for ((x, mean), scale) in features.iter_mut().zip(&self.mean).zip(&self.scale) {
            *x = (*x - mean) * scale;
        }

        let mut x = [0.0; CHANNELS];
        for (i, conv) in self.convs.iter_mut().enumerate() {
            let before = x;
            conv.step(if i == 0 { &features } else { &before }, &mut x);
        }

        // PyTorch's GRU: the gates' rows are reset, update, new.
        let from_input: [f32; 3 * HIDDEN] = std::array::from_fn(|i| self.from_input.row(i, &x));
        let from_hidden: [f32; 3 * HIDDEN] =
            std::array::from_fn(|i| self.from_hidden.row(i, &self.hidden));
        for (i, hidden) in self.hidden.iter_mut().enumerate() {
            let reset = sigmoid(from_input[i] + from_hidden[i]);
            let update = sigmoid(from_input[HIDDEN + i] + from_hidden[HIDDEN + i]);
            let new = (from_input[2 * HIDDEN + i] + reset * from_hidden[2 * HIDDEN + i]).tanh();
            *hidden = (1.0 - update) * new + update * *hidden;
        }
        Heard {
            beat: sigmoid(self.out.row(0, &self.hidden)),
            downbeat: sigmoid(self.out.row(1, &self.hidden)),
        }
    }

    /// Each band's level over its running mean, then each band's rise since the last hop.
    fn features(&mut self) -> [f32; INPUTS] {
        for ((out, sample), window) in self.windowed.iter_mut().zip(&self.sound).zip(&self.window) {
            *out = sample * window;
        }
        self.fft
            .process_with_scratch(&mut self.windowed, &mut self.spectrum, &mut self.scratch)
            .expect("the buffers are the plan's own");
        let mut features = [0.0; INPUTS];
        for (b, band) in self.bands.iter().enumerate() {
            let bins = &self.spectrum[band.first..];
            let sum: f32 = (band.weights.iter().zip(bins))
                .map(|(w, bin)| w * bin.norm_sqr().sqrt())
                .sum();
            let level = (sum + FLOOR).ln();
            if !self.started {
                self.level[b] = level;
                self.running[b] = level;
            }
            self.running[b] = self.keep * self.running[b] + (1.0 - self.keep) * level;
            features[b] = level - self.running[b];
            features[BANDS + b] = (level - self.level[b]).max(0.0);
            self.level[b] = level;
        }
        self.started = true;
        features
    }
}

/// Slaney's mel bands over the bins of an FFT `len` long, each triangle of unit area.
fn bands(rate: f64, len: usize) -> Vec<Band> {
    let bend = 27.0 / 6.4_f64.ln();
    let mel = |hz: f64| {
        if hz < 1000.0 {
            hz * 0.015
        } else {
            15.0 + bend * (hz / 1000.0).ln()
        }
    };
    let hz = |mel: f64| {
        if mel < 15.0 {
            mel / 0.015
        } else {
            1000.0 * ((mel - 15.0) / bend).exp()
        }
    };
    let top = HIGH.min(rate / 2.0);
    let (from, to) = (mel(LOW), mel(top));
    let edge = |i: usize| hz(from + (to - from) * i as f64 / (BANDS + 1) as f64).min(top);
    (0..BANDS)
        .map(|b| {
            let (low, peak, high) = (edge(b), edge(b + 1), edge(b + 2));
            let height = 2.0 / (high - low);
            let at = |bin: usize| bin as f64 * rate / len as f64;
            let inside = |bin: &usize| at(*bin) > low && at(*bin) < high;
            let first = (0..=len / 2).find(inside).unwrap_or(0);
            let weights = (first..=len / 2)
                .take_while(inside)
                .map(|bin| {
                    let f = at(bin);
                    let side = if f < peak {
                        (f - low) / (peak - low)
                    } else {
                        (high - f) / (high - peak)
                    };
                    (height * side) as f32
                })
                .collect();
            Band { first, weights }
        })
        .collect()
}

/// A sum of products, eight at a time: written out, since the compiler may not reorder a sum of
/// floats and so will not vectorize the plain one.
pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    let (a8, a_rest) = a.as_chunks::<8>();
    let (b8, b_rest) = b.as_chunks::<8>();
    let mut sums = [0.0_f32; 8];
    for (a, b) in a8.iter().zip(b8) {
        for ((sum, a), b) in sums.iter_mut().zip(a).zip(b) {
            *sum += a * b;
        }
    }
    let rest: f32 = a_rest.iter().zip(b_rest).map(|(a, b)| a * b).sum();
    sums.iter().sum::<f32>() + rest
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aubio;
    use std::f64::consts::TAU;

    /// The weights and the fixture out of an aubio-ledfx checkout, or `None` where there is
    /// none.
    fn given() -> Option<(Vec<u8>, Vec<Heard>)> {
        let root = aubio::checkout()?;
        let weights = aubio::weights(&root.join("src/tempo/beatnn_weights.h")).unwrap();
        let fixture = aubio::fixture(&root.join("tests/src/tempo/beatnn-fixture.h")).unwrap();
        Some((weights, fixture))
    }

    /// The signal aubio's fixture was made from: a kick at 124 BPM with noise between, and two
    /// tones from the fifth second.
    fn signal(rate: u32, seconds: u32) -> Vec<f32> {
        const NOTES: [f64; 4] = [220.0, 261.6, 196.0, 246.9];
        let beat = 60.0 / 124.0;
        let mut random = 1_u32;
        (0..rate * seconds)
            .map(|i| {
                let t = f64::from(i) / f64::from(rate);
                let (on, off) = (t % beat, (t + beat / 2.0) % beat);
                random = random.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let noise = f64::from((random >> 9) & 0xffff) / 32_768.0 - 1.0;
                let mut s = 0.5 * (-on / 0.08).exp() * (TAU * 55.0 * on).sin()
                    + 0.05 * noise * (-off / 0.015).exp();
                if t >= 5.0 {
                    let f = NOTES[(t / (2.0 * beat)) as usize % 4];
                    s += 0.06 * ((TAU * f * t).sin() + (TAU * 1.5 * f * t).sin());
                }
                s as f32
            })
            .collect()
    }

    /// Kicks and tones with nothing random in them, so that every rate is given the same sound.
    fn tones(rate: u32, seconds: u32) -> Vec<f32> {
        let beat = 60.0 / 124.0;
        (0..rate * seconds)
            .map(|i| {
                let t = f64::from(i) / f64::from(rate);
                let on = t % beat;
                let kick = 0.5 * (-on / 0.08).exp() * (TAU * 55.0 * on).sin();
                let pluck = 0.1 * (-on / 0.2).exp() * (TAU * 440.0 * on).sin();
                (kick + pluck + 0.05 * (TAU * 220.0 * t).sin()) as f32
            })
            .collect()
    }

    fn all(net: &mut Net, rate: u32, sound: &[f32]) -> Vec<Heard> {
        (sound.chunks_exact(Net::hop_len(rate)))
            .map(|hop| net.hop(hop))
            .collect()
    }

    fn furthest(a: &[Heard], b: &[Heard]) -> f32 {
        assert_eq!(a.len(), b.len());
        (a.iter().zip(b))
            .map(|(a, b)| (a.beat - b.beat).abs().max((a.downbeat - b.downbeat).abs()))
            .fold(0.0, f32::max)
    }

    #[test]
    fn it_hears_what_aubio_says_it_hears() {
        let Some((weights, fixture)) = given() else {
            return;
        };
        let heard = all(&mut Net::new(&weights, 30_000), 30_000, &signal(30_000, 10));
        let off = furthest(&heard, &fixture);
        eprintln!("furthest from the fixture, on f16 weights: {off:.1e}");
        assert!(off < 1e-3, "{off}");
    }

    #[test]
    fn it_hears_the_same_at_every_rate() {
        let Some((weights, _)) = given() else {
            return;
        };
        let trained = all(&mut Net::new(&weights, 30_000), 30_000, &tones(30_000, 12));
        for rate in [44_100, 48_000, 96_000] {
            let heard = all(&mut Net::new(&weights, rate), rate, &tones(rate, 12));
            let off = furthest(&heard, &trained);
            let mean = (heard.iter().zip(&trained))
                .map(|(a, b)| (a.beat - b.beat).abs())
                .sum::<f32>()
                / heard.len() as f32;
            eprintln!("{rate} Hz: furthest from 30 kHz {off:.4}, on average {mean:.4}");
            assert!(off < 0.03 && mean < 0.002, "{rate} Hz: {off} {mean}");
        }
    }

    #[test]
    fn a_reset_and_the_same_sound_give_the_same_to_the_bit() {
        let Some((weights, _)) = given() else {
            return;
        };
        let sound = signal(48_000, 4);
        let mut net = Net::new(&weights, 48_000);
        let first = all(&mut net, 48_000, &sound);
        net.reset();
        assert_eq!(all(&mut net, 48_000, &sound), first);
    }

    #[test]
    fn a_block_of_nothing_a_number_can_be_leaves_nothing_behind() {
        let Some((weights, _)) = given() else {
            return;
        };
        let mut net = Net::new(&weights, 48_000);
        for bad in [f32::NAN, f32::INFINITY, f32::MAX] {
            net.hop(&[bad; 800]);
        }
        for heard in all(&mut net, 48_000, &signal(48_000, 2)) {
            assert!((0.0..=1.0).contains(&heard.beat), "{heard:?}");
            assert!((0.0..=1.0).contains(&heard.downbeat), "{heard:?}");
        }
    }

    #[test]
    fn a_dot_product_counts_what_is_left_over_eight() {
        let a: Vec<f32> = (0..19_u8).map(f32::from).collect();
        assert!((dot(&a, &a) - 2109.0).abs() < f32::EPSILON);
    }
}
