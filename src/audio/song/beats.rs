// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the beats of a whole sound are.
//!
//! The Beat Tracker hears a sound as it comes and can't look ahead. Here all of it is known, so the beats
//! are the one chain through the network's chances that is best from end to end: each on a likely place,
//! each about as far from the last as the tempo is there.

use super::Tempo;
use super::hear::{Heard, ONSETS};

/// The tempos looked for, in beats a minute.
const SLOWEST: f64 = 50.0;
const FASTEST: f64 = 210.0;
/// The one preferred where a song may be counted at two, and how far from it is less likely, in octaves.
const USUAL: f64 = 108.0;
const SPREAD: f64 = 0.85;
/// The least likely that the likeliest beat of a song is: silence and a hiss have none as likely.
const LIKELY: f32 = 0.15;
/// How dearly a beat that is early or late is paid for.
const TIGHT: f64 = 120.0;

/// The beats of `heard`, in seconds, or none where nothing repeats.
pub fn find(heard: &Heard, tempo: Tempo) -> Vec<f64> {
    if heard.chance.iter().copied().fold(0.0, f32::max) < LIKELY {
        return Vec::new();
    }
    let chance = level(&heard.chance);
    let whole = Repeats::of(&chance, 0, chance.len(), heard.rate);
    let Some(period) = whole.best(60.0 / FASTEST, 60.0 / SLOWEST, true) else {
        return Vec::new();
    };
    let period = match tempo {
        Tempo::Heard => period,
        Tempo::Half => period * 2.0,
        Tempo::Double => period * 0.5,
    };
    let periods = along(&chance, heard.rate, period);
    let rough = chain(&chance, &periods);
    let mut beats: Vec<f64> = (rough.iter())
        .map(|&i| sharpen(heard, top(&heard.chance, i) / heard.rate))
        .collect();
    smooth(&mut beats);
    trim(heard, &mut beats);
    beats
}

/// The chances about their own mean, as large as one another from song to song.
fn level(chance: &[f32]) -> Vec<f64> {
    let n = chance.len().max(1) as f64;
    let mean = chance.iter().map(|c| f64::from(*c)).sum::<f64>() / n;
    let power = |c: &f32| (f64::from(*c) - mean).powi(2);
    let size = (chance.iter().map(power).sum::<f64>() / n).sqrt().max(1e-6);
    chance
        .iter()
        .map(|c| (f64::from(*c) - mean) / size)
        .collect()
}

/// How a stretch is like itself, later by each lag.
struct Repeats {
    at: Vec<f64>,
    rate: f64,
}

impl Repeats {
    fn of(chance: &[f64], from: usize, to: usize, rate: f64) -> Self {
        let chance = &chance[from..to];
        let lags = ((6.0 * rate) as usize).min(chance.len() * 3 / 4);
        let whole = chance.iter().map(|c| c * c).sum::<f64>() / chance.len().max(1) as f64;
        let at = (0..lags).map(|lag| {
            let pairs = chance[lag..].iter().zip(chance);
            let sum: f64 = pairs.map(|(a, b)| a * b).sum();
            sum / (chance.len() - lag) as f64 / whole.max(1e-9)
        });
        Self {
            at: at.collect(),
            rate,
        }
    }

    fn lag(&self, seconds: f64) -> Option<f64> {
        let at = seconds * self.rate;
        let (i, part) = (at as usize, at.fract());
        Some(self.at.get(i)? * (1.0 - part) + self.at.get(i + 1)? * part)
    }

    /// How well a beat of `period` seconds fits: it repeats each beat, and not half way between two.
    fn fits(&self, period: f64) -> Option<f64> {
        let (mut on, mut off, mut n) = (0.0, 0.0, 0.0);
        for k in 1..=4 {
            let Some(there) = self.lag(f64::from(k) * period) else {
                break;
            };
            on += there;
            off += self.lag((f64::from(k) - 0.5) * period)?;
            n += 1.0;
        }
        (n > 0.0).then(|| (on - 0.5 * off) / n)
    }

    fn best(&self, from: f64, to: f64, usual: bool) -> Option<f64> {
        let (mut best, mut period) = ((0.02, None), from);
        while period <= to {
            let octaves = (60.0 / period / USUAL).log2() / SPREAD;
            let likely = if usual {
                (-0.5 * octaves * octaves).exp()
            } else {
                1.0
            };
            let score = self.fits(period).unwrap_or(0.0) * likely;
            if score > best.0 {
                best = (score, Some(period));
            }
            period *= 1.003;
        }
        best.1
    }
}

/// The seconds to a beat at each reading, near `period`: a band speeds up.
fn along(chance: &[f64], rate: f64, period: f64) -> Vec<f64> {
    let (half, step) = ((6.0 * rate) as usize, (2.0 * rate) as usize);
    let mut said: Vec<f64> = (0..chance.len())
        .step_by(step.max(1))
        .map(|at| {
            let (from, to) = (at.saturating_sub(half), (at + half).min(chance.len()));
            let here = Repeats::of(chance, from, to, rate);
            here.best(period * 0.86, period * 1.16, false)
                .unwrap_or(period)
        })
        .collect();
    // One that is alone in what it says heard wrong.
    let as_said = said.clone();
    for (i, to) in said.iter_mut().enumerate() {
        let near = &as_said[i.saturating_sub(3)..(i + 4).min(as_said.len())];
        let mut near = near.to_vec();
        near.sort_by(f64::total_cmp);
        *to = near[near.len() / 2];
    }
    (0..chance.len())
        .map(|i| said[(i / step.max(1)).min(said.len() - 1)] * rate)
        .collect()
}

/// The best chain of readings.
fn chain(chance: &[f64], periods: &[f64]) -> Vec<usize> {
    let mut best = vec![0.0; chance.len()];
    let mut from = vec![usize::MAX; chance.len()];
    for i in 0..chance.len() {
        let period = periods[i];
        let (near, far) = ((period * 0.6) as usize, (period * 1.6) as usize);
        let mut score = 0.0;
        for gap in near.max(1)..=far.min(i) {
            let off = (gap as f64 / period).ln();
            let it = best[i - gap] - TIGHT * off * off;
            if it > score {
                (score, from[i]) = (it, i - gap);
            }
        }
        best[i] = score + chance[i];
    }
    let tail = periods.last().map_or(0, |p| *p as usize);
    let last = chance.len().saturating_sub(tail.max(1))..chance.len();
    let mut at = last.max_by(|a, b| best[*a].total_cmp(&best[*b]));
    let mut out = Vec::new();
    while let Some(i) = at {
        out.push(i);
        at = (from[i] != usize::MAX).then_some(from[i]);
    }
    out.reverse();
    out
}

/// Where between the readings the top of a peak is.
fn top(of: &[f32], i: usize) -> f64 {
    if i == 0 || i + 1 >= of.len() {
        return i as f64;
    }
    let (before, top, after) = (f64::from(of[i - 1]), f64::from(of[i]), f64::from(of[i + 1]));
    let bend = before - 2.0 * top + after;
    if bend > -1e-9 {
        return i as f64;
    }
    i as f64 + (0.5 * (before - after) / bend).clamp(-0.5, 0.5)
}

/// The beat at `at` seconds, where what begins there begins.
fn sharpen(heard: &Heard, at: f64) -> f64 {
    const REACH: i64 = 7;
    let middle = (at * ONSETS).round() as i64;
    let near = |i: i64| {
        let begins = usize::try_from(i).ok().and_then(|i| {
            let (all, low) = (heard.all.get(i)?, heard.low.get(i)?);
            Some(all + 0.5 * low)
        });
        let off = (i as f64 - at * ONSETS) / 4.0;
        f64::from(begins.unwrap_or(0.0)) * (-0.5 * off * off).exp()
    };
    let (mut sum, mut of) = (0.0, 0.0);
    for i in middle - REACH..=middle + REACH {
        // Squared, so that it is the tallest that says and not how many there are.
        let w = near(i).powi(2);
        sum += w * i as f64;
        of += w;
    }
    if of > 1e-9 { sum / of / ONSETS } else { at }
}

/// Each beat moved to the line through those round it: a player is early by a little and a beat is not.
fn smooth(beats: &mut [f64]) {
    const SIDE: usize = 4;
    let as_found = beats.to_vec();
    for (i, to) in beats.iter_mut().enumerate() {
        let from = i.saturating_sub(SIDE);
        let near = &as_found[from..(i + SIDE + 1).min(as_found.len())];
        if near.len() < 4 {
            continue;
        }
        let n = near.len() as f64;
        let (mx, my) = ((n - 1.0) * 0.5, near.iter().sum::<f64>() / n);
        let (mut up, mut over) = (0.0, 0.0);
        for (x, y) in near.iter().enumerate() {
            up += (x as f64 - mx) * (y - my);
            over += (x as f64 - mx).powi(2);
        }
        let line = my + up / over * ((i - from) as f64 - mx);
        // A beat that is far from the line is where the tempo turns, and is left.
        if (line - *to).abs() < 0.03 {
            *to = line;
        }
    }
}

/// Without the beats counted into the silence at either end.
fn trim(heard: &Heard, beats: &mut Vec<f64>) {
    let loudest = heard.level.iter().copied().fold(0.0, f32::max);
    let is_silent = |at: f64| {
        let from = (at * ONSETS) as usize;
        let to = (from + (0.5 * ONSETS) as usize).min(heard.level.len());
        let here = heard.level.get(from.min(to)..to).unwrap_or_default();
        here.iter().copied().fold(0.0, f32::max) < loudest * 1e-5
    };
    while beats.last().is_some_and(|at| is_silent(*at)) {
        beats.pop();
    }
    let first = beats.iter().position(|at| !is_silent(*at));
    beats.drain(..first.unwrap_or(0));
}
