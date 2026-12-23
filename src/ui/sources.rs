// SPDX-License-Identifier: AGPL-3.0-or-later

//! What an empty Main Input shows: its sources, as icons on the dark screen a picture would
//! fill, each a click from running.
//!
//! The select above says the same choices in words. This is for a hand that has not chosen
//! yet, in the one place in the panel that is otherwise a black box, and it is gone the moment
//! there is a source. The icons are line drawings in the text's own ink, as every icon here is
//! geometry ([`crate::ui::icon`]); the test pattern alone is in color, because it is.

use crate::ui::theme::{self, Theme};
use eframe::egui::{
    Align2, Color32, CursorIcon, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui,
    WidgetType, vec2,
};

/// A source's drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Camera,
    Screen,
    Clip,
    /// Another app's picture on this machine: Syphon or Spout.
    App,
    /// Another machine's picture: NDI.
    Network,
    Bars,
    Speaker,
    Microphone,
    /// The video source's own soundtrack.
    Soundtrack,
    Note,
}

/// One source on offer.
#[derive(Debug, Clone, Copy)]
pub struct Tile<'a> {
    pub glyph: Glyph,
    pub label: &'a str,
    /// What choosing it does, at the foot of the box while the pointer is on it.
    pub says: &'a str,
}

const TILE: eframe::egui::Vec2 = vec2(86.0, 58.0);
const GAP: f32 = 4.0;
const GLYPH: f32 = 24.0;
/// The line at the foot of the box.
const FOOT: f32 = 20.0;

/// Draw the tiles in `rect`, centered, three to a row or all in one where one is all that
/// fits, with `empty` at the foot until the pointer is on a tile. Answers the one clicked.
///
/// Too small a box holds the words alone.
pub fn tiles(ui: &Ui, rect: Rect, tiles: &[Tile<'_>], empty: &str, theme: &Theme) -> Option<usize> {
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let font = theme::ui_font(theme::FONT_TINY);
    let room = Rect::from_min_max(rect.min, rect.max - vec2(0.0, FOOT)).shrink(GAP);
    let tall = room.height() >= TILE.y * 2.0 + GAP;
    let columns = if tall {
        tiles.len().min(3)
    } else {
        tiles.len()
    }
    .max(1);
    let rows = tiles.len().div_ceil(columns);
    let width = ((room.width() + GAP) / columns as f32 - GAP).min(TILE.x);
    let fits = width >= GLYPH * 2.0 && room.height() >= TILE.y;

    let mut clicked = None;
    let mut says = empty;
    if fits {
        let block = rows as f32 * (TILE.y + GAP) - GAP;
        for (row, chunk) in tiles.chunks(columns).enumerate() {
            let across = chunk.len() as f32 * (width + GAP) - GAP;
            let start = Pos2::new(
                room.center().x - across * 0.5,
                room.center().y - block * 0.5 + row as f32 * (TILE.y + GAP),
            );
            for (column, tile) in chunk.iter().enumerate() {
                let at = Rect::from_min_size(
                    start + vec2(column as f32 * (width + GAP), 0.0),
                    vec2(width, TILE.y),
                );
                let w = ui
                    .interact(
                        at,
                        ui.id().with(("source", empty, tile.label)),
                        Sense::click(),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand);
                crate::ui::accessible(
                    &w,
                    WidgetType::Button,
                    format_args!("choose {}", tile.label),
                );
                let ink = if w.hovered() || w.has_focus() {
                    says = tile.says;
                    painter.rect_filled(at, theme::RADIUS_SM, theme.bg_interactive());
                    theme.text_primary()
                } else {
                    theme.text_muted()
                };
                let icon = Rect::from_center_size(
                    Pos2::new(at.center().x, at.min.y + 9.0 + GLYPH * 0.5),
                    vec2(GLYPH, GLYPH),
                );
                glyph(&painter, icon, tile.glyph, ink);
                painter.text(
                    Pos2::new(at.center().x, at.max.y - 11.0),
                    Align2::CENTER_CENTER,
                    tile.label,
                    font.clone(),
                    ink,
                );
                if w.clicked() {
                    clicked = Some(row * columns + column);
                }
            }
        }
    }
    let foot = if fits {
        Rect::from_min_max(Pos2::new(rect.min.x, rect.max.y - FOOT), rect.max)
    } else {
        rect
    };
    painter.text(
        foot.center(),
        Align2::CENTER_CENTER,
        says,
        font,
        theme.text_muted(),
    );
    let w = ui.interact(foot, ui.id().with(("source-foot", empty)), Sense::hover());
    crate::ui::accessible(&w, WidgetType::Label, says);
    clicked
}

/// Paint one source's drawing in `rect`.
fn glyph(painter: &Painter, rect: Rect, glyph: Glyph, color: Color32) {
    let s = rect.width();
    let p = |x: f32, y: f32| rect.min + vec2(s * x, s * y);
    let stroke = Stroke::new(1.5, color);
    let frame = |a: Pos2, b: Pos2| {
        painter.rect_stroke(Rect::from_min_max(a, b), 2.0, stroke, StrokeKind::Middle);
    };
    let play = |a: Pos2, b: Pos2, c: Pos2| {
        painter.add(Shape::convex_polygon(vec![a, b, c], color, Stroke::NONE));
    };
    // An arc about `at`, from one turn to another, clockwise from the right.
    let arc = |at: Pos2, r: f32, from: f32, to: f32| {
        let points = (0..=14)
            .map(|i| {
                let a = std::f32::consts::TAU * (from + (to - from) * i as f32 / 14.0);
                at + vec2(a.cos(), a.sin()) * (r * s)
            })
            .collect();
        painter.add(Shape::line(points, stroke));
    };
    match glyph {
        Glyph::Camera => {
            frame(p(0.02, 0.22), p(0.66, 0.78));
            painter.add(Shape::closed_line(
                vec![p(0.66, 0.42), p(0.98, 0.24), p(0.98, 0.76), p(0.66, 0.58)],
                stroke,
            ));
        }
        Glyph::Screen => {
            frame(p(0.02, 0.12), p(0.98, 0.72));
            painter.line_segment([p(0.5, 0.72), p(0.5, 0.9)], stroke);
            painter.line_segment([p(0.28, 0.9), p(0.72, 0.9)], stroke);
        }
        Glyph::Clip => {
            frame(p(0.02, 0.16), p(0.98, 0.84));
            play(p(0.4, 0.34), p(0.66, 0.5), p(0.4, 0.66));
        }
        Glyph::App => {
            frame(p(0.02, 0.3), p(0.7, 0.94));
            painter.add(Shape::line(
                vec![
                    p(0.3, 0.3),
                    p(0.3, 0.06),
                    p(0.98, 0.06),
                    p(0.98, 0.7),
                    p(0.7, 0.7),
                ],
                stroke,
            ));
        }
        Glyph::Network => {
            let ends = [p(0.5, 0.18), p(0.14, 0.82), p(0.86, 0.82)];
            painter.add(Shape::closed_line(ends.to_vec(), stroke));
            for end in ends {
                painter.circle_filled(end, 0.13 * s, color);
            }
        }
        Glyph::Bars => {
            // The seven bars at three quarters, dimmed or lit with the rest of the tiles.
            const BARS: [[u8; 3]; 7] = [
                [191, 191, 191],
                [191, 191, 0],
                [0, 191, 191],
                [0, 191, 0],
                [191, 0, 191],
                [191, 0, 0],
                [0, 0, 191],
            ];
            let lit = f32::from(color.r().max(color.g()).max(color.b())) / 255.0;
            let (a, b) = (p(0.02, 0.16), p(0.98, 0.84));
            let step = (b.x - a.x) / BARS.len() as f32;
            for (i, [r, g, blue]) in BARS.into_iter().enumerate() {
                let x = a.x + step * i as f32;
                painter.rect_filled(
                    Rect::from_min_max(Pos2::new(x, a.y), Pos2::new(x + step, b.y)),
                    0.0,
                    Color32::from_rgb(r, g, blue).gamma_multiply(lit),
                );
            }
        }
        Glyph::Speaker => {
            painter.add(Shape::closed_line(
                vec![
                    p(0.04, 0.36),
                    p(0.22, 0.36),
                    p(0.46, 0.14),
                    p(0.46, 0.86),
                    p(0.22, 0.64),
                    p(0.04, 0.64),
                ],
                stroke,
            ));
            arc(p(0.46, 0.5), 0.24, -0.13, 0.13);
            arc(p(0.46, 0.5), 0.46, -0.13, 0.13);
        }
        Glyph::Microphone => {
            painter.rect_stroke(
                Rect::from_min_max(p(0.34, 0.02), p(0.66, 0.58)),
                0.16 * s,
                stroke,
                StrokeKind::Middle,
            );
            arc(p(0.5, 0.42), 0.34, 0.0, 0.5);
            painter.line_segment([p(0.5, 0.76), p(0.5, 0.96)], stroke);
            painter.line_segment([p(0.3, 0.96), p(0.7, 0.96)], stroke);
        }
        Glyph::Soundtrack => {
            frame(p(0.02, 0.2), p(0.58, 0.8));
            play(p(0.2, 0.36), p(0.44, 0.5), p(0.2, 0.64));
            arc(p(0.58, 0.5), 0.2, -0.13, 0.13);
            arc(p(0.58, 0.5), 0.38, -0.13, 0.13);
        }
        Glyph::Note => {
            painter.add(Shape::line(
                vec![p(0.32, 0.78), p(0.32, 0.18), p(0.86, 0.06), p(0.86, 0.66)],
                stroke,
            ));
            painter.circle_filled(p(0.2, 0.8), 0.14 * s, color);
            painter.circle_filled(p(0.74, 0.68), 0.14 * s, color);
        }
    }
}
