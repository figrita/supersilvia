// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the beats of a piece of music are, for a timeline's clips to catch on.
//!
//! A beat is where sounds begin, at even steps. **How much begins** at each moment is what every
//! part of the spectrum gained since the last, added up; **how long a step is** is where that
//! repeats itself best; and the beats are the row of moments that has the most beginning in it
//! while its steps stay near that long, found for the whole piece at once (Ellis, *Beat Tracking
//! by Dynamic Programming*, 2007). A step may stretch, so music played by people is followed.
//!
//! It is a guess, and a good one for music with a pulse. Speech and noise have no steps to find,
//! and [`Listener::beats`] gives none where nothing repeats.

use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};
use std::sync::Arc;

/// Samples a moment is heard through, and how many it is from the next.
const HEARD: usize = 1024;
const HOP: usize = 256;

/// The bands loudness is taken in: enough that a hat is heard over a bass note.
const BANDS: usize = 24;

/// Tempos looked for, in beats a minute, and the one leaned to where two fit alike: the same
/// music repeats at half its beat and at twice.
const TEMPO: (f64, f64) = (60.0, 190.0);
const LEANED: f64 = 118.0;

/// How strongly a step is held to its length, against how much begins at its end.
const HELD: f64 = 90.0;

/// How well a piece has to repeat itself to have a beat, of 1.
const REPEATS: f64 = 0.16;

/// Hears a piece through once, in pieces of any length, and says where its beats are.
pub struct Listener {
    rate: f64,
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    /// Samples not yet heard through a whole window.
    waiting: Vec<f32>,
    spectrum: Vec<Complex<f32>>,
    /// Where each band begins and the last ends, in bins.
    bands: Vec<usize>,
    last: Vec<f32>,
    /// How much begins at each moment.
    begins: Vec<f32>,
}

impl Listener {
    /// For one channel at `rate` samples a second. 22050 is plenty.
    pub fn new(rate: u32) -> Self {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(HEARD);
        let window = (0..HEARD)
            .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / HEARD as f32).cos())
            .collect();
        // Even steps of pitch from 40 Hz to the top.
        let bin = f64::from(rate) / HEARD as f64;
        let (low, high) = (40.0f64, (f64::from(rate) / 2.0).min(11_000.0));
        let mut bands: Vec<usize> = Vec::with_capacity(BANDS + 1);
        for i in 0..=BANDS {
            let at = low * (high / low).powf(i as f64 / BANDS as f64) / bin;
            let next = bands.last().map_or(1, |b| b + 1);
            bands.push((at.round() as usize).max(next).min(HEARD / 2 + 1));
        }
        Self {
            rate: f64::from(rate),
            spectrum: fft.make_output_vec(),
            fft,
            window,
            // Out of silence, so a piece that begins on a beat has that one.
            waiting: vec![0.0; HEARD],
            bands,
            last: vec![0.0; BANDS],
            begins: Vec::new(),
        }
    }

    pub fn hear(&mut self, samples: &[f32]) {
        for piece in samples.chunks(HEARD) {
            self.waiting.extend_from_slice(piece);
            let mut from = 0;
            while self.waiting.len() - from >= HEARD {
                self.moment(from);
                from += HOP;
            }
            self.waiting.drain(..from);
        }
    }

    fn moment(&mut self, from: usize) {
        let heard = &self.waiting[from..from + HEARD];
        let mut heard: Vec<f32> = heard.iter().zip(&self.window).map(|(s, w)| s * w).collect();
        if self.fft.process(&mut heard, &mut self.spectrum).is_err() {
            return;
        }
        let mut gained = 0.0;
        for (i, (band, last)) in self.bands.windows(2).zip(&mut self.last).enumerate() {
            let power: f32 = self.spectrum[band[0]..band[1]]
                .iter()
                .map(Complex::norm_sqr)
                .sum();
            // As loud as it sounds, with what is under hearing left at nothing.
            let loud = (1.0 + 100.0 * power.sqrt() / HEARD as f32 * 4.0).ln();
            // A drum says where the beat is more than a hat does.
            let says = 2.0 - 1.6 * i as f32 / BANDS as f32;
            gained += says * (loud - *last).max(0.0);
            *last = loud;
        }
        self.begins.push(gained);
    }

    /// Where the beats are, in seconds from the first sample, in order.
    pub fn beats(&self) -> Vec<f64> {
        let hop = HOP as f64 / self.rate;
        let begins = settled(&self.begins, (0.5 / hop) as usize);
        let Some(step) = step(&begins, hop) else {
            return Vec::new();
        };
        // A moment is what is new in its window since the last, and a sound is new as soon as the
        // end of the window has reached it.
        let into = HEARD as f64 * (0.88 - 1.0) / self.rate;
        row(&begins, step)
            .into_iter()
            .map(|i| (i * hop + into).max(0.0))
            .collect()
    }
}

/// How much begins, with how much does all the time taken off and the piece's own strength
/// divided out, so a quiet piece is heard as a loud one is.
fn settled(begins: &[f32], around: usize) -> Vec<f64> {
    let mut sum = Vec::with_capacity(begins.len() + 1);
    sum.push(0.0f64);
    for b in begins {
        sum.push(sum[sum.len() - 1] + f64::from(*b));
    }
    let mut out: Vec<f64> = (0..begins.len())
        .map(|i| {
            let (from, to) = (i.saturating_sub(around), (i + around + 1).min(begins.len()));
            let mean = (sum[to] - sum[from]) / (to - from) as f64;
            (f64::from(begins[i]) - mean).max(0.0)
        })
        .collect();
    let power = out.iter().map(|v| v * v).sum::<f64>() / out.len().max(1) as f64;
    let strong = power.sqrt();
    if strong > 1e-6 {
        for v in &mut out {
            *v /= strong;
        }
    }
    // A beat is not so exact that a moment beside it is nothing.
    (0..out.len())
        .map(|i| {
            let at = |j: Option<usize>| j.and_then(|j| out.get(j)).copied().unwrap_or(0.0);
            0.5 * at(Some(i)) + 0.25 * (at(i.checked_sub(1)) + at(Some(i + 1)))
        })
        .collect()
}

/// How many moments a beat is, where the piece repeats itself.
fn step(begins: &[f64], hop: f64) -> Option<f64> {
    let longest = (60.0 / TEMPO.0 / hop).ceil() as usize;
    if begins.len() < longest * 4 {
        return None;
    }
    let alike = |lag: usize| -> f64 {
        let pairs = begins.iter().zip(&begins[lag..]);
        pairs.map(|(a, b)| a * b).sum::<f64>() / (begins.len() - lag) as f64
    };
    let mean = begins.iter().sum::<f64>() / begins.len() as f64;
    let whole = alike(0) - mean * mean;
    if whole <= 1e-9 {
        return None;
    }
    let shortest = (60.0 / TEMPO.1 / hop) as usize;
    let repeats: Vec<f64> = (0..=longest * 2 + 1)
        .map(|lag| (alike(lag) - mean * mean) / whole)
        .collect();
    // A beat repeats at two of itself as well, which a hat between two beats does not less.
    let fits = |lag: usize| {
        let leaned = (60.0 / (lag as f64 * hop) / LEANED).log2();
        (repeats[lag] + 0.5 * repeats[lag * 2]) * (-0.5 * (leaned / 0.9).powi(2)).exp()
    };
    let best = (shortest..=longest).max_by(|a, b| fits(*a).total_cmp(&fits(*b)))?;
    if repeats[best].max(repeats[best * 2]) < REPEATS {
        return None;
    }
    // Between moments, by the parabola through the three about it.
    let (a, b, c) = (repeats[best - 1], repeats[best], repeats[best + 1]);
    let bend = a - 2.0 * b + c;
    let off = if bend < -1e-9 {
        0.5 * (a - c) / bend
    } else {
        0.0
    };
    Some(best as f64 + off.clamp(-0.5, 0.5))
}

/// The moments that have the most beginning in them with about `step` between each and the next.
fn row(begins: &[f64], step: f64) -> Vec<f64> {
    let (near, far) = ((step / 2.0).round() as usize, (step * 2.0).round() as usize);
    let mut score = vec![0.0f64; begins.len()];
    let mut before: Vec<Option<usize>> = vec![None; begins.len()];
    let held: Vec<f64> = (near..=far)
        .map(|gap| -HELD * (gap as f64 / step).ln().powi(2))
        .collect();
    for i in 0..begins.len() {
        let best = (near..=far.min(i))
            .map(|gap| (i - gap, score[i - gap] + held[gap - near]))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        score[i] = begins[i];
        if let Some((from, so_far)) = best
            && so_far > 0.0
        {
            score[i] += so_far;
            before[i] = Some(from);
        }
    }
    // The last beat is the best of the last step's moments.
    let tail = begins.len().saturating_sub(step.ceil() as usize);
    let last = (tail..begins.len()).max_by(|a, b| score[*a].total_cmp(&score[*b]));
    let mut row: Vec<usize> = std::iter::successors(last, |i| before[*i]).collect();
    row.reverse();
    // None before the music or after it.
    let heard = |i: &&usize| {
        let (from, to) = (i.saturating_sub(2), (*i + 3).min(begins.len()));
        begins[from..to].iter().any(|b| *b > 0.25)
    };
    let first = row.iter().position(|i| heard(&i)).unwrap_or(row.len());
    let end = row.iter().rposition(|i| heard(&i)).map_or(first, |i| i + 1);
    row[first..end.max(first)]
        .iter()
        .map(|&i| {
            // Between moments, where what begins is most.
            let at = |j: usize| begins.get(j).copied().unwrap_or(0.0);
            let (a, b, c) = (if i > 0 { at(i - 1) } else { 0.0 }, at(i), at(i + 1));
            let bend = a - 2.0 * b + c;
            let off = if bend < -1e-9 {
                0.5 * (a - c) / bend
            } else {
                0.0
            };
            i as f64 + off.clamp(-0.5, 0.5)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 22_050;

    /// Drums at a tempo: a low thump on each beat, a snap on the second and fourth, a tick
    /// between, all of it over a held chord.
    fn drums(bpm: impl Fn(f64) -> f64, from: f64, secs: f64) -> (Vec<f32>, Vec<f64>) {
        let n = (secs * f64::from(RATE)) as usize;
        let mut out: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f64 / f64::from(RATE);
                let chord = [220.0, 277.2, 329.6].map(|f| (std::f64::consts::TAU * f * t).sin());
                (chord.iter().sum::<f64>() * 0.04) as f32
            })
            .collect();
        let mut noise = 1u32;
        let mut hit = |out: &mut [f32], at: f64, len: f64, sound: &dyn Fn(f64, f64) -> f64| {
            let from = (at * f64::from(RATE)) as usize;
            for i in 0..(len * f64::from(RATE)) as usize {
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let hiss = f64::from(noise >> 16) / 32768.0 - 1.0;
                if let Some(o) = out.get_mut(from + i) {
                    *o += sound(i as f64 / f64::from(RATE), hiss) as f32;
                }
            }
        };
        let (mut at, mut beats, mut n) = (from, Vec::new(), 0);
        while at < secs - 0.2 {
            beats.push(at);
            hit(&mut out, at, 0.2, &|t, _| {
                (-t * 18.0).exp() * (std::f64::consts::TAU * 60.0 * t).sin() * 0.7
            });
            if n % 2 == 1 {
                hit(&mut out, at, 0.1, &|t, hiss| (-t * 40.0).exp() * hiss * 0.4);
            }
            let step = 60.0 / bpm(at);
            hit(&mut out, at + step / 2.0, 0.04, &|t, hiss| {
                (-t * 120.0).exp() * hiss * 0.15
            });
            at += step;
            n += 1;
        }
        (out, beats)
    }

    fn heard(samples: &[f32]) -> Vec<f64> {
        let mut listener = Listener::new(RATE);
        for piece in samples.chunks(777) {
            listener.hear(piece);
        }
        listener.beats()
    }

    /// How many of the beats found lie within a frame of film of a real one, and how many real
    /// ones have one found on them.
    fn found(found: &[f64], real: &[f64]) -> (f64, f64) {
        let near = |a: &f64, of: &[f64]| of.iter().any(|b| (a - b).abs() < 1.0 / 24.0);
        let share = |a: &[f64], b: &[f64]| {
            a.iter().filter(|x| near(x, b)).count() as f64 / a.len().max(1) as f64
        };
        (share(found, real), share(real, found))
    }

    #[test]
    fn the_beats_of_drums_are_found_at_any_tempo() {
        for bpm in [72.0, 96.0, 120.0, 128.0, 145.0] {
            let (samples, real) = drums(|_| bpm, 0.8, 20.0);
            let beats = heard(&samples);
            let (right, all) = found(&beats, &real);
            assert!(right > 0.95 && all > 0.9, "{bpm}: {right} {all} {beats:?}");
        }
        // As fast as this, every other one will do.
        let (samples, real) = drums(|_| 170.0, 0.8, 20.0);
        let (right, all) = found(&heard(&samples), &real);
        assert!(right > 0.95 && all > 0.45, "{right} {all}");
    }

    #[test]
    fn a_beat_is_where_the_drum_is_hit() {
        let (samples, real) = drums(|_| 120.0, 0.5, 20.0);
        let beats = heard(&samples);
        let off: Vec<f64> = beats
            .iter()
            .filter_map(|b| {
                real.iter()
                    .map(|r| b - r)
                    .min_by(|a, b| a.abs().total_cmp(&b.abs()))
            })
            .collect();
        let mean = off.iter().sum::<f64>() / off.len() as f64;
        assert!(mean.abs() < 0.012, "{mean}");
    }

    #[test]
    fn a_tempo_that_drifts_is_followed() {
        let (samples, real) = drums(|t| 100.0 + t * 0.6, 0.4, 30.0);
        let (right, all) = found(&heard(&samples), &real);
        assert!(right > 0.9 && all > 0.9, "{right} {all}");
    }

    #[test]
    fn what_has_no_beat_has_none() {
        assert!(heard(&vec![0.0; RATE as usize * 12]).is_empty());
        let mut noise = 9u32;
        let hiss: Vec<f32> = (0..RATE * 12)
            .map(|_| {
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (noise >> 16) as f32 / 65536.0 - 0.5
            })
            .collect();
        assert!(heard(&hiss).is_empty());
        assert!(heard(&hiss[..4000]).is_empty(), "too short to say");
    }

    #[test]
    fn beats_begin_and_end_with_the_music() {
        let (mut samples, _) = drums(|_| 110.0, 0.0, 15.0);
        let quiet = vec![0.0; RATE as usize * 4];
        samples.splice(0..0, quiet.iter().copied());
        samples.extend(&quiet);
        let beats = heard(&samples);
        assert!(beats[0] > 3.8 && beats[0] < 5.2, "{}", beats[0]);
        assert!(beats[beats.len() - 1] < 19.6, "{beats:?}");
    }
}
