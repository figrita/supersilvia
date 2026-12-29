// SPDX-License-Identifier: AGPL-3.0-or-later

//! The starting kit: eight pads of seven sounds made of the app's own nodes by `examples/starting_kit.rs`, for a
//! Drum Sampler to be played before there is a file.

use super::{DECAY, KEYS, PITCH, SUSTAIN};
use crate::graph::ControlValue;

pub struct Sound {
    pub name: &'static str,
    pub bytes: &'static [u8],
    /// In semitones.
    pitch: f32,
    /// The choke it is in.
    choke: &'static str,
    /// How long its Decay is, in seconds, which leaves it nearly as it was recorded: the kit's Decay
    /// has something to shorten.
    decay: f32,
}

macro_rules! sounds {
    ($($name:literal, $pitch:literal, $choke:literal, $decay:literal;)*) => {
        /// In the order of their pads.
        pub static SOUNDS: &[Sound] = &[$(Sound {
            name: concat!($name, ".wav"),
            bytes: include_bytes!(concat!("../../../../assets/kit/", $name, ".wav")),
            pitch: $pitch,
            choke: $choke,
            decay: $decay,
        }),*];
    };
}
sounds! {
    "kick", 0.0, "off", 3.0;
    "snare", 0.0, "off", 2.0;
    "clap", 0.0, "off", 2.0;
    "rim", 0.0, "off", 1.0;
    "closed hat", 0.0, "1", 1.0;
    "open hat", 0.0, "1", 3.0;
    "tom", 0.0, "off", 3.0;
    "tom", 7.0, "off", 3.0;
}

type Options = Vec<(&'static str, String)>;
type Controls = Vec<(&'static str, ControlValue)>;

/// What puts the kit on a node, its files being `files` in the project.
pub fn settings(files: Vec<String>) -> (Options, Controls) {
    let (mut options, mut controls) = (Vec::new(), Vec::new());
    for ((sound, keys), file) in SOUNDS.iter().zip(&KEYS).zip(files) {
        options.push((keys.file, file));
        options.push((keys.choke, sound.choke.to_owned()));
        controls.push((keys.numbers[PITCH], ControlValue::Float(sound.pitch)));
        controls.push((keys.numbers[SUSTAIN], ControlValue::Float(0.0)));
        controls.push((keys.numbers[DECAY], ControlValue::Float(sound.decay)));
    }
    (options, controls)
}
