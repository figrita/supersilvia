// SPDX-License-Identifier: AGPL-3.0-or-later

//! How loud a sound is: along its length, which its clip is drawn from with where its beats are, and
//! of the whole mix as it plays.

/// The loudest and the quietest sample of every stretch of a sound, both channels together.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Wave {
    /// Stretches to a second.
    pub rate: f64,
    /// The lowest and the highest sample of each stretch, at 127 to full.
    pub peaks: Vec<(i8, i8)>,
    /// How loud each stretch is with what is lower than a voice left out, in decibels under full.
    /// None while it is still being recorded.
    pub levels: Vec<i8>,
    /// Where the beats of music are, in seconds, in order. None in what has no pulse.
    pub beats: Vec<f32>,
}

/// The level of nothing at all, in decibels.
pub const SILENT: i8 = -120;

impl Wave {
    /// The loudest it is between two seconds, of its `levels`. Silence outside the sound.
    pub fn level(&self, from: f64, to: f64) -> i8 {
        let last = self.levels.len();
        let first = ((from * self.rate).floor().max(0.0) as usize).min(last);
        let end = ((to * self.rate).ceil().max(0.0) as usize).clamp(first, last);
        let levels = self.levels[first..end].iter();
        levels.copied().max().unwrap_or(SILENT)
    }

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

/// How loud a timeline is as it plays, for its meter: what a file of it gets, whatever the speakers
/// have.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Loud {
    /// The loudest sample a moment ago on the left and on the right, 1 being full, falling since.
    pub sides: [f32; 2],
    /// Seconds more for which to say that it was past full, where it was: it is turned down to fit
    /// on its way out.
    over: f64,
}

/// Seconds a meter takes to fall to a tenth.
const FALL: f64 = 0.8;

/// Seconds it says that it was past full.
const OVER: f64 = 2.0;

impl Loud {
    /// `sound` was played, over the last `gone` seconds.
    pub fn hear(&mut self, sound: &[[f32; 2]], gone: f64) {
        // A render starts at the beginning, which may be behind where it was.
        let gone = gone.max(0.0);
        let fallen = 0.1_f64.powf(gone / FALL) as f32;
        for (side, level) in self.sides.iter_mut().enumerate() {
            let peak = sound.iter().map(|s| s[side].abs()).fold(0.0, f32::max);
            *level = peak.max(*level * fallen);
        }
        self.over = if self.sides.iter().any(|level| *level > 1.0) {
            OVER
        } else {
            (self.over - gone).max(0.0)
        };
        // Under what is heard, which it would go on falling through for ever.
        self.sides = self
            .sides
            .map(|level| if level < 1e-4 { 0.0 } else { level });
    }

    /// Whether it has just been past full.
    pub fn is_over(&self) -> bool {
        self.over > 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_meter_jumps_to_a_peak_and_falls_from_it() {
        let mut loud = Loud::default();
        loud.hear(&[[0.1, 0.0], [-0.8, 0.2]], 0.01);
        assert_eq!(loud.sides, [0.8, 0.2]);
        loud.hear(&[[0.0; 2]], FALL);
        assert!((loud.sides[0] - 0.08).abs() < 1e-6, "{loud:?}");
        loud.hear(&[[0.5, 0.0]], 0.01);
        assert_eq!(loud.sides[0], 0.5);
        assert!(!loud.is_over());
        loud.hear(&[[1.2, 0.0]], 0.01);
        loud.hear(&[], 1.0);
        assert!(
            loud.is_over() && loud.sides[0] < 0.1,
            "it is said for longer"
        );
        loud.hear(&[], 1.5);
        assert!(!loud.is_over());
        loud.hear(&[], 10.0);
        assert_eq!(loud.sides, [0.0; 2]);
        // Back to the start of a silent film.
        loud.hear(&[], -8.0);
        assert!(!loud.is_over());
    }

    #[test]
    fn a_stretch_is_the_loudest_of_what_it_covers() {
        let wave = Wave {
            rate: 10.0,
            peaks: vec![(-10, 20), (-127, 5), (0, 127)],
            levels: vec![-30, -12, -20],
            beats: Vec::new(),
        };
        assert_eq!(wave.between(0.0, 0.1), (-10.0 / 127.0, 20.0 / 127.0));
        assert_eq!(wave.between(0.0, 0.3), (-1.0, 1.0));
        assert_eq!(wave.between(1.0, 2.0), (0.0, 0.0));
        assert_eq!(wave.between(-1.0, 0.0), (0.0, 0.0));
        assert_eq!([wave.level(0.0, 0.1), wave.level(0.05, 0.25)], [-30, -12]);
        assert_eq!([wave.level(-1.0, 0.0), wave.level(0.3, 1.0)], [SILENT; 2]);
    }
}
