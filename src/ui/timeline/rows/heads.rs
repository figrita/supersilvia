// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rows' names, at their left: rename, turn off, lock, reorder.

use super::acts::Acts;
use super::clips::cut_off;
use super::dots::Out;
use super::hand::{Grab, Hand};
use super::lay::{Lane, Lay, height};
use super::menus;
use super::ruler::{pressed, take};
use super::{Named, Rename, actions, automation, dots, inputs, rename_field, rolls};
use crate::graph::NodeId;
use crate::timeline::{Row, RowKind, Timeline, edit};
use crate::ui::icon::{self, Icon};
use crate::ui::shortcuts::Keys;
use crate::ui::theme;
use eframe::egui::{
    CursorIcon, Id, Modifiers, Rangef, Rect, Response, Sense, Stroke, StrokeKind, Ui, WidgetInfo,
    WidgetType, pos2, vec2,
};

/// The room for each of the switches at the right of a name, of which a row of sounds has three, and
/// for the dot beside them.
const SWITCH: f32 = 24.0;
const CLOSE: f32 = 20.0;
const DOT: f32 = 8.0;

/// How far a tag is under a row's name, and the next under that.
const TAG_LINE: f32 = 20.0;

/// How wide the line round the head of a row that a link led to is.
const THROB: f32 = 2.5;

/// How far from the line under a row it is taken hold of.
pub(super) const EDGE: f32 = 3.0;

pub(super) fn show(
    ui: &mut Ui,
    lay: &Lay,
    acts: &mut Acts<'_, '_>,
    timeline: &Timeline,
    hand: Option<&Hand>,
) {
    let theme = acts.view.theme;
    let whole = ui.painter().clone();
    // The corner under the bar has nothing on it, as wide as the names.
    let corner = Rect::from_min_max(
        pos2(lay.heads.min.x, lay.ruler.min.y),
        lay.ruler.left_bottom(),
    );
    whole.rect_filled(corner, 0.0, theme.body());
    whole.rect_filled(lay.heads, 0.0, theme.canvas());
    let mut inner = ui.new_child(eframe::egui::UiBuilder::new().max_rect(lay.heads));
    inner.set_clip_rect(lay.heads.intersect(ui.clip_rect()));
    for lane in &lay.rows {
        let rect = Rect::from_x_y_ranges(lay.heads.x_range(), lane.rect.y_range());
        if rect.intersects(lay.heads) {
            head(&mut inner, lay, acts, timeline, (lane, rect));
        }
    }
    automation::heads(&mut inner, lay, acts);
    actions::heads(&mut inner, lay, acts);
    rolls::heads(&mut inner, lay, acts, hand);
    // Over the heads, so the half of each that is on the next one is its own.
    for lane in &lay.rows {
        if let Some(row) = timeline.row(lane.id) {
            foot(
                &mut inner,
                lay,
                acts,
                (row, &timeline.row_name(row.id)),
                lane,
            );
        }
    }
    if let Some((x, line)) = hand.and_then(|hand| landing(lay, timeline, hand)) {
        let painter = ui.painter().with_clip_rect(lay.heads.union(lay.lanes));
        painter.hline(x, line, Stroke::new(2.0, theme.primary()));
    }
    whole.vline(
        lay.heads.max.x - 0.5,
        corner.min.y..=lay.heads.max.y,
        Stroke::new(1.0, theme.edge()),
    );
    whole.hline(
        corner.x_range(),
        corner.max.y - 0.5,
        Stroke::new(1.0, theme.edge()),
    );
    dots::show(ui, lay, acts, timeline);
    // As a node says that a link led to it.
    if let Some((node, brightness)) = acts.view.throb
        && let Some(row) = super::row_of(acts.view, lay, node)
    {
        let head = Rect::from_x_y_ranges(lay.heads.x_range(), row.y_range());
        let line = Stroke::new(THROB, theme.accent().gamma_multiply(brightness));
        let painter = ui.painter().with_clip_rect(lay.heads);
        painter.rect_stroke(head, 0.0, line, StrokeKind::Inside);
        ui.ctx().request_repaint();
    }
}

/// A row that is a node by name, and by the number of its node, since two may have one name.
pub(super) fn called(name: &str, id: NodeId) -> String {
    format!("{name} {id}")
}

fn head(
    ui: &mut Ui,
    lay: &Lay,
    acts: &mut Acts<'_, '_>,
    timeline: &Timeline,
    (lane, rect): (&Lane, Rect),
) {
    let theme = acts.view.theme;
    let Some(row) = timeline.row(lane.id) else {
        return;
    };
    let name = timeline.row_name(row.id);
    let id = ui.id().with(("row", row.id));
    let response = ui.interact(rect, id, Sense::click_and_drag());
    response.widget_info(|| {
        WidgetInfo::labeled(WidgetType::Button, acts.open(), format!("Row {name}"))
    });
    let held = matches!(
        &acts.desk.rows.hand,
        Some(hand) if hand.moved && matches!(hand.grab, Grab::Row { id, .. } if id == row.id)
    );
    crate::ui::cursor(&response, CursorIcon::Grab);
    let ground = if held {
        theme.bg_active()
    } else if response.hovered() {
        theme.bg_tertiary()
    } else {
        theme.body()
    };
    ui.painter()
        .rect_filled(rect.with_max_y(rect.max.y - 1.0), 0.0, ground);

    let (left, right) = (rect.min.x + 10.0, rect.max.x - DOT);
    let ways = Out::all(acts.view.graph, acts.view.node, row).filter(Out::is_tagged);
    let room = (rect.height() / TAG_LINE) as usize;
    let room = room.saturating_sub(1);
    let sounds = row.kind == RowKind::Sound;
    let fed = usize::from(sounds && room > 0 && inputs::is_fed(acts, row));
    let tagged: Vec<Out> = ways.take(room - fed).collect();
    // What is on the name's line, which leaves one to each tag that there is room for.
    let line = if tagged.is_empty() && fed == 0 {
        rect.y_range()
    } else {
        let mut line = rect.center().y - TAG_LINE * 0.5 * (tagged.len() + fed) as f32;
        let named = Rangef::point(line).expand(SWITCH * 0.5);
        if fed > 0 {
            line += TAG_LINE;
            inputs::tag(ui, Rangef::new(left, right), line, acts, row);
        }
        for out in tagged {
            line += TAG_LINE;
            out.tag(ui, Rangef::new(left, right), line, acts);
        }
        named
    };
    let (many, wide) = if sounds { (3.0, CLOSE) } else { (2.0, SWITCH) };
    let from = right - many * wide;
    let switches = Rect::from_x_y_ranges(from..=right, line);
    let (rest, turns) = switches.split_left_right_at_x(right - wide);
    let (arms, locks) = rest.split_left_right_at_x(right - 2.0 * wide);
    let words = Rect::from_x_y_ranges(left..=from, line);
    let named = Named::Row(row.id);
    if acts.desk.rows.is_renaming(named) {
        let field = Rect::from_center_size(words.center(), vec2(words.width() + 8.0, 20.0));
        if let Some(said) = rename_field(ui, field, acts.desk) {
            acts.set_row(row.id, Some(&said), None);
        }
    } else {
        let ink = if acts.view.is_out(row) {
            theme.text_disabled()
        } else {
            theme.text_secondary()
        };
        let font = theme::ui_font(theme::FONT_BASE - 0.5);
        let said = cut_off(ui.painter(), name.clone(), font, ink, words.width());
        let at = pos2(words.min.x, words.center().y - said.size().y * 0.5);
        ui.painter().galley(at, said, ink);
    }
    if sounds {
        inputs::arm(ui, acts, (row, &name), arms);
        inputs::loudness(ui, acts, row, rect);
    }
    lock(ui, acts, (row, &name), locks);
    turn(ui, acts, (row, &name), turns);
    if crate::ui::clicked_twice(&response) && acts.open() {
        acts.desk.rows.rename = Some(Rename::new(named, name));
        acts.desk.rows.hand = None;
    } else if let Some(at) = pressed(ui, &response, acts)
        .filter(|at| !switches.contains(*at) && !lay.on_dot(*at))
        .filter(|at| !lay.rows.iter().any(|l| edge(l).contains(at.y)))
    {
        let id = row.id;
        take(acts, lay, Grab::Row { id, to: None }, at);
    }
    menus::row(&response, row, acts);
    inputs::land(ui, lay, acts, row, rect);
}

/// Where a hand has the line under a row.
fn edge(lane: &Lane) -> Rangef {
    Rangef::new(lane.rect.max.y - EDGE, lane.rect.max.y + EDGE)
}

/// The line under a row, which makes it taller or shorter. A double-click puts it back.
fn foot(ui: &mut Ui, lay: &Lay, acts: &mut Acts<'_, '_>, (row, name): (&Row, &str), lane: &Lane) {
    let strip = Rect::from_x_y_ranges(lay.heads.x_range(), edge(lane));
    if !strip.intersects(lay.heads) {
        return;
    }
    let id = ui.id().with(("row foot", row.id));
    let response = ui.interact(strip, id, Sense::click_and_drag());
    let called = format!("Height of {name}");
    crate::ui::accessible(&response, WidgetType::Slider, &called);
    crate::ui::cursor(&response, CursorIcon::ResizeVertical);
    let held = matches!(
        &acts.desk.rows.hand,
        Some(hand) if matches!(hand.grab, Grab::Height { id, .. } if id == row.id)
    );
    if held || (response.hovered() && acts.desk.rows.hand.is_none()) {
        let line = Stroke::new(2.0, acts.view.theme.border_strong());
        ui.painter()
            .hline(strip.x_range(), lane.rect.max.y - 0.5, line);
    }
    if crate::ui::clicked_twice(&response) {
        acts.desk.rows.raise(row, height(row));
        acts.desk.rows.hand = None;
    } else if let Some(at) = pressed(ui, &response, acts) {
        let (id, was) = (row.id, lay.heights.of(row));
        take(acts, lay, Grab::Height { id, was }, at);
    }
}

/// A switch in the head of the row of this name, in the middle of `rect`: what it is drawn as, what
/// a click on it does, and whether it is lit, as one is that has been turned.
fn switch(
    ui: &Ui,
    acts: &Acts<'_, '_>,
    name: &str,
    (id, rect): (Id, Rect),
    (icon, does, lit): (Icon, &str, bool),
) -> Response {
    let theme = acts.view.theme;
    let side = 22.0_f32.min(rect.height() - 2.0).min(rect.width());
    let square = Rect::from_center_size(rect.center(), vec2(side, side));
    let response = ui.interact(square, id, Sense::click());
    response.widget_info(|| {
        WidgetInfo::labeled(WidgetType::Button, acts.open(), format!("{does} {name}"))
    });
    crate::ui::pointing(&response);
    if response.hovered() {
        ui.painter()
            .rect_filled(square, theme::RADIUS_SM, theme.bg_interactive());
    }
    let ink = match (lit, response.hovered()) {
        (_, true) => theme.text_primary(),
        (true, false) => theme.accent(),
        (false, false) => theme.text_muted(),
    };
    icon::paint(ui.painter(), square.shrink(4.0), icon, ink);
    response
}

/// The switch that keeps what is on a row as it is.
fn lock(ui: &Ui, acts: &mut Acts<'_, '_>, (row, name): (&Row, &str), rect: Rect) {
    let (icon, does) = if row.locked {
        (Icon::Lock, "Unlock")
    } else {
        (Icon::LockOpen, "Lock")
    };
    let place = (ui.id().with(("row lock", row.id)), rect);
    let response = switch(ui, acts, name, place, (icon, does, row.locked));
    if response.on_hover_text(does).clicked() {
        acts.lock_row(row.id, !row.locked);
    }
}

/// The switch that turns a row off: an eye, or a loudspeaker.
fn turn(ui: &Ui, acts: &mut Acts<'_, '_>, (row, name): (&Row, &str), rect: Rect) {
    let (id, off) = (row.id, row.off);
    let (icon, does) = match (row.kind == RowKind::Sound, off) {
        (false, false) => (Icon::Eye, "Hide"),
        (false, true) => (Icon::EyeOff, "Show"),
        (true, false) => (Icon::Sound, "Mute"),
        (true, true) => (Icon::SoundOff, "Unmute"),
    };
    let place = (ui.id().with(("row switch", id)), rect);
    let response = switch(ui, acts, name, place, (icon, does, off));
    let timeline = acts.view.timeline;
    let others = timeline.rows.iter().filter(|r| r.kind == row.kind).count() > 1;
    let tip = if others {
        let click = Keys::Gesture(Modifiers::ALT, "click").said(ui.ctx());
        let does_so = if edit::alone(timeline, id) == Some(id) {
            "the others back"
        } else {
            "only this row"
        };
        format!("{does}\n{click}: {does_so}")
    } else {
        does.to_owned()
    };
    let response = response.on_hover_text(tip);
    if response.clicked() && ui.input(|i| i.modifiers.alt) {
        acts.only_row(id);
    } else if response.clicked() {
        acts.set_row(id, None, Some(!off));
    }
}

/// The line where a row in the hand would go: along the top of the one it would be over, or the
/// foot of the last.
fn landing(lay: &Lay, timeline: &Timeline, hand: &Hand) -> Option<(Rangef, f32)> {
    let Grab::Row { id, to: Some(to) } = hand.grab else {
        return None;
    };
    let from = timeline.rows.iter().position(|r| r.id == id)?;
    let x = Rangef::new(lay.heads.min.x, lay.lanes.max.x);
    if from == to || !hand.moved {
        return None;
    }
    let lane = lay.rows.get(to)?;
    let line = if to < from {
        lane.rect.min.y
    } else {
        lane.rect.max.y
    };
    Some((x, line))
}
