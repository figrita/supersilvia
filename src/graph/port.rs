// SPDX-License-Identifier: AGPL-3.0-or-later

//! Port types and the shape of a connection. Pure data.

use crate::graph::NodeId;

/// The port types: seven that carry data on two axes, the event and a list of them, the solid,
/// text, and notes.
///
/// A data port has a [`Kind`] — a number or a color — and a [`Rate`]. `Varying` is one
/// value per pixel, `float f(vec2 uv)` or `vec4 f(vec2 uv)`, meaningful only inside a
/// shader. `Uniform` is one value per frame, held on the CPU and uploaded as a uniform.
/// `List` is any number of values per frame, held on the CPU, its length free to change
/// every frame and to be zero. `Sound` is one value per sample, 48,000 a second, made ahead of
/// the speakers and never in a shader; a number has it and a color does not. `Action` is an
/// event and carries no value, and `ListAction` is events that each say which item they are of.
/// Everything here reads a kind and a rate rather than matching a
/// variant.
///
/// Connections match exactly, with one asymmetry that is physics rather than policy: a
/// uniform may feed a varying input of its own kind, because broadcasting one value across
/// every pixel costs nothing — it is a uniform, which is what an unconnected control already
/// is. The reverse needs a render pass and a readback, and is a node. A uniform feeds a list
/// input of its kind too, as a list of one, and a sound input as a sound that holds still. A
/// sound feeds a sound alone: how loud it is, once a frame, is a node's to say. A list feeds a list,
/// and a sound, which is then as many sounds as it has items (`audio::engine`): a one-value input is
/// offered a node that picks a value out of it (`nodes::bridge`), never a quiet first item.
///
/// An event and a list of them feed each other: a button that takes one event hears any item's, and
/// one that is of no item is of every one.
///
/// `Solid` is a shape in three dimensions: `vec4 f(vec3 p)`, the signed distance to its
/// surface and the color there. It varies over a point rather than a pixel, connects only to
/// another `Solid`, and reaches a picture through a node that marches rays into it.
///
/// `Text` is a string, held on the CPU and published when it changes. It connects only to
/// another `Text`, never reaches a shader, and has no rate: there is no field of words and no
/// list of them. A number becomes text through a node that says how it is written.
///
/// `Notes` is what is being played, a voice an item: the pitch, the gate and the velocity of each
/// ([`NOTES`]), down one cable. It holds nothing of its own. The node it comes from gives those three
/// under these names, with no port of their own, and to the node it goes into it is a cable into each of its inputs of the same names that
/// has none ([`Graph::source_of`](super::Graph::source_of)). It connects only to another `Notes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PortType {
    VaryingNumber,
    VaryingColor,
    UniformNumber,
    UniformColor,
    ListNumber,
    ListColor,
    SoundNumber,
    Action,
    ListAction,
    Solid,
    Text,
    Notes,
}

pub const PITCH: &str = "pitch";
pub const GATE: &str = "gate";
pub const VELOCITY: &str = "velocity";

/// What a `Notes` cable carries: what the node it comes from gives, and the inputs of the node it goes into.
pub const NOTES: [&str; 3] = [PITCH, GATE, VELOCITY];

/// What a port carries, whatever its rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Number,
    Color,
    Event,
    Solid,
    Text,
    Notes,
}

/// How often a data port's value varies: once per pixel, once per frame, once per item of
/// a list each frame, or once per sample of a sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rate {
    Varying,
    Uniform,
    List,
    Sound,
}

impl PortType {
    pub fn kind(self) -> Kind {
        match self {
            Self::VaryingNumber | Self::UniformNumber | Self::ListNumber | Self::SoundNumber => {
                Kind::Number
            }
            Self::VaryingColor | Self::UniformColor | Self::ListColor => Kind::Color,
            Self::Action | Self::ListAction => Kind::Event,
            Self::Solid => Kind::Solid,
            Self::Text => Kind::Text,
            Self::Notes => Kind::Notes,
        }
    }

    /// `None` for a single event, which has no value to vary, for text, which is no value a
    /// shader or a list holds, and for notes, which are three lists. A solid varies, over a point.
    pub fn rate(self) -> Option<Rate> {
        match self {
            Self::VaryingNumber | Self::VaryingColor | Self::Solid => Some(Rate::Varying),
            Self::UniformNumber | Self::UniformColor => Some(Rate::Uniform),
            Self::ListNumber | Self::ListColor | Self::ListAction => Some(Rate::List),
            Self::SoundNumber => Some(Rate::Sound),
            Self::Action | Self::Text | Self::Notes => None,
        }
    }

    pub fn is_varying(self) -> bool {
        self.rate() == Some(Rate::Varying)
    }

    pub fn is_uniform(self) -> bool {
        self.rate() == Some(Rate::Uniform)
    }

    pub fn is_list(self) -> bool {
        self.rate() == Some(Rate::List)
    }

    pub fn is_sound(self) -> bool {
        self.rate() == Some(Rate::Sound)
    }

    /// The same kind at the other rate. An event is one or a list of them. A solid, text and notes are themselves, having no
    /// rate to move between, and so is a color asked for as a sound, which there is none of.
    #[must_use]
    pub fn with_rate(self, rate: Rate) -> Self {
        match (self.kind(), rate) {
            (Kind::Number, Rate::Varying) => Self::VaryingNumber,
            (Kind::Number, Rate::Uniform) => Self::UniformNumber,
            (Kind::Color, Rate::Varying) => Self::VaryingColor,
            (Kind::Color, Rate::Uniform) => Self::UniformColor,
            (Kind::Number, Rate::List) => Self::ListNumber,
            (Kind::Color, Rate::List) => Self::ListColor,
            (Kind::Number, Rate::Sound) => Self::SoundNumber,
            (Kind::Event, Rate::List) => Self::ListAction,
            (Kind::Event, _) => Self::Action,
            (Kind::Solid | Kind::Text | Kind::Notes, _) | (Kind::Color, Rate::Sound) => self,
        }
    }

    /// The type as a person reads it: on a port's hover, in a locator, in an error.
    pub fn name(self) -> &'static str {
        match self {
            Self::VaryingNumber => "varying number",
            Self::VaryingColor => "varying color",
            Self::UniformNumber => "uniform number",
            Self::UniformColor => "uniform color",
            Self::ListNumber => "number list",
            Self::ListColor => "color list",
            Self::SoundNumber => "sound",
            Self::Action => "action",
            Self::ListAction => "action list",
            Self::Solid => "solid",
            Self::Text => "text",
            Self::Notes => "notes",
        }
    }

    /// A function of a point in three dimensions rather than of a pixel.
    pub fn is_solid(self) -> bool {
        self == Self::Solid
    }

    /// An event, or a list of them.
    pub fn is_event(self) -> bool {
        self.kind() == Kind::Event
    }

    /// A string.
    pub fn is_text(self) -> bool {
        self == Self::Text
    }

    /// What is played: [`NOTES`].
    pub fn is_notes(self) -> bool {
        self == Self::Notes
    }

    /// Data ports carry a value. Action ports carry an event on the CPU and obey different
    /// connection rules: many-to-many, and no cycle check.
    pub fn is_data(self) -> bool {
        !self.is_event()
    }

    /// Ports whose value lives on the CPU rather than in a shader.
    pub fn is_cpu(self) -> bool {
        matches!(self, Self::Text | Self::Notes)
            || self.is_uniform()
            || self.is_list()
            || self.is_sound()
            || !self.is_data()
    }

    /// May an output of this type feed an input of `to`?
    ///
    /// A uniform feeds an input of its own kind at any rate: one value broadcast over every
    /// pixel, a list of one, or a sound that holds still. An event feeds a list of them and the
    /// other way round. A list of numbers feeds a sound, an item to each voice.
    pub fn feeds(self, to: Self) -> bool {
        self == to
            || (self.kind() == to.kind() && (self.is_uniform() || self.is_event()))
            || (self == Self::ListNumber && to.is_sound())
    }
}

/// One port on a node kind, as far as the graph is concerned. Labels, controls and code
/// generation live with the node definition; the graph only needs identity, type, and
/// whether reading it crosses a frame boundary.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortDef {
    pub key: &'static str,
    pub ty: PortType,
    /// True when consuming this output samples a texture rather than recursing into the
    /// producer, or reads a uniform number the node's CPU half already published a frame
    /// after the shader measured it. Every `OutputKind::Texture` output is one: an Output's
    /// published `frame`, and a camera's or a clip's published capture. So is a tap's, a
    /// sample's and an `autoexposure`'s `UniformNumber` output, and a Last Frame's, by
    /// `OutputDef::delayed`.
    ///
    /// The name says *previous frame*, literally true of an Output's `frame` and of a
    /// measurement's reading, and figuratively true of a camera's, whose texture is the
    /// newest frame it has. For a `Texture` port the flag decides termination: the compiler
    /// does not descend through one, it samples a texture binding instead, which is why a
    /// loop through one terminates and is legal where an immediate loop is not. A
    /// `UniformNumber` output is never descended into either way — the compiler resolves it
    /// to a uniform before a generator could run — so there the flag decides only the
    /// cycle check: a loop through one is feedback rather than recursion. §2b: cycles through
    /// a frame port *are* feedback, and a delayed uniform number's read the same way.
    pub delayed: bool,
    /// True for a port whose **effective** type is whatever the graph around it makes it,
    /// rather than its declaration. `ty` on this instance is that answer, recomputed by
    /// `Graph` on every structural change.
    ///
    /// A dual node runs at one of four rates, and of uniform < list < varying the
    /// highest any of its dual inputs brings is its mode: **uniform** while every one resolves
    /// to a uniform number, **list** while one carries a list and none a field, and
    /// **varying** while one carries a field. Its dual outputs are the declared kind at that
    /// rate. Its dual inputs are `ListNumber` in list mode and their declaration in varying
    /// mode; in uniform mode they are `UniformNumber` while the node is *pinned* against a
    /// field — a flip would leave a field where something reads a uniform number or a list —
    /// and their declaration otherwise, because a `VaryingNumber` landing on a pinned one is
    /// refused, and the type a port draws is the type a cable may bring. A list and a field
    /// into one node at once is refused, since the node cannot be both.
    ///
    /// A port may be both: a Last Frame's output is a list while a list is cabled into it, and
    /// last frame's either way. A loop through one carries its type round with it, which
    /// `Graph` settles from one number up.
    ///
    /// **Sound** is a mode above list and never at once with a field: a sound cabled into any dual
    /// input makes the whole node one that runs at every sample, and a list beside it gives each
    /// voice an item. A node takes one where all of it can ([`crate::nodes::NodeDef::sounds`]).
    ///
    /// The second bit `nodes/` hands the graph beside `delayed`, and it comes from
    /// `OutputDef::eval` — the formula a `tick` can evaluate — or `OutputDef::gathers`, so
    /// nothing here matches on a slug to find one. `graph/` needs it for three questions:
    /// which outputs to recompute, which inputs to pin, and which refusal a file may settle
    /// rather than obey. See `docs/nodes.md#dual-outputs`.
    pub dual: bool,
    /// Whether a list may land here while `ty` alone would refuse it. On a number of a node made to
    /// sound it always may, an item to each voice. On a dual input: the
    /// node is in uniform or varying mode, no other of its inputs brings a field, and a flip to
    /// a list would leave no list where a one-value input reads it. That one is written by
    /// `Graph` beside `ty`.
    pub takes_list: bool,
    /// The same for a sound.
    pub takes_sound: bool,
    /// A sound goes in here and nothing else of its kind does: an input that has no knob, where a
    /// number would be a sound that holds still, which nobody hears.
    pub sound_only: bool,
}

impl PortDef {
    /// Whether what carries this goes in here: where the types feed, and where a list or a sound
    /// meets an input that takes one.
    pub fn takes(&self, from: PortType) -> bool {
        self.lands(from) && (from.is_sound() || !self.sound_only)
    }

    /// [`Self::takes`], with a number let into an input of sounds alone: what a cable that is there
    /// already is held to, since the node it comes from may be a sound again.
    pub(super) fn lands(&self, from: PortType) -> bool {
        from.feeds(self.ty)
            || (from == PortType::ListNumber && self.takes_list)
            || (from == PortType::SoundNumber && self.dual && self.takes_sound)
    }

    pub const fn new(key: &'static str, ty: PortType) -> Self {
        Self {
            key,
            ty,
            delayed: false,
            dual: false,
            takes_list: false,
            takes_sound: false,
            sound_only: false,
        }
    }

    /// A port whose value is last frame's.
    pub const fn delayed(key: &'static str, ty: PortType) -> Self {
        Self {
            key,
            ty,
            delayed: true,
            dual: false,
            takes_list: false,
            takes_sound: false,
            sound_only: false,
        }
    }

    /// A port whose type is decided by the graph rather than by its own declaration. `ty` is
    /// the declared one until `Graph` works the effective one out.
    pub const fn dual(key: &'static str, ty: PortType) -> Self {
        Self {
            key,
            ty,
            delayed: false,
            dual: true,
            takes_list: false,
            takes_sound: false,
            sound_only: false,
        }
    }
}

/// A specific port on a specific node instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PortRef {
    pub node: NodeId,
    pub key: &'static str,
}

impl PortRef {
    pub const fn new(node: NodeId, key: &'static str) -> Self {
        Self { node, key }
    }
}

/// A directed edge: an output port feeding an input port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Connection {
    pub from: PortRef,
    pub to: PortRef,
}

/// Why a connection was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectError {
    NoSuchNode(NodeId),
    /// The port key does not exist on that node, or exists in the other direction.
    NoSuchPort(PortRef),
    /// Both ports are data but the output cannot feed the input. `UniformNumber` into
    /// `VaryingNumber` is the one pairing of different types that can.
    ///
    /// A pinned dual node's input *is* `UniformNumber`, so a field dropped on one is this
    /// and not a rule of its own: the port says what it takes before a hand drags anything
    /// at it.
    TypeMismatch {
        from: PortType,
        to: PortType,
    },
    /// One side is an action port and the other is not.
    ActionMismatch {
        from: PortType,
        to: PortType,
    },
    /// A node cannot feed itself.
    SelfConnection(NodeId),
    /// The edge would close a loop in the data graph.
    WouldCycle {
        from: NodeId,
        to: NodeId,
    },
    /// The input is the time row its node's mode puts away — a Time while the node runs free,
    /// a Speed while it loops — which has no row to land on (`nodes::is_inactive`).
    Inactive(PortRef),
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoSuchNode(id) => write!(f, "no such node: {id:?}"),
            Self::NoSuchPort(p) => write!(f, "no such port: {:?}.{}", p.node, p.key),
            Self::TypeMismatch { from, to } => {
                write!(f, "type mismatch: {from:?} output into {to:?} input")
            }
            Self::ActionMismatch { from, to } => {
                write!(
                    f,
                    "action ports only connect to action ports: {from:?} into {to:?}"
                )
            }
            Self::SelfConnection(id) => write!(f, "node {id:?} cannot connect to itself"),
            Self::WouldCycle { from, to } => {
                write!(f, "connecting {from:?} into {to:?} would create a cycle")
            }
            Self::Inactive(p) => write!(
                f,
                "{:?}.{} is put away by the node's time mode",
                p.node, p.key
            ),
        }
    }
}

impl std::error::Error for ConnectError {}

#[cfg(test)]
mod tests {
    use super::*;

    /// An event and a list of them are one kind at two rates, carry no value, and feed each other
    /// and nothing else.
    #[test]
    fn a_list_of_events_is_events() {
        let (one, list) = (PortType::Action, PortType::ListAction);
        assert_eq!(one.with_rate(Rate::List), list);
        assert_eq!(list.with_rate(Rate::Uniform), one);
        assert!(list.is_event() && list.is_list() && !list.is_data());
        assert!(one.feeds(list) && list.feeds(one) && list.feeds(list));
        for other in [PortType::ListNumber, PortType::SoundNumber] {
            assert!(!list.feeds(other) && !other.feeds(list));
        }
    }
}
