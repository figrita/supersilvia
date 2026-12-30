// SPDX-License-Identifier: AGPL-3.0-or-later

//! What an FM Synth can be set to at one press, in the numbers its face has.
//!
//! All of them were made for it. The first is what a new node is.

use super::{
    ALGORITHM, BREAK, COARSE, CURVES, DETUNE, FEEDBACK, FINE, KEY_SYNC, KEYS, LEFT, LEVEL,
    LEVEL_AT, LFO_SPEED, LFO_SYNC, MODES, NUMBERS, ONS, OPERATORS, PITCH_LEVEL, PITCH_RATE, PRESET,
    RATE, RATE_KEY, RIGHT, TREMOLO, VELOCITY, VIBRATO, WAVE, WAVES, WHOLE, WHOLES,
};
use crate::nodes::{Choices, Settings};

/// Everything one operator is set to, but whether it is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Operator {
    pub numbers: [i16; NUMBERS],
    pub is_fixed: bool,
    /// The places of its two curves in [`CURVES`].
    pub curves: [u8; 2],
}

/// Everything a preset is but its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Patch {
    pub operators: [Operator; OPERATORS],
    pub whole: [i16; WHOLES],
    /// The place of the LFO's wave in [`WAVES`].
    pub wave: u8,
    pub lfo_sync: bool,
    pub key_sync: bool,
}

pub struct Preset {
    pub key: &'static str,
    pub patch: Patch,
}

/// Four rates, four levels, how its pitch is to the key's (Coarse, Fine, Detune), and its Level.
const fn op(rates: [i16; 4], levels: [i16; 4], tuned: [i16; 3], level: i16) -> Operator {
    let mut numbers = [0; NUMBERS];
    let mut i = 0;
    while i < 4 {
        numbers[RATE + i] = rates[i];
        numbers[LEVEL_AT + i] = levels[i];
        i += 1;
    }
    numbers[BREAK] = 39;
    numbers[COARSE] = tuned[0];
    numbers[FINE] = tuned[1];
    numbers[DETUNE] = tuned[2];
    numbers[LEVEL] = level;
    Operator {
        numbers,
        is_fixed: false,
        curves: [0, 0],
    }
}

impl Operator {
    const fn velocity(mut self, by: i16) -> Self {
        self.numbers[VELOCITY] = by;
        self
    }

    const fn rate_key(mut self, by: i16) -> Self {
        self.numbers[RATE_KEY] = by;
        self
    }

    const fn tremolo(mut self, by: i16) -> Self {
        self.numbers[TREMOLO] = by;
        self
    }

    /// Its Break, how deep it goes to the left and the right of that, and by which curves.
    const fn scaled(mut self, at: i16, left: i16, right: i16, a: u8, b: u8) -> Self {
        self.numbers[BREAK] = at;
        self.numbers[LEFT] = left;
        self.numbers[RIGHT] = right;
        self.curves = [a, b];
        self
    }
}

const fn patch(algorithm: i16, feedback: i16, operators: [Operator; OPERATORS]) -> Patch {
    let mut whole = [0; WHOLES];
    whole[ALGORITHM] = algorithm;
    whole[FEEDBACK] = feedback;
    whole[LFO_SPEED] = 35;
    let patch = Patch {
        operators,
        whole,
        wave: 0,
        lfo_sync: true,
        key_sync: true,
    };
    patch.pitch([99, 99, 99, 99, 50, 50, 50, 50])
}

impl Patch {
    /// Its LFO's speed and delay, and how much of it goes to the pitch and to the levels.
    const fn lfo(mut self, to: [i16; 4]) -> Self {
        let mut i = 0;
        while i < 4 {
            self.whole[LFO_SPEED + i] = to[i];
            i += 1;
        }
        self
    }

    const fn vibrato(mut self, by: i16) -> Self {
        self.whole[VIBRATO] = by;
        self
    }

    /// Its pitch envelope: four rates and four levels, 50 being none.
    const fn pitch(mut self, to: [i16; 8]) -> Self {
        let mut i = 0;
        while i < 4 {
            self.whole[PITCH_RATE + i] = to[i];
            self.whole[PITCH_LEVEL + i] = to[4 + i];
            i += 1;
        }
        self
    }

    /// No operator goes back to the start of its turn with a key.
    const fn free(mut self) -> Self {
        self.key_sync = false;
        self
    }

    /// What puts it on a node, as the preset called `key`.
    pub fn settings(&self, key: &str) -> Settings {
        let on = |is: bool| ONS[usize::from(is)].0.to_owned();
        let mut options = vec![
            (PRESET, key.to_owned()),
            (WAVE, WAVES[usize::from(self.wave)].0.to_owned()),
            (LFO_SYNC, on(self.lfo_sync)),
            (KEY_SYNC, on(self.key_sync)),
        ];
        let mut controls = Vec::new();
        for (operator, keys) in self.operators.iter().zip(&KEYS) {
            options.push((keys.on, on(true)));
            let mode = MODES[usize::from(operator.is_fixed)].0;
            options.push((keys.mode, mode.to_owned()));
            for (key, curve) in [keys.left, keys.right].into_iter().zip(operator.curves) {
                options.push((key, CURVES[usize::from(curve)].0.to_owned()));
            }
            let numbers = operator.numbers.iter().map(|v| f32::from(*v));
            controls.extend(keys.numbers.into_iter().zip(numbers));
        }
        let whole = self.whole.iter().map(|v| f32::from(*v));
        controls.extend(WHOLE.into_iter().zip(whole));
        Settings { options, controls }
    }
}

macro_rules! presets {
    ($($key:literal $name:literal = $patch:expr;)*) => {
        pub const PRESETS: &[Preset] = &[$(Preset { key: $key, patch: $patch }),*];
        /// Their names, for the face.
        pub const CHOICES: Choices = &[$(($key, $name)),*];
    };
}
presets! {
    "glass" "Glass Keys" = patch(5, 5, [
            op([96,28,22,60],[99,78,0,0],[1,0,2],96).velocity(2).rate_key(3),
            op([96,60,30,60],[99,70,0,0],[14,0,0],62).velocity(6).rate_key(3).scaled(39,0,24,1,1),
            op([95,26,20,58],[99,80,0,0],[1,0,-2],97).velocity(2).rate_key(3),
            op([95,32,22,58],[99,82,0,0],[1,0,0],78).velocity(5).rate_key(3).scaled(45,0,18,1,1),
            op([95,30,20,60],[99,76,0,0],[1,0,5],88).velocity(2).rate_key(2),
            op([95,40,20,60],[99,70,0,0],[1,0,-5],70).velocity(5).rate_key(2).scaled(45,0,18,1,1),
        ]);
    "bark" "Bark Piano" = patch(5, 6, [
            op([98,30,24,64],[99,76,0,0],[1,0,1],99).velocity(3).rate_key(3),
            op([98,55,35,64],[99,62,0,0],[7,0,0],66).velocity(7).rate_key(4).scaled(41,0,30,1,1),
            op([98,30,24,64],[99,76,0,0],[1,0,-1],98).velocity(3).rate_key(3),
            op([98,38,26,64],[99,84,20,0],[1,0,0],87).velocity(6).rate_key(3).scaled(41,0,22,1,1),
            op([98,36,28,64],[99,70,0,0],[2,0,3],80).velocity(4).rate_key(3),
            op([98,48,28,64],[99,70,0,0],[2,0,0],74).velocity(6).rate_key(3).scaled(41,0,22,1,1),
        ]);
    "clav" "Funk Clav" = patch(4, 6, [
            op([99,42,30,78],[99,86,0,0],[1,0,0],99).velocity(2).rate_key(3),
            op([99,45,32,78],[99,84,40,0],[1,0,0],85).velocity(5).rate_key(3).scaled(48,0,26,1,1),
            op([99,60,35,78],[99,75,30,0],[4,0,0],72).velocity(5).rate_key(3).scaled(48,0,26,1,1),
            op([99,44,30,78],[99,84,0,0],[1,0,3],96).velocity(2).rate_key(3),
            op([99,50,32,78],[99,82,40,0],[3,0,0],80).velocity(5).rate_key(3).scaled(48,0,26,1,1),
            op([99,65,35,78],[99,70,20,0],[5,0,0],66).velocity(4).rate_key(3).scaled(48,0,26,1,1),
        ]);
    "drawbars" "Drawbars" = patch(32, 3, [
            op([99,99,99,82],[99,99,99,0],[0,0,1],92),
            op([99,99,99,82],[99,99,99,0],[1,0,0],97),
            op([99,99,99,82],[99,99,99,0],[1,50,-1],88),
            op([99,99,99,82],[99,99,99,0],[2,0,1],87),
            op([99,99,99,82],[99,99,99,0],[4,0,0],80),
            op([99,68,99,82],[99,0,0,0],[3,0,0],88).velocity(3),
        ]).lfo([34,0,6,0]).vibrato(2);
    "roundbass" "Round Bass" = patch(16, 4, [
            op([99,38,28,74],[99,90,72,0],[0,0,0],94).velocity(2).rate_key(2),
            op([99,46,30,74],[99,68,50,0],[0,0,0],80).velocity(4).rate_key(2),
            op([99,62,30,74],[99,40,0,0],[1,0,0],74).velocity(5).rate_key(2),
            op([99,60,30,74],[99,40,0,0],[1,0,0],56).velocity(3),
            op([99,70,40,74],[99,20,0,0],[3,0,0],68).velocity(6).rate_key(2),
            op([99,60,40,74],[99,20,0,0],[1,0,0],60).velocity(3),
        ]);
    "slap" "Slap Wire" = patch(17, 6, [
            op([99,42,32,76],[99,88,60,0],[1,0,0],94).velocity(3).rate_key(3),
            op([99,55,30,76],[99,74,50,0],[1,0,0],84).velocity(5).rate_key(3),
            op([99,50,34,76],[99,70,40,0],[0,0,0],78).velocity(3).rate_key(2),
            op([99,70,40,76],[99,50,0,0],[5,0,0],74).velocity(6).rate_key(3),
            op([99,75,45,76],[99,40,0,0],[9,0,0],72).velocity(7).rate_key(3),
            op([99,75,45,76],[99,30,0,0],[1,0,0],78).velocity(5),
        ]);
    "acid" "Rubber Line" = patch(18, 7, [
            op([99,40,30,78],[99,92,82,0],[1,0,0],94).velocity(2),
            op([99,44,28,78],[99,76,60,0],[1,0,0],82).velocity(5),
            op([99,40,30,78],[99,80,64,0],[1,0,2],78).velocity(5),
            op([99,56,34,78],[99,60,30,0],[2,0,0],72).velocity(6),
            op([99,56,34,78],[99,60,30,0],[1,0,0],64).velocity(4),
            op([99,56,34,78],[99,50,20,0],[3,0,0],60).velocity(4),
        ]);
    "brass" "Brass Choir" = patch(22, 6, [
            op([70,40,40,62],[99,95,95,0],[1,0,-3],98).velocity(2).rate_key(1),
            op([58,34,40,62],[92,80,76,0],[1,0,0],84).velocity(4).rate_key(1).scaled(48,0,14,1,1),
            op([66,40,40,62],[99,95,95,0],[1,0,4],96).velocity(2).rate_key(1),
            op([68,40,40,62],[99,95,95,0],[1,0,-5],96).velocity(2).rate_key(1),
            op([64,40,40,62],[99,95,95,0],[2,0,2],86).velocity(3).rate_key(1),
            op([56,34,40,62],[90,78,74,0],[1,0,0],82).velocity(4).rate_key(1).scaled(48,0,14,1,1),
        ]).lfo([36,40,6,0]).vibrato(2).pitch([92,80,99,99,46,50,50,50]);
    "strings" "Slow Strings" = patch(2, 5, [
            op([46,40,40,48],[96,94,92,0],[1,0,-4],96).velocity(1),
            op([50,40,40,48],[92,86,84,0],[1,0,0],80).velocity(2).scaled(46,0,22,1,1),
            op([42,40,40,46],[96,94,92,0],[1,0,5],96).velocity(1),
            op([46,40,40,48],[92,86,84,0],[1,0,2],78).velocity(2).scaled(46,0,22,1,1),
            op([46,40,40,48],[90,84,80,0],[2,0,0],64).velocity(2).scaled(46,0,26,1,1),
            op([46,40,40,48],[90,84,80,0],[3,0,0],56).scaled(46,0,26,1,1),
        ]).lfo([33,50,8,0]).vibrato(3);
    "icepad" "Ice Pad" = patch(5, 4, [
            op([36,30,30,38],[99,94,90,0],[1,0,-5],95).velocity(1),
            op([30,24,24,38],[90,70,78,0],[3,0,2],66).velocity(2).scaled(50,0,20,1,1),
            op([32,30,30,36],[99,94,90,0],[1,0,5],95).velocity(1),
            op([26,22,24,38],[88,66,80,0],[7,0,-3],58).velocity(2).scaled(50,0,24,1,1),
            op([40,30,30,40],[99,90,84,0],[2,0,3],84).velocity(1),
            op([24,20,24,40],[90,60,76,0],[5,0,0],60).velocity(2).scaled(50,0,24,1,1),
        ]).lfo([22,30,8,20]).vibrato(2).free();
    "flute" "Breath Flute" = patch(12, 5, [
            op([64,50,50,66],[99,92,90,0],[1,0,0],98).velocity(1).tremolo(1),
            op([60,50,50,66],[84,70,66,0],[1,0,0],64).velocity(3),
            op([99,60,50,66],[92,54,50,0],[1,0,0],74).velocity(2),
            op([99,60,50,66],[99,80,76,0],[7,43,0],82),
            op([99,60,50,66],[99,80,76,0],[11,17,0],82),
            op([99,60,50,66],[99,80,76,0],[13,71,0],80),
        ]).lfo([33,45,10,12]).vibrato(3);
    "lead" "Wire Lead" = patch(7, 7, [
            op([90,40,40,72],[99,96,96,0],[1,0,-3],99).velocity(1),
            op([86,36,36,72],[99,86,84,0],[1,0,0],84).velocity(3).scaled(55,0,16,1,1),
            op([90,40,40,72],[99,96,96,0],[1,0,4],98).velocity(1),
            op([88,36,36,72],[99,80,78,0],[2,0,0],78).velocity(3).scaled(55,0,16,1,1),
            op([88,36,36,72],[99,80,78,0],[1,0,0],80).velocity(3).scaled(55,0,16,1,1),
            op([88,36,36,72],[99,80,78,0],[1,0,0],74).velocity(2),
        ]).lfo([36,48,14,0]).vibrato(3).pitch([90,75,99,99,54,50,50,50]);
    "bell" "Tower Bell" = patch(5, 3, [
            op([96,24,18,34],[99,82,0,0],[1,0,0],96).velocity(2).rate_key(1),
            op([96,22,16,34],[99,84,0,0],[3,50,0],80).velocity(3).rate_key(1),
            op([96,28,20,34],[99,76,0,0],[2,1,0],90).velocity(2).rate_key(1),
            op([96,26,18,34],[99,80,0,0],[2,76,0],78).velocity(3).rate_key(1),
            op([96,40,24,34],[99,60,0,0],[0,0,0],90).velocity(2).rate_key(1),
            op([96,34,20,34],[99,72,0,0],[1,41,0],82).velocity(3).rate_key(1),
        ]);
    "marimba" "Soft Mallet" = patch(5, 0, [
            op([99,48,38,54],[99,72,0,0],[1,0,0],99).velocity(3).rate_key(4),
            op([99,72,50,60],[99,20,0,0],[4,0,0],72).velocity(6).rate_key(4),
            op([99,60,45,54],[99,50,0,0],[4,0,0],82).velocity(4).rate_key(4),
            op([99,78,60,60],[99,0,0,0],[10,0,0],66).velocity(6).rate_key(4),
            op([99,50,38,54],[99,70,0,0],[1,0,2],90).velocity(3).rate_key(4),
            op([99,80,60,60],[99,0,0,0],[3,0,0],70).velocity(6).rate_key(3),
        ]);
    "kalimba" "Thumb Tines" = patch(7, 3, [
            op([99,40,34,56],[99,78,0,0],[1,0,0],99).velocity(2).rate_key(4),
            op([99,66,40,56],[99,40,0,0],[5,38,0],70).velocity(5).rate_key(4),
            op([99,52,40,56],[99,60,0,0],[3,0,2],78).velocity(4).rate_key(4),
            op([99,74,50,56],[99,20,0,0],[8,0,0],70).velocity(6).rate_key(4),
            op([99,70,50,56],[99,20,0,0],[1,0,0],66).velocity(5).rate_key(4),
            op([99,80,60,56],[99,0,0,0],[11,0,0],74).velocity(6).rate_key(4),
        ]);
    "logdrum" "Log Drum" = patch(2, 5, [
            op([99,46,40,60],[99,82,0,0],[1,0,0],99).velocity(3).rate_key(2),
            op([99,64,40,60],[99,50,0,0],[1,0,0],86).velocity(5).rate_key(2),
            op([99,58,40,60],[99,50,0,0],[0,0,0],94).velocity(3).rate_key(2),
            op([99,68,40,60],[99,40,0,0],[2,76,0],80).velocity(5).rate_key(2),
            op([99,76,50,60],[99,20,0,0],[1,0,0],74).velocity(5),
            op([99,82,50,60],[99,0,0,0],[6,0,0],76).velocity(6),
        ]).pitch([78,60,99,99,66,50,50,50]);
    "metal" "Metal Stab" = patch(21, 7, [
            op([99,46,36,58],[99,80,0,0],[1,0,-2],97).velocity(3).rate_key(2),
            op([99,50,36,58],[99,76,0,0],[2,0,3],88).velocity(3).rate_key(2),
            op([99,50,34,58],[99,78,30,0],[1,41,0],86).velocity(5).rate_key(2),
            op([99,46,36,58],[99,80,0,0],[1,0,4],96).velocity(3).rate_key(2),
            op([99,54,36,58],[99,70,0,0],[3,0,-3],84).velocity(3).rate_key(2),
            op([99,52,34,58],[99,76,30,0],[2,24,0],82).velocity(5).rate_key(2),
        ]);
    "init" "Plain Sine" = patch(1, 0, [
            op([99,99,99,80],[99,99,99,0],[1,0,0],99),
            op([99,99,99,80],[99,99,99,0],[1,0,0],0),
            op([99,99,99,80],[99,99,99,0],[1,0,0],0),
            op([99,99,99,80],[99,99,99,0],[1,0,0],0),
            op([99,99,99,80],[99,99,99,0],[1,0,0],0),
            op([99,99,99,80],[99,99,99,0],[1,0,0],0),
        ]);
}
