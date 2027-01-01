// SPDX-License-Identifier: AGPL-3.0-or-later

//! A Drum Sampler's pads, and under them all that one pad is set to.
//!
//! **Pressing a pad plays it and picks it.** It is the pad's own input that is pressed, as by a
//! cable, so it goes where the pad is cabled. With nothing cabled out of the node it would
//! be silent, so then it is a preview on the speakers, as a click on the wave always is. `Alt` and a
//! press learns a MIDI note, as on an action's button.
//!
//! **The controls are the picked pad's, always in the same places**, whatever it holds, so a hand
//! that knows where Decay is finds it on every pad. Which pad is picked is the editor's and not the
//! document's: it is no step of undo and is not saved.

use super::trimmed::{self, Trimmed};
use super::{RegionDef, RegionEvent, RegionUi};
use crate::graph::{Node, PortRef, PortType};
use crate::nodes::cpu::{Pad, Touch};
use crate::nodes::sound::drumsampler as drums;
use crate::nodes::sound::drumsampler::{KEYS, Keys, PADS as MOST};
use crate::ui::node_widget::{self, Keep, Select, SelectState};
use crate::ui::{number, theme};
use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::egui::{
    Align2, CursorIcon, FontId, Id, Pos2, Rect, Response, Sense, Stroke, StrokeKind, WidgetType,
    pos2, vec2,
};

pub const PADS: RegionDef = RegionDef {
    size: |node: &Node, _| top_of_picked(node) + PICKED,
    show,
    claims_pointer: true,
    width: Some(COLUMNS as f32 * (CELL + GAP) - GAP + 2.0 * SIDE),
    takes: Some(takes),
};

/// Between the body's edge and what is drawn, and over the first pad.
const SIDE: f32 = 10.0;
const TOP: f32 = 6.0;
/// A pad's height, how many there are across, and what is between two.
const PAD: f32 = 36.0;
const ACROSS: usize = 4;
const GAP: f32 = 4.0;

/// The line that names the picked pad's file, its wave, and the words under that.
const FILE: f32 = 20.0;
const WAVE: f32 = 56.0;
const WORDS: f32 = 14.0;

/// The controls: how many are in a line, how wide each is, and the words over it.
const COLUMNS: usize = 6;
const CELL: f32 = 72.0;
const CAPTION: f32 = 12.0;
const LINE: f32 = CAPTION + number::HEIGHT + 4.0;
const LINES: usize = 4;

/// All of the picked pad's part.
const PICKED: f32 = FILE + GAP + WAVE + WORDS + LINES as f32 * LINE + SIDE;

/// The rows of pads that are seen.
fn rows(node: &Node) -> usize {
    drums::seen(node).div_ceil(ACROSS)
}

fn top_of_picked(node: &Node) -> f32 {
    TOP + rows(node) as f32 * (PAD + GAP) + GAP
}

/// Where a pad is in a region at `rect`.
fn pad_rect(rect: Rect, zoom: f32, pad: usize) -> Rect {
    let wide = (rect.width() / zoom - 2.0 * SIDE + GAP) / ACROSS as f32;
    let (column, row) = (pad % ACROSS, pad / ACROSS);
    let at = vec2(SIDE + column as f32 * wide, TOP + row as f32 * (PAD + GAP));
    Rect::from_min_size(rect.min + at * zoom, vec2(wide - GAP, PAD) * zoom)
}

/// The pad a file dropped at `at` goes on and those after it, or beside the pads the ones with none.
fn takes(node: &Node, rect: Rect, at: Pos2) -> Vec<&'static str> {
    let seen = drums::seen(node);
    let on = (0..seen).find(|pad| pad_rect(rect, 1.0, *pad).expand(GAP * 0.5).contains(at));
    let keys = KEYS[on.unwrap_or(0)..seen].iter().map(|keys| keys.file);
    keys.filter(|key| on.is_some() || node.option(key).is_empty())
        .collect()
}

fn show(r: &mut RegionUi<'_>) -> Vec<RegionEvent> {
    let seen = drums::seen(r.node);
    let memory: Id = Id::new(("picked pad", r.id));
    let mut picked = r.ui.data(|d| d.get_temp::<usize>(memory)).unwrap_or(0);
    let mut out = Vec::new();
    for pad in 0..seen {
        let rect = pad_rect(r.rect, r.zoom, pad);
        let (pressed, events) = one(r, rect, pad, pad == picked.min(seen - 1));
        out.extend(events);
        if pressed {
            picked = pad;
            r.ui.data_mut(|d| d.insert_temp(memory, pad));
        }
    }
    let top = r.rect.min.y + top_of_picked(r.node) * r.zoom;
    let under = Rect::from_min_max(
        pos2(r.rect.min.x + SIDE * r.zoom, top),
        pos2(r.rect.max.x - SIDE * r.zoom, r.rect.max.y),
    );
    out.extend(settings(r, under, picked.min(seen - 1)));
    out
}

fn live<'a>(r: &RegionUi<'a>, pad: usize) -> Option<&'a Pad> {
    r.live.pads.and_then(|pads| pads.get(pad))
}

/// One pad, and whether a hand has just gone down on it.
fn one(r: &mut RegionUi<'_>, rect: Rect, pad: usize, is_picked: bool) -> (bool, Vec<RegionEvent>) {
    let keys = &KEYS[pad];
    let name = r.name(&format!("{} pad", keys.play));
    let Pressed {
        response,
        is_held,
        is_new,
        events: mut out,
    } = press(r, rect, keys.play, &name);
    if is_held && is_new && !is_cabled(r) {
        out.extend(hit(r, pad));
    }
    let file = r.node.option(keys.file);
    let now = live(r, pad);
    let lit = if is_held {
        1.0
    } else {
        now.map_or(0.0, |pad| pad.lit)
    };
    let action = r.theme.port(PortType::Action);
    let ground = if response.hovered() {
        r.theme.bg_hover()
    } else if file.is_empty() {
        r.theme.well()
    } else {
        r.theme.bg_interactive()
    };
    let edge = if is_picked {
        r.theme.accent()
    } else {
        r.theme.edge()
    };
    crate::ui::field(
        r.ui.painter(),
        rect,
        ground.lerp_to_gamma(action, lit),
        None,
        edge,
    );
    if is_picked {
        let radius = eframe::egui::CornerRadius::same(theme::RADIUS_SM);
        let stroke = Stroke::new((1.5 * r.zoom).max(1.0), edge);
        let painter = r.ui.painter();
        painter.rect_stroke(rect, radius, stroke, StrokeKind::Inside);
    }
    let ink = |quiet| {
        let ink = if quiet && lit == 0.0 {
            r.theme.text_muted()
        } else {
            r.theme.text_primary()
        };
        // One or the other, since what is between the two is read on neither ground.
        if lit > 0.5 { r.theme.bg_sunken() } else { ink }
    };
    let inside = rect.shrink2(vec2(6.0, 4.0) * r.zoom);
    r.caption(
        inside.left_top(),
        Align2::LEFT_TOP,
        &(pad + 1).to_string(),
        ink(true),
    );
    let choke = r.node.option(keys.choke);
    if choke != drums::CHOKES[0].0 {
        let words = format!("choke {choke}");
        r.caption(inside.right_top(), Align2::RIGHT_TOP, &words, ink(true));
    }
    let words = drums::sound_on(r.node, keys).unwrap_or("empty");
    line(r, inside, words, ink(file.is_empty()));
    if let Some(at) = now.and_then(|pad| pad.place) {
        let y = rect.max.y - 2.0 * r.zoom;
        let across = inside.min.x..=inside.min.x + inside.width() * at;
        let stroke = Stroke::new(2.0 * r.zoom, r.theme.accent());
        r.ui.painter().hline(across, y, stroke);
    }
    learnt(r, rect, keys.play, &name);
    (is_new, out)
}

/// What a hand does on something drawn that plays one of the node's action inputs.
pub(super) struct Pressed {
    pub response: Response,
    pub is_held: bool,
    /// It has just gone down.
    pub is_new: bool,
    pub events: Vec<RegionEvent>,
}

/// `rect` is the button of the action input `key`: down as long as a hand is, and with `Alt` it learns.
pub(super) fn press(r: &mut RegionUi<'_>, rect: Rect, key: &'static str, name: &str) -> Pressed {
    let id = r.ui.id().with(("pad", name));
    let response = r.ui.interact(rect, id, Sense::click_and_drag());
    crate::ui::cursor(&response, CursorIcon::PointingHand);
    crate::ui::accessible(&response, WidgetType::Button, name);
    let is_touched = response.is_pointer_button_down_on() || response.clicked();
    let learns = r.ui.input(|i| i.modifiers.alt);
    let is_held = is_touched && !learns;
    let memory = id.with("held");
    let was = r.ui.data(|d| d.get_temp::<bool>(memory)).unwrap_or(false);
    // A whole click between two frames is let go of already.
    let stays = is_touched && response.is_pointer_button_down_on();
    r.ui.data_mut(|d| d.insert_temp(memory, stays));
    let mut events = Vec::new();
    if is_held {
        events.push(RegionEvent::Held(key));
    } else if learns && (response.clicked() || response.drag_started()) {
        events.push(RegionEvent::Learn(key));
    }
    Pressed {
        response,
        is_held,
        is_new: is_touched && !was,
        events,
    }
}

/// The ring round one that is learning, and the mark on one that has.
pub(super) fn learnt(r: &mut RegionUi<'_>, rect: Rect, key: &'static str, name: &str) {
    if r.learning == Some(key) {
        crate::ui::learning_ring(r.ui, rect, r.zoom, r.theme);
    }
    let bound = r.bindings.trigger_of(PortRef::new(r.id, key));
    if let Some(trigger) = bound {
        let label = trigger.label();
        crate::ui::midi_mark(
            r.ui,
            crate::ui::MarkAt::Corner(rect),
            r.zoom,
            r.theme,
            name,
            &label,
            node_widget::UNBIND_ON_NODE,
        );
    }
}

/// One line at the foot of `rect`, cut off where it is too long.
fn line(r: &RegionUi<'_>, rect: Rect, words: &str, ink: eframe::egui::Color32) {
    let font = FontId::proportional(theme::font_size(theme::FONT_TINY, r.zoom));
    let mut job = LayoutJob::simple_singleline(words.to_owned(), font, ink);
    job.wrap = TextWrapping::truncate_at_width(rect.width());
    let painter = r.ui.painter();
    let words = painter.layout_job(job);
    painter.galley(rect.left_bottom() - vec2(0.0, words.size().y), words, ink);
}

/// Whether a cable leaves the node.
pub(super) fn is_cabled(r: &RegionUi<'_>) -> bool {
    let graph = r.live.arriving.map(|a| a.graph);
    graph.is_some_and(|graph| graph.connections().iter().any(|c| c.from.node == r.id))
}

/// Hear a pad on the speakers, where it has a sound.
fn hit(r: &RegionUi<'_>, pad: usize) -> Option<RegionEvent> {
    let sample = live(r, pad)?.sample.as_ref()?;
    let (left, right) = drums::heard_on(r.node, pad);
    matches!(sample.wave, Some(Ok(_))).then_some(RegionEvent::Touch(Touch::Hit {
        press: KEYS[pad].play,
        left,
        right,
    }))
}

/// Everything the picked pad is set to.
fn settings(r: &mut RegionUi<'_>, rect: Rect, pad: usize) -> Vec<RegionEvent> {
    let (keys, z) = (&KEYS[pad], r.zoom);
    let mut out = Vec::new();
    let head = Rect::from_min_size(rect.min, vec2(rect.width(), FILE * z));
    out.extend(file_line(r, head, pad, keys));
    let top = head.max.y + GAP * z;
    let wave = Rect::from_min_size(pos2(rect.min.x, top), vec2(rect.width(), WAVE * z));
    let now = live(r, pad);
    let sound = Trimmed {
        sample: now.and_then(|pad| pad.sample.as_ref()),
        playhead: now.and_then(|pad| pad.place),
        ends: [keys.numbers[drums::START], keys.numbers[drums::END]],
        empty: "No file",
    };
    if sound.is_ready() && z >= trimmed::LEAST && trimmed::clicked(r, wave) {
        out.extend(hit(r, pad));
    }
    out.extend(trimmed::show(r, wave, &sound));
    let top = wave.max.y + WORDS * z;
    let cell = |line: usize, column: usize, wide: usize| {
        let at = vec2(column as f32 * (CELL + GAP), line as f32 * LINE) * z;
        let size = vec2(wide as f32 * (CELL + GAP) - GAP, CAPTION + number::HEIGHT) * z;
        Rect::from_min_size(pos2(rect.min.x, top) + at, size)
    };
    for (line, numbers) in NUMBERS.iter().enumerate() {
        for (column, number) in numbers.iter().enumerate() {
            let key = keys.numbers[*number];
            let label = r.node.def.input(key).map_or("", |input| input.label);
            let slot = labelled(r, cell(line, column, 1), label);
            out.extend(r.number(slot, key));
        }
    }
    for (key, label, at) in [
        (keys.mode, "Mode", cell(1, 4, 2)),
        (keys.filter, "Filter", cell(2, 4, 2)),
        (keys.choke, "Choke", cell(3, 0, 3)),
        (keys.out, "Out", cell(3, 3, 3)),
    ] {
        let slot = labelled(r, at, label);
        out.extend(switch(r, slot, key));
    }
    out
}

/// The numbers, a line at a time: the sound itself, its envelope, its filter.
const NUMBERS: [&[usize]; 3] = [
    &[
        drums::PITCH,
        drums::BEND,
        drums::BEND_TIME,
        drums::DRIVE,
        drums::LEVEL,
        drums::PAN,
    ],
    &[drums::ATTACK, drums::DECAY, drums::SUSTAIN, drums::RELEASE],
    &[
        drums::CUTOFF,
        drums::RESONANCE,
        drums::SWEEP,
        drums::SWEEP_TIME,
    ],
];

/// The words over a control, and where that goes under them.
fn labelled(r: &RegionUi<'_>, cell: Rect, label: &str) -> Rect {
    let ink = r.theme.text_secondary();
    r.caption(cell.left_top(), Align2::LEFT_TOP, label, ink);
    cell.with_min_y(cell.min.y + CAPTION * r.zoom)
}

fn switch(r: &mut RegionUi<'_>, rect: Rect, key: &'static str) -> Option<RegionEvent> {
    let choices = r.node.def.option(key)?.choices;
    let (chosen, name) = (r.node.option(key), r.name(key));
    let picked = super::segments(r.ui, rect, choices, chosen, &name, r.zoom, r.theme)?;
    Some(RegionEvent::Option {
        key,
        value: choices[picked].0,
    })
}

/// The picked pad's number, its file, and the button that takes that off it: or on a node with no
/// sound at all, the one that puts the starting kit on it.
fn file_line(r: &mut RegionUi<'_>, rect: Rect, pad: usize, keys: &Keys) -> Vec<RegionEvent> {
    let z = r.zoom;
    let mut out = Vec::new();
    let words = format!("Pad {}", pad + 1);
    r.caption(
        rect.left_center(),
        Align2::LEFT_CENTER,
        &words,
        r.theme.text_primary(),
    );
    let is_bare = (0..MOST).all(|pad| r.node.option(KEYS[pad].file).is_empty());
    let (button, part, wide) = if is_bare {
        ("Starting Kit", "startingKit".to_owned(), 80.0)
    } else {
        ("Clear Pad", format!("{}Clear", keys.play), 66.0)
    };
    let end = Rect::from_min_max(pos2(rect.max.x - wide * z, rect.min.y), rect.max);
    let file = r.node.option(keys.file);
    let at = Rect::from_min_max(
        rect.min + vec2(44.0 * z, 0.0),
        pos2(end.min.x - GAP * z, rect.max.y),
    );
    let select = Select {
        value: if file.is_empty() {
            "choose or drop a sound…"
        } else {
            file.rsplit('/').next().unwrap_or(file)
        },
        keep: Keep::End,
        state: SelectState::Idle,
        fill: None,
    };
    let name = r.name(keys.file);
    let response = node_widget::select_box(r.ui, at, name.as_str(), &select, r.theme, z);
    if response.clicked() {
        out.push(RegionEvent::File {
            key: keys.file,
            at: response.rect,
        });
    }
    let shows = is_bare || !file.is_empty();
    if shows && super::button(r, end, button, &part) {
        out.push(if is_bare {
            RegionEvent::StartingKit
        } else {
            RegionEvent::Option {
                key: keys.file,
                value: "",
            }
        });
    }
    out
}
