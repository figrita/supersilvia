// SPDX-License-Identifier: AGPL-3.0-or-later

//! A sound file along its length: its wave, where it is playing, and the two handles that say which
//! part of it plays.
//!
//! **A click on the wave is a preview**, so a file just dropped is heard with one click: on the
//! speakers and nowhere else, whatever is cabled to the node, until it ends or a second click. A handle is its input's own knob drawn
//! where it is in the sound: one value, moved by either. One with a cable in it shows where the
//! cable has it and is not to be dragged.
//!
//! A handle under the pointer answers the keys a number does: the arrows, `D` for where it was on a
//! new node, and `Escape` while it is dragged.

use super::{RegionDef, RegionEvent, RegionUi};
use crate::graph::{Node, PortType};
use crate::nodes::cpu::Touch;
use crate::nodes::sound::soundfile::{END, START};
use crate::ui::{canvas, theme, wave};
use eframe::egui::{
    Align2, Color32, CursorIcon, FontId, Id, Key, Rect, Sense, Stroke, StrokeKind, WidgetType,
    pos2, vec2,
};

pub const SAMPLE: RegionDef = RegionDef {
    size: |_: &Node, _| PAD + HEIGHT + WORDS,
    show,
    claims_pointer: true,
    width: Some(canvas::SCOPE_NODE_WIDTH),
};

/// The band's padding round the wave, the wave's own height, and the line under it.
const PAD: f32 = 8.0;
const HEIGHT: f32 = 76.0;
const WORDS: f32 = 18.0;

/// How near a handle the pointer takes hold of it, and the grip at its top, in world units.
const NEAR: f32 = 7.0;
const GRIP: [f32; 2] = [7.0, 12.0];

/// The least there is between the two handles, as a part of the file.
const APART: f32 = 0.002;

/// A handle: its input, where it is, and whether a cable has it there.
#[derive(Clone, Copy)]
struct Handle {
    key: &'static str,
    at: f32,
    is_cabled: bool,
}

/// A handle being dragged: where it was before, and where the pointer has it.
#[derive(Clone, Copy)]
struct Drag {
    began: f32,
    at: f32,
}

fn show(r: &mut RegionUi<'_>) -> Vec<RegionEvent> {
    let area = r.rect.shrink(PAD * r.zoom);
    let area = area.with_max_y(area.min.y + HEIGHT * r.zoom);
    r.ui.painter().rect_filled(area, 0.0, r.theme.well());
    if r.zoom < 0.4 {
        return Vec::new();
    }
    let sample = r.live.sample;
    let words = match sample.map(|s| &s.wave) {
        Some(Some(Ok(_))) => None,
        Some(Some(Err(_))) => Some(("This file cannot be read", r.theme.danger())),
        Some(None) => Some(("Reading the file", r.theme.text_secondary())),
        None => Some(("No file", r.theme.text_muted())),
    };
    if let Some((words, ink)) = words {
        let font = FontId::proportional(theme::font_size(theme::FONT_TINY, r.zoom));
        r.ui.painter()
            .text(area.center(), Align2::CENTER_CENTER, words, font, ink);
        return Vec::new();
    }
    let handles = [(START, 0), (END, 1)].map(|(key, side)| {
        let is_cabled = r.source(key).is_some();
        // A sound on an input is on no frame, so where it has the handle is what the sound says.
        let sounds = is_cabled
            && r.live
                .arriving
                .is_some_and(|a| a.uniforms.arriving(r.source(key)).is_none());
        let said = sample.and_then(|s| s.part).filter(|_| sounds);
        let at = said.map_or_else(|| r.number_now(key), |part| part[side]);
        Handle {
            key,
            at: at.clamp(0.0, 1.0),
            is_cabled,
        }
    });
    let mut out = Vec::from_iter(click(r, area));
    paint(r, area, handles.map(|h| h.at));
    let across = |at: f32| area.min.x + area.width() * at;
    // Between two that are near, each has its own half.
    let middle = across(f32::midpoint(handles[0].at, handles[1].at));
    let other = [handles[1].at, handles[0].at];
    for (side, handle) in handles.into_iter().enumerate() {
        let near = NEAR * r.zoom;
        let x = across(handle.at);
        let mut hold = Rect::from_x_y_ranges(x - near..=x + near, area.y_range());
        if (side == 0) == (handles[0].at <= handles[1].at) {
            hold.max.x = hold.max.x.min(middle);
        } else {
            hold.min.x = hold.min.x.max(middle);
        }
        let bounds = if side == 0 {
            (0.0, other[side] - APART)
        } else {
            (other[side] + APART, 1.0)
        };
        out.extend(hold_handle(r, area, hold, handle, side, bounds));
    }
    out
}

/// A click on the wave plays it, or stops that.
fn click(r: &RegionUi<'_>, area: Rect) -> Option<RegionEvent> {
    let grab = r.grab.as_ref()?;
    if grab.hovered() {
        crate::ui::cursor(grab, CursorIcon::PointingHand);
    }
    let at = grab.interact_pointer_pos();
    let is_on = grab.clicked() && at.is_some_and(|at| area.contains(at));
    is_on.then_some(RegionEvent::Touch(Touch::Preview))
}

fn paint(r: &RegionUi<'_>, area: Rect, ends: [f32; 2]) {
    let Some(Some(Ok(sound))) = r.live.sample.map(|s| &s.wave) else {
        return;
    };
    let painter =
        r.ui.painter()
            .with_clip_rect(area.intersect(r.ui.clip_rect()));
    let seconds = sound.peaks.len() as f64 / sound.rate.max(1e-9);
    let (from, to) = (ends[0].min(ends[1]), ends[0].max(ends[1]));
    let across = |at: f32| area.min.x + area.width() * at;
    let part = Rect::from_x_y_ranges(across(from)..=across(to), area.y_range());
    painter.rect_filled(part, 0.0, r.theme.bg_primary());
    let ink = r.theme.port(PortType::SoundNumber);
    let dim = ink.gamma_multiply(0.3);
    let wide = f64::from(area.width()).max(1.0);
    painter.add(wave::strip(
        area.shrink2(vec2(0.0, 3.0 * r.zoom)),
        0..=wide.ceil() as i64,
        |point| {
            let at = point as f64 / wide;
            let peak = sound.between(at * seconds, (at + 1.0 / wide) * seconds);
            let plays = (f64::from(from)..=f64::from(to)).contains(&at);
            (peak, if plays { ink } else { dim })
        },
    ));
    let long = seconds * f64::from(to - from);
    r.caption(
        pos2(area.max.x, area.max.y + 2.0 * r.zoom),
        Align2::RIGHT_TOP,
        &format!("{long:.2} s"),
        r.theme.text_secondary(),
    );
    if let Some(at) = r.live.playhead {
        let stroke = Stroke::new(1.5 * r.zoom, r.theme.accent());
        painter.vline(across(at), area.y_range(), stroke);
    }
}

/// Draw a handle, and take what a hand does to it.
fn hold_handle(
    r: &RegionUi<'_>,
    area: Rect,
    hold: Rect,
    handle: Handle,
    side: usize,
    (low, high): (f32, f32),
) -> Option<RegionEvent> {
    let Handle { key, at, is_cabled } = handle;
    let name = r.name(&format!("{key} handle"));
    let id = r.ui.id().with(("sample handle", r.id, key));
    let sense = if is_cabled {
        Sense::hover()
    } else {
        Sense::click_and_drag()
    };
    let response = r.ui.interact(hold, id, sense);
    crate::ui::accessible(&response, WidgetType::Slider, &name);
    let is_hot = !is_cabled && (response.hovered() || response.dragged());
    line(r, area, at, side, is_cabled, is_hot);
    if is_cabled {
        response.on_hover_text("A cable moves this end.");
        return None;
    }
    crate::ui::cursor(&response, CursorIcon::ResizeHorizontal);
    let set = |to: f32| {
        let to = r
            .node
            .fitted(key, to.clamp(low.max(0.0).min(high), high.max(low)));
        RegionEvent::Controls(vec![to])
    };
    if crate::ui::clicked_twice(&response) {
        return Some(set(r.node.def.number(key)));
    }
    let memory: Id = id.with("drag");
    if !response.dragged() {
        r.ui.data_mut(|d| d.remove::<Drag>(memory));
        return is_hot.then(|| keys(r, key, at)).flatten().map(set);
    }
    let shift = r.ui.input(|i| i.modifiers.shift);
    let mut drag =
        r.ui.data(|d| d.get_temp(memory))
            .unwrap_or(Drag { began: at, at });
    if r.ui
        .ctx()
        .input_mut(|i| i.consume_key(eframe::egui::Modifiers::NONE, Key::Escape))
    {
        r.ui.ctx().stop_dragging();
        r.ui.data_mut(|d| d.remove::<Drag>(memory));
        return Some(set(drag.began));
    }
    let by = response.drag_delta().x / area.width().max(1.0);
    drag.at += if shift { by * 0.1 } else { by };
    r.ui.data_mut(|d| d.insert_temp(memory, drag));
    (by != 0.0).then(|| set(drag.at))
}

/// What the keys make of a handle that is at `at`, under the pointer.
fn keys(r: &RegionUi<'_>, key: &'static str, at: f32) -> Option<f32> {
    r.ui.ctx().input_mut(|i| {
        let held = i.modifiers;
        let step = match (held.shift, held.command || held.ctrl) {
            (true, _) => 0.001,
            (_, true) => 0.1,
            _ => 0.01,
        };
        let ways = [
            (Key::ArrowRight, step),
            (Key::ArrowUp, step),
            (Key::ArrowLeft, -step),
            (Key::ArrowDown, -step),
        ];
        let by = ways.into_iter().find(|(key, _)| i.consume_key(held, *key));
        let to_new = i.consume_key(eframe::egui::Modifiers::NONE, Key::D);
        (by.map(|(_, by)| at + by)).or(to_new.then(|| r.node.def.number(key)))
    })
}

/// The line of a handle, with a grip inside the part that plays: a hollow one where a cable has it.
fn line(r: &RegionUi<'_>, area: Rect, at: f32, side: usize, is_cabled: bool, is_hot: bool) {
    let painter = r.ui.painter();
    let x = area.min.x + area.width() * at;
    let ink: Color32 = match (is_cabled, is_hot) {
        (true, _) => r.theme.port(PortType::UniformNumber),
        (_, true) => r.theme.text_primary(),
        _ => r.theme.text_secondary(),
    };
    painter.vline(x, area.y_range(), Stroke::new(1.5 * r.zoom, ink));
    let size = vec2(GRIP[0], GRIP[1]) * r.zoom;
    let left = if side == 0 { x } else { x - size.x };
    let grip = Rect::from_min_size(pos2(left, area.min.y), size);
    if is_cabled {
        let stroke = Stroke::new(1.5 * r.zoom, ink);
        painter.rect(grip, 0.0, r.theme.well(), stroke, StrokeKind::Inside);
    } else {
        painter.rect_filled(grip, 1.0 * r.zoom, ink);
    }
}
