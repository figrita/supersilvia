// SPDX-License-Identifier: AGPL-3.0-or-later

//! The beat of a sound, as a steady count.
//!
//! A small network hears where beats fall ([`net`]), and a clock makes a count of them that
//! never runs backward ([`clock`]). A [`Tracker`] is the two behind an
//! [`Analyzer`](super::Analyzer), sixty hops a second on whichever thread the sound arrives on.
//! Only the Main Input's analyzer carries one, and it runs only while a Beat Tracker node is in
//! the graph. See docs/media.md.

pub mod clock;
pub mod net;

use clock::Clock;
use net::Net;

/// The network's weights: `scripts/beat-weights.py` writes them, and `licenses/aubio.txt` says
/// whose they are.
pub const WEIGHTS: &[u8] = include_bytes!("../../../assets/beat/beat.f16");

/// Where the beat of a sound is. All zero until one is found.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Beat {
    /// Beats since the first found. A whole number is a beat.
    pub count: f64,
    /// Seconds to a beat, or 0 while none is found.
    pub period: f32,
    /// How sure it is, 0 to 1.
    pub confidence: f32,
    /// How many times the count was put somewhere rather than moved there, the first beat found
    /// among them.
    pub epoch: u32,
}

impl Beat {
    /// Whether there is a beat to count.
    pub fn found(&self) -> bool {
        self.period > 0.0
    }

    /// The same beat `seconds` later.
    #[must_use]
    pub fn after(self, seconds: f64) -> Self {
        if !self.found() {
            return self;
        }
        Self {
            count: self.count + seconds / f64::from(self.period),
            ..self
        }
    }
}

/// The network and its clock over a sound handed to it in blocks of any length. It allocates in
/// [`Tracker::new`] and nowhere else.
pub struct Tracker {
    net: Net,
    clock: Clock,
    rate: f64,
    /// The samples of the hop being gathered, and how many there are.
    hop: Vec<f32>,
    gathered: usize,
    beat: Beat,
    wanted: bool,
}

impl Tracker {
    /// One for sound at `rate`, which nobody wants yet.
    pub fn new(rate: u32) -> Self {
        let len = Net::hop_len(rate).max(1);
        Self {
            net: Net::new(WEIGHTS, rate),
            clock: Clock::new(len as f64 / f64::from(rate)),
            rate: f64::from(rate),
            hop: vec![0.0; len],
            gathered: 0,
            beat: Beat::default(),
            wanted: false,
        }
    }

    /// Run, or stand by: a tracker nobody wants costs nothing, and starts again from nothing heard.
    pub fn want(&mut self, wanted: bool) {
        if wanted != self.wanted {
            self.wanted = wanted;
            self.reset();
        }
    }

    pub fn is_wanted(&self) -> bool {
        self.wanted
    }

    /// Forgets everything heard.
    pub fn reset(&mut self) {
        self.net.reset();
        self.clock.reset();
        self.gathered = 0;
        self.beat = Beat::default();
    }

    /// Takes in the next of the sound.
    pub fn push(&mut self, mut block: &[f32]) {
        if !self.wanted {
            return;
        }
        while !block.is_empty() {
            let len = (self.hop.len() - self.gathered).min(block.len());
            let (now, rest) = block.split_at(len);
            self.hop[self.gathered..][..len].copy_from_slice(now);
            self.gathered += len;
            block = rest;
            if self.gathered == self.hop.len() {
                self.gathered = 0;
                self.beat = self.clock.hop(self.net.hop(&self.hop));
            }
        }
    }

    /// Where the beat is at the end of the last block.
    pub fn beat(&self) -> Beat {
        self.beat.after(self.gathered as f64 / self.rate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    const RATE: u32 = 48_000;

    /// A kick on every beat from the third tenth of a second.
    fn kicks(bpm: f64, seconds: f64) -> Vec<f32> {
        let beat = 60.0 / bpm;
        (0..(seconds * f64::from(RATE)) as usize)
            .map(|i| {
                let t = i as f64 / f64::from(RATE) - 0.3;
                if t < 0.0 {
                    return 0.0;
                }
                let on = t % beat;
                let turns = 50.0 * on + 110.0 / 35.0 * (1.0 - (-35.0 * on).exp());
                (0.9 * (TAU * turns).sin() * (-9.0 * on).exp()) as f32
            })
            .collect()
    }

    fn wanted() -> Tracker {
        let mut tracker = Tracker::new(RATE);
        tracker.want(true);
        tracker
    }

    /// The beat after each block of `len`.
    fn heard(tracker: &mut Tracker, sound: &[f32], len: usize) -> Vec<Beat> {
        (sound.chunks(len))
            .map(|block| {
                tracker.push(block);
                tracker.beat()
            })
            .collect()
    }

    #[test]
    fn beats_land_on_a_kick() {
        for bpm in [90.0, 126.0, 174.0] {
            let said = heard(&mut wanted(), &kicks(bpm, 30.0), 480);
            let mut furthest = 0.0_f64;
            let mut fired = 0;
            for (n, pair) in said.windows(2).enumerate() {
                let (a, b) = (pair[0], pair[1]);
                if a.epoch != b.epoch || b.count.floor() <= a.count.floor() {
                    continue;
                }
                let part = (b.count.floor() - a.count) / (b.count - a.count);
                let at = (n as f64 + 1.0 + part) * 0.01;
                if at > 8.0 {
                    let beats = (at - 0.3) * bpm / 60.0;
                    let off = (beats - beats.round()) * 60.0 / bpm;
                    furthest = furthest.max(off.abs());
                    fired += 1;
                }
            }
            eprintln!("{bpm} BPM: within {:.1} ms", furthest * 1e3);
            assert!(fired > 30, "{bpm} BPM: {fired}");
            assert!(furthest < 0.018, "{bpm} BPM: {furthest}");
            let tempo = 60.0 / f64::from(said[said.len() - 1].period);
            assert!((tempo / bpm - 1.0).abs() < 0.01, "{bpm} BPM: {tempo}");
        }
    }

    #[test]
    fn a_sound_is_heard_the_same_in_any_blocks() {
        let sound = kicks(126.0, 12.0);
        let at_the_end = |len| *heard(&mut wanted(), &sound, len).last().unwrap();
        let one = at_the_end(480);
        assert!(one.found());
        for len in [64, 4096] {
            assert_eq!(at_the_end(len), one, "{len}");
        }
    }

    #[test]
    fn silence_and_noise_have_no_beat() {
        let mut random = 9_u32;
        let noise: Vec<f32> = (0..30 * RATE)
            .map(|_| {
                random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                0.2 * ((random >> 8) as f32 / 8_388_608.0 - 1.0)
            })
            .collect();
        for sound in [vec![0.0; 30 * RATE as usize], noise] {
            let said = heard(&mut wanted(), &sound, 480);
            assert!(said.iter().all(|b| *b == Beat::default()));
        }
    }

    #[test]
    fn a_reset_tracker_is_a_new_one() {
        let sound = kicks(126.0, 10.0);
        let mut tracker = wanted();
        let first = heard(&mut tracker, &sound, 1000);
        tracker.reset();
        assert_eq!(heard(&mut tracker, &sound, 1000), first);
    }

    #[test]
    fn one_nobody_wants_never_runs_the_network() {
        let sound = kicks(126.0, 10.0);
        let mut tracker = Tracker::new(RATE);
        tracker.push(&sound);
        assert_eq!((tracker.clock.now, tracker.beat()), (0, Beat::default()));
        tracker.want(true);
        tracker.push(&sound);
        assert!(tracker.clock.now == 600 && tracker.beat().found());
        // And one no longer wanted forgets.
        tracker.want(false);
        tracker.push(&sound);
        assert_eq!((tracker.clock.now, tracker.beat()), (0, Beat::default()));
    }

    #[test]
    fn a_loop_of_four_bars_is_counted_through() {
        // Sixteen beats at 125, to the sample.
        let mut bars = kicks(125.0, 8.3);
        let head: Vec<f32> = bars.drain(..14_400).collect();
        bars.truncate(16 * 23_040);
        let mut tracker = wanted();
        tracker.push(&head);
        let mut said = Vec::new();
        for _ in 0..8 {
            said.extend(heard(&mut tracker, &bars, 800));
        }
        let from = said.iter().position(Beat::found).unwrap();
        let (first, last) = (said[from], said[said.len() - 1]);
        assert!(
            from < 480 && last.epoch == first.epoch,
            "{first:?} {last:?}"
        );
    }
}
