// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which of a device's channels a capture is of: all of them mixed, or one by its number.
//!
//! **A channel is changed where the samples are, on a stream that goes on running**, so nothing is
//! opened again and nobody else on the device hears of it. The one that was fades into the one
//! chosen over [`FADE`], since a cut from one wave to another is a click, in the speakers and in
//! every band at once.
//!
//! **Choosing a channel is no event.** What stood over its threshold is let go of, and a threshold
//! fires again once the new channel has been under it: a voice that was already loud when it was
//! chosen did not just come in.
//!
//! **A channel the device has not is silence**, and never another one.

use super::{BANDS, FFT_SIZE, HOP, tape::Stereo};
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};

/// What a [`Pick`] is of all the channels.
pub const ALL: u16 = 0;

/// Samples one channel takes to fade into another: 10 ms at 48 kHz.
const FADE: usize = 480;

/// Samples until nothing of the channel before is left in the analysis: the fade, a whole window
/// past it, and the steps its smoothing takes to forget.
const SETTLED: usize = FADE + FFT_SIZE + 6 * HOP;

/// The channel chosen, [`ALL`] or a number from one. Written by the tick and read by the thread
/// the samples arrive on.
#[derive(Debug, Default)]
pub struct Pick(AtomicU16);

impl Pick {
    pub fn set(&self, channel: u16) {
        self.0.store(channel, Ordering::Relaxed);
    }

    pub fn get(&self) -> u16 {
        self.0.load(Ordering::Relaxed)
    }

    /// What a device with `channels` says where the one chosen is none of them. `device` names it.
    pub fn missing(&self, device: impl FnOnce() -> String, channels: u16) -> Option<String> {
        let wanted = self.get();
        let has = match channels {
            1 => "1 channel".to_string(),
            n => format!("{n} channels"),
        };
        (wanted > channels).then(|| format!("no channel {wanted}: {} has {has}", device()))
    }
}

/// The half on the audio thread: what each frame of the device's samples is heard as.
pub(super) struct Picked {
    pick: Arc<Pick>,
    from: u16,
    to: u16,
    /// Samples of the fade still to come.
    fading: usize,
    settling: usize,
    /// The thresholds that wait for the new channel to be under them.
    waiting: [bool; BANDS + 1],
}

impl Picked {
    pub fn new(pick: Arc<Pick>) -> Self {
        let to = pick.get();
        Self {
            pick,
            from: to,
            to,
            fading: 0,
            settling: 0,
            waiting: [false; BANDS + 1],
        }
    }

    /// Read the choice, once a block. One made during a fade waits for its end.
    pub fn read(&mut self) {
        let now = self.pick.get();
        if self.fading == 0 && now != self.to {
            (self.from, self.to) = (self.to, now);
            self.fading = FADE;
            self.settling = SETTLED;
            self.waiting = [true; BANDS + 1];
        }
    }

    /// One frame, a sample a channel, as its middle and its two sides.
    pub fn hear(&mut self, frame: &[f32]) -> (f32, Stereo) {
        self.settling = self.settling.saturating_sub(1);
        let to = one(frame, self.to);
        if self.fading == 0 {
            return to;
        }
        self.fading -= 1;
        let was = self.fading as f32 / FADE as f32;
        let from = one(frame, self.from);
        let mix = |a: f32, b: f32| a * was + b * (1.0 - was);
        let sides = [mix(from.1[0], to.1[0]), mix(from.1[1], to.1[1])];
        (mix(from.0, to.0), sides)
    }

    /// The thresholds as the analyzer is to have them: out of reach while they wait.
    pub fn thresholds(&self, set: [f32; BANDS + 1]) -> [f32; BANDS + 1] {
        std::array::from_fn(|i| {
            if self.waiting[i] {
                f32::INFINITY
            } else {
                set[i]
            }
        })
    }

    /// The level each threshold is held against, after a block: one that is under it waits no more.
    pub fn heard(&mut self, levels: [f32; BANDS + 1], set: [f32; BANDS + 1]) {
        if self.settling == 0 {
            for (i, waits) in self.waiting.iter_mut().enumerate() {
                *waits &= levels[i] >= set[i];
            }
        }
    }
}

/// `frame` as `pick` is of it.
fn one(frame: &[f32], pick: u16) -> (f32, Stereo) {
    if let Some(at) = usize::from(pick).checked_sub(1) {
        let sample = frame.get(at).copied().unwrap_or(0.0);
        return (sample, [sample; 2]);
    }
    let middle = frame.iter().sum::<f32>() / frame.len().max(1) as f32;
    // Two channels are a left and a right. More are an interface's inputs, which are not sides.
    let sides = if let [left, right] = *frame {
        [left, right]
    } else {
        [middle; 2]
    };
    (middle, sides)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One channel fades into the next: no two samples of the change are further apart than the
    /// waves themselves go.
    #[test]
    fn a_channel_fades_into_the_next() {
        let pick = Arc::new(Pick::default());
        pick.set(1);
        let mut picked = Picked::new(Arc::clone(&pick));
        picked.read();
        assert_eq!(picked.hear(&[1.0, -1.0, 0.0]), (1.0, [1.0; 2]), "at once");
        pick.set(2);
        picked.read();
        let heard: Vec<f32> = (0..FADE)
            .map(|_| picked.hear(&[1.0, -1.0, 0.0]).0)
            .collect();
        assert!(heard.is_sorted_by(|a, b| a > b && a - b < 0.01));
        assert_eq!(heard.last(), Some(&-1.0));
        assert_eq!(picked.hear(&[1.0, -1.0, 0.0]).1, [-1.0; 2], "on both sides");
        pick.set(9);
        picked.read();
        (0..FADE).for_each(|_| _ = picked.hear(&[1.0; 3]));
        assert_eq!(picked.hear(&[1.0; 3]).0, 0.0, "no channel 9 is silence");
    }

    /// All of them is the mix, which keeps the sides of two.
    #[test]
    fn all_is_the_mix() {
        let mut picked = Picked::new(Arc::default());
        assert_eq!(picked.hear(&[1.0, 0.0]), (0.5, [1.0, 0.0]));
        assert_eq!(picked.hear(&[1.0, 0.0, 0.0, 0.0]), (0.25, [0.25; 2]));
    }

    #[test]
    fn a_missing_channel_says_what_there_is() {
        let pick = Pick::default();
        let missing = |channels| pick.missing(|| "Desk".to_string(), channels);
        assert_eq!(missing(0), None);
        pick.set(2);
        assert_eq!(missing(2), None);
        assert_eq!(missing(1).unwrap(), "no channel 2: Desk has 1 channel");
    }
}
