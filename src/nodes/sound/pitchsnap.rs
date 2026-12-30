// SPDX-License-Identifier: AGPL-3.0-or-later

//! Pitch Snap: a voice pulled to the nearest note of a scale, or to one that is cabled in.
//!
//! What finds the pitch and moves it is [`voice`](super::voice). This says where to: which note, how
//! much of the way and how quickly. A note is held to until the voice is plainly nearer the next, so
//! one sung between two does not flutter.

use super::voice::Voice;
use super::{OUTPUT, Role, input, knob};
use crate::audio::engine::{In, Io, Unit, unit, wave};
use crate::nodes::{Category, Control, NodeDef, OptionDef, OptionKind};

/// The notes there are over a key, in semitones, by the scale's name.
const SCALES: &[(&str, &[u8])] = &[
    ("chromatic", &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]),
    ("major", &[0, 2, 4, 5, 7, 9, 11]),
    ("minor", &[0, 2, 3, 5, 7, 8, 10]),
    ("harmonic", &[0, 2, 3, 5, 7, 8, 11]),
    ("pentatonic", &[0, 2, 4, 7, 9]),
    ("minorpentatonic", &[0, 3, 5, 7, 10]),
    ("blues", &[0, 3, 5, 6, 7, 10]),
];

const KEYS: &[(&str, &str)] = &[
    ("c", "C"),
    ("cs", "C#"),
    ("d", "D"),
    ("ds", "D#"),
    ("e", "E"),
    ("f", "F"),
    ("fs", "F#"),
    ("g", "G"),
    ("gs", "G#"),
    ("a", "A"),
    ("as", "A#"),
    ("b", "B"),
];

pub static DEF: NodeDef = NodeDef {
    slug: "pitchsnap",
    category: Category::Sound,
    icon: "🤖",
    label: "Pitch Snap",
    tooltip: "Pulls a voice to the nearest note of a scale. Time is how long it takes: 0 is the \
              hard, robotic effect, and 0.1 leaves the vibrato in. Amount is how much of the way. \
              Shift moves it by semitones and leaves the vowels as they are. A pitch in Hz at \
              Target says the note instead. One voice at a time, 14 ms late; what has no pitch, a \
              breath or an s, goes through.",
    inputs: &[
        input("input", "Sound In"),
        input("target", "Target"),
        knob("time", "Time", Control::num(0.05, 0.0, 1.0, 0.001, "s")),
        knob("amount", "Amount", Control::num(1.0, 0.0, 1.0, 0.01, "")),
        knob("shift", "Shift", Control::num(0.0, -24.0, 24.0, 0.01, "st")),
    ],
    options: &[
        OptionDef {
            key: "key",
            label: "Key",
            default: "c",
            choices: KEYS,
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "scale",
            label: "Scale",
            default: "chromatic",
            choices: &[
                ("chromatic", "Chromatic"),
                ("major", "Major"),
                ("minor", "Minor"),
                ("harmonic", "Harmonic Minor"),
                ("pentatonic", "Pentatonic"),
                ("minorpentatonic", "Minor Pentatonic"),
                ("blues", "Blues"),
            ],
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
    ],
    outputs: &[OUTPUT],
    sound: Some(Role::Makes(|s| {
        let key = KEYS.iter().position(|(key, _)| *key == s.option("key"));
        let scale = SCALES.iter().find(|(name, _)| *name == s.option("scale"));
        unit(PitchSnap {
            input: s.input("input"),
            target: s.input("target"),
            time: s.input("time"),
            amount: s.input("amount"),
            shift: s.input("shift"),
            notes: Notes {
                key: key.unwrap_or(0) as f64,
                steps: scale.unwrap_or(&SCALES[0]).1,
            },
        })
    })),
    ..NodeDef::EMPTY
};

/// The notes of a scale, 60 being middle C.
struct Notes {
    key: f64,
    steps: &'static [u8],
}

/// How much nearer the next note is, in semitones, before the last one is let go.
const HOLDS: f64 = 0.2;

impl Notes {
    /// The nearest to `to`.
    fn nearest(&self, to: f64) -> f64 {
        let octave = ((to - self.key) / 12.0).floor() * 12.0 + self.key;
        let mut best = octave;
        for step in self.steps {
            for up in [-12.0, 0.0, 12.0] {
                let note = octave + up + f64::from(*step);
                if (note - to).abs() < (best - to).abs() {
                    best = note;
                }
            }
        }
        best
    }

    /// The nearest, or `held` where that is one of them and about as near.
    fn hold(&self, held: Option<f64>, to: f64) -> f64 {
        let near = self.nearest(to);
        let as_near = |held: &f64| (held - to).abs() < (near - to).abs() + HOLDS;
        held.filter(|held| as_near(held) && self.nearest(*held) == *held)
            .unwrap_or(near)
    }
}

struct PitchSnap {
    input: In,
    target: In,
    time: In,
    amount: In,
    shift: In,
    notes: Notes,
}

#[derive(Clone)]
struct State {
    voice: Voice,
    /// The note it is on, and the one it is pulled to, while it is on one.
    at: Option<(f64, f64)>,
    /// How far it is pulled by now, in semitones.
    pull: f64,
    /// The last target and its note, and the last Time and how much of the way that is a sample.
    target: (f64, f64),
    time: (f64, f64),
}

/// The lowest pitch in Hz that is a target. Nothing is cabled in, or no key is down, under it.
const TARGET: f64 = 20.0;

fn note(hertz: f64) -> f64 {
    69.0 + 12.0 * wave::log2(hertz / 440.0)
}

fn hertz(note: f64) -> f64 {
    440.0 * wave::exp2((note - 69.0) / 12.0)
}

impl Unit for PitchSnap {
    type State = State;

    fn start(&self) -> State {
        State {
            voice: Voice::new(),
            at: None,
            pull: 0.0,
            target: (f64::NAN, 0.0),
            time: (f64::NAN, 1.0),
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        if s.voice.hears(io.get(self.input)) {
            s.at = s.voice.pitch().map(|pitch| {
                let on = note(pitch);
                if s.at.is_none() {
                    s.pull = 0.0;
                }
                (on, self.notes.hold(s.at.map(|(_, to)| to), on))
            });
        }
        let Some((on, to)) = s.at else {
            return s.voice.sings(440.0);
        };
        let target = io.get(self.target);
        if target.to_bits() != s.target.0.to_bits() {
            s.target = (target, note(target.max(TARGET)));
        }
        let to = if target >= TARGET { s.target.1 } else { to };
        let time = io.get(self.time);
        if time.to_bits() != s.time.0.to_bits() {
            let all = if time > 0.0 { wave::toward(time) } else { 1.0 };
            s.time = (time, all);
        }
        s.pull += (to - on - s.pull) * s.time.1;
        let sung = on + s.pull * io.get(self.amount) + io.get(self.shift);
        s.voice.sings(hertz(sung))
    }
}

#[cfg(test)]
mod tests {
    use super::super::voice::throat::{self, Sung};
    use super::*;
    use crate::audio::samples::Samples;
    use crate::nodes::sound::bench::{Bench, level};

    fn scale(key: f64, name: &str) -> Notes {
        let steps = SCALES.iter().find(|(n, _)| *n == name).unwrap().1;
        Notes { key, steps }
    }

    #[test]
    fn a_scale_has_its_notes() {
        assert_eq!(scale(0.0, "chromatic").nearest(60.4), 60.0);
        assert_eq!(scale(0.0, "major").nearest(61.1), 62.0);
        assert_eq!(scale(0.0, "major").nearest(59.6), 60.0);
        // A major has a C sharp, and its G sharp is nearer than its A.
        assert_eq!(scale(9.0, "major").nearest(60.2), 61.0);
        assert_eq!(scale(9.0, "major").nearest(68.3), 68.0);
        for (name, steps) in SCALES {
            for key in 0..12 {
                let notes = scale(f64::from(key), name);
                for tenth in 300..900 {
                    let to = f64::from(tenth) / 10.0;
                    let got = notes.nearest(to);
                    let is = (0..128).map(f64::from).filter(|n| {
                        let step = (n - f64::from(key)).rem_euclid(12.0);
                        steps.iter().any(|s| f64::from(*s) == step)
                    });
                    let near = is.map(|n| (n - to).abs()).fold(f64::INFINITY, f64::min);
                    assert!(
                        ((got - to).abs() - near).abs() < 1e-9,
                        "{name} {key} {to}: {got}"
                    );
                }
            }
        }
        assert_eq!(DEF.option("scale").unwrap().choices.len(), SCALES.len());
    }

    /// A voice between two notes stays on the one it was on until it is plainly nearer the next, and
    /// not on one that the scale has no more.
    #[test]
    fn a_note_is_held_to() {
        let notes = scale(0.0, "chromatic");
        assert_eq!(notes.hold(Some(60.0), 60.55), 60.0);
        assert_eq!(notes.hold(Some(60.0), 60.65), 61.0);
        assert_eq!(notes.hold(None, 60.55), 61.0);
        assert_eq!(scale(0.0, "major").hold(Some(61.0), 61.1), 62.0);
    }

    /// Three seconds of a voice into it, and what comes out, from half a second on.
    fn tuned(voice: &[f64], set: impl Fn(&mut Bench)) -> Vec<f64> {
        let mut bench = Bench::new("pitchsnap");
        let file = bench.add("soundfile");
        bench.cable(file, "sound", bench.under, "input");
        bench.set_of(file, "level", 1.0);
        bench.file_of(file, Samples::of(voice.iter().map(|v| *v as f32).collect()));
        bench.press_of(file, "play", 0, crate::nodes::Edge::Down);
        set(&mut bench);
        bench.play(3.0)[24_000..]
            .iter()
            .map(|v| f64::from(*v))
            .collect()
    }

    /// How far from `hertz` a sound is, in cents, piece by piece.
    fn off(sound: &[f64], hertz: f64) -> Vec<f64> {
        let pieces = sound.as_chunks::<4800>().0.iter();
        pieces
            .map(|p| 1200.0 * (throat::pitch(p, hertz) / hertz).log2())
            .collect()
    }

    fn worst(off: &[f64]) -> f64 {
        off.iter().fold(0.0, |a, b| a.max(b.abs()))
    }

    /// A voice with a vibrato of 25 cents that drifts by 15 is on its note at once with a Time of 0,
    /// and half way there with half an Amount. With a long Time its middle is, and its vibrato stays.
    #[test]
    fn a_voice_is_pulled_to_its_note() {
        // A little over the A at 220 Hz.
        let sung = Sung {
            hertz: 221.0,
            vibrato: 0.25,
            drift: 0.15,
            ..Sung::default()
        };
        let hard = off(&tuned(&sung.sing(3.0), |b| b.set("time", 0.0)), 220.0);
        assert!(worst(&hard) < 3.0, "{hard:?}");
        let before = worst(&off(&sung.sing(3.0)[24_000..], 220.0));
        assert!(before > 30.0, "{before}");
        let still = Sung {
            vibrato: 0.0,
            drift: 0.0,
            hertz: 223.0,
            ..sung
        };
        let half = off(&tuned(&still.sing(3.0), |b| b.set("amount", 0.5)), 220.0);
        assert!(half.iter().all(|c| (c - 11.7).abs() < 2.0), "{half:?}");
        let soft = off(&tuned(&sung.sing(3.0), |b| b.set("time", 0.3)), 220.0);
        let mean = soft.iter().sum::<f64>() / soft.len() as f64;
        assert!(mean.abs() < 12.0, "{mean}");
    }

    /// A Target says the note whatever the scale does, and Shift is on top of either.
    #[test]
    fn a_target_says_the_note() {
        let sung = Sung {
            hertz: 147.5,
            vibrato: 0.3,
            ..Sung::default()
        };
        let to = |target: f64, shift: f64| {
            tuned(&sung.sing(3.0), |b| {
                b.set("time", 0.0);
                b.set("shift", shift);
                b.input_number("target", target);
            })
        };
        for (target, shift, is) in [
            (196.0, 0.0, 196.0),
            (110.0, 0.0, 110.0),
            (196.0, 12.0, 392.0),
            // No key is down: the nearest note, a D.
            (0.0, 0.0, 146.832),
        ] {
            let sound = to(target, shift);
            let off = off(&sound, is);
            assert!(worst(&off) < 5.0, "{target} {shift}: {off:?}");
            let loud: Vec<f32> = sound.iter().map(|v| *v as f32).collect();
            let was: Vec<f32> = sung.sing(3.0).iter().map(|v| *v as f32).collect();
            let gain = 20.0 * (level(&loud) / level(&was)).log10();
            assert!(gain.abs() < 2.5, "{target} {shift}: {gain}");
        }
    }

    /// Time, Amount, Shift and the note itself thrown about: no leap in it that is not in the voice.
    #[test]
    fn nothing_that_moves_clicks() {
        let sung = Sung {
            hertz: 180.0,
            vibrato: 0.5,
            drift: 0.5,
            ..Sung::default()
        };
        let voice = sung.sing(3.0);
        let bend = |s: &[f64]| {
            let bends = s.windows(3).map(|w| (w[0] - 2.0 * w[1] + w[2]).abs());
            bends.fold(0.0, f64::max)
        };
        let sound = tuned(&voice, |b| {
            b.set("time", 0.0);
            let square = b.add("tone");
            b.option_of(square, "waveform", "square");
            b.set_of(square, "pitch", 20.0);
            b.set_of(square, "level", 1.0);
            for (key, text) in [("shift", "a * 7"), ("amount", "0.5 + a / 2")] {
                let shape = b.add("formula");
                b.formula(shape, text);
                b.cable(square, "sound", shape, "a");
                b.cable(shape, "output", b.under, key);
            }
        });
        assert!(
            bend(&sound) < 1.6 * bend(&voice),
            "{} {}",
            bend(&sound),
            bend(&voice)
        );
    }
}
