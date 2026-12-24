// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rows' names, at their left: rename, turn off, reorder.

use super::acts::Acts;
use super::clips::cut_off;
use super::hand::{Grab, Hand};
use super::lay::{Lane, Lay};
use super::menus;
use super::ruler::{pressed, take};
use super::{Named, Rename, rename_field};
use crate::timeline::{Row, RowKind, Timeline, edit};
use crate::ui::icon::{self, Icon};
use crate::ui::shortcuts::Keys;
use crate::ui::theme;
use eframe::egui::{
    CursorIcon, Modifiers, Rect, Sense, Stroke, Ui, WidgetInfo, WidgetType, pos2, vec2,
};

/// The room for the switch at the right of a name.
const SWITCH: f32 = 26.0;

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

    let switch = Rect::from_min_max(pos2(rect.max.x - SWITCH - 2.0, rect.min.y), rect.max);
    let words = Rect::from_min_max(pos2(rect.min.x + 10.0, rect.min.y), switch.left_bottom());
    let named = Named::Row(row.id);
    if acts.desk.rows.is_renaming(named) {
        let field = Rect::from_center_size(words.center(), vec2(words.width() + 8.0, 20.0));
        if let Some(said) = rename_field(ui, field, acts.desk) {
            acts.set_row(row.id, Some(&said), None);
        }
    } else {
        let ink = if row.off {
            theme.text_disabled()
        } else {
            theme.text_secondary()
        };
        let font = theme::ui_font(theme::FONT_BASE - 0.5);
        let said = cut_off(ui.painter(), name.clone(), font, ink, words.width());
        let at = pos2(words.min.x, words.center().y - said.size().y * 0.5);
        ui.painter().galley(at, said, ink);
    }
    turn(ui, acts, (row, &name), switch);
    if response.double_clicked() && acts.open() {
        acts.desk.rows.rename = Some(Rename::new(named, name));
        acts.desk.rows.hand = None;
    } else if let Some(at) = pressed(ui, &response, acts).filter(|at| !switch.contains(*at)) {
        let id = row.id;
        take(acts, lay, Grab::Row { id, to: None }, at);
    }
    menus::row(&response, row, acts);
}

/// The switch that turns a row off: an eye, or a loudspeaker.
fn turn(ui: &mut Ui, acts: &mut Acts<'_, '_>, (row, name): (&Row, &str), rect: Rect) {
    let theme = acts.view.theme;
    let (id, off) = (row.id, row.off);
    let square = Rect::from_center_size(rect.center(), vec2(22.0, 22.0));
    let response = ui.interact(square, ui.id().with(("row switch", id)), Sense::click());
    let (icon, does) = match (row.kind == RowKind::Sound, off) {
        (false, false) => (Icon::Eye, "Hide"),
        (false, true) => (Icon::EyeOff, "Show"),
        (true, false) => (Icon::Sound, "Mute"),
        (true, true) => (Icon::SoundOff, "Unmute"),
    };
    response.widget_info(|| {
        WidgetInfo::labeled(WidgetType::Button, acts.open(), format!("{does} {name}"))
    });
    crate::ui::pointing(&response);
    if response.hovered() {
        ui.painter()
            .rect_filled(square, theme::RADIUS_SM, theme.bg_interactive());
    }
    let ink = match (off, response.hovered()) {
        (_, true) => theme.text_primary(),
        (true, false) => theme.accent(),
        (false, false) => theme.text_muted(),
    };
    icon::paint(ui.painter(), square.shrink(4.0), icon, ink);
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
fn landing(lay: &Lay, timeline: &Timeline, hand: &Hand) -> Option<(eframe::egui::Rangef, f32)> {
    let Grab::Row { id, to: Some(to) } = hand.grab else {
        return None;
    };
    let from = timeline.rows.iter().position(|r| r.id == id)?;
    let x = eframe::egui::Rangef::new(lay.heads.min.x, lay.lanes.max.x);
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
