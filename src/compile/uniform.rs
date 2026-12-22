// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where a uniform's value comes from each frame.

use crate::graph::NodeId;

/// The type of a generated uniform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum UniformType {
    Float,
    Int,
    Vec2,
    Vec4,
    /// A list's header, a `vec4f`: its length in `.x`, the largest of a number list's
    /// magnitudes in `.y`, and in `.z` where its items start in the module's one buffer of
    /// them, [`super::wgsl::ITEMS`].
    List,
    Sampler2D,
}

impl UniformType {
    /// Its type as a member of a WGSL module's uniform struct, or `None` for a texture,
    /// which is a binding of its own rather than a member.
    pub fn wgsl(self) -> Option<&'static str> {
        match self {
            Self::Float => Some("f32"),
            Self::Int => Some("i32"),
            Self::Vec2 => Some("vec2f"),
            Self::Vec4 | Self::List => Some("vec4f"),
            Self::Sampler2D => None,
        }
    }
}

/// Who supplies a uniform's value. The renderer walks these once per frame.
///
/// This is the whole reason a parameter edit costs a few bytes of the tick's uniform block
/// rather than a shader rebuild: an unconnected control becomes a uniform with a pointer back to the control.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UniformProvider {
    /// An unconnected input's control value, read from the node each frame.
    Control {
        node: NodeId,
        key: &'static str,
        ty: UniformType,
    },
    /// A texture published by a node's output port, such as an Output's `frame`.
    NodeTexture { node: NodeId, port: &'static str },
    /// A uniform published by a CPU node's output port, read from `Synth::tick`'s results
    /// each frame. The same shape as `Control`: one value, written into the uniform block, and
    /// `ty` says which of the two kinds it is — a `Float` for a uniform number, the `f32` of
    /// the `f64` it was published as, a `Vec4` for a uniform color.
    NodeUniform {
        node: NodeId,
        port: &'static str,
        ty: UniformType,
    },
    /// A number a node published, as a Time reads it: `vec2f(whole, fraction)`, the `f64`'s
    /// whole part wrapped at `phasor::WHOLE_WRAP` and the `f32` of its fraction
    /// (`nodes::phasor::split`) — a gear's Cycles, the Time node's Seconds, an unplugged
    /// Time's ambient reading, or any other number cabled in.
    NodeCount { node: NodeId, port: &'static str },
    /// A list a CPU node published: its header in the uniform block and its items in the
    /// module's storage buffer. A shader reads an item by index, and a length change rebuilds
    /// nothing.
    NodeList { node: NodeId, port: &'static str },
    /// The index of an `OptionKind::Uniform` option's chosen value among its choices.
    ///
    /// What makes a discrete choice cost one integer in the uniform block rather than a
    /// rebuild: the branches
    /// are all in the program and this says which one runs.
    Option { node: NodeId, key: &'static str },
    /// A number typed in a node's formula, by its place among them.
    ///
    /// `code` says which formula: a shader goes on running while its successor links, and the
    /// numbers it reads are its own formula's rather than whatever the node holds by then
    /// (`synth::formulas`).
    Formula {
        node: NodeId,
        code: u64,
        index: usize,
    },
}

impl UniformProvider {
    pub fn ty(&self) -> UniformType {
        match self {
            Self::NodeTexture { .. } => UniformType::Sampler2D,
            Self::Option { .. } => UniformType::Int,
            Self::Formula { .. } => UniformType::Float,
            Self::NodeCount { .. } => UniformType::Vec2,
            Self::NodeList { .. } => UniformType::List,
            // A control and a published uniform each carry their own: both are one value a
            // frame, and the kind — a number or a color — is what decides the WGSL type.
            Self::Control { ty, .. } | Self::NodeUniform { ty, .. } => *ty,
        }
    }
}
