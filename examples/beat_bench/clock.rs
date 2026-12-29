// SPDX-License-Identifier: AGPL-3.0-or-later

//! A steady count of beats out of what the network hears.
//!
//! What the network says is noisy evidence, one pair of chances a hop. Here it moves a line, a
//! count of beats against time, and what is published chases the line by bending its rate: it
//! never runs backward and never jumps, but for a relock, which says so by a new epoch.
//!
//! - **Tempo** is the period the last eight seconds repeat at, asked twice a second.
//! - **Phase** is where peaks land against the line. A peak near a beat pulls the line; peaks
//!   that agree on somewhere else move it there.
//! - **The bar** is four slots that collect the chance of a downbeat, one for each beat.
//!
//! Before the first lock everything is zero, and with nothing to hear the count runs on at the
//! tempo it had.

use super::net::{HOPS, Heard, LATENCY, dot};

/// How far back the tempo is read from, in hops, and how often.
const SPAN: usize = 8 * HOPS as usize;
const ASK_EVERY: u64 = HOPS as u64 / 2;

/// The tempos looked for, in BPM, how finely, and the one leaned toward.
const SLOWEST: f64 = 60.0;
const FASTEST: f64 = 200.0;
const STEP: f64 = 1.005;
const USUAL: f64 = 120.0;
/// How gently: a tempo this many octaves from `USUAL` keeps 61% of its score.
const LEAN: f64 = 1.0;
/// What a tempo loses for repeating as well at half its period: it is then every other beat.
const HALVED: f64 = 0.3;

/// The longest lag a period is scored at: four of the slowest.
const LAGS: usize = 4 * 60 * HOPS as usize / SLOWEST as usize + 2;

/// Another tempo is taken when it leads by this much, this many askings in a row.
const LEAD: f64 = 1.15;
const LEADS_FOR: u32 = 4;
/// Two periods this near each other are one tempo.
const SAME: f64 = 0.04;

/// The least a tempo scores to be locked to from nothing, and the hops heard before it may.
const LOCK: f64 = 0.2;
const LOCK_AFTER: u64 = 2 * HOPS as u64;

/// The least chance a peak needs to be one.
pub const PEAK: f32 = 0.2;
/// A peak this near a beat, in beats, is that beat, and how much of its distance the phase and
/// the period take up.
const NEAR: f64 = 0.2;
const PHASE_PULL: f64 = 0.3;
const PERIOD_PULL: f64 = 0.05;
/// This many peaks in a row this near each other's place between beats move the line there.
const AGREE: u32 = 4;
const AGREE_WITHIN: f64 = 0.1;

/// The slowest and the fastest the count runs against its tempo, and the beats an error is
/// taken up over.
const BEND: (f64, f64) = (0.8, 1.25);
const TAKE_UP: f64 = 0.5;

/// Beats to a bar, and what a slot keeps from one beat to the next.
pub const BAR: usize = 4;
const SLOT_KEEPS: f32 = 0.99;
const SLOT_LEAD: f32 = 1.15;

/// What the share of beats that landed keeps from one beat to the next.
const LANDED_KEEPS: f32 = 0.85;

/// The clock at the end of a hop.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Beat {
    /// Beats since the first lock. A whole number is a beat.
    pub count: f64,
    /// Seconds to a beat, or 0 before the first lock.
    pub period: f32,
    /// Which beat of the bar this is, 0 for the downbeat.
    pub bar_slot: u8,
    /// 0 to 1.
    pub confidence: f32,
    /// How many times the count has jumped, the first lock among them.
    pub epoch: u32,
}

/// A count of beats against time, in hops.
#[derive(Clone, Copy)]
struct Line {
    at: f64,
    count: f64,
    period: f64,
}

impl Line {
    fn count(&self, at: f64) -> f64 {
        self.count + (at - self.at) / self.period
    }

    /// The same count at `at`, and another period from there.
    fn turn(&mut self, at: f64, period: f64) {
        self.count = self.count(at);
        self.at = at;
        self.period = period;
    }
}

/// The last [`SPAN`] hops of a number. Each is written twice, a span apart, so that they can be
/// read as one slice, oldest first.
struct Past {
    twice: Vec<f32>,
    next: usize,
}

impl Past {
    fn new() -> Self {
        Self {
            twice: vec![0.0; 2 * SPAN],
            next: 0,
        }
    }

    fn push(&mut self, value: f32) {
        self.twice[self.next] = value;
        self.twice[self.next + SPAN] = value;
        self.next = (self.next + 1) % SPAN;
    }

    fn all(&self) -> &[f32] {
        &self.twice[self.next..][..SPAN]
    }

    /// The number `back` hops before the newest.
    fn back(&self, back: usize) -> f32 {
        self.twice[self.next + SPAN - 1 - back]
    }
}

/// Peaks away from the beat that agree on where.
#[derive(Clone, Copy, Default)]
struct Elsewhere {
    peaks: u32,
    /// Beats from the line's nearest beat, -0.5 to 0.5.
    off: f64,
}

/// Turns what the network hears into a count of beats. It allocates in [`Clock::new`] and
/// nowhere else.
pub struct Clock {
    /// Seconds to a hop.
    hop: f64,
    /// Hops heard. The newest ends at this time.
    now: u64,
    beats: Past,
    downbeats: Past,
    /// [`SPAN`] less its mean, and how it repeats at each lag.
    level: Vec<f32>,
    repeats: Vec<f64>,
    /// `None` before the first lock.
    line: Option<Line>,
    published: Beat,
    /// A period that leads, and for how many askings.
    leader: (f64, u32),
    elsewhere: Elsewhere,
    slots: [f32; BAR],
    downbeat: usize,
    /// The next beat of the line whose downbeat chance is still to be read.
    unread: f64,
    /// The nearest beat of the line a peak last landed on.
    hit: f64,
    landed: f32,
    strength: f64,
}

impl Clock {
    /// A clock for hops of `hop` seconds.
    pub fn new(hop: f64) -> Self {
        Self {
            hop,
            now: 0,
            beats: Past::new(),
            downbeats: Past::new(),
            level: vec![0.0; SPAN],
            repeats: vec![0.0; LAGS + 1],
            line: None,
            published: Beat::default(),
            leader: (0.0, 0),
            elsewhere: Elsewhere::default(),
            slots: [0.0; BAR],
            downbeat: 0,
            unread: 0.0,
            hit: f64::NEG_INFINITY,
            landed: 0.0,
            strength: 0.0,
        }
    }

    /// Forgets everything heard.
    pub fn reset(&mut self) {
        self.now = 0;
        self.beats.twice.fill(0.0);
        self.downbeats.twice.fill(0.0);
        self.line = None;
        self.published = Beat::default();
        self.leader = (0.0, 0);
        self.unlearn();
        self.landed = 0.0;
        self.strength = 0.0;
    }

    /// Takes in what one hop held, and says where the count is at its end.
    pub fn hop(&mut self, heard: Heard) -> Beat {
        self.now += 1;
        self.beats.push(heard.beat);
        self.downbeats.push(heard.downbeat);
        if let Some((at, _)) = self.peak() {
            self.land(at);
        }
        if self.now.is_multiple_of(ASK_EVERY) {
            self.ask_tempo();
        }
        self.read_downbeats();
        self.publish();
        self.published
    }

    /// The time of a peak whose top was the hop before the newest, and its height.
    fn peak(&self) -> Option<(f64, f32)> {
        let (after, top, before) = (self.beats.back(0), self.beats.back(1), self.beats.back(2));
        if top < PEAK || top <= before || top < after {
            return None;
        }
        // The top of the parabola through the three.
        let bend = f64::from(before - 2.0 * top + after);
        let off = 0.5 * f64::from(before - after) / bend;
        Some((self.now as f64 - 1.0 - LATENCY as f64 + off, top))
    }

    /// Moves the line by a peak at `at`.
    fn land(&mut self, at: f64) {
        let Some(line) = &mut self.line else {
            return;
        };
        let count = line.count(at);
        let near = count.round();
        let off = count - near;
        if off.abs() < NEAR {
            // A count past the beat is one that runs early.
            line.turn(at, line.period * (1.0 + PERIOD_PULL * off));
            line.count -= PHASE_PULL * off;
            self.elsewhere = Elsewhere::default();
            self.hit = near;
            return;
        }
        let from = off - self.elsewhere.off;
        let from = from - from.round();
        if self.elsewhere.peaks > 0 && from.abs() < AGREE_WITHIN {
            self.elsewhere.peaks += 1;
            self.elsewhere.off += from / f64::from(self.elsewhere.peaks);
        } else {
            self.elsewhere = Elsewhere { peaks: 1, off };
        }
        if self.elsewhere.peaks >= AGREE {
            line.count -= self.elsewhere.off;
            self.relock();
        }
    }

    /// Reads the tempo, and locks to it or changes to it.
    fn ask_tempo(&mut self) {
        let known = usize::try_from(self.now).map_or(SPAN, |now| now.min(SPAN));
        self.measure_repeats(known);
        let slowest = 60.0 / (SLOWEST * self.hop);
        let fastest = 60.0 / (FASTEST * self.hop);
        let mut best = (0.0, 0.0);
        let mut period = fastest;
        while period <= slowest {
            let score = self.score(period);
            if score > best.1 {
                best = (period, score);
            }
            period *= STEP;
        }
        let (period, score) = best;
        self.strength = score;
        let Some(line) = &self.line else {
            if score > LOCK && self.now >= LOCK_AFTER {
                self.lock(period);
            }
            return;
        };
        if same(period, line.period) || score < LOCK {
            self.leader = (0.0, 0);
            return;
        }
        if score < LEAD * self.score(line.period) {
            self.leader = (0.0, 0);
            return;
        }
        self.leader = if same(period, self.leader.0) {
            (period, self.leader.1 + 1)
        } else {
            (period, 1)
        };
        if self.leader.1 >= LEADS_FOR {
            self.lock(period);
        }
    }

    /// How the last `known` hops repeat at each lag, 1 for exactly.
    fn measure_repeats(&mut self, known: usize) {
        let heard = &self.beats.all()[SPAN - known..];
        let mean = heard.iter().sum::<f32>() / known as f32;
        let level = &mut self.level[..known];
        for (level, heard) in level.iter_mut().zip(heard) {
            *level = heard - mean;
        }
        let whole = f64::from(dot(level, level)) / known as f64;
        for (lag, repeats) in self.repeats.iter_mut().enumerate() {
            *repeats = if lag + HOPS as usize > known || whole < 1e-6 {
                f64::NAN
            } else {
                let sum = f64::from(dot(&level[lag..], &level[..known - lag]));
                sum / (known - lag) as f64 / whole
            };
        }
    }

    /// How well the last hops repeat at `lag`, or `None` where too few are known.
    fn repeat(&self, lag: f64) -> Option<f64> {
        let below = lag as usize;
        let part = lag.fract();
        let [a, b] = [*self.repeats.get(below)?, *self.repeats.get(below + 1)?];
        let between = a + (b - a) * part;
        between.is_finite().then_some(between)
    }

    /// How good a tempo this period is: how well its first four multiples repeat, less for
    /// one that is every other beat, leaned toward [`USUAL`].
    fn score(&self, period: f64) -> f64 {
        let (mut sum, mut n) = (0.0, 0.0);
        for k in 1..=4_u8 {
            if let Some(repeat) = self.repeat(period * f64::from(k)) {
                sum += repeat;
                n += 1.0;
            }
        }
        if n == 0.0 {
            return 0.0;
        }
        let halved = self.repeat(period / 2.0).unwrap_or(0.0).max(0.0);
        let octaves = (60.0 / (period * self.hop) / USUAL).log2();
        (sum / n - HALVED * halved) * (-0.5 * (octaves / LEAN).powi(2)).exp()
    }

    /// Takes this period, and the phase the last hops fold to on it. The first lock also asks that
    /// a beat there holds a peak's worth, which silence and noise never do.
    fn lock(&mut self, period: f64) {
        let (phase, held) = (0..period.round() as usize)
            .map(|phase| (phase as f64, self.held(phase as f64, period)))
            .fold(
                (0.0, 0.0),
                |best, new| if new.1 > best.1 { new } else { best },
            );
        if self.line.is_none() && held < PEAK {
            return;
        }
        // The count carries on from where it was, to the nearest beat.
        let at = self.now as f64 - LATENCY as f64 - phase;
        let count = self.line.map_or(0.0, |line| line.count(at).round());
        self.line = Some(Line { at, count, period });
        self.unlearn();
        self.relock();
    }

    /// The mean chance of a beat every `period` hops back from `phase` hops before the newest.
    fn held(&self, phase: f64, period: f64) -> f32 {
        /// What a hop beside the beat counts for: a beat falls between two.
        const BESIDE: f32 = 0.7;
        let known = usize::try_from(self.now).map_or(SPAN, |now| now.min(SPAN));
        let (mut back, mut sum, mut beats) = (phase, 0.0, 0.0);
        while (back.round() as usize) + 1 < known {
            let at = back.round() as usize;
            let beside = (self.beats.back(at.saturating_sub(1))).max(self.beats.back(at + 1));
            sum += self.beats.back(at).max(BESIDE * beside);
            beats += 1.0;
            back += period;
        }
        if beats > 0.0 { sum / beats } else { 0.0 }
    }

    /// The published count jumps to the line.
    fn relock(&mut self) {
        let Some(line) = &self.line else { return };
        // `publish` carries it over the hop.
        self.published.count = line.count(self.now as f64 - 1.0);
        self.published.epoch += 1;
        self.elsewhere = Elsewhere::default();
        self.leader = (0.0, 0);
        self.unread = line.count(self.now as f64 - LATENCY as f64).ceil();
    }

    /// Forgets the bar and the peaks.
    fn unlearn(&mut self) {
        self.slots = [0.0; BAR];
        self.downbeat = 0;
        self.elsewhere = Elsewhere::default();
        self.hit = f64::NEG_INFINITY;
    }

    /// Gives each beat's slot the chance that beat was a downbeat, once the network has said it.
    fn read_downbeats(&mut self) {
        /// Hops either side of a beat its downbeat is looked for in.
        const EITHER: usize = 3;
        let Some(line) = &self.line else { return };
        let read_to = (self.now as f64) - (LATENCY + EITHER) as f64;
        if line.count(read_to) < self.unread {
            return;
        }
        let chance = (0..=2 * EITHER)
            .map(|back| self.downbeats.back(back))
            .fold(0.0, f32::max);
        for slot in &mut self.slots {
            *slot *= SLOT_KEEPS;
        }
        let slot = self.unread.rem_euclid(BAR as f64) as usize;
        self.slots[slot] += chance;
        let hit = f32::from(u8::from((self.hit - self.unread).abs() < 0.5));
        self.landed = LANDED_KEEPS * self.landed + (1.0 - LANDED_KEEPS) * hit;
        self.unread += 1.0;
        let fullest = (0..BAR)
            .max_by(|a, b| self.slots[*a].total_cmp(&self.slots[*b]))
            .unwrap_or(0);
        if self.slots[fullest] > SLOT_LEAD * self.slots[self.downbeat] {
            self.downbeat = fullest;
        }
    }

    /// Carries the published count to the end of this hop, bending toward the line.
    fn publish(&mut self) {
        let Some(line) = &self.line else { return };
        let step = 1.0 / line.period;
        let now = self.now as f64;
        // What is left to take up if this hop runs at the tempo.
        let late = line.count(now) - (self.published.count + step);
        let bend = (1.0 + late / TAKE_UP).clamp(BEND.0, BEND.1);
        self.published.count += step * bend;
        self.published.period = (line.period * self.hop) as f32;
        let slot = (self.published.count.floor() - self.downbeat as f64).rem_euclid(BAR as f64);
        self.published.bar_slot = slot as u8;
        self.published.confidence = (self.strength.clamp(0.0, 1.0) as f32).sqrt() * self.landed;
    }
}

fn same(a: f64, b: f64) -> bool {
    (a / b - 1.0).abs() < SAME
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOP: f64 = 1.0 / HOPS as f64;

    /// What a network that hears each of these beats, in seconds, says up to `end`. Every fourth
    /// is a downbeat, from the first.
    fn heard(beats: &[f64], end: f64) -> Vec<Heard> {
        (0..(end / HOP) as usize)
            .map(|n| {
                let about = (n + 1) as f64 - LATENCY as f64;
                let chance = |beats: &mut dyn Iterator<Item = &f64>| {
                    let near = beats.map(|b| (b / HOP - about).abs()).fold(9.0, f64::min);
                    (0.03 + 0.7 * (-near * near).exp()) as f32
                };
                Heard {
                    beat: chance(&mut beats.iter()),
                    downbeat: chance(&mut beats.iter().step_by(4)),
                }
            })
            .collect()
    }

    fn every(period: f64, from: f64, to: f64) -> Vec<f64> {
        let n = ((to - from) / period).ceil() as usize;
        (0..n).map(|i| from + i as f64 * period).collect()
    }

    fn run(clock: &mut Clock, heard: &[Heard]) -> Vec<Beat> {
        let said: Vec<Beat> = heard.iter().map(|&h| clock.hop(h)).collect();
        for pair in said.windows(2) {
            let [a, b] = pair else { unreachable!() };
            assert!(b.count.is_finite() && (0.0..=1.0).contains(&b.confidence));
            if a.epoch == b.epoch {
                assert!(b.count >= a.count, "the count fell: {a:?} {b:?}");
            } else {
                assert_eq!(b.epoch, a.epoch + 1);
            }
        }
        said
    }

    /// When the count passed a whole number without a jump, in seconds, and the slot it was.
    fn fired(said: &[Beat]) -> Vec<(f64, u8)> {
        (said.windows(2).enumerate())
            .filter(|(_, p)| p[0].epoch == p[1].epoch && p[1].count.floor() > p[0].count.floor())
            .map(|(n, p)| {
                let part = (p[1].count.floor() - p[0].count) / (p[1].count - p[0].count);
                ((n as f64 + 1.0 + part) * HOP, p[1].bar_slot)
            })
            .collect()
    }

    /// The furthest any beat fired from `from` on is from one of `beats`, in seconds.
    fn furthest(fired: &[(f64, u8)], beats: &[f64], from: f64) -> f64 {
        let late: Vec<f64> = (fired.iter().map(|f| f.0))
            .filter(|&t| t >= from && t < beats[beats.len() - 1])
            .collect();
        assert!(!late.is_empty(), "nothing fired");
        let off = |t: &f64| beats.iter().map(|b| (b - t).abs()).fold(9.0, f64::min);
        late.iter().map(off).fold(0.0, f64::max)
    }

    #[test]
    fn beats_land_on_time_at_every_tempo() {
        for bpm in [70.0, 90.0, 126.0, 174.0] {
            let beats = every(60.0 / bpm, 0.3, 30.0);
            let said = run(&mut Clock::new(HOP), &heard(&beats, 30.0));
            let fired = fired(&said);
            let off = furthest(&fired, &beats, 8.0);
            assert!(off < 0.015, "{bpm} BPM: {off:.3} s off");
            let last = said[said.len() - 1];
            let tempo = 60.0 / f64::from(last.period);
            assert!((tempo / bpm - 1.0).abs() < 0.01, "{bpm} BPM: {tempo}");
            assert!(last.confidence > 0.7, "{bpm} BPM: {last:?}");
            // Every fourth is the downbeat, and it is the right one.
            for (at, slot) in fired.iter().filter(|f| f.0 > 15.0) {
                let beat = ((at - 0.3) * bpm / 60.0).round() as u32 % 4;
                assert_eq!(u32::from(*slot), beat, "{bpm} BPM at {at:.2}");
            }
        }
    }

    #[test]
    fn nothing_is_published_until_there_is_a_beat() {
        // Flat, and a noise no peak of which is one.
        let mut random = 1_u32;
        let noise: Vec<Heard> = (0..1800)
            .map(|_| {
                random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let beat = (random >> 8) as f32 / 16_777_216.0 * 0.15;
                Heard {
                    beat,
                    downbeat: beat,
                }
            })
            .collect();
        for quiet in [vec![Heard::default(); 1800], noise] {
            let said = run(&mut Clock::new(HOP), &quiet);
            assert!(said.iter().all(|b| *b == Beat::default()));
        }
    }

    #[test]
    fn a_breakdown_is_counted_through_and_confidence_falls() {
        let period = 60.0 / 128.0;
        let mut beats = every(period, 0.3, 20.0);
        let from = beats[beats.len() - 1];
        // Thirty-two beats of nothing, and the beat back where it would have been.
        let back = from + 33.0 * period;
        beats.extend(every(period, back, back + 15.0));
        let said = run(&mut Clock::new(HOP), &heard(&beats, back + 15.0));
        let before = said[(from / HOP) as usize];
        let after = said[(back / HOP) as usize - 1];
        assert_eq!(after.epoch, before.epoch);
        assert!((after.count - before.count - 33.0).abs() < 0.2);
        assert!(
            before.confidence > 0.7 && after.confidence < 0.1,
            "{after:?}"
        );
        assert!(furthest(&fired(&said), &beats, back) < 0.03);
    }

    #[test]
    fn a_beat_that_comes_back_elsewhere_is_jumped_to() {
        let period = 60.0 / 128.0;
        let mut beats = every(period, 0.3, 20.0);
        let back = beats[beats.len() - 1] + 8.45 * period;
        beats.extend(every(period, back, back + 12.0));
        let said = run(&mut Clock::new(HOP), &heard(&beats, back + 12.0));
        let epochs = said[said.len() - 1].epoch - said[(back / HOP) as usize].epoch;
        assert!(epochs >= 1);
        // Four peaks that agree, and a beat's grace.
        assert!(furthest(&fired(&said), &beats, back + 5.0 * period) < 0.03);
    }

    #[test]
    fn a_step_in_tempo_is_followed() {
        let mut beats = every(60.0 / 126.0, 0.3, 20.0);
        let from = beats[beats.len() - 1] + 60.0 / 130.0;
        beats.extend(every(60.0 / 130.0, from, from + 20.0));
        let said = run(&mut Clock::new(HOP), &heard(&beats, from + 20.0));
        assert!(furthest(&fired(&said), &beats, from + 6.0) < 0.02);
        let tempo = 60.0 / said[said.len() - 1].period;
        assert!((tempo - 130.0).abs() < 0.5, "{tempo}");
    }

    #[test]
    fn another_tempo_is_changed_to() {
        let mut beats = every(0.5, 0.3, 20.0);
        let from = beats[beats.len() - 1] + 0.35;
        beats.extend(every(0.35, from, from + 20.0));
        let said = run(&mut Clock::new(HOP), &heard(&beats, from + 20.0));
        assert!(furthest(&fired(&said), &beats, from + 12.0) < 0.02);
    }

    #[test]
    fn a_reset_clock_is_a_new_one() {
        let heard = heard(&every(0.5, 0.3, 12.0), 12.0);
        let mut clock = Clock::new(HOP);
        let first = run(&mut clock, &heard);
        run(&mut clock, &heard[..100]);
        clock.reset();
        assert_eq!(run(&mut clock, &heard), first);
    }
}
