// SPDX-License-Identifier: AGPL-3.0-or-later

//! What each beat is like, how many of them make a bar, and which one is the first.

use super::hear::{CHROMAS, Chroma, Heard, ONSETS};

/// How many parts of a beat are told apart.
const PARTS: usize = 4;
/// The bars that are looked for.
pub const METERS: std::ops::RangeInclusive<usize> = 3..=7;
/// How dearly a bar with a beat too many or too few is paid for.
const SKIP: f32 = 7.0;

/// One beat's own sound.
#[derive(Debug, Clone, Default)]
pub struct Like {
    pub chroma: Chroma,
    pub bass: Chroma,
    /// The notes over the bass, and those of it: [`Notes`](super::hear::Notes).
    pub upper: Chroma,
    pub lowest: Chroma,
    low: [f32; PARTS],
    high: [f32; PARTS],
    /// Its level, a mean of squares.
    pub level: f32,
}

impl Like {
    /// From 0 to 1, how alike two beats sound: their notes, and what is struck in them.
    pub fn to(&self, other: &Self) -> f32 {
        let notes = cosine(&self.chroma, &other.chroma);
        let low = cosine(&self.low, &other.low);
        let high = cosine(&self.high, &other.high);
        let (a, b) = (self.level.max(1e-9), other.level.max(1e-9));
        let loud = (a.min(b) / a.max(b)).powf(0.25);
        (0.5 * notes + 0.25 * low + 0.25 * high) * loud
    }
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
    let size = (dot(a, a) * dot(b, b)).sqrt();
    // Nothing is like nothing.
    if size < 1e-9 { 1.0 } else { dot(a, b) / size }
}

/// What each beat is like, up to the next.
pub fn likes(heard: &Heard, beats: &[f64]) -> Vec<Like> {
    let ends = beats.iter().skip(1).copied();
    let last = beats.last().copied().unwrap_or(0.0) + 0.5;
    (beats.iter().zip(ends.chain([last])))
        .map(|(&from, to)| {
            let mut like = Like::default();
            let notes = &heard.notes;
            let here = span(from, to, CHROMAS, notes.chroma.len());
            for (sum, of) in [
                (&mut like.chroma, &notes.chroma),
                (&mut like.bass, &notes.bass),
                (&mut like.upper, &notes.upper),
                (&mut like.lowest, &notes.lowest),
            ] {
                for chroma in &of[here.clone()] {
                    sum.iter_mut().zip(chroma).for_each(|(sum, v)| *sum += v);
                }
            }
            for part in 0..PARTS {
                let long = (to - from) / PARTS as f64;
                // What is played a little early is still of its own part.
                let start = from + (part as f64 - 0.25) * long;
                let here = span(start, start + long, ONSETS, heard.all.len());
                let most = |of: &[f32]| of.iter().copied().fold(0.0, f32::max);
                like.low[part] = most(&heard.low[here.clone()]);
                like.high[part] = most(&heard.high[here]);
            }
            let here = span(from, to, ONSETS, heard.level.len());
            like.level = heard.level[here.clone()].iter().sum::<f32>() / here.len().max(1) as f32;
            like
        })
        .collect()
}

/// The readings from `from` to `to` seconds, where there are `rate` in a second.
fn span(from: f64, to: f64, rate: f64, len: usize) -> std::ops::Range<usize> {
    let from = ((from * rate).round().max(0.0) as usize).min(len);
    let to = ((to * rate).round().max(0.0) as usize).clamp(from, len);
    from..to
}

/// How many beats there are to a bar: after as many, it sounds most like itself.
pub fn meter(likes: &[Like]) -> usize {
    let alike = |lag: usize| {
        let pairs = likes.iter().zip(likes.get(lag..).unwrap_or_default());
        let n = pairs.len();
        (n >= 8).then(|| pairs.map(|(a, b)| a.to(b)).sum::<f32>() / n as f32)
    };
    let all: Vec<f32> = (1..=16).filter_map(alike).collect();
    if all.len() < 8 {
        return 4;
    }
    let mean = all.iter().sum::<f32>() / all.len() as f32;
    let score = |meter: usize| {
        let on = [1, 2].map(|k| all.get(k * meter - 1).copied().unwrap_or(mean) - mean);
        // Fours are far the most of what there is, and a few beats can't say otherwise.
        let four = 0.004 + 0.6 / likes.len() as f32;
        f32::midpoint(on[0], on[1]) + if meter == 4 { four } else { 0.0 }
    };
    METERS
        .max_by(|a, b| score(*a).total_cmp(&score(*b)))
        .unwrap_or(4)
}

/// Each beat's place in its bar, from 0. A bar may be cut short, where enough says so.
pub fn places(likes: &[Like], meter: usize) -> Vec<usize> {
    let of = |f: &dyn Fn(usize) -> f32| spread((0..likes.len()).map(f).collect());
    // A bar begins with the bass drum and a new chord, and the snare is somewhere else.
    let low = of(&|i| likes[i].low[0]);
    let high = of(&|i| likes[i].high[0]);
    let turns = |of: fn(&Like) -> &Chroma| {
        move |i: usize| match i {
            0 => 0.0,
            i => 1.0 - cosine(of(&likes[i - 1]), of(&likes[i])),
        }
    };
    let chord = of(&turns(|l| &l.chroma));
    let bass = of(&turns(|l| &l.bass));
    let one: Vec<f32> = (0..likes.len())
        .map(|i| 0.5 * low[i] - 0.35 * high[i] + 0.9 * chord[i] + 0.5 * bass[i])
        .collect();
    // The best way through: each state is the place of the beat.
    let mut best = vec![vec![0.0_f32; meter]; likes.len()];
    let mut from = vec![vec![0_usize; meter]; likes.len()];
    for i in 0..likes.len() {
        for place in 0..meter {
            let mut came = (0.0, 0);
            if i > 0 {
                let before = (place + meter - 1) % meter;
                came = (best[i - 1][before], before);
                // A new bar may begin anywhere, for a price.
                if place == 0 {
                    for (other, &score) in best[i - 1].iter().enumerate() {
                        if score - SKIP > came.0 {
                            came = (score - SKIP, other);
                        }
                    }
                }
            }
            from[i][place] = came.1;
            best[i][place] = came.0 + if place == 0 { one[i] } else { 0.0 };
        }
    }
    let Some(last) = best.last() else {
        return Vec::new();
    };
    let mut place = (0..meter)
        .max_by(|a, b| last[*a].total_cmp(&last[*b]))
        .unwrap_or(0);
    let mut out = vec![0; likes.len()];
    for i in (0..likes.len()).rev() {
        out[i] = place;
        place = from[i][place];
    }
    out
}

/// Numbers about their mean, as large as one another.
fn spread(mut of: Vec<f32>) -> Vec<f32> {
    let n = of.len().max(1) as f32;
    let mean = of.iter().sum::<f32>() / n;
    let size = (of.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n).sqrt();
    for v in &mut of {
        *v = ((*v - mean) / size.max(1e-6)).clamp(-3.0, 3.0);
    }
    of
}
