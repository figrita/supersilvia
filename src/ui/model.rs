// SPDX-License-Identifier: AGPL-3.0-or-later

//! The window a model file is looked at in before it is a solid: its picture, which a drag
//! turns and the wheel moves nearer, and the numbers it is converted by.
//!
//! It draws a draft and says what a hand did to it. The draft, and the picture of it, are the
//! app's.

use super::ask::{Answer, Ask};
use super::node_widget::number_spec;
use super::number::{self, NumberAction};
use super::theme::{self, Theme};
use crate::graph::Node;
use crate::nodes::solids::TRANSFORM_ROWS;
use crate::nodes::solids::model::{DETAIL, HOLES, SMOOTHING, THICKNESS};
use eframe::egui::{
    Align2, Context, CursorIcon, PaintCallback, Rect, Sense, Ui, Vec2, WidgetInfo, WidgetType,
    pos2, vec2,
};

/// The picture: the window's own width, and as tall as a screen that wide.
pub const PICTURE: Vec2 = vec2(super::ask::WIDTH, super::ask::WIDTH * 9.0 / 16.0);

/// One row of numbers, and the gap between the two columns of them.
const ROW: f32 = 26.0;
const BETWEEN: f32 = 24.0;
/// A row's caption.
const CAPTION: f32 = 68.0;

/// What the window draws.
pub struct View<'a> {
    /// The file, by its name.
    pub name: &'a str,
    /// The draft: a Model node.
    pub model: &'a Node,
    /// The picture of it, for the rect it is given. `None` while there is none.
    pub picture: Option<&'a dyn Fn(Rect) -> PaintCallback>,
    /// A finer conversion is still on its way.
    pub working: bool,
    /// What the conversion there is takes of the graphics card's memory, in bytes. `None`
    /// before the first.
    pub memory: Option<f64>,
    /// Why there is no solid.
    pub error: Option<&'a str>,
    pub lock_cursor: bool,
}

/// What a hand did in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ModelAction {
    Set(&'static str, f32),
    Choose(&'static str, &'static str),
    /// Dragged the picture this much of its own size.
    Turn(Vec2),
    /// Turned the wheel over it, in points.
    Nearer(f32),
    Import,
    Cancel,
}

pub fn show(ctx: &Context, view: &View<'_>, theme: &Theme) -> Vec<ModelAction> {
    let mut out = Vec::new();
    let answers = vec![
        Answer::beside("Cancel", ModelAction::Cancel),
        Answer::main("Import", ModelAction::Import)
            .enabled(view.error.is_none() && view.memory.is_some()),
    ];
    let answered = Ask::new("import-model", format!("Import {}", view.name), answers)
        .dismissed(ModelAction::Cancel)
        // Enter ends a number being typed.
        .with_a_field()
        .show(ctx, |ui| {
            picture(ui, view, theme, &mut out);
            ui.add_space(8.0);
            numbers(ui, view, theme, &mut out);
        });
    out.extend(answered);
    out
}

fn picture(ui: &mut Ui, view: &View<'_>, theme: &Theme, out: &mut Vec<ModelAction>) {
    let (rect, response) = ui.allocate_exact_size(PICTURE, Sense::drag());
    let response = response.on_hover_and_drag_cursor(CursorIcon::Grab);
    let converting = view.error.is_none() && (view.memory.is_none() || view.working);
    let name = if converting {
        "model preview, converting"
    } else {
        "model preview"
    };
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Other, ui.is_enabled(), name));
    ui.painter()
        .rect_filled(rect, theme::RADIUS_SM, theme.well());
    if let Some(picture) = view.picture.filter(|_| view.error.is_none()) {
        ui.painter().add(picture(rect));
    }
    let said = |at, anchor, text: &str, color| {
        let font = theme::ui_font(theme::FONT_BASE);
        ui.painter().text(at, anchor, text, font, color);
    };
    if let Some(why) = view.error {
        said(rect.center(), Align2::CENTER_CENTER, why, theme.danger());
    } else if converting {
        // Over the picture, so it comes and goes and moves nothing.
        let at = rect.left_bottom() + vec2(8.0, -6.0);
        said(
            at,
            Align2::LEFT_BOTTOM,
            "converting…",
            theme.text_secondary(),
        );
    }
    if response.dragged() && response.drag_delta() != Vec2::ZERO {
        out.push(ModelAction::Turn(response.drag_delta() / rect.size()));
    }
    if response.hovered() {
        let scrolled = ui.input(|i| i.smooth_scroll_delta().y);
        if scrolled != 0.0 {
            out.push(ModelAction::Nearer(scrolled));
        }
    }
}

/// How it is converted down the left, and how it stands down the right.
fn numbers(ui: &mut Ui, view: &View<'_>, theme: &Theme, out: &mut Vec<ModelAction>) {
    let (all, _) = ui.allocate_exact_size(vec2(PICTURE.x, ROW * 4.0), Sense::hover());
    let width = (all.width() - BETWEEN) * 0.5;
    let row = |column: usize, n: usize| {
        let at = vec2((width + BETWEEN) * column as f32, ROW * n as f32);
        Rect::from_min_size(all.min + at, vec2(width, ROW))
    };
    let caption = |ui: &Ui, row: Rect, text: &str| {
        let font = theme::ui_font(theme::FONT_BASE);
        let color = theme.text_secondary();
        ui.painter()
            .text(row.left_center(), Align2::LEFT_CENTER, text, font, color);
    };
    let standing = TRANSFORM_ROWS.iter().map(|row| row.key);
    let rows = [DETAIL, THICKNESS, SMOOTHING]
        .into_iter()
        .enumerate()
        .map(|(n, key)| (key, row(0, n)))
        .chain(standing.enumerate().map(|(n, key)| (key, row(1, n))));
    for (key, row) in rows {
        let spec = number_spec(view.model, key, view.model.number(key), false);
        caption(ui, row, spec.label);
        let cell = Rect::from_center_size(
            pos2(row.min.x + CAPTION + number::WIDTH * 0.5, row.center().y),
            vec2(number::WIDTH, number::HEIGHT),
        );
        let name = format!("import.{key}");
        let done = number::scrub(ui, cell, name, &spec, theme, true, view.lock_cursor, 1.0);
        match done {
            Some(NumberAction::Set(v) | NumberAction::Cancel(v)) => {
                out.push(ModelAction::Set(key, v));
            }
            Some(NumberAction::ResetAll) => out.push(ModelAction::Set(key, spec.default)),
            // A range is an edit to a node, and this is not one yet.
            Some(NumberAction::SetStep(_) | NumberAction::OpenRange | NumberAction::Learn)
            | None => {}
        }
    }
    // Beside Detail, which is what it grows with, and only of the finished one.
    if let Some(bytes) = view.memory.filter(|_| !view.working) {
        let at = pos2(row(0, 0).max.x, row(0, 0).center().y);
        let text = format!("{:.1} MB", bytes / 1.0e6);
        let font = theme::ui_font(theme::FONT_BASE);
        let color = theme.text_muted();
        ui.painter()
            .text(at, Align2::RIGHT_CENTER, text, font, color);
    }
    let holes = row(0, 3);
    let Some(option) = view.model.def.option(HOLES) else {
        return;
    };
    caption(ui, holes, option.label);
    let frame = Rect::from_min_max(
        pos2(
            holes.min.x + CAPTION,
            holes.center().y - number::HEIGHT * 0.5,
        ),
        pos2(holes.max.x, holes.center().y + number::HEIGHT * 0.5),
    );
    let chosen = view.model.option(HOLES);
    let picked = crate::widgets::segments(
        ui,
        frame,
        option.choices,
        chosen,
        "import.holes",
        1.0,
        theme,
    );
    if let Some(n) = picked {
        out.push(ModelAction::Choose(HOLES, option.choices[n].0));
    }
}
