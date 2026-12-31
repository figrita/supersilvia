// SPDX-License-Identifier: AGPL-3.0-or-later

//! How a port is drawn: a plug, and a hole it goes in.
//!
//! **Color is the family and shape is the amount.** An output is a [`Plug`]: a dot for one value,
//! three beads for a list, an upright bar for a sound, a square for a value at every pixel. An input
//! is a [`Hole`]: the outline of every plug that goes in it at once, so a cable goes where the color
//! matches and the shape fits. Beads are wider than they are tall and a bar is taller than it is
//! wide, so neither goes in where only the other does. An input with a cable shows the plug that is
//! in it. See docs/ui.md, "Ports".

use crate::graph::{PortDef, PortType, Rate};
use crate::ui::theme::Theme;
use eframe::egui::{
    Color32, CornerRadius, Mesh, Painter, Pos2, Rect, Shape, Stroke, Vec2,
    epaint::{PathShape, PathStroke},
    pos2, vec2,
};

/// Half the width of the line around a hole, in world units.
const LINE: f32 = 0.62;
/// How far apart the beads of a list are, from middle to middle.
const BEADS: f32 = 5.2;
/// How far past a port's own edge the ring in the color of its cable reaches.
const RING: f32 = 1.6;
/// How far past it the dashes are of one that a node could carry the cable to.
const DASHES_AT: Vec2 = vec2(3.0, 1.8);
const DASHES: usize = 14;

/// What a port says to a cable in flight.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Offer {
    /// Nothing: no cable is in flight, or it came out of this port.
    #[default]
    None,
    /// It can land here: bigger, brighter and lit from inside.
    Takes,
    /// It cannot, but a node between the two could carry it: a ring of dashes.
    Converts,
    /// It cannot, even through a node: faded into the node.
    Refuses,
}

impl Offer {
    /// The end of the port's name in the accessibility tree.
    pub fn said(self) -> &'static str {
        match self {
            Self::Takes => " (takes the cable)",
            Self::Converts => " (convertible)",
            Self::None | Self::Refuses => "",
        }
    }
}

/// How much bigger a port that takes the cable in flight is drawn.
const TAKES_SCALE: f32 = 1.3;
/// How far toward white its color goes, and how far its hole goes toward that color.
const TAKES_LIFT: f32 = 0.45;
const TAKES_INSIDE: f32 = 0.45;
/// How far into the node a port that refuses it fades.
const REFUSES_FADE: f32 = 0.85;
/// How far one fades that a node could carry it to, so that what takes it as it is stands out.
const CONVERTS_FADE: f32 = 0.45;

/// The hole of an input: which amounts of its family go in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct Hole {
    /// What it is a hole for, which is its color and what a cable pulled out of it carries.
    pub ty: PortType,
    pub one: bool,
    pub list: bool,
    pub sound: bool,
    pub field: bool,
}

impl Hole {
    pub fn of(port: &PortDef) -> Self {
        let takes = |rate| {
            let from = port.ty.with_rate(rate);
            from.rate() == Some(rate) && port.takes(from)
        };
        let event = port.ty.is_event();
        Self {
            // A knob that a sound can move is a number, and a cable pulled out of it is one too.
            ty: if port.ty.is_sound() && !port.sound_only {
                PortType::UniformNumber
            } else {
                port.ty
            },
            one: event || takes(Rate::Uniform),
            list: event || takes(Rate::List),
            sound: takes(Rate::Sound),
            field: takes(Rate::Varying),
        }
    }

    /// Of an input that takes this and nothing else.
    pub fn only(ty: PortType) -> Self {
        Self::of(&PortDef {
            sound_only: ty.is_sound(),
            ..PortDef::new("", ty)
        })
    }
}

/// What a cable carries, as the end of it is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plug {
    pub ty: PortType,
    /// A sound that is several.
    pub several: bool,
}

impl Plug {
    pub fn new(ty: PortType) -> Self {
        Self { ty, several: false }
    }
}

/// How a port is drawn, wherever it stands: an output is a plug, an input a hole, and one with a
/// cable both.
#[derive(Debug, Clone, Copy, Default)]
pub struct DotLook {
    pub hole: Option<Hole>,
    pub plug: Option<Plug>,
    pub offer: Offer,
    /// The pointer is on it or on a cable of its own.
    pub lit: bool,
    /// The color of the cable on it, where cables have colors of their own.
    pub outline: Option<Color32>,
    /// How brightly it throbs for having just fired, from 1 down to 0.
    pub fire: f32,
}

/// Draw a port.
pub fn dot(painter: &Painter, center: Pos2, zoom: f32, look: &DotLook, theme: &Theme) {
    let DotLook {
        hole,
        plug,
        offer,
        lit,
        outline,
        fire,
    } = *look;
    let zoom = match offer {
        Offer::Takes => zoom * TAKES_SCALE,
        _ => zoom,
    };
    // Every color here is solid, since a hole is laid of shapes that overlap.
    let ink = |ty: PortType| {
        let color = theme.port(ty);
        let color = match offer {
            Offer::Takes => color.lerp_to_gamma(Color32::WHITE, TAKES_LIFT),
            Offer::Refuses => return color.lerp_to_gamma(theme.bg_sunken(), REFUSES_FADE),
            Offer::Converts if !lit => color.lerp_to_gamma(theme.bg_sunken(), CONVERTS_FADE),
            // The same brightening the cable between them takes, so a port and its wire light as
            // one thing.
            _ if lit => color.gamma_multiply(1.4),
            _ => color,
        };
        // Over the brightening rather than instead of it: *this just happened* must be seen on
        // the port the pointer is on too.
        color.lerp_to_gamma(Color32::WHITE, fire * crate::ui::FIRE_LIFT)
    };
    let at = At { center, zoom };
    if offer == Offer::Converts
        && let Some(ty) = hole.map(|h| h.ty).or(plug.map(|p| p.ty))
    {
        let half = hole.map_or_else(|| vec2(5.0, 5.0), Hole::half);
        dashes(painter, at, half + DASHES_AT, ink(ty));
    }
    if let Some(color) = outline {
        match (hole, plug) {
            (Some(hole), _) => hole.paint(painter, at, LINE + RING, color),
            (None, Some(plug)) => plug.paint(painter, at, RING, color, None),
            (None, None) => {}
        }
    }
    let ground = if let Some(hole) = hole {
        let color = ink(hole.ty);
        let inside = match offer {
            Offer::Takes => theme
                .port_hole(hole.ty)
                .lerp_to_gamma(theme.port(hole.ty), TAKES_INSIDE),
            Offer::Refuses => theme.bg_sunken(),
            Offer::None | Offer::Converts => theme.port_hole(hole.ty),
        };
        hole.paint(painter, at, LINE, color);
        hole.paint(painter, at, -LINE, inside);
        inside
    } else {
        theme.bg_sunken()
    };
    if let Some(plug) = plug {
        plug.paint(painter, at, 0.0, ink(plug.ty), Some(ground));
    }
}

/// A ring of dashes round a port.
fn dashes(painter: &Painter, at: At, half: Vec2, color: Color32) {
    let step = std::f32::consts::TAU / DASHES as f32;
    let on = |angle: f32| at.point(angle.cos() * half.x, angle.sin() * half.y);
    for i in 0..DASHES {
        let angle = step * i as f32;
        let ends = [on(angle - step * 0.25), on(angle + step * 0.25)];
        painter.line_segment(ends, Stroke::new(1.2 * at.zoom, color));
    }
}

/// Where a port is, and how big.
#[derive(Clone, Copy)]
struct At {
    center: Pos2,
    zoom: f32,
}

impl At {
    fn point(self, x: f32, y: f32) -> Pos2 {
        self.center + vec2(x, y) * self.zoom
    }

    fn circle(self, painter: &Painter, x: f32, r: f32, color: Color32) {
        painter.circle_filled(self.point(x, 0.0), r * self.zoom, color);
    }

    /// A rectangle `x` right of the middle, by its half size.
    fn rect(self, painter: &Painter, x: f32, half: Vec2, corner: f32, color: Color32) {
        let rect = Rect::from_center_size(self.point(x, 0.0), half * 2.0 * self.zoom);
        let corner = CornerRadius::same((corner * self.zoom).round().min(255.0) as u8);
        painter.rect_filled(rect, corner, color);
    }

    /// The three-sided bead of an action, pointing on.
    fn pointer(self, painter: &Painter, x: f32, r: f32, color: Color32) {
        let points = [(r, 0.0), (-0.62 * r, 0.95 * r), (-0.62 * r, -0.95 * r)];
        let points = points.map(|(dx, y)| self.point(x + dx, y));
        painter.add(solid(points.to_vec(), color));
    }

    /// A T drawn in by `g` on every side. From an inner corner, since a filled path is a fan from its
    /// first point.
    fn letter(self, painter: &Painter, g: f32, color: Color32) {
        let (w, top, under, foot, stem) = (6.2 - g, g - 6.0, -1.4 - g, 6.0 - g, 2.5 - g);
        let points = [
            (-stem, under),
            (-w, under),
            (-w, top),
            (w, top),
            (w, under),
            (stem, under),
            (stem, foot),
            (-stem, foot),
        ];
        let points = points.map(|(x, y)| self.point(x, y));
        painter.add(solid(points.to_vec(), color));
    }

    /// The outline of a cube, corner up, and where its six corners are.
    fn cube(self, painter: &Painter, r: f32, color: Color32) -> [Pos2; 6] {
        let points: [Pos2; 6] = std::array::from_fn(|i| {
            let angle = (60.0 * i as f32 - 90.0).to_radians();
            self.point(angle.cos() * r, angle.sin() * r)
        });
        painter.add(solid(points.to_vec(), color));
        points
    }
}

fn solid(points: Vec<Pos2>, fill: Color32) -> Shape {
    Shape::Path(PathShape {
        points,
        closed: true,
        fill,
        stroke: PathStroke::NONE,
    })
}

/// Growing a three-sided bead by one moves its corners by about two.
const POINTER: f32 = 1.8;

impl Hole {
    /// Half its size.
    fn half(self) -> Vec2 {
        if self.ty.is_solid() || self.ty.is_text() || self.ty.is_notes() {
            return vec2(6.6, 6.6);
        }
        let mut half = vec2(3.4, 3.4);
        for (takes, size) in [
            (self.list, vec2(BEADS + 3.2, 3.2)),
            (self.sound, vec2(3.2, 8.4)),
            (self.field, vec2(5.8, 5.8)),
        ] {
            if takes {
                half = half.max(size);
            }
        }
        half
    }

    /// Every shape that goes in it, each `grow` bigger, in one color: grown for its line, and shrunk
    /// for what is inside.
    fn paint(self, painter: &Painter, at: At, grow: f32, color: Color32) {
        if self.ty.is_solid() {
            at.cube(painter, 7.0 + grow * 1.15, color);
        } else if self.ty.is_text() {
            at.letter(painter, 0.33 - grow, color);
        } else if self.ty.is_notes() {
            painter.add(keyed(at.center, (5.6 + grow) * at.zoom, color));
        } else if self.ty.is_event() {
            for x in [-BEADS, 0.0, BEADS] {
                at.pointer(painter, x, 4.7 + grow * POINTER, color);
            }
        } else {
            if self.one {
                at.circle(painter, 0.0, 3.4 + grow, color);
            }
            if self.list {
                for x in [-BEADS, 0.0, BEADS] {
                    at.circle(painter, x, 3.2 + grow, color);
                }
            }
            if self.sound {
                let half = vec2(3.2 + grow, 8.4 + grow);
                at.rect(painter, 0.0, half, half.x, color);
            }
            if self.field {
                let half = Vec2::splat(5.8 + grow);
                at.rect(painter, 0.0, half, (1.6 + grow).max(0.0), color);
            }
        }
    }
}

impl Plug {
    /// `ground` is what it lies on, for the edges of a cube.
    fn paint(self, painter: &Painter, at: At, grow: f32, color: Color32, ground: Option<Color32>) {
        let ty = self.ty;
        let beads: &[f32] = if ty.is_list() {
            &[-BEADS, 0.0, BEADS]
        } else {
            &[0.0]
        };
        if ty.is_solid() {
            let corners = at.cube(painter, 5.0 + grow, color);
            for i in [1, 3, 5] {
                if let Some(ground) = ground {
                    let edge = Stroke::new(0.9 * at.zoom, ground);
                    painter.line_segment([at.center, corners[i]], edge);
                }
            }
        } else if ty.is_text() {
            at.letter(painter, 1.45 - grow, color);
        } else if ty.is_notes() {
            painter.add(keyed(at.center, (4.0 + grow) * at.zoom, color));
        } else if ty.is_event() {
            for x in beads {
                at.pointer(painter, *x, 3.0 + grow * POINTER, color);
            }
        } else if ty.is_sound() {
            let (bars, half): (&[f32], Vec2) = if self.several {
                (&[-1.5, 1.5], vec2(1.0, 7.1))
            } else {
                (&[0.0], vec2(2.1, 7.3))
            };
            for x in bars {
                let half = half + Vec2::splat(grow);
                at.rect(painter, *x, half, half.x, color);
            }
        } else if ty.is_varying() {
            at.rect(painter, 0.0, Vec2::splat(4.3 + grow), 0.9 + grow, color);
        } else {
            let r = if ty.is_list() { 2.1 } else { 2.5 };
            for x in beads {
                at.circle(painter, *x, r + grow, color);
            }
        }
    }
}

/// The key cut into the foot of the disc of notes, as shares of the disc: half its width, and how far
/// under the middle it begins.
const NOTE_KEY: [f32; 2] = [0.36, 0.25];

/// A disc of radius `r` with a key cut into its foot: notes, as the plug of a MIDI cable is.
fn keyed(c: Pos2, r: f32, fill: Color32) -> Shape {
    const STEPS: usize = 32;
    let [half, floor] = NOTE_KEY;
    // Clockwise from the left of the key's mouth to the right of it, then up into the key.
    let from = half.asin();
    let turn = std::f32::consts::TAU - 2.0 * from;
    let arc = (0..=STEPS).map(|i| {
        let angle = from + turn * i as f32 / STEPS as f32;
        c + vec2(-angle.sin(), angle.cos()) * r
    });
    let mut points: Vec<Pos2> = arc.collect();
    points.push(pos2(c.x + half * r, c.y + floor * r));
    points.push(pos2(c.x - half * r, c.y + floor * r));
    // Laid by hand, since egui fills a path from its first point, and no one point of this sees all of
    // it: each half is seen from its own corner of the key.
    let mut mesh = Mesh::default();
    for point in &points {
        mesh.colored_vertex(*point, fill);
    }
    let (right, left, top) = (STEPS + 1, STEPS + 2, STEPS / 2);
    let mut add = |a: usize, b: usize, c: usize| mesh.add_triangle(a as u32, b as u32, c as u32);
    for i in 0..STEPS {
        add(if i < top { left } else { right }, i, i + 1);
    }
    add(left, top, right);
    // A mesh has a hard edge, which a thin line of its own color softens.
    Shape::Vec(vec![
        Shape::mesh(mesh),
        Shape::closed_line(points, Stroke::new(0.75, fill)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes;

    /// What goes in the hole of one input of a fresh node: one, a list, a sound, a field.
    fn hole(slug: &str, key: &str) -> [bool; 4] {
        let mut graph = crate::graph::Graph::new();
        let id = nodes::add_to_graph(&mut graph, slug, emath::Pos2::ZERO).unwrap();
        let hole = Hole::of(graph.get(id).unwrap().input(key).unwrap());
        [hole.one, hole.list, hole.sound, hole.field]
    }

    #[test]
    fn a_hole_is_every_plug_that_goes_in_it() {
        for (slug, key, want) in [
            ("adsr", "attack", [true, false, false, false]),
            ("get", "list", [true, true, false, false]),
            ("filter", "resonance", [true, true, false, false]),
            ("filter", "cutoff", [true, true, true, false]),
            ("filter", "input", [false, false, true, false]),
            ("zoom", "zoom", [true, false, false, true]),
            ("zoom", "input", [true, false, false, true]),
            ("rgba", "r", [true, true, false, true]),
            ("add", "a", [true, true, true, true]),
            ("ramp", "colors", [true, true, false, false]),
            ("counter", "increment", [true, true, false, false]),
        ] {
            assert_eq!(hole(slug, key), want, "{slug}.{key}");
        }
    }

    /// A knob that a sound can move is a number, and an input for sound alone is a sound.
    #[test]
    fn a_knob_is_a_hole_for_a_number_and_a_sound_input_for_a_sound() {
        let ports = nodes::find("filter").unwrap().port_defs().0;
        let of = |key| Hole::of(ports.iter().find(|p| p.key == key).unwrap()).ty;
        assert_eq!(of("cutoff"), PortType::UniformNumber);
        assert_eq!(of("input"), PortType::SoundNumber);
    }
}
