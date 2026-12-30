// SPDX-License-Identifier: AGPL-3.0-or-later

//! A Poly Mini's face, read from left to right as the sound goes: the oscillators into the mixer, the
//! filter, the envelopes.
//!
//! **The filter and the two envelopes are drawn, and are set by their drawings.** The filter's curve
//! has a handle at Cutoff, as high as Resonance is loud there. An envelope has one where it is up and
//! one where it has come down to Sustain. Every one of those is a number under the picture as well.
//!
//! What sounds is on the pictures too: a line where the filter is, and how far up each envelope is, of
//! the loudest voice.

use super::synth::{self, CAPTION, CONTROL, labelled, switch};
use super::{RegionDef, RegionEvent, RegionUi};
use crate::graph::{ControlValue, PortType};
use crate::nodes::sound::polymini::{self as mini, NUMBERS, loudness, voices};
use crate::ui::{number, theme};
use eframe::egui::{
    Align2, Color32, CornerRadius, CursorIcon, Id, Pos2, Rect, Sense, Shape, Stroke, StrokeKind,
    WidgetType, pos2, vec2,
};

pub const POLY_MINI: RegionDef = RegionDef {
    size: |_, _| TOP + synth::BAR + SPACE + HIGH + SIDE,
    show,
    claims_pointer: true,
    width: Some(2.0 * SIDE + SOURCES + FILTER + SHAPES + 2.0 * APART),
    takes: None,
};

/// Between the body's edge and what is drawn, between two parts, and between two controls.
const SIDE: f32 = 10.0;
const TOP: f32 = 6.0;
const SPACE: f32 = 8.0;
const APART: f32 = 16.0;
const GAP: f32 = 4.0;

/// A number's cell, and that of one with more to say, as `12500 Hz` is.
const CELL: f32 = 76.0;
const LONG: f32 = 82.0;

/// An oscillator's line: which it is, its range, its wave, its tune and its level.
const NAME: f32 = 13.0;
const RANGE: f32 = 104.0;
const WAVE: f32 = 120.0;
const TUNE: f32 = LONG;
const SOURCES: f32 = NAME + RANGE + WAVE + TUNE + CELL + 3.0 * GAP;

const FILTER: f32 = 2.0 * LONG + GAP;
const SHAPES: f32 = 4.0 * CELL + 3.0 * GAP;

/// The two pictures, and the two lines of controls under them.
const PICTURE: f32 = 110.0;
const LINE: f32 = CONTROL + 5.0;
const HIGH: f32 = PICTURE + 6.0 + 2.0 * LINE - 5.0;

/// How near a handle the pointer takes it.
const NEAR: f32 = 9.0;

fn at(left: f32, top: f32, wide: f32, high: f32, z: f32, from: Pos2) -> Rect {
    Rect::from_min_size(from + vec2(left, top) * z, vec2(wide, high) * z)
}

fn show(r: &mut RegionUi<'_>) -> Vec<RegionEvent> {
    let z = r.zoom;
    let from = r.rect.min + vec2(SIDE, TOP) * z;
    let whole = r.rect.width() / z - 2.0 * SIDE;
    let now = r.node.option("voice").to_owned();
    let mut out = Vec::new();
    let bar = at(0.0, 0.0, SOURCES, synth::BAR, z, from);
    let mut picked = synth::bar(r, bar, voices::NAMES, &now);
    let under = from + vec2(0.0, synth::BAR + SPACE) * z;
    if synth::is_browsing(r) {
        let list = at(0.0, 0.0, whole, HIGH, z, under);
        picked = synth::voices(r, list, 4, voices::NAMES, &now).or(picked);
    } else {
        out.extend(sources(r, under));
        let left = SOURCES + APART;
        out.extend(filter(r, under + vec2(left, 0.0) * z));
        out.extend(shapes(r, under + vec2(left + FILTER + APART, 0.0) * z));
        for x in [SOURCES + APART * 0.5, SOURCES + FILTER + APART * 1.5] {
            let line = at(x, 0.0, 0.0, HIGH, z, under);
            let stroke = Stroke::new(z.max(1.0), r.theme.border_subtle());
            r.ui.painter().vline(line.min.x, line.y_range(), stroke);
        }
    }
    out.extend(whole_voice(r, from + vec2(SOURCES + APART, 2.0) * z));
    if let Some(voice) = picked {
        out.push(RegionEvent::Settings(voices::settings(voice)));
    }
    out
}

/// What is of the whole voice, on the line of its name: each with its words beside it.
fn whole_voice(r: &mut RegionUi<'_>, from: Pos2) -> Vec<RegionEvent> {
    let z = r.zoom;
    let wide = (FILTER + APART + SHAPES - 3.0 * SPACE) / 4.0;
    let slot = |r: &RegionUi<'_>, i: usize, words: &str| {
        let cell = at(
            i as f32 * (wide + SPACE),
            0.0,
            wide,
            number::HEIGHT,
            z,
            from,
        );
        let ink = r.theme.text_secondary();
        r.caption(cell.left_center(), Align2::LEFT_CENTER, words, ink);
        cell.with_min_x(cell.max.x - (wide - 40.0) * z)
    };
    let mut out = Vec::new();
    let all = [
        (mini::GLIDE, "Glide"),
        (mini::DRIFT, "Drift"),
        (mini::VOLUME, "Volume"),
    ];
    for (i, (place, words)) in all.into_iter().enumerate() {
        let rect = slot(r, i, words);
        out.extend(r.number(rect, NUMBERS[place].key));
    }
    let rect = slot(r, all.len(), "Release");
    out.extend(segments(r, rect, "release"));
    out
}

/// The oscillators and the noise, a line each with its level, and what goes round from the last one.
fn sources(r: &mut RegionUi<'_>, from: Pos2) -> Vec<RegionEvent> {
    let z = r.zoom;
    let mut out = Vec::new();
    let (range, wave) = (NAME, NAME + RANGE + GAP);
    let tune = wave + WAVE + GAP;
    let level = tune + TUNE + GAP;
    let quiet = r.theme.text_secondary();
    for (x, words) in [
        (range, "Range"),
        (wave, "Wave"),
        (tune, "Tune"),
        (level, "Level"),
    ] {
        r.caption(from + vec2(x, 0.0) * z, Align2::LEFT_TOP, words, quiet);
    }
    let pitch = number::HEIGHT + 8.0;
    for i in 0..3 {
        let y = CAPTION + i as f32 * pitch;
        let line = |x, wide| at(x, y, wide, number::HEIGHT, z, from);
        let is_heard = r.node.number(NUMBERS[mini::MIX_1 + i].key) > 0.0;
        let ink = if is_heard {
            r.theme.text_primary()
        } else {
            r.theme.text_muted()
        };
        let words = (i + 1).to_string();
        let number = line(0.0, NAME);
        r.caption(number.left_center(), Align2::LEFT_CENTER, &words, ink);
        out.extend(segments(r, line(range, RANGE), mini::RANGES[i]));
        out.extend(waves(r, line(wave, WAVE), mini::WAVES[i]));
        out.extend(r.number(line(tune, TUNE), NUMBERS[mini::TUNE_1 + i].key));
        out.extend(r.number(line(level, CELL), NUMBERS[mini::MIX_1 + i].key));
    }
    let y = CAPTION + 3.0 * pitch;
    let line = |x, wide| at(x, y, wide, number::HEIGHT, z, from);
    r.caption(
        line(range, RANGE).left_center(),
        Align2::LEFT_CENTER,
        "Noise",
        quiet,
    );
    out.extend(segments(r, line(wave, WAVE), "color"));
    out.extend(r.number(line(level, CELL), NUMBERS[mini::NOISE].key));

    let y = HIGH - CONTROL;
    let cell = |x, wide| at(x, y, wide, CONTROL, z, from);
    let keys = 74.0;
    let wide = (level - range - keys - 4.0 * GAP) / 3.0;
    out.extend(switch(r, cell(range, keys), "keys3", "Oscillator 3"));
    for (i, (place, words)) in [
        (mini::MOVED_BY, "Mod Mix"),
        (mini::TO_PITCH, "Mod Pitch"),
        (mini::TO_FILTER, "Mod Filter"),
    ]
    .into_iter()
    .enumerate()
    {
        let x = range + keys + GAP + i as f32 * (wide + GAP);
        out.extend(labelled(r, cell(x, wide), NUMBERS[place].key, words));
    }
    let words = NUMBERS[mini::DRIVE].label;
    out.extend(labelled(
        r,
        cell(level, CELL),
        NUMBERS[mini::DRIVE].key,
        words,
    ));
    out
}

fn segments(r: &mut RegionUi<'_>, rect: Rect, key: &'static str) -> Option<RegionEvent> {
    let choices = r.node.def.option(key)?.choices;
    let (chosen, name) = (r.node.option(key), r.name(key));
    let picked = super::segments(r.ui, rect, choices, chosen, &name, r.zoom, r.theme)?;
    let value = choices[picked].0;
    Some(RegionEvent::Option { key, value })
}

/// One turn of each wave, across and up, from −1 to 1.
const TURNS: [&[(f32, f32)]; 6] = [
    &[(-1.0, -1.0), (0.0, 1.0), (1.0, -1.0)],
    &[(-1.0, -1.0), (0.45, 0.35), (0.55, 1.0), (1.0, -1.0)],
    &[(-1.0, -1.0), (0.9, 1.0), (0.9, -1.0)],
    &[
        (-1.0, -1.0),
        (-1.0, 1.0),
        (0.0, 1.0),
        (0.0, -1.0),
        (1.0, -1.0),
    ],
    &[
        (-1.0, -1.0),
        (-1.0, 1.0),
        (-0.4, 1.0),
        (-0.4, -1.0),
        (1.0, -1.0),
    ],
    &[
        (-1.0, -1.0),
        (-1.0, 1.0),
        (-0.7, 1.0),
        (-0.7, -1.0),
        (1.0, -1.0),
    ],
];

/// The segments of a wave, each with its picture for its words.
fn waves(r: &mut RegionUi<'_>, rect: Rect, key: &'static str) -> Option<RegionEvent> {
    const NONE: crate::nodes::Choices = &[
        ("triangle", ""),
        ("shark", ""),
        ("saw", ""),
        ("square", ""),
        ("wide", ""),
        ("narrow", ""),
    ];
    let (chosen, name) = (r.node.option(key), r.name(key));
    let picked = super::segments(r.ui, rect, NONE, chosen, &name, r.zoom, r.theme);
    let wide = rect.width() / TURNS.len() as f32;
    for (i, turn) in TURNS.iter().enumerate() {
        let middle = pos2(rect.min.x + (i as f32 + 0.5) * wide, rect.center().y);
        let points = turn
            .iter()
            .map(|(x, y)| middle + vec2(x * 5.5, -y * 4.0) * r.zoom);
        let ink = if NONE[i].0 == chosen {
            r.theme.text_primary()
        } else {
            r.theme.text_muted()
        };
        let stroke = Stroke::new(1.3 * r.zoom, ink);
        r.ui.painter().add(Shape::line(points.collect(), stroke));
    }
    let value = NONE[picked?].0;
    Some(RegionEvent::Option { key, value })
}

/// The filter's lowest and highest Hz across its picture, and dB up it.
const HERTZ: [f32; 2] = [20.0, 20_000.0];
const LOUDEST: f32 = 32.0;
const QUIETEST: f32 = -40.0;

fn filter(r: &mut RegionUi<'_>, from: Pos2) -> Vec<RegionEvent> {
    let z = r.zoom;
    let mut out = Vec::new();
    let picture = at(0.0, 0.0, FILTER, PICTURE, z, from);
    ground(r, picture);
    let [cutoff, resonance] = [mini::TUNED, mini::RESONANCE].map(|i| NUMBERS[i].key);
    let (tuned, loud) = (r.node.number(cutoff), r.node.number(resonance));
    let octaves = (HERTZ[1] / HERTZ[0]).log2();
    let across = |hertz: f32| picture.min.x + picture.width() * (hertz / HERTZ[0]).log2() / octaves;
    let up = |db: f32| {
        let part = (db - QUIETEST) / (LOUDEST - QUIETEST);
        picture.max.y - picture.height() * part.clamp(0.0, 1.0)
    };
    let painter =
        r.ui.painter()
            .with_clip_rect(picture.intersect(r.ui.clip_rect()));
    let grid = Stroke::new(z.max(1.0), r.theme.border_subtle());
    for hertz in [100.0, 1000.0, 10_000.0] {
        painter.vline(across(hertz), picture.y_range(), grid);
    }
    painter.hline(picture.x_range(), up(0.0), grid);
    let ink = r.theme.port(PortType::SoundNumber);
    let steps = (picture.width() / 1.5).ceil().max(24.0) as usize;
    let curve: Vec<Pos2> = (0..=steps)
        .map(|i| {
            let part = i as f32 / steps as f32;
            let hertz = HERTZ[0] * (part * octaves).exp2();
            let db = 20.0 * loudness(f64::from((hertz / tuned).log2()), f64::from(loud)).log10();
            pos2(picture.min.x + part * picture.width(), up(db as f32))
        })
        .collect();
    fill(&painter, &curve, picture.max.y, ink.gamma_multiply(0.16));
    painter.add(Shape::line(curve, Stroke::new(1.5 * z, ink)));
    let place = synth::level(r, mini::PLACE);
    if place > 0.0 {
        let x = picture.min.x + picture.width() * place;
        let stroke = Stroke::new(1.5 * z, r.theme.accent());
        painter.vline(x, picture.y_range(), stroke);
    }
    title(r, picture, "Filter", ink, Align2::RIGHT_TOP);
    let spot = pos2(across(tuned), up(20.0 * loud.log10()));
    out.extend(handle(
        r,
        "filter",
        (spot, round(spot, z)),
        picture,
        ink,
        &[cutoff, resonance],
        |to| {
            let part = (to.x - picture.min.x) / picture.width();
            let hertz = HERTZ[0] * (part * octaves).exp2();
            let db = QUIETEST + (picture.max.y - to.y) / picture.height() * (LOUDEST - QUIETEST);
            let loud = 10f32.powf(db / 20.0);
            vec![r.node.fitted(cutoff, hertz), r.node.fitted(resonance, loud)]
        },
    ));
    out.extend(grid_of(
        r,
        from,
        LONG,
        [r.theme.text_secondary(); 2],
        [
            &[(mini::TUNED, "Cutoff"), (mini::RESONANCE, "Resonance")],
            &[(mini::CONTOUR, "Contour"), (mini::TRACK, "Key Track")],
        ],
    ));
    out
}

/// Two lines of numbers under a picture, each `wide`, and the words of a line in an ink of its own.
fn grid_of(
    r: &mut RegionUi<'_>,
    from: Pos2,
    wide: f32,
    inks: [Color32; 2],
    lines: [&[(usize, &str)]; 2],
) -> Vec<RegionEvent> {
    let mut out = Vec::new();
    for (line, cells) in lines.iter().enumerate() {
        for (column, (place, words)) in cells.iter().enumerate() {
            let x = column as f32 * (wide + GAP);
            let y = PICTURE + 6.0 + line as f32 * LINE;
            let cell = at(x, y, wide, CONTROL, r.zoom, from);
            r.caption(cell.left_top(), Align2::LEFT_TOP, words, inks[line]);
            let slot = cell.with_min_y(cell.min.y + CAPTION * r.zoom);
            out.extend(r.number(slot, NUMBERS[*place].key));
        }
    }
    out
}

/// One envelope as it is drawn: its three numbers, and how loud it is now.
struct Drawn {
    name: &'static str,
    keys: [&'static str; 3],
    live: usize,
    ink: Color32,
}

/// The longest a part of an envelope is, and what share of the picture that has.
const LONGEST: f32 = 10.0;
const RISES: f32 = 0.3;
const FALLS: f32 = 0.42;
/// Where a hand lets go.
const LETS_GO: f32 = 0.84;

/// How far along its share a time is: what is short has more room.
fn along(seconds: f32) -> f32 {
    (seconds / LONGEST).clamp(0.0, 1.0).powf(0.4)
}

fn seconds(along: f32) -> f32 {
    LONGEST * along.clamp(0.0, 1.0).powf(2.5)
}

fn shapes(r: &mut RegionUi<'_>, from: Pos2) -> Vec<RegionEvent> {
    let z = r.zoom;
    let mut out = Vec::new();
    let picture = at(0.0, 0.0, SHAPES, PICTURE, z, from);
    ground(r, picture);
    let key = |i: usize| NUMBERS[i].key;
    let drawn = [
        Drawn {
            name: "Filter",
            keys: [
                mini::FILTER_ATTACK,
                mini::FILTER_DECAY,
                mini::FILTER_SUSTAIN,
            ]
            .map(key),
            live: mini::FILTER,
            ink: r.theme.port(PortType::SoundNumber),
        },
        Drawn {
            name: "Loudness",
            keys: [mini::LOUD_ATTACK, mini::LOUD_DECAY, mini::LOUD_SUSTAIN].map(key),
            live: mini::LOUD,
            ink: r.theme.accent(),
        },
    ];
    let inside = picture.shrink2(vec2(6.0, 14.0) * z);
    let inside = inside.with_max_y(picture.max.y - 6.0 * z);
    let spots = [0, 1].map(|i| spots(r, inside, &drawn[i]));
    for (i, one) in drawn.iter().enumerate() {
        let corner = picture.right_top() + vec2(-6.0 - 52.0 * (1 - i) as f32, 3.0) * z;
        r.caption(corner, Align2::RIGHT_TOP, one.name, one.ink);
        out.extend(envelope(r, picture, inside, one, spots, i));
    }
    out.extend(grid_of(
        r,
        from,
        CELL,
        [drawn[0].ink, drawn[1].ink],
        [
            &[
                (mini::FILTER_ATTACK, "Attack"),
                (mini::FILTER_DECAY, "Decay"),
                (mini::FILTER_SUSTAIN, "Sustain"),
                (mini::HARD_FILTER, "Velocity"),
            ],
            &[
                (mini::LOUD_ATTACK, "Attack"),
                (mini::LOUD_DECAY, "Decay"),
                (mini::LOUD_SUSTAIN, "Sustain"),
                (mini::HARD_LOUD, "Velocity"),
            ],
        ],
    ));
    out
}

/// Where an envelope over `inside` is up, and where it has come down to Sustain: its two handles.
fn spots(r: &RegionUi<'_>, inside: Rect, one: &Drawn) -> [Pos2; 2] {
    let [rise, fall] = [0, 1].map(|i| along(r.node.number(one.keys[i])));
    let held = r.node.number(one.keys[2]).clamp(0.0, 1.0);
    let top = inside.min.x + rise * RISES * inside.width();
    [
        pos2(top, inside.min.y),
        pos2(
            top + fall * FALLS * inside.width(),
            inside.max.y - held * inside.height(),
        ),
    ]
}

/// What the pointer takes a handle by that no other is near.
fn round(spot: Pos2, z: f32) -> Rect {
    Rect::from_center_size(spot, vec2(NEAR, NEAR) * 2.0 * z)
}

/// What the pointer takes a handle of the two envelopes by. Between two that are near, each has its own
/// half. Of two in one place, the Filter's has the upper half and Loudness' the lower, and of one
/// envelope's own the peak has the left.
fn hold(spots: [[Pos2; 2]; 2], (envelope, end): (usize, usize), z: f32) -> Rect {
    let spot = spots[envelope][end];
    let mut hold = round(spot, z);
    for (i, j) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        if (i, j) == (envelope, end) {
            continue;
        }
        let (other, off) = (spots[i][j], spots[i][j] - spot);
        let middle = spot + off * 0.5;
        let is_one_place = off == vec2(0.0, 0.0);
        if !hold.intersects(round(other, z)) {
            continue;
        }
        let is_across = if is_one_place {
            i == envelope
        } else {
            off.x.abs() >= off.y.abs()
        };
        match is_across {
            true if off.x > 0.0 || (is_one_place && end < j) => {
                hold.max.x = hold.max.x.min(middle.x);
            }
            true => hold.min.x = hold.min.x.max(middle.x),
            false if off.y > 0.0 || (is_one_place && envelope < i) => {
                hold.max.y = hold.max.y.min(middle.y);
            }
            false => hold.min.y = hold.min.y.max(middle.y),
        }
    }
    hold
}

/// An envelope over `inside`, its two handles, and what a hand did to them: the one at `place` of
/// both.
fn envelope(
    r: &RegionUi<'_>,
    picture: Rect,
    inside: Rect,
    one: &Drawn,
    spots: [[Pos2; 2]; 2],
    place: usize,
) -> Vec<RegionEvent> {
    let z = r.zoom;
    let [attack, decay, sustain] = one.keys;
    let fall = along(r.node.number(decay));
    let up = |level: f32| inside.max.y - level * inside.height();
    let across = |part: f32| inside.min.x + part * inside.width();
    let [peak, rest] = spots[place];
    let lets_go = across(LETS_GO);
    let releases = r.node.option("release") == "on";
    let gone = if releases {
        across(LETS_GO + (1.0 - LETS_GO) * (0.1 + 0.9 * fall))
    } else {
        across(LETS_GO + 0.01)
    };
    let mut points = vec![pos2(inside.min.x, up(0.0))];
    // A rise bends over and a fall comes to rest, as they sound.
    let bend = |points: &mut Vec<Pos2>, to: Pos2, by: f32| {
        let from = *points.last().unwrap_or(&to);
        points.extend((1..=12).map(|i| {
            let part = i as f32 / 12.0;
            let done = (1.0 - (-by * part).exp()) / (1.0 - (-by).exp());
            pos2(
                from.x + (to.x - from.x) * part,
                from.y + (to.y - from.y) * done,
            )
        }));
    };
    bend(&mut points, peak, 1.4);
    bend(&mut points, rest, 3.0);
    points.push(pos2(lets_go, rest.y));
    bend(&mut points, pos2(gone, up(0.0)), 3.0);
    let painter =
        r.ui.painter()
            .with_clip_rect(picture.intersect(r.ui.clip_rect()));
    fill(&painter, &points, up(0.0), one.ink.gamma_multiply(0.10));
    painter.add(Shape::line(points, Stroke::new(1.5 * z, one.ink)));
    let live = synth::level(r, one.live);
    if live > 0.0 {
        // On the right edge, where no part of the drawing is.
        let x = picture.max.x - if one.live == mini::LOUD { 2.0 } else { 5.0 } * z;
        painter.vline(x, up(live)..=up(0.0), Stroke::new(2.0 * z, one.ink));
    }
    let mut out = Vec::new();
    let part = format!("{} peak", one.name.to_lowercase());
    out.extend(handle(
        r,
        &part,
        (peak, hold(spots, (place, 0), z)),
        inside,
        one.ink,
        &[attack],
        |to| {
            let part = (to.x - inside.min.x) / inside.width() / RISES;
            vec![r.node.fitted(attack, seconds(part))]
        },
    ));
    let part = format!("{} sustain", one.name.to_lowercase());
    out.extend(handle(
        r,
        &part,
        (rest, hold(spots, (place, 1), z)),
        inside,
        one.ink,
        &[decay, sustain],
        |to| {
            let part = (to.x - peak.x) / inside.width() / FALLS;
            let level = (inside.max.y - to.y) / inside.height();
            vec![
                r.node.fitted(decay, seconds(part)),
                r.node.fitted(sustain, level),
            ]
        },
    ));
    out
}

/// Where a drag of a handle has got to.
#[derive(Clone, Copy)]
struct Drag(Pos2);

/// A handle at `spot`, taken by `hold`, and what a hand moving it inside `within` writes, which `set` says. `Shift` is
/// finer, `Escape` puts it back, and a double click gives `keys` what a new node has.
fn handle(
    r: &RegionUi<'_>,
    part: &str,
    (spot, hold): (Pos2, Rect),
    within: Rect,
    ink: Color32,
    keys: &[&'static str],
    set: impl Fn(Pos2) -> Vec<(&'static str, ControlValue)>,
) -> Option<RegionEvent> {
    let z = r.zoom;
    let name = r.name(&format!("{part} handle"));
    let id: Id = r.ui.id().with(("synth handle", &name));
    let response = r.ui.interact(hold, id, Sense::click_and_drag());
    crate::ui::accessible(&response, WidgetType::Slider, &name);
    crate::ui::cursor(&response, CursorIcon::Grab);
    let is_hot = response.hovered() || response.dragged();
    let painter = r.ui.painter();
    let size = if is_hot { 4.5 } else { 3.5 } * z;
    let middle = if is_hot { ink } else { r.theme.well() };
    painter.circle(spot, size, middle, Stroke::new(1.5 * z, ink));
    if crate::ui::clicked_twice(&response) {
        let new = keys
            .iter()
            .map(|key| r.node.fitted(key, r.node.def.number(key)));
        return Some(RegionEvent::Controls(new.collect()));
    }
    let memory = id.with("drag");
    if r.puts_back::<Drag>(memory) {
        return Some(RegionEvent::PutBack);
    }
    if !response.dragged() {
        r.ui.data_mut(|d| d.remove::<Drag>(memory));
        return None;
    }
    let was = r.ui.data(|d| d.get_temp::<Drag>(memory));
    let by = response.drag_delta();
    let is_fine = r.ui.input(|i| i.modifiers.shift);
    let to = was.map_or(spot, |drag| drag.0) + if is_fine { by * 0.1 } else { by };
    r.ui.data_mut(|d| d.insert_temp(memory, Drag(to)));
    (by != vec2(0.0, 0.0)).then(|| RegionEvent::Controls(set(within.clamp(to))))
}

/// What a picture is drawn on.
fn ground(r: &RegionUi<'_>, picture: Rect) {
    let radius = CornerRadius::same(theme::RADIUS_SM);
    let painter = r.ui.painter();
    painter.rect_filled(picture, radius, r.theme.well());
    let stroke = Stroke::new(r.zoom.max(1.0), r.theme.edge());
    painter.rect_stroke(picture, radius, stroke, StrokeKind::Outside);
}

fn title(r: &RegionUi<'_>, picture: Rect, words: &str, ink: Color32, align: Align2) {
    let corner = picture.right_top() + vec2(-6.0, 3.0) * r.zoom;
    r.caption(corner, align, words, ink);
}

/// What is under a line, down to `foot`.
fn fill(painter: &eframe::egui::Painter, line: &[Pos2], foot: f32, ink: Color32) {
    let mut mesh = eframe::egui::Mesh::default();
    for point in line {
        mesh.colored_vertex(*point, ink);
        mesh.colored_vertex(pos2(point.x, foot), ink);
    }
    for i in 0..line.len().saturating_sub(1) as u32 {
        let at = 2 * i;
        mesh.add_triangle(at, at + 1, at + 2);
        mesh.add_triangle(at + 1, at + 2, at + 3);
    }
    painter.add(Shape::mesh(mesh));
}
