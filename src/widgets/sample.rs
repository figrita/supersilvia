// SPDX-License-Identifier: AGPL-3.0-or-later

//! A sound file along its length: its wave, where it is playing, and the two handles that say which
//! part of it plays.
//!
//! **A click on the wave is a preview**, so a file just dropped is heard with one click: on the
//! speakers and nowhere else, whatever is cabled to the node, until it ends or a second click. The
//! wave and the handles are [`trimmed`]'s.

use super::trimmed::{self, Trimmed};
use super::{RegionDef, RegionEvent, RegionUi, placed};
use crate::graph::Node;
use crate::nodes::cpu::Touch;
use crate::nodes::sound::tape::{END, FILE, INPUT, START};
use crate::ui::canvas;

pub const SAMPLE: RegionDef = RegionDef {
    size: |_: &Node, _| PAD + HEIGHT + WORDS,
    show,
    claims_pointer: true,
    width: Some(canvas::SCOPE_NODE_WIDTH),
    ..RegionDef::EMPTY
};

/// The band's padding round the wave, the wave's own height, and the line under it.
const PAD: f32 = 8.0;
const HEIGHT: f32 = 76.0;
const WORDS: f32 = 18.0;

fn show(r: &mut RegionUi<'_>) -> Vec<RegionEvent> {
    let area = r.rect.shrink(PAD * r.zoom);
    let area = area.with_max_y(area.min.y + HEIGHT * r.zoom);
    let sound = Trimmed {
        sample: r.live.sample,
        playhead: r.live.playhead,
        ends: [START, END],
        empty: if r.source(INPUT).is_some() {
            "Press Rec to record"
        } else {
            "Cable a sound in, or drop one"
        },
    };
    let mut out = Vec::new();
    if sound.is_ready() && r.zoom >= trimmed::LEAST && trimmed::clicked(r, area) {
        out.push(RegionEvent::Touch(Touch::Preview));
    }
    if let Some(grab) = &r.grab {
        out.extend(placed::sound(r, grab, FILE, "this tape"));
    }
    out.extend(trimmed::show(r, area, &sound));
    out
}
