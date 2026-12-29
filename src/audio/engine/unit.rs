// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a node does to a sound: [`Unit`], one sample at a time.

use super::{BLOCK, HOLDS, List};
use crate::audio::samples::Samples;
use crate::graph::{Node, NodeId, PortRef};
use crate::nodes::Assets;
use crate::nodes::action::Edge;
use std::any::{Any, TypeId};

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
pub trait Unit: Send + 'static {
    type State: Clone + Send + 'static;

    /// What a node just made remembers.
    fn start(&self) -> Self::State;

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

impl Told {
    /// What two outputs of one node say, as one: each knows of what it plays.
    #[must_use]
    pub fn and(self, other: Self) -> Self {
        let each = match (self.each, other.each) {
            (Some(a), Some(b)) => Some(std::array::from_fn(|i| a[i].max(b[i]))),
            (a, b) => a.or(b),
        };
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
    /// Which sample of the block it is.
    pub(super) k: usize,
}

/// Where an input reads: the first of its block among the wires, a list or an action by its place,
/// or nothing at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Wire {
    Number(u32),
    List(u32),
    Press(u32),
    None,
}

impl Io<'_> {
    /// The number or the sound on an input. 0 where nothing is.
    #[inline]
    pub fn get(&self, input: In) -> f64 {
        match self.ins[usize::from(input.0)] {
            Wire::Number(at) => self.wires[at as usize + self.k],
            _ => 0.0,
        }
    }

    /// Whether something may happen on an action at this sample, for a node with many of them.
    #[inline]
    pub fn may_be_pressed(&self) -> bool {
        self.k == 0
    }

    /// The list on an input: `None` where there is none, which is not an empty one.
    #[inline]
    pub fn list(&self, input: In) -> Option<&List> {
        match self.ins[usize::from(input.0)] {
            Wire::List(at) => Some(&self.lists[at as usize]),
            _ => None,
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

    /// What one of the node's options is set to.
    pub fn option(&self, key: &str) -> &str {
        self.node.option(key)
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
    let state = unit.start();
    Box::new(Running { unit, state })
}

struct Running<U: Unit> {
    unit: U,
    state: U::State,
}

/// A [`Unit`] and what it remembers, whatever they are.
pub trait Runs: Send {
    /// The samples `from..to` of a block, written into `wires` from `out`. True where one of them
    /// was no number a sound can be, which is written as silence and starts the node afresh.
    fn run(&mut self, block: Block<'_>, from: usize, to: usize) -> bool;
    /// Forget everything.
    fn reset(&mut self);
    /// Take over what `old` remembers, where it is the same kind of node.
    fn adopt(&mut self, old: &dyn Runs);
    /// [`Unit::tells`].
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
    pub(super) out: usize,
}

impl<U: Unit> Runs for Running<U> {
    fn run(&mut self, block: Block<'_>, from: usize, to: usize) -> bool {
        debug_assert!(to <= BLOCK);
        let mut broke = false;
        for k in from..to {
            let io = Io {
                wires: block.wires,
                ins: block.ins,
                lists: block.lists,
                presses: block.presses,
                k,
            };
            let mut v = self.unit.step(&mut self.state, &io);
            if v.is_nan() || v.abs() > HOLDS {
                v = 0.0;
                broke = true;
                self.reset();
            }
            block.wires[block.out + k] = v;
        }
        broke
    }

    fn reset(&mut self) {
        self.state = self.unit.start();
    }

    fn adopt(&mut self, old: &dyn Runs) {
        if old.kind() == self.kind()
            && let Some(state) = old.state().downcast_ref::<U::State>()
        {
            self.state = state.clone();
        }
    }

    fn tells(&self) -> Option<Told> {
        self.unit.tells(&self.state)
    }

    fn state(&self) -> &dyn Any {
        &self.state
    }

    fn kind(&self) -> TypeId {
        TypeId::of::<U>()
    }
}
