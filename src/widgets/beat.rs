// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Beat Tracker's picture: a ring with a tick for each beat of the bar, the first one long,
//! and a dot that goes round it once a bar; beside it the tempo, which beat of the bar it is and
//! a bar as long as the tracker is sure; and under them, in words, what it is doing
//! ([`CpuNode::status`](crate::nodes::CpuNode::status)). With no beat the ring is empty and the
//! words say why.
//!
//! Its height is one a gear's is, whatever it says. Read-only: a hand carries the node by it.

use super::gear::{CORNER, HEIGHT, LINE, PAD};
use super::{RegionDef, RegionEvent, RegionUi};
use crate::nodes::gear::Reading;
use crate::nodes::phasor::fraction;
use crate::ui::theme;
use eframe::egui::{
    Align2, CornerRadius, FontId, Rect, Sense, Stroke, StrokeKind, WidgetType, pos2, vec2,
};
use std::f32::consts::{PI, TAU};

pub const BEAT: RegionDef = RegionDef {
    size: |_, _| HEIGHT,
    show,
    ..RegionDef::EMPTY
};

/// How tall the bar of its confidence is.
const SURE: f32 = 4.0;

/// Where the sound is chosen, for a hand over the words.
const WHERE: &str = "It listens to the Main Input: choose a sound there, under Audio.";

fn show(r: &mut RegionUi<'_>) -> Vec<RegionEvent> {
    let z = r.zoom;
    let rect = r.rect;
    let side = (rect.height() - LINE * z - 2.0 * PAD * z).max(8.0);
    let square = Rect::from_min_size(rect.min + vec2(PAD * z, PAD * z), vec2(side, side));
    let (left, right) = (square.max.x + PAD * z, rect.max.x - PAD * z);
    let painter =
        r.ui.painter()
            .with_clip_rect(r.ui.clip_rect().intersect(rect));
    let radius = CornerRadius::same((CORNER * z).round() as u8);
    painter.rect_filled(square, radius, r.theme.well());
    painter.rect_stroke(
        square,
        radius,
        Stroke::new((1.0 * z).max(1.0), r.theme.border_normal()),
        StrokeKind::Inside,
    );

    let (beats, bar, bpm, confidence) = match r.live.gear {
        Some(&Reading::Beat {
            beats,
            bar,
            bpm,
            confidence,
        }) => (beats, bar.max(1), bpm, confidence),
        _ => (0.0, 1, None, 0.0),
    };
    let center = square.center();
    let ring = side * 0.36;
    let line = |w: f32, color| Stroke::new((w * z).max(0.8), color);
    let around = |turn: f64, rad: f32| {
        let a = TAU * turn as f32 - PI / 2.0;
        center + vec2(a.cos(), a.sin()) * rad
    };
    let color = if bpm.is_some() {
        r.theme.port(crate::graph::PortType::UniformNumber)
    } else {
        r.theme.border_subtle()
    };
    painter.circle_stroke(center, ring, line(1.4, color));
    for beat in 0..bar {
        let turn = f64::from(beat) / f64::from(bar);
        let (from, to, w) = if beat == 0 {
            (0.72, 1.28, 1.8)
        } else {
            (0.88, 1.12, 1.2)
        };
        painter.line_segment(
            [around(turn, ring * from), around(turn, ring * to)],
            line(w, r.theme.primary()),
        );
    }
    let in_bar = fraction(beats, f64::from(bar));
    let mut said = vec!["—".to_string()];
    if let Some(bpm) = bpm {
        painter.circle_filled(
            around(in_bar / f64::from(bar), ring),
            3.0 * z,
            r.theme.text_primary(),
        );
        said = vec![
            format!("{bpm:.1} BPM"),
            format!("beat {} of {bar}", (in_bar as u32).min(bar - 1) + 1),
        ];
    }

    let small = FontId::proportional(theme::font_size(theme::FONT_TINY, z));
    let mut y = square.min.y + 2.0 * z;
    for (i, words) in said.iter().enumerate() {
        let (font, color, step) = if i == 0 {
            let big = FontId::proportional(theme::font_size(theme::FONT_BASE, z));
            (big, r.theme.readout(), 16.0)
        } else {
            (small.clone(), r.theme.text_secondary(), 12.0)
        };
        painter.text(pos2(left, y), Align2::LEFT_TOP, words, font, color);
        y += step * z;
    }
    let sure = Rect::from_min_max(
        pos2(left, square.max.y - (SURE + 2.0) * z),
        pos2(right, square.max.y - 2.0 * z),
    );
    let round = CornerRadius::same((SURE * 0.5 * z).round() as u8);
    painter.rect_filled(sure, round, r.theme.well());
    let mut full = sure;
    full.set_width(sure.width() * confidence.clamp(0.0, 1.0));
    painter.rect_filled(full, round, color);
    let label = Rect::from_min_max(pos2(left, sure.min.y - 13.0 * z), pos2(right, sure.min.y));
    painter.text(
        label.left_center(),
        Align2::LEFT_CENTER,
        "confidence",
        small.clone(),
        r.theme.text_muted(),
    );

    let status = r.live.status.unwrap_or_default();
    painter.text(
        pos2(
            rect.min.x + PAD * z,
            f32::midpoint(square.max.y, rect.max.y),
        ),
        Align2::LEFT_CENTER,
        status,
        small,
        r.theme.text_secondary(),
    );

    // Painted text is not in the accessibility tree: the region says what it shows.
    let name = format!("{} {} · {status}", r.name("beat"), said.join(" · "));
    let w =
        r.ui.interact(rect, r.ui.id().with(("beat", r.id)), Sense::hover());
    crate::ui::accessible(&w, WidgetType::Label, &name);
    w.on_hover_text(WHERE);
    Vec::new()
}
