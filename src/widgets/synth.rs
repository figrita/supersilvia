// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the faces of the instruments share: the bar that names the preset one is set to, the list of
//! presets it opens into, and a number with its words over it.
//!
//! **A preset is settings, and picking one writes them**, all in one step of undo. After that they are
//! the node's own to turn, and nothing remembers what they were.

use super::{RegionEvent, RegionUi};
use crate::nodes::Choices;
use crate::nodes::sound::MONO;
use crate::ui::{number, theme};
use eframe::egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontId, Id, Rect, Sense, Shape, Stroke, WidgetType,
    pos2, vec2,
};

/// The bar's height, and a control's: its words and the number under them.
pub const BAR: f32 = 24.0;
pub const CAPTION: f32 = 12.0;
pub const CONTROL: f32 = CAPTION + number::HEIGHT;

fn memory(r: &RegionUi<'_>) -> Id {
    Id::new(("presets shown", r.id))
}

/// Whether the list of presets is over the face.
pub fn is_browsing(r: &RegionUi<'_>) -> bool {
    r.ui.data(|d| d.get_temp(memory(r))).unwrap_or(false)
}

fn browse(r: &RegionUi<'_>, on: bool) {
    r.ui.data_mut(|d| d.insert_temp(memory(r), on));
}

/// The preset's name between two arrows, and the preset a hand went on to. A click on the name opens
/// the list, which is [`presets`]. Where `now` is none of them it says so.
pub fn bar(r: &mut RegionUi<'_>, rect: Rect, all: Choices, now: &str) -> Option<usize> {
    let z = r.zoom;
    let at = all.iter().position(|(key, _)| *key == now);
    let wide = vec2(rect.height(), rect.height());
    let back = Rect::from_min_size(rect.min, wide);
    let on = Rect::from_min_size(pos2(rect.max.x - wide.x, rect.min.y), wide);
    let mut picked = None;
    if arrow(r, back, -1.0, "previousPreset") {
        picked = Some((at.unwrap_or(0) + all.len() - 1) % all.len());
    }
    if arrow(r, on, 1.0, "nextPreset") {
        picked = Some(at.map_or(0, |at| (at + 1) % all.len()));
    }
    let name = Rect::from_min_max(back.right_top(), on.left_bottom()).shrink2(vec2(3.0 * z, 0.0));
    let part = r.name("preset");
    let id = r.ui.id().with(("preset", &part));
    let response = r.ui.interact(name, id, Sense::click());
    crate::ui::cursor(&response, CursorIcon::PointingHand);
    crate::ui::accessible(&response, WidgetType::Button, &part);
    if response.clicked() {
        browse(r, !is_browsing(r));
    }
    let painter = r.ui.painter();
    let ground = if response.hovered() {
        r.theme.bg_hover()
    } else {
        r.theme.well()
    };
    crate::ui::field(painter, name, ground, None, r.theme.edge());
    painter.text(
        name.left_center() + vec2(9.0 * z, 0.0),
        Align2::LEFT_CENTER,
        at.map_or("Edited", |at| all[at].1),
        theme::strong_font(theme::font_size(theme::FONT_BASE, z)),
        r.theme.text_primary(),
    );
    r.caption(
        name.right_center() - vec2(9.0 * z, 0.0),
        Align2::RIGHT_CENTER,
        &at.map_or_else(String::new, |at| format!("{} / {}", at + 1, all.len())),
        r.theme.text_muted(),
    );
    picked
}

/// Every preset, in columns over `rect`, and the one a hand picked, which closes the list.
pub fn presets(
    r: &mut RegionUi<'_>,
    rect: Rect,
    columns: usize,
    all: Choices,
    now: &str,
) -> Option<usize> {
    let z = r.zoom;
    let rows = all.len().div_ceil(columns);
    let gap = 3.0 * z;
    let wide = (rect.width() + gap) / columns as f32;
    let high = ((rect.height() + gap) / rows as f32).min(28.0 * z);
    let mut picked = None;
    for (i, (key, label)) in all.iter().enumerate() {
        let at = vec2((i / rows) as f32 * wide, (i % rows) as f32 * high);
        let cell = Rect::from_min_size(rect.min + at, vec2(wide - gap, high - gap));
        let name = r.name(&format!("preset.{key}"));
        let id = r.ui.id().with(("preset", &name));
        let response = r.ui.interact(cell, id, Sense::click());
        crate::ui::cursor(&response, CursorIcon::PointingHand);
        crate::ui::accessible(&response, WidgetType::Button, &name);
        let is_now = *key == now;
        let ground = match (is_now, response.hovered()) {
            (true, _) => r.theme.bg_active(),
            (_, true) => r.theme.bg_hover(),
            _ => r.theme.well(),
        };
        let painter = r.ui.painter();
        painter.rect_filled(cell, CornerRadius::same(theme::RADIUS_SM), ground);
        let ink = |on: bool, off: Color32| if on { r.theme.text_primary() } else { off };
        let font = FontId::proportional(theme::font_size(theme::FONT_TINY, z));
        painter.text(
            cell.left_center() + vec2(7.0 * z, 0.0),
            Align2::LEFT_CENTER,
            format!("{:02}", i + 1),
            font.clone(),
            r.theme.text_muted(),
        );
        painter.text(
            cell.left_center() + vec2(25.0 * z, 0.0),
            Align2::LEFT_CENTER,
            label,
            font,
            ink(is_now, r.theme.text_secondary()),
        );
        if response.clicked() {
            picked = Some(i);
            browse(r, false);
        }
    }
    picked
}

fn arrow(r: &mut RegionUi<'_>, rect: Rect, way: f32, part: &str) -> bool {
    let clicked = super::button(r, rect, "", part);
    let (middle, size) = (rect.center(), 4.0 * r.zoom);
    let ink = Stroke::new(1.5 * r.zoom, r.theme.text_secondary());
    let points = [vec2(-0.5, -1.0), vec2(0.5, 0.0), vec2(-0.5, 1.0)]
        .map(|p| middle + vec2(p.x * way, p.y) * size);
    r.ui.painter().add(Shape::line(points.to_vec(), ink));
    clicked
}

/// How many notes at a time, at the end of the line the bar is on, and what is left for the bar.
pub fn mono(r: &mut RegionUi<'_>, line: Rect) -> (Rect, Option<RegionEvent>) {
    const WIDE: f32 = 80.0;
    let (bar, slot) = line.split_left_right_at_x(line.max.x - WIDE * r.zoom);
    let picked = segments(r, slot, MONO.key);
    (bar.with_max_x(bar.max.x - 6.0 * r.zoom), picked)
}

/// One of the node's numbers that has no port, with `words` over it, in a cell [`CONTROL`] high.
pub fn labelled(
    r: &mut RegionUi<'_>,
    cell: Rect,
    key: &'static str,
    words: &str,
) -> Option<RegionEvent> {
    let slot = under(r, cell, words);
    r.number(slot, key)
}

/// The words over a control, and where that goes under them.
pub fn under(r: &RegionUi<'_>, cell: Rect, words: &str) -> Rect {
    let ink = r.theme.text_secondary();
    r.caption(cell.left_top(), Align2::LEFT_TOP, words, ink);
    cell.with_min_y(cell.min.y + CAPTION * r.zoom)
}

/// One of the node's choices as a row of segments, with `words` over it.
pub fn switch(
    r: &mut RegionUi<'_>,
    cell: Rect,
    key: &'static str,
    words: &str,
) -> Option<RegionEvent> {
    let slot = under(r, cell, words);
    segments(r, slot, key)
}

/// The same with no words.
pub fn segments(r: &mut RegionUi<'_>, slot: Rect, key: &'static str) -> Option<RegionEvent> {
    let choices = r.node.def.option(key)?.choices;
    let (chosen, name) = (r.node.option(key), r.name(key));
    let picked = super::segments(r.ui, slot, choices, chosen, &name, r.zoom, r.theme)?;
    Some(RegionEvent::Option {
        key,
        value: choices[picked].0,
    })
}

/// How loud part `place` of the instrument is now, 0 to 1.
pub fn level(r: &RegionUi<'_>, place: usize) -> f32 {
    r.live.levels.map_or(0.0, |all| all[place].clamp(0.0, 1.0))
}
