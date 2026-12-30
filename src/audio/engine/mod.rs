// SPDX-License-Identifier: AGPL-3.0-or-later

//! What makes a sound out of a patch.
//!
//! **A sound is a number that changes 48,000 times a second**, and this is where it does. A patch
//! is a flat list of steps, each a node's own few lines asked for one sample after another
//! ([`Unit`]), run in order. There is no code made and no GPU in it.
//!
//! **It is one plain call**: [`Engine::play`], the next stretch of the show's samples. Whoever calls
//! it decides what it is for. Live it is a thread of its own, a little ahead of the speakers
//! (`synth::sound`); in a render it is the frame being made, for exactly that frame's samples. The
//! same calls give the same samples to the bit, and so does the same time cut into other stretches.
//!
//! **What comes from the slow world comes as a line.** A frame says what its numbers are and when
//! ([`Said`]): a number goes to where it is in a straight line over the frame, so a knob never
//! steps, and an action happens on its own sample.
//!
//! **A cable may carry several sounds**, up to [`VOICES`]: a list of pitches is a chord. How many is
//! worked out from what is cabled in ([`Widths`]), and a step then runs once for each, with a state
//! for each. What has one long memory of its own, an echo, a room or a pair of speakers, adds them up
//! first ([`Plan::step`]). Another number of voices is another program.
//!
//! **An edit is a new program.** What each node remembers goes over to the same node in the new one
//! ([`Unit::State`]), and the two are faded across in 10 ms, so a held note goes on through it.
//!
//! **Nothing wrong gets out.** A step that gives a NaN, or a number no sound can be, gives silence
//! instead and starts again, with every step of the loop it is in. An out that is far too loud, a
//! loop that feeds itself more than it loses, is silent until it has stopped. Both are said by name
//! ([`Played::broke`]).

mod given;
mod program;
mod unit;
pub mod wave;

pub use given::Outside;
pub use program::{Endless, Feed, Out, Plan, Program, Several, Widths};
pub use unit::{Block, EACH, In, Io, MakeUnit, Runs, Setup, Told, Unit, unit};

pub use super::tape::Stereo;
use crate::graph::NodeId;
use crate::nodes::action::Edge;
use std::collections::VecDeque;

/// How many samples a second. Whatever the device's own rate, a sound is made at one, so a patch
/// sounds the same everywhere.
pub const SECOND: f64 = super::track::RATE as f64;

/// How many samples a step makes before the next one has its turn, at most.
pub const BLOCK: usize = 64;

/// The most sounds in one cable.
pub const VOICES: usize = 16;

/// How long one program fades into the next, a pause into silence and back: 10 ms.
pub const FADE: usize = super::track::RATE as usize / 100;

/// How long a number takes that did not move to where it is but was put there: 2 ms, which is
/// long enough not to click and short enough not to be heard as a slide.
pub const PUT: usize = super::track::RATE as usize / 500;

/// No number in a patch is further from 0 than this. A frequency is a number too.
const HOLDS: f64 = 1e6;

/// How far past full an out may be before it is taken for a loop running away: 30 dB, which no sum
/// of a few things turned right up comes to.
const LOUD: f64 = 32.0;

/// How long such an out is silent for after the last time it was.
const QUIET: usize = super::track::RATE as usize / 2;

/// A list on its way from what it was to what it is.
#[derive(Debug, Clone, PartialEq)]
pub struct List {
    pub was: Vec<f64>,
    pub now: Vec<f64>,
    left: usize,
    over: usize,
}

impl List {
    pub fn new(now: Vec<f64>) -> Self {
        Self {
            was: Vec::new(),
            now,
            left: 0,
            over: 1,
        }
    }

    fn aim(&mut self, now: Vec<f64>, over: usize) {
        self.was = std::mem::replace(&mut self.now, now);
        (self.left, self.over) = (over, over.max(1));
    }

    /// How far it has come from [`Self::was`] to [`Self::now`] at sample `io` of its block, 0 to 1.
    #[inline]
    pub fn come(&self, io: &Io<'_>) -> f64 {
        1.0 - self.left.saturating_sub(io.k + 1) as f64 / self.over as f64
    }
}

/// Something that comes from outside, at a sample of the show.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub at: i64,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq)]
pub enum What {
    /// A number of the program, by its place in it, goes to this over so many samples.
    Number(usize, f64, usize),
    List(usize, Vec<f64>, usize),
    /// One item of a list that is an item a voice.
    Item(usize, usize, f64, usize),
    /// Something happens on an action, on this item of it or on every one.
    Press(usize, Option<u8>, Edge),
    /// The press that is at this sample too is of something that began so many samples ago.
    Into(usize, Option<u8>, i64),
    /// The next stretch of a sound from outside, from here on.
    Given(usize, Vec<f32>),
}

/// What one frame says.
pub struct Said {
    /// The show's sample it begins at.
    pub from: i64,
    /// The patch, where it is another one. The places in `changes` are its own.
    pub program: Option<Program>,
    /// In order.
    pub changes: Vec<Change>,
    /// The show plays, rather than stands paused.
    pub playing: bool,
}

/// One stretch, played.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Played {
    /// What goes to the speakers.
    pub mix: Vec<Stereo>,
    /// What goes to each timeline that has some of it as clips.
    pub on: Vec<(NodeId, Vec<Stereo>)>,
    /// What came to each node a sound ends at.
    pub each: Vec<(NodeId, Vec<Stereo>)>,
    /// The nodes that gave no sound a sound can be, each once.
    pub broke: Vec<NodeId>,
    /// What its nodes have to say that is no sound, as it is at the end of the stretch.
    pub told: Vec<(NodeId, Told)>,
}

/// The next `n` samples of `node` among `each`, from `from`, to be added into.
fn of(each: &mut Vec<(NodeId, Vec<Stereo>)>, node: NodeId, from: usize, n: usize) -> &mut [Stereo] {
    let i = each.iter().position(|(id, _)| *id == node);
    let i = i.unwrap_or_else(|| {
        each.push((node, Vec::new()));
        each.len() - 1
    });
    let sound = &mut each[i].1;
    sound.resize(from + n, [0.0; 2]);
    &mut sound[from..]
}

/// The engine. See the module.
pub struct Engine {
    /// The show's sample that is next.
    now: i64,
    program: Program,
    /// The program before, and how much is left of the fade out of it.
    old: Option<(Program, usize)>,
    said: VecDeque<Said>,
    /// What is left of what the last frame said.
    changes: VecDeque<Change>,
    playing: bool,
    /// How loud everything is, in so many parts of `full`: counted in whole samples, so it is the
    /// same however the time is cut.
    risen: usize,
    full: usize,
    /// It opens at once and has no program yet.
    fresh: bool,
}

impl Engine {
    /// An engine whose next sample is `now`, that takes `opening` samples to come up from silence.
    pub fn new(now: i64, opening: usize) -> Self {
        Self {
            now,
            program: Program::nothing(),
            old: None,
            said: VecDeque::new(),
            changes: VecDeque::new(),
            playing: true,
            risen: if opening == 0 { FADE } else { 0 },
            full: if opening == 0 { FADE } else { opening },
            fresh: opening == 0,
        }
    }

    /// The show's sample that is next.
    pub fn now(&self) -> i64 {
        self.now
    }

    /// Count the show's samples from here on. Nothing is heard of it: what is on its way goes on.
    pub fn renumber(&mut self, now: i64) {
        self.now = now;
    }

    /// Whether there is nothing in it, and nothing left of what there was. What fades out behind a
    /// pause is not heard again.
    pub fn is_idle(&self) -> bool {
        let is_faded = self.old.is_none() || !self.runs();
        self.program.is_silent() && is_faded && self.said.is_empty()
    }

    /// Whether the show plays, by what the last frame that is reached said.
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// Whether anything in it goes to the speakers, what is fading out of it too.
    pub fn speaks(&self) -> bool {
        let old = self.old.iter().flat_map(|(old, _)| old.outs());
        self.program.outs().chain(old).any(|(_, speaks, _)| speaks)
    }

    /// What the next frame says, which it does when its first sample is reached.
    pub fn hear(&mut self, said: Said) {
        self.said.push_back(said);
    }

    /// The next `n` samples.
    pub fn play(&mut self, n: usize) -> Played {
        let mut played = Played::default();
        played.mix.reserve(n);
        // How many of them were made, which behind a pause is none.
        let (mut done, mut made) = (0, 0);
        while done < n {
            let len = self.settle().min(n - done);
            made += if self.runs() { len } else { 0 };
            self.block(len, &mut played);
            done += len;
        }
        played.broke.sort_unstable();
        played.broke.dedup();
        for (node, mut told) in self.program.tells() {
            // Before this stretch is what an earlier one said.
            told.ended.take_if(|ago| *ago >= made);
            match played.told.iter_mut().find(|(id, _)| *id == node) {
                Some((_, there)) => *there = there.and(told),
                None => played.told.push((node, told)),
            }
        }
        played
    }

    /// Take in everything that is so by now, and say how many samples there are until something
    /// else is.
    fn settle(&mut self) -> usize {
        loop {
            while let Some(change) = self.changes.front().filter(|c| c.at <= self.now) {
                // Two things on one action at one sample: the second is at the next.
                if let What::Press(press, item, _) = change.what
                    && self.runs()
                    && self.program.is_pressed(press, item)
                {
                    return 1;
                }
                if let Some(change) = self.changes.pop_front() {
                    let late = usize::try_from(self.now - change.at).unwrap_or(0);
                    self.change(change.what, late);
                }
            }
            let fading = self.old.is_some() && self.runs();
            let due = self.said.front().is_some_and(|said| {
                // A program waits for the fade into the one before it.
                said.from <= self.now && !(said.program.is_some() && fading)
            });
            let taken = if due && self.changes.is_empty() {
                self.said.pop_front()
            } else {
                None
            };
            let Some(said) = taken else { break };
            self.playing = said.playing;
            if !self.playing && self.full != FADE {
                self.risen = self.risen * FADE / self.full;
                self.full = FADE;
            }
            if let Some(mut program) = said.program {
                program.adopt(&self.program, PUT);
                let old = std::mem::replace(&mut self.program, program);
                // One that opens at once is at full from its first sample, whatever is on it.
                let fades = self.runs() && !std::mem::take(&mut self.fresh);
                self.old = fades.then_some((old, FADE));
            }
            self.changes = said.changes.into();
        }
        let until = |at: i64| usize::try_from(at - self.now).ok().filter(|n| *n > 0);
        let change = self.changes.front().and_then(|c| until(c.at));
        let said = self.said.front().and_then(|s| until(s.from));
        let fade = self.old.as_ref().map(|(_, left)| *left);
        // It stands still on the very sample it falls silent.
        let hush = (!self.playing && self.risen > 0).then_some(self.risen);
        [change, said, fade, hush]
            .into_iter()
            .flatten()
            .fold(BLOCK, usize::min)
    }

    /// `late` is how many samples ago it was.
    fn change(&mut self, what: What, late: usize) {
        match what {
            What::Number(i, to, over) => self.program.aim(i, to, over),
            What::List(i, to, over) => self.program.aim_list(i, to, over),
            What::Item(i, item, to, over) => self.program.aim_item(i, item, to, over),
            What::Press(i, item, edge) => self.program.press(i, item, edge),
            What::Into(i, item, ago) => self.program.begun(i, item, ago),
            What::Given(i, sound) => {
                let from = self.program.given(i);
                let sound = sound.get(late..).unwrap_or_default();
                self.program.take(from, sound);
                // The program that is fading out goes on with it too.
                if let Some((old, _)) = &mut self.old {
                    old.take(from, sound);
                }
            }
        }
    }

    /// Whether the patch runs, rather than standing still behind a pause.
    fn runs(&self) -> bool {
        self.playing || self.risen > 0
    }

    fn block(&mut self, n: usize, played: &mut Played) {
        let from = played.mix.len();
        played.mix.resize(from + n, [0.0; 2]);
        let begins = self.now;
        self.now += n as i64;
        if !self.runs() {
            for (node, ..) in self.program.outs() {
                of(&mut played.each, node, from, n);
            }
            for (timeline, _) in self.program.on() {
                of(&mut played.on, timeline, from, n);
            }
            return;
        }
        self.program.run((begins, n), &mut played.broke);
        let left = self.old.as_mut().map(|(old, left)| {
            old.run((begins, n), &mut played.broke);
            *left
        });
        // How much of the new program there is at each sample.
        let come = |k: usize| match left {
            Some(left) => {
                let x = 1.0 - (left - k - 1) as f64 / FADE as f64;
                (x * x * (3.0 - 2.0 * x)) as f32
            }
            None => 1.0,
        };
        let (risen, full, playing) = (self.risen, self.full, self.playing);
        let at = |k: usize| {
            if playing {
                (risen + k + 1).min(full)
            } else {
                risen.saturating_sub(k + 1)
            }
        };
        let share = |k: usize, new: bool| {
            let part = if new { come(k) } else { 1.0 - come(k) };
            part * (at(k) as f32 / full as f32)
        };
        let old = self.old.as_ref().map(|(old, _)| old);
        let on = self.program.on().map(|on| (on, true));
        for ((timeline, sound), new) in
            on.chain(old.into_iter().flat_map(Program::on).map(|on| (on, false)))
        {
            let to = of(&mut played.on, timeline, from, n);
            for (k, (to, s)) in to.iter_mut().zip(sound).enumerate() {
                let by = share(k, new);
                *to = [to[0] + s[0] * by, to[1] + s[1] * by];
            }
        }
        let Played { mix, each, .. } = played;
        let mut add = |node, speaks, sound: &[Stereo], share: &dyn Fn(usize) -> f32| {
            let to = of(each, node, from, n);
            for (k, (to, s)) in to.iter_mut().zip(sound).enumerate() {
                let by = share(k) * (at(k) as f32 / full as f32);
                for side in 0..2 {
                    to[side] += s[side] * by;
                    if speaks {
                        mix[from + k][side] += s[side] * by;
                    }
                }
            }
        };
        for (node, speaks, sound) in self.program.outs() {
            add(node, speaks, sound, &come);
        }
        if let Some((old, left)) = &mut self.old {
            for (node, speaks, sound) in old.outs() {
                add(node, speaks, sound, &|k| 1.0 - come(k));
            }
            *left -= n;
        }
        self.old.take_if(|(_, left)| *left == 0);
        self.risen = at(n - 1);
        if self.risen == full {
            (self.risen, self.full) = (FADE, FADE);
        }
    }
}

#[cfg(test)]
mod tests;
