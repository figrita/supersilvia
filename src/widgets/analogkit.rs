// SPDX-License-Identifier: AGPL-3.0-or-later

//! An Analog Kit's face: a bar of steps, a line for the accents and one a drum, with the drum's name
//! at one end and its level at the other, and under them the rest of what the picked drum is set
//! to.
//!
//! **Pressing a name plays the drum and picks it**, as a [pad](super::pads) does, and with `Alt` it
//! learns. Which one is picked is the editor's and is not saved.
//!
//! The cells are the Step Sequencer's, and so is a click on one. Every control of a drum has a place of
//! its own, which is empty on a drum that has none, so nothing moves as another is picked.

use super::synth::{self, CONTROL, labelled, segments, switch};
use super::{RegionDef, RegionEvent, RegionUi, pads, steps};
use crate::graph::{PortType, Value};
use crate::nodes::cpu::Touch;
use crate::nodes::sequencer::Play;
use crate::nodes::sound::analogkit::{
    self as drums, ACCENT, KEYS, LANES, LEVEL, PATTERN, PLAYS, STEPS, patterns,
};
use crate::ui::{number, theme};
use eframe::egui::{
    Align2, CursorIcon, FontId, Id, Pos2, Rect, Sense, Stroke, WidgetInfo, WidgetType, pos2, vec2,
};

pub const ANALOG_KIT: RegionDef = RegionDef {
    size: |_, _| TOP + synth::BAR + SPACE + GRID + SPACE + CONTROL + SIDE,
    show,
    claims_pointer: true,
    width: Some(2.0 * SIDE + WIDE),
    takes: None,
};

/// Between the body's edge and what is drawn, between two parts, and between two controls.
const SIDE: f32 = 10.0;
const TOP: f32 = 6.0;
const SPACE: f32 = 8.0;
const GAP: f32 = 4.0;

/// A line: a drum's name, its steps with a little more between two beats, and its level.
const LINE: f32 = number::HEIGHT + 2.0;
const GRID: f32 = LINE * LANES as f32 - 2.0;
const NAME: f32 = 82.0;
const CELL: f32 = 18.0;
const STEP: f32 = CELL + 4.0;
const BEAT: f32 = 4.0;
const CELLS: f32 = STEP * STEPS as f32 + BEAT * 3.0 - 4.0;
const NUMBER: f32 = 72.0;
const WIDE: f32 = NAME + SPACE + CELLS + SPACE + NUMBER;

fn at(left: f32, top: f32, wide: f32, high: f32, z: f32, from: Pos2) -> Rect {
    Rect::from_min_size(from + vec2(left, top) * z, vec2(wide, high) * z)
}

fn show(r: &mut RegionUi<'_>) -> Vec<RegionEvent> {
    let z = r.zoom;
    let from = r.rect.min + vec2(SIDE, TOP) * z;
    let cells = r.node.values.get(PATTERN);
    let now = patterns::named(cells).map_or("", |preset| patterns::NAMES[preset].0);
    let mut out = Vec::new();

    let (plays, clear) = (76.0, 52.0);
    let bar = at(
        0.0,
        0.0,
        WIDE - plays - clear - 2.0 * GAP,
        synth::BAR,
        z,
        from,
    );
    let mut picked = synth::bar(r, bar, patterns::NAMES, now);
    let line = (synth::BAR - number::HEIGHT) * 0.5;
    let slot = at(
        WIDE - plays - clear - GAP,
        line,
        plays,
        number::HEIGHT,
        z,
        from,
    );
    out.extend(segments(r, slot, PLAYS));
    let button = at(WIDE - clear, 0.0, clear, synth::BAR, z, from);
    if super::button(r, button, "Clear", "clear") {
        out.push(RegionEvent::Value {
            key: PATTERN,
            value: Value::grid(LANES, STEPS, |_, _| false),
        });
    }

    let under = from + vec2(0.0, synth::BAR + SPACE) * z;
    let memory = Id::new(("picked drum", r.id));
    let mut drum = r.ui.data(|d| d.get_temp::<usize>(memory)).unwrap_or(0);
    if synth::is_browsing(r) {
        let list = at(0.0, 0.0, WIDE, GRID, z, under);
        picked = synth::presets(r, list, 2, patterns::NAMES, now).or(picked);
    } else {
        for lane in 0..LANES {
            let from = under + vec2(0.0, lane as f32 * LINE) * z;
            out.extend(steps_of(r, from, lane));
            let name = at(0.0, 0.0, NAME, number::HEIGHT, z, from);
            let Some(of) = lane.checked_sub(1) else {
                out.extend(accent(r, name));
                continue;
            };
            let (is_new, events) = one(r, name, of, of == drum);
            out.extend(events);
            if is_new {
                drum = of;
                r.ui.data_mut(|d| d.insert_temp(memory, of));
            }
            let level = at(WIDE - NUMBER, 0.0, NUMBER, number::HEIGHT, z, from);
            out.extend(r.number(level, KEYS[of].numbers[LEVEL]));
        }
    }
    let foot = under + vec2(0.0, GRID + SPACE) * z;
    out.extend(settings(r, foot, drum));
    if let Some(preset) = picked {
        out.push(RegionEvent::Value {
            key: PATTERN,
            value: patterns::value(preset),
        });
    }
    out
}

/// What a drum's cells are called, and the accents'.
fn lane_name(lane: usize) -> &'static str {
    lane.checked_sub(1).map_or(ACCENT, |drum| KEYS[drum].play)
}

/// The steps of one lane.
fn steps_of(r: &mut RegionUi<'_>, from: Pos2, lane: usize) -> Vec<RegionEvent> {
    let z = r.zoom;
    let pattern = r.node.values.get(PATTERN);
    let is_lit = |l: usize, s: usize| pattern.is_some_and(|p| p.lit(l, s));
    let playhead = r.live.playhead.map(|step| step as usize);
    let mut out = Vec::new();
    for step in 0..STEPS {
        let left = NAME + SPACE + step as f32 * STEP + (step / 4) as f32 * BEAT;
        let top = (number::HEIGHT - CELL) * 0.5;
        let cell = at(left, top, CELL, CELL, z, from);
        let on = is_lit(lane, step);
        let name = r.name(&format!("{}.step{}", lane_name(lane), step + 1));
        let id = r.ui.id().with(("cell", &name));
        let response = r.ui.interact(cell, id, Sense::click());
        response.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, true, on, &name));
        crate::ui::cursor(&response, CursorIcon::PointingHand);
        let has = if on { Play::Lit } else { Play::Rest };
        steps::paint_cell(r, cell, step as u32, has, playhead == Some(step));
        if response.clicked() {
            let turned = |l, s| is_lit(l, s) != ((l, s) == (lane, step));
            out.push(RegionEvent::Value {
                key: PATTERN,
                value: Value::grid(LANES, STEPS, turned),
            });
        }
    }
    out
}

/// The button of Accent: while it is down, what is hit is hit harder.
fn accent(r: &mut RegionUi<'_>, rect: Rect) -> Vec<RegionEvent> {
    let name = r.name(ACCENT);
    let pressed = pads::press(r, rect, ACCENT, &name);
    let lit = f32::from(u8::from(pressed.is_held));
    face(r, rect, "Accent", lit, false, pressed.response.hovered());
    pads::learnt(r, rect, ACCENT, &name);
    pressed.events
}

/// The name of a drum, which plays it, and whether a hand has just gone down on it.
fn one(r: &mut RegionUi<'_>, rect: Rect, drum: usize, is_picked: bool) -> (bool, Vec<RegionEvent>) {
    let keys = &KEYS[drum];
    let name = r.name(&format!("{} pad", keys.play));
    let mut pressed = pads::press(r, rect, keys.play, &name);
    if pressed.is_held && pressed.is_new && !pads::is_cabled(r) {
        pressed.events.push(RegionEvent::Touch(Touch::Hit {
            press: keys.play,
            left: drums::heard_on(r.node.option(keys.out)),
            right: None,
        }));
    }
    let live = r.live.pads.and_then(|pads| pads.get(drum));
    let lit = if pressed.is_held {
        1.0
    } else {
        live.map_or(0.0, |pad| pad.lit)
    };
    let hovered = pressed.response.hovered();
    face(r, rect, keys.label, lit, is_picked, hovered);
    pads::learnt(r, rect, keys.play, &name);
    (pressed.is_new, pressed.events)
}

/// A name on its ground, lit as it is hit.
fn face(r: &RegionUi<'_>, rect: Rect, words: &str, lit: f32, is_picked: bool, is_hot: bool) {
    let z = r.zoom;
    let ground = if is_hot {
        r.theme.bg_hover()
    } else {
        r.theme.bg_interactive()
    };
    let edge = if is_picked {
        r.theme.accent()
    } else {
        r.theme.edge()
    };
    let action = r.theme.port(PortType::Action);
    let painter = r.ui.painter();
    let ground = ground.lerp_to_gamma(action, lit);
    crate::ui::field(painter, rect, ground, None, edge);
    let ink = if lit > 0.5 {
        r.theme.bg_sunken()
    } else {
        r.theme.text_primary()
    };
    let font = FontId::proportional(theme::font_size(theme::FONT_TINY, z));
    let left = rect.left_center() + vec2(7.0 * z, 0.0);
    painter.text(left, Align2::LEFT_CENTER, words, font, ink);
}

/// What the picked drum is set to beside its level.
fn settings(r: &mut RegionUi<'_>, from: Pos2, drum: usize) -> Vec<RegionEvent> {
    let z = r.zoom;
    let keys = &KEYS[drum];
    let y = from.y - SPACE * 0.5 * z;
    let stroke = Stroke::new(z.max(1.0), r.theme.border_subtle());
    r.ui.painter().hline(from.x..=from.x + WIDE * z, y, stroke);
    let name = pos2(from.x, from.y + (CONTROL - number::HEIGHT * 0.5) * z);
    r.caption(
        name,
        Align2::LEFT_CENTER,
        keys.label,
        r.theme.text_primary(),
    );
    let left = NAME + SPACE;
    let wide = (WIDE - left - 4.0 * GAP) / 5.0;
    let cell = |i: usize| at(left + i as f32 * (wide + GAP), 0.0, wide, CONTROL, z, from);
    let mut out = Vec::new();
    for (i, key, words) in [
        (0, Some(keys.numbers[drums::TUNE]), "Tune"),
        (1, Some(keys.numbers[drums::DECAY]), "Decay"),
        (2, keys.tone, "Tone"),
        (3, keys.snappy, "Snappy"),
    ] {
        if let Some(key) = key {
            out.extend(labelled(r, cell(i), key, words));
        }
    }
    out.extend(switch(r, cell(4), keys.out, "Out"));
    out
}
