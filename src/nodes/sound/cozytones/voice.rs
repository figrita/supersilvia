// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a Cozy Tones sounds like: a voice of the [`chip`](super::chip) for every note, all of them
//! through one [`circuit`](super::circuit).
//!
//! **It plays its notes itself** and is not made once a voice, since they share an amplifier on one
//! battery and a speaker: a bass note ducks the chord over it, and a chord tears where a note does not.

use super::chip::{BEAT, Ends, Loud, MOVES, REACH, ROUND, STEPS, TICKS, Vibrato, Waves, bend};
use super::circuit::{Battery, Board, Filter, Filtered, Speaker, Torn};
use super::tones::{MODS, NAMES, TONES, Tone};
use super::{A, B, BATTERY, DEPTH, NOISE, NUMBERS, RATE, SPEAKER, TOUCH, VOLTS};
use crate::audio::engine::{EACH, In, Io, SECOND, Setup, Told, Unit, VOICES};
use crate::nodes::action::Edge;
use crate::nodes::sound::MONO;

/// How many samples a slow number is good for: the vibrato, and how the speaker is set.
const EVERY: usize = 16;

/// The highest note, in Hz.
const HIGHEST: f64 = 9000.0;

/// The two waves at their most, as a sound.
const FULL: f64 = 1.0 / 18.0;

/// How much of what a voice was at is left a sample later, where another note takes it over: it is
/// gone in 2 ms.
const HUSH: f64 = 0.93;

pub struct CozyTones {
    /// Pitch, gate, velocity and level: what there may be one of for each note.
    played: [In; 4],
    numbers: [In; NUMBERS.len()],
    tone: &'static Tone,
    sets: super::chip::Set,
    waves: Waves,
    filter: Filter,
    vibrato: Vibrato,
    ends: Ends,
    is_mono: bool,
    seed: u64,
}

#[derive(Clone, Copy)]
struct Voice {
    loud: Loud,
    /// How many steps it is into its waves.
    at: f64,
    /// Samples since it was struck, and what the vibrato multiplies its pitch by.
    age: f64,
    bend: f64,
    /// It was struck and has not begun.
    is_new: bool,
    /// What it gave a sample ago, and what is left of a note that was cut off.
    was: f64,
    left: f64,
    /// When its key went down, counted in keys. 0 where it is up.
    held: u32,
}

impl Voice {
    const SILENT: Self = Self {
        loud: Loud::SILENT,
        at: 0.0,
        age: 0.0,
        bend: 1.0,
        is_new: false,
        was: 0.0,
        left: 0.0,
        held: 0,
    };

    fn strike(&mut self) {
        self.left += self.was;
        self.was = 0.0;
        self.is_new = true;
        self.age = 0.0;
        self.loud.strike();
    }

    /// Out at once, for another note.
    fn hush(&mut self) {
        self.left += self.was;
        self.was = 0.0;
        self.loud = Loud::SILENT;
    }
}

#[derive(Clone)]
pub struct State {
    voices: [Voice; VOICES],
    /// How many keys have gone down, how many voices there were, and whether one played at a time.
    struck: u32,
    many: usize,
    was_mono: bool,
    /// Samples since the first note after a silence, as the chip counts them.
    clock: f64,
    /// How many ticks of that the vibrato has had, and where they have brought its counter.
    ticks: u32,
    count: u32,
    /// How many samples the slow numbers are good for still.
    left: usize,
    filtered: Filtered,
    battery: Battery,
    board: Board,
    speaker: Speaker,
    torn: Torn,
}

/// Which of what is cabled in a voice has. One there is no longer a pitch for keeps the first there is.
fn whose(v: usize, many: usize) -> (usize, usize) {
    if v < many { (v, many) } else { (0, 1) }
}

impl CozyTones {
    pub fn new(s: &Setup<'_>) -> Self {
        let place = |all: crate::nodes::Choices, key: &str| {
            let chosen = s.option(key);
            all.iter().position(|(key, _)| *key == chosen).unwrap_or(0)
        };
        let tone = &TONES[place(NAMES, "tone")];
        let of = &tone.mods[place(MODS, "mod")];
        let ends = s.option("release");
        Self {
            played: ["pitch", "gate", "velocity", "level"].map(|key| s.input(key)),
            numbers: std::array::from_fn(|i| s.hidden(i)),
            tone,
            sets: of.set,
            waves: Waves::new(&tone.waves, tone.trick, of.turns.unwrap_or(tone.turns)),
            filter: Filter::new(&tone.filter),
            vibrato: match s.option("vibrato") {
                "narrow" => Vibrato::Narrow,
                "wide" => Vibrato::Wide,
                "delayed" => Vibrato::Late,
                _ => Vibrato::Off,
            },
            ends: Ends {
                sustains: matches!(ends, "sustain" | "both"),
                rings: matches!(ends, "reverb" | "both"),
            },
            is_mono: s.option(MONO.key) == crate::nodes::ON,
            seed: u64::from(s.id().0),
        }
    }

    /// What every key does at this sample.
    fn hear(&self, s: &mut State, io: &Io<'_>, many: usize) {
        for v in 0..many {
            match io.voice_edge(self.played[1], (v, many)) {
                Some(Edge::Down) => {
                    if s.voices.iter().all(|v| v.loud.is_over()) {
                        (s.clock, s.ticks, s.count) = (0.0, 0, 0);
                    }
                    s.left = 0;
                    s.struck += 1;
                    s.voices[v].held = s.struck;
                    if self.is_mono {
                        s.voices.iter_mut().for_each(Voice::hush);
                    }
                    s.voices[v].strike();
                }
                Some(Edge::Up) => {
                    s.voices[v].held = 0;
                    if self.is_mono && !s.voices[v].loud.is_out() {
                        s.go_back(v);
                    } else {
                        s.voices[v].loud.release();
                    }
                }
                None => {}
            }
        }
    }

    /// Take the slow numbers for the next [`EVERY`] samples.
    fn look(&self, s: &mut State, io: &Io<'_>, many: usize) {
        s.left = EVERY;
        let bad = io.get(self.numbers[SPEAKER]);
        if bad.to_bits() != s.torn.bad().to_bits() {
            s.torn = Torn::new(bad);
        }
        let whole = |place: usize| io.get(self.numbers[place]).round().max(0.0) as u32;
        // A rate that is turned goes on from where the counter is.
        let ticks = (s.clock / BEAT * TICKS) as u32;
        let gone = ticks.wrapping_sub(s.ticks);
        s.count = s.count.wrapping_add(gone.wrapping_mul(whole(RATE))) % ROUND;
        s.ticks = ticks;
        let vibrato = (self.vibrato, whole(DEPTH));
        for (v, voice) in s.voices.iter_mut().enumerate() {
            let hertz = io.voice(self.played[0], whose(v, many));
            let hertz = hertz.clamp(1.0, HIGHEST);
            voice.bend = bend(vibrato, s.count, voice.age, hertz);
        }
    }
}

impl State {
    /// The key that sounds in Mono is up: go on as the one before it that is held still, which is not
    /// struck again.
    fn go_back(&mut self, from: usize) {
        let held = self.voices.iter().enumerate().filter(|(_, v)| v.held > 0);
        let Some((to, _)) = held.max_by_key(|(_, v)| v.held) else {
            self.voices[from].loud.release();
            return;
        };
        let held = self.voices[to].held;
        self.voices[to] = Voice {
            held,
            ..self.voices[from]
        };
        self.voices[from] = Voice::SILENT;
    }

    /// Let go of the voices there are no longer, and of all but the last where that is all there is.
    fn fit(&mut self, many: usize, is_mono: bool) {
        for voice in &mut self.voices[many..] {
            voice.held = 0;
            voice.loud.release();
        }
        if is_mono && !self.was_mono {
            let newest = self.voices.iter().map(|v| v.held).max().unwrap_or(0);
            for voice in self.voices.iter_mut().filter(|v| v.held < newest) {
                voice.loud.release();
            }
        }
        (self.many, self.was_mono) = (many, is_mono);
    }
}

impl Unit for CozyTones {
    type State = State;

    fn start(&self) -> State {
        State {
            voices: [Voice::SILENT; VOICES],
            struck: 0,
            many: 0,
            was_mono: self.is_mono,
            clock: 0.0,
            ticks: 0,
            count: 0,
            left: 0,
            filtered: Filtered::default(),
            battery: Battery::NEW,
            board: Board::new(self.seed),
            speaker: Speaker::default(),
            torn: Torn::new(0.0),
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        let many = io.widest(&self.played).min(VOICES);
        if many != s.many || self.is_mono != s.was_mono {
            s.fit(many, self.is_mono);
        }
        if io.may_be_pressed() {
            self.hear(s, io, many);
        }
        if s.left == 0 {
            self.look(s, io, many);
        }
        s.left -= 1;

        let [pitch, _, velocity, level] = self.played;
        let [flat, dirt, touch] =
            [BATTERY, NOISE, TOUCH].map(|i| io.get(self.numbers[i]).clamp(0.0, 1.0));
        let strikes = {
            let was = (s.clock / BEAT).floor();
            s.clock += 1.0;
            self.tone.strikes && (s.clock / BEAT).floor() > was
        };
        // A list at Level is how loud each note is. Anything else is how loud it all is.
        let is_each = io.is_several(level);
        let (mut sum, mut raw) = (0.0, 0.0);
        for (v, voice) in s.voices.iter_mut().enumerate() {
            if voice.left != 0.0 {
                voice.left *= HUSH;
                if voice.left.abs() < 1e-7 {
                    voice.left = 0.0;
                }
                sum += voice.left;
            }
            if voice.loud.is_over() {
                voice.was = 0.0;
                continue;
            }
            if strikes {
                voice.loud.strike_again();
            }
            voice.loud.step(&self.sets, self.ends, MOVES);
            let of = whose(v, many);
            let hertz = io.voice(pitch, of).clamp(1.0, HIGHEST);
            let go = hertz * STEPS / SECOND * voice.bend;
            if std::mem::take(&mut voice.is_new) {
                voice.at = -go * REACH;
            }
            let [a, b] = self.waves.read(voice.at, go);
            voice.at += go;
            voice.age += 1.0;
            let [loud_a, loud_b] = voice.loud.waves();
            let hard = 1.0 - touch * (1.0 - io.voice(velocity, of).clamp(0.0, 1.0));
            let mut loud = hard * hard;
            if is_each {
                loud *= io.voice(level, of);
            }
            voice.was = (a * loud_a + b * loud_b) * loud;
            sum += voice.was;
            raw += a + b;
        }
        let mut x = self
            .filter
            .step(&mut s.filtered, sum * FULL * self.tone.loud);
        x += s.board.step(dirt, raw * FULL);
        x = s.battery.step(flat, x);
        x = s.speaker.step(&s.torn, x);
        if is_each { x } else { x * io.get(level) }
    }

    fn tells(&self, s: &State) -> Option<Told> {
        let mut each = [0.0; EACH];
        for voice in &s.voices {
            let [a, b] = voice.loud.waves();
            each[A] = f32::max(each[A], a as f32);
            each[B] = f32::max(each[B], b as f32);
        }
        each[VOLTS] = s.battery.volts as f32;
        Some(Told {
            each: Some(each),
            ..Told::default()
        })
    }
}

/// How loud the two waves of a setting are over time, for the picture on the node: `many` of them,
/// `seconds` apart, of a key held for `held` seconds.
pub fn drawn(
    (tone, setting): (usize, usize),
    many: usize,
    seconds: f64,
    held: f64,
) -> Vec<[f32; 2]> {
    let mut loud = Loud::SILENT;
    loud.strike();
    let ends = Ends {
        sustains: false,
        rings: false,
    };
    let (tone, mut clock) = (&TONES[tone], 0.0);
    let set = &tone.mods[setting].set;
    (0..many)
        .map(|i| {
            let now = i as f64 * seconds;
            if now >= held {
                loud.release();
            }
            let was = (clock / BEAT).floor();
            clock += seconds * SECOND;
            if tone.strikes && (clock / BEAT).floor() > was {
                loud.strike_again();
            }
            loud.step(set, ends, MOVES * seconds * SECOND);
            loud.waves().map(|w| w as f32)
        })
        .collect()
}
