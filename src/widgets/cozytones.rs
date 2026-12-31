// SPDX-License-Identifier: AGPL-3.0-or-later

//! A Cozy Tones' face: which tone, a picture of its two waves and of how they come and go, and what is
//! set about them under it.
//!
//! **The two waves have an ink each**, and it is the same one in both pictures. A wave is as bright on the left as it is
//! loud in the loudest note.

use super::synth::{self, CONTROL, labelled, switch};
use super::{RegionDef, RegionEvent, RegionUi};
use crate::graph::PortType;
use crate::nodes::sound::cozytones::{self as cozy, NUMBERS, tones};
use crate::ui::theme;
use eframe::egui::{
    Align2, Color32, CornerRadius, Pos2, Rect, Shape, Stroke, StrokeKind, pos2, vec2,
};

pub const COZY_TONES: RegionDef = RegionDef {
    size: |_, _| TOP + synth::BAR + SPACE + HIGH + SIDE,
    show,
    claims_pointer: true,
    width: Some(2.0 * SIDE + WIDE),
    takes: None,
};

/// Between the body's edge and what is drawn, and between two lines of it.
const SIDE: f32 = 10.0;
const TOP: f32 = 6.0;
const SPACE: f32 = 8.0;
const GAP: f32 = 4.0;

const WIDE: f32 = 420.0;
const PICTURE: f32 = 92.0;
const LINE: f32 = CONTROL + SPACE;
const HIGH: f32 = PICTURE + SPACE + 3.0 * LINE - SPACE;

/// How long the picture of a tone's loudness is, and when the key goes up in it, in seconds.
const LASTS: f32 = 2.5;
const HELD: f32 = 2.2;

fn show(r: &mut RegionUi<'_>) -> Vec<RegionEvent> {
    let z = r.zoom;
    let from = r.rect.min + vec2(SIDE, TOP) * z;
    let cell = |x: f32, y: f32, wide: f32, high: f32| {
        Rect::from_min_size(from + vec2(x, y) * z, vec2(wide, high) * z)
    };
    let now = r.node.option("tone").to_owned();
    let mut out = Vec::new();
    let (bar, mono) = synth::mono(r, cell(0.0, 0.0, WIDE, synth::BAR));
    out.extend(mono);
    let mut picked = synth::bar(r, bar, tones::NAMES, &now);
    let top = synth::BAR + SPACE;
    if synth::is_browsing(r) {
        let list = cell(0.0, top, WIDE, HIGH);
        picked = synth::presets(r, list, 3, tones::NAMES, &now).or(picked);
    } else {
        let half = (WIDE - SPACE) / 2.0;
        waves(r, cell(0.0, top, half, PICTURE));
        times(r, cell(half + SPACE, top, half, PICTURE));
        let y = top + PICTURE + SPACE;
        out.extend(switch(r, cell(0.0, y, half, CONTROL), "mod", "Mod"));
        let right = cell(half + SPACE, y, half, CONTROL);
        out.extend(switch(r, right, "vibrato", "Vibrato"));
        let y = y + LINE;
        let release = cell(0.0, y, half, CONTROL);
        out.extend(switch(r, release, "release", "Release"));
        // The vibrato's two are under it.
        let two = (half - GAP) / 2.0;
        let of = |i: usize| (i as f32 * (two + GAP) + half + SPACE, y, two);
        let four = (WIDE - 3.0 * GAP) / 4.0;
        let under = |i: usize| (i as f32 * (four + GAP), y + LINE, four);
        for (place, (x, y, wide)) in [
            (cozy::RATE, of(0)),
            (cozy::DEPTH, of(1)),
            (cozy::TOUCH, under(0)),
            (cozy::BATTERY, under(1)),
            (cozy::SPEAKER, under(2)),
            (cozy::NOISE, under(3)),
        ] {
            let of = &NUMBERS[place];
            out.extend(labelled(r, cell(x, y, wide, CONTROL), of.key, of.label));
        }
    }
    if let Some(tone) = picked {
        out.push(RegionEvent::Option {
            key: "tone",
            value: tones::NAMES[tone].0,
        });
    }
    out
}

/// Which tone and which of its settings the node has.
fn chosen(r: &RegionUi<'_>) -> (usize, usize) {
    let place = |all: crate::nodes::Choices, key: &str| {
        let now = r.node.option(key);
        all.iter().position(|(key, _)| *key == now).unwrap_or(0)
    };
    (place(tones::NAMES, "tone"), place(tones::MODS, "mod"))
}

/// The ink of A and of B.
fn inks(r: &RegionUi<'_>) -> [Color32; 2] {
    [r.theme.port(PortType::SoundNumber), r.theme.accent()]
}

fn ground(r: &RegionUi<'_>, rect: Rect) {
    let edge = Stroke::new(r.zoom.max(1.0), r.theme.border_subtle());
    r.ui.painter().rect(
        rect,
        CornerRadius::same(theme::RADIUS_SM),
        r.theme.well(),
        edge,
        StrokeKind::Inside,
    );
}

/// The two waves over the four turns that they repeat after, one over the other.
fn waves(r: &RegionUi<'_>, rect: Rect) {
    ground(r, rect);
    let (tone, setting) = chosen(r);
    let all = cozy::waves(tone, setting);
    let z = r.zoom;
    let inner = rect.shrink2(vec2(18.0, 6.0) * z);
    let high = inner.height() / 2.0;
    for (w, ink) in inks(r).into_iter().enumerate() {
        let one = all.map(|both| both[w] as f32);
        let low = one.iter().copied().fold(0.0, f32::min);
        let top = one.iter().copied().fold(0.0, f32::max);
        // Each as large as there is room for, but one of a step or two, which would look like a loud one.
        let size = (high - 8.0 * z) / (top - low).max(6.0);
        let middle = inner.min.y + high * (w as f32 + 0.5) + f32::midpoint(top, low) * size;
        let wide = inner.width() / one.len() as f32;
        let mut points: Vec<Pos2> = vec![pos2(inner.min.x, middle)];
        for (i, v) in one.iter().enumerate() {
            let y = middle - v * size;
            let x = inner.min.x + i as f32 * wide;
            points.extend([pos2(x, y), pos2(x + wide, y)]);
        }
        let loud = synth::level(r, w);
        let line = Stroke::new(1.5 * z, ink.gamma_multiply(0.5 + 0.5 * loud));
        r.ui.painter().add(Shape::line(points, line));
        let name = pos2(rect.min.x + 8.0 * z, inner.min.y + high * (w as f32 + 0.5));
        r.caption(name, Align2::LEFT_CENTER, ["A", "B"][w], ink);
    }
}

/// How loud each of the two is from when a key goes down to after it goes up.
fn times(r: &RegionUi<'_>, rect: Rect) {
    ground(r, rect);
    let z = r.zoom;
    let inner = rect.shrink(6.0 * z);
    let many = (inner.width() / 1.5).ceil().max(32.0) as usize;
    let seconds = f64::from(LASTS) / many as f64;
    let all = cozy::drawn(chosen(r), many, seconds, f64::from(HELD));
    let up = inner.min.x + inner.width() * HELD / LASTS;
    let edge = Stroke::new(z.max(1.0), r.theme.border_subtle());
    r.ui.painter().vline(up, inner.y_range(), edge);
    for (w, ink) in inks(r).into_iter().enumerate().rev() {
        let points = all.iter().enumerate().map(|(i, both)| {
            let x = inner.min.x + inner.width() * i as f32 / (many - 1) as f32;
            pos2(x, inner.max.y - both[w] * (inner.height() - 2.0 * z))
        });
        let line = Stroke::new(1.5 * z, ink);
        r.ui.painter().add(Shape::line(points.collect(), line));
    }
}
