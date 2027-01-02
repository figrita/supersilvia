// SPDX-License-Identifier: AGPL-3.0-or-later

//! A Graphic EQ's face: ten faders and one for all of it, the line that the sound goes through, and how loud
//! each band is behind its fader.
//!
//! **The line is not drawn from fader to fader.** It is what the filters do at every pitch ([`Bells`]), so it is also
//! right between two of them. The bands stand an octave apart and so does everything on the line, which is
//! how a fader comes to be on it.
//!
//! A hand draws across them ([`super::faders`]).

use super::faders::Faders;
use super::synth;
use super::{RegionDef, RegionEvent, RegionUi};
use crate::graph::{PortRef, PortType};
use crate::nodes::sound::graphiceq::{self as eq, ALL, BANDS, Bells, CENTERS, KEYS, MOST};
use crate::ui::{surface, theme};
use eframe::egui::epaint::{Mesh, Vertex, WHITE_UV};
use eframe::egui::{
    Align2, Color32, CornerRadius, Pos2, Rect, Shape, Stroke, StrokeKind, pos2, vec2,
};

pub const GRAPHIC_EQ: RegionDef = RegionDef {
    size: |_, _| TOP + synth::BAR + SPACE + HIGH + FOOT + SIDE,
    show,
    claims_pointer: true,
    width: Some(2.0 * SIDE + WIDE),
    takes: None,
};

const SIDE: f32 = 10.0;
const TOP: f32 = 6.0;
const SPACE: f32 = 8.0;

/// A band's lane, the scale before the first of them, and the gap before the fader for all of it.
const LANE: f32 = 36.0;
const SCALE: f32 = 22.0;
const APART: f32 = 10.0;
const WIDE: f32 = SCALE + LANE * (BANDS + 1) as f32 + APART;

/// The faders' height, and the two lines of words under them.
const HIGH: f32 = 176.0;
const LINE: f32 = 14.0;
const FOOT: f32 = 4.0 + 2.0 * LINE;
/// What is left over the top and under the foot of a fader's way, so that its cap is inside at either end.
const MARGIN: f32 = 10.0;

const CAP: [f32; 2] = [24.0, 10.0];
/// How near 0 a fader goes there by itself, in dB.
const CATCHES: f32 = 0.35;

const NAMES: [&str; BANDS + 1] = [
    "31", "63", "125", "250", "500", "1k", "2k", "4k", "8k", "16k", "Out",
];

/// Where everything is, on screen.
struct Lay {
    bands: Rect,
    all: Rect,
    zoom: f32,
}

impl Lay {
    fn lane(&self, place: usize) -> Rect {
        if place == ALL {
            return self.all;
        }
        let wide = self.bands.width() / BANDS as f32;
        let left = self.bands.min.x + place as f32 * wide;
        Rect::from_x_y_ranges(left..=left + wide, self.bands.y_range())
    }

    fn y(&self, db: f32) -> f32 {
        let way = self.bands.height() / 2.0 - MARGIN * self.zoom;
        self.bands.center().y - (db / MOST).clamp(-1.0, 1.0) * way
    }

    fn db(&self, y: f32) -> f32 {
        let way = self.bands.height() / 2.0 - MARGIN * self.zoom;
        (self.bands.center().y - y) / way * MOST
    }

    fn cap(&self, place: usize, db: f32) -> Rect {
        let middle = pos2(self.lane(place).center().x, self.y(db));
        Rect::from_center_size(middle, vec2(CAP[0], CAP[1]) * self.zoom)
    }
}

fn show(r: &mut RegionUi<'_>) -> Vec<RegionEvent> {
    let z = r.zoom;
    let from = r.rect.min + vec2(SIDE, TOP) * z;
    let at = |x: f32, y: f32, wide: f32, high: f32| {
        Rect::from_min_size(from + vec2(x, y) * z, vec2(wide, high) * z)
    };
    let faders: [f32; BANDS + 1] = KEYS.map(|key| r.number_now(key));
    let ten: [f32; BANDS] = std::array::from_fn(|i| faders[i]);
    let now = eq::shape_of(&ten).map_or("", |place| eq::PRESETS[place].0);
    let mut out = Vec::new();
    let bar = at(0.0, 0.0, WIDE, synth::BAR);
    let mut picked = synth::bar(r, bar, eq::PRESETS, now);
    let top = synth::BAR + SPACE;
    if synth::is_browsing(r) {
        let list = at(0.0, top, WIDE, HIGH + FOOT);
        picked = synth::presets(r, list, 2, eq::PRESETS, now).or(picked);
    } else {
        let lay = Lay {
            bands: at(SCALE, top, LANE * BANDS as f32, HIGH),
            all: at(SCALE + LANE * BANDS as f32 + APART, top, LANE, HIGH),
            zoom: z,
        };
        let all = Faders {
            row: "",
            keys: &KEYS,
            lanes: &std::array::from_fn::<_, { BANDS + 1 }, _>(|place| lay.lane(place)),
            caps: &std::array::from_fn::<_, { BANDS + 1 }, _>(|place| {
                lay.cap(place, faders[place])
            }),
            drawn: BANDS,
            now: &faders,
            at: &|y| lay.db(y),
            range: -MOST..=MOST,
            settles: settled,
        };
        let (events, hot) = all.hand(r);
        out.extend(events);
        draw(r, &lay, &faders, hot);
    }
    if let Some(place) = picked {
        out.push(RegionEvent::Settings(eq::settings(place)));
    }
    out
}

/// A tenth of a dB, and 0 where it is nearly there.
fn settled(db: f32) -> f32 {
    if db.abs() < CATCHES {
        0.0
    } else {
        (db * 10.0).round() / 10.0
    }
}

fn draw(r: &RegionUi<'_>, lay: &Lay, faders: &[f32; BANDS + 1], hot: Option<usize>) {
    let z = r.zoom;
    let painter = r.ui.painter();
    let radius = CornerRadius::same(theme::RADIUS_SM);
    for well in [lay.bands, lay.all] {
        surface::recessed(painter, well, radius, r.theme.well(), r.theme.edge());
    }
    let sound = r.theme.port(PortType::SoundNumber);
    for place in 0..=ALL {
        let lane = lay.lane(place);
        if hot == Some(place) {
            let ground = r.theme.bg_hover().gamma_multiply(0.45);
            painter.rect_filled(lane.shrink(z), 0.0, ground);
        }
        // How loud it is now, from 60 dB under full at the foot.
        let loud = synth::level(r, place);
        let high = (lane.height() - 4.0 * z) * loud;
        let foot = lane.max.y - 2.0 * z;
        let bar = Rect::from_x_y_ranges(
            lane.center().x - 8.0 * z..=lane.center().x + 8.0 * z,
            foot - high..=foot,
        );
        painter.rect_filled(bar, 0.0, sound.gamma_multiply(0.3));
    }
    let thin = |ink: Color32| Stroke::new(z.max(1.0), ink);
    for db in [-MOST, -MOST / 2.0, 0.0, MOST / 2.0, MOST] {
        let y = lay.y(db);
        let ink = if db == 0.0 {
            r.theme.border_strong()
        } else {
            r.theme.border_subtle()
        };
        for well in [lay.bands, lay.all] {
            painter.hline(well.shrink(z).x_range(), y, thin(ink));
        }
        let words = if db == 0.0 {
            "0".to_owned()
        } else {
            format!("{db:+.0}")
        };
        let at = pos2(lay.bands.min.x - 4.0 * z, y);
        r.caption(at, Align2::RIGHT_CENTER, &words, r.theme.text_muted());
    }

    curve(r, lay, faders);

    let port = r.theme.port(PortType::UniformNumber);
    for (place, key) in KEYS.into_iter().enumerate() {
        let db = faders[place];
        let lane = lay.lane(place);
        let is_cabled = r.source(key).is_some();
        let cap = lay.cap(place, db);
        let round = CornerRadius::same((2.0 * z).clamp(1.0, 6.0) as u8);
        if is_cabled {
            // A cable has it: hollow, in the cable's color.
            painter.rect(
                cap,
                round,
                r.theme.well(),
                Stroke::new(1.5 * z, port),
                StrokeKind::Inside,
            );
        } else {
            let fill = if hot == Some(place) {
                r.theme.bg_active()
            } else {
                r.theme.bg_interactive()
            };
            surface::raised(painter, cap, round, fill, r.theme.edge());
        }
        let ink = if is_cabled {
            port
        } else {
            r.theme.text_primary()
        };
        let line = cap.shrink2(vec2(4.0 * z, 0.0));
        painter.hline(line.x_range(), cap.center().y, Stroke::new(1.5 * z, ink));
        if r.learning == Some(key) {
            let ring = Stroke::new(1.5 * z, r.theme.recording());
            painter.rect_stroke(cap.expand(2.0 * z), round, ring, StrokeKind::Outside);
        }

        let under = lane.max.y + 4.0 * z;
        let is_hot = hot == Some(place);
        let name = if is_hot {
            r.theme.text_primary()
        } else {
            r.theme.text_secondary()
        };
        let at = pos2(lane.center().x, under);
        r.caption(at, Align2::CENTER_TOP, NAMES[place], name);
        let (words, ink) = if db.abs() < 0.05 {
            ("0".to_owned(), r.theme.text_muted())
        } else {
            (format!("{db:+.1}"), r.theme.text_primary())
        };
        let at = at + vec2(0.0, LINE * z);
        r.caption(at, Align2::CENTER_TOP, &words, ink);
        let port = PortRef::new(r.id, key);
        if let Some(trigger) = r.bindings.trigger_of(port) {
            crate::ui::midi_mark(
                r.ui,
                crate::ui::MarkAt::Corner(cap),
                z,
                r.theme,
                &format!("{}{} {key}", r.node.def.slug, r.id),
                &trigger.label(),
                crate::ui::node_widget::UNBIND_ON_NODE,
            );
        }
    }
}

/// What the sound goes through, over every pitch from the left of the first lane to the right of the last, and what is
/// between that and nothing.
fn curve(r: &RegionUi<'_>, lay: &Lay, faders: &[f32; BANDS + 1]) {
    const EACH: usize = 12;
    let z = r.zoom;
    let many = BANDS * EACH;
    let bells = Bells::new(std::array::from_fn(|i| f64::from(faders[i])));
    let pitches = (0..=many).map(|i| {
        let octaves = i as f64 / EACH as f64 - 0.5;
        CENTERS[0] * octaves.exp2()
    });
    let inner = lay.bands.shrink(z);
    let points: Vec<Pos2> = bells
        .curve(pitches)
        .into_iter()
        .enumerate()
        .map(|(i, db)| {
            let x = inner.min.x + inner.width() * i as f32 / many as f32;
            pos2(x, lay.y(db as f32))
        })
        .collect();
    let ink = r.theme.accent();
    let (flat, faint) = (lay.y(0.0), ink.gamma_multiply(0.16));
    let mut mesh = Mesh::default();
    for (i, point) in points.iter().enumerate() {
        for pos in [*point, pos2(point.x, flat)] {
            mesh.vertices.push(Vertex {
                pos,
                uv: WHITE_UV,
                color: faint,
            });
        }
        if i > 0 {
            let at = i as u32 * 2;
            mesh.add_triangle(at - 2, at - 1, at);
            mesh.add_triangle(at - 1, at, at + 1);
        }
    }
    let painter = r.ui.painter();
    painter.add(Shape::mesh(mesh));
    painter.add(Shape::line(points, Stroke::new(1.75 * z, ink)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fader_settles_at_nought() {
        assert_eq!(settled(0.3), 0.0);
        assert_eq!(settled(-0.3), 0.0);
        assert_eq!(settled(3.27), 3.3);
    }
}
