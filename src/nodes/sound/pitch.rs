// SPDX-License-Identifier: AGPL-3.0-or-later

//! The pitch of one voice or one string: what [`voice`](super::voice) and the
//! [`tuner`](super::tuner) find it with.
//!
//! **It is the shortest stretch after which the sound goes on as it did**: the peaks of a normalized
//! autocorrelation, the first of those that come near the highest (Philip McLeod and Geoff Wyvill, *A
//! Smarter Way to Find Pitch*, 2005; Alain de Cheveigné and Hideki Kawahara, *YIN*, 2002). It is found on a
//! quarter of the samples and made exact on all of them.

/// The pitch is first looked for on one in this many samples.
pub const COARSE: usize = 4;

/// The last samples of a sound. Each is written twice, half the length apart, so any run of them is
/// one slice.
#[derive(Clone)]
pub struct Heard {
    samples: Vec<f32>,
    /// How many have been written, the last of them at one less.
    pub count: usize,
}

impl Heard {
    pub fn new(len: usize) -> Self {
        Self {
            samples: vec![0.0; 2 * len.next_power_of_two()],
            count: 0,
        }
    }

    pub fn write(&mut self, v: f32) {
        let len = self.samples.len() / 2;
        let at = self.count & (len - 1);
        self.samples[at] = v;
        self.samples[at + len] = v;
        self.count += 1;
    }

    /// `n` samples, the last of them `back` before the newest.
    #[inline]
    pub fn run(&self, back: usize, n: usize) -> &[f32] {
        let len = self.samples.len() / 2;
        debug_assert!(back + n <= len);
        let last = (self.count.wrapping_sub(back + 1) & (len - 1)) + len;
        &self.samples[last + 1 - n..=last]
    }

    /// The sound `back` samples before the newest, between two samples too, by the curve through the
    /// four around it (Catmull and Rom). `back` is at least 1.
    #[inline]
    pub fn at(&self, back: f64) -> f64 {
        let whole = back as usize;
        let t = back - whole as f64;
        let s = self.run(whole - 1, 4);
        let [d, c, b, a] = [s[0], s[1], s[2], s[3]].map(f64::from);
        let bend = 2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a);
        b + 0.5 * t * (c - a + t * bend)
    }

    /// The loudest place in the `period` samples up to `last`, or to the newest: where a voice
    /// strikes, which is to be in the middle of a grain.
    pub fn stroke(&self, last: f64, period: f64) -> f64 {
        let back = (self.count as f64 - last).max(0.0) as usize;
        let run = self.run(back, period as usize);
        let mut best = 0;
        for (i, v) in run.iter().enumerate() {
            if v.abs() > run[best].abs() {
                best = i;
            }
        }
        self.count as f64 - (back + run.len() - 1 - best) as f64
    }
}

/// How alike two runs of one length are, 1 for the same: twice their product over their two powers.
pub fn alike(a: &[f32], b: &[f32]) -> f32 {
    const LANES: usize = 8;
    let (mut both, mut own) = ([0.0f32; LANES], [0.0f32; LANES]);
    let (a, a_rest) = a.as_chunks::<LANES>();
    let (b, b_rest) = b.as_chunks::<LANES>();
    for (a, b) in a.iter().zip(b) {
        for i in 0..LANES {
            both[i] += a[i] * b[i];
            own[i] += a[i] * a[i] + b[i] * b[i];
        }
    }
    let (mut both, mut own) = (both.iter().sum::<f32>(), own.iter().sum::<f32>());
    for (a, b) in a_rest.iter().zip(b_rest) {
        both += a * b;
        own += a * a + b * b;
    }
    if own > 0.0 { 2.0 * both / own } else { 0.0 }
}

/// Where the top is round place `i` of these heights, between two places too, and how high.
pub fn top(of: &[f32], i: usize) -> (f64, f32) {
    let (a, b, c) = (of[i - 1], of[i], of[i + 1]);
    let bend = a - 2.0 * b + c;
    let off = if bend < 0.0 {
        (0.5 * (a - c) / bend).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    (i as f64 + f64::from(off), b - 0.25 * (a - c) * off)
}

/// The highest of these with one on either side of it, the middle one where they are level.
pub fn highest(of: &[f32]) -> usize {
    (1..of.len() - 1).fold(
        of.len() / 2,
        |best, i| if of[i] > of[best] { i } else { best },
    )
}

/// The mean of a run's squares.
pub fn power(run: &[f32]) -> f32 {
    run.iter().map(|v| v * v).sum::<f32>() / run.len() as f32
}

/// What [`Finder::find`] finds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Found {
    /// In samples, and parts of one.
    pub period: f64,
    /// How alike one period and the next are, 1 for the same.
    pub alike: f32,
}

/// The periods it looks for, and how much of the sound it holds two of them together over, all in
/// [`COARSE`] samples.
#[derive(Debug, Clone, Copy)]
pub struct Range {
    pub short: usize,
    pub long: usize,
    /// The least that is compared, for a period that is shorter.
    pub least: usize,
}

/// Which of the peaks is the pitch.
#[derive(Debug, Clone, Copy)]
pub struct Picks {
    /// An earlier one that is this near the highest, as a part of it.
    pub near: f32,
    /// Or the highest of those no more than this much later, as a part of its own period: what is full of
    /// overtones has smaller peaks beside each.
    pub beside: f64,
    /// Only one that comes after the sound has been this little like itself. One that moves slowly is like
    /// itself a moment later, which is no pitch.
    pub after: f32,
}

/// A sound, and where its pitch is looked for.
#[derive(Clone)]
pub struct Finder {
    pub heard: Heard,
    /// One in [`COARSE`] of its samples, with what is high taken off.
    coarse: Heard,
    /// What is left of it after that.
    pub smooth: [f64; 2],
    range: Range,
    /// How alike the sound and itself are, so many [`COARSE`] samples later.
    score: Vec<f32>,
}

impl Finder {
    /// One that has `kept` samples to hand, and four of the longest periods at the least.
    pub fn new(range: Range, kept: usize) -> Self {
        Self {
            heard: Heard::new(kept.max(4 * COARSE * range.long)),
            coarse: Heard::new(3 * range.long),
            smooth: [0.0; 2],
            range,
            score: vec![0.0; range.long + 2],
        }
    }

    /// The next sample comes in.
    pub fn hears(&mut self, x: f64) {
        self.heard.write(x as f32);
        // Two gentle low passes at 1.5 kHz.
        self.smooth[0] += (x - self.smooth[0]) * 0.18;
        self.smooth[1] += (self.smooth[0] - self.smooth[1]) * 0.18;
        if self.heard.count.is_multiple_of(COARSE) {
            self.coarse.write(self.smooth[1] as f32);
        }
    }

    /// The period it has now, where two of them are at least this alike.
    pub fn find(&mut self, least: f32, picks: &Picks) -> Option<Found> {
        let Range {
            short,
            long,
            least: run,
        } = self.range;
        // The last period beside the one before it, for every period there may be.
        for (period, score) in self.score.iter_mut().enumerate().skip(1) {
            let n = period.max(run);
            *score = alike(self.coarse.run(0, n), self.coarse.run(period, n));
        }
        let score = &self.score;
        let Picks {
            near,
            beside,
            after,
        } = *picks;
        let short = (1..=long)
            .find(|i| score[*i] < after)
            .map_or(long + 1, |i| short.max(i));
        let peak = |i: &usize| score[*i] > score[i - 1] && score[*i] >= score[i + 1];
        let peaks = || (short..=long).filter(peak).map(|i| top(score, i));
        let best = peaks().map(|(_, high)| high).fold(0.0, f32::max);
        if best < least {
            return None;
        }
        let (first, _) = peaks().find(|(_, high)| *high >= best * near)?;
        let reach = first * (1.0 + beside);
        let (found, _) = peaks()
            .skip_while(|(at, _)| *at < first)
            .take_while(|(at, _)| *at <= reach)
            .reduce(|a, b| if b.1 > a.1 { b } else { a })?;
        // Again on every sample, round where that is.
        let first = (found * COARSE as f64).round() as usize - COARSE - 1;
        let n = first.max(run * COARSE / 2);
        let mut fine = [0.0f32; 2 * COARSE + 3];
        for (i, score) in fine.iter_mut().enumerate() {
            *score = alike(self.heard.run(0, n), self.heard.run(first + i, n));
        }
        let (at, alike) = top(&fine, highest(&fine));
        Some(Found {
            period: first as f64 + at,
            alike,
        })
    }
}
