// SPDX-License-Identifier: AGPL-3.0-or-later

//! A still image or an animated GIF, as a texture.
//!
//! The file is an [`Asset` option](../../../docs/nodes.md#option-kinds), so it reaches the
//! node through the file button and the project's own picker, and the node is handed a path
//! it can open without ever learning where the project is.
//!
//! **The file is [`Stills`]**, decoded off the frame thread, which the Main Input shows its
//! pictures through too. `status` says how many frames have landed in the meantime, a count
//! rather than a fraction, so there is no `progress` to draw a bar with.
//!
//! **Time counts plays of it**, `video`'s rule: at Speed 1, or in Loop mode unplugged, the animation's own pace, one play every length of its delays, and Speed 2 twice
//! as fast; in Loop mode a gear cabled in replaces it, a Ratio Gear at 2 : 1 twice as fast.
//! **Offset** is added, 0 to 1 across the whole animation laid over the frames' own delays, the
//! sum wrapping at the end as a GIF does; a slow wave on it scratches around the playing
//! animation. The frame shown is a function of that sum, so the same sum is the same frame
//! however it was reached, and the node keeps no playhead of its own.

use crate::graph::NodeId;
use crate::graph::PortType::{UniformNumber, VaryingColor};
use crate::nodes::{
    Accepts, Category, CpuDef, CpuNode, Frame, FrameOf, NodeDef, OptionDef, OptionKind, OutputDef,
    OutputKind, TickContext,
};
use crate::video::roll::Roll;
use crate::video::stills::Stills;
use std::path::PathBuf;
use std::sync::Arc;

/// A play a cycle, at the animation's own pace — one over its length, which the node reads
/// off its delays and hands to `TickContext::cycle_at`, and which the graph does not hold
/// (`Timing::clip`).
const TIMING: crate::nodes::Timing = crate::nodes::Timing::periodic(1.0).clip();

pub static DEF: NodeDef = NodeDef {
    slug: "imagegif",
    category: Category::Source,
    icon: "🖼",
    label: "Image/GIF",
    tooltip: "A still image or an animated GIF, as a texture. A GIF plays by its own frame \
              delays times its Speed, or as a gear cabled into Time plays it, and Offset is \
              added to where that is.",
    // A play a cycle, at the animation's own pace, which the node reads off its delays.
    timing: Some(TIMING),
    inputs: crate::nodes::timing::inputs![TIMING;],
    outputs: &[
        OutputDef {
            key: "output",
            label: "Output",
            ty: VaryingColor,
            kind: OutputKind::Texture,
            frame: Some(FrameOf::Texture("output")),
            // The same mapping as the camera and the clip: worldspace into the frame's own
            // [0,1] by its real aspect, v flipped because rows are uploaded top first, and
            // mirrored outward past its own edge by the texture's own wrap mode — which is
            // what silvia asks for here too.
            wgsl: |node, ctx, _func| crate::nodes::framed(node, ctx, "output"),
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "frame",
            label: "Frame",
            ty: UniformNumber,
            kind: OutputKind::Uniform,
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "frames",
            label: "Frames",
            ty: UniformNumber,
            kind: OutputKind::Uniform,
            ..OutputDef::EMPTY
        },
    ],
    options: crate::nodes::timing::options![
        OptionDef {
            key: "file",
            label: "File",
            default: "",
            // An asset reference, like `video`'s: the canvas draws a file button, the project's
            // own pictures are offered first, and swapping one rebuilds no shader because the
            // picture reaches the fragment as a bound texture.
            choices: &[],
            kind: OptionKind::Asset,
            accepts: Accepts::IMAGE,
            ..OptionDef::EMPTY
        },
        crate::nodes::SHOW_PREVIEW,
    ],
    row_headings: crate::nodes::timing::ROW_HEADINGS,
    // The picture itself, on the body, which is the whole of what this node holds: silvia
    // draws the loaded image in the node up to about 320 across, so a row of them reads as a
    // contact sheet. It is the clip node's own region under the clip node's own heading —
    // the same texture the port hands downstream, letterboxed into a 16:9 band.
    regions: &[crate::nodes::Region::Preview("output")],
    cpu: Some(CpuDef {
        create: || Box::new(Picture::new()),
        integrates: false,
        live: false,
    }),
    ..NodeDef::EMPTY
};

struct Picture {
    /// The file `stills` is, so a tick can tell whether it still matches.
    wanted: Option<PathBuf>,
    stills: Option<Stills>,
    roll: Roll,
    /// The frame it shows, which stays until the next is there.
    shown: Option<Arc<Frame>>,
    /// Which frame is showing.
    at: usize,
    /// Where Time and Offset put it, in the GIF's own seconds, for the Debug line.
    seconds: f64,
    /// Published until a real frame arrives, so a sampler always has a texture.
    black: Arc<Frame>,
}

impl Picture {
    fn new() -> Self {
        Self {
            wanted: None,
            stills: None,
            roll: Roll::default(),
            shown: None,
            at: 0,
            seconds: 0.0,
            black: Arc::new(Frame::solid(2, 2, [0, 0, 0, 255])),
        }
    }
}

impl CpuNode for Picture {
    fn reset_in_place(&self) -> bool {
        true
    }

    fn reset(&mut self) {
        self.at = 0;
        self.seconds = 0.0;
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        // The option holds a reference; the project says where that is. This node never
        // learns the project root.
        let file = ctx.path(id, "file");
        if self.wanted != file {
            self.stills = file.clone().map(Stills::open);
            self.shown = None;
            self.wanted = file;
        }
        if let Some(stills) = &mut self.stills {
            stills.poll();
        }

        // Only an animation that has decoded plays, and a still has nowhere to go: plays of
        // it, at its own pace, with Offset added.
        let stills = self.stills.as_ref();
        self.seconds = match stills.and_then(Stills::length) {
            Some(length) => ctx.cycle_at(id, 1.0 / length) * length,
            None => 0.0,
        };
        self.at = stills.map_or(0, |s| s.index_at(self.seconds));
        let count = stills.map_or(0, Stills::count);
        if let Some(stills) = stills
            && let Some(frame) = self.roll.at(stills, self.at)
        {
            self.shown = Some(frame);
        }
        ctx.publish(id, "frame", self.at as f64);
        ctx.publish(id, "frames", count as f64);
        ctx.publish_frame(
            id,
            "output",
            Arc::clone(self.shown.as_ref().unwrap_or(&self.black)),
        );
    }

    fn error(&self) -> Option<String> {
        let why = self.stills.as_ref()?.error().map(str::to_string);
        why.or_else(|| self.roll.fault())
    }

    fn waiting(&self) -> bool {
        self.roll.waiting() || self.stills.as_ref().is_some_and(Stills::decoding)
    }

    fn preparing(&self) -> bool {
        self.waiting()
    }

    /// What it is doing, for the bar on the file button.
    fn status(&self) -> Option<String> {
        self.stills.as_ref()?.status()
    }

    fn debug(&self) -> Option<String> {
        let stills = self.stills.as_ref()?;
        let first = self.shown.as_ref()?;
        Some(format!(
            "imagegif {}x{}, {} frames, at {}, {:.3}s in",
            first.width,
            first.height,
            stills.count(),
            self.at,
            self.seconds,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The option says what it takes, and it is the four formats `image` is built with.
    #[test]
    fn the_file_option_accepts_pictures() {
        let option = DEF.option("file").expect("the asset option");
        assert!(option.is_asset());
        for name in ["a.png", "b.JPG", "c.jpeg", "d.gif", "e.webp"] {
            assert!(option.accepts.matches(name), "{name}");
        }
        for name in ["clip.mp4", "friday.ssw", "notes.txt"] {
            assert!(!option.accepts.matches(name), "{name}");
        }
    }
}
