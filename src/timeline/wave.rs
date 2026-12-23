// SPDX-License-Identifier: AGPL-3.0-or-later

//! How loud a sound is along its length, which its clip is drawn from, and where its beats are.

/// The loudest and the quietest sample of every stretch of a sound, both channels together.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Wave {
    /// Stretches to a second.
    pub rate: f64,
    /// The lowest and the highest sample of each stretch, at 127 to full.
    pub peaks: Vec<(i8, i8)>,
    /// Where the beats of music are, in seconds, in order. None in what has no pulse.
    pub beats: Vec<f32>,
}

impl Wave {
    /// The lowest and highest sample between two seconds, as fractions of full. Silence outside
    /// the sound.
    pub fn between(&self, from: f64, to: f64) -> (f32, f32) {
        let last = self.peaks.len();
        let first = ((from * self.rate).floor().max(0.0) as usize).min(last);
        let end = ((to * self.rate).ceil().max(0.0) as usize).clamp(first, last);
        let stretches = &self.peaks[first..end];
        let low = stretches.iter().map(|p| p.0).min().unwrap_or(0);
        let high = stretches.iter().map(|p| p.1).max().unwrap_or(0);
        (f32::from(low) / 127.0, f32::from(high) / 127.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stretch_is_the_loudest_of_what_it_covers() {
        let wave = Wave {
            rate: 10.0,
            peaks: vec![(-10, 20), (-127, 5), (0, 127)],
            beats: Vec::new(),
        };
        assert_eq!(wave.between(0.0, 0.1), (-10.0 / 127.0, 20.0 / 127.0));
        assert_eq!(wave.between(0.0, 0.3), (-1.0, 1.0));
        assert_eq!(wave.between(1.0, 2.0), (0.0, 0.0));
        assert_eq!(wave.between(-1.0, 0.0), (0.0, 0.0));
    }
}
