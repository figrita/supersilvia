// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a Drum Sampler's pads sound like: the file, its filter, its drive, its envelope, its level,
//! in that order.
//!
//! **Each output is worked out by itself**, from the pads that are on it, so a pad costs nothing
//! where it is not heard. All of them see every pad's action, since a pad on one output may choke one
//! on another.
//!
//! **A pad's numbers are taken every 16 samples of a hit**, counted from the hit, and go in a straight
//! line between. So two hits are alike to the bit wherever they fall, and what is asked of a pad at
//! every sample is a few sums. The kit's Level and Pitch are read at every sample, unless each pad has
//! its own.

use super::super::read::{self, Fade};
use super::{
    ATTACK, BEND, BEND_TIME, CUTOFF, DECAY, DRIVE, END, KEYS, LEVEL, NUMBERS, PADS, PAN, PITCH,
    RELEASE, RESONANCE, START, SUSTAIN, SWEEP, SWEEP_TIME, is_down,
};
use crate::audio::engine::{In, Io, PUT, SECOND, Setup, Told, Unit, wave};
use crate::audio::samples::Samples;
use crate::nodes::action::Edge;

/// How many samples a pad's numbers are good for.
const EVERY: usize = 16;

/// How quiet an envelope is when it is over: 80 dB down.
const OVER: f64 = 1e-4;

/// Under this a filter's memory is silence. One that goes on halving is slow to work out.
const SILENCE: f64 = 1e-18;

/// Under this a filter's memory is not heard any more, whatever its Drive makes of it.
const RINGS: f64 = 1e-5;

/// The quickest a Release is, in seconds.
const QUICK: f64 = 0.003;

pub struct DrumSampler {
    pads: [Pad; PADS],
    level: In,
    pitch: In,
    cutoff: In,
    decay: In,
}

struct Pad {
    play: In,
    numbers: [In; NUMBERS],
    samples: Option<Samples>,
    /// It is on this output.
    is_here: bool,
    /// It plays while its action is held.
    is_held: bool,
    filter: Filter,
    /// Which choke it is in. 0 is none.
    choke: u8,
    side: Side,
}

#[derive(Clone, Copy, PartialEq)]
enum Filter {
    Off,
    Low,
    High,
    Band,
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Left,
    Right,
    Both,
}

/// One hit of a pad.
#[derive(Clone, Copy)]
struct Voice {
    /// Where it is, in samples of the file, and the last it plays.
    at: f64,
    to: f64,
    age: usize,
    rate: Line,
    /// Its level and its side's share of it.
    loud: Line,
    /// What the filter is tuned to, and one over its resonance.
    tuned: Line,
    damp: f64,
    drive: f64,
    /// Its envelope, on its way up, down to Sustain, or out.
    stage: Stage,
    shape: f64,
    up: f64,
    fall: f64,
    sustain: f64,
    /// How much is left of the bend and of the sweep.
    bend: f64,
    sweep: f64,
    z: [f64; 2],
    rises: Fade,
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Up,
    Down,
    Out,
}

/// A number on its way to where it is at the next look.
#[derive(Clone, Copy, Default)]
struct Line {
    now: f64,
    to: f64,
    by: f64,
}

impl Line {
    /// Go on to `to`, from where it was to be by now.
    fn aim(&mut self, to: f64) {
        *self = Self {
            now: self.to,
            to,
            by: (to - self.to) / EVERY as f64,
        };
    }

    #[inline]
    fn next(&mut self) -> f64 {
        let now = self.now;
        self.now += self.by;
        now
    }
}

#[derive(Clone, Copy, Default)]
struct Playing {
    voice: Option<Voice>,
    /// The ones before it, on their way out.
    were: [Option<(Voice, Fade)>; 2],
}

impl Playing {
    /// What plays goes out, over 2 ms.
    fn leave(&mut self) {
        if let Some(voice) = self.voice.take() {
            let left = |were: &Option<(Voice, Fade)>| were.map_or(0, |(_, fade)| fade.left);
            if let Some(slot) = self.were.iter_mut().min_by_key(|were| left(were)) {
                *slot = Some((voice, Fade::over(PUT)));
            }
        }
    }

    fn is_silent(&self) -> bool {
        self.voice.is_none() && self.were.iter().all(Option::is_none)
    }
}

#[derive(Clone)]
pub struct State {
    pads: [Playing; PADS],
    /// Which of them sound, a bit each.
    sounding: u16,
    /// The kit's Pitch, and how much quicker everything is for it.
    bent: (f64, f64),
    told: Told,
}

impl DrumSampler {
    pub fn new(s: &Setup<'_>) -> Self {
        let side = match s.output() {
            "left" => Side::Left,
            "right" => Side::Right,
            _ => Side::Both,
        };
        let pads = std::array::from_fn(|i| {
            let keys = &KEYS[i];
            let is_here = match s.option(keys.out) {
                "mix" => side != Side::Both,
                out => out == s.output(),
            };
            Pad {
                play: s.input(keys.play),
                numbers: std::array::from_fn(|n| s.hidden(i * NUMBERS + n)),
                samples: s.samples(keys.file).filter(|_| is_here),
                is_here,
                is_held: s.option(keys.mode) == "gate",
                filter: match s.option(keys.filter) {
                    "lowpass" => Filter::Low,
                    "highpass" => Filter::High,
                    "bandpass" => Filter::Band,
                    _ => Filter::Off,
                },
                choke: s.option(keys.choke).parse().unwrap_or(0),
                side,
            }
        });
        Self {
            pads,
            level: s.input("level"),
            pitch: s.input("pitch"),
            cutoff: s.input("cutoff"),
            decay: s.input("decay"),
        }
    }

    /// What one of the kit's inputs has for pad `i`, where it has several: its item of a list, or
    /// `past` where that is shorter.
    fn item(io: &Io<'_>, input: In, i: usize, past: f64) -> Option<f64> {
        (io.is_several(input)).then(|| io.item(input, i).unwrap_or(past))
    }

    /// What is on every pad's action at this sample.
    fn hits(&self, s: &mut State, io: &Io<'_>) {
        let edges = self.pads.each_ref().map(|pad| io.edge(pad.play));
        if edges.iter().all(Option::is_none) {
            return;
        }
        // What sounded before is cut, and pads hit at one sample all start.
        for (i, pad) in self.pads.iter().enumerate() {
            if pad.choke == 0 || !is_down(edges[i]) {
                continue;
            }
            for (other, playing) in self.pads.iter().zip(&mut s.pads) {
                if other.choke == pad.choke {
                    playing.leave();
                }
            }
        }
        for (i, pad) in self.pads.iter().enumerate() {
            match edges[i] {
                Some(Edge::Down) if pad.is_here => {
                    s.pads[i].leave();
                    s.pads[i].voice = self.hit(i, io);
                    s.sounding |= 1 << i;
                }
                Some(Edge::Up) if pad.is_held => {
                    if let Some(voice) = &mut s.pads[i].voice {
                        voice.stage = Stage::Out;
                    }
                }
                _ => {}
            }
        }
    }

    /// Pad `i` from its Start. `None` where it has no sound, or one that is still being read.
    fn hit(&self, i: usize, io: &Io<'_>) -> Option<Voice> {
        let pad = &self.pads[i];
        let sound = pad.sound()?;
        let [from, to] = read::part(sound.len(), [START, END].map(|end| pad.get(io, end)));
        let up = pad.get(io, ATTACK);
        let is_at_once = up <= 0.0;
        let mut voice = Voice {
            at: from as f64,
            to: to as f64,
            age: 0,
            rate: Line::default(),
            loud: Line::default(),
            tuned: Line::default(),
            damp: 1.0,
            drive: 0.0,
            stage: if is_at_once { Stage::Down } else { Stage::Up },
            shape: if is_at_once { 1.0 } else { 0.0 },
            up: 0.0,
            fall: 0.0,
            sustain: 1.0,
            bend: 1.0,
            sweep: 1.0,
            z: [0.0; 2],
            // The beginning of the file is as it was recorded.
            rises: Fade::over(if from > 0 { PUT } else { 0 }),
        };
        voice.rate.to = self.rate(i, &voice, io);
        voice.loud.to = self.loud(i, io);
        voice.tuned.to = self.tuned(i, &voice, io);
        Some(voice)
    }

    fn rate(&self, i: usize, voice: &Voice, io: &Io<'_>) -> f64 {
        let pad = &self.pads[i];
        let bend = pad.get(io, BEND) * voice.bend;
        let kit = Self::item(io, self.pitch, i, 0.0).unwrap_or(0.0);
        let up = pad.get(io, PITCH) + bend + kit;
        if up == 0.0 {
            1.0
        } else {
            wave::exp2(up.clamp(-96.0, 96.0) / 12.0)
        }
    }

    fn loud(&self, i: usize, io: &Io<'_>) -> f64 {
        let pad = &self.pads[i];
        let pan = pad.get(io, PAN).clamp(-1.0, 1.0);
        let share = match pad.side {
            Side::Left => (1.0 - pan).min(1.0),
            Side::Right => (1.0 + pan).min(1.0),
            Side::Both => 1.0,
        };
        let kit = Self::item(io, self.level, i, 0.5).unwrap_or(1.0);
        pad.get(io, LEVEL) * kit * share
    }

    /// The tangent of half the angle its cutoff turns in a sample.
    fn tuned(&self, i: usize, voice: &Voice, io: &Io<'_>) -> f64 {
        let pad = &self.pads[i];
        if pad.filter == Filter::Off {
            return 0.0;
        }
        let kit = Self::item(io, self.cutoff, i, 0.0).unwrap_or_else(|| io.get(self.cutoff));
        let up = pad.get(io, SWEEP) * voice.sweep + kit;
        let hertz = (pad.get(io, CUTOFF) * wave::exp2(up)).clamp(20.0, 20_000.0);
        let half = hertz / SECOND * 0.5;
        wave::sin(half) / wave::cos(half)
    }

    /// Look at pad `i`'s numbers, for the next samples of `voice`.
    fn look(&self, i: usize, voice: &mut Voice, io: &Io<'_>) {
        let pad = &self.pads[i];
        // All but a hundredth of it in the time it says, as an Envelope's.
        let left = |seconds: f64| wave::exp(-5.0 * EVERY as f64 / (SECOND * seconds.max(1e-3)));
        let falls = |seconds: f64| wave::toward(seconds / 5.0);
        if voice.bend != 0.0 && pad.get(io, BEND) != 0.0 {
            voice.bend *= left(pad.get(io, BEND_TIME));
        }
        voice.rate.aim(self.rate(i, voice, io));
        voice.loud.aim(self.loud(i, io));
        if pad.filter != Filter::Off {
            voice.sweep *= left(pad.get(io, SWEEP_TIME));
            voice.tuned.aim(self.tuned(i, voice, io));
            voice.damp = 1.0 / pad.get(io, RESONANCE).max(0.1);
        }
        let drive = pad.get(io, DRIVE).clamp(0.0, 1.0);
        voice.drive = if drive == 0.0 {
            0.0
        } else {
            wave::exp2(5.0 * drive) - 1.0
        };
        voice.sustain = pad.get(io, SUSTAIN).clamp(0.0, 1.0);
        match voice.stage {
            Stage::Up => voice.up = 1.0 / (pad.get(io, ATTACK) * SECOND).max(1.0),
            Stage::Down if voice.shape.to_bits() == voice.sustain.to_bits() => {}
            Stage::Down => {
                let kit = Self::item(io, self.decay, i, 1.0).unwrap_or_else(|| io.get(self.decay));
                voice.fall = falls((pad.get(io, DECAY) * kit).max(QUICK));
            }
            Stage::Out => voice.fall = falls(pad.get(io, RELEASE).max(QUICK)),
        }
        let sound = pad.sound().map_or(0, <[f32]>::len);
        let [_, to] = read::part(sound, [START, END].map(|end| pad.get(io, end)));
        voice.to = to as f64;
    }

    /// The next sample of a hit, `quick` as fast as its pad has it.
    fn next(&self, i: usize, voice: &mut Voice, sound: &[f32], io: &Io<'_>, quick: f64) -> f64 {
        if voice.age.is_multiple_of(EVERY) {
            self.look(i, voice, io);
        }
        voice.age += 1;
        let mut x = read::between(sound, voice.at);
        voice.at += voice.rate.next() * quick;
        let filter = self.pads[i].filter;
        if filter != Filter::Off {
            x = voice.filtered(x, filter);
        }
        if voice.drive > 0.0 {
            // As loud at full as it was, and louder under it.
            x *= (1.0 + voice.drive) / (1.0 + voice.drive * x.abs());
        }
        x * voice.shaped() * voice.loud.next() * (1.0 - voice.rises.next())
    }
}

impl Pad {
    #[inline]
    fn get(&self, io: &Io<'_>, number: usize) -> f64 {
        io.get(self.numbers[number])
    }

    fn sound(&self) -> Option<&[f32]> {
        let sound = self.samples.as_ref()?.landed()?.ok()?;
        (!sound.is_empty()).then_some(sound)
    }
}

impl Voice {
    /// A state variable filter (Andrew Simper's), which may be tuned as it runs.
    #[inline]
    fn filtered(&mut self, x: f64, filter: Filter) -> f64 {
        let (g, k) = (self.tuned.next(), self.damp);
        let a = 1.0 / (1.0 + g * (g + k));
        let [z1, z2] = self.z;
        let rest = x - z2;
        let band = a * (z1 + g * rest);
        let low = z2 + g * band;
        self.z = [2.0 * band - z1, 2.0 * low - z2];
        for z in &mut self.z {
            if z.abs() < SILENCE {
                *z = 0.0;
            }
        }
        match filter {
            Filter::Low | Filter::Off => low,
            Filter::Band => k * band,
            Filter::High => x - k * band - low,
        }
    }

    /// How loud its envelope has it.
    #[inline]
    fn shaped(&mut self) -> f64 {
        let now = self.shape;
        match self.stage {
            Stage::Up => {
                self.shape += self.up;
                if self.shape >= 1.0 {
                    self.shape = 1.0;
                    self.stage = Stage::Down;
                }
            }
            Stage::Down => self.shape += (self.sustain - self.shape) * self.fall,
            Stage::Out => self.shape -= self.shape * self.fall,
        }
        now
    }

    /// Its filter goes on after the end of the file.
    fn rings(&self) -> bool {
        self.z.iter().any(|z| z.abs() > RINGS)
    }

    /// Nothing more is heard of it.
    fn is_over(&self) -> bool {
        self.shape < OVER && (self.stage == Stage::Out || self.stage == Stage::Down)
    }
}

impl Unit for DrumSampler {
    type State = State;

    fn start(&self) -> State {
        State {
            pads: [Playing::default(); PADS],
            sounding: 0,
            bent: (0.0, 1.0),
            told: Told {
                each: Some([-1.0; PADS]),
                ..Told::default()
            },
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        s.told.ended = s.told.ended.map(|ago| ago + 1);
        if io.may_be_pressed() {
            self.hits(s, io);
        }
        if s.sounding == 0 {
            return 0.0;
        }
        let pitch = if io.is_several(self.pitch) {
            0.0
        } else {
            io.get(self.pitch)
        };
        if pitch.to_bits() != s.bent.0.to_bits() {
            s.bent = (pitch, wave::exp2(pitch / 12.0));
        }
        let quick = s.bent.1;
        let mut out = 0.0;
        let mut left = s.sounding;
        while left != 0 {
            let i = left.trailing_zeros() as usize;
            left &= left - 1;
            let playing = &mut s.pads[i];
            let sound = self.pads[i].sound().unwrap_or_default();
            for were in &mut playing.were {
                if let Some((voice, fade)) = were {
                    out += self.next(i, voice, sound, io, quick) * fade.next();
                    if fade.left == 0 {
                        *were = None;
                    }
                }
            }
            if let Some(voice) = &mut playing.voice {
                out += self.next(i, voice, sound, io, quick);
                if voice.is_over() {
                    playing.voice = None;
                } else if voice.at >= voice.to {
                    // The end of the file is as it was recorded, and what a filter makes of it dies away.
                    if voice.at + 2.0 < sound.len() as f64 {
                        playing.leave();
                    } else if !voice.rings() {
                        playing.voice = None;
                    }
                }
            }
            if playing.is_silent() {
                s.sounding &= !(1 << i);
                if s.sounding == 0 {
                    s.told.ended = Some(0);
                }
            }
        }
        if !io.is_several(self.level) {
            out *= io.get(self.level);
        }
        out
    }

    fn tells(&self, s: &State) -> Option<Told> {
        let each = std::array::from_fn(|i| {
            let len = self.pads[i].sound().map_or(0, <[f32]>::len).max(1) as f64;
            let voice = s.pads[i].voice.as_ref().filter(|v| v.at < v.to);
            voice.map_or(-1.0, |voice| (voice.at / len).min(1.0) as f32)
        });
        Some(Told {
            each: Some(each),
            ..s.told
        })
    }
}
