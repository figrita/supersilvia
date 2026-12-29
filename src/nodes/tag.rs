// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a row of a timeline, or some of its clips, are in the patches: a picture, a sound or how loud
//! that is, or what captions say. A cable takes it there.
//!
//! None has a CPU half: the timeline's own node says what is on the first, how loud the second is and
//! its samples, and the words of the third (`nodes::timeline`), and the renderer lays the picture together
//! (`render::composite`).
//!
//! A tag is on the timeline's own workspace, which has no canvas, so the library does not offer it
//! and nothing draws it but the pill at the other end of its cable and the row it is of. **It is
//! there while it has a cable**: `Command::Tag` makes it with its first, and the step that takes
//! its last one away, or its row, takes it away too (`app::document`). One of a clip stays where the
//! clip is cut out, so what is pasted back is in it again.

use crate::graph::PortRef;
use crate::graph::PortType::{self, Text, UniformNumber};
use crate::nodes::{Category, NodeDef, OutputDef, OutputKind, ValueDef, ValueKind};
use crate::timeline::tag::Gives;

/// The key what it is of is held under ([`Of`](crate::timeline::tag::Of)).
pub const OF: &str = "of";
pub const FRAME: &str = "frame";
pub const VOLUME: &str = "volume";
pub const SOUND: &str = super::sound::OUTPUT.key;
pub const SAID: &str = "text";

/// Rows of pictures, and clips on them.
pub static TRACK: NodeDef = NodeDef {
    slug: "track",
    category: Category::Source,
    icon: "■",
    label: "Track",
    tooltip: "What is on a row of a timeline, as a picture: those clips placed and faded, over \
              nothing.",
    outputs: &[OutputDef {
        label: "Frame",
        // Its rows are bottom first, as an Output's are.
        ..super::output::FRAME
    }],
    values: VALUES,
    offered: || false,
    ..NodeDef::EMPTY
};

/// Rows of sounds, and clips on them.
pub static SOUNDTRACK: NodeDef = NodeDef {
    slug: "soundtrack",
    category: Category::Control,
    icon: "♪",
    label: "Soundtrack",
    tooltip: "A row of a timeline, as its sound, or as how loud it is where the playhead is, 0 to 1.",
    outputs: &[
        OutputDef {
            key: VOLUME,
            label: "Volume",
            ty: UniformNumber,
            kind: OutputKind::Uniform,
            ..OutputDef::EMPTY
        },
        super::sound::OUTPUT,
    ],
    sound: Some(super::sound::Role::Brings),
    values: VALUES,
    offered: || false,
    ..NodeDef::EMPTY
};

/// Rows of captions.
pub static CAPTIONS: NodeDef = NodeDef {
    slug: "captions",
    category: Category::Text,
    icon: "¶",
    label: "Captions",
    tooltip: "The line of captions that is there where a timeline's playhead is, and nothing \
              between two of them.",
    outputs: &[OutputDef {
        key: SAID,
        label: "Text",
        ty: Text,
        kind: OutputKind::Text,
        ..OutputDef::EMPTY
    }],
    values: VALUES,
    offered: || false,
    ..NodeDef::EMPTY
};

const VALUES: &[ValueDef] = &[ValueDef {
    key: OF,
    label: "",
    kind: ValueKind::Tag,
}];

/// The tag that gives this, and its port for an input of this type. **Sounds are a sound where that is
/// asked for, and how loud they are everywhere else.**
pub fn of(gives: Gives, to: PortType) -> (&'static NodeDef, &'static str) {
    match gives {
        Gives::Loudness if to.is_sound() => (&SOUNDTRACK, SOUND),
        Gives::Picture => (&TRACK, FRAME),
        Gives::Loudness => (&SOUNDTRACK, VOLUME),
        Gives::Words => (&CAPTIONS, SAID),
    }
}

/// Whether this port of a tag is a picture, which is drawn, and not a number or words, which its
/// timeline's node publishes.
pub fn is_drawn(port: PortRef) -> bool {
    port.key == FRAME
}
