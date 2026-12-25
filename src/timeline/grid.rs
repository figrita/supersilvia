// SPDX-License-Identifier: AGPL-3.0-or-later

//! The beat of a timeline, which the hits of its action rows are put down on. A bar is four beats,
//! as it is to a sequencer, and the first begins with the timeline.

use serde::{Deserialize, Serialize};

/// How closely a beat is divided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    /// Hits go anywhere.
    Off,
    Quarter,
    Eighth,
    /// Three to a beat.
    Triplet,
    #[default]
    Sixteenth,
    ThirtySecond,
}

impl Step {
    pub const ALL: [Self; 6] = [
        Self::Off,
        Self::Quarter,
        Self::Eighth,
        Self::Triplet,
        Self::Sixteenth,
        Self::ThirtySecond,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Quarter => "1/4",
            Self::Eighth => "1/8",
            Self::Triplet => "1/8T",
            Self::Sixteenth => "1/16",
            Self::ThirtySecond => "1/32",
        }
    }

    /// How many there are to a beat. None where it is off.
    pub fn to_beat(self) -> Option<u32> {
        Some(match self {
            Self::Off => return None,
            Self::Quarter => 1,
            Self::Eighth => 2,
            Self::Triplet => 3,
            Self::Sixteenth => 4,
            Self::ThirtySecond => 8,
        })
    }
}

/// Beats to a bar.
pub const BAR: u32 = 4;

/// The slowest tempo and the fastest, in beats a minute.
pub const TEMPOS: (f32, f32) = (20.0, 400.0);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Grid {
    /// In beats a minute.
    pub tempo: f32,
    pub step: Step,
}

impl Default for Grid {
    fn default() -> Self {
        Self {
            tempo: 120.0,
            step: Step::default(),
        }
    }
}

impl Grid {
    /// With a tempo there can be.
    pub(super) fn settle(&mut self) {
        self.tempo = if self.tempo.is_finite() {
            self.tempo.clamp(TEMPOS.0, TEMPOS.1)
        } else {
            Self::default().tempo
        };
    }

    /// How long a beat is, in seconds.
    pub fn beat(&self) -> f64 {
        60.0 / f64::from(self.tempo)
    }

    /// How long a step is, in seconds. None where hits go anywhere.
    pub fn every(&self) -> Option<f64> {
        Some(self.beat() / f64::from(self.step.to_beat()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_is_a_part_of_a_beat() {
        let mut grid = Grid::default();
        let every = Step::ALL.map(|step| {
            grid.step = step;
            grid.every().map(|s| (s * 1e4).round() / 1e4)
        });
        let is = [
            None,
            Some(0.5),
            Some(0.25),
            Some(0.1667),
            Some(0.125),
            Some(0.0625),
        ];
        assert_eq!(every, is);
        for (says, is) in [(f32::NAN, 120.0), (0.0, 20.0), (1e9, 400.0), (97.5, 97.5)] {
            grid.tempo = says;
            grid.settle();
            assert_eq!(grid.tempo, is);
        }
    }
}
