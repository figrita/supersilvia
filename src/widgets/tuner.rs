// SPDX-License-Identifier: AGPL-3.0-or-later

//! A Tuner's face: the note, how many cents the pitch is off it on a scale with a needle, and the pitch
//! itself.
//!
//! **Everything has its place whatever is heard**, and the last note stays there dimly once it is over. In tune
//! is said three ways: the needle is in the box in the middle, the box is filled, and the words say so.

use super::{RegionDef, RegionEvent, RegionUi};
use crate::graph::PortType;
use crate::nodes::gear::Reading;
use crate::timeline::notes::called;
use crate::ui::{surface, theme};
use eframe::egui::{
    Align2, CornerRadius, FontId, Rect, Sense, Stroke, StrokeKind, WidgetType, pos2, vec2,
};

pub const TUNER: RegionDef = RegionDef {
    size: |_, _| TOP + WORDS + SCALE + FOOT,
    show,
    width: Some(240.0),
    ..RegionDef::EMPTY
};

const SIDE: f32 = 10.0;
const TOP: f32 = 6.0;
/// The note and what is beside it, and the scale under them with its numbers.
const WORDS: f32 = 52.0;
const SCALE: f32 = 46.0;
const FOOT: f32 = 8.0;

/// How big the note is written, and its octave.
const NOTE: f32 = 40.0;
const OCTAVE: f32 = 18.0;

/// This many cents off is in tune, which is less than an ear makes out.
const IN_TUNE: f32 = 3.0;
/// How far the scale goes either way.
const ENDS: f32 = 50.0;

fn show(r: &mut RegionUi<'_>) -> Vec<RegionEvent> {
    let z = r.zoom;
    let well = Rect::from_min_max(
        r.rect.min + vec2(SIDE, TOP) * z,
        r.rect.max - vec2(SIDE, FOOT) * z,
    );
    let painter = r.ui.painter();
    let radius = CornerRadius::same(theme::RADIUS_SM);
    surface::recessed(painter, well, radius, r.theme.well(), r.theme.edge());

    let heard = match r.live.gear {
        Some(&Reading::Note {
            key,
            cents,
            hertz,
            sounds,
        }) => Some((called(key.clamp(0, 127) as u8), cents, hertz, sounds)),
        _ => None,
    };
    let sounds = heard.as_ref().is_some_and(|heard| heard.3);
    let is_in = heard.as_ref().is_some_and(|heard| heard.1.abs() <= IN_TUNE);
    let lit = r.theme.port(PortType::SoundNumber);
    let (bright, plain) = if sounds {
        (r.theme.text_primary(), r.theme.text_secondary())
    } else {
        (r.theme.text_disabled(), r.theme.text_disabled())
    };
    let font = |size: f32| FontId::proportional(theme::font_size(size, z));

    // The letter stands in the middle, whatever comes after it.
    let middle = pos2(well.center().x, well.min.y + WORDS * 0.52 * z);
    let inset = 10.0 * z;
    let base = theme::FONT_BASE;
    let said = if let Some((name, cents, hertz, _)) = &heard {
        let (note, octave) = name.split_at(name.find(['-', '0']).unwrap_or(name.len() - 1));
        let letter = &note[..1];
        let at = painter.text(middle, Align2::CENTER_CENTER, letter, font(NOTE), bright);
        let after = at.right_center() + vec2(2.0 * z, 0.0);
        if note.len() > 1 {
            let up = after - vec2(0.0, 9.0 * z);
            painter.text(up, Align2::LEFT_CENTER, &note[1..], font(OCTAVE), bright);
        }
        let down = after + vec2(0.0, 11.0 * z);
        painter.text(down, Align2::LEFT_CENTER, octave, font(OCTAVE), plain);
        let words = if is_in {
            "in tune".to_owned()
        } else {
            // 0 has no sign, and nor is there a -0.
            format!("{:+.0} cents", cents.round() + 0.0)
        };
        let left = pos2(well.min.x + inset, middle.y);
        let ink = if is_in && sounds { lit } else { plain };
        painter.text(left, Align2::LEFT_CENTER, &words, font(base), ink);
        let pitch = format!("{hertz:.1} Hz");
        let right = pos2(well.max.x - inset, middle.y);
        painter.text(right, Align2::RIGHT_CENTER, &pitch, font(base), plain);
        format!("{name} {words} {pitch}")
    } else {
        let ink = r.theme.text_disabled();
        painter.text(middle, Align2::CENTER_CENTER, "–", font(NOTE), ink);
        "no note".to_owned()
    };

    let scale = Rect::from_min_max(
        pos2(well.min.x + 2.0 * inset, well.min.y + WORDS * z),
        pos2(well.max.x - 2.0 * inset, well.max.y - 17.0 * z),
    );
    let x = |cents: f32| scale.center().x + cents.clamp(-ENDS, ENDS) / ENDS * scale.width() / 2.0;
    let zone = Rect::from_x_y_ranges(x(-IN_TUNE)..=x(IN_TUNE), scale.y_range());
    let round = CornerRadius::same((2.0 * z).clamp(1.0, 6.0) as u8);
    if sounds && is_in {
        painter.rect_filled(zone, round, lit.gamma_multiply(0.45));
    }
    let edge = Stroke::new(z.max(1.0), r.theme.border_strong());
    painter.rect_stroke(zone, round, edge, StrokeKind::Outside);
    for cents in (-50i32..=50).step_by(10) {
        let is_named = cents % 50 == 0 || cents.abs() == 20;
        let at = x(cents as f32);
        if cents != 0 {
            let tall = scale.height() * if is_named { 0.6 } else { 0.35 };
            let ink = if is_named {
                r.theme.border_strong()
            } else {
                r.theme.border_normal()
            };
            let tick = scale.max.y - tall..=scale.max.y;
            painter.vline(at, tick, Stroke::new(z.max(1.0), ink));
        }
        if is_named {
            let words = if cents == 0 {
                "0".to_owned()
            } else {
                format!("{cents:+}")
            };
            let under = pos2(at, scale.max.y + 3.0 * z);
            r.caption(under, Align2::CENTER_TOP, &words, r.theme.text_muted());
        }
    }
    if let Some((_, cents, ..)) = heard {
        let ink = if sounds {
            bright
        } else {
            r.theme.border_strong()
        };
        painter.vline(x(cents), scale.y_range(), Stroke::new(2.5 * z, ink));
    }

    // Painted text is not in the accessibility tree: the region says what it shows.
    let name = format!("{} {said}", r.name("note"));
    let w =
        r.ui.interact(well, r.ui.id().with(("tuner", r.id)), Sense::hover());
    crate::ui::accessible(&w, WidgetType::Label, &name);
    Vec::new()
}
