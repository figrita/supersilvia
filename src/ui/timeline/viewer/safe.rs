// SPDX-License-Identifier: AGPL-3.0-or-later

//! What to keep clear of the edges of a frame, drawn over the viewer and nowhere else.
//!
//! On an upright frame it is what the apps of a phone put over a film: a heading at its top, their
//! buttons down its right side, and who made it and what is said of it at its foot. On any other it
//! is the two frames of television.

use crate::ui::icon::{self, Icon};
use crate::ui::theme::Theme;
use eframe::egui::{
    Color32, Painter, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, WidgetType,
    pos2, vec2,
};

/// A phone's screen, which is what these are measured on.
const PHONE: Vec2 = vec2(1080.0, 1920.0);

/// How much of the top of it, of its right side and of its foot is covered, which is the most that
/// any of these leaves free, as they were in October and November 2026:
///
/// | | top | right | foot | from |
/// |---|---|---|---|---|
/// | TikTok | 240 | 180 | 660 | its *In-Feed Standard* file, at `ads.tiktok.com/help/article/tiktok-auction-in-feed-ads` |
/// | Instagram Reels | 269 | 65 | 672 | 14, 6 and 35 percent, at `facebook.com/business/ads-guide/update/video/instagram-reels` |
/// | YouTube Shorts | 288 | 192 | 672 | the picture at `support.google.com/google-ads/answer/9128498` |
///
/// They are given for advertisements, which have a button more over them than other films, and none
/// of the three gives them for those.
const COVERED: (f32, f32, f32) = (288.0, 192.0, 672.0);

/// The shares of a wide frame that action and titles are kept inside, as EBU R 95 and SMPTE
/// ST 2046-1 have them.
const TELEVISION: [f32; 2] = [0.93, 0.9];

/// How large the button is.
const SIDE: f32 = 16.0;

/// The button that shows them, with its right end at `right` and its middle at `y`.
pub(super) fn switch(ui: &Ui, on: &mut bool, upright: bool, (right, y): (f32, f32), theme: &Theme) {
    let rect = Rect::from_center_size(pos2(right - SIDE * 0.5, y), Vec2::splat(SIDE));
    let response = ui.interact(rect, ui.id().with("safe areas"), Sense::click());
    crate::ui::pointing(&response);
    if response.clicked() {
        *on = !*on;
    }
    response.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, *on, "Safe areas"));
    let ink = match (*on, response.hovered()) {
        (true, _) => theme.accent(),
        (false, true) => theme.text_primary(),
        (false, false) => theme.text_muted(),
    };
    icon::paint(ui.painter(), rect, Icon::Safe, ink);
    let does = if *on { "Hide" } else { "Show" };
    response.on_hover_text(if upright {
        format!("{does} where phones put their buttons")
    } else {
        format!("{does} the action and title frames")
    });
}

/// Draw them over the frame, which is at `on`.
pub(super) fn show(painter: &Painter, on: Rect, upright: bool) {
    let painter = painter.with_clip_rect(on.intersect(painter.clip_rect()));
    let light = Stroke::new(1.0, Color32::from_white_alpha(190));
    let dark = Stroke::new(3.0, Color32::from_black_alpha(110));
    if !upright {
        for share in TELEVISION {
            let inside = Rect::from_center_size(on.center(), on.size() * share);
            for stroke in [dark, light] {
                painter.rect_stroke(inside, 0.0, stroke, StrokeKind::Middle);
            }
        }
        return;
    }
    let screen = screen(on);
    let clear = clear(screen);
    // Seen over black and over white.
    let veil = Color32::from_rgba_unmultiplied(128, 128, 128, 110);
    for covered in [
        screen.with_max_y(clear.min.y),
        screen.with_min_y(clear.max.y),
        Rect::from_x_y_ranges(clear.max.x..=screen.max.x, clear.y_range()),
    ] {
        painter.rect_filled(covered, 0.0, veil);
    }
    let edge = vec![
        clear.left_top(),
        clear.right_top(),
        clear.right_bottom(),
        clear.left_bottom(),
    ];
    for stroke in [dark, light] {
        painter.add(Shape::line(edge.clone(), stroke));
    }
}

/// The phone's screen a frame at `on` is seen on: as large as it is, and past it where the frame is
/// of another shape.
fn screen(on: Rect) -> Rect {
    let scale = (on.width() / PHONE.x).max(on.height() / PHONE.y);
    Rect::from_center_size(on.center(), PHONE * scale)
}

/// The part of a screen that nothing covers.
fn clear(screen: Rect) -> Rect {
    let (top, right, foot) = COVERED;
    let scale = screen.width() / PHONE.x;
    Rect::from_min_max(
        screen.min + vec2(0.0, top) * scale,
        screen.max - vec2(right, foot) * scale,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_upright_frame_of_another_shape_lies_in_the_middle_of_the_screen() {
        let near = |a: Rect, b: Rect| {
            assert!(
                a.min.distance(b.min) < 0.01 && a.max.distance(b.max) < 0.01,
                "{a} {b}"
            );
        };
        // The shape of the screen: the numbers themselves.
        let on = Rect::from_min_size(pos2(10.0, 20.0), PHONE * 0.5);
        near(screen(on), on);
        near(
            clear(on),
            Rect::from_min_max(pos2(10.0, 164.0), pos2(454.0, 644.0)),
        );
        // Four by five is as wide, with room over and under it that takes most of the heading.
        let on = Rect::from_min_size(pos2(0.0, 0.0), vec2(540.0, 675.0));
        let whole = Rect::from_min_size(pos2(0.0, -142.5), vec2(540.0, 960.0));
        near(screen(on), whole);
        assert!((clear(whole).min.y - 1.5).abs() < 0.01);
    }
}
