// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Sound Files that are clips of a timeline: each played by itself, from wherever the timeline is
//! in it.
//!
//! **A clip is a Play of its own.** It has the node's settings and what is cabled into them, begins as
//! its Play does, and touches nothing of the node's: two clips of one are two sounds. The first
//! sample of a stretch says how far in it is. Where that is what the last stretch came to, the same
//! sound goes on, and otherwise one is begun that far in, which is how a jump, a trim and a cut land
//! where they should. With its Speed or its Start on a cable, how far in that is is worked out from
//! where they are at that moment.

use crate::audio::engine::{Change, Engine, Program, Said, What};
use crate::audio::samples::Samples;
use crate::audio::tape::Stereo;
use crate::graph::{NodeId, PortRef};
use crate::nodes::TickContext;
use crate::nodes::action::Edge;
use crate::nodes::sound::patch::{Ending, Patch, Shape};
use crate::nodes::sound::soundfile::PLAY;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Default)]
pub struct Files {
    held: BTreeMap<NodeId, RefCell<Held>>,
    /// When they were last looked at, on the show's clock.
    at: Option<f64>,
}

/// One of them.
#[derive(Default)]
struct Held {
    shape: Shape,
    /// The programs for that shape, made ahead of whoever begins one: a mix has no graph.
    spare: Vec<Patch>,
    /// What each number and each list of it is on this tick, and which action is its Play.
    numbers: Vec<(usize, f64)>,
    lists: Vec<(usize, Vec<f64>)>,
    play: Option<usize>,
    voices: Vec<Voice>,
    /// Its file: what the node calls it, where that is, and the sound of it. Held, so that one that
    /// cannot be read is not tried again on every tick.
    file: String,
    wanted: Option<PathBuf>,
    samples: Option<Samples>,
}

/// One that plays.
struct Voice {
    engine: Engine,
    /// Its program, until it has been told it.
    program: Option<Program>,
    /// It has yet to be begun at `next`: a new one, or one of another shape.
    begins: bool,
    /// The sample it has come to, in what it plays.
    next: i64,
    /// It is only read for how loud it is.
    aside: bool,
    used: bool,
}

/// How many clips of one may begin on a tick.
const SPARE: usize = 8;

impl Files {
    /// The Sound Files `on` the timeline, as they are on this tick.
    pub fn follow(&mut self, on: &[NodeId], now: f64, ctx: &TickContext<'_>) {
        // The same moment again, in a render that waits for a picture, plays nothing.
        if self.at.replace(now) == Some(now) {
            return;
        }
        self.held.retain(|id, _| on.contains(id));
        for id in on {
            let held = self.held.entry(*id).or_default().get_mut();
            held.follow(*id, ctx);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// Whether one is still being read, which a film waits for.
    pub fn waiting(&self) -> bool {
        let mut held = self.held.values().map(RefCell::borrow);
        held.any(|held| held.samples.as_ref().is_some_and(|s| s.landed().is_none()))
    }

    /// The file one of them plays.
    pub fn file(&self, id: NodeId) -> Option<String> {
        Some(self.held.get(&id)?.borrow().file.clone())
    }

    /// Those that could not be read, and why.
    pub fn faults(&self) -> impl Iterator<Item = (String, String)> {
        self.held.values().filter_map(|held| {
            let held = held.borrow();
            let why = held.samples.as_ref()?.landed()?.err()?;
            Some((held.file.clone(), why.to_owned()))
        })
    }

    pub fn rewind(&mut self) {
        self.at = None;
        for held in self.held.values_mut() {
            held.get_mut().voices.clear();
        }
    }

    /// `len` samples of one, from `into` in what it plays. `aside` is a look at how loud it is, which
    /// is no part of what is heard.
    pub fn read(&self, id: NodeId, into: i64, len: usize, aside: bool) -> Option<Vec<Stereo>> {
        self.held.get(&id)?.borrow_mut().read(into, len, aside)
    }
}

impl Held {
    fn follow(&mut self, id: NodeId, ctx: &TickContext<'_>) {
        let ends = [Ending::alone(id)];
        let shape = ctx.sound_shape(&ends);
        self.voices
            .retain_mut(|voice| std::mem::take(&mut voice.used));
        if shape != self.shape {
            self.shape = shape;
            self.spare.clear();
            for voice in &mut self.voices {
                let patch = ctx.sound_patch(&ends);
                let long = |i: usize| ctx.list(patch.lists[i].node, patch.lists[i].key).len();
                voice.program = Program::new(&patch.plan, &patch.plan.widths(long, |_| 1)).ok();
                voice.begins = voice.program.is_some();
            }
        }
        while self.spare.len() < SPARE {
            self.spare.push(ctx.sound_patch(&ends));
        }
        let first = &self.spare[0];
        let play = PortRef::new(id, PLAY);
        self.play = first.presses.iter().position(|to| *to == play);
        let numbers = first.numbers.iter().enumerate();
        let numbers = numbers.map(|(i, to)| (i, ctx.number_at(*to)));
        self.numbers = numbers.collect();
        let lists = first.lists.iter().enumerate();
        self.lists = lists
            .map(|(i, to)| (i, ctx.list(to.node, to.key).to_vec()))
            .collect();
        let file = ctx.path(id, "file");
        if self.wanted != file {
            self.samples = ctx.samples(id, "file");
            ctx.option(id, "file").clone_into(&mut self.file);
            self.wanted = file;
        }
    }

    fn read(&mut self, into: i64, len: usize, aside: bool) -> Option<Vec<Stereo>> {
        let goes_on = |voice: &Voice| voice.next == into && voice.aside == aside;
        let there = self.voices.iter().position(goes_on);
        let i = match there {
            Some(i) => i,
            None => self.begin(into, aside)?,
        };
        let voice = &mut self.voices[i];
        let begins = std::mem::take(&mut voice.begins);
        let over = if begins { 0 } else { len };
        let numbers = self.numbers.iter();
        let numbers = numbers.map(|(i, to)| What::Number(*i, *to, over));
        let lists = self.lists.iter();
        let lists = lists.map(|(i, to)| What::List(*i, to.clone(), over));
        let mut what: Vec<What> = numbers.chain(lists).collect();
        // Before the first of it is silence, and its Play is when that is over.
        let first = usize::try_from(-into).unwrap_or(0);
        let at = voice.engine.now();
        if let Some(play) = self.play.filter(|_| begins) {
            what.push(What::Into(play, None, into.max(0)));
            what.push(What::Press(play, None, Edge::Down));
        }
        let is_play = |what: &What| matches!(what, What::Into(..) | What::Press(..));
        let changes = what.into_iter().map(|what| Change {
            at: if is_play(&what) {
                at + first as i64
            } else {
                at
            },
            what,
        });
        voice.engine.hear(Said {
            from: at,
            program: voice.program.take(),
            changes: changes.collect(),
            playing: true,
        });
        voice.next += len as i64;
        voice.used = true;
        Some(voice.engine.play(len).mix)
    }

    /// One that has not begun, by its place among them.
    fn begin(&mut self, into: i64, aside: bool) -> Option<usize> {
        let plan = self.spare.pop()?.plan;
        let long = |i: usize| self.lists.get(i).map_or(0, |(_, list)| list.len());
        let program = Program::new(&plan, &plan.widths(long, |_| 1)).ok()?;
        self.voices.push(Voice {
            engine: Engine::new(0, 0),
            program: Some(program),
            begins: true,
            next: into,
            aside,
            used: true,
        });
        Some(self.voices.len() - 1)
    }
}
