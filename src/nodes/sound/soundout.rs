// SPDX-License-Identifier: AGPL-3.0-or-later

//! Sound Out: what is cabled in goes to the speakers, and into any file that has what is heard.
//!
//! It is to a sound what an Output is to a picture, and any number of them are heard together,
//! held under full where they add up to more ([`crate::audio::limit`]). One whose workspace has no
//! tab sleeps, as every node there does.
//!
//! **It can be a clip on a timeline**, which hears it as loud as the clip is, beside the speakers or in
//! place of them (*Speakers*).
//!
//! **What it plays goes on from it too**, a side to an output, so that a row of a timeline can record it.
//!
//! The meter and the wave under its rows are of what it plays, at its Level.

use super::{End, OUTPUT, Role, input, knob};
use crate::audio::engine::SECOND;
use crate::graph::NodeId;
use crate::nodes::cpu::TraceRing;
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, NodeDef, OptionDef, OptionKind, OutputDef, Region,
    TickContext,
};
use crate::timeline::wave::Loud;

/// Whether it goes to the speakers by itself.
pub const SPEAKERS: &str = "speakers";
pub const RIGHT: &str = "right";
/// What it plays on each side, at its Level: what a row of a timeline records of it.
pub const LEFT_OUT: &str = "leftOut";
pub const RIGHT_OUT: &str = "rightOut";

pub static DEF: NodeDef = NodeDef {
    slug: "soundout",
    category: Category::Sound,
    icon: "🔊",
    label: "Sound Out",
    tooltip: "Plays what is cabled in on the speakers, and puts it in a recording or a render \
              whose Sound is What you hear. With nothing in Right, both sides get Left. On a \
              timeline it is a clip, and is heard as the clip is: a patch plays on from where it \
              is, wherever the playhead jumps to. With Speakers off it is heard there alone. \
              A patch of several voices is held to one level, so one key of it is quieter than \
              the same patch with one voice.",
    inputs: &[
        input("left", "Left"),
        input(RIGHT, "Right"),
        // Half of full, which is quiet enough for whatever a patch turns out to be.
        knob("level", "Level", Control::num(0.5, 0.0, 1.0, 0.01, "")),
    ],
    outputs: &[
        OutputDef {
            key: LEFT_OUT,
            label: "Left Out",
            ..OUTPUT
        },
        OutputDef {
            key: RIGHT_OUT,
            label: "Right Out",
            ..OUTPUT
        },
    ],
    options: &[OptionDef {
        key: SPEAKERS,
        label: "Speakers",
        default: crate::nodes::ON,
        choices: crate::nodes::CHECK_CHOICES,
        kind: OptionKind::Runtime,
        checkbox: true,
        ..OptionDef::EMPTY
    }],
    regions: &[Region::Status, Region::Loud],
    cpu: Some(CpuDef {
        create: || Box::new(SoundOut::default()),
        // How far its meter has fallen is of what it played before.
        integrates: true,
        live: false,
    }),
    sound: Some(Role::Ends(End {
        left: "left",
        right: Some("right"),
        level: Some("level"),
        speaks: true,
    })),
    ..NodeDef::EMPTY
};

/// How much of the wave is drawn, in samples: 20 ms, a few turns of a low note.
const DRAWN: usize = SECOND as usize / 50;

struct SoundOut {
    loud: Loud,
    /// The last few samples it played, both sides as one, as much again as is drawn.
    last: Vec<f32>,
    wave: TraceRing,
    /// Where it is heard.
    said: String,
}

impl Default for SoundOut {
    fn default() -> Self {
        Self {
            loud: Loud::default(),
            last: Vec::new(),
            wave: TraceRing::new(DRAWN as f32 / SECOND as f32),
            said: String::new(),
        }
    }
}

impl CpuNode for SoundOut {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        self.said = said(
            ctx.option(id, SPEAKERS) != crate::nodes::OFF,
            ctx.on_timelines(id),
        );
        let heard = ctx.heard();
        self.loud.hear(heard, heard.len() as f64 / SECOND);
        self.last
            .extend(heard.iter().map(|s| f32::midpoint(s[0], s[1])));
        let old = self.last.len().saturating_sub(DRAWN * 2);
        self.last.drain(..old);
        // From where it last came up through nothing with a whole picture of it left, so a steady
        // note stands still.
        let from = self.last.len().saturating_sub(DRAWN);
        let up = (1..=from)
            .rev()
            .find(|i| self.last[i - 1] < 0.0 && self.last[*i] >= 0.0);
        let from = up.unwrap_or(from);
        self.wave = TraceRing::new(self.wave.span());
        let drawn = self.last[from..].iter().take(DRAWN).enumerate();
        for (i, v) in drawn.step_by(2) {
            self.wave.push(i as f64 / SECOND, *v);
        }
    }

    fn loud(&self) -> Option<Loud> {
        Some(self.loud)
    }

    fn trace(&self) -> Option<&TraceRing> {
        Some(&self.wave)
    }

    fn status(&self) -> Option<String> {
        Some(self.said.clone())
    }

    fn error(&self) -> Option<String> {
        let monitor = crate::audio::Monitor::shared();
        monitor.error().map(|e| format!("no speakers: {e}"))
    }
}

/// Where it is heard: on the speakers by itself, and on so many timelines.
fn said(speaks: bool, timelines: usize) -> String {
    let words = match (speaks, timelines) {
        (true, 0) => "On the speakers",
        (true, _) => "On the speakers and a timeline",
        (false, 0) => "Not heard: Speakers is off",
        (false, _) => "On a timeline only",
    };
    words.to_owned()
}
