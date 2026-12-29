// SPDX-License-Identifier: AGPL-3.0-or-later

//! Sound File: a sound from the project, played by an action.
//!
//! The Video node of sound: one file, and a hand or a sequencer that says when. All of it is held in
//! memory ([`Samples`]), so a hit lands on its sample. Pitch is how fast it is read, so twice is an
//! octave up and half as long, as tape is.
//!
//! A Play that comes while it plays starts it again, over two milliseconds of what it was playing.

use super::{OUTPUT, Role, knob};
use crate::audio::engine::{In, Io, PUT, Unit, unit};
use crate::audio::samples::Samples;
use crate::graph::NodeId;
use crate::graph::PortType::Action;
use crate::nodes::action::Edge;
use crate::nodes::{
    Accepts, Category, Control, CpuDef, CpuNode, InputDef, NodeDef, OptionDef, OptionKind,
    TickContext,
};
use std::path::PathBuf;

pub static DEF: NodeDef = NodeDef {
    slug: "soundfile",
    category: Category::Sound,
    icon: "💿",
    label: "Sound File",
    tooltip: "Plays a sound from the project each time Play fires. Pitch is how fast: 2 is an \
              octave up. One Shot plays all of it; Loop goes round for as long as Play is held.",
    inputs: &[
        InputDef {
            key: "play",
            label: "Play",
            ty: Action,
            control: Control::Press,
        },
        knob(
            "pitch",
            "Pitch",
            Control::num_log(1.0, 0.25, 4.0, 0.001, "x"),
        ),
        knob("level", "Level", Control::num(0.5, 0.0, 1.0, 0.01, "")),
    ],
    options: &[
        OptionDef {
            key: "file",
            label: "File",
            default: "",
            choices: &[],
            kind: OptionKind::Asset,
            accepts: Accepts::AUDIO,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "mode",
            label: "Mode",
            default: "once",
            choices: &[("once", "One Shot"), ("loop", "Loop")],
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
    ],
    outputs: &[OUTPUT],
    cpu: Some(CpuDef {
        create: || Box::new(File::default()),
        integrates: false,
        live: false,
    }),
    sound: Some(Role::Makes(|s| {
        unit(SoundFile {
            play: s.input("play"),
            pitch: s.input("pitch"),
            level: s.input("level"),
            goes_round: s.option("mode") == "loop",
            samples: s.samples("file"),
        })
    })),
    ..NodeDef::EMPTY
};

struct SoundFile {
    play: In,
    pitch: In,
    level: In,
    goes_round: bool,
    samples: Option<Samples>,
}

#[derive(Clone, Default)]
struct State {
    /// Where in the file it is, in samples of it, while it plays.
    at: Option<f64>,
    /// Where the one before it was, and how many samples are left of its fade.
    was: Option<(f64, usize)>,
}

impl Unit for SoundFile {
    type State = State;

    fn start(&self) -> State {
        State::default()
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        match io.edge(self.play) {
            Some(Edge::Down) => {
                s.was = s.at.map(|at| (at, PUT));
                s.at = Some(0.0);
            }
            Some(Edge::Up) if self.goes_round => {
                s.was = s.at.take().map(|at| (at, PUT));
            }
            _ => {}
        }
        // One that is still being read is not played from its middle once it lands.
        let landed = self.samples.as_ref().and_then(Samples::landed);
        let Some(Ok(sound)) = landed.filter(|s| s.is_ok_and(|s| !s.is_empty())) else {
            return 0.0;
        };
        let go = io.get(self.pitch).clamp(0.0, 16.0);
        let len = sound.len() as f64;
        let mut out = 0.0;
        if let Some(at) = s.at {
            out += self.read(sound, at);
            let next = at + go;
            s.at = if next < len {
                Some(next)
            } else {
                self.goes_round.then(|| next % len)
            };
        }
        if let Some((at, left)) = s.was {
            out += self.read(sound, at) * left as f64 / PUT as f64;
            let next = (at + go, left - 1);
            s.was = (next.0 < len && next.1 > 0).then_some(next);
        }
        out * io.get(self.level)
    }
}

impl SoundFile {
    /// The file `at` samples in: a curve through the two on each side of it, which keeps what is
    /// bright in it where a straight line would not.
    fn read(&self, sound: &[f32], at: f64) -> f64 {
        let (i, t) = (at as usize, at.fract());
        let one = |k: isize| {
            let i = i as isize + k;
            let i = if self.goes_round {
                i.rem_euclid(sound.len() as isize)
            } else {
                i
            };
            let there = usize::try_from(i).ok().and_then(|i| sound.get(i));
            f64::from(there.copied().unwrap_or(0.0))
        };
        let (a, b) = (one(0), one(1));
        if t == 0.0 {
            return a;
        }
        let (before, after) = (one(-1), one(2));
        let (rise_a, rise_b) = ((b - before) * 0.5, (after - a) * 0.5);
        let (square, cube) = (t * t, t * t * t);
        a * (2.0 * cube - 3.0 * square + 1.0)
            + rise_a * (cube - 2.0 * square + t)
            + b * (3.0 * square - 2.0 * cube)
            + rise_b * (cube - square)
    }
}

/// The half that knows of the file: whether it is there yet, and why not.
#[derive(Default)]
struct File {
    wanted: Option<PathBuf>,
    samples: Option<Samples>,
}

impl CpuNode for File {
    fn reset(&mut self) {}

    fn reset_in_place(&self) -> bool {
        true
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let file = ctx.path(id, "file");
        if self.wanted != file {
            self.samples = ctx.samples(id, "file");
            self.wanted = file;
        }
    }

    fn error(&self) -> Option<String> {
        let landed = self.samples.as_ref()?.landed()?;
        landed.err().map(str::to_string)
    }

    fn status(&self) -> Option<String> {
        self.waiting().then(|| "reading".to_string())
    }

    fn waiting(&self) -> bool {
        self.samples.as_ref().is_some_and(|s| s.landed().is_none())
    }

    fn preparing(&self) -> bool {
        self.waiting()
    }
}

#[cfg(test)]
mod tests {
    use crate::audio::samples::Samples;
    use crate::nodes::action::Edge;
    use crate::nodes::sound::bench::{Bench, power_at};

    /// A second of 440 Hz at half of full.
    fn note() -> Vec<f32> {
        (0..48_000)
            .map(|i| (std::f32::consts::TAU * 440.0 * i as f32 / 48_000.0).sin() * 0.5)
            .collect()
    }

    fn played(set: impl Fn(&mut Bench)) -> Vec<f32> {
        let mut bench = Bench::new("soundfile");
        bench.set("level", 1.0);
        bench.file(Samples::of(note()));
        set(&mut bench);
        bench.play(1.5)
    }

    /// It starts on its sample, is the file to the sample at a Pitch of 1, and is an octave up and
    /// half as long at 2.
    #[test]
    fn a_hit_lands_on_its_sample() {
        let sound = played(|bench| bench.press("play", 100, Edge::Down));
        assert!(sound[..100].iter().all(|v| *v == 0.0));
        assert_eq!(sound[100..48_100], note());
        assert!(sound[48_100..].iter().all(|v| *v == 0.0));
        let up = played(|bench| {
            bench.press("play", 100, Edge::Down);
            bench.set("pitch", 2.0);
        });
        assert!(power_at(&up[1000..20_000], 880.0) > 1e4 * power_at(&up[1000..20_000], 440.0));
        assert!(up[24_200..].iter().all(|v| *v == 0.0));
    }

    /// Again while it plays does not click, and a loop goes round while it is held and no longer.
    #[test]
    fn it_starts_again_and_goes_round() {
        let again = played(|bench| {
            bench.press("play", 100, Edge::Down);
            bench.press("play", 9_127, Edge::Down);
        });
        let leap = again.windows(2).map(|w| (w[1] - w[0]).abs());
        assert!(leap.fold(0.0, f32::max) < 0.08);
        let round = played(|bench| {
            bench.option("mode", "loop");
            bench.press("play", 0, Edge::Down);
            bench.press("play", 60_000, Edge::Up);
        });
        assert!(round[50_000..60_000].iter().any(|v| *v > 0.4));
        assert!(round[60_200..].iter().all(|v| *v == 0.0));
    }
}
