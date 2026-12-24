// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Mask on the real GPU: what is left of a half-transparent picture in each of its shapes, and
//! every pixel's share of it against the shape's outline as it is plainly drawn.

#[path = "common/gpu.rs"]
mod gpu;

use std::f32::consts::{PI, TAU};
use supersilvia::graph::{ControlValue, Graph, NodeId, PortRef};
use supersilvia::nodes;
use supersilvia::render::{OutputMode, Renderer};

const WIDE: usize = 640;
const TALL: usize = 360;
const SHAPES: [&str; 6] = ["line", "band", "circle", "rectangle", "heart", "star"];
/// The picture as it is stored: an orange at half its alpha.
const PICTURE: [f32; 4] = [0.5, 0.25, 0.125, 0.5];

/// A plain picture through a mask with these set, and an Output of what is left of it.
struct Masked {
    graph: Graph,
    mask: NodeId,
    out: NodeId,
}

impl Masked {
    fn new(shape: &str, set: &[(&'static str, f32)]) -> Self {
        let mut graph = Graph::new();
        let mut add = |slug| nodes::add_to_graph(&mut graph, slug, emath::Pos2::ZERO).unwrap();
        let [picture, mask, out] = ["rgba", "mask", "output"].map(&mut add);
        let straight = [("r", 1.0), ("g", 0.5), ("b", 0.25), ("a", 0.5)];
        let on = straight.map(|(key, v)| (picture, key, v));
        for (node, key, value) in on.into_iter().chain(set.iter().map(|s| (mask, s.0, s.1))) {
            let controls = &mut graph.get_mut(node).unwrap().controls;
            assert!(controls.contains_key(key), "no {key}");
            controls.insert(key, ControlValue::Float(value));
        }
        let options = &mut graph.get_mut(mask).unwrap().options;
        options.insert("shape", shape.into());
        for (from, to) in [((picture, "output"), mask), ((mask, "color"), out)] {
            let from = PortRef::new(from.0, from.1);
            graph.connect(from, PortRef::new(to, "input")).unwrap();
        }
        Self { graph, mask, out }
    }

    fn inverted(mut self) -> Self {
        let mask = self.graph.get_mut(self.mask).unwrap();
        mask.options.insert("invert", nodes::ON.into());
        self
    }

    fn drawn(&self) -> Drawn {
        let (shader, _) = gpu::compiled(&self.graph, self.out);
        let values = gpu::resolved(&self.graph, &shader);
        let gpu = gpu::gpu();
        let mut renderer = Renderer::new(gpu.clone()).unwrap();
        let size = (WIDE as u32, TALL as u32);
        let outputs = |send, mode| {
            vec![gpu::job(
                self.out,
                size,
                &shader,
                send,
                mode,
                values.clone(),
            )]
        };
        gpu::link_all(&mut renderer, &outputs);
        renderer.draw(&gpu::tick(0.0, outputs(false, OutputMode::Draw)));
        gpu::drain(&gpu);
        let floats = gpu::floats_of(&gpu, &renderer.texture_of(self.out).unwrap());
        Drawn(floats.as_chunks::<4>().0.to_vec())
    }
}

/// The pixels, bottom row first.
struct Drawn(Vec<[f32; 4]>);

impl Drawn {
    /// The pixel at a place in the frame, which is 2 high with its middle at 0.
    fn at(&self, x: f32, y: f32) -> [f32; 4] {
        let unit = TALL as f32 * 0.5;
        let column = (x * unit + WIDE as f32 * 0.5).floor() as usize;
        self.0[(y * unit + unit).floor() as usize * WIDE + column]
    }

    /// Every pixel's place and how much of the picture it has.
    fn shares(&self) -> impl Iterator<Item = ([f32; 2], f32)> {
        let unit = TALL as f32 * 0.5;
        let place = move |i: usize| {
            let (x, y) = ((i % WIDE) as f32 + 0.5, (i / WIDE) as f32 + 0.5);
            [(x - WIDE as f32 * 0.5) / unit, y / unit - 1.0]
        };
        self.0.iter().enumerate().map(move |(i, pixel)| {
            let share = pixel[3] / PICTURE[3];
            for (is, was) in pixel.iter().zip(PICTURE) {
                assert!(
                    (is - was * share).abs() < 1e-3,
                    "{pixel:?} is no share of it"
                );
            }
            (place(i), share)
        })
    }
}

fn close(is: [f32; 4], want: [f32; 4]) -> bool {
    is.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3)
}

/// The outline of a shape 2 wide and 2 high about the middle, a point after the other.
fn outline(shape: &str, round: f32, [half_x, half_y]: [f32; 2]) -> Vec<[f32; 2]> {
    let arc = |[x, y]: [f32; 2], r: f32, from: f32, to: f32| {
        (0..=400).map(move |i| {
            let angle = from + (to - from) * i as f32 / 400.0;
            [x + r * angle.cos(), y + r * angle.sin()]
        })
    };
    let points: Vec<[f32; 2]> = match shape {
        "circle" => arc([0.0; 2], 1.0, 0.0, TAU).collect(),
        "star" => (0..=10)
            .map(|i| {
                let angle = PI * (0.5 + i as f32 / 5.0);
                let r = if i % 2 == 0 {
                    1.0
                } else {
                    (0.3 * PI).sin().recip() * (0.1 * PI).sin()
                };
                [r * angle.cos(), r * angle.sin()]
            })
            .collect(),
        "heart" => {
            // A square on its corner with half a circle on each of its upper sides.
            let r = 0.125_f32.sqrt();
            let unit = 0.25 + r;
            let right = arc([0.25, 0.75], r, -0.25 * PI, 0.75 * PI);
            let left = arc([-0.25, 0.75], r, 0.25 * PI, 1.25 * PI);
            let all = std::iter::once([0.0; 2]).chain(right).chain(left);
            let all = all.chain(std::iter::once([0.0; 2]));
            all.map(|[x, y]| [x / unit, (y - f32::midpoint(0.75, r)) / unit])
                .collect()
        }
        // The corners are as round as a circle is, so they are laid out at the size it has.
        "rectangle" => {
            let r = round * half_x.min(half_y);
            let (x, y) = (half_x - r, half_y - r);
            let corners = [[x, y], [-x, y], [-x, -y], [x, -y]];
            let quarter = PI * 0.5;
            let turned = corners.into_iter().enumerate();
            let all =
                turned.flat_map(|(i, at)| arc(at, r, i as f32 * quarter, (i + 1) as f32 * quarter));
            return all.chain(std::iter::once([half_x, y])).collect();
        }
        _ => unreachable!("{shape} has no end"),
    };
    points
        .iter()
        .map(|[x, y]| [x * half_x, y * half_y])
        .collect()
}

/// How far a point is from a line through these, less than 0 where they go round it.
fn away(line: &[[f32; 2]], [x, y]: [f32; 2]) -> f32 {
    let (mut near, mut inside) = (f32::MAX, false);
    for pair in line.windows(2) {
        let ([ax, ay], [bx, by]) = (pair[0], pair[1]);
        let (dx, dy, px, py) = (bx - ax, by - ay, x - ax, y - ay);
        let long = dx * dx + dy * dy;
        let along = if long > 0.0 {
            ((px * dx + py * dy) / long).clamp(0.0, 1.0)
        } else {
            0.0
        };
        near = near.min((px - dx * along).hypot(py - dy * along));
        if (ay > y) != (by > y) && px < dx * py / dy {
            inside = !inside;
        }
    }
    if inside { -near } else { near }
}

/// A feather's ramp: an S from a half its width inside the outline to a half outside it.
fn ramp(away: f32, feather: f32) -> f32 {
    let t = (0.5 - away / (feather + 2.0 / 720.0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Inside each shape the picture is what it was, half transparent as it is, and outside it there
/// is nothing at all; inverted, the other way round. Every place is worked out by hand for a shape
/// 1.33 wide and high.
#[test]
fn a_shape_keeps_what_is_inside_it_and_inverted_what_is_not() {
    let places = [
        (
            "line",
            [(0.0, 0.1), (-1.5, 0.9)],
            [(0.0, -0.1), (1.5, -0.9)],
        ),
        (
            "band",
            [(-1.7, 0.6), (1.7, -0.6)],
            [(0.0, 0.73), (0.0, -0.73)],
        ),
        // 0.44 each way is 0.622 out, and 0.5 is 0.707.
        (
            "circle",
            [(0.6, 0.0), (0.44, 0.44)],
            [(0.73, 0.0), (0.5, 0.5)],
        ),
        (
            "rectangle",
            [(0.6, 0.6), (-0.6, 0.0)],
            [(0.73, 0.0), (0.0, -0.73)],
        ),
        // The notch at the top of the heart and the tip at its foot.
        (
            "heart",
            [(0.0, 0.4), (0.3, 0.5)],
            [(0.0, 0.6), (0.3, -0.45)],
        ),
        // A point of the star, the notch between two of them, and the one at its foot.
        (
            "star",
            [(0.0, 0.5), (-0.4, 0.15)],
            [(0.25, 0.4), (0.0, -0.4)],
        ),
    ];
    for (shape, inside, outside) in places {
        let plain = Masked::new(shape, &[]).drawn();
        let inverted = Masked::new(shape, &[]).inverted().drawn();
        for (kept, drawn) in [
            (inside, (&plain, &inverted)),
            (outside, (&inverted, &plain)),
        ] {
            for (x, y) in kept {
                let (has, has_not) = (drawn.0.at(x, y), drawn.1.at(x, y));
                assert!(close(has, PICTURE), "{shape} at {x}, {y}: {has:?}");
                assert!(close(has_not, [0.0; 4]), "{shape} at {x}, {y}: {has_not:?}");
            }
        }
    }
}

/// The feather is as wide all along an outline: every pixel has the share its true distance to the
/// outline gives it, whatever the shape is stretched to, with a feather and with none.
#[test]
fn a_feather_is_as_wide_all_the_way_round() {
    let sizes = [
        ([0.665, 0.665], 0.0),
        ([1.1, 0.4], 0.0),
        ([1.1, 0.4], 0.3),
        ([0.3, 0.9], 0.1),
    ];
    for (i, shape) in SHAPES.into_iter().skip(2).enumerate() {
        for (half, feather) in sizes {
            let round = [0.0, 0.5, 1.0][i % 3];
            let set = [
                ("width", half[0] * 2.0),
                ("height", half[1] * 2.0),
                ("feather", feather),
                ("round", round),
            ];
            let drawn = Masked::new(shape, &set).drawn();
            let line = outline(shape, round, half);
            // With none the ramp is one pixel of a 720-high frame, and the oval's steps are near.
            let slack = if feather == 0.0 { 0.1 } else { 0.01 };
            let mut between = 0;
            // Every seventh is every column in turn, and a seventh of the wait.
            for (at, share) in drawn.shares().step_by(7) {
                let want = ramp(away(&line, at), feather);
                assert!(
                    (share - want).abs() < slack,
                    "{shape} {half:?} at {at:?} has {share}, and {want} is its share"
                );
                between += usize::from(share > 0.01 && share < 0.99);
            }
            // With no feather an edge still has pixels between, so it is no staircase.
            assert!(between > 14, "{shape} {half:?}: {between} between");
        }
    }
}

/// A turn is clockwise about the shape's own place, as it is on a Star, and a Line's and a Band's
/// feathers lie along them.
#[test]
fn a_line_and_a_band_turn_about_their_place() {
    let set = [("rotation", 0.25), ("centerX", 0.5), ("feather", 0.4)];
    let line = Masked::new("line", &set).drawn();
    // What was above it is to its right.
    for (at, share) in line.shares() {
        let want = ramp(0.5 - at[0], 0.4);
        assert!(
            (share - want).abs() < 0.01,
            "a line at {at:?}: {share}, not {want}"
        );
    }
    let band = Masked::new("band", &[&set[..], &[("height", 0.8)]].concat()).drawn();
    for (at, share) in band.shares() {
        let want = ramp((at[0] - 0.5).abs() - 0.4, 0.4);
        assert!(
            (share - want).abs() < 0.01,
            "a band at {at:?}: {share}, not {want}"
        );
    }
}

/// Closed to nothing, a shape leaves nothing, and inverted all of the picture: no line down the
/// middle of the frame. On the way there it only ever fades.
#[test]
fn a_shape_closed_to_nothing_leaves_nothing() {
    for shape in &SHAPES[1..] {
        let closed = |by: f32| Masked::new(shape, &[("height", by)]);
        let most = |drawn: &Drawn| drawn.shares().map(|s| s.1).fold(0.0, f32::max);
        assert!(most(&closed(0.0).drawn()) < 0.01, "{shape}");
        let (thin, thinner) = (most(&closed(0.05).drawn()), most(&closed(0.02).drawn()));
        assert!(
            thin > thinner && thinner > 0.01,
            "{shape}: {thin}, {thinner}"
        );
        let around = closed(0.0).inverted().drawn();
        assert!(around.shares().all(|(_, share)| share > 0.99), "{shape}");
    }
}

/// Put on with nothing touched, a third of the frame's height either way of the middle is left.
#[test]
fn a_new_mask_is_a_circle_in_the_middle() {
    let drawn = Masked::new("circle", &[]);
    let mask = drawn.graph.get(drawn.mask).unwrap();
    assert_eq!(mask.options["shape"].as_str(), "circle");
    for (at, share) in drawn.drawn().shares() {
        let want = ramp(at[0].hypot(at[1]) - 0.665, 0.06);
        assert!((share - want).abs() < 0.01, "{at:?}: {share}, not {want}");
    }
}

/// The lines the node says its shapes have, which a timeline's picture draws its handles by, are
/// where a half of the picture is left.
#[test]
fn the_lines_it_tells_are_where_a_half_is_left() {
    let set = [
        ("width", 1.6),
        ("height", 1.1),
        ("round", 0.4),
        ("feather", 0.5),
    ];
    for shape in SHAPES {
        let masked = Masked::new(shape, &set);
        let node = masked.graph.get(masked.mask).unwrap();
        let read = |key: &'static str| match node.controls[key] {
            ControlValue::Float(v) => v,
            ControlValue::Color(_) => panic!("{key} is a number"),
        };
        let drawn = masked.drawn();
        let lines = (node.def.outline.unwrap().lines)(node, &read);
        let mut seen = 0;
        for [ax, ay] in lines.concat() {
            // A line goes on past the picture, so it is looked for where it crosses the middle.
            let [x, y] = if ax.abs() > 1.7 { [0.0, ay] } else { [ax, ay] };
            let share = drawn.at(x, y)[3] / PICTURE[3];
            assert!(
                (share - 0.5).abs() < 0.03,
                "{shape} has {share} at {x}, {y}"
            );
            seen += 1;
        }
        assert!(seen >= 2, "{shape}");
    }
}
