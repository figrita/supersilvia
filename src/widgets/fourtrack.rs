// SPDX-License-Identifier: AGPL-3.0-or-later

//! A Four-Track's face: a lane a track, with its buttons, its wave and its strip of the mixer, and one
//! playhead over them all.
//!
//! **A wave is picked up as a file is**, so a track is dragged onto a timeline, onto the canvas, where it
//! is a Tape, or onto another lane. A right click has the timelines in a menu ([`placed`]).
//!
//! A Level or a Pan with a cable in it shows what the cable has it at.

use super::{RegionDef, RegionEvent, RegionUi, placed};
use crate::graph::{Node, PortType};
use crate::nodes::cpu::{TapeTrack, Tracks};
use crate::nodes::sound::fourtrack::{KEYS, Keys, TRACKS};
use crate::ui::{number, theme, wave};
use eframe::egui::{
    Align2, Color32, CornerRadius, CursorIcon, Pos2, Rect, Sense, Stroke, WidgetType, pos2, vec2,
};

pub const FOUR_TRACK: RegionDef = RegionDef {
    size: |_: &Node, _| TOP + TRACKS as f32 * (LANE + GAP) + FOOT,
    show,
    claims_pointer: true,
    width: Some(2.0 * SIDE + HEAD + WAVE + 4.0 * (CELL + GAP)),
    takes: Some(takes),
};

const SIDE: f32 = 10.0;
/// The line of words over the lanes, a lane, and what is under the last.
const TOP: f32 = 20.0;
const LANE: f32 = 38.0;
const FOOT: f32 = 6.0;
const GAP: f32 = 4.0;

/// The track's buttons, its wave, and a number.
const BUTTON: f32 = 18.0;
const HEAD: f32 = 3.0 * (BUTTON + 2.0) + 14.0 + GAP;
const WAVE: f32 = 190.0;
const CELL: f32 = 72.0;

/// The least that is seen across a lane while it is not known how long the tape will be, in seconds.
const LEAST: f32 = 4.0;

/// Where a lane is in a region at `rect`.
fn lane(rect: Rect, zoom: f32, track: usize) -> Rect {
    let y = TOP + track as f32 * (LANE + GAP);
    let at = rect.min + vec2(SIDE, y) * zoom;
    Rect::from_min_size(at, vec2(rect.width() - 2.0 * SIDE * zoom, LANE * zoom))
}

/// The track a file dropped at `at` goes on and those after it, or beside the lanes those with none.
fn takes(node: &Node, rect: Rect, at: Pos2) -> Vec<&'static str> {
    let on = (0..TRACKS).find(|track| lane(rect, 1.0, *track).expand(GAP * 0.5).contains(at));
    let keys = KEYS[on.unwrap_or(0)..].iter().map(|keys| keys.file);
    keys.filter(|key| on.is_some() || node.option(key).is_empty())
        .collect()
}

fn show(r: &mut RegionUi<'_>) -> Vec<RegionEvent> {
    let nothing = Tracks::default();
    let tape = r.live.tracks.unwrap_or(&nothing);
    let z = r.zoom;
    let at = tape.at.unwrap_or(0.0);
    let is_growing = tape.each.iter().any(|track| track.records) && at >= tape.long - 0.1;
    // Twice as far each time, so that what is drawn stands still between.
    let long = if is_growing {
        LEAST * (tape.long / LEAST).max(1.0).log2().ceil().exp2()
    } else {
        tape.long
    };
    let top = r.rect.min.y + (TOP - 5.0) * z;
    let words = format!("{} / {}", clock(at), clock(tape.long));
    let ink = r.theme.text_secondary();
    let waves = r.rect.min.x + (SIDE + HEAD) * z;
    r.caption(pos2(waves, top), Align2::LEFT_BOTTOM, &words, ink);
    for (column, label) in ["Level", "Pan", "Low", "High"].into_iter().enumerate() {
        let x = waves + (WAVE + GAP + column as f32 * (CELL + GAP)) * z;
        r.caption(pos2(x, top), Align2::LEFT_BOTTOM, label, ink);
    }
    let mut out = Vec::new();
    for (track, keys) in KEYS.iter().enumerate() {
        let rect = lane(r.rect, z, track);
        out.extend(head(r, rect, track, keys));
        let wave = Rect::from_min_size(
            rect.min + vec2(HEAD * z, 0.0),
            vec2(WAVE * z, rect.height()),
        );
        out.extend(one(r, wave, track, tape.each.get(track), long));
        let numbers = [keys.level, keys.pan, keys.low, keys.high];
        for (column, key) in numbers.into_iter().enumerate() {
            let x = wave.max.x + (GAP + column as f32 * (CELL + GAP)) * z;
            let y = rect.center().y - number::HEIGHT * 0.5 * z;
            let size = vec2(CELL, number::HEIGHT) * z;
            out.extend(knob(r, Rect::from_min_size(pos2(x, y), size), key));
        }
    }
    if let Some(at) = tape.at.filter(|_| long > 0.0) {
        let x = waves + (at / long).clamp(0.0, 1.0) * WAVE * z;
        let stroke = Stroke::new(1.5 * z, r.theme.accent());
        let [first, last] = [0, TRACKS - 1].map(|track| lane(r.rect, z, track));
        r.ui.painter().vline(x, first.min.y..=last.max.y, stroke);
    }
    out
}

fn clock(seconds: f32) -> String {
    let tenths = (seconds * 10.0) as u32;
    format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
}

/// The track's number, and whether it is armed, silent, or heard alone.
fn head(r: &mut RegionUi<'_>, lane: Rect, track: usize, keys: &Keys) -> Vec<RegionEvent> {
    let z = r.zoom;
    r.caption(
        lane.left_center(),
        Align2::LEFT_CENTER,
        &(track + 1).to_string(),
        r.theme.text_primary(),
    );
    let (red, lit) = (r.theme.danger(), r.theme.accent());
    let buttons = [
        (
            "●",
            keys.arm,
            red,
            "Record on this track when Rec is pressed",
        ),
        ("M", keys.mute, r.theme.text_secondary(), "Mute"),
        (
            "S",
            keys.solo,
            lit,
            "Solo: hear only the tracks that have this",
        ),
    ];
    let each = buttons.into_iter().enumerate();
    let pressed = each.filter_map(|(i, (caption, key, ink, says))| {
        let x = lane.min.x + (14.0 + i as f32 * (BUTTON + 2.0)) * z;
        let middle = pos2(x + BUTTON * 0.5 * z, lane.center().y);
        let rect = Rect::from_center_size(middle, vec2(BUTTON, number::HEIGHT) * z);
        toggle(r, rect, (caption, key), ink, says)
    });
    pressed.collect()
}

/// A button that is an option of the node's, on or off.
fn toggle(
    r: &RegionUi<'_>,
    rect: Rect,
    (caption, key): (&str, &'static str),
    ink: Color32,
    says: &str,
) -> Option<RegionEvent> {
    let name = r.name(key);
    let is_on = r.node.option(key) == crate::nodes::ON;
    let response =
        r.ui.interact(rect, r.ui.id().with(("track", &name)), Sense::click());
    crate::ui::pointing(&response);
    let ground = match (is_on, response.hovered()) {
        (true, _) => ink,
        (_, true) => r.theme.bg_hover(),
        _ => r.theme.bg_interactive(),
    };
    let painter = r.ui.painter();
    let radius = CornerRadius::same(theme::RADIUS_SM);
    crate::ui::surface::raised(painter, rect, radius, ground, r.theme.edge());
    let words = if is_on {
        r.theme.bg_sunken()
    } else if caption == "●" {
        ink
    } else {
        r.theme.text_primary()
    };
    r.caption(rect.center(), Align2::CENTER_CENTER, caption, words);
    crate::ui::accessible(&response, WidgetType::Checkbox, &name);
    let is_clicked = response.clicked();
    response.on_hover_text(says);
    is_clicked.then_some(RegionEvent::Option {
        key,
        value: if is_on {
            crate::nodes::OFF
        } else {
            crate::nodes::ON
        },
    })
}

/// A track's wave, `long` seconds across.
fn one(
    r: &RegionUi<'_>,
    rect: Rect,
    track: usize,
    now: Option<&TapeTrack>,
    long: f32,
) -> Option<RegionEvent> {
    let keys = &KEYS[track];
    let name = r.name(&format!("{} wave", keys.input));
    let id = r.ui.id().with(("track wave", &name));
    let response = r.ui.interact(rect, id, Sense::click_and_drag());
    crate::ui::accessible(&response, WidgetType::Other, &name);
    let painter = r.ui.painter();
    painter.rect_filled(rect, 0.0, r.theme.well());
    let has_file = !r.node.option(keys.file).is_empty();
    if has_file {
        crate::ui::cursor(&response, CursorIcon::Grab);
    }
    let sound = now.and_then(|now| now.wave.as_ref());
    let records = now.is_some_and(|now| now.records);
    if let Some(sound) = sound.filter(|_| long > 0.0) {
        let is_muted = r.node.option(keys.mute) == crate::nodes::ON;
        let ink = if records {
            r.theme.danger()
        } else if is_muted {
            r.theme.port(PortType::SoundNumber).gamma_multiply(0.3)
        } else {
            r.theme.port(PortType::SoundNumber)
        };
        let seconds = sound.peaks.len() as f64 / sound.rate.max(1e-9);
        let part = (seconds / f64::from(long)).min(1.0);
        let wide = f64::from(rect.width()).max(1.0);
        painter
            .with_clip_rect(rect.intersect(r.ui.clip_rect()))
            .add(wave::strip(
                rect.shrink2(vec2(0.0, 2.0 * r.zoom)),
                0..=(wide * part).ceil() as i64,
                |point| {
                    let at = point as f64 / wide * f64::from(long);
                    let each = f64::from(long) / wide;
                    (sound.between(at, at + each), ink)
                },
            ));
    }
    if records {
        let stroke = Stroke::new(r.zoom.max(1.0), r.theme.danger());
        let inside = eframe::egui::StrokeKind::Inside;
        painter.rect_stroke(rect, 0.0, stroke, inside);
    } else if sound.is_none() {
        let is_armed = r.node.option(keys.arm) == crate::nodes::ON;
        let words = match now {
            Some(now) if now.is_broken => "This file cannot be read",
            Some(now) if now.is_coming => "Reading the file",
            _ if r.source(keys.input).is_none() => "Cable or drop a sound",
            _ if is_armed => "Press Rec to record",
            _ => "Arm it to record",
        };
        let ink = r.theme.text_muted();
        r.caption(rect.center(), Align2::CENTER_CENTER, words, ink);
    }
    placed::sound(r, &response, keys.file, "this track")
}

/// One of its numbers, or what a cable has it at.
fn knob(r: &mut RegionUi<'_>, rect: Rect, key: &'static str) -> Option<RegionEvent> {
    if r.source(key).is_none() {
        return r.number(rect, key);
    }
    let is_sound = r
        .live
        .arriving
        .is_some_and(|a| a.uniforms.arriving(r.source(key)).is_none());
    let (words, ty) = if is_sound {
        ("sound".to_owned(), PortType::SoundNumber)
    } else {
        (format!("{:.2}", r.number_now(key)), PortType::UniformNumber)
    };
    let ink = r.theme.port(ty);
    r.caption(rect.center(), Align2::CENTER_CENTER, &words, ink);
    None
}
