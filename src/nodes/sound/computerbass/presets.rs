// SPDX-License-Identifier: AGPL-3.0-or-later

//! The presets of a Computer Bass' synth. None of them touches the line, or how high it is tuned.

use super::{CUTOFF, NUMBERS, VOLUME};
use crate::nodes::{Choices, Settings};

macro_rules! presets {
    ($($key:literal $name:literal: $wave:literal, $numbers:expr;)*) => {
        /// Their names, in the order the list has them.
        pub const NAMES: Choices = &[$(($key, $name)),*];
        /// The waveform, and the numbers from Cutoff to Volume in order.
        const PRESETS: &[(&str, [f32; VOLUME + 1 - CUTOFF])] = &[$(($wave, $numbers)),*];
    };
}

// Cutoff, Resonance, Env Mod, Decay, Accent, Drive, Volume.
presets! {
    "squeeze" "Lemon Squeeze": "saw", [420.0, 0.82, 0.5, 0.4, 0.7, 0.15, 1.0];
    "wetFloor" "Wet Floor": "saw", [330.0, 0.95, 0.62, 0.3, 0.85, 0.1, 1.0];
    "bubble" "Bubble Tube": "square", [360.0, 0.88, 0.55, 0.26, 0.6, 0.1, 1.5];
    "lowRide" "Low Ride": "square", [250.0, 0.3, 0.28, 0.5, 0.5, 0.05, 1.3];
    "fence" "Electric Fence": "saw", [700.0, 0.9, 0.66, 0.45, 0.9, 0.75, 0.6];
    "chew" "Rubber Chew": "saw", [500.0, 0.7, 0.35, 0.24, 0.6, 0.45, 0.7];
    "longTail" "Long Tail": "saw", [314.0, 0.86, 0.8, 1.6, 0.6, 0.25, 0.95];
    "hollow" "Hollow Pipe": "square", [900.0, 0.6, 0.15, 0.6, 0.45, 0.0, 1.2];
    "siren" "Tin Siren": "square", [1200.0, 0.98, 0.5, 0.8, 0.8, 0.55, 0.7];
    "dry" "Plain Bread": "saw", [1000.0, 0.1, 0.25, 0.7, 0.4, 0.0, 0.5];
}

/// All that puts preset `place` on a node.
pub fn settings(place: usize) -> Settings {
    let (wave, numbers) = &PRESETS[place];
    let controls = NUMBERS[CUTOFF..=VOLUME].iter().zip(numbers);
    Settings {
        options: vec![
            ("preset", NAMES[place].0.to_owned()),
            ("waveform", (*wave).to_owned()),
        ],
        controls: controls.map(|(input, value)| (input.key, *value)).collect(),
    }
}
