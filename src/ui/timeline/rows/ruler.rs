// SPDX-License-Identifier: AGPL-3.0-or-later

//! The ruler: the time over the rows, the range that plays and the playhead.
//!
//! The upper part has the times, and a press anywhere on it puts the playhead there. Under it is
//! a strip for the two ends of the range, so neither is ever in the playhead's way.

use super::acts::Acts;
use super::hand::{Grab, Hand};
use super::lay::{Lay, RULER, Ticks};
use super::menus;
use super::{actions, time};
use crate::timeline::{End, Frames, Timeline};
use crate::transport;
use crate::ui::theme;
use eframe::egui::{
    Align2, CursorIcon, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, WidgetInfo,
    WidgetType, pos2, vec2,
};

/// The two parts: the times, and the strip under them.
fn parts(lay: &Lay) -> (Rect, Rect) {
    lay.ruler.split_top_bottom_at_y(lay.ruler.min.y + RULER)
}

/// Draw it, with `timeline` as a hand on it would leave it, and take what is pressed on.
pub(super) fn show(ui: &mut Ui, lay: &Lay, acts: &mut Acts<'_, '_>, timeline: &Timeline) {
    let theme = acts.view.theme;
    let (times, strip) = parts(lay);
    let painter = ui.painter().with_clip_rect(lay.ruler);
    painter.rect_filled(lay.ruler, 0.0, theme.body());
    painter.hline(
        lay.ruler.x_range(),
        lay.ruler.max.y - 0.5,
        Stroke::new(1.0, theme.edge()),
    );
    ticks(&painter, lay, acts, times, timeline);

    let ground = ui.interact(lay.ruler, ui.id().with("ruler"), Sense::click_and_drag());
    ground.widget_info(|| WidgetInfo::labeled(WidgetType::Other, acts.open(), "Ruler"));
    crate::ui::cursor(&ground, CursorIcon::ResizeHorizontal);
    menus::ruler(&ground, acts);

    range(ui, &painter, lay, acts, strip, timeline);
    // Asked last: the ground is under both ends on it.
    if let Some(at) = pressed(ui, &ground, acts) {
        let resume = acts.view.head.playing;
        if resume {
            // Held still under the hand, and heard again from where it is let go of.
            acts.out.transport.push(transport::Command::Pause);
        }
        acts.seek(lay.nearest(at.x));
        acts.desk.rows.reveal = false;
        take(acts, lay, Grab::Scrub { resume }, at);
    }
    playhead_flag(&painter, lay, acts, times);
}

/// Where a press on `response` landed, on the pass it did.
pub(super) fn pressed(ui: &Ui, response: &Response, acts: &Acts<'_, '_>) -> Option<Pos2> {
    let free = acts.open() && acts.desk.rows.hand.is_none() && response.contains_pointer();
    let press = ui.input(|i| {
        let at = i.pointer.press_origin().or(i.pointer.latest_pos());
        at.filter(|_| i.pointer.primary_pressed())
    });
    press.filter(|_| free)
}

pub(super) fn take(acts: &mut Acts<'_, '_>, lay: &Lay, grab: Grab, at: Pos2) {
    acts.desk.rows.hand = Some(Hand::new(grab, acts, lay, at));
}

fn ticks(painter: &Painter, lay: &Lay, acts: &Acts<'_, '_>, times: Rect, timeline: &Timeline) {
    let theme = acts.view.theme;
    let Ticks { small, large } = Ticks::at(timeline.fps, lay.scale);
    let first = (lay.frame(times.min.x).floor() as Frames).max(0) / large * large;
    let last = lay.frame(times.max.x).ceil() as Frames;
    let ppp = painter.pixels_per_point();
    let font = theme::ui_font(theme::FONT_TINY + 0.4);
    let mut at = first;
    while at <= last {
        // On a whole pixel, so every tick is as dark as the next.
        let x = ((lay.x(at as f64) * ppp).floor() + 0.5) / ppp;
        let is_large = at % large == 0;
        let (high, ink) = if is_large {
            (7.0, theme.border_strong())
        } else {
            (4.0, theme.border_normal())
        };
        painter.vline(
            x,
            times.max.y - high..=times.max.y,
            Stroke::new(1.0 / ppp, ink),
        );
        if is_large {
            painter.text(
                pos2(x + 3.0, times.min.y + 2.0),
                Align2::LEFT_TOP,
                time::tick(at, large, timeline.fps),
                font.clone(),
                theme.text_muted(),
            );
        }
        at += small;
    }
}

/// What plays and is exported, as a band with an end at each side to drag.
fn range(
    ui: &mut Ui,
    painter: &Painter,
    lay: &Lay,
    acts: &mut Acts<'_, '_>,
    strip: Rect,
    timeline: &Timeline,
) {
    let theme = acts.view.theme;
    let Some((from, to)) = acts.view.band(timeline) else {
        return;
    };
    let band = Rect::from_x_y_ranges(lay.x(from as f64)..=lay.x(to as f64), strip.y_range());
    let band = band.shrink2(vec2(0.0, 1.0));
    let ink = if super::inputs::is_marked(&acts.view.takes, timeline) {
        theme.recording()
    } else {
        theme.primary()
    };
    painter.rect_filled(band, 0.0, ink.gamma_multiply(0.22));
    for (end, x, name, said) in [
        (End::Start, band.min.x, "Range start", from),
        (End::Finish, band.max.x, "Range end", to),
    ] {
        // A bracket, its back on the frame and its feet toward the middle.
        let inward = if end == End::Start { 1.0 } else { -1.0 };
        let hit = Rect::from_x_y_ranges(x - 4.0..=x + 4.0, strip.y_range());
        let hit = hit.translate(vec2(inward * 2.0, 0.0));
        let response = ui.interact(
            hit.intersect(lay.ruler),
            ui.id().with(("range end", end)),
            Sense::click_and_drag(),
        );
        response.widget_info(|| {
            let at = time::stamp(said, timeline.fps);
            WidgetInfo::labeled(WidgetType::Slider, acts.open(), format!("{name}, {at}"))
        });
        crate::ui::cursor(&response, CursorIcon::ResizeHorizontal);
        let ink = if response.hovered() {
            theme.text_primary()
        } else {
            ink
        };
        painter.line(
            vec![
                pos2(x + inward * 5.0, band.min.y + 0.75),
                pos2(x + inward * 0.75, band.min.y + 0.75),
                pos2(x + inward * 0.75, band.max.y - 0.75),
                pos2(x + inward * 5.0, band.max.y - 0.75),
            ],
            Stroke::new(1.5, ink),
        );
        if let Some(at) = pressed(ui, &response, acts) {
            take(acts, lay, Grab::Range { end }, at);
        }
    }
}

/// The playhead's flag, over its line.
fn playhead_flag(painter: &Painter, lay: &Lay, acts: &Acts<'_, '_>, times: Rect) {
    let theme = acts.view.theme;
    let x = lay.x(acts.desk.rows.place(acts.view));
    let (half, top, foot) = (5.5, times.max.y - 12.0, times.max.y);
    painter.vline(
        x,
        foot - 2.0..=lay.ruler.max.y,
        Stroke::new(1.5, theme.text_primary()),
    );
    painter.add(Shape::convex_polygon(
        vec![
            pos2(x - half, top),
            pos2(x + half, top),
            pos2(x + half, foot - 5.5),
            pos2(x, foot),
            pos2(x - half, foot - 5.5),
        ],
        theme.text_primary(),
        Stroke::new(1.0, theme.edge()),
    ));
}

/// What of the ruler goes down through the rows: outside the range is dark, every event
/// with a name that is caught on has a faint line, and the playhead its own.
pub(super) fn over_rows(painter: &Painter, lay: &Lay, acts: &Acts<'_, '_>, timeline: &Timeline) {
    let theme = acts.view.theme;
    let lanes = lay.lanes;
    if let Some((from, to)) = acts.view.band(timeline) {
        let dark = eframe::egui::Color32::from_black_alpha(90);
        let (from, to) = (lay.x(from as f64), lay.x(to as f64));
        for part in [
            lanes.with_max_x(from.clamp(lanes.min.x, lanes.max.x)),
            lanes.with_min_x(to.clamp(lanes.min.x, lanes.max.x)),
        ] {
            if part.is_positive() {
                painter.rect_filled(part, 0.0, dark);
            }
        }
    }
    let faint = Stroke::new(1.0, theme.primary().gamma_multiply(0.3));
    for (_, row) in actions::caught(acts.view, lay.scale) {
        for hit in row.hits().iter().filter(|hit| !hit.name.is_empty()) {
            let at = timeline.fps.frames(hit.at);
            if lay.shows(at) {
                painter.vline(lay.x(at), lanes.y_range(), faint);
            }
        }
    }
    let place = acts.desk.rows.place(acts.view);
    if lay.shows(place) {
        let stroke = Stroke::new(1.5, theme.text_primary());
        painter.vline(lay.x(place), lanes.y_range(), stroke);
    }
}
