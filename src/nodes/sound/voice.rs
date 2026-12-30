// SPDX-License-Identifier: AGPL-3.0-or-later

//! A voice sung at another pitch as it comes in: what [`pitchsnap`](super::pitchsnap) does to it.
//!
//! **Its pitch** is the shortest stretch after which it goes on as it did, looked for 250 times a
//! second: the peaks of a normalized autocorrelation, the first of those that come near the highest
//! (Philip McLeod and Geoff Wyvill, *A Smarter Way to Find Pitch*, 2005; Alain de Cheveigné and
//! Hideki Kawahara, *YIN*, 2002). It is found on a quarter of the samples and made exact on all of
//! them.
//!
//! **Its new pitch** is its own periods laid down nearer together or farther apart, each a grain two
//! periods long that fades in and out (Éric Moulines and Francis Charpentier, *Pitch-synchronous
//! waveform processing techniques*, 1990). A grain is played as it was sung, so the vowel, which is
//! the shape of one period, stays the vowel whatever the pitch. Where a period is used twice or left
//! out, the sound keeps its length.
//!
//! **All of it is [`DELAY`] late**, a period of the lowest voice: a grain is taken up to half a
//! period to either side of there, and the rest is so that enough of it is there to find its place.
//!
//! **What has no pitch goes through as it came**, as late as the rest: silence, breath, an *s* and a
//! *t*. So does the first moment of a note, until two of its periods have been heard.

use crate::audio::engine::{SECOND, wave};

/// The lowest and the highest voice whose pitch is found, in Hz.
pub const LOWEST: f64 = 70.0;
pub const HIGHEST: f64 = 1200.0;

/// How many samples after it goes in the voice comes out: a period of the lowest.
pub const DELAY: usize = 686;

/// How many samples there are between two looks for the pitch.
const LOOK: usize = 192;

/// The pitch is first looked for on one in this many samples.
const COARSE: usize = 4;

/// The longest and the shortest period, in those.
const LONG: usize = DELAY / COARSE + 1;
const SHORT: usize = 9;

/// The least of them that are compared: 8 ms.
const LEAST: usize = 96;

/// How alike two periods are where a voice begins, and where it still goes on.
const BEGINS: f32 = 0.85;
const GOES_ON: f32 = 0.6;

/// An earlier peak that is this near the highest is the pitch.
const NEAR: f32 = 0.92;

/// The least power that is a voice: -60 dB.
const QUIET: f32 = 1e-6;

/// The most grains at once: those of a voice two octaves up, and a few more.
const GRAINS: usize = 12;

/// How far to either side of where it should be a period is looked for, of its length.
const GIVES: usize = 10;

/// The last samples of a sound. Each is written twice, half the length apart, so any run of them is
/// one slice.
#[derive(Clone)]
struct Heard {
    samples: Vec<f32>,
    /// How many have been written, the last of them at one less.
    count: usize,
}

impl Heard {
    fn new(len: usize) -> Self {
        Self {
            samples: vec![0.0; 2 * len.next_power_of_two()],
            count: 0,
        }
    }

    fn write(&mut self, v: f32) {
        let len = self.samples.len() / 2;
        let at = self.count & (len - 1);
        self.samples[at] = v;
        self.samples[at + len] = v;
        self.count += 1;
    }

    /// `n` samples, the last of them `back` before the newest.
    #[inline]
    fn run(&self, back: usize, n: usize) -> &[f32] {
        let len = self.samples.len() / 2;
        debug_assert!(back + n <= len);
        let last = (self.count.wrapping_sub(back + 1) & (len - 1)) + len;
        &self.samples[last + 1 - n..=last]
    }

    /// The sound `back` samples before the newest, between two samples too, by the curve through the
    /// four around it (Catmull and Rom). `back` is at least 1.
    #[inline]
    fn at(&self, back: f64) -> f64 {
        let whole = back as usize;
        let t = back - whole as f64;
        let s = self.run(whole - 1, 4);
        let [d, c, b, a] = [s[0], s[1], s[2], s[3]].map(f64::from);
        let bend = 2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a);
        b + 0.5 * t * (c - a + t * bend)
    }

    /// The loudest place in the `period` samples up to `last`, or to the newest: where a voice
    /// strikes, which is to be in the middle of a grain.
    fn stroke(&self, last: f64, period: f64) -> f64 {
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
fn alike(a: &[f32], b: &[f32]) -> f32 {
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
fn top(of: &[f32], i: usize) -> (f64, f32) {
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
fn highest(of: &[f32]) -> usize {
    (1..of.len() - 1).fold(
        of.len() / 2,
        |best, i| if of[i] > of[best] { i } else { best },
    )
}

/// One period of the voice on its way out.
#[derive(Clone, Copy)]
struct Grain {
    /// The sample its middle goes out at, by the count of those that have come in.
    middle: f64,
    /// Half its length.
    half: f64,
    /// How long after it came in it goes out.
    late: f64,
    loud: f64,
}

/// A voice, and what is remembered of it.
#[derive(Clone)]
pub struct Voice {
    heard: Heard,
    /// One in [`COARSE`] of its samples, with what is high taken off.
    coarse: Heard,
    smooth: [f64; 2],
    /// Its period in samples, where it has one.
    period: Option<f64>,
    /// The last look found one a leap away, which counts from the second look on.
    leapt: bool,
    grains: [Option<Grain>; GRAINS],
    /// The middle of the last grain, and which sample it was taken from.
    last: Option<(f64, f64)>,
    /// How much of what goes out is grains rather than the sound as it came, 0 to 1.
    sung: f64,
}

impl Voice {
    pub fn new() -> Self {
        Self {
            heard: Heard::new(4 * DELAY),
            coarse: Heard::new(3 * LONG),
            smooth: [0.0; 2],
            period: None,
            leapt: false,
            grains: [None; GRAINS],
            last: None,
            sung: 0.0,
        }
    }

    /// The next sample of it comes in. True where its pitch has been looked for.
    pub fn hears(&mut self, x: f64) -> bool {
        self.heard.write(x as f32);
        // Two gentle low passes at 1.5 kHz.
        self.smooth[0] += (x - self.smooth[0]) * 0.18;
        self.smooth[1] += (self.smooth[0] - self.smooth[1]) * 0.18;
        if self.heard.count.is_multiple_of(COARSE) {
            self.coarse.write(self.smooth[1] as f32);
        }
        let looks = self.heard.count.is_multiple_of(LOOK);
        if looks {
            let found = self.look();
            let leaps = |(a, b): (f64, f64)| !(0.8..1.25).contains(&(a / b));
            let leapt = self.period.zip(found).is_some_and(leaps);
            if !leapt || self.leapt {
                self.period = found;
            }
            self.leapt = leapt && !self.leapt;
        }
        looks
    }

    /// Its pitch in Hz, where it has one.
    pub fn pitch(&self) -> Option<f64> {
        self.period.map(|period| SECOND / period)
    }

    fn look(&self) -> Option<f64> {
        let newest = self.heard.run(0, LEAST * COARSE);
        if power(newest) < QUIET {
            return None;
        }
        // The last period beside the one before it, for every period there may be.
        let mut score = [0.0f32; LONG + 2];
        for (period, score) in score.iter_mut().enumerate().skip(SHORT - 1) {
            let n = period.max(LEAST);
            *score = alike(self.coarse.run(0, n), self.coarse.run(period, n));
        }
        let peak = |i: &usize| score[*i] > score[i - 1] && score[*i] >= score[i + 1];
        let peaks = || (SHORT..=LONG).filter(peak).map(|i| top(&score, i));
        let best = peaks().map(|(_, high)| high).fold(0.0, f32::max);
        let least = if self.period.is_some() {
            GOES_ON
        } else {
            BEGINS
        };
        if best < least {
            return None;
        }
        let (found, _) = peaks().find(|(_, high)| *high >= best * NEAR)?;
        // Again on every sample, round where that is.
        let first = (found * COARSE as f64).round() as usize - COARSE - 1;
        let n = first.max(LEAST * COARSE / 2);
        let mut fine = [0.0f32; 2 * COARSE + 3];
        for (i, score) in fine.iter_mut().enumerate() {
            *score = alike(self.heard.run(0, n), self.heard.run(first + i, n));
        }
        let period = first as f64 + top(&fine, highest(&fine)).0;
        let sung = SECOND / HIGHEST..=SECOND / LOWEST;
        sung.contains(&period).then_some(period)
    }

    /// What goes out at this sample, sung at `hertz` where it has a pitch.
    pub fn sings(&mut self, hertz: f64) -> f64 {
        let now = self.heard.count as f64;
        if let Some(period) = self.period {
            let apart = (SECOND / hertz).clamp(period / 4.0, period * 4.0);
            let (last, from) = *self.last.get_or_insert_with(|| {
                // The first is where what goes out as it came is too, so they fade into one another.
                let from = self.heard.stroke(now + 2.0 * period - DELAY as f64, period);
                (from + DELAY as f64 - apart, from - period)
            });
            // One that a leap of the pitch has made late begins at its beginning all the same.
            let middle = (last + apart).max(now + period - 1.0);
            if now >= middle - period {
                self.begin(middle, from, period, apart);
            }
            if self.grains.iter().any(Option::is_some) {
                self.sung = (self.sung + 1.0 / period).min(1.0);
            }
        } else {
            self.sung = (self.sung - 1.0 / (LEAST * COARSE) as f64).max(0.0);
            self.last = None;
        }
        let plain = f64::from(self.heard.run(DELAY, 1)[0]);
        let mut sum = 0.0;
        for slot in &mut self.grains {
            let Some(grain) = slot else { continue };
            let at = (now - grain.middle) / grain.half;
            if at >= 1.0 {
                *slot = None;
                continue;
            }
            let fade = 0.5 + 0.5 * wave::cos(at / 2.0);
            sum += self.heard.at(grain.late) * fade * grain.loud;
        }
        plain + (sum - plain) * self.sung
    }

    /// A grain with its middle there begins, `apart` from the last, which was taken from `last`.
    fn begin(&mut self, middle: f64, last: f64, period: f64, apart: f64) {
        let on = ((middle - DELAY as f64 - last) / period).round();
        let from = if on == 0.0 {
            last
        } else {
            self.found(last, last + on * period, period)
        };
        self.last = Some((middle, from));
        let free = self.grains.iter_mut().find(|slot| slot.is_none());
        if let Some(slot) = free {
            *slot = Some(Grain {
                middle,
                half: period,
                late: (middle - from).max(1.0),
                // As loud as it was, however many of them there are.
                loud: (apart / period).sqrt(),
            });
        }
    }

    /// The place near `to` where the voice goes as it does at `from`.
    fn found(&self, from: f64, to: f64, period: f64) -> f64 {
        const PLACES: usize = 2 * (DELAY / GIVES) + 3;
        let gives = (period as usize / GIVES).max(1);
        let places = 2 * gives + 3;
        let n = period as usize;
        let newest = self.heard.count as i64;
        let (from_whole, to_whole) = (from.round() as i64, to.round() as i64);
        // How far past its middle a grain is compared: half a period, or what is there of it.
        let there = newest - to_whole - gives as i64 - 1;
        let past = there.min(n as i64 / 2);
        let piece = self.heard.run((newest - from_whole - past) as usize, n);
        let mut score = [0.0f32; PLACES];
        for (i, score) in score[..places].iter_mut().enumerate() {
            let back = there - past + (places - 1 - i) as i64;
            *score = alike(piece, self.heard.run(back as usize, n));
        }
        let score = &score[..places];
        let on = top(score, highest(score)).0 - (gives + 1) as f64;
        from + (to_whole - from_whole) as f64 + on
    }
}

/// The mean of a run's squares.
fn power(run: &[f32]) -> f32 {
    run.iter().map(|v| v * v).sum::<f32>() / run.len() as f32
}

/// A voice made by a formula: the pulse of a throat through the shape of a mouth.
#[cfg(test)]
pub mod throat {
    use super::SECOND;
    use std::f64::consts::{PI, TAU};

    #[derive(Clone, Copy)]
    pub struct Sung {
        pub hertz: f64,
        /// How far a vibrato of 5.5 a second goes either way, in semitones.
        pub vibrato: f64,
        /// How far the pitch wanders either way, over seconds.
        pub drift: f64,
        /// How much breath is in it: 1 is 28 dB under it at 78 Hz.
        pub breath: f64,
        /// Where the mouth rings, in Hz.
        pub mouth: [f64; 4],
    }

    impl Default for Sung {
        /// An *ah*.
        fn default() -> Self {
            Self {
                hertz: 220.0,
                vibrato: 0.0,
                drift: 0.0,
                breath: 1.0,
                mouth: [730.0, 1090.0, 2440.0, 3400.0],
            }
        }
    }

    impl Sung {
        pub fn pitch_at(&self, t: f64) -> f64 {
            let off = self.vibrato * (TAU * 5.5 * t).sin() + self.drift * (TAU * 0.4 * t).sin();
            self.hertz * (off / 12.0).exp2()
        }

        /// So many seconds of it, a third of full.
        pub fn sing(&self, seconds: f64) -> Vec<f64> {
            let mut rings = [(80.0, 0), (90.0, 1), (120.0, 2), (150.0, 3)].map(|(wide, i)| {
                let r: f64 = (-PI * wide / SECOND).exp();
                let b = 2.0 * r * (TAU * self.mouth[i] / SECOND).cos();
                (b, -r * r, [0.0; 2])
            });
            let mut hiss = 7u32;
            let (mut at, mut was) = (0.0, 0.0);
            let samples = (0..(seconds * SECOND) as usize).map(|i| {
                let hertz = self.pitch_at(i as f64 / SECOND);
                at = (at + hertz / SECOND) % 1.0;
                // Rosenberg's pulse: open over 0.4 of a turn, shut by 0.56.
                let open: f64 = match at {
                    a if a < 0.4 => 0.5 - 0.5 * (PI * a / 0.4).cos(),
                    a if a < 0.56 => (PI / 2.0 * (a - 0.4) / 0.16).cos(),
                    _ => 0.0,
                };
                hiss = hiss.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = f64::from(hiss >> 8) / f64::from(1 << 23) - 1.0;
                let air = open + self.breath * noise * (0.3 + open) * hertz / 13_000.0;
                let mut v = air - was;
                was = air;
                for (b, c, held) in &mut rings {
                    v = (1.0 - *b - *c) * v + *b * held[0] + *c * held[1];
                    *held = [v, held[0]];
                }
                v
            });
            let samples: Vec<f64> = samples.collect();
            let peak = samples.iter().fold(0.0, |a: f64, v| a.max(v.abs()));
            samples.iter().map(|v| v / peak / 3.0).collect()
        }
    }

    /// The pitch of a stretch of a sound, near one it is known to be near, by how it is most like
    /// itself later.
    pub fn pitch(sound: &[f64], near: f64) -> f64 {
        let first = (SECOND / near / 1.12) as usize;
        let last = (SECOND / near * 1.12) as usize + 2;
        let n = sound.len() - last;
        let like = |late: usize| {
            let (a, b) = (&sound[..n], &sound[late..late + n]);
            let sum = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
            sum(a, b) / (sum(a, a) * sum(b, b)).sqrt()
        };
        let score: Vec<f64> = (first..=last).map(like).collect();
        let i = (1..score.len() - 1).max_by(|a, b| score[*a].total_cmp(&score[*b]));
        let i = i.unwrap();
        let (a, b, c) = (score[i - 1], score[i], score[i + 1]);
        SECOND / ((first + i) as f64 + 0.5 * (a - c) / (a - 2.0 * b + c))
    }
}

#[cfg(test)]
mod tests {
    use super::throat::Sung;
    use super::*;

    const EE: [f64; 4] = [270.0, 2290.0, 3010.0, 3600.0];
    const OH: [f64; 4] = [570.0, 840.0, 2410.0, 3300.0];

    /// What comes out, and the pitch it found at each look, for a voice sung at `to` its own.
    fn through(sound: &[f64], to: impl Fn(f64) -> f64) -> (Vec<f64>, Vec<Option<f64>>) {
        let mut voice = Voice::new();
        let mut found = Vec::new();
        let sings = |x: &f64| {
            if voice.hears(*x) {
                found.push(voice.pitch());
            }
            let hertz = voice.pitch().unwrap_or(440.0);
            voice.sings(to(hertz))
        };
        (sound.iter().map(sings).collect(), found)
    }

    /// The pitch of a bass and of a soprano, of three vowels, with a vibrato, breath and all: never an
    /// octave off, and within 20 cents of what is being sung.
    #[test]
    fn it_finds_the_pitch() {
        for hertz in [78.0_f64, 110.0, 165.0, 220.0, 330.0, 520.0, 880.0] {
            for mut mouth in [Sung::default().mouth, EE, OH] {
                // A soprano opens hers with the note.
                mouth[0] = hertz.max(mouth[0]);
                let sung = Sung {
                    hertz,
                    vibrato: 0.3,
                    drift: 0.2,
                    breath: 2.0,
                    mouth,
                };
                let (_, found) = through(&sung.sing(2.0), |hertz| hertz);
                let off: Vec<f64> = (20..found.len())
                    .map(|i| {
                        // It hears a period or two, the middle of which was a while ago.
                        let was = (i + 1) as f64 * LOOK as f64 / SECOND - 0.007;
                        let got = found[i].unwrap_or(1.0);
                        1200.0 * (got / sung.pitch_at(was)).log2().abs()
                    })
                    .collect();
                let worst = off.iter().fold(0.0, |a: f64, b| a.max(*b));
                assert!(worst < 20.0, "{hertz} {mouth:?}: {worst}");
            }
        }
    }

    /// Silence, a hiss, an *s* and what is low and rough are no voice, and come out as they went in, to
    /// the bit.
    #[test]
    fn what_has_no_pitch_goes_through() {
        let mut seed = 3u32;
        let mut hiss = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f64::from(seed >> 8) / f64::from(1 << 23) - 1.0
        };
        let white: Vec<f64> = (0..96_000).map(|_| 0.1 * hiss()).collect();
        let ess: Vec<f64> = white.windows(2).map(|w| w[1] - w[0]).collect();
        for sound in [vec![0.0; 9600], white, ess] {
            let (out, found) = through(&sound, |hertz| hertz * 1.5);
            assert!(found.iter().all(Option::is_none));
            for (i, v) in out.iter().enumerate().skip(DELAY) {
                assert_eq!(*v as f32, sound[i - DELAY] as f32, "{i}");
            }
        }
    }

    /// A vowel moved by a fourth, up or down, rings where the mouth does, as one sung there would and one
    /// played quicker would not.
    #[test]
    fn a_vowel_stays_the_vowel() {
        let steady = |hertz: f64| Sung {
            hertz,
            breath: 0.0,
            ..Sung::default()
        };
        let lines = |sound: &[f64], hertz: f64| {
            let sound: Vec<f32> = sound[48_000..].iter().map(|v| *v as f32).collect();
            let power = |n: u32| {
                crate::nodes::sound::bench::power_at(&sound, hertz * f64::from(n)).log10() * 10.0
            };
            let lines: Vec<f64> = (1..12).map(power).collect();
            let mean = lines.iter().sum::<f64>() / 11.0;
            lines.iter().map(|v| v - mean).collect::<Vec<f64>>()
        };
        let apart = |a: &[f64], b: &[f64]| {
            let sum: f64 = a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum();
            (sum / a.len() as f64).sqrt()
        };
        for to in [112.5, 200.0] {
            let (out, _) = through(&steady(150.0).sing(2.0), |_| to);
            let sung = lines(&steady(to).sing(2.0), to);
            // The same lines at another pitch, which is what a tape does.
            let tape = lines(&steady(150.0).sing(2.0), 150.0);
            let (kept, moved) = (apart(&lines(&out, to), &sung), apart(&tape, &sung));
            assert!(kept < 4.5 && kept < 0.5 * moved, "{to}: {kept} {moved}");
        }
    }

    /// Sung at its own pitch it is the voice as it was, late by [`DELAY`] or half a period to either
    /// side of it.
    #[test]
    fn at_its_own_pitch_it_is_itself() {
        for hertz in [100.0, 200.0, 440.0] {
            let sung = Sung {
                hertz,
                breath: 0.0,
                ..Sung::default()
            };
            let sound = sung.sing(1.0);
            let (out, _) = through(&sound, |_| hertz);
            let off = |late: usize| {
                let pairs = (24_000..30_000).map(|i| (out[i], sound[i - late]));
                let (off, all) = pairs.fold((0.0, 0.0), |(off, all), (a, b)| {
                    (off + (a - b).powi(2), all + b * b)
                });
                (off / all).sqrt()
            };
            let half = (SECOND / hertz / 2.0) as usize;
            let best = (DELAY - half..=DELAY + half).map(off);
            let best = best.fold(f64::INFINITY, f64::min);
            assert!(best < 0.05, "{hertz}: {best}");
        }
    }
}
