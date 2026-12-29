// SPDX-License-Identifier: AGPL-3.0-or-later

//! The formula language: a line or a few of arithmetic, typed on the Formula and Color Formula
//! nodes.
//!
//! [`parse`] reads the text into a [`Program`], straight steps with a meaning on the CPU and
//! the same one in WGSL. **Nothing a person types reaches a shader as text**: names are looked
//! up, numbers become uniforms, and the WGSL is written from the steps, so a project from a
//! stranger can do arithmetic and nothing else. Its length, its depth and its work are capped
//! here ([`MAX_TEXT`], [`MAX_DEPTH`], [`MAX_STEPS`], [`MAX_WORK`], [`MAX_READS`]), before
//! anything is built, since a shader that runs for seconds takes the whole screen with it.
//!
//! **A formula has no clock and keeps nothing from frame to frame.** Time is a cable, as it is
//! on every node, and what a formula gives is a function of what is cabled in. `before` carries
//! a value from one item of a list to the next within a frame, which is a function of the list.

mod hint;
mod noise;
mod parse;
mod program;
mod text;
pub mod words;

pub use hint::{Hint, Ink, Span, hint, spans};
pub use parse::parse;
pub use program::{Edge, Grain, NOISE_UTILS, OUTS, Program, Scratch, Shader, UTILS};
pub use text::Formula;

/// Which node a formula is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dialect {
    /// Numbers alone, on up to [`OUTS`] outputs.
    Number,
    /// Pictures read at places, and one color out.
    Color,
}

/// What is wrong with a formula, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    /// In plain words, short enough for a node's one line.
    pub says: String,
    /// From 1.
    pub line: usize,
    /// The part of the text it is about, in bytes.
    pub start: usize,
    pub end: usize,
}

/// Letters in a formula.
pub const MAX_TEXT: usize = 8000;
/// Brackets inside brackets.
pub const MAX_DEPTH: usize = 48;
/// Steps written out, each loop's once.
pub const MAX_STEPS: usize = 4000;
/// Steps run for one pixel, each loop's as often as it turns.
pub const MAX_WORK: usize = 20_000;
/// Times a picture is read for one pixel.
pub const MAX_READS: usize = 64;
/// Numbers typed in one formula: each is a uniform.
pub const MAX_NUMBERS: usize = 256;
/// Loops inside loops.
pub const MAX_LOOPS: usize = 3;
/// Turns of a loop whose length is worked out.
pub const MAX_TURNS: u32 = 64;
/// Values carried from item to item.
pub const MAX_CARRIED: u8 = 16;

#[cfg(test)]
mod tests;
