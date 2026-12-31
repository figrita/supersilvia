// SPDX-License-Identifier: AGPL-3.0-or-later

//! Sound File: a sound from the project, played by an action.
//!
//! The Video node of sound: one file, and a hand or a sequencer that says when. All of it is held in
//! memory ([`Samples`]), so a hit lands on its sample. Start and End are the part of it that plays,
//! and are the two handles on its wave.
//!
//! **Speed is tape**: twice as fast is an octave up, and under 0 is backwards. It is read again at
//! every sample, so a sound on it scratches and bends as a hand on a tape does, exactly.
//!
//! **Keep Pitch and Pitch are grains.** The sound is laid down in pieces as they were recorded, 25 ms
//! apart, each taken from where it goes on best from the last ([`stretch`]), which is how a clip of a
//! timeline keeps its pitch. A clip works out where they come from ahead, since its speed does not
//! move. Here a cable may move it at any sample, so each piece is found as it is due. **Where the
//! playing is moves at every sample, and a new piece is taken from there every 25 ms.** So a change
//! of Speed under Keep Pitch is heard within one piece, and one quicker than that is evened out.
//! What Pitch does to a piece is at every sample. With neither there are no pieces, and the file is
//! what it was to the sample.
//!
//! **Nothing in it clicks.** Whatever stops while it is heard fades over two milliseconds: the last
//! hit under a new one, one that is let go or stopped, and an End that is not the file's own. A loop goes
//! round on its sample, with what comes after its End faded into its Start; at the end of the file
//! nothing comes after, and the step between the two is let out over the same time.

use super::read::{self, Fade};
use super::{OUTPUT, Role, knob, moved};
use crate::audio::engine::{In, Io, PUT, SECOND, Told, Unit, unit, wave};
use crate::audio::samples::{CUT, Samples};
use crate::audio::stretch::{self, AROUND, GIVES, HOP};
use crate::graph::NodeId;
use crate::graph::PortType::{Action, UniformNumber};
use crate::nodes::action::Edge;
use crate::nodes::cpu::Sample;
use crate::nodes::{
    Accepts, Category, Control, CpuDef, CpuNode, InputDef, NodeDef, OptionDef, OptionKind,
    OutputDef, OutputKind, Region, TickContext,
};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

/// The input that plays it.
pub const PLAY: &str = "play";
/// The two ends of what plays, which are the handles on its wave.
pub const START: &str = "start";
pub const END: &str = "end";

pub static DEF: NodeDef = NodeDef {
    slug: "soundfile",
    category: Category::Sound,
    icon: "💿",
    label: "Sound File",
    tooltip: "Plays a sound from the project each time Play fires, from Start to End. Click its wave \
              to hear it on the speakers, and again to stop. Speed is tape: 2 is an octave up, and under 0 is backwards. Pitch is in \
              semitones and leaves the speed as it is; Keep Pitch does the reverse. Offset is how \
              long after Play it starts, never before. One Shot plays to the end and Loop goes \
              round, each until Stop fires. Gate plays only while Play is held.",
    inputs: &[
        InputDef {
            key: PLAY,
            label: "Play",
            ty: Action,
            control: Control::Press,
        },
        InputDef {
            key: "stop",
            label: "Stop",
            ty: Action,
            control: Control::Press,
        },
        knob(START, "Start", Control::num(0.0, 0.0, 1.0, 0.001, "")),
        knob(END, "End", Control::num(1.0, 0.0, 1.0, 0.001, "")),
        moved("speed", "Speed", Control::num(1.0, -4.0, 4.0, 0.01, "x")),
        moved("pitch", "Pitch", Control::num(0.0, -24.0, 24.0, 1.0, "st")),
        knob("offset", "Offset", Control::num(0.0, 0.0, 2.0, 0.001, "s")),
        moved("level", "Level", Control::num(0.5, 0.0, 1.0, 0.01, "")),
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
            choices: &[("once", "One Shot"), ("gate", "Gate"), ("loop", "Loop")],
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "keep",
            label: "Keep Pitch",
            default: crate::nodes::OFF,
            choices: crate::nodes::CHECK_CHOICES,
            kind: OptionKind::Runtime,
            checkbox: true,
            ..OptionDef::EMPTY
        },
    ],
    outputs: &[
        OUTPUT,
        OutputDef {
            key: "position",
            label: "Position",
            ty: UniformNumber,
            kind: OutputKind::Uniform,
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "done",
            label: "Done",
            ty: Action,
            kind: OutputKind::Action,
            ..OutputDef::EMPTY
        },
    ],
    regions: &[Region::Sample],
    cpu: Some(CpuDef {
        create: || Box::new(File::default()),
        // Where it is comes from what was played before, as a Listen's numbers do.
        integrates: true,
        live: false,
    }),
    sound: Some(Role::Makes(|s| {
        unit(SoundFile {
            play: s.input(PLAY),
            stop: s.input("stop"),
            ends: [s.input(START), s.input(END)],
            speed: s.input("speed"),
            pitch: s.input("pitch"),
            offset: s.input("offset"),
            level: s.input("level"),
            goes_round: s.option("mode") == "loop",
            is_held: s.option("mode") == "gate",
            keeps: s.option("keep") == crate::nodes::ON,
            samples: s.samples("file"),
            apart: stretch::apart(u64::from(s.id().0)),
        })
    })),
    ..NodeDef::EMPTY
};

/// How long a node plays its file for once, where that lasts `long` seconds. `None` where it never
/// comes to its end.
pub fn lasts(node: &crate::graph::Node, long: f64) -> Option<f64> {
    let at = |key| f64::from(node.number(key));
    let speed = at("speed").abs();
    (speed > 0.0).then(|| long * (at(END) - at(START)).abs() / speed)
}

struct SoundFile {
    play: In,
    stop: In,
    ends: [In; 2],
    speed: In,
    pitch: In,
    offset: In,
    level: In,
    goes_round: bool,
    /// It ends when Play is let go.
    is_held: bool,
    keeps: bool,
    samples: Option<Samples>,
    /// How far into its first grain its first voice begins ([`stretch::apart`]).
    apart: usize,
}

/// How long a loop takes from its End into its Start, where half of it is no shorter: 5 ms.
const SEAM: usize = SECOND as usize / 200;

/// How long tape that stands still takes to go silent, and to be heard again: 30 ms.
const STILL: usize = SECOND as usize * 3 / 100;

/// The most of Play that waits for its Offset at once.
const WAITS: usize = 256;

/// What moves in a file at one sample.
struct Way<'a> {
    sound: &'a [f32],
    /// The first sample that plays, and the one after the last.
    from: i64,
    to: i64,
    /// How many samples of it the playing goes on by, and the reading. Tape is where they are one.
    go: f64,
    rate: f64,
    is_tape: bool,
    apart: usize,
}

impl Way<'_> {
    fn back(&self) -> bool {
        self.rate < 0.0
    }

    fn at(&self, i: i64) -> f32 {
        read::at(self.sound, i)
    }

    fn read(&self, at: f64) -> f64 {
        read::between(self.sound, at)
    }

    /// Where it starts.
    fn first(&self) -> f64 {
        (if self.back() { self.to - 1 } else { self.from }) as f64
    }

    /// How far past its last sample `at` is, where it is.
    fn past(&self, at: f64) -> Option<f64> {
        let past = if self.back() {
            (self.from - 1) as f64 - at
        } else {
            at - self.to as f64
        };
        (past >= 0.0).then_some(past)
    }

    /// How much of the file there is before the first sample that plays, and after the last.
    fn beside(&self) -> [i64; 2] {
        let beside = [self.from, self.sound.len() as i64 - self.to];
        if self.back() {
            [beside[1], beside[0]]
        } else {
            beside
        }
    }

    /// Whether it can be read for `n` samples more past its end.
    fn goes_on(&self, n: usize) -> bool {
        let reads = n as f64 * self.rate.abs().max(self.go.abs());
        self.beside()[1] as f64 > reads + 2.0
    }
}

/// One playing of the file.
#[derive(Clone, Copy)]
struct Voice {
    /// Where the playing is, in samples of the file.
    at: f64,
    /// It is laid down in grains.
    is_grains: bool,
    /// Where the grain that comes in is read, and the one that goes out.
    comes: f64,
    goes: f64,
    /// How far into the grain that comes in it is.
    into: usize,
    /// How much it is still under full.
    rises: Fade,
    /// The last two samples it read.
    gave: [f64; 2],
    /// How much its speed lets it be heard, once it has played a sample.
    moves: Option<f64>,
    /// How loud that and Level let it be, which one on its way out keeps.
    loud: f64,
}

impl Voice {
    fn at(at: f64) -> Self {
        Self {
            at,
            is_grains: false,
            comes: at,
            goes: at,
            into: 0,
            rises: Fade::default(),
            gave: [0.0; 2],
            moves: None,
            loud: 0.0,
        }
    }

    fn next(&mut self, way: &Way<'_>) -> f64 {
        if self.is_grains && self.into == HOP {
            self.into = 0;
            self.goes = self.comes;
            if !way.is_tape {
                self.comes = self.grain(way);
            } else if self.comes.to_bits() == self.at.to_bits() {
                self.is_grains = false;
            } else {
                self.comes = self.at;
            }
        }
        if !self.is_grains && !way.is_tape {
            (self.is_grains, self.into) = (true, way.apart);
            (self.comes, self.goes) = (self.at, self.at);
        }
        let gives = if self.is_grains {
            let share = wave::sin(self.into as f64 / HOP as f64 * 0.25);
            let share = share * share;
            let gives = way.read(self.comes) * share + way.read(self.goes) * (1.0 - share);
            self.comes += way.rate;
            self.goes += way.rate;
            self.into += 1;
            gives
        } else {
            way.read(self.at)
        };
        self.at += way.go;
        self.gave = [gives, self.gave[0]];
        gives * (1.0 - self.rises.next())
    }

    /// How much of it is heard at this `rate`. Tape that stands still is one sample held, which is no
    /// sound and pushes a speaker out, so it goes silent. It does so in [`STILL`], so a scratch that
    /// turns round goes through standing still without a notch.
    fn moves(&mut self, rate: f64) -> f64 {
        let to = (rate.abs() * 50.0).min(1.0);
        let most = 1.0 / STILL as f64;
        let moves = self
            .moves
            .map_or(to, |was| was + (to - was).clamp(-most, most));
        self.moves = Some(moves);
        moves
    }

    /// Where the next grain is taken from: near where the playing is, where the file is most like
    /// what the last grain goes on to. None is read past the end of what plays, so what is outside
    /// is not heard.
    fn grain(&self, way: &Way<'_>) -> f64 {
        // Backwards, the file is read as if it were turned round, and every place in it with it.
        let turn = if way.back() { -1.0 } else { 1.0 };
        let (at, comes) = (self.at * turn, self.comes * turn);
        let (from, to) = if way.back() {
            (1 - way.to, 1 - way.from)
        } else {
            (way.from, way.to)
        };
        let whole = 2.0 * HOP as f64;
        let left = ((to as f64 - at) / way.go.abs().max(1e-9)).clamp(0.0, whole);
        // With what it fades out over.
        let reads = (left + PUT as f64) * way.rate.abs();
        let latest = to - reads as i64 - 2 * GIVES;
        let low = (at.round() as i64 - GIVES).min(latest).max(from);
        let one = |i: i64| way.at(if way.back() { -i } else { i });
        let on = comes.floor();
        let piece: [f32; HOP] = std::array::from_fn(|i| one(on as i64 + i as i64));
        let around: [f32; AROUND] = std::array::from_fn(|i| one(low + i as i64));
        let found = low + stretch::likest(&piece, &around) as i64;
        (found as f64 + (comes - on)) * turn
    }
}

#[derive(Clone)]
struct State {
    voice: Option<Voice>,
    /// The ones before it, on their way out.
    were: [Option<(Voice, Fade)>; 3],
    /// Where a loop goes on from as it comes round with nothing after its end to fade.
    meets: Option<f64>,
    /// How far off that its Start was, on its way out.
    step: (f64, Fade),
    /// What came to Play and waits for its Offset, and for how many samples more.
    waits: VecDeque<(Edge, i64)>,
    told: Told,
    /// How far into its first grain it begins, which is another place for each voice, so that the
    /// voices of a chord do not all look for their next at one moment.
    apart: usize,
}

impl State {
    /// What plays goes on under what comes, for `over` samples.
    fn leave(&mut self, over: usize) {
        if let Some(voice) = self.voice.take() {
            let left = |were: &Option<(Voice, Fade)>| were.map_or(0, |(_, fade)| fade.left);
            let slot = self.were.iter_mut().min_by_key(|were| left(were));
            if let Some(slot) = slot {
                *slot = Some((voice, Fade::over(over)));
            }
        }
    }
}

/// How long the end of a loop and its beginning are heard together, in samples.
fn seam(way: &Way<'_>) -> usize {
    let round = (way.to - way.from) as f64 / way.go.abs().max(1e-3);
    SEAM.min((round * 0.5) as usize).max(1)
}

impl Unit for SoundFile {
    type State = State;

    fn start(&self) -> State {
        self.start_voice(0)
    }

    fn start_voice(&self, voice: usize) -> State {
        State {
            voice: None,
            were: [None; 3],
            meets: None,
            step: (0.0, Fade::default()),
            waits: VecDeque::with_capacity(WAITS),
            told: Told::default(),
            apart: (self.apart + stretch::apart(voice as u64)) % HOP,
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        s.told.ended = s.told.ended.map(|ago| ago + 1);
        // Ahead of a Play at the same sample, which starts it again.
        if io.edge(self.stop) == Some(Edge::Down) {
            s.waits.clear();
            s.leave(PUT);
            s.meets = None;
        }
        if let Some(edge) = io.edge(self.play)
            && s.waits.len() < WAITS
        {
            let after = io.get(self.offset).clamp(0.0, 60.0) * SECOND;
            let left = after as i64 - io.into(self.play);
            s.waits.push_back((edge, left));
        }
        // One that is still being read is not played, now or once it is there.
        let landed = self.samples.as_ref().and_then(Samples::landed);
        let Some(Ok(sound)) = landed.filter(|s| s.is_ok_and(|s| !s.is_empty())) else {
            s.waits.clear();
            return 0.0;
        };
        let way = self.way(sound, io, s.apart);
        for _ in 0..s.waits.len() {
            let Some((edge, left)) = s.waits.pop_front() else {
                break;
            };
            if left > 0 {
                s.waits.push_back((edge, left - 1));
            } else {
                self.play(s, edge, -left, &way);
            }
        }
        let mut out = 0.0;
        // Ahead of the one that plays, which leaves what ends at this sample to the next.
        for were in &mut s.were {
            if let Some((voice, fade)) = were {
                out += voice.next(&way) * voice.loud * fade.next();
                if fade.left == 0 {
                    *were = None;
                }
            }
        }
        if let Some(mut voice) = s.voice {
            let loud = voice.moves(way.rate) * io.get(self.level);
            voice.loud = loud;
            let gives = voice.next(&way);
            if let Some(meets) = s.meets.take() {
                s.step = (meets - gives, Fade::over(seam(&way)));
            }
            out += (gives + s.step.0 * s.step.1.next()) * loud;
            s.voice = Some(voice);
            if let Some(past) = way.past(voice.at) {
                self.end(s, voice, past, &way);
            }
        }
        let len = sound.len() as f64;
        s.told.place = s.voice.map(|v| (v.at / len).clamp(0.0, 1.0) as f32);
        s.told.part = [way.from, way.to].map(|at| (at as f64 / len) as f32);
        out
    }

    fn tells(&self, s: &State) -> Option<Told> {
        Some(s.told)
    }
}

impl SoundFile {
    fn way<'a>(&self, sound: &'a [f32], io: &Io<'_>, apart: usize) -> Way<'a> {
        let [from, to] = read::part(sound.len(), self.ends.map(|end| io.get(end)));
        let speed = io.get(self.speed).clamp(-16.0, 16.0);
        let pitch = io.get(self.pitch).clamp(-48.0, 48.0);
        let shift = if pitch == 0.0 {
            1.0
        } else {
            wave::exp2(pitch / 12.0)
        };
        let reads = match (self.keeps, speed < 0.0) {
            (false, _) => speed,
            (true, false) => 1.0,
            (true, true) => -1.0,
        };
        let rate = reads * shift;
        Way {
            sound,
            from,
            to,
            go: speed,
            rate,
            is_tape: rate.to_bits() == speed.to_bits(),
            apart,
        }
    }

    /// Play went down or came up, its Offset and `into` samples ago.
    fn play(&self, s: &mut State, edge: Edge, into: i64, way: &Way<'_>) {
        if edge == Edge::Up && !self.is_held {
            return;
        }
        s.leave(PUT);
        s.meets = None;
        if edge == Edge::Down {
            let mut gone = into as f64 * way.go.abs();
            let long = (way.to - way.from) as f64;
            if self.goes_round {
                gone %= long;
            } else if gone >= long {
                return;
            }
            let back = if way.back() { -gone } else { gone };
            // The beginning of the file is as it was recorded.
            let over = if way.beside()[0] > 0 || into > 0 {
                PUT
            } else {
                0
            };
            s.voice = Some(Voice {
                rises: Fade::over(over),
                ..Voice::at(way.first() + back)
            });
        }
    }

    /// `voice` is `past` the end of what plays.
    fn end(&self, s: &mut State, voice: Voice, past: f64, way: &Way<'_>) {
        s.told.ended = Some(0);
        if !self.goes_round {
            // The end of the file is as it was recorded, where that is what was playing.
            if voice.is_grains || way.goes_on(PUT) {
                s.leave(PUT);
            }
            s.voice = None;
            return;
        }
        let into = past % (way.to - way.from) as f64;
        let at = way.first() + if way.back() { -into } else { into };
        let seam = seam(way);
        let mut round = Voice::at(at);
        if way.goes_on(seam) {
            s.leave(seam);
            round.rises = Fade::over(seam);
        } else {
            // Where the last two samples were heading.
            let [a, b] = voice.gave;
            s.meets = Some((2.0 * a - b).clamp(-1.0, 1.0));
        }
        s.voice = Some(round);
    }
}

/// The half that knows of the file: whether it is there yet, and why not. And what a frame is told
/// of the sound: where it is, and when it came to its end.
#[derive(Default)]
struct File {
    wanted: Option<PathBuf>,
    samples: Option<Samples>,
    told: Option<Told>,
    /// Where it was last.
    position: f64,
    /// Done went down on the last tick, and comes up on this one.
    is_down: bool,
}

impl CpuNode for File {
    fn reset(&mut self) {
        (self.told, self.position, self.is_down) = (None, 0.0, false);
    }

    fn reset_in_place(&self) -> bool {
        true
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let file = ctx.path(id, "file");
        if self.wanted != file {
            self.samples = ctx.samples(id, "file");
            self.wanted = file;
        }
        self.told = ctx.told();
        if let Some(place) = self.told.and_then(|told| told.place) {
            self.position = f64::from(place);
        }
        ctx.publish(id, "position", self.position);
        if std::mem::take(&mut self.is_down) {
            ctx.fire(id, "done", Edge::Up);
        }
        if let Some(ago) = self.told.and_then(|told| told.ended) {
            let at = ctx.dt - (ago as f64 / SECOND) as f32;
            ctx.fire_at(id, "done", Edge::Down, at);
            self.is_down = true;
        }
    }

    fn error(&self) -> Option<String> {
        let landed = self.samples.as_ref()?.landed()?;
        landed.err().map(str::to_string)
    }

    fn status(&self) -> Option<String> {
        let samples = self.samples.as_ref()?;
        let is_cut = samples.is_cut().then_some(CUT);
        let status = if self.waiting() {
            Some("reading")
        } else {
            is_cut
        };
        status.map(str::to_owned)
    }

    fn waiting(&self) -> bool {
        self.samples.as_ref().is_some_and(|s| s.landed().is_none())
    }

    fn preparing(&self) -> bool {
        self.waiting()
    }

    fn playhead(&self) -> Option<f32> {
        self.told?.place
    }

    fn sample(&self) -> Option<Sample> {
        let samples = self.samples.as_ref()?;
        Some(Sample {
            wave: samples.landed().map(|landed| match landed {
                Err(why) => Err(why.to_string()),
                Ok(_) => Ok(samples.wave().map(Arc::clone).unwrap_or_default()),
            }),
            part: self.told.map(|told| told.part),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{SECOND, STILL, Voice};
    use crate::audio::samples::Samples;
    use crate::nodes::action::Edge;
    use crate::nodes::sound::bench::{Bench, power_at};

    /// `seconds` of a pitch at half of full.
    fn note(hz: f32, seconds: f32) -> Vec<f32> {
        (0..(48_000.0 * seconds) as usize)
            .map(|i| (std::f32::consts::TAU * hz * i as f32 / 48_000.0).sin() * 0.5)
            .collect()
    }

    /// What nothing repeats in: every sample of it is another.
    fn ramp(len: usize) -> Vec<f32> {
        (0..len).map(|i| i as f32 / len as f32 - 0.5).collect()
    }

    fn played(file: Vec<f32>, seconds: f64, set: impl Fn(&mut Bench)) -> Vec<f32> {
        let mut bench = Bench::new("soundfile");
        bench.set("level", 1.0);
        bench.file(Samples::of(file));
        set(&mut bench);
        bench.play(seconds)
    }

    fn leap(sound: &[f32]) -> f32 {
        let leaps = sound.windows(2).map(|w| (w[1] - w[0]).abs());
        leaps.fold(0.0, f32::max)
    }

    fn is_silent(sound: &[f32]) -> bool {
        sound.iter().all(|v| *v == 0.0)
    }

    /// It starts on its sample, is the file to the sample at a Speed of 1, and is an octave up and
    /// half as long at 2.
    /// A tape that turns round goes through standing still without a notch, and one that stands still
    /// falls silent.
    #[test]
    fn a_scratch_turns_round_smoothly() {
        let mut voice = Voice::at(0.0);
        let mut least = 1.0f64;
        for k in 0..4800 {
            least = least.min(voice.moves(1.0 - f64::from(k) / 2400.0));
        }
        assert!(least > 0.9, "{least}");
        let last = (0..2 * STILL).map(|_| voice.moves(0.0)).last();
        assert_eq!(last, Some(0.0));
    }

    #[test]
    fn a_hit_lands_on_its_sample() {
        let file = || note(440.0, 1.0);
        let sound = played(file(), 1.5, |b| b.press("play", 100, Edge::Down));
        assert!(is_silent(&sound[..100]));
        assert_eq!(sound[100..48_100], file());
        assert!(is_silent(&sound[48_100..]));
        let up = played(file(), 1.5, |b| {
            b.press("play", 100, Edge::Down);
            b.set("speed", 2.0);
        });
        assert!(power_at(&up[1000..20_000], 880.0) > 1e4 * power_at(&up[1000..20_000], 440.0));
        assert!(is_silent(&up[24_200..]));
    }

    /// Under 0 it is the file from its end, to the sample, and Start and End are the same part of it.
    #[test]
    fn it_plays_backwards() {
        let file = ramp(20_000);
        let mut turned = file.clone();
        turned.reverse();
        let back = |set: &dyn Fn(&mut Bench)| {
            played(file.clone(), 0.5, |b| {
                b.set("speed", -1.0);
                b.press("play", 0, Edge::Down);
                set(b);
            })
        };
        assert_eq!(back(&|_| ())[..20_000], turned);
        let part = back(&|b| {
            b.set("start", 0.25);
            b.set("end", 0.75);
        });
        assert_eq!(part[200..10_000], turned[5200..15_000]);
        assert!(is_silent(&part[10_200..]));
    }

    /// Only what is between Start and End is heard, whichever is first, and neither end clicks.
    #[test]
    fn it_plays_from_start_to_end() {
        let file = vec![0.5; 48_000];
        for (start, end) in [(0.25, 0.5), (0.5, 0.25)] {
            let sound = played(file.clone(), 1.0, |b| {
                b.set("start", start);
                b.set("end", end);
                b.press("play", 0, Edge::Down);
            });
            assert_eq!(sound[6000], 0.5);
            assert!(sound[11_999] > 0.49 && is_silent(&sound[12_100..]));
            assert!(leap(&sound) < 0.01, "{}", leap(&sound));
        }
    }

    /// Again while it plays does not click.
    #[test]
    fn it_starts_again() {
        let again = played(note(440.0, 1.0), 1.5, |b| {
            b.press("play", 100, Edge::Down);
            b.press("play", 9_127, Edge::Down);
        });
        assert!(leap(&again) < 0.08);
    }

    /// One Shot and Loop go on past the release and a Gate does not, a Loop goes round, and Stop
    /// ends each of them, with what waits for its Offset.
    #[test]
    fn it_plays_for_as_long_as_its_mode_says() {
        let mode = |mode: &str, up: i64| {
            played(note(440.0, 0.5), 1.5, |b| {
                b.option("mode", mode);
                b.press("play", 0, Edge::Down);
                b.press("play", up, Edge::Up);
            })
        };
        let heard = |s: &[f32]| s.iter().any(|v| *v > 0.4);
        assert!(heard(&mode("once", 5000)[20_000..24_000]));
        let gate = mode("gate", 5000);
        assert!(heard(&gate[..5000]) && is_silent(&gate[5100..]));
        assert!(
            is_silent(&mode("gate", 60_000)[24_100..]),
            "once and no more"
        );
        assert!(heard(&mode("loop", 5000)[60_000..]));
        for mode in ["once", "gate", "loop"] {
            let sound = played(note(440.0, 0.5), 1.0, |b| {
                b.option("mode", mode);
                b.press("play", 0, Edge::Down);
                b.press("stop", 9_000, Edge::Down);
                b.press("stop", 9_010, Edge::Up);
                b.press("stop", 30_000, Edge::Down);
                b.press("play", 30_000, Edge::Down);
            });
            assert!(heard(&sound[..9000]) && is_silent(&sound[9100..30_000]));
            assert!(leap(&sound[..30_000]) < 0.04);
            assert!(
                heard(&sound[30_000..]),
                "{mode}: a Play with it starts again"
            );
        }
        let held_back = played(note(440.0, 0.5), 1.0, |b| {
            b.set("offset", 0.2);
            b.press("play", 0, Edge::Down);
            b.press("stop", 5000, Edge::Down);
        });
        assert!(is_silent(&held_back));
    }

    /// A loop goes round on its sample and does not click there: over a part of a file, over all of
    /// one whose ends do not meet, and over one whose ends do, which goes on as if it had none.
    #[test]
    fn a_loop_has_no_click_in_it() {
        let round = |file: Vec<f32>, set: &dyn Fn(&mut Bench)| {
            played(file, 1.0, |b| {
                b.option("mode", "loop");
                b.press("play", 0, Edge::Down);
                set(b);
            })
        };
        // 440 Hz moves by 0.029 in a sample at the most.
        let part = round(note(440.0, 1.0), &|b| {
            b.set("start", 0.1003);
            b.set("end", 0.3017);
        });
        assert!(leap(&part) < 0.04, "{}", leap(&part));
        // From 4814 to 14482 of it, so every 9668.
        assert_eq!(part[2000..9000], part[2000 + 9668..9000 + 9668]);
        let open = round(note(441.7, 0.25), &|_| ());
        assert!(leap(&open) < 0.05, "{}", leap(&open));
        let whole = round(note(440.0, 0.25), &|_| ());
        let steady = note(440.0, 1.0);
        for (a, b) in whole.iter().zip(&steady) {
            assert!((a - b).abs() < 2e-3, "{a} {b}");
        }
        for speed in [-1.0, 3.3, -0.4] {
            let part = round(note(200.0, 1.0), &|b| {
                b.set("start", 0.1);
                b.set("end", 0.13);
                b.set("speed", speed);
            });
            assert!(leap(&part) < 0.08, "{speed}: {}", leap(&part));
        }
    }

    /// A stop, and a Play over it, are as quiet where a loop comes round as anywhere else in it.
    #[test]
    fn it_stops_without_a_click_as_a_loop_comes_round() {
        for ends in ["stop", "play"] {
            // It comes round at 9744, over 240.
            for at in (9744..9990).step_by(12) {
                let sound = played(note(200.0, 1.0), 0.3, |b| {
                    b.option("mode", "loop");
                    b.set("start", 0.1);
                    b.set("end", 0.303);
                    b.press("play", 0, Edge::Down);
                    b.press(ends, at, Edge::Down);
                });
                assert!(leap(&sound) < 0.03, "{ends} at {at}: {}", leap(&sound));
            }
        }
    }

    /// Keep Pitch leaves the pitch where it was at any Speed, and Pitch leaves the length.
    #[test]
    fn speed_and_pitch_are_apart() {
        let heard = |speed: f64, keep: &str, pitch: f64| {
            played(note(440.0, 2.0), 4.5, |b| {
                b.press("play", 0, Edge::Down);
                b.set("speed", speed);
                b.set("pitch", pitch);
                b.option("keep", keep);
            })
        };
        let is_at = |sound: &[f32], hz: f64| {
            let middle = &sound[9000..40_000];
            // A half of full, through the window.
            let there = power_at(middle, hz).sqrt() * 4.0;
            assert!(there > 0.45, "{hz}: {there}");
        };
        for (speed, long) in [(0.5, 4.0), (2.0, 1.0), (-1.7, 2.0 / 1.7)] {
            let kept = heard(speed, "on", 0.0);
            is_at(&kept, 440.0);
            let end = (long * SECOND) as usize;
            assert!(!is_silent(&kept[end - 500..end - 100]) && is_silent(&kept[end + 200..]));
            assert!(leap(&kept) < 0.05, "{speed}: {}", leap(&kept));
        }
        for (pitch, hz) in [(12.0, 880.0), (-12.0, 220.0), (7.0, 659.255)] {
            let moved = heard(1.0, "off", pitch);
            is_at(&moved, hz);
            assert!(!is_silent(&moved[95_000..96_000]) && is_silent(&moved[96_200..]));
        }
        // Tape and semitones add up.
        is_at(&heard(2.0, "off", -12.0), 440.0);
    }

    /// Speed is taken at every sample: a sound on it bends the pitch as it goes, and with Keep Pitch
    /// what is heard is the pitch it was.
    #[test]
    fn a_sound_moves_its_speed() {
        let wobbled = |keep: &str| {
            played(note(1000.0, 3.0), 1.0, |b| {
                b.press("play", 0, Edge::Down);
                b.option("keep", keep);
                let (tone, speed) = (b.add("tone"), b.add("formula"));
                b.set_of(tone, "pitch", 50.0);
                b.set_of(tone, "level", 1.0);
                b.formula(speed, "1 + a / 20");
                b.cable(tone, "sound", speed, "a");
                b.cable(speed, "output", b.under, "speed");
            })
        };
        let (tape, kept) = (wobbled("off"), wobbled("on"));
        // Bent 50 times a second, a pitch has others beside it 50 Hz away.
        let beside = |s: &[f32]| power_at(&s[4800..43_200], 1050.0);
        assert!(beside(&tape) > 1e-3, "{}", beside(&tape));
        assert!(beside(&kept) * 30.0 < beside(&tape), "{}", beside(&kept));
    }

    /// Slowed down, nothing past End is heard: a click there stays out of it.
    #[test]
    fn what_is_after_end_is_not_heard() {
        let mut file = note(300.0, 1.0);
        file[24_010..24_200].fill(1.0);
        for speed in [0.25, 0.8, 3.0] {
            let sound = played(file.clone(), 2.5, |b| {
                b.press("play", 0, Edge::Down);
                b.set("end", 0.5);
                b.set("speed", speed);
                b.option("keep", "on");
            });
            assert!(!is_silent(&sound[..4000]));
            let top = sound.iter().fold(0.0, |top: f32, v| top.max(v.abs()));
            assert!(top < 0.55, "{speed}: {top}");
        }
    }

    /// Offset holds back what comes to Play, the release as well, and hits that come faster than it.
    #[test]
    fn offset_is_after_play() {
        let sound = played(vec![0.5; 48_000], 1.0, |b| {
            b.option("mode", "gate");
            b.set("offset", 0.1);
            for i in 0..5 {
                b.press("play", i * 2000, Edge::Down);
                b.press("play", i * 2000 + 1000, Edge::Up);
            }
        });
        assert!(is_silent(&sound[..4800]));
        for i in 0..5 {
            let at = 4800 + i * 2000;
            assert_eq!(sound[at + 500], 0.5);
            assert!(is_silent(&sound[at + 1100..at + 2000]));
        }
    }

    /// Tape that stands still is silent, whatever it stands on.
    #[test]
    fn standing_still_is_silence() {
        let sound = played(vec![0.5; 48_000], 0.5, |b| {
            b.press("play", 0, Edge::Down);
            b.set("speed", 0.0);
        });
        assert!(is_silent(&sound));
    }
}
