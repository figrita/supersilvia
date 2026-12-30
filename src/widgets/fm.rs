// SPDX-License-Identifier: AGPL-3.0-or-later

//! An FM Synth's face: the preset, how its operators are wired, and the picked one's envelope and
//! numbers.
//!
//! **The wiring is a picture that is played**: what is heard stands at the foot, what bends it over
//! it, and each operator fills as loud as it is. Pressing one there or in the row of tabs picks it,
//! and the controls under them are the picked one's, always in the same places. The LFO and the pitch
//! envelope are the last two tabs. Which is picked is the editor's: it is no step of undo and is not
//! saved.
//!
//! **An envelope is dragged by its corners**: across is its Rate and up its Level, which are the numbers
//! under it.

use super::synth::{self, CONTROL};
use super::{RegionDef, RegionEvent, RegionUi};
use crate::graph::PortType;
use crate::nodes::sound::fmsynth::algorithms::{self, Algorithm};
use crate::nodes::sound::fmsynth::presets::{CHOICES, PRESETS};
use crate::nodes::sound::fmsynth::voice::pitch_level;
use crate::nodes::sound::fmsynth::{self as fm, KEYS, OPERATORS, WHOLE};
use crate::ui::{number, theme};
use eframe::egui::{
    Align2, Color32, CornerRadius, CursorIcon, Id, Pos2, Rect, Sense, Shape, Stroke, StrokeKind,
    Vec2, WidgetType, pos2, vec2,
};

pub const FM: RegionDef = RegionDef {
    size: |_, _| CONTROLS + 3.0 * LINE + SIDE - LINE_GAP,
    show,
    claims_pointer: true,
    width: Some(COLUMNS as f32 * (CELL + GAP) - GAP + 2.0 * SIDE),
    takes: None,
};

const SIDE: f32 = 10.0;
const GAP: f32 = 4.0;
/// The controls stand in these columns, all the way down.
const COLUMNS: usize = 8;
const CELL: f32 = 54.0;

const TOP: f32 = 4.0;
const SCREEN: f32 = TOP + CONTROL + 8.0;
const SCREEN_HIGH: f32 = 138.0;
const TABS: f32 = SCREEN + SCREEN_HIGH + 6.0;
const TAB_HIGH: f32 = 32.0;
const CONTROLS: f32 = TABS + TAB_HIGH + 8.0;
const LINE_GAP: f32 = 5.0;
const LINE: f32 = CONTROL + LINE_GAP;

/// The wiring's part of the screen, across.
const WIRING: f32 = 3.0 * (CELL + GAP) + 14.0;

/// The tabs after the operators'.
const LFO: usize = OPERATORS;
const PITCH: usize = OPERATORS + 1;

fn show(r: &mut RegionUi<'_>) -> Vec<RegionEvent> {
    let mut out = Vec::new();
    let now = r.node.option(fm::PRESET);
    let mut bar = across(r, TOP, 0, 5, CONTROL);
    bar.min.y = bar.max.y - number::HEIGHT * r.zoom;
    let (bar, mono) = synth::mono(r, bar);
    out.extend(mono);
    let mut picked = synth::bar(r, bar, CHOICES, now);
    for (i, (place, words)) in [
        (fm::ALGORITHM, "Algorithm"),
        (fm::FEEDBACK, "Feedback"),
        (fm::TRANSPOSE, "Transpose"),
    ]
    .into_iter()
    .enumerate()
    {
        let cell = across(r, TOP, 5 + i, 1, CONTROL);
        out.extend(synth::labelled(r, cell, WHOLE[place], words));
    }
    if synth::is_browsing(r) {
        let high = CONTROLS + 3.0 * LINE - LINE_GAP - SCREEN;
        let all = across(r, SCREEN, 0, COLUMNS, high);
        picked = synth::presets(r, all, 3, CHOICES, now).or(picked);
    } else {
        out.extend(instrument(r));
    }
    if let Some(preset) = picked {
        let preset = &PRESETS[preset];
        out.push(RegionEvent::Settings(preset.patch.settings(preset.key)));
    }
    out
}

/// So many columns of the face from `column`, `top` down it.
fn across(r: &RegionUi<'_>, top: f32, column: usize, wide: usize, high: f32) -> Rect {
    let at = vec2(SIDE + column as f32 * (CELL + GAP), top);
    let size = vec2(wide as f32 * (CELL + GAP) - GAP, high);
    Rect::from_min_size(r.rect.min + at * r.zoom, size * r.zoom)
}

fn instrument(r: &mut RegionUi<'_>) -> Vec<RegionEvent> {
    let memory = Id::new(("picked operator", r.id));
    let mut picked = r.ui.data(|d| d.get_temp::<usize>(memory)).unwrap_or(0);
    let algorithm = algorithms::at(whole(r, fm::ALGORITHM).into());
    let screen = across(r, SCREEN, 0, COLUMNS, SCREEN_HIGH);
    let radius = CornerRadius::same(theme::RADIUS_SM);
    r.ui.painter().rect_filled(screen, radius, r.theme.well());
    let (left, right) = screen.split_left_right_at_x(screen.min.x + WIRING * r.zoom);
    let mut to = wiring(r, left, algorithm, picked);
    for tab in 0..COLUMNS {
        if one_tab(r, tab, algorithm, tab == picked) {
            to = Some(tab);
        }
    }
    if let Some(to) = to {
        picked = to;
        r.ui.data_mut(|d| d.insert_temp(memory, to));
    }
    let hair = Stroke::new(r.zoom.max(1.0), r.theme.edge());
    let painter = r.ui.painter();
    painter.vline(right.min.x, screen.y_range(), hair);
    let graph = right.shrink2(vec2(12.0, 12.0) * r.zoom);
    let mut out = match picked {
        LFO => {
            lfo_wave(r, graph);
            lfo_controls(r)
        }
        PITCH => {
            let mut out = envelope(r, graph, PITCH, &pitch_keys());
            out.extend(numbers(r, 0, &pitch_words(), 0));
            out
        }
        op => {
            for other in (0..OPERATORS).filter(|other| *other != op && is_on(r, *other)) {
                let ghost = tint(r, algorithm, other).gamma_multiply(0.3);
                let line = Stroke::new(r.zoom, ghost);
                let corners = corners(r, graph, &envelope_keys(other), false).to_vec();
                r.ui.painter().add(Shape::line(corners, line));
            }
            let mut out = envelope(r, graph, op, &envelope_keys(op));
            out.extend(operator_controls(r, op));
            out
        }
    };
    let painter = r.ui.painter();
    painter.rect_stroke(screen, radius, hair, StrokeKind::Inside);
    out.retain(|event| !matches!(event, RegionEvent::Controls(all) if all.is_empty()));
    out
}

fn whole(r: &RegionUi<'_>, place: usize) -> f32 {
    r.node.number(WHOLE[place])
}

fn is_on(r: &RegionUi<'_>, op: usize) -> bool {
    r.node.option(KEYS[op].on) == "on"
}

/// The color of an operator: the app's own for one that is heard, a number's for one that bends it.
fn tint(r: &RegionUi<'_>, algorithm: &Algorithm, op: usize) -> Color32 {
    if algorithm.is_heard(op) {
        r.theme.primary()
    } else {
        r.theme.port(PortType::SoundNumber)
    }
}

/// Those that bend `op` and no other.
fn own(algorithm: &Algorithm, op: usize) -> impl DoubleEndedIterator<Item = usize> + '_ {
    (0..OPERATORS).filter(move |by| algorithm.bends(*by, op) && algorithm.targets(*by).count() == 1)
}

/// Stand `op` at `row` with its own over it, side by side, and say how many columns that took.
fn stand(
    algorithm: &Algorithm,
    op: usize,
    left: f32,
    row: f32,
    at: &mut [(f32, f32); OPERATORS],
) -> f32 {
    let mut wide = 0.0;
    for by in own(algorithm, op) {
        wide += stand(algorithm, by, left + wide, row + 1.0, at);
    }
    let wide = f32::max(wide, 1.0);
    at[op] = (left + (wide - 1.0) / 2.0, row);
    wide
}

/// Where each operator stands in the wiring: columns from the left and rows from the foot.
fn places(algorithm: &Algorithm) -> [(f32, f32); OPERATORS] {
    let mut at = [(0.0, 0.0); OPERATORS];
    let mut left = 0.0;
    for op in (0..OPERATORS).filter(|op| algorithm.is_heard(*op)) {
        left += stand(algorithm, op, left, 0.0, &mut at);
    }
    for by in 0..OPERATORS {
        let bent: Vec<usize> = algorithm.targets(by).collect();
        if bent.len() > 1 {
            let columns = bent.iter().map(|op| at[*op].0);
            let row = bent.iter().map(|op| at[*op].1).fold(0.0, f32::max);
            let middle = columns.sum::<f32>() / bent.len() as f32;
            stand(algorithm, by, middle, row + 1.0, &mut at);
        }
    }
    at
}

const BOX: [f32; 2] = [24.0, 21.0];

/// The operators as they are wired, and the one that was pressed.
fn wiring(r: &mut RegionUi<'_>, area: Rect, algorithm: &Algorithm, picked: usize) -> Option<usize> {
    let z = r.zoom;
    let at = places(algorithm);
    let wide = at.iter().map(|p| p.0).fold(0.0, f32::max);
    let high = at.iter().map(|p| p.1).fold(0.0, f32::max);
    let step = vec2(f32::min(36.0, 140.0 / wide.max(1.0)), 31.0) * z;
    let size = vec2(BOX[0], BOX[1]) * z;
    // All of it in the middle, the line under it too.
    let middle = area.center() + vec2(0.0, -4.0 * z);
    let first = pos2(
        middle.x - wide * step.x / 2.0,
        middle.y + high * step.y / 2.0,
    );
    let box_of = |op: usize| {
        let place = vec2(at[op].0 * step.x, -at[op].1 * step.y);
        Rect::from_center_size(first + place, size)
    };
    let foot = first.y + size.y / 2.0 + 10.0 * z;
    let wire = Stroke::new(1.25 * z, r.theme.border_strong());
    let painter = r.ui.painter().clone();
    let (mut from, mut to) = (f32::MAX, f32::MIN);
    for op in 0..OPERATORS {
        let below = box_of(op).center_bottom();
        for bent in algorithm.targets(op) {
            let end = box_of(bent).center_top();
            let half = end.y - (end.y - box_of(bent).min.y + 5.0 * z);
            let turn = [below, pos2(below.x, half), pos2(end.x, half), end];
            painter.add(Shape::line(turn.to_vec(), wire));
        }
        if algorithm.is_heard(op) {
            painter.vline(below.x, below.y..=foot, wire);
            (from, to) = (from.min(below.x), to.max(below.x));
        }
    }
    painter.hline(from - 6.0 * z..=to + 6.0 * z, foot, wire);
    // What is fed back goes out at the foot, up along the right and in at the top.
    let (out, back) = (box_of(algorithm.feedback.0), box_of(algorithm.feedback.1));
    let far = out.max.x.max(back.max.x) + 4.5 * z;
    let is_fed = whole(r, fm::FEEDBACK) > 0.0;
    let around = [
        out.center_bottom() + vec2(0.0, 2.5 * z),
        pos2(far, out.max.y + 2.5 * z),
        pos2(far, back.min.y - 4.0 * z),
        back.center_top() - vec2(0.0, 4.0 * z),
        back.center_top(),
    ];
    let fed = if is_fed {
        r.theme.port(PortType::SoundNumber)
    } else {
        r.theme.border_subtle()
    };
    painter.add(Shape::line(around.to_vec(), Stroke::new(1.25 * z, fed)));
    let mut pressed = None;
    for op in 0..OPERATORS {
        let rect = box_of(op);
        if operator(r, rect, op, tint(r, algorithm, op), op == picked) {
            pressed = Some(op);
        }
    }
    r.caption(
        area.left_top() + vec2(9.0, 7.0) * z,
        Align2::LEFT_TOP,
        &format!("{:02}", whole(r, fm::ALGORITHM) as i32),
        r.theme.text_muted(),
    );
    pressed
}

/// One operator of the wiring, filled as far as it is loud, and whether it was pressed.
fn operator(r: &RegionUi<'_>, rect: Rect, op: usize, tint: Color32, is_picked: bool) -> bool {
    let response = press(r, rect, &format!("wiring{}", op + 1));
    let z = r.zoom;
    let on = is_on(r, op) && r.node.number(KEYS[op].numbers[fm::LEVEL]) > 0.0;
    let radius = CornerRadius::same((3.0 * z) as u8);
    let painter = r.ui.painter();
    let ground = if response.hovered() {
        r.theme.bg_hover()
    } else {
        r.theme.bg_interactive()
    };
    painter.rect_filled(rect, radius, ground);
    let level = synth::level(r, op);
    if level > 0.0 {
        let filled = rect.with_min_y(rect.max.y - rect.height() * level);
        let lit = painter.with_clip_rect(filled.intersect(painter.clip_rect()));
        lit.rect_filled(rect, radius, tint);
    }
    let edge = match (is_picked, on) {
        (true, _) => Stroke::new(2.0 * z, r.theme.text_primary()),
        (_, true) => Stroke::new(1.25 * z, tint),
        _ => Stroke::new(1.0 * z, r.theme.border_normal()),
    };
    painter.rect_stroke(rect, radius, edge, StrokeKind::Inside);
    let ink = match (level > 0.55, on) {
        (true, _) => r.theme.bg_sunken(),
        (_, true) => r.theme.text_primary(),
        _ => r.theme.text_muted(),
    };
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        op + 1,
        theme::strong_font(theme::font_size(theme::FONT_TINY, z)),
        ink,
    );
    response.clicked()
}

fn press(r: &RegionUi<'_>, rect: Rect, part: &str) -> eframe::egui::Response {
    let name = r.name(part);
    let id = r.ui.id().with(("operator", &name));
    let response = r.ui.interact(rect, id, Sense::click());
    crate::ui::cursor(&response, CursorIcon::PointingHand);
    crate::ui::accessible(&response, WidgetType::Button, &name);
    response
}

/// One tab: an operator's number, its pitch and how loud it is set, or one of the last two.
fn one_tab(r: &RegionUi<'_>, tab: usize, algorithm: &Algorithm, is_picked: bool) -> bool {
    let z = r.zoom;
    let rect = across(r, TABS, tab, 1, TAB_HIGH);
    let part = match tab {
        LFO => "lfoTab".to_owned(),
        PITCH => "pitchTab".to_owned(),
        op => format!("op{}Tab", op + 1),
    };
    let response = press(r, rect, &part);
    let radius = CornerRadius::same(theme::RADIUS_SM);
    let ground = match (is_picked, response.hovered()) {
        (true, _) => r.theme.bg_active(),
        (_, true) => r.theme.bg_hover(),
        _ => r.theme.bg_interactive(),
    };
    let painter = r.ui.painter();
    crate::ui::surface::raised(painter, rect, radius, ground, r.theme.edge());
    let inside = rect.shrink2(vec2(6.0, 4.0) * z);
    let font = theme::strong_font(theme::font_size(theme::FONT_TINY, z));
    if tab >= OPERATORS {
        let words = if tab == LFO { "LFO" } else { "Pitch" };
        let ink = r.theme.text_primary();
        painter.text(rect.center(), Align2::CENTER_CENTER, words, font, ink);
        return response.clicked();
    }
    let keys = &KEYS[tab];
    let number = |n: usize| r.node.number(keys.numbers[n]);
    let (tint, on) = (tint(r, algorithm, tab), is_on(r, tab));
    let ink = if on {
        r.theme.text_primary()
    } else {
        r.theme.text_muted()
    };
    painter.text(inside.left_top(), Align2::LEFT_TOP, tab + 1, font, ink);
    let words = if !on {
        "off".to_owned()
    } else if r.node.option(keys.mode) == "fixed" {
        let tens = f32::from(number(fm::COARSE) as u8 & 3) + number(fm::FINE) / 100.0;
        format!("{:.0} Hz", 10_f32.powf(tens))
    } else {
        let times = number(fm::COARSE).max(0.5) * (1.0 + number(fm::FINE) / 100.0);
        format!("×{times:.2}")
    };
    r.caption(
        inside.right_top(),
        Align2::RIGHT_TOP,
        &words,
        r.theme.text_secondary(),
    );
    let track = Rect::from_min_max(pos2(inside.min.x, inside.max.y - 3.0 * z), inside.max);
    painter.rect_filled(track, 1.0 * z, r.theme.well());
    let set = track.with_max_x(track.min.x + track.width() * number(fm::LEVEL) / 99.0);
    painter.rect_filled(
        set,
        1.0 * z,
        if on { tint } else { r.theme.border_normal() },
    );
    response.clicked()
}

/// An envelope's rates and levels, by their keys.
type Four = [[&'static str; 4]; 2];

fn envelope_keys(op: usize) -> Four {
    let all = &KEYS[op].numbers;
    [fm::RATE, fm::LEVEL_AT].map(|from| std::array::from_fn(|i| all[from + i]))
}

fn pitch_keys() -> Four {
    [fm::PITCH_RATE, fm::PITCH_LEVEL].map(|from| std::array::from_fn(|i| WHOLE[from + i]))
}

/// How much of the graph the slowest of the four takes, the quickest, and what is held between the
/// third and the last.
const SLOW: f32 = 0.21;
const FAST: f32 = 0.012;
const HELD: f32 = 1.0 - 4.0 * SLOW;

/// Where an envelope begins, its three corners, where the key is let go of, and its end.
fn corners(r: &RegionUi<'_>, area: Rect, keys: &Four, is_pitch: bool) -> [Pos2; 6] {
    let high = |i: usize| {
        let level = r.node.number(keys[1][i]);
        let up = if is_pitch {
            0.5 + pitch_level(level.into()) as f32 / 8.0
        } else {
            level / 99.0
        };
        area.max.y - area.height() * up
    };
    let long = |i: usize| {
        let rate = r.node.number(keys[0][i]) / 99.0;
        area.width() * (FAST + (SLOW - FAST) * (1.0 - rate))
    };
    let mut x = area.min.x;
    let mut on = |by: f32| {
        x += by;
        x
    };
    [
        pos2(on(0.0), high(3)),
        pos2(on(long(0)), high(0)),
        pos2(on(long(1)), high(1)),
        pos2(on(long(2)), high(2)),
        pos2(on(area.width() * HELD), high(2)),
        pos2(on(long(3)), high(3)),
    ]
}

/// The picked envelope, with the corners a hand drags.
fn envelope(r: &mut RegionUi<'_>, area: Rect, tab: usize, keys: &Four) -> Vec<RegionEvent> {
    let (z, is_pitch) = (r.zoom, tab == PITCH);
    let at = corners(r, area, keys, is_pitch);
    let ink = if is_pitch {
        r.theme.port(PortType::SoundNumber)
    } else {
        tint(r, algorithms::at(whole(r, fm::ALGORITHM).into()), tab)
    };
    let painter = r.ui.painter().clone();
    let floor = if is_pitch {
        area.center().y
    } else {
        area.max.y
    };
    let hair = Stroke::new(z, r.theme.border_subtle());
    painter.hline(area.x_range(), floor, hair);
    if !is_pitch {
        // A line's own piece at a time, since the whole is no convex shape.
        for pair in at.windows(2) {
            let feet = [pos2(pair[1].x, floor), pos2(pair[0].x, floor)];
            let piece = vec![pair[0], pair[1], feet[0], feet[1]];
            let fill = ink.gamma_multiply(0.12);
            painter.add(Shape::convex_polygon(piece, fill, Stroke::NONE));
        }
    }
    for x in [at[3].x, at[4].x] {
        painter.vline(x, area.y_range(), hair);
    }
    painter.add(Shape::line(at.to_vec(), Stroke::new(1.75 * z, ink)));
    r.caption(
        pos2(f32::midpoint(at[3].x, at[4].x), area.min.y - 9.0 * z),
        Align2::CENTER_TOP,
        "held",
        r.theme.text_muted(),
    );
    let mut out = Vec::new();
    // The last first, so of two in one place the earlier is on top, and it is the one with room.
    for i in (0..4).rev() {
        let corner = at[[1, 2, 3, 5][i]];
        let from = at[[0, 1, 2, 4][i]];
        out.extend(corner_held(
            r,
            area,
            corner,
            from,
            [keys[0][i], keys[1][i]],
            ink,
            is_pitch,
        ));
    }
    out
}

/// One corner of an envelope, and what a hand made of it: its rate by how far across, its level by how
/// far up.
fn corner_held(
    r: &RegionUi<'_>,
    area: Rect,
    at: Pos2,
    from: Pos2,
    [rate, level]: [&'static str; 2],
    ink: Color32,
    is_pitch: bool,
) -> Option<RegionEvent> {
    let z = r.zoom;
    let name = r.name(&format!("{level} corner"));
    let id = r.ui.id().with(("corner", &name));
    let hold = Rect::from_center_size(at, vec2(14.0, 14.0) * z);
    let response = r.ui.interact(hold, id, Sense::drag());
    crate::ui::cursor(&response, CursorIcon::Grab);
    crate::ui::accessible(&response, WidgetType::Slider, &name);
    let is_hot = response.hovered() || response.dragged();
    let painter = r.ui.painter();
    let size = if is_hot { 4.5 } else { 3.25 } * z;
    let fill = if is_hot {
        r.theme.text_primary()
    } else {
        r.theme.well()
    };
    painter.circle(at, size, fill, Stroke::new(1.5 * z, ink));
    let grip = id.with("grip");
    if r.puts_back::<Vec2>(grip) {
        return Some(RegionEvent::PutBack);
    }
    if !response.dragged() {
        r.ui.data_mut(|d| d.remove::<Vec2>(grip));
        return None;
    }
    let hand = response.interact_pointer_pos()?;
    if response.drag_started() {
        r.ui.data_mut(|d| d.insert_temp(grip, at - hand));
    }
    let off = r.ui.data(|d| d.get_temp::<Vec2>(grip));
    let to = hand + off.unwrap_or_default();
    let far = (to.x - from.x) / area.width();
    let quick = (99.0 * (1.0 - (far - FAST) / (SLOW - FAST))).clamp(0.0, 99.0);
    let up = ((area.max.y - to.y) / area.height()).clamp(0.0, 1.0);
    let high = if is_pitch {
        // The level whose pitch is nearest, since its steps are not even.
        let octaves = f64::from(up - 0.5) * 8.0;
        let away = |level: &i32| (pitch_level((*level).into()) - octaves).abs();
        (0..100).min_by(|a, b| away(a).total_cmp(&away(b)))? as f32
    } else {
        99.0 * up
    };
    let written = [(rate, quick.round()), (level, high.round())];
    let is_moved = written.iter().any(|(key, to)| r.node.number(key) != *to);
    // Both, whichever has moved: a drag that writes other keys from one pass to the next is a step of
    // undo for each.
    let both = || written.map(|(key, to)| r.node.fitted(key, to)).to_vec();
    is_moved.then(|| RegionEvent::Controls(both()))
}

/// Two turns of the LFO's wave, coming in after its delay.
fn lfo_wave(r: &RegionUi<'_>, area: Rect) {
    let z = r.zoom;
    let wave = r.node.option(fm::WAVE);
    let steps = [0.7, 0.25, 0.9, 0.05, 0.55, 0.35, 1.0, 0.15];
    let value = |at: f32| -> f32 {
        let turn = at.fract();
        match wave {
            "triangle" => 1.0 - (2.0 * turn - 1.0).abs(),
            "down" => 1.0 - turn,
            "up" => turn,
            "square" => f32::from(u8::from(turn < 0.5)),
            "sine" => 0.5 - 0.5 * (std::f32::consts::TAU * turn).cos(),
            _ => steps[(at * 2.0) as usize % steps.len()],
        }
    };
    let painter = r.ui.painter();
    let hair = Stroke::new(z, r.theme.border_subtle());
    painter.hline(area.x_range(), area.center().y, hair);
    let delay = whole(r, fm::LFO_DELAY) / 99.0 * 0.5;
    let points = (0..=240).map(|i| {
        let x = i as f32 / 240.0;
        let there = ((x - delay * 0.5) / delay.max(0.01)).clamp(0.0, 1.0);
        let up = 0.5 + (value(x * 4.0) - 0.5) * there;
        pos2(
            area.min.x + area.width() * x,
            area.max.y - area.height() * up,
        )
    });
    let ink = r.theme.port(PortType::SoundNumber);
    painter.add(Shape::line(points.collect(), Stroke::new(1.75 * z, ink)));
}

type Words = [(&'static str, &'static str); COLUMNS];

/// A line of numbers under their words.
fn numbers(
    r: &mut RegionUi<'_>,
    line: usize,
    all: &[(&'static str, &'static str)],
    from: usize,
) -> Vec<RegionEvent> {
    let top = CONTROLS + line as f32 * LINE;
    let mut out = Vec::new();
    for (i, (key, words)) in all.iter().enumerate() {
        let cell = across(r, top, from + i, 1, CONTROL);
        out.extend(synth::labelled(r, cell, key, words));
    }
    out
}

const ENVELOPE: [&str; COLUMNS] = [
    "Rate 1", "Rate 2", "Rate 3", "Rate 4", "Level 1", "Level 2", "Level 3", "Level 4",
];

fn pitch_words() -> Words {
    let [rates, levels] = pitch_keys();
    std::array::from_fn(|i| ([rates, levels].concat()[i], ENVELOPE[i]))
}

fn operator_controls(r: &mut RegionUi<'_>, op: usize) -> Vec<RegionEvent> {
    let keys = &KEYS[op];
    let own = |n: usize| keys.numbers[n];
    let mut out = numbers(
        r,
        0,
        &[
            (own(fm::COARSE), "Coarse"),
            (own(fm::FINE), "Fine"),
            (own(fm::DETUNE), "Detune"),
            (own(fm::LEVEL), "Level"),
            (own(fm::VELOCITY), "Velocity"),
            (own(fm::TREMOLO), "Tremolo"),
        ],
        0,
    );
    let envelope: Words = std::array::from_fn(|i| (own(i), ENVELOPE[i]));
    out.extend(numbers(r, 1, &envelope, 0));
    let last = CONTROLS + 2.0 * LINE;
    for (place, column, words) in [
        (fm::RATE_KEY, 0, "Rate Key"),
        (fm::BREAK, 1, "Break"),
        (fm::LEFT, 2, "Left"),
        (fm::RIGHT, 5, "Right"),
    ] {
        let cell = across(r, last, column, 1, CONTROL);
        out.extend(synth::labelled(r, cell, own(place), words));
    }
    for (key, top, column, words) in [
        (keys.mode, CONTROLS, 6, "Tuned by"),
        (keys.left, last, 3, "Left curve"),
        (keys.right, last, 6, "Right curve"),
    ] {
        let cell = across(
            r,
            top,
            column,
            if key == keys.mode { 1 } else { 2 },
            CONTROL,
        );
        out.extend(synth::switch(r, cell, key, words));
    }
    let cell = across(r, CONTROLS, 7, 1, CONTROL);
    out.extend(synth::switch(r, cell, keys.on, "Operator"));
    out
}

fn lfo_controls(r: &mut RegionUi<'_>) -> Vec<RegionEvent> {
    let own = |n: usize| WHOLE[n];
    let mut out = numbers(
        r,
        0,
        &[
            (own(fm::LFO_SPEED), "Speed"),
            (own(fm::LFO_DELAY), "Delay"),
            (own(fm::LFO_PITCH), "To pitch"),
            (own(fm::VIBRATO), "Vibrato"),
            (own(fm::LFO_LEVEL), "To level"),
        ],
        0,
    );
    let second = CONTROLS + LINE;
    for (key, top, column, wide, words) in [
        (fm::LFO_SYNC, CONTROLS, 5, 1, "LFO sync"),
        (fm::KEY_SYNC, CONTROLS, 6, 1, "Key sync"),
        (fm::WAVE, second, 0, COLUMNS, "Wave"),
    ] {
        let cell = across(r, top, column, wide, CONTROL);
        out.extend(synth::switch(r, cell, key, words));
    }
    out
}
