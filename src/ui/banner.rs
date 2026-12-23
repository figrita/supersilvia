// SPDX-License-Identifier: AGPL-3.0-or-later

//! The bar that floats over the editor while a render runs.
//!
//! A render is modal — the frame thread is rendering, not performing, and the document is
//! closed — so the editor says it in a way nobody can miss: a bar in the action color at the
//! foot of the window, with the progress and the one button that cancels. It floats where the
//! toasts do, so a render starting or ending moves nothing. It is drawn from a [`RenderView`]
//! and returns whether that button was clicked; nothing here mutates.

use crate::ui::RenderView;
use crate::ui::node_widget::{Keep, fit_text};
use crate::ui::theme::{self, Theme};
use eframe::egui::{
    Align2, Area, Color32, Context, CornerRadius, FontId, Id, Order, Rect, Sense, Ui, WidgetType,
    vec2,
};

/// The bar's height in points.
const HEIGHT: f32 = 36.0;
/// Its width, where the window has the room.
const WIDTH: f32 = 560.0;
/// The least it keeps clear of the window's sides.
const MARGIN: f32 = 16.0;
/// How far a toast and the bar float over the window's foot.
pub const FLOAT: f32 = 40.0;
/// How far a toast floats while the bar is under it.
pub const FLOAT_OVER: f32 = FLOAT + HEIGHT + 8.0;

/// The space between the parts of the bar, and at its ends.
const PAD: f32 = 12.0;
/// The Cancel button.
const BUTTON: eframe::egui::Vec2 = vec2(110.0, 24.0);

/// Draw the bar and return true when *Cancel render* was clicked. `name` is the workspace
/// whose picture is being rendered, and `destination` where it goes.
pub fn show(
    ctx: &Context,
    view: &RenderView,
    name: &str,
    destination: &str,
    theme: &Theme,
) -> bool {
    Area::new(Id::new("render-banner"))
        .order(Order::Foreground)
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -FLOAT))
        .show(ctx, |ui| bar(ui, view, name, destination, theme))
        .inner
}

fn bar(ui: &mut Ui, view: &RenderView, name: &str, destination: &str, theme: &Theme) -> bool {
    let width = WIDTH.min(ui.ctx().content_rect().width() - 2.0 * MARGIN);
    let (rect, _) = ui.allocate_exact_size(vec2(width, HEIGHT), Sense::hover());
    // The progress, as a darker ground growing across the bar behind the words.
    let action = theme.port(crate::graph::PortType::Action);
    let fraction = view.written as f32 / view.frames.max(1) as f32;
    crate::ui::field(
        ui.painter(),
        rect,
        action,
        Some((fraction, Color32::from_black_alpha(90))),
        action,
    );

    let button = Rect::from_min_size(
        rect.right_center() - vec2(PAD * 0.5 + BUTTON.x, BUTTON.y * 0.5),
        BUTTON,
    );
    let font = FontId::proportional(theme::font_size(theme::FONT_BASE, 1.0));
    // The count ends at the button and the words start at the bar's left, so a count that
    // grows a digit moves neither.
    let count = ui.painter().text(
        button.left_center() - vec2(PAD, 0.0),
        Align2::RIGHT_CENTER,
        format!("{} / {}", view.written, view.frames),
        font.clone(),
        Color32::BLACK,
    );
    let left = rect.left_center() + vec2(PAD, 0.0);
    let words = format!("Rendering {name} to {destination}");
    let room = (count.min.x - PAD - left.x).max(0.0);
    ui.painter().text(
        left,
        Align2::LEFT_CENTER,
        fit_text(ui.ctx(), &font, &words, room, Keep::Start).0,
        font.clone(),
        Color32::BLACK,
    );

    // The one button, in the bar's own colors inverted, so it reads as the thing to press
    // rather than as more of the bar.
    let caption = "Cancel render";
    let response = ui.interact(button, ui.id().with("cancel-render"), Sense::click());
    crate::ui::cursor(&response, eframe::egui::CursorIcon::PointingHand);
    let fill = if response.hovered() {
        theme.bg_hover()
    } else {
        theme.bg_primary()
    };
    ui.painter()
        .rect_filled(button, CornerRadius::same(theme::RADIUS_SM), fill);
    ui.painter().text(
        button.center(),
        Align2::CENTER_CENTER,
        caption,
        font,
        theme.text_primary(),
    );
    crate::ui::accessible(&response, WidgetType::Button, caption);
    response.clicked()
}
