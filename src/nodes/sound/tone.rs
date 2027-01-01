// SPDX-License-Identifier: AGPL-3.0-or-later

//! Tone: a sound with a pitch.
//!
//! **Its corners are smoothed.** A square wave worked out a sample at a time has corners between two
//! samples, and rounding them to one is heard as a harsh ring that is no part of the note. Each
//! corner is bent over the sample either side of it (PolyBLEP), and a Triangle's the same way.
//!
//! **A list at Pitch is a chord**, as one is at any input of a sound: a sound an item, up to
//! [`VOICES`](crate::audio::engine::VOICES), all in the one cable that leaves it. None starts at the
//! same place in its turn as another, so a chord does not begin with a thump.
//!
//! **A list at Wave is the sound itself**, one turn of it from end to end, −1 to 1. Any list there
//! is can be heard: one that was drawn, or another sound's Waveform.
//!
//! **A sound at Phase moves the place in the turn**, 1 being a whole one, and leaves the pitch alone:
//! what a Yamaha DX7 does and calls FM (John Chowning, *The Synthesis of Complex Audio Spectra by
//! Means of Frequency Modulation*, 1973). At Pitch the same sound gives the same bands beside the
//! note, but there the depth is in Hz, so it has to grow with the pitch for the tone to stay, and
//! what is not even about 0 puts the note out of tune: its own output fed back above all.

use super::{OUTPUT, Role, input, moved};
use crate::audio::engine::{In, Io, SECOND, Unit, unit, wave};
use crate::graph::PortType::ListNumber;
use crate::nodes::{Category, Control, Family, InputDef, NodeDef, OptionDef, OptionKind};

pub static DEF: NodeDef = NodeDef {
    slug: "tone",
    category: Category::Sound,
    family: Some(Family::Parts),
    icon: "🎺",
    label: "Tone",
    tooltip: "A steady note. Pitch is in Hz, and a list at Pitch is a chord: up to 16 sounds in \
              one cable, each with its own Envelope and Filter after it. A \
              list at Wave is one turn of the sound itself, from -1 to 1, in place of the \
              Waveform. Cable another Tone into Phase for FM: the louder that one is, the brighter \
              this one, and in tune at any depth.",
    inputs: &[
        moved(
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
        moved("level", "Level", Control::num(0.3, 0.0, 1.0, 0.01, "")),
    ],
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
        })
    })),
    ..NodeDef::EMPTY
};

/// One turn of a wave with its corners smoothed.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Shape {
    Sine,
    Triangle,
    Saw,
    Square,
    /// Up for this much of a turn, and about 0 whatever that is.
    Pulse(f64),
    /// Half a Triangle and half a Saw.
    Shark,
}

struct Tone {
    pitch: In,
    wave: In,
    phase: In,
    level: In,
    shape: Shape,
}

#[derive(Clone)]
struct State {
    /// Where it is in its turn, 0 to 1.
    at: f64,
    /// What was on Phase a sample ago. `None` before the first sample.
    phase: Option<f64>,
}

impl Unit for Tone {
    type State = State;

    fn start(&self) -> State {
        self.start_voice(0)
    }

    // The golden ratio's steps, which never come near one another: a chord whose voices all began
    // at one place would begin with a thump.
    fn start_voice(&self, voice: usize) -> State {
        State {
            at: (voice as f64 * 0.618_033_988_75).fract(),
            phase: None,
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        let go = (io.get(self.pitch) / SECOND).clamp(-0.5, 0.5);
        let table = io.list(self.wave).filter(|list| !list.now.is_empty());
        let phase = io.get(self.phase);
        // How far that alone has carried it since the last sample.
        let carried = s.phase.map_or(0.0, |was| phase - was);
        s.phase = Some(phase);
        let place = s.at + phase;
        let place = place - place.floor();
        let sound = match table {
            Some(list) => {
                let now = turn(&list.now, place).unwrap_or(0.0);
                turn(&list.was, place).map_or(now, |was| was + (now - was) * list.come(io))
            }
            None => self.shape.at(place, (go + carried).abs().min(0.5)),
        };
        let next = s.at + go;
        s.at = next - next.floor();
        sound * io.get(self.level)
    }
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
pub(super) fn bend(at: f64, go: f64) -> f64 {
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
    #[inline]
    pub(super) fn at(self, at: f64, go: f64) -> f64 {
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
            Self::Pulse(wide) => {
                let bare = if at < wide { 1.0 } else { -1.0 };
                let falls = if at >= wide {
                    at - wide
                } else {
                    at + 1.0 - wide
                };
                bare + bend(at, go) - bend(falls, go) + 1.0 - 2.0 * wide
            }
            Self::Shark => f64::midpoint(Self::Triangle.at(at, go), Self::Saw.at(at, go)),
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
    use crate::audio::engine::VOICES;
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

    /// Each item of a list is a voice at its pitch, each as loud as one alone, and past the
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
        // Sounds that have nothing to do with each other add up by their power.
        let louder = level(&three) / one;
        assert!((louder / 3.0_f64.sqrt() - 1.0).abs() < 0.1, "{louder}");
        let many: Vec<f64> = (0..100).map(|i| 100.0 + 37.0 * f64::from(i)).collect();
        let cloud = chord(&many);
        assert!((level(&cloud) / one / (VOICES as f64).sqrt() - 1.0).abs() < 0.2);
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
