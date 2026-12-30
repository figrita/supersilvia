// SPDX-License-Identifier: AGPL-3.0-or-later

//! The presets a Poly Mini can be set to.

use super::{NUMBERS, RANGES, WAVES};
use crate::nodes::{Choices, Settings};

/// One preset: what its options say, and [`NUMBERS`] in order.
struct Preset {
    ranges: [&'static str; 3],
    waves: [&'static str; 3],
    /// `keys3`, `color` and `release`.
    rest: [&'static str; 3],
    numbers: [f32; NUMBERS.len()],
}

macro_rules! presets {
    ($($key:literal $name:literal:
        $ranges:expr, $waves:expr, $rest:expr,
        tune $tune:expr, mix $mix:expr, drive $drive:literal,
        filter $filter:expr, shape $shape:expr, loud $loud:expr,
        moves $moves:expr, glide $glide:literal, drift $drift:literal,
        hard $hard:expr, volume $volume:literal;
    )*) => {
        /// Their names, in the order the list has them.
        pub const NAMES: Choices = &[$(($key, $name)),*];
        const PRESETS: &[Preset] = &[$(Preset {
            ranges: $ranges,
            waves: $waves,
            rest: $rest,
            numbers: {
                let (t, m, f, s, l, v, h): (
                    [f32; 3], [f32; 4], [f32; 4], [f32; 3], [f32; 3], [f32; 3], [f32; 2],
                ) = ($tune, $mix, $filter, $shape, $loud, $moves, $hard);
                [
                    t[0], t[1], t[2], m[0], m[1], m[2], m[3], $drive, f[0], f[1], f[2], f[3],
                    s[0], s[1], s[2], l[0], l[1], l[2], v[0], v[1], v[2], $glide, $drift, h[0],
                    h[1], $volume,
                ]
            },
        }),*];
    };
}

presets! {
    "fatBass" "Fat Bass":
        ["16", "16", "32"], ["saw", "saw", "square"], ["on", "white", "off"],
        tune [0.0, 0.06, -0.07], mix [0.8, 0.7, 0.6, 0.0], drive 0.45,
        filter [180.0, 1.6, 3.2, 0.35], shape [0.004, 0.45, 0.15], loud [0.004, 0.5, 0.8],
        moves [0.0, 0.0, 0.0], glide 0.0, drift 0.3, hard [0.4, 0.6], volume 1.0;
    "rubberBass" "Rubber Bass":
        ["16", "16", "16"], ["shark", "wide", "triangle"], ["on", "white", "off"],
        tune [0.0, 0.03, 12.0], mix [0.9, 0.5, 0.2, 0.0], drive 0.6,
        filter [110.0, 5.0, 3.6, 0.5], shape [0.012, 0.28, 0.0], loud [0.004, 0.4, 0.6],
        moves [0.0, 0.0, 0.0], glide 0.03, drift 0.2, hard [0.6, 0.5], volume 1.2;
    "subBass" "Deep Sub":
        ["16", "32", "8"], ["triangle", "triangle", "triangle"], ["on", "white", "off"],
        tune [0.0, 0.0, 0.0], mix [0.9, 0.5, 0.15, 0.0], drive 0.5,
        filter [320.0, 0.7, 1.0, 0.6], shape [0.004, 0.2, 0.0], loud [0.006, 0.6, 0.9],
        moves [0.0, 0.0, 0.0], glide 0.05, drift 0.1, hard [0.3, 0.5], volume 1.1;
    "acidLine" "Squelch":
        ["8", "16", "8"], ["saw", "square", "saw"], ["on", "white", "off"],
        tune [0.0, 0.0, 0.0], mix [0.9, 0.0, 0.0, 0.0], drive 0.7,
        filter [170.0, 13.0, 3.8, 0.3], shape [0.003, 0.24, 0.0], loud [0.003, 0.4, 0.7],
        moves [0.0, 0.0, 0.0], glide 0.06, drift 0.1, hard [0.8, 0.4], volume 1.0;
    "luckyLead" "Lucky Lead":
        ["8", "8", "16"], ["square", "square", "square"], ["on", "white", "on"],
        tune [0.0, 0.05, -0.05], mix [0.8, 0.7, 0.5, 0.0], drive 0.5,
        filter [900.0, 2.2, 1.6, 0.5], shape [0.01, 0.6, 0.5], loud [0.005, 0.25, 0.9],
        moves [0.0, 0.0, 0.0], glide 0.18, drift 0.3, hard [0.3, 0.4], volume 0.6;
    "vibratoLead" "Singing Lead":
        ["8", "8", "lo"], ["saw", "wide", "triangle"], ["off", "white", "on"],
        tune [0.0, 0.08, 15.8], mix [0.8, 0.6, 0.0, 0.0], drive 0.55,
        filter [1100.0, 3.0, 1.4, 0.6], shape [0.05, 0.8, 0.6], loud [0.02, 0.3, 0.9],
        moves [0.0, 0.22, 0.05], glide 0.1, drift 0.3, hard [0.4, 0.4], volume 0.8;
    "whistle" "Whistle":
        ["4", "8", "lo"], ["triangle", "triangle", "triangle"], ["off", "pink", "on"],
        tune [0.0, 0.0, 14.5], mix [0.8, 0.0, 0.0, 0.05], drive 0.2,
        filter [2200.0, 1.2, 0.0, 0.8], shape [0.05, 0.3, 1.0], loud [0.06, 0.2, 1.0],
        moves [0.0, 0.16, 0.0], glide 0.14, drift 0.2, hard [0.2, 0.4], volume 1.9;
    "brass" "Brass Section":
        ["8", "8", "8"], ["saw", "saw", "saw"], ["on", "white", "on"],
        tune [0.0, 0.09, -0.08], mix [0.7, 0.7, 0.6, 0.0], drive 0.4,
        filter [260.0, 1.1, 3.6, 0.6], shape [0.07, 0.5, 0.6], loud [0.03, 0.3, 0.9],
        moves [0.0, 0.0, 0.0], glide 0.0, drift 0.5, hard [0.6, 0.5], volume 0.9;
    "softHorn" "Soft Horn":
        ["8", "8", "16"], ["shark", "wide", "triangle"], ["on", "white", "on"],
        tune [0.0, 0.05, 0.0], mix [0.8, 0.4, 0.3, 0.0], drive 0.3,
        filter [220.0, 0.8, 2.2, 0.8], shape [0.12, 0.8, 0.6], loud [0.06, 0.35, 0.9],
        moves [0.0, 0.0, 0.0], glide 0.04, drift 0.4, hard [0.7, 0.5], volume 1.1;
    "warmPad" "Warm Pad":
        ["8", "8", "16"], ["saw", "saw", "shark"], ["on", "white", "on"],
        tune [0.0, 0.11, -0.09], mix [0.6, 0.6, 0.6, 0.0], drive 0.25,
        filter [420.0, 0.9, 1.8, 0.4], shape [0.9, 2.5, 0.5], loud [0.6, 1.8, 0.9],
        moves [0.0, 0.0, 0.0], glide 0.0, drift 0.8, hard [0.3, 0.3], volume 1.15;
    "sweepPad" "Slow Sweep":
        ["8", "4", "16"], ["wide", "saw", "saw"], ["on", "white", "on"],
        tune [0.0, 0.07, -0.1], mix [0.6, 0.35, 0.6, 0.06], drive 0.35,
        filter [160.0, 5.5, 4.8, 0.3], shape [2.6, 4.0, 0.3], loud [0.5, 2.5, 0.9],
        moves [0.0, 0.0, 0.0], glide 0.0, drift 0.7, hard [0.3, 0.3], volume 0.7;
    "strings" "String Machine":
        ["8", "4", "8"], ["saw", "saw", "narrow"], ["on", "white", "on"],
        tune [0.0, 0.08, -0.12], mix [0.6, 0.4, 0.5, 0.0], drive 0.15,
        filter [2400.0, 0.7, 0.8, 0.5], shape [0.3, 1.0, 0.7], loud [0.25, 0.9, 0.95],
        moves [0.0, 0.0, 0.0], glide 0.0, drift 0.9, hard [0.2, 0.3], volume 1.5;
    "pluck" "Rosin Pluck":
        ["8", "8", "4"], ["saw", "narrow", "saw"], ["on", "white", "on"],
        tune [0.0, 0.06, -0.05], mix [0.7, 0.6, 0.3, 0.0], drive 0.4,
        filter [240.0, 2.8, 4.4, 0.6], shape [0.003, 0.3, 0.0], loud [0.003, 0.9, 0.0],
        moves [0.0, 0.0, 0.0], glide 0.0, drift 0.4, hard [0.7, 0.6], volume 1.6;
    "clavichord" "Funk Keys":
        ["8", "8", "16"], ["narrow", "wide", "narrow"], ["on", "white", "on"],
        tune [0.0, 0.03, 0.0], mix [0.8, 0.4, 0.4, 0.0], drive 0.5,
        filter [500.0, 3.6, 2.8, 0.7], shape [0.003, 0.18, 0.1], loud [0.003, 0.35, 0.35],
        moves [0.0, 0.0, 0.0], glide 0.0, drift 0.2, hard [0.8, 0.7], volume 1.4;
    "organ" "Reed Organ":
        ["16", "8", "4"], ["square", "square", "square"], ["on", "white", "off"],
        tune [0.0, 0.02, -0.02], mix [0.6, 0.6, 0.4, 0.0], drive 0.3,
        filter [1500.0, 0.8, 0.4, 0.5], shape [0.003, 0.05, 0.0], loud [0.006, 0.1, 1.0],
        moves [0.0, 0.0, 0.0], glide 0.0, drift 0.2, hard [0.1, 0.2], volume 0.9;
    "metal" "Bent Metal":
        ["8", "4", "2"], ["triangle", "triangle", "triangle"], ["on", "white", "on"],
        tune [0.0, 4.96, 8.8], mix [0.7, 0.4, 0.0, 0.0], drive 0.3,
        filter [1800.0, 1.5, 2.0, 0.8], shape [0.003, 0.7, 0.0], loud [0.003, 1.6, 0.0],
        moves [0.0, 9.0, 0.6], glide 0.0, drift 0.3, hard [0.7, 0.6], volume 2.0;
}

/// All that puts preset `place` on a node.
pub fn settings(place: usize) -> Settings {
    let preset = &PRESETS[place];
    let mut options = vec![("preset", NAMES[place].0.to_owned())];
    let each = RANGES.iter().zip(preset.ranges);
    options.extend(each.map(|(key, value)| (*key, value.to_owned())));
    let each = WAVES.iter().zip(preset.waves);
    options.extend(each.map(|(key, value)| (*key, value.to_owned())));
    let each = ["keys3", "color", "release"].into_iter().zip(preset.rest);
    options.extend(each.map(|(key, value)| (key, value.to_owned())));
    let numbers = NUMBERS.iter().zip(preset.numbers);
    Settings {
        options,
        controls: numbers.map(|(input, value)| (input.key, value)).collect(),
    }
}
