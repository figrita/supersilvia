// SPDX-License-Identifier: AGPL-3.0-or-later

//! A Drawbar Organ's face: which organ, its nine drawbars, and its vibrato and percussion under them.
//!
//! **A drawbar is pulled down to be louder**, as on an organ, and is a fader in all else ([`super::faders`]). The
//! number that is just out of the rail is how far it is. Its cap has the color it always had: brown for the two that are
//! under the key, white for the octaves and black for what is between them.

use super::faders::Faders;
use super::synth::{self, CONTROL, labelled, switch};
use super::{RegionDef, RegionEvent, RegionUi};
use crate::graph::{PortRef, PortType};
use crate::nodes::sound::organ::{
    BARS, COMBO, KEYS, MOST, NAMES, NUMBERS, TONEWHEEL, TYPES, presets,
};
use crate::ui::{surface, theme};
use eframe::egui::{Align2, Color32, CornerRadius, Rect, Stroke, StrokeKind, pos2, vec2};

pub const ORGAN: RegionDef = RegionDef {
    size: |_, _| TOP + synth::BAR + SPACE + HIGH + SIDE,
    show,
    claims_pointer: true,
    width: Some(2.0 * SIDE + WIDE),
    takes: None,
};

const SIDE: f32 = 10.0;
const TOP: f32 = 6.0;
const SPACE: f32 = 8.0;

const LANE: f32 = 44.0;
const WIDE: f32 = LANE * BARS as f32;

/// What the drawbars come out of, how far one comes for each step, and the height of a cap.
const RAIL: f32 = 20.0;
const STEP: f32 = 15.0;
const CAP: [f32; 2] = [30.0, 20.0];
const FOOT: f32 = 6.0;
const DRAWN: f32 = RAIL + STEP * MOST + CAP[1] + FOOT;
const HIGH: f32 = DRAWN + 2.0 * (SPACE + CONTROL);

/// How wide the part of one is that has the numbers on it.
const STEM: f32 = 18.0;

const BROWN: Color32 = Color32::from_rgb(0x8a, 0x54, 0x36);
const WHITE: Color32 = Color32::from_rgb(0xe4, 0xe2, 0xdc);
const BLACK: Color32 = Color32::from_rgb(0x1b, 0x1a, 0x1c);
const CAPS: [Color32; BARS] = [
    BROWN, BROWN, WHITE, WHITE, BLACK, WHITE, BLACK, BLACK, WHITE,
];

/// How near a whole step one goes there by itself.
const CATCHES: f32 = 0.2;

fn settled(out: f32) -> f32 {
    let whole = out.round();
    if (out - whole).abs() < CATCHES {
        whole
    } else {
        (out * 10.0).round() / 10.0
    }
}

fn show(r: &mut RegionUi<'_>) -> Vec<RegionEvent> {
    let z = r.zoom;
    let from = r.rect.min + vec2(SIDE, TOP) * z;
    let cell = |x: f32, y: f32, wide: f32, high: f32| {
        Rect::from_min_size(from + vec2(x, y) * z, vec2(wide, high) * z)
    };
    let mut out = Vec::new();
    let now = presets::of(r.node).map_or("", |place| presets::NAMES[place].0);
    let kinds = 210.0;
    out.extend(synth::segments(
        r,
        cell(0.0, 0.0, kinds, synth::BAR),
        "type",
    ));
    let bar = cell(kinds + SPACE, 0.0, WIDE - kinds - SPACE, synth::BAR);
    let mut picked = synth::bar(r, bar, presets::NAMES, now);
    let top = synth::BAR + SPACE;
    if synth::is_browsing(r) {
        let list = cell(0.0, top, WIDE, HIGH);
        picked = synth::presets(r, list, 2, presets::NAMES, now).or(picked);
    } else {
        out.extend(drawbars(r, cell(0.0, top, WIDE, DRAWN)));
        let y = top + DRAWN + SPACE;
        let chosen = r.node.option("type");
        let kind = TYPES.iter().position(|(key, _)| *key == chosen);
        if kind == Some(TONEWHEEL) {
            out.extend(switch(r, cell(0.0, y, WIDE, CONTROL), "scanner", "Vibrato"));
        } else {
            let half = (WIDE - SPACE) / 2.0;
            out.extend(switch(r, cell(0.0, y, half, CONTROL), "vibrato", "Vibrato"));
            if kind == Some(COMBO) {
                let rate = cell(half + SPACE, y, half, CONTROL);
                out.extend(labelled(r, rate, NUMBERS[0].key, NUMBERS[0].label));
            }
        }
        let y = y + CONTROL + SPACE;
        let third = (WIDE - 2.0 * SPACE) / 3.0;
        for (i, (key, words)) in [
            ("percussion", "Percussion"),
            ("strength", "Level"),
            ("decay", "Decay"),
        ]
        .into_iter()
        .enumerate()
        {
            let x = i as f32 * (third + SPACE);
            out.extend(switch(r, cell(x, y, third, CONTROL), key, words));
        }
    }
    if let Some(place) = picked {
        out.push(RegionEvent::Settings(presets::settings(place)));
    }
    out
}

fn drawbars(r: &mut RegionUi<'_>, rect: Rect) -> Vec<RegionEvent> {
    let z = r.zoom;
    let now = KEYS.map(|key| r.number_now(key).clamp(0.0, MOST));
    let lanes: [Rect; BARS] = std::array::from_fn(|i| {
        let left = rect.min.x + i as f32 * LANE * z;
        Rect::from_x_y_ranges(left..=left + LANE * z, rect.y_range())
    });
    // The middle of a cap that is all the way in.
    let first = rect.min.y + (RAIL + CAP[1] / 2.0) * z;
    let caps: [Rect; BARS] = std::array::from_fn(|i| {
        let middle = pos2(lanes[i].center().x, first + now[i] * STEP * z);
        Rect::from_center_size(middle, vec2(CAP[0], CAP[1]) * z)
    });
    let all = Faders {
        row: "",
        keys: &KEYS,
        lanes: &lanes,
        caps: &caps,
        drawn: BARS,
        now: &now,
        at: &|y| (y - first) / (STEP * z),
        range: 0.0..=MOST,
        settles: settled,
    };
    let (events, hot) = all.hand(r);
    let painter = r.ui.painter();
    let radius = CornerRadius::same(theme::RADIUS_SM);
    surface::recessed(painter, rect, radius, r.theme.well(), r.theme.edge());
    for i in 0..BARS {
        bar(r, i, (lanes[i], caps[i]), now[i], hot == Some(i));
    }
    events
}

/// A drawbar: what it comes out of, its numbers and its cap.
fn bar(r: &RegionUi<'_>, i: usize, (lane, cap): (Rect, Rect), now: f32, is_hot: bool) {
    let z = r.zoom;
    let painter = r.ui.painter();
    let rail = lane.min.y + RAIL * z;
    if is_hot {
        let ground = r.theme.bg_hover().gamma_multiply(0.45);
        painter.rect_filled(lane.shrink(z), 0.0, ground);
    }
    let words = if is_hot {
        r.theme.text_primary()
    } else {
        r.theme.text_secondary()
    };
    let name = pos2(lane.center().x, lane.min.y + RAIL / 2.0 * z);
    r.caption(name, Align2::CENTER_CENTER, NAMES[i], words);
    painter.hline(
        lane.x_range(),
        rail,
        Stroke::new(z.max(1.0), r.theme.border_strong()),
    );

    let port = r.theme.port(PortType::UniformNumber);
    let is_cabled = r.source(KEYS[i]).is_some();
    let middle = lane.center().x;
    let stem = Rect::from_x_y_ranges(
        middle - STEM / 2.0 * z..=middle + STEM / 2.0 * z,
        rail..=cap.center().y,
    );
    if is_cabled {
        let line = Stroke::new(1.5 * z, port);
        painter.rect_stroke(stem, 0.0, line, StrokeKind::Inside);
    } else {
        painter.rect_filled(stem, 0.0, r.theme.bg_interactive());
    }
    let ink = if is_cabled {
        port
    } else {
        r.theme.text_primary()
    };
    // They go along with it, so the one that is just out is how far it is.
    for step in 1..=MOST as usize {
        let y = rail + (now - step as f32 + 0.5) * STEP * z;
        if y > rail + 0.45 * STEP * z {
            let at = pos2(middle, y);
            r.caption(at, Align2::CENTER_CENTER, &step.to_string(), ink);
        }
    }
    let round = CornerRadius::same((3.0 * z).clamp(1.0, 8.0) as u8);
    if is_cabled {
        let line = Stroke::new(1.5 * z, port);
        painter.rect(cap, round, r.theme.well(), line, StrokeKind::Inside);
        // A cap is at the middle of its color all the same, so it is known by it.
        painter.rect_filled(cap.shrink(5.0 * z), round, CAPS[i]);
    } else {
        let edge = if is_hot {
            r.theme.text_secondary()
        } else {
            r.theme.border_strong()
        };
        painter.rect(
            cap,
            round,
            CAPS[i],
            Stroke::new(z.max(1.0), edge),
            StrokeKind::Outside,
        );
    }
    if r.learning == Some(KEYS[i]) {
        let ring = Stroke::new(1.5 * z, r.theme.recording());
        painter.rect_stroke(cap.expand(2.0 * z), round, ring, StrokeKind::Outside);
    }
    if let Some(trigger) = r.bindings.trigger_of(PortRef::new(r.id, KEYS[i])) {
        crate::ui::midi_mark(
            r.ui,
            crate::ui::MarkAt::Corner(cap),
            z,
            r.theme,
            &format!("{}{} {}", r.node.def.slug, r.id, KEYS[i]),
            &trigger.label(),
            crate::ui::node_widget::UNBIND_ON_NODE,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawbar_catches_at_a_step() {
        assert_eq!(settled(4.15), 4.0);
        assert_eq!(settled(4.53), 4.5);
        assert_eq!(settled(7.9), 8.0);
    }
}
