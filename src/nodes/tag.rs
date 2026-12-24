// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a row of a timeline, or some of its clips, are in the patches: a picture, or how loud a
//! sound is. A cable takes it there.
//!
//! Neither has a CPU half: the timeline's own node says what is on one and how loud the other is
//! (`nodes::timeline`), and the renderer lays the picture together (`render::composite`).
//!
//! A tag is on the timeline's own workspace, which has no canvas, so the library does not offer it
//! and nothing draws it but the pill at the other end of its cable and the row it is of. **It is
//! there while it has a cable**: `Command::Tag` makes it with its first, and the step that takes
//! its last one away, or its row, takes it away too (`app::document`). One of a clip stays where the
//! clip is cut out, so what is pasted back is in it again.

use crate::graph::PortType::UniformNumber;
use crate::nodes::{Category, NodeDef, OutputDef, OutputKind, ValueDef, ValueKind};
use crate::timeline::RowKind;

/// The key what it is of is held under ([`Of`](crate::timeline::tag::Of)).
pub const OF: &str = "of";
pub const FRAME: &str = "frame";
pub const VOLUME: &str = "volume";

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
    tooltip: "How loud a row of a timeline is where the playhead is, 0 to 1.",
    outputs: &[OutputDef {
        key: VOLUME,
        label: "Volume",
        ty: UniformNumber,
        kind: OutputKind::Uniform,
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

/// The tag of rows and clips of this kind, and its port.
pub fn of(kind: RowKind) -> (&'static NodeDef, &'static str) {
    match kind {
        RowKind::Picture => (&TRACK, FRAME),
        RowKind::Sound => (&SOUNDTRACK, VOLUME),
    }
}
