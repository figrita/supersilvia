// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a node does to a sound: [`Unit`], one sample at a time.

use super::program::STRIDE;
use super::{BLOCK, HOLDS, List};
use crate::audio::reel::Reeled;
use crate::audio::samples::Samples;
use crate::graph::{Node, NodeId, PortRef};
use crate::nodes::Assets;
use crate::nodes::action::Edge;
use crate::nodes::list::stretch;
use std::any::{Any, TypeId};
use std::sync::Arc;

/// One input of a node, found by its key once ([`Setup::input`]) and read by number after.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct In(pub(super) u16);

impl In {
    /// The one in this place among the node's inputs.
    #[inline]
    pub fn at(place: usize) -> Self {
        Self(place as u16)
    }
}

/// A node that makes a sound or changes one.
///
/// The value itself holds what the node's options say and is made again when they change. What it
/// remembers from one sample to the next is `State`, which outlives that: an edit anywhere hands
/// it to the new value of the same node, so a note rings on while its patch is changed.
///
/// **It makes one sound.** Where several come in one cable there is a `State` for each and the same
/// steps are run once a voice, so nothing here knows of the others.
pub trait Unit: Send + Sync + 'static {
    type State: Clone + Send + 'static;

    /// What a node just made remembers.
    fn start(&self) -> Self::State;

    /// The same for voice `voice` of several, for one whose voices must not all be the same sound:
    /// a noise, or a wave that would begin at one place in all of them.
    fn start_voice(&self, _voice: usize) -> Self::State {
        self.start()
    }

    /// The next sample. [`Io`] is what is on the inputs at it.
    fn step(&self, state: &mut Self::State, io: &Io<'_>) -> f64;

    /// What there is to say of it that is no sound, for its node's own tick.
    fn tells(&self, _state: &Self::State) -> Option<Told> {
        None
    }
}

/// Where a node that plays a length of something is in it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Told {
    /// How far along, 0 to 1. `None` where it plays nothing.
    pub place: Option<f32>,
    /// The part that it plays, 0 to 1.
    pub part: [f32; 2],
    /// How many samples ago it last came to its end.
    pub ended: Option<usize>,
    /// For one that plays several at once, how far along each is, under 0 where it plays nothing.
    pub each: Option<[f32; EACH]>,
}

/// The most that one node says where it is in, at once: a Drum Sampler's pads.
pub const EACH: usize = 16;

/// The more of the two in each place.
fn loudest(a: Option<[f32; EACH]>, b: Option<[f32; EACH]>) -> Option<[f32; EACH]> {
    match (a, b) {
        (Some(a), Some(b)) => Some(std::array::from_fn(|i| a[i].max(b[i]))),
        (a, b) => a.or(b),
    }
}

impl Told {
    /// What two outputs of one node say, as one: each knows of what it plays.
    #[must_use]
    pub fn and(self, other: Self) -> Self {
        let each = loudest(self.each, other.each);
        let ended = [self.ended, other.ended].into_iter().flatten().min();
        Self {
            place: self.place.or(other.place),
            part: self.part,
            ended,
            each,
        }
    }
}

/// What is on a node's inputs at one sample.
pub struct Io<'a> {
    pub(super) wires: &'a [f64],
    pub(super) ins: &'a [Wire],
    pub(super) lists: &'a [List],
    pub(super) presses: &'a [Option<Edge>],
    pub(super) intos: &'a [i64],
    /// Which sample of the block it is, and which of the show's the block begins at.
    pub(super) k: usize,
    pub(super) from: i64,
}

/// Where an input of one voice reads: the first of its block among the wires, so many voices added
/// up, a list or an action by its place, or nothing at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Wire {
    Number(u32),
    /// The first of so many blocks, [`STRIDE`] apart.
    Voices(u32, u8),
    List(u32),
    Press(u32),
    /// The first of so many actions, one after another, for a node that hears each.
    Presses(u32, u8),
    None,
}

/// So many voices as one sound, of which the first is at `at`. Each is as loud in it as alone.
#[inline(never)]
pub(super) fn added(wires: &[f64], at: usize, many: u8) -> f64 {
    let voices = (0..usize::from(many)).map(|v| wires[at + v * STRIDE]);
    voices.sum()
}

impl Io<'_> {
    /// Nothing on any input, at this sample of the show.
    #[cfg(test)]
    pub fn alone(now: i64) -> Self {
        Self {
            wires: &[],
            ins: &[],
            lists: &[],
            presses: &[],
            intos: &[],
            k: 0,
            from: now,
        }
    }

    /// What `with` gives where these stand on the inputs, in order.
    #[cfg(test)]
    pub fn standing<T>(inputs: &[f64], with: impl FnOnce(&Io<'_>) -> T) -> T {
        let ins: Vec<Wire> = (0..inputs.len() as u32).map(Wire::Number).collect();
        with(&Io {
            wires: inputs,
            ins: &ins,
            ..Io::alone(0)
        })
    }

    /// The same, and what happens on the action in one place.
    #[cfg(test)]
    pub fn pressed<T>(
        inputs: &[f64],
        (at, edge): (usize, impl Into<Option<Edge>>),
        with: impl FnOnce(&Io<'_>) -> T,
    ) -> T {
        let mut ins: Vec<Wire> = (0..inputs.len() as u32).map(Wire::Number).collect();
        ins[at] = Wire::Press(0);
        with(&Io {
            wires: inputs,
            ins: &ins,
            presses: &[edge.into()],
            ..Io::alone(0)
        })
    }

    /// The show's sample it is.
    #[inline]
    pub fn now(&self) -> i64 {
        self.from + self.k as i64
    }

    /// The number or the sound on an input. 0 where nothing is.
    #[inline]
    pub fn get(&self, input: In) -> f64 {
        match self.ins[usize::from(input.0)] {
            Wire::Number(at) => self.wires[at as usize + self.k],
            Wire::Voices(at, many) => added(self.wires, at as usize + self.k, many),
            _ => 0.0,
        }
    }

    /// Whether there is a cable on an input that has no knob.
    #[inline]
    pub fn is_cabled(&self, input: In) -> bool {
        self.ins[usize::from(input.0)] != Wire::None
    }

    /// Whether several come in one cable on an input: a list, or a sound of many voices. Only a node
    /// that adds its voices up sees them ([`Role::Adds`](crate::nodes::sound::Role::Adds)).
    #[inline]
    pub fn is_several(&self, input: In) -> bool {
        matches!(self.ins[usize::from(input.0)], Wire::Voices(..))
    }

    /// The one in place `i` of several, or `None` past the last of them.
    #[inline]
    pub fn item(&self, input: In, i: usize) -> Option<f64> {
        match self.ins[usize::from(input.0)] {
            Wire::Voices(at, many) if i < usize::from(many) => {
                Some(self.wires[at as usize + i * STRIDE + self.k])
            }
            _ => None,
        }
    }

    /// Whether something may happen on an action at this sample, for a node with many of them.
    #[inline]
    pub fn may_be_pressed(&self) -> bool {
        self.k == 0
    }

    /// How many voices the widest of these inputs has, for a node that plays several notes itself
    /// ([`Role::Plays`](crate::nodes::sound::Role::Plays)). None where one is an empty list.
    #[inline]
    pub fn widest(&self, inputs: &[In]) -> usize {
        let many = |input: &In| match self.ins[usize::from(input.0)] {
            Wire::Voices(_, many) | Wire::Presses(_, many) => usize::from(many),
            Wire::None => 0,
            _ => 1,
        };
        let empty = inputs.iter().any(|input| many(input) == 0);
        let most = inputs.iter().map(many).max().unwrap_or(0);
        if empty { 0 } else { most }
    }

    /// What voice `v` of `of` has on an input, which gives them its items by turns where it has fewer.
    #[inline]
    pub fn voice(&self, input: In, (v, of): (usize, usize)) -> f64 {
        match self.ins[usize::from(input.0)] {
            Wire::Voices(at, many) => {
                self.wires[at as usize + stretch(usize::from(many), v, of) * STRIDE + self.k]
            }
            _ => self.get(input),
        }
    }

    /// What happened on an action at this very sample, as voice `v` of `of` hears it.
    #[inline]
    pub fn voice_edge(&self, input: In, (v, of): (usize, usize)) -> Option<Edge> {
        match self.ins[usize::from(input.0)] {
            Wire::Presses(at, many) if self.k == 0 => {
                self.presses[at as usize + stretch(usize::from(many), v, of)]
            }
            _ => self.edge(input),
        }
    }

    /// The list on an input: `None` where there is none, which is not an empty one.
    #[inline]
    pub fn list(&self, input: In) -> Option<&List> {
        match self.ins[usize::from(input.0)] {
            Wire::List(at) => Some(&self.lists[at as usize]),
            _ => None,
        }
    }

    /// How many samples ago what is pressed at this very sample began: 0 but for a clip that is come
    /// to in the middle.
    #[inline]
    pub fn into(&self, input: In) -> i64 {
        match self.ins[usize::from(input.0)] {
            Wire::Press(at) if self.k == 0 => self.intos[at as usize],
            _ => 0,
        }
    }

    /// What happened on an action input at this very sample.
    #[inline]
    pub fn edge(&self, input: In) -> Option<Edge> {
        match self.ins[usize::from(input.0)] {
            // A block begins wherever something happens, so nothing does later in one.
            Wire::Press(at) if self.k == 0 => self.presses[at as usize],
            _ => None,
        }
    }
}

/// A node as its [`Unit`] is made from it.
pub struct Setup<'a> {
    port: PortRef,
    node: &'a Node,
    files: &'a dyn Assets,
}

impl<'a> Setup<'a> {
    pub fn new(port: PortRef, node: &'a Node, files: &'a dyn Assets) -> Self {
        Self { port, node, files }
    }

    /// Which node it is, for one that differs from the next of its kind.
    pub fn id(&self) -> NodeId {
        self.port.node
    }

    /// Which of the node's outputs is made. Each of them is a [`Unit`] of its own.
    pub fn output(&self) -> &'static str {
        self.port.key
    }

    /// The input named `key`. A name the definition does not have is a mistake in the node, and a
    /// test makes every one of them.
    pub fn input(&self, key: &str) -> In {
        let at = self.node.inputs.iter().position(|p| p.key == key);
        In(at.unwrap_or_else(|| panic!("{} has no input {key}", self.node.def.slug)) as u16)
    }

    /// The number that the control in this place among the node's hidden ones holds.
    pub fn hidden(&self, place: usize) -> In {
        In::at(self.node.inputs.len() + place)
    }

    /// One of [`crate::graph::NOTES`], by its place there, on a node that plays its own
    /// ([`Node::plays_itself`]).
    pub fn own(&self, place: usize) -> In {
        self.hidden(self.node.def.hidden.len() + place)
    }

    /// The number the node's tick says to it ([`crate::nodes::NodeDef::tells`]).
    pub fn told(&self) -> In {
        let notes = if self.node.plays_itself() {
            crate::graph::NOTES.len()
        } else {
            0
        };
        self.own(notes)
    }

    /// What one of the node's options is set to.
    pub fn option(&self, key: &str) -> &str {
        self.node.option(key)
    }

    /// The `nth` of the reels the node records into.
    pub fn reel(&self, nth: usize) -> Reeled {
        self.files.reel(self.port.node, nth)
    }

    /// The sound of the file one of the node's options names, which may still be on its way.
    /// `None` where none is chosen.
    pub fn samples(&self, key: &str) -> Option<Samples> {
        Samples::named(self.option(key), self.files)
    }
}

/// How a node's [`Unit`] is made: what its definition names.
pub type MakeUnit = fn(&Setup<'_>) -> Box<dyn Runs>;

/// `unit`, ready to be put in a program.
pub fn unit<U: Unit>(unit: U) -> Box<dyn Runs> {
    Box::new(Running {
        unit: Arc::new(unit),
        states: Vec::new(),
    })
}

struct Running<U: Unit> {
    unit: Arc<U>,
    /// One a voice. None before [`Runs::voices`].
    states: Vec<U::State>,
}

/// A [`Unit`] and what it remembers for each voice, whatever they are.
pub trait Runs: Send {
    /// The same node with so many voices, each just begun.
    fn voices(&self, many: usize) -> Box<dyn Runs>;
    /// The samples `from..to` of a block of one voice, written into `wires` from `out`. True where one
    /// of them was no number a sound can be, which is written as silence and starts the voice afresh.
    fn run(&mut self, block: Block<'_>, voice: usize, from: usize, to: usize) -> bool;
    /// Forget everything.
    fn reset(&mut self);
    /// Take over what `old` remembers where it is the same kind of node: its voice `from` is `to` of this
    /// one, and so on from there.
    fn adopt(&mut self, old: &dyn Runs, from: usize, to: usize);
    /// [`Unit::tells`], of the first voice that is in the middle of something, and of the last time any
    /// of them came to its end.
    fn tells(&self) -> Option<Told>;
    fn state(&self) -> &dyn Any;
    fn kind(&self) -> TypeId;
}

/// One block as a node sees it.
pub struct Block<'a> {
    pub(super) wires: &'a mut [f64],
    pub(super) ins: &'a [Wire],
    pub(super) lists: &'a [List],
    pub(super) presses: &'a [Option<Edge>],
    pub(super) intos: &'a [i64],
    pub(super) out: usize,
    /// The show's sample it begins at.
    pub(super) at: i64,
}

impl<U: Unit> Runs for Running<U> {
    fn voices(&self, many: usize) -> Box<dyn Runs> {
        let states = (0..many).map(|voice| self.unit.start_voice(voice));
        Box::new(Self {
            unit: Arc::clone(&self.unit),
            states: states.collect(),
        })
    }

    fn run(&mut self, block: Block<'_>, voice: usize, from: usize, to: usize) -> bool {
        debug_assert!(to <= BLOCK);
        let state = &mut self.states[voice];
        let mut broke = false;
        for k in from..to {
            let io = Io {
                wires: block.wires,
                ins: block.ins,
                lists: block.lists,
                presses: block.presses,
                intos: block.intos,
                k,
                from: block.at,
            };
            let mut v = self.unit.step(state, &io);
            if v.is_nan() || v.abs() > HOLDS {
                v = 0.0;
                broke = true;
                *state = self.unit.start_voice(voice);
            }
            block.wires[block.out + k] = v;
        }
        broke
    }

    fn reset(&mut self) {
        for (voice, state) in self.states.iter_mut().enumerate() {
            *state = self.unit.start_voice(voice);
        }
    }

    fn adopt(&mut self, old: &dyn Runs, from: usize, to: usize) {
        if old.kind() == self.kind()
            && let Some(states) = old.state().downcast_ref::<Vec<U::State>>()
        {
            let states = states.iter().skip(from);
            for (state, was) in self.states.iter_mut().skip(to).zip(states) {
                state.clone_from(was);
            }
        }
    }

    fn tells(&self) -> Option<Told> {
        let told = self.states.iter().filter_map(|s| self.unit.tells(s));
        told.reduce(|a, b| {
            let ended = a.ended.into_iter().chain(b.ended).min();
            let each = loudest(a.each, b.each);
            let plays = if a.place.is_some() { a } else { b };
            Told {
                ended,
                each,
                ..plays
            }
        })
    }

    fn state(&self) -> &dyn Any {
        &self.states
    }

    fn kind(&self) -> TypeId {
        TypeId::of::<U>()
    }
}
