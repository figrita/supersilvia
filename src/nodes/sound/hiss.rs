// SPDX-License-Identifier: AGPL-3.0-or-later

//! Hiss: noise to hear. The Noise family draws it; this is the raw thing, for wind, a snare or a
//! hi-hat.
//!
//! The three colors are silvia's. White is a random number a sample. Pink falls by 3 dB an octave,
//! as most of the world's noise does, by Paul Kellet's three filters. Brown falls by 6, a random
//! walk held to its box.

use super::{OUTPUT, Role, moved};
use crate::audio::engine::{In, Io, Unit, unit};
use crate::nodes::{Category, Control, Family, NodeDef, OptionDef, OptionKind};

// What the library, the canvas and the file know of it.
pub static DEF: NodeDef = NodeDef {
    slug: "hiss",
    category: Category::Sound,
    family: Some(Family::Parts),
    icon: "🐈",
    label: "Hiss",
    tooltip: "Noise to hear. White is bright, Pink is even, Brown is a rumble. Through a Filter it \
              is wind; times an Envelope it is a drum.",
    // A knob a sound can be cabled into: `knob`. A sound with no knob: `input`.
    inputs: &[moved(
        "level",
        "Level",
        Control::num(0.3, 0.0, 1.0, 0.01, ""),
    )],
    options: &[OptionDef {
        key: "type",
        label: "Type",
        default: "white",
        choices: &[("white", "White"), ("pink", "Pink"), ("brown", "Brown")],
        // An option is read when the unit is made, which is again whenever one changes.
        kind: OptionKind::Runtime,
        ..OptionDef::EMPTY
    }],
    outputs: &[OUTPUT],
    // How the engine makes one, from the node: its inputs by key, its options as they are.
    sound: Some(Role::Makes(|s| {
        unit(Hiss {
            level: s.input("level"),
            color: match s.option("type") {
                "pink" => Color::Pink,
                "brown" => Color::Brown,
                _ => Color::White,
            },
            // Two of them differ, and each is the same in every render.
            seed: u64::from(s.id().0),
        })
    })),
    ..NodeDef::EMPTY
};

enum Color {
    White,
    Pink,
    Brown,
}

/// What the node says: nothing here changes from sample to sample.
struct Hiss {
    level: In,
    color: Color,
    seed: u64,
}

/// What it remembers from one sample to the next. An edit of the patch, or of the Type, leaves it.
#[derive(Clone)]
struct State {
    dice: Dice,
    pink: [f64; 3],
    brown: f64,
}

impl Unit for Hiss {
    type State = State;

    fn start(&self) -> State {
        self.start_voice(0)
    }

    // The voices of one node are as unlike as two nodes are.
    fn start_voice(&self, voice: usize) -> State {
        State {
            dice: Dice::new(self.seed + ((voice as u64) << 32)),
            pink: [0.0; 3],
            brown: 0.0,
        }
    }

    /// One sample.
    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        let white = s.dice.roll();
        let sound = match self.color {
            Color::White => white,
            Color::Pink => {
                let [a, b, c] = &mut s.pink;
                *a = 0.997_65 * *a + white * 0.099_046;
                *b = 0.963 * *b + white * 0.296_516_4;
                *c = 0.57 * *c + white * 1.052_691_3;
                (*a + *b + *c + white * 0.1848) * 0.11
            }
            Color::Brown => {
                // It leaks a little, or it would wander off where no speaker can follow.
                s.brown = (s.brown + white * 0.02) / 1.02;
                s.brown * 3.5
            }
        };
        // `io.get` is what is on an input at this very sample: a knob, a number or a sound.
        sound * io.get(self.level)
    }
}

/// Random numbers −1 to 1, the same ones from the same seed.
#[derive(Clone)]
pub struct Dice(u64);

impl Dice {
    pub fn new(seed: u64) -> Self {
        // Spread out, so two nodes made one after the other have nothing in common.
        Self((seed + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    #[inline]
    pub fn roll(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 52) as f64 - 1.0
    }
}

#[cfg(test)]
mod tests {
    use crate::nodes::sound::bench::{Bench, level, power_at};

    /// White is as loud high as low, Pink falls 3 dB an octave and Brown 6, each no louder than a
    /// sound should be, and two of them are not one noise.
    #[test]
    fn each_color_falls_as_it_should() {
        let noise = |color| {
            let mut bench = Bench::new("hiss");
            bench.option("type", color);
            bench.play(4.0)
        };
        // Three octaves, each measured over a band and not at one place.
        let fall = |sound: &[f32]| {
            let band = |f: f64| {
                (0..24)
                    .map(|i| power_at(sound, f * (1.0 + f64::from(i) * 0.01)))
                    .sum::<f64>()
            };
            10.0 * (band(400.0) / band(3200.0)).log10() / 3.0
        };
        let (white, pink, brown) = (noise("white"), noise("pink"), noise("brown"));
        assert!(fall(&white).abs() < 0.8, "{}", fall(&white));
        assert!((fall(&pink) - 3.0).abs() < 1.0, "{}", fall(&pink));
        assert!((fall(&brown) - 6.0).abs() < 1.0, "{}", fall(&brown));
        for sound in [&white, &pink, &brown] {
            assert!((0.02..0.4).contains(&level(sound)), "{}", level(sound));
        }
        assert_eq!(noise("white"), white, "the same every time");
    }
}
