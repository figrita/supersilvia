// SPDX-License-Identifier: AGPL-3.0-or-later

//! Registrations to start from. Each is all of the organ but how loud it is.

use super::{BARS, KEYS, NUMBERS};
use crate::graph::Node;
use crate::nodes::{Choices, Settings};

struct Preset {
    /// Type, Scanner, Vibrato, Percussion, its level and its decay.
    chosen: [&'static str; 6],
    bars: [f32; BARS],
    tone: f32,
}

const OPTIONS: [&str; 6] = [
    "type",
    "scanner",
    "vibrato",
    "percussion",
    "strength",
    "decay",
];

macro_rules! presets {
    ($($key:literal $name:literal: $chosen:expr, $bars:expr, $tone:literal;)*) => {
        pub const NAMES: Choices = &[$(($key, $name)),*];
        const PRESETS: &[Preset] = &[$(Preset { chosen: $chosen, bars: $bars, tone: $tone }),*];
    };
}
presets! {
    "plain" "Three Down": ["tonewheel", "off", "off", "off", "normal", "fast"],
        [8.0, 8.0, 8.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.3;
    "jazz" "Jazz Trio": ["tonewheel", "c3", "off", "third", "soft", "fast"],
        [8.0, 8.0, 8.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.35;
    "gospel" "Full Gospel": ["tonewheel", "c3", "off", "off", "normal", "fast"],
        [8.0, 8.0, 8.0, 8.0, 8.0, 8.0, 8.0, 8.0, 8.0], 0.5;
    "ballad" "Slow Ballad": ["tonewheel", "c1", "off", "off", "normal", "fast"],
        [8.0, 4.0, 8.0, 0.0, 0.0, 0.0, 0.0, 0.0, 6.0], 0.15;
    "rock" "Loud Band": ["tonewheel", "off", "off", "second", "normal", "fast"],
        [8.0, 8.0, 8.0, 8.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.8;
    "hymn" "Small Chapel": ["tonewheel", "v1", "off", "off", "normal", "fast"],
        [0.0, 0.0, 8.0, 6.0, 0.0, 4.0, 0.0, 0.0, 2.0], 0.1;
    "garage" "Garage": ["transistor", "off", "on", "off", "normal", "fast"],
        [6.0, 0.0, 8.0, 6.0, 4.0, 5.0, 0.0, 0.0, 4.0], 0.7;
    "flutes" "Soft Transistor": ["transistor", "off", "on", "off", "normal", "fast"],
        [8.0, 0.0, 7.0, 5.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0;
    "beach" "Beach Party": ["combo", "off", "on", "off", "normal", "fast"],
        [0.0, 0.0, 8.0, 7.0, 0.0, 6.0, 0.0, 0.0, 0.0], 0.8;
    "film" "Late Film": ["combo", "off", "on", "off", "normal", "slow"],
        [8.0, 0.0, 6.0, 4.0, 5.0, 0.0, 0.0, 0.0, 0.0], 0.25;
}

/// All that puts preset `place` on a node.
pub fn settings(place: usize) -> Settings {
    let preset = &PRESETS[place];
    let chosen = OPTIONS.iter().zip(preset.chosen);
    let mut controls: Vec<_> = KEYS.into_iter().zip(preset.bars).collect();
    controls.extend([("tone", preset.tone), (NUMBERS[0].key, 6.0)]);
    Settings {
        options: chosen.map(|(key, v)| (*key, v.to_owned())).collect(),
        controls,
    }
}

/// Which one a node is set to, where it is one.
pub fn of(node: &Node) -> Option<usize> {
    (0..PRESETS.len()).find(|place| {
        let all = settings(*place);
        all.options.iter().all(|(key, v)| node.option(key) == v)
            && all
                .controls
                .iter()
                .all(|(key, v)| (node.number(key) - v).abs() < 0.005)
    })
}
