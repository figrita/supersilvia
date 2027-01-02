// SPDX-License-Identifier: AGPL-3.0-or-later

//! A Slicer's face: its steps, which a hand draws across, and the shape of each as it is heard. Under them the
//! pitch and the filter of each, drawn the same way.
//!
//! **The line is not a picture of the steps but what opens the sound**: it is drawn from the function the
//! sound is made by ([`Shape::at`]), with Length, Attack, Release and Swing as they are this frame.

use super::faders::Faders;
use super::polymini::{at, fill, ground};
use super::synth::{self, CONTROL, labelled, switch};
use super::{RegionDef, RegionEvent, RegionUi};
use crate::graph::PortType;
use crate::nodes::sound::slicer::{
    self, ATTACK, FILTERS, LENGTH, LEVELS, LONG, LOUDEST, OCTAVE, PITCHES, PRESETS, RELEASE, SIZE,
    STEPS, SWING, Shape, TIES,
};
use crate::ui::{number, theme};
use eframe::egui::{
    Align2, CornerRadius, CursorIcon, FontId, Painter, Pos2, Rect, Sense, Shape as Drawn, Stroke,
    StrokeKind, WidgetInfo, WidgetType, pos2, vec2,
};

pub const SLICER: RegionDef = RegionDef {
    size: |_, _| TOP + HIGH + SIDE,
    show,
    claims_pointer: true,
    width: Some(2.0 * SIDE + WIDE),
    takes: None,
};

const SIDE: f32 = 10.0;
const TOP: f32 = 6.0;
const SPACE: f32 = 8.0;

const STEP: f32 = 26.0;
const WIDE: f32 = STEP * STEPS as f32;
/// How high a step is that is all the way up, and the steps' height, with room over it for one that strikes.
const WHOLE: f32 = 92.0;
const FIELD: f32 = WHOLE * LOUDEST as f32 + 4.0;
const TIE: f32 = 14.0;

const FIELD_AT: f32 = synth::BAR + SPACE;
const TIES_AT: f32 = FIELD_AT + FIELD + 4.0;
/// The words over each of the two rows under the steps, and how high each is.
const WORDS: f32 = 14.0;
const PITCH: f32 = 76.0;
const FILTER: f32 = 44.0;
const PITCH_AT: f32 = TIES_AT + TIE + SPACE + WORDS;
const FILTER_AT: f32 = PITCH_AT + PITCH + SPACE + WORDS;
const FOOT_AT: f32 = FILTER_AT + FILTER + SPACE;
const HIGH: f32 = FOOT_AT + CONTROL;

/// How many places of the line there are to a step.
const FINE: usize = 24;

fn show(r: &mut RegionUi<'_>) -> Vec<RegionEvent> {
    let z = r.zoom;
    let from = r.rect.min + vec2(SIDE, TOP) * z;
    let now = slicer::preset_of(r.node).map_or("", |place| PRESETS[place].0);
    let bar = at(0.0, 0.0, WIDE, synth::BAR, z, from);
    let mut picked = synth::bar(r, bar, PRESETS, now);
    let mut out = Vec::new();
    if synth::is_browsing(r) {
        let list = at(0.0, FIELD_AT, WIDE, HIGH - FIELD_AT, z, from);
        picked = synth::presets(r, list, 3, PRESETS, now).or(picked);
    } else {
        let field = at(0.0, FIELD_AT, WIDE, FIELD, z, from);
        out.extend(steps(r, field));
        out.extend(ties(r, at(0.0, TIES_AT, WIDE, TIE, z, from)));
        for (row, top, high) in [(&PITCHED, PITCH_AT, PITCH), (&FILTERED, FILTER_AT, FILTER)] {
            let words = at(0.0, top - WORDS, WIDE, WORDS, z, from);
            let ink = r.theme.text_secondary();
            r.caption(words.left_top(), Align2::LEFT_TOP, row.words, ink);
            out.extend(offsets(r, row, at(0.0, top, WIDE, high, z, from)));
        }
        out.extend(foot(r, from + vec2(0.0, FOOT_AT) * z));
    }
    if let Some(place) = picked {
        out.push(RegionEvent::Settings(slicer::settings(place)));
    }
    out
}

/// A hundredth, and all the way where it is nearly there.
fn settled(high: f32) -> f32 {
    match high {
        ..0.04 => 0.0,
        0.97.. => 1.0,
        _ => (high * 100.0).round() / 100.0,
    }
}

/// Where each step is in a row.
fn lanes(row: Rect) -> [Rect; STEPS] {
    let wide = row.width() / STEPS as f32;
    std::array::from_fn(|i| {
        let left = row.min.x + i as f32 * wide;
        Rect::from_x_y_ranges(left..=left + wide, row.y_range())
    })
}

/// A row of numbers that are over 0 or under it, one a step.
struct Row {
    name: &'static str,
    words: &'static str,
    keys: [&'static str; STEPS],
    most: f32,
    settles: fn(f32) -> f32,
    says: fn(f32) -> String,
}

static PITCHED: Row = Row {
    name: "pitch",
    words: "Pitch",
    keys: PITCHES,
    most: OCTAVE,
    settles: f32::round,
    says: |v| format!("{v:+.0}"),
};
static FILTERED: Row = Row {
    name: "filter",
    words: "Filter: down takes the highs, up the lows",
    keys: FILTERS,
    most: 1.0,
    settles: |v| {
        if v.abs() < 0.06 {
            0.0
        } else {
            (v * 100.0).round() / 100.0
        }
    },
    says: |_| String::new(),
};

fn offsets(r: &mut RegionUi<'_>, row: &Row, field: Rect) -> Vec<RegionEvent> {
    let z = r.zoom;
    let now = row.keys.map(|key| r.node.number(key));
    let lanes = lanes(field);
    let middle = field.center().y;
    let way = field.height() / 2.0 - 4.0 * z;
    let faders = Faders {
        row: row.name,
        keys: &row.keys,
        lanes: &lanes,
        caps: &[Rect::NOTHING; STEPS],
        drawn: STEPS,
        now: &now,
        at: &|y| (middle - y) / way * row.most,
        range: -row.most..=row.most,
        settles: row.settles,
    };
    let (events, hot) = faders.hand(r);
    ground(r, field);
    let painter =
        r.ui.painter()
            .with_clip_rect(field.intersect(r.ui.clip_rect()));
    if let Some(hot) = hot {
        painter.rect_filled(lanes[hot], 0.0, r.theme.bg_hover().gamma_multiply(0.45));
    }
    lines(r, &painter, &lanes);
    let rest = Stroke::new(z.max(1.0), r.theme.border_normal());
    painter.hline(field.x_range(), middle, rest);
    let long = slicer::long(r.node);
    let ink = r.theme.port(PortType::SoundNumber);
    for (i, lane) in lanes.iter().enumerate() {
        // What a step that is silent is set to is not heard.
        let is_heard = i < long && r.node.number(LEVELS[i]) > 0.0;
        let ink = ink.gamma_multiply(if is_heard { 1.0 } else { 0.3 });
        let y = middle - now[i] / row.most * way;
        let bar = Rect::from_two_pos(pos2(lane.min.x + z, middle), pos2(lane.max.x - z, y));
        painter.rect_filled(bar, 0.0, ink.gamma_multiply(0.3));
        painter.hline(bar.x_range(), y, Stroke::new(2.0 * z, ink));
        if now[i] != 0.0 {
            // On the other side of the middle from the bar, where there is always room.
            let (end, side) = if now[i] > 0.0 {
                (middle + 2.0 * z, Align2::CENTER_TOP)
            } else {
                (middle - 2.0 * z, Align2::CENTER_BOTTOM)
            };
            let says = (row.says)(now[i]);
            let font = FontId::proportional(theme::font_size(theme::FONT_TINY, z));
            painter.text(
                pos2(lane.center().x, end),
                side,
                says,
                font,
                r.theme.text_secondary(),
            );
        }
    }
    past(r, &painter, field, &lanes);
    playhead(r, &painter, field);
    events
}

/// A line at every step. That at a beat is the stronger one, and a bar is four of them.
fn lines(r: &RegionUi<'_>, painter: &Painter, lanes: &[Rect; STEPS]) {
    let beat = (slicer::in_a_bar(r.node.option(SIZE)) / 4) as usize;
    for (i, lane) in lanes.iter().enumerate().skip(1) {
        let ink = if i.is_multiple_of(beat) {
            r.theme.border_normal()
        } else {
            r.theme.border_subtle()
        };
        let stroke = Stroke::new(r.zoom.max(1.0), ink);
        painter.vline(lane.min.x, lane.y_range(), stroke);
    }
}

/// The steps the pattern does not get to, dimmed.
fn past(r: &RegionUi<'_>, painter: &Painter, field: Rect, lanes: &[Rect; STEPS]) {
    let long = slicer::long(r.node);
    if long < STEPS {
        let past = field.with_min_x(lanes[long].min.x);
        painter.rect_filled(past, 0.0, r.theme.well().gamma_multiply(0.5));
    }
}

fn playhead(r: &RegionUi<'_>, painter: &Painter, field: Rect) {
    if let Some(at) = r.live.playhead {
        let x = field.min.x + at * field.width() / STEPS as f32;
        let ink = Stroke::new(1.5 * r.zoom, r.theme.accent());
        painter.vline(x, field.y_range(), ink);
    }
}

fn steps(r: &mut RegionUi<'_>, field: Rect) -> Vec<RegionEvent> {
    let z = r.zoom;
    let levels = LEVELS.map(|key| r.node.number(key));
    let lanes = lanes(field);
    let way = WHOLE * z;
    let faders = Faders {
        row: "level",
        keys: &LEVELS,
        lanes: &lanes,
        // A step has no cap: it comes to the pointer wherever it is pressed.
        caps: &[Rect::NOTHING; STEPS],
        drawn: STEPS,
        now: &levels,
        at: &|y| (field.max.y - y) / way,
        range: 0.0..=1.0,
        settles: settled,
    };
    let (events, hot) = faders.hand(r);
    draw(r, field, (&lanes, &levels), hot);
    events
}

fn draw(
    r: &RegionUi<'_>,
    field: Rect,
    (lanes, levels): (&[Rect; STEPS], &[f32; STEPS]),
    hot: Option<usize>,
) {
    let z = r.zoom;
    ground(r, field);
    let long = slicer::long(r.node);
    let painter =
        r.ui.painter()
            .with_clip_rect(field.intersect(r.ui.clip_rect()));
    let wide = lanes[0].width();
    let way = WHOLE * z;
    let y = |high: f32| field.max.y - high * way;
    if let Some(hot) = hot {
        let ground = r.theme.bg_hover().gamma_multiply(0.45);
        painter.rect_filled(lanes[hot], 0.0, ground);
    }
    lines(r, &painter, lanes);
    // As loud as it came.
    let rest = Stroke::new(z.max(1.0), r.theme.border_subtle());
    painter.hline(field.x_range(), y(1.0), rest);
    let ink = r.theme.port(PortType::SoundNumber);
    for (i, lane) in lanes.iter().enumerate() {
        let (bar, line) = if i < long { (0.12, 0.55) } else { (0.05, 0.2) };
        let bar_at = lane.shrink2(vec2(z, 0.0)).with_min_y(y(levels[i]));
        painter.rect_filled(bar_at, 0.0, ink.gamma_multiply(bar));
        let stroke = Stroke::new(1.5 * z, ink.gamma_multiply(line));
        painter.hline(bar_at.x_range(), y(levels[i]) - 0.75 * z, stroke);
    }
    let shape = Shape {
        long,
        length: f64::from(r.number_now(LENGTH)),
        attack: f64::from(r.number_now(ATTACK)),
        release: f64::from(r.number_now(RELEASE)),
        swing: slicer::swung(f64::from(r.number_now(SWING))),
    };
    let ties = TIES.map(|key| r.node.number(key) > 0.5);
    let line: Vec<Pos2> = (0..=long * FINE)
        .map(|i| {
            // The last place is the end of the last step, and not the first of the next round.
            let at = (i as f64 / FINE as f64).min(long as f64 - 1e-6);
            let open = shape.at(at, |i| f64::from(levels[i]), |i| ties[i]);
            pos2(field.min.x + at as f32 * wide, y(open as f32))
        })
        .collect();
    fill(&painter, &line, field.max.y, ink.gamma_multiply(0.3));
    painter.add(Drawn::line(line, Stroke::new(1.5 * z, ink)));
    past(r, &painter, field, lanes);
    playhead(r, &painter, field);
}

/// A switch under each step that ties it to the one before.
fn ties(r: &mut RegionUi<'_>, row: Rect) -> Vec<RegionEvent> {
    let z = r.zoom;
    let wide = row.width() / STEPS as f32;
    let long = slicer::long(r.node);
    let mut out = Vec::new();
    for (i, key) in TIES.into_iter().enumerate() {
        let left = row.min.x + i as f32 * wide;
        let cell = Rect::from_x_y_ranges(left + 1.5 * z..=left + wide - 1.5 * z, row.y_range());
        let name = r.name(key);
        let id = r.ui.id().with(("slicer tie", &name));
        let w = r.ui.interact(cell, id, Sense::click());
        let is_on = r.node.number(key) > 0.5;
        w.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, true, is_on, &name));
        crate::ui::cursor(&w, CursorIcon::PointingHand);
        let hint = "Tie this step to the one before it, so the two are one.";
        let w = w.on_hover_text(hint);
        if w.clicked() {
            let to = f32::from(u8::from(!is_on));
            out.push(RegionEvent::Controls(vec![r.node.fitted(key, to)]));
        }
        let on = r.theme.port(PortType::SoundNumber);
        let on = on.gamma_multiply(if i < long { 1.0 } else { 0.35 });
        let ground = match (is_on, w.hovered()) {
            (true, _) => on,
            (_, true) => r.theme.bg_hover(),
            _ => r.theme.bg_interactive(),
        };
        let radius = CornerRadius::same((2.0 * z).round() as u8);
        let edge = Stroke::new(z.max(1.0), r.theme.border_normal());
        let painter = r.ui.painter();
        painter.rect(cell, radius, ground, edge, StrokeKind::Inside);
        if is_on {
            // Over the gap to the step it goes on from.
            let bar = Rect::from_x_y_ranges(
                (cell.min.x - 5.0 * z).max(row.min.x)..=cell.min.x + 4.0 * z,
                cell.min.y + 4.0 * z..=cell.max.y - 4.0 * z,
            );
            painter.rect_filled(bar, CornerRadius::ZERO, ground);
        }
    }
    out
}

/// The button that throws the dice, how many steps there are and how long each is.
fn foot(r: &mut RegionUi<'_>, from: Pos2) -> Vec<RegionEvent> {
    let z = r.zoom;
    let (button, long) = (64.0, 64.0);
    let mut out = Vec::new();
    let cell = at(button + SPACE, 0.0, long, CONTROL, z, from);
    out.extend(labelled(r, cell, LONG, "Steps"));
    let left = button + long + 2.0 * SPACE;
    let cell = at(left, 0.0, WIDE - left, CONTROL, z, from);
    out.extend(switch(r, cell, SIZE, "Step Size"));
    let rect = at(0.0, synth::CAPTION, button, number::HEIGHT, z, from);
    if super::button(r, rect, "Roll", "roll") {
        let seed = u64::from(super::buttons::seed(r));
        out.push(RegionEvent::Settings(slicer::rolled(r.node, seed)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_settles_at_either_end() {
        assert_eq!(settled(0.02), 0.0);
        assert_eq!(settled(0.98), 1.0);
        assert_eq!(settled(0.503), 0.5);
    }
}
