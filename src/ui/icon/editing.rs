// SPDX-License-Identifier: AGPL-3.0-or-later

//! The icons of a timeline's rows and the bar over them.

use super::{Grid, Icon, block};
use eframe::egui::{Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};
use std::f32::consts::{PI, TAU};

/// Paint one of them on `grid`, `s` across.
pub(super) fn paint(painter: &Painter, grid: &Grid, s: f32, icon: Icon, stroke: Stroke) {
    let c = grid.center;
    let at = |x: f32, y: f32| c + vec2(x * s, y * s);
    let color = stroke.color;
    // An upright bar as crisp as the grid makes it, `x` across from the center.
    let bar = |x: f32, high: f32| {
        let x = c.x + x.signum() * grid.whole(x.abs() * s);
        let half = grid.whole(high * s);
        let bar = Rect::from_min_max(
            pos2(x - stroke.width * 0.5, c.y - half),
            pos2(x + stroke.width * 0.5, c.y + half),
        );
        block(painter, bar, color);
    };
    let fill = |points: Vec<Pos2>| {
        painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
    };
    let line = |points: Vec<Pos2>| {
        painter.add(Shape::line(points, stroke));
    };
    let struck = || {
        painter.line_segment([at(-0.34, -0.34), at(0.34, 0.34)], stroke);
    };
    match icon {
        Icon::ToStart => {
            bar(-0.28, 0.27);
            fill(vec![at(0.3, -0.29), at(0.3, 0.29), at(-0.2, 0.0)]);
        }
        Icon::Repeat => {
            // Two halves of a flat ring, an arrowhead on the end of each.
            for way in [1.0, -1.0] {
                let p = |x: f32, y: f32| at(way * x, way * y);
                line(vec![p(-0.36, 0.06), p(-0.36, -0.2), p(0.2, -0.2)]);
                fill(vec![p(0.16, -0.38), p(0.16, -0.02), p(0.4, -0.2)]);
            }
        }
        Icon::Magnet => {
            let wide = Stroke::new(stroke.width * 1.7, color);
            let round = (0..=12).map(|i| {
                let a = PI * i as f32 / 12.0;
                at(0.23 * a.cos(), 0.1 + 0.23 * a.sin())
            });
            let mut horseshoe = vec![at(0.23, -0.1)];
            horseshoe.extend(round);
            horseshoe.push(at(-0.23, -0.1));
            painter.add(Shape::line(horseshoe, wide));
            for x in [-0.23, 0.23] {
                painter.line_segment([at(x, -0.36), at(x, -0.2)], wide);
            }
        }
        Icon::Ripple => {
            let y = c.y - grid.whole(0.22 * s);
            painter.line_segment([pos2(c.x - 0.4 * s, y), pos2(c.x + 0.2 * s, y)], stroke);
            fill(vec![
                pos2(c.x + 0.16 * s, y - 0.18 * s),
                pos2(c.x + 0.16 * s, y + 0.18 * s),
                pos2(c.x + 0.42 * s, y),
            ]);
            let (gap, wide) = (stroke.width * 0.5, grid.whole(0.4 * s));
            let (top, foot) = (c.y + grid.whole(0.06 * s), c.y + grid.whole(0.36 * s));
            for (from, to) in [(-wide, -gap), (gap, wide)] {
                let clip = Rect::from_min_max(pos2(c.x + from, top), pos2(c.x + to, foot));
                block(painter, clip, color);
            }
        }
        Icon::Cut => {
            bar(0.0, 0.4);
            for way in [-1.0, 1.0] {
                let p = |x: f32, y: f32| at(way * x, y);
                line(vec![
                    p(0.18, -0.24),
                    p(0.4, -0.24),
                    p(0.4, 0.24),
                    p(0.18, 0.24),
                ]);
            }
        }
        Icon::Fit => {
            for x in [-0.4, 0.4] {
                bar(x, 0.28);
            }
            painter.line_segment([at(-0.16, 0.0), at(0.16, 0.0)], stroke);
            for way in [-1.0, 1.0] {
                let p = |x: f32, y: f32| at(way * x, y);
                fill(vec![p(0.1, -0.15), p(0.1, 0.15), p(0.3, 0.0)]);
            }
        }
        Icon::Above => {
            let frame = Rect::from_center_size(c, Vec2::splat(2.0 * grid.whole(0.34 * s)));
            block(painter, frame.with_max_y(c.y + stroke.width * 0.5), color);
            painter.rect_stroke(frame, 1, stroke, StrokeKind::Inside);
        }
        Icon::Safe => {
            for half in [0.4, 0.2] {
                let frame = Rect::from_center_size(c, Vec2::splat(2.0 * grid.whole(half * s)));
                painter.rect_stroke(frame, 1, stroke, StrokeKind::Inside);
            }
        }
        Icon::Scopes => {
            let foot = c.y + grid.whole(0.38 * s);
            for (x, high) in [(-0.4_f32, 0.34), (-0.18, 0.76), (0.04, 0.52), (0.26, 0.2)] {
                let left = c.x + x.signum() * grid.whole(x.abs() * s);
                let wide = grid.whole(0.14 * s).max(stroke.width);
                let top = foot - grid.whole(high * s);
                let bar = Rect::from_min_max(pos2(left, top), pos2(left + wide, foot));
                block(painter, bar, color);
            }
        }
        Icon::Eyedropper => {
            // `along` its length from the tip, which is at the lower left, and `side` across it.
            let p = |along: f32, side: f32| {
                let (x, y) = (-0.38 + along + side, 0.38 - along + side);
                at(x, y)
            };
            let tube = [
                (0.0, 0.0),
                (0.08, -0.08),
                (0.42, -0.08),
                (0.42, 0.08),
                (0.08, 0.08),
            ];
            let tube = tube.map(|(along, side)| p(along, side)).to_vec();
            painter.add(Shape::closed_line(tube, stroke));
            painter.line_segment([p(0.43, -0.2), p(0.43, 0.2)], stroke);
            fill(vec![
                p(0.46, -0.12),
                p(0.72, -0.12),
                p(0.72, 0.12),
                p(0.46, 0.12),
            ]);
        }
        Icon::Link => {
            for way in [-1.0, 1.0] {
                let link = Rect::from_center_size(at(0.17 * way, 0.0), vec2(0.5 * s, 0.32 * s));
                painter.rect_stroke(link, 0.16 * s, stroke, StrokeKind::Middle);
            }
        }
        Icon::Eye | Icon::EyeOff => {
            let lid = |way: f32| {
                (0..=10).map(move |i| {
                    let t = i as f32 / 10.0;
                    let x = way * (0.84 * t - 0.42);
                    at(x, -way * 0.27 * (PI * t).sin())
                })
            };
            let outline: Vec<Pos2> = lid(1.0).chain(lid(-1.0)).collect();
            painter.add(Shape::closed_line(outline, stroke));
            painter.circle_filled(c, 0.11 * s, color);
            if icon == Icon::EyeOff {
                struck();
            }
        }
        Icon::Sound | Icon::SoundOff => {
            fill(vec![
                at(-0.38, -0.12),
                at(-0.2, -0.12),
                at(-0.2, 0.12),
                at(-0.38, 0.12),
            ]);
            fill(vec![
                at(-0.22, -0.12),
                at(0.02, -0.32),
                at(0.02, 0.32),
                at(-0.22, 0.12),
            ]);
            if icon == Icon::SoundOff {
                struck();
            } else {
                for r in [0.18, 0.34] {
                    let arc = (0..=8).map(|i| {
                        let a = TAU * 0.13 * (i as f32 / 4.0 - 1.0);
                        at(0.04 + r * a.cos(), r * a.sin())
                    });
                    line(arc.collect());
                }
            }
        }
        Icon::Lock | Icon::LockOpen => {
            let wide = grid.whole(0.3 * s);
            let (top, foot) = (c.y - grid.whole(0.04 * s), c.y + grid.whole(0.38 * s));
            let body = Rect::from_min_max(pos2(c.x - wide, top), pos2(c.x + wide, foot));
            if icon == Icon::Lock {
                painter.rect_filled(body, 1, color);
            } else {
                painter.rect_stroke(body, 1, stroke, StrokeKind::Inside);
            }
            // Open, the shackle is up out of the body, with one leg still in it.
            let up = if icon == Icon::Lock { 0.0 } else { 0.1 * s };
            let (leg, turn) = (0.19 * s, top - 0.14 * s - up);
            let round = (0..=12).map(|i| {
                let a = PI * i as f32 / 12.0;
                pos2(c.x - leg * a.cos(), turn - leg * a.sin())
            });
            let mut shackle = vec![pos2(c.x - leg, top)];
            shackle.extend(round);
            shackle.push(pos2(c.x + leg, top - 1.6 * up));
            line(shackle);
        }
        Icon::Patch => {
            let node = |x: f32, y: f32| {
                let node = Rect::from_center_size(at(x, y), Vec2::splat(0.26 * s));
                painter.rect_filled(node, 1, color);
            };
            node(-0.28, -0.22);
            node(0.28, 0.22);
            let cable = (0..=10).map(|i| {
                let t = i as f32 / 10.0;
                let ease = t * t * (3.0 - 2.0 * t);
                at(0.56 * t - 0.28, 0.44 * ease - 0.22)
            });
            line(cable.collect());
        }
        _ => {}
    }
}
