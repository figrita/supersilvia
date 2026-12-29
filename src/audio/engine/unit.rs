// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a node does to a sound: [`Unit`], one sample at a time.

use super::{BLOCK, HOLDS, List};
use crate::audio::samples::Samples;
use crate::graph::{Node, NodeId};
use crate::nodes::Assets;
use crate::nodes::action::Edge;
use std::any::{Any, TypeId};

/// One input of a node, found by its key once ([`Setup::input`]) and read by number after.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct In(pub(super) u8);

impl In {
    /// The one in this place among the node's inputs.
    #[inline]
    pub fn at(place: usize) -> Self {
        Self(place as u8)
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
            _ => 0.0,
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
    id: NodeId,
    node: &'a Node,
    files: &'a dyn Assets,
}

impl<'a> Setup<'a> {
    pub fn new(id: NodeId, node: &'a Node, files: &'a dyn Assets) -> Self {
        Self { id, node, files }
    }

    /// Which node it is, for one that differs from the next of its kind.
    pub fn id(&self) -> NodeId {
        self.id
    }

    /// The input named `key`. A name the definition does not have is a mistake in the node, and a
    /// test makes every one of them.
    pub fn input(&self, key: &str) -> In {
        let at = self.node.inputs.iter().position(|p| p.key == key);
        In(at.unwrap_or_else(|| panic!("{} has no input {key}", self.node.def.slug)) as u8)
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
    pub(super) intos: &'a [i64],
    pub(super) out: usize,
    /// The show's sample it begins at.
    pub(super) at: i64,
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
                intos: block.intos,
                k,
                from: block.at,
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
