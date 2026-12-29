// SPDX-License-Identifier: AGPL-3.0-or-later

//! Tone: a sound with a pitch.
//!
//! **Its corners are smoothed.** A square wave worked out a sample at a time has corners between two
//! samples, and rounding them to one is heard as a harsh ring that is no part of the note. Each
//! corner is bent over the sample either side of it (PolyBLEP), and a Triangle's the same way.
//!
//! **A list at Pitch is a chord**: each item is a voice, up to [`VOICES`]. They are kept as loud
//! together as one is, by the square root of how many there are, each comes and goes over a few
//! milliseconds, and none starts at the same place in its turn as another, so a chord does not
//! begin with a thump.
//!
//! **A list at Wave is the sound itself**, one turn of it from end to end, −1 to 1. Any list there
//! is can be heard: one that was drawn, or another sound's Waveform.
//!
//! **A sound at Phase moves the place in the turn**, 1 being a whole one, and leaves the pitch alone:
//! what a Yamaha DX7 does and calls FM (John Chowning, *The Synthesis of Complex Audio Spectra by
//! Means of Frequency Modulation*, 1973). At Pitch the same sound gives the same bands beside the
//! note, but there the depth is in Hz, so it has to grow with the pitch for the tone to stay, and
//! what is not even about 0 puts the note out of tune: its own output fed back above all.

use super::{OUTPUT, Role, input, knob};
use crate::audio::engine::{In, Io, List, SECOND, Unit, unit, wave};
use crate::graph::PortType::ListNumber;
use crate::nodes::{Category, Control, InputDef, NodeDef, OptionDef, OptionKind};

/// The most voices at once. What a longer list has past it is not heard.
pub const VOICES: usize = 16;

pub static DEF: NodeDef = NodeDef {
    slug: "tone",
    category: Category::Sound,
    icon: "🎺",
    label: "Tone",
    tooltip: "A steady note. Pitch is in Hz, and a list at Pitch is a chord, up to 16 notes. A \
              list at Wave is one turn of the sound itself, from -1 to 1, in place of the \
              Waveform. Cable another Tone into Phase for FM: the louder that one is, the brighter \
              this one, and in tune at any depth.",
    inputs: &[
        knob(
            "pitch",
            "Pitch",
            Control::num_log(220.0, 20.0, 20_000.0, 0.01, "Hz"),
        ),
        InputDef {
            key: "wave",
            label: "Wave",
            ty: ListNumber,
            control: Control::None,
        },
        input("phase", "Phase"),
        knob("level", "Level", Control::num(0.3, 0.0, 1.0, 0.01, "")),
    ],
    listed: &["pitch"],
    options: &[OptionDef {
        key: "waveform",
        label: "Waveform",
        default: "sine",
        choices: &[
            ("sine", "Sine"),
            ("triangle", "Triangle"),
            ("saw", "Saw"),
            ("square", "Square"),
        ],
        kind: OptionKind::Runtime,
        ..OptionDef::EMPTY
    }],
    outputs: &[OUTPUT],
    sound: Some(Role::Makes(|s| {
        unit(Tone {
            pitch: s.input("pitch"),
            wave: s.input("wave"),
            phase: s.input("phase"),
            level: s.input("level"),
            shape: match s.option("waveform") {
                "triangle" => Shape::Triangle,
                "saw" => Shape::Saw,
                "square" => Shape::Square,
                _ => Shape::Sine,
            },
            swell: wave::toward(0.004),
        })
    })),
    ..NodeDef::EMPTY
};

enum Shape {
    Sine,
    Triangle,
    Saw,
    Square,
}

struct Tone {
    pitch: In,
    wave: In,
    phase: In,
    level: In,
    shape: Shape,
    /// How much of the way a voice comes or goes in a sample.
    swell: f64,
}

#[derive(Clone, Copy, Default)]
struct Voice {
    /// Where it is in its turn, 0 to 1.
    at: f64,
    pitch: f64,
    /// How loud it is, 0 for one that is not there.
    loud: f64,
}

#[derive(Clone)]
struct State {
    voices: [Voice; VOICES],
    /// How many there may be: past it every voice is silent.
    used: usize,
    /// What was on Phase a sample ago.
    phase: f64,
    /// The first sample is still to come, where a single tone is at its level at once.
    first: bool,
}

impl Unit for Tone {
    type State = State;

    fn start(&self) -> State {
        let mut voices = [Voice::default(); VOICES];
        for (i, voice) in voices.iter_mut().enumerate() {
            // The golden ratio's steps, which never come near one another.
            voice.at = (i as f64 * 0.618_033_988_75).fract();
        }
        State {
            voices,
            used: 0,
            phase: 0.0,
            first: true,
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        let chord = io.list(self.pitch);
        let sung = chord.map_or(1, |list| list.now.len().min(VOICES));
        s.used = s.used.max(sung);
        let each = match sung {
            0 | 1 => 1.0,
            n => 1.0 / (n as f64).sqrt(),
        };
        let table = io.list(self.wave).filter(|list| !list.now.is_empty());
        let come = table.map_or(1.0, |list| list.come(io));
        let phase = io.get(self.phase);
        // How far that alone has carried it since the last sample.
        let carried = if s.first { 0.0 } else { phase - s.phase };
        s.phase = phase;
        let mut sum = 0.0;
        for (i, voice) in s.voices[..s.used].iter_mut().enumerate() {
            let to = if i < sung { each } else { 0.0 };
            voice.loud += (to - voice.loud) * self.swell;
            if s.first || (to - voice.loud).abs() < 1e-6 {
                voice.loud = to;
            }
            if i < sung {
                voice.pitch = match chord {
                    Some(list) => item(list, i, list.come(io)),
                    None => io.get(self.pitch),
                };
            }
            let go = (voice.pitch / SECOND).clamp(-0.5, 0.5);
            let place = voice.at + phase;
            let place = place - place.floor();
            sum += voice.loud
                * match table {
                    Some(list) => {
                        let now = turn(&list.now, place).unwrap_or(0.0);
                        turn(&list.was, place).map_or(now, |was| was + (now - was) * come)
                    }
                    None => self.shape.at(place, (go + carried).abs().min(0.5)),
                };
            let at = voice.at + go;
            voice.at = at - at.floor();
        }
        while s.used > sung && s.voices[s.used - 1].loud == 0.0 {
            s.used -= 1;
        }
        s.first = false;
        sum * io.get(self.level)
    }
}

/// Item `i` of a list, on its way from what it was.
fn item(list: &List, i: usize, come: f64) -> f64 {
    let now = list.now[i];
    list.was.get(i).map_or(now, |was| was + (now - was) * come)
}

/// A list as one turn of a wave, `at` of the way round, in straight lines from item to item and
/// from the last to the first. `None` for an empty one.
fn turn(list: &[f64], at: f64) -> Option<f64> {
    let first = list.first()?;
    let place = at * list.len() as f64;
    let i = (place as usize).min(list.len() - 1);
    let (a, b) = (list[i], list.get(i + 1).unwrap_or(first));
    Some((a + (b - a) * (place - i as f64)).clamp(-1.0, 1.0))
}

/// How much a step of 2 down at the start of a turn is bent, `at` from it, going `go` a sample.
fn bend(at: f64, go: f64) -> f64 {
    if at < go {
        let x = at / go;
        x + x - x * x - 1.0
    } else if at > 1.0 - go {
        let x = (at - 1.0) / go;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

/// The same for a corner, where a line going down turns to go up: what [`bend`] adds up to.
fn round(at: f64, go: f64) -> f64 {
    if at < go {
        let x = 1.0 - at / go;
        x * x * x / 3.0
    } else if at > 1.0 - go {
        let x = 1.0 + (at - 1.0) / go;
        x * x * x / 3.0
    } else {
        0.0
    }
}

impl Shape {
    /// The wave `at` of the way through its turn, going `go` of one a sample. Each goes up through
    /// 0 as the turn begins, so a change of waveform is a change of tone and not of place.
    fn at(&self, at: f64, go: f64) -> f64 {
        let half = |at: f64| if at >= 0.5 { at - 0.5 } else { at + 0.5 };
        match self {
            Self::Sine => wave::sin(at),
            Self::Saw => {
                let at = half(at);
                2.0 * at - 1.0 - bend(at, go)
            }
            Self::Square => {
                let bare = if at < 0.5 { 1.0 } else { -1.0 };
                bare + bend(at, go) - bend(half(at), go)
            }
            Self::Triangle => {
                let at = if at >= 0.25 { at - 0.25 } else { at + 0.75 };
                let bare = 2.0 * (2.0 * at - 1.0).abs() - 1.0;
                bare + 4.0 * go * (round(half(at), go) - round(at, go))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::VOICES;
    use crate::nodes::sound::bench::{Bench, level, peak, power_at};

    fn tone(waveform: &str, pitch: f64) -> Vec<f32> {
        let mut bench = Bench::new("tone");
        bench.option("waveform", waveform);
        bench.set("pitch", pitch);
        bench.set("level", 1.0);
        bench.play(1.0)
    }

    /// Every waveform goes round as often as Pitch says, to a hundredth of a Hz, about 0.
    #[test]
    fn it_is_in_tune() {
        for waveform in ["sine", "triangle", "saw", "square"] {
            for pitch in [55.0, 440.0, 3333.3] {
                let sound = tone(waveform, pitch);
                let up: Vec<f64> = (1..sound.len())
                    .filter(|i| sound[i - 1] < 0.0 && sound[*i] >= 0.0)
                    .map(|i| {
                        let (a, b) = (f64::from(sound[i - 1]), f64::from(sound[i]));
                        i as f64 - b / (b - a)
                    })
                    .collect();
                let (first, last) = (up[0], up[up.len() - 1]);
                let got = (up.len() - 1) as f64 * 48_000.0 / (last - first);
                assert!((got - pitch).abs() < 0.05, "{waveform} {pitch}: {got}");
                let mean = sound.iter().map(|v| f64::from(*v)).sum::<f64>() / sound.len() as f64;
                assert!(mean.abs() < 0.03, "{waveform} {pitch}: {mean}");
                assert!(peak(&sound) < 1.1, "{waveform} {pitch}: {}", peak(&sound));
            }
        }
    }

    /// What is in a high square wave that is no part of its note is far under it, where the bare one
    /// is full of it.
    #[test]
    fn its_corners_are_smooth() {
        // 25 harmonics past the half of the rate, folded back between the real ones.
        let stray = |sound: &[f32], pitch: f64| {
            let folded = (3..40).filter(|n| n % 2 == 1).map(|n| {
                let f = pitch * f64::from(n);
                let f = f - (f / 48_000.0).round() * 48_000.0;
                (f64::from(n) * pitch > 24_000.0).then(|| power_at(sound, f.abs()))
            });
            10.0 * (folded.flatten().sum::<f64>() / power_at(sound, pitch)).log10()
        };
        let pitch = 2637.0;
        let bare: Vec<f32> = (0..48_000)
            .map(|i| {
                if (f64::from(i) * pitch / 48_000.0).fract() < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            })
            .collect();
        let smooth = stray(&tone("square", pitch), pitch);
        assert!(
            smooth < stray(&bare, pitch) - 12.0,
            "{smooth} {}",
            stray(&bare, pitch)
        );
        assert!(smooth < -25.0, "{smooth}");
    }

    /// Each item of a list is a voice at its pitch, all of them about as loud as one, and past the
    /// cap there are no more.
    #[test]
    fn a_list_is_a_chord() {
        let chord = |pitches: &[f64]| {
            let mut bench = Bench::new("tone");
            bench.set("level", 0.5);
            bench.list("pitch", pitches);
            bench.play(1.0)
        };
        let one = level(&chord(&[220.0]));
        let three = chord(&[220.0, 277.18, 329.63]);
        for pitch in [220.0, 277.18, 329.63] {
            assert!(power_at(&three, pitch) > 100.0 * power_at(&three, pitch * 1.08));
        }
        assert!(
            (level(&three) / one - 1.0).abs() < 0.1,
            "{}",
            level(&three) / one
        );
        let many: Vec<f64> = (0..100).map(|i| 100.0 + 37.0 * f64::from(i)).collect();
        let cloud = chord(&many);
        assert!((level(&cloud) / one - 1.0).abs() < 0.2);
        assert!(power_at(&cloud, many[VOICES - 1]) > 100.0 * power_at(&cloud, many[VOICES]));
        assert_eq!(peak(&chord(&[])), 0.0, "a chord of nothing");
    }

    /// A list at Wave is what is heard, and an empty one is not.
    #[test]
    fn a_list_is_a_wave() {
        let mut bench = Bench::new("tone");
        bench.set("pitch", 100.0);
        bench.set("level", 1.0);
        bench.list("wave", &[0.0, 1.0, 0.0, -1.0, 9.0, 0.0, 0.0, 0.0]);
        let sound = bench.play(0.1);
        // A turn is 480 samples and an item 60. What is past 1 is held to it.
        assert!((sound[4800 - 480 + 60] - 1.0).abs() < 0.03);
        assert!((sound[4800 - 480 + 180] + 1.0).abs() < 0.03);
        assert!(peak(&sound) <= 1.0);
        bench.list("wave", &[]);
        assert!(power_at(&bench.play(0.5), 100.0) > 0.0);
    }

    /// Bessel's function of the first kind, as the integral it is.
    fn bessel(n: u32, x: f64) -> f64 {
        let slices = 2000;
        let at = |i: u32| (f64::from(i) + 0.5) * std::f64::consts::PI / f64::from(slices);
        let each = (0..slices).map(|i| (f64::from(n) * at(i) - x * at(i).sin()).cos());
        each.sum::<f64>() / f64::from(slices)
    }

    /// How loud a sine at `hz` is in a sound, 1 for one that is full.
    fn loud(sound: &[f32], hz: f64) -> f64 {
        power_at(sound, hz).sqrt() * 4.0
    }

    /// One Tone at another's Phase, both sines: a line at the pitch and on either side of it, as loud
    /// as Chowning says they are, and nothing between them however deep it goes.
    #[test]
    fn a_tone_at_phase_gives_the_bands_it_should() {
        for turns in [0.05, 0.2, 0.5, 1.0] {
            let mut bench = Bench::new("tone");
            bench.set("pitch", 3000.0);
            bench.set("level", 1.0);
            let by = bench.add("tone");
            bench.set_of(by, "pitch", 200.0);
            bench.set_of(by, "level", turns);
            bench.cable(by, "sound", bench.under, "phase");
            let sound = bench.play(1.0);
            let index = turns * std::f64::consts::TAU;
            for n in 0..12 {
                let is = bessel(n, index).abs();
                for hz in [3000.0 + 200.0 * f64::from(n), 3000.0 - 200.0 * f64::from(n)] {
                    let got = loud(&sound, hz);
                    assert!((got - is).abs() < 1e-3, "{turns} {n}: {got} for {is}");
                }
                let between = loud(&sound, 3100.0 + 200.0 * f64::from(n));
                assert!(between < 1e-4, "{turns}: {between} between");
            }
        }
    }

    /// Its own output a sample ago at its Phase: a sine that leans over toward a saw, in tune. A line
    /// n times the pitch is 2 J(n, nb) / nb.
    #[test]
    fn a_tone_fed_back_to_its_phase_stays_in_tune() {
        for index in [0.3, 0.6, 0.9] {
            let mut bench = Bench::new("tone");
            bench.set("pitch", 100.0);
            bench.set("level", 1.0);
            let (last, less) = (bench.add("lastframe"), bench.add("multiply"));
            bench.set_of(less, "b", index / std::f64::consts::TAU);
            bench.cable(bench.under, "sound", last, "input");
            bench.cable(last, "output", less, "a");
            bench.cable(less, "output", bench.under, "phase");
            let sound = bench.play(1.0);
            for n in 1..8 {
                let x = f64::from(n);
                let is = 2.0 * bessel(n, x * index).abs() / (x * index);
                let got = loud(&sound, 100.0 * x);
                assert!((got - is).abs() < 0.01, "{index} {n}: {got} for {is}");
                assert!(loud(&sound, 100.0 * x + 50.0) < 1e-3);
            }
        }
    }

    /// A corner goes by as quickly as Pitch and Phase together carry it, and is smoothed by that: what is
    /// off the lines of a saw stays as far under it as with nothing at Phase.
    #[test]
    fn a_corner_that_phase_moves_is_smoothed_too() {
        let stray = |turns: f64| {
            let mut bench = Bench::new("tone");
            bench.option("waveform", "saw");
            bench.set("pitch", 531.0);
            bench.set("level", 1.0);
            let by = bench.add("tone");
            bench.set_of(by, "pitch", 531.0);
            bench.set_of(by, "level", turns);
            bench.cable(by, "sound", bench.under, "phase");
            let sound = bench.play(1.0);
            let on = (1..46).map(|n| loud(&sound, 531.0 * f64::from(n)).powi(2) / 2.0);
            let all = level(&sound).powi(2);
            10.0 * ((all - on.sum::<f64>()) / all).log10()
        };
        let still = stray(0.0);
        assert!(still < -25.0, "{still}");
        assert!(stray(0.3) < still + 6.0, "{} {still}", stray(0.3));
    }
}
