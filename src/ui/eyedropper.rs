// SPDX-License-Identifier: AGPL-3.0-or-later

//! The eyedropper: a color taken from a picture on screen.
//!
//! The color popup arms it ([`button`]), so every color in the app has it. While it is armed the
//! popup is away, and a clear layer over the whole window has the pointer ([`show`]): nothing
//! under it hears the click. Whatever draws a picture asks where the pointer is ([`pointed`]),
//! and the color there comes off the GPU some frames later ([`give`]): it is shown beside the
//! pointer, and after a click it goes back through the popup that asked, which hands it on as it
//! does a color picked in its own square.
//!
//! Escape and a right click give it up. A click off every picture does nothing, and so does one
//! on a window that is over them. It is given up as well once the popup it is for is no longer
//! drawn: the tab changed, or its node went.

use crate::graph::NodeId;
use crate::ui::icon::{self, Icon};
use crate::ui::theme::{self, Theme};
use eframe::egui::{
    Align2, Area, Context, CursorIcon, FontId, Id, Key, Modifiers, Order, PointerButton, Pos2,
    Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, vec2,
};

/// The button in the popup, and the icon on it and the swatch beside the pointer.
pub(super) const BUTTON: f32 = 22.0;
const ICON: f32 = 14.0;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Stage {
    Armed,
    /// Clicked in this frame.
    Pressed,
    /// The color that was clicked is on its way.
    Reading,
    Read([f32; 3]),
    /// Given up in this frame. The popup is back in the next, since the click that gives it up
    /// would be one beside the popup.
    GivenUp,
}

/// The one eyedropper of a window, in its egui memory.
#[derive(Debug, Clone, Copy)]
struct Eyedropper {
    /// The popup the color is for.
    popup: Id,
    /// The node the color is a control of.
    node: Option<NodeId>,
    stage: Stage,
    /// Where the pointer is, but over a window.
    at: Option<Pos2>,
    /// The color last read there.
    under: Option<[f32; 3]>,
    /// The pass that popup was last drawn in.
    seen: u64,
}

/// Asked before the memory is opened, which is behind the same lock.
fn key(ctx: &Context) -> Id {
    Id::new(("eyedropper", ctx.viewport_id()))
}

fn held(ctx: &Context) -> Option<Eyedropper> {
    let key = key(ctx);
    ctx.data(|d| d.get_temp(key))
}

fn put_down(ctx: &Context) {
    let key = key(ctx);
    ctx.data_mut(|d| d.remove::<Eyedropper>(key));
}

fn hold(ctx: &Context, one: Eyedropper) {
    let key = key(ctx);
    ctx.data_mut(|d| d.insert_temp(key, one));
}

/// The button that arms it for `popup`, whose color is a control of `node` where it is one.
pub(super) fn button(ui: &mut Ui, popup: Id, node: Option<NodeId>, theme: &Theme) {
    let look = eframe::egui::Button::new("")
        .min_size(vec2(BUTTON, 0.0))
        .fill(theme.bg_interactive());
    let button = ui.add(look);
    super::accessible(
        &button,
        eframe::egui::WidgetType::Button,
        "color from a picture",
    );
    let at = Rect::from_center_size(button.rect.center(), Vec2::splat(ICON));
    icon::paint(ui.painter(), at, Icon::Eyedropper, theme.text_secondary());
    if button
        .on_hover_text("Take a color from a picture")
        .clicked()
    {
        arm(ui.ctx(), popup, node);
    }
}

/// Take it up for `popup`, which is whatever asks [`of`] for the color in every frame.
pub(super) fn arm(ctx: &Context, popup: Id, node: Option<NodeId>) {
    let one = Eyedropper {
        popup,
        node,
        stage: Stage::Armed,
        at: None,
        under: None,
        seen: ctx.cumulative_pass_nr(),
    };
    hold(ctx, one);
    ctx.request_repaint();
}

/// What the popup it is for has of it.
pub(super) enum For {
    /// It is not for this popup.
    Another,
    /// It is, and the popup stays away until there is a color.
    Waiting,
    Color([f32; 3]),
}

/// Asked by a popup as it is drawn, which is what keeps the eyedropper up.
pub(super) fn of(ctx: &Context, popup: Id) -> For {
    let Some(mut one) = held(ctx).filter(|one| one.popup == popup) else {
        return For::Another;
    };
    if let Stage::Read(color) = one.stage {
        put_down(ctx);
        return For::Color(color);
    }
    one.seen = ctx.cumulative_pass_nr();
    hold(ctx, one);
    For::Waiting
}

/// Take the pointer while it is armed. First in a frame, before anything reads Escape.
pub fn show(ctx: &Context, theme: &Theme) {
    let Some(mut one) = held(ctx) else {
        return;
    };
    if one.seen + 1 < ctx.cumulative_pass_nr() {
        put_down(ctx);
        return;
    }
    if one.stage == Stage::GivenUp {
        put_down(ctx);
    }
    if one.stage != Stage::Armed {
        return;
    }
    let screen = ctx.content_rect();
    let layer = Area::new(key(ctx))
        .order(Order::Tooltip)
        .fixed_pos(screen.min)
        .movable(false)
        .show(ctx, |ui| {
            let hand = ui.allocate_response(screen.size(), Sense::click());
            beside(ui, &hand, one.under, theme);
            hand
        });
    let hand = layer.inner.on_hover_cursor(CursorIcon::Crosshair);
    let escaped = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    if escaped || hand.clicked_by(PointerButton::Secondary) {
        one.stage = Stage::GivenUp;
        hold(ctx, one);
        ctx.request_repaint();
        return;
    }
    let covered = |at: Pos2| {
        ctx.memory(|m| {
            let up = m.areas().visible_layer_ids().into_iter();
            up.filter(|layer| layer.order == Order::Middle)
                .filter_map(|layer| m.area_rect(layer.id))
                .any(|window| window.contains(at))
        })
    };
    one.at = hand.hover_pos().filter(|at| !covered(*at));
    if hand.clicked() && one.at.is_some() {
        one.stage = Stage::Pressed;
    }
    hold(ctx, one);
}

/// The color under the pointer and what to do, beside it.
fn beside(ui: &Ui, hand: &Response, under: Option<[f32; 3]>, theme: &Theme) {
    let Some(at) = hand.hover_pos() else {
        return;
    };
    let says = "Click a picture. Esc gives up.";
    let font = FontId::proportional(theme::FONT_TINY);
    let ink = theme.text_primary();
    let text = ui.painter().layout_no_wrap(says.to_owned(), font, ink);
    let size = vec2(ICON + 6.0, 0.0) + text.size() + vec2(12.0, 8.0);
    // Below and to the right of it, or on the other side where the window ends.
    let screen = hand.rect;
    let off = |at: f32, size: f32, end: f32| {
        if at + 14.0 + size > end {
            at - 14.0 - size
        } else {
            at + 14.0
        }
    };
    let corner = eframe::egui::pos2(
        off(at.x, size.x, screen.max.x),
        off(at.y, size.y, screen.max.y),
    );
    let tag = Rect::from_min_size(corner, size);
    let painter = ui.painter();
    painter.rect_filled(tag, theme::RADIUS_SM, theme.bg_secondary());
    let swatch = Rect::from_center_size(
        tag.left_center() + vec2(6.0 + ICON * 0.5, 0.0),
        Vec2::splat(ICON),
    );
    if let Some([r, g, b]) = under {
        let color = super::color::to_color32([r, g, b, 1.0]);
        painter.rect_filled(swatch, theme::RADIUS_SM, color);
    }
    let edge = Stroke::new(1.0, theme.border_normal());
    painter.rect_stroke(swatch, theme::RADIUS_SM, edge, StrokeKind::Inside);
    let words =
        Align2::LEFT_CENTER.anchor_size(tag.left_center() + vec2(12.0 + ICON, 0.0), text.size());
    painter.galley(words.min, text, ink);
}

/// Where a color is wanted from in this frame, and the node it is for.
pub fn pointed(ctx: &Context) -> Option<(Pos2, Option<NodeId>)> {
    let one = held(ctx).filter(|one| matches!(one.stage, Stage::Armed | Stage::Pressed))?;
    one.at.map(|at| (at, one.node))
}

/// Whether that is a click, and not only the pointer there.
pub fn pressed(ctx: &Context) -> bool {
    held(ctx).is_some_and(|one| one.stage == Stage::Pressed)
}

/// This frame's click has been looked at: a picture was there and is being read, or there was
/// none and the next click is waited for.
pub fn answered(ctx: &Context, reading: bool) {
    if let Some(mut one) = held(ctx).filter(|one| one.stage == Stage::Pressed) {
        one.stage = if reading {
            Stage::Reading
        } else {
            Stage::Armed
        };
        hold(ctx, one);
        ctx.request_repaint();
    }
}

/// The color that was read, or none where there is no picture or it is clear. Whether it was the
/// one clicked, which goes to the popup.
pub fn give(ctx: &Context, color: Option<[f32; 3]>) -> bool {
    let Some(mut one) = held(ctx) else {
        return false;
    };
    let taken = color.filter(|_| one.stage == Stage::Reading);
    one.stage = match (taken, one.stage) {
        (Some(color), _) => Stage::Read(color),
        (None, Stage::Reading) => Stage::Armed,
        (None, stage) => stage,
    };
    one.under = color;
    hold(ctx, one);
    taken.is_some()
}
