// SPDX-License-Identifier: AGPL-3.0-or-later

//! Auto Wah: a filter that opens as far as the sound is loud.
//!
//! It listens to how hard each note is struck and sweeps itself, so the playing is the pedal. A wah for
//! the foot is a Filter on Band Pass with a MIDI pedal, a hand or an Oscillator at its Cutoff, and is not here.

use super::filter::Tuned;
use super::{OUTPUT, Role, input, knob, moved};
use crate::audio::engine::{In, Io, Unit, unit, wave};
use crate::nodes::{Category, Control, Family, NodeDef, OptionDef, OptionKind};

pub static DEF: NodeDef = NodeDef {
    slug: "autowah",
    category: Category::Sound,
    family: Some(Family::Effects),
    icon: "👶",
    label: "Auto Wah",
    tooltip: "A filter that opens as far as the sound is loud, so each note says wah. Cutoff is \
              where it waits, and Range how many octaves it goes from there: under 0 it goes \
              down. Turn Sensitivity up until your loudest notes go all the way. Release is how \
              soon it falls back. Several notes come out as one sound.",
    inputs: &[
        input("input", "Sound In"),
        knob(
            "sensitivity",
            "Sensitivity",
            Control::num_log(3.0, 0.1, 30.0, 0.01, ""),
        ),
        moved(
            "cutoff",
            "Cutoff",
            Control::num_log(300.0, 50.0, 5000.0, 0.1, "Hz"),
        ),
        knob("range", "Range", Control::num(2.5, -5.0, 5.0, 0.01, "oct")),
        knob(
            "resonance",
            "Resonance",
            Control::num_log(4.0, 0.5, 20.0, 0.01, ""),
        ),
        knob(
            "attack",
            "Attack",
            Control::num_log(0.01, 0.001, 0.5, 0.001, "s"),
        ),
        knob(
            "release",
            "Release",
            Control::num_log(0.15, 0.01, 2.0, 0.001, "s"),
        ),
        knob("mix", "Mix", Control::num(1.0, 0.0, 1.0, 0.01, "")),
    ],
    options: &[OptionDef {
        key: "mode",
        label: "Mode",
        default: "bandpass",
        choices: &[("bandpass", "Band Pass"), ("lowpass", "Low Pass")],
        kind: OptionKind::Runtime,
        ..OptionDef::EMPTY
    }],
    outputs: &[OUTPUT],
    sound: Some(Role::Adds(|s| {
        unit(AutoWah {
            input: s.input("input"),
            sensitivity: s.input("sensitivity"),
            cutoff: s.input("cutoff"),
            range: s.input("range"),
            resonance: s.input("resonance"),
            attack: s.input("attack"),
            release: s.input("release"),
            mix: s.input("mix"),
            is_low: s.option("mode") == "lowpass",
        })
    })),
    ..NodeDef::EMPTY
};

struct AutoWah {
    input: In,
    sensitivity: In,
    cutoff: In,
    range: In,
    resonance: In,
    attack: In,
    release: In,
    mix: In,
    is_low: bool,
}

/// A time, and how much of the way a sample goes in it.
#[derive(Clone, Copy)]
struct Pace(f64, f64);

impl Pace {
    fn of(&mut self, time: f64) -> f64 {
        if time.to_bits() != self.0.to_bits() {
            *self = Self(time, wave::toward(time));
        }
        self.1
    }
}

#[derive(Clone)]
struct State {
    /// How loud the loudest of it was, falling at Release, and that again, rising at Attack.
    top: f64,
    loud: f64,
    attack: Pace,
    release: Pace,
    z: [f64; 2],
}

impl Unit for AutoWah {
    type State = State;

    fn start(&self) -> State {
        State {
            top: 0.0,
            loud: 0.0,
            attack: Pace(f64::NAN, 0.0),
            release: Pace(f64::NAN, 0.0),
            z: [0.0; 2],
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        let x = io.get(self.input);
        // The top falls slowly from wave to wave, so the filter does not follow the wave itself.
        let release = s.release.of(io.get(self.release).max(0.01));
        s.top = (s.top * (1.0 - release)).max(x.abs());
        if s.top < 1e-12 {
            s.top = 0.0;
        }
        let pace = s.attack.of(io.get(self.attack).max(0.001));
        s.loud += (s.top - s.loud)
            * if s.top > s.loud {
                pace
            } else {
                pace.max(release)
            };
        let open = (s.loud * io.get(self.sensitivity).max(0.0)).min(1.0);
        let at = io.get(self.cutoff).max(20.0) * wave::exp2(open * io.get(self.range));
        let resonance = io.get(self.resonance).clamp(0.5, 20.0);
        let (low, band) = Tuned::new(at.min(18_000.0), resonance).step(&mut s.z, x);
        // A Low Pass is as loud at its Cutoff as Resonance says, which is taken half off.
        let wet = if self.is_low {
            low / resonance.max(1.0).sqrt()
        } else {
            // And a band has little of a sound in it, the less the narrower, which is made up for.
            band * 2.0 * resonance.max(1.0).sqrt()
        };
        let mix = io.get(self.mix).clamp(0.0, 1.0);
        x * (1.0 - mix) + wet * mix
    }
}

#[cfg(test)]
mod tests {
    use crate::nodes::action::Edge;
    use crate::nodes::sound::bench::{Bench, peak, power_at};

    /// Where the loudest of a hiss of a steady loudness is, in Hz, by the filter it went through.
    fn opens(loud: f64, range: f64) -> f64 {
        let mut bench = Bench::new("autowah");
        bench.set("range", range);
        bench.set("sensitivity", 1.0);
        bench.set("resonance", 10.0);
        // A quiet hiss to hear the filter by, and a low tone that it does not let through to open it.
        let (hiss, tone, both) = (bench.add("hiss"), bench.add("tone"), bench.add("add"));
        bench.set_of(hiss, "level", 0.001);
        bench.set_of(tone, "pitch", 20.0);
        bench.set_of(tone, "level", loud);
        bench.set("release", 1.0);
        bench.cable(hiss, "sound", both, "a");
        bench.cable(tone, "sound", both, "b");
        bench.cable(both, "output", bench.under, "input");
        let sound = bench.play(9.0);
        let heard = |hz: f64| {
            let pieces = sound[48_000..].as_chunks::<4800>().0.iter();
            pieces.map(|p| power_at(p, hz)).sum::<f64>()
        };
        // An eighth of an octave at a time from 150 Hz.
        let steps = (0..48).map(|i| 150.0 * 2f64.powf(f64::from(i) / 8.0));
        steps
            .max_by(|a, b| heard(*a).total_cmp(&heard(*b)))
            .unwrap()
    }

    /// It waits at Cutoff, and goes Range octaves from there at its loudest, no farther, either way.
    #[test]
    fn it_opens_as_far_as_the_sound_is_loud() {
        for (loud, range, want) in [
            (0.0, 2.0, 300.0),
            (0.5, 2.0, 600.0),
            (1.0, 2.0, 1200.0),
            (2.0, 2.0, 1200.0),
            (1.0, -1.0, 150.0),
        ] {
            let off = (opens(loud, range) / want).log2();
            assert!(off.abs() < 0.3, "{loud} {range}: {off} octaves from {want}");
        }
    }

    /// Struck as hard as can be, over and over, at the most of everything.
    #[test]
    fn it_holds_whatever_is_done_to_it() {
        for mode in ["bandpass", "lowpass"] {
            let mut bench = Bench::new("autowah");
            bench.option("mode", mode);
            for (key, to) in [
                ("sensitivity", 30.0),
                ("range", 5.0),
                ("resonance", 20.0),
                ("attack", 0.001),
                ("release", 0.01),
            ] {
                bench.set(key, to);
            }
            let (saw, gate, both) = (
                bench.add("tone"),
                bench.add("envelope"),
                bench.add("multiply"),
            );
            bench.option_of(saw, "waveform", "saw");
            bench.set_of(saw, "level", 1.0);
            for i in 0..20 {
                bench.press_of(gate, "gate", i * 9600, Edge::Down);
                bench.press_of(gate, "gate", i * 9600 + 4800, Edge::Up);
            }
            bench.cable(saw, "sound", both, "a");
            bench.cable(gate, "sound", both, "b");
            bench.cable(both, "output", bench.under, "input");
            let most = peak(&bench.play(4.0));
            assert!(most < 16.0, "{mode}: {most}");
        }
    }
}
