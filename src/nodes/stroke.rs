// SPDX-License-Identifier: AGPL-3.0-or-later

//! Moving points as the pictures a Fluid wants: where they went since last tick, and how fast.
//!
//! Plume's finger, one per point: a drag lays a soft line along the path since last frame,
//! each point of it adding the finger's velocity, and a press lays one splat with a radial
//! burst. Here the path is one **capsule** per point, the segment from where the point was last
//! tick to where it is now, its edge Plume's Gaussian of the brush's **Radius**: **Shape** is
//! the brightest of them, and **Push X** and **Push Y** each one's velocity times its
//! capsule, times [`STIR`] — Plume's rate, at which a brush passing over the fluid carries it
//! along — summed, with the **Burst** added on the tick **Down** goes up: an outward kick of
//! `Burst` units a second at the brush's edge, spread over that one tick's length, which a
//! Fluid adds whole at any tick rate ([`crate::nodes::fluid::PUSH`]). A tick of no length —
//! paused, a seek — can carry no kick, so it waits for the first tick that has one, and the
//! points of a press let go before then are drawn on that tick, where they were pressed.
//! **Travel** is how far the points have gone between them, for walking a palette as Plume's
//! hue walks.
//!
//! **X and Y take lists**, of at most [`MOST`] points, stretched over each other where their
//! lengths differ: one point from Mouse Input, three from three oscillator pairs, a ring
//! from Circle Points. The CPU half holds where each point was, so a point new this tick, or
//! every point on the tick Down goes up, starts where it is rather than streaking in from
//! wherever it last was. It publishes this tick's segments as a list under its own key, which
//! the shader reads ([`crate::compile::CompileContext::own_list_quads`]): eight numbers a
//! point — where it was, where it is, its velocity and its kick — read as two `vec4f`s, since
//! a number at a time is seven dynamic reads a point in a loop every pixel runs.

use crate::graph::NodeId;
use crate::graph::PortType::{ListNumber, UniformNumber, VaryingNumber};
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, InputDef, NodeDef, OutputDef, OutputKind, TickContext,
};

/// The most points a Stroke draws.
pub const MOST: usize = 64;

/// What a point's velocity is multiplied by in the push, a second: Plume's splat, which adds
/// thirty-eight times the finger's motion since last frame.
pub const STIR: f32 = 38.0;

/// The fastest a point is taken to move, in units a second: Plume's clamp, in worldspace.
const FASTEST: f64 = 16.0;

/// The key the segments are published under, read by the node's own WGSL.
pub const SEGMENTS: &str = "segments";

/// Numbers a point takes in [`SEGMENTS`].
pub const STRIDE: usize = 8;

/// The loop over the segments every output's body runs: for each point `a` to `b`, `d` from
/// the nearest point of the segment and `g` its Gaussian, `v` its velocity and `kick` its burst.
fn each_segment(node: NodeId, ctx: &mut crate::compile::CompileContext, body: &str) -> String {
    let stem = ctx.own_list_quads(node, SEGMENTS);
    let radius = ctx.input(node, "radius", "uv");
    format!(
        "    let r = max({radius}, 1e-4);
    let n = i32({stem}_len()) / {STRIDE};
    for (var i = 0; i < n; i++) {{
        let ends = {stem}_quad(2 * i);
        let more = {stem}_quad(2 * i + 1);
        let a = ends.xy;
        let b = ends.zw;
        let v = more.xy;
        let kick = more.z;
        let ab = b - a;
        let along = clamp(dot(uv - a, ab) / max(dot(ab, ab), 1e-12), 0.0, 1.0);
        let d = uv - a - ab * along;
        let g = exp(-dot(d, d) / (r * r));
        let p = uv - b;
        let around = exp(-dot(p, p) / (r * r));
{body}
    }}"
    )
}

/// A push's body along one axis, `x` or `y`.
fn push(node: NodeId, ctx: &mut crate::compile::CompileContext, axis: &str) -> String {
    let each = each_segment(
        node,
        ctx,
        &format!("        push += g * v.{axis} * {STIR:.1} + kick * p.{axis} / r * around;"),
    );
    format!("    var push = 0.0;\n{each}\n    return push;")
}

pub static DEF: NodeDef = NodeDef {
    slug: "stroke",
    category: Category::Control,
    icon: "🖌",
    label: "Stroke",
    tooltip: "Turns moving points into the pictures a Fluid wants. Shape is a soft line along \
              each point's path since last tick; Push X and Push Y are that line times the \
              point's velocity, with a burst outward on the tick Down goes up. X and Y take a \
              list, so one Stroke can be many brushes. Travel is how far the points have gone, \
              to walk a palette.",
    inputs: &[
        InputDef {
            key: "x",
            label: "X",
            ty: ListNumber,
            control: Control::num(0.0, -2.0, 2.0, 0.01, ""),
        },
        InputDef {
            key: "y",
            label: "Y",
            ty: ListNumber,
            control: Control::num(0.0, -1.0, 1.0, 0.01, ""),
        },
        InputDef {
            key: "down",
            label: "Down",
            ty: UniformNumber,
            control: Control::num(1.0, 0.0, 1.0, 1.0, ""),
        },
        InputDef {
            key: "radius",
            label: "Radius",
            ty: UniformNumber,
            control: Control::num(0.125, 0.01, 1.0, 0.005, ""),
        },
        InputDef {
            key: "burst",
            label: "Burst",
            ty: UniformNumber,
            control: Control::num(2.0, 0.0, 20.0, 0.1, "u/s"),
        },
    ],
    outputs: &[
        OutputDef {
            key: "shape",
            label: "Shape",
            ty: VaryingNumber,
            kind: OutputKind::Shader,
            wgsl: |node, ctx, _func| {
                let each = each_segment(node, ctx, "        shape = max(shape, g);");
                format!("    var shape = 0.0;\n{each}\n    return shape;")
            },
            range: Some("[0, 1]"),
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "pushx",
            label: "Push X",
            ty: VaryingNumber,
            kind: OutputKind::Shader,
            wgsl: |node, ctx, _func| push(node, ctx, "x"),
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "pushy",
            label: "Push Y",
            ty: VaryingNumber,
            kind: OutputKind::Shader,
            wgsl: |node, ctx, _func| push(node, ctx, "y"),
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "travel",
            label: "Travel",
            ty: UniformNumber,
            kind: OutputKind::Uniform,
            ..OutputDef::EMPTY
        },
    ],
    cpu: Some(CpuDef {
        create: || Box::new(Stroke::default()),
        integrates: true,
        live: false,
    }),
    ..NodeDef::EMPTY
};

/// The stroke's CPU half: where each point was, and how far they have gone.
#[derive(Default)]
pub struct Stroke {
    last: Vec<[f64; 2]>,
    /// Whether Down was up last tick; `None` before the first, which is no press.
    was_down: Option<bool>,
    travel: f64,
    /// Where the points of a press were, while its Burst waits for a tick of some length.
    pressed: Option<Vec<[f64; 2]>>,
}

impl Stroke {
    /// This tick's segments, eight numbers a point, for points at `at`, given whether Down is
    /// up, the Burst and the tick's `dt`; and where the points are kept for the next.
    pub fn segments(&mut self, at: &[[f64; 2]], down: bool, burst: f64, dt: f64) -> Vec<f64> {
        let rising = down && self.was_down == Some(false);
        if rising && !at.is_empty() {
            self.pressed = Some(at.to_vec());
        }
        let kicked = self.pressed.take_if(|_| dt > 0.0);
        let kick = if kicked.is_some() { burst / dt } else { 0.0 };
        // The points held down, or those of a press let go before its Burst had a tick.
        let let_go = kicked.filter(|_| !down || at.is_empty());
        let drawn = match &let_go {
            Some(pressed) => pressed.as_slice(),
            None if down => at,
            None => &[],
        };
        let mut out = Vec::with_capacity(drawn.len() * STRIDE);
        for (i, here) in drawn.iter().enumerate() {
            let was = if rising || let_go.is_some() {
                *here
            } else {
                self.last.get(i).copied().unwrap_or(*here)
            };
            let moved = [here[0] - was[0], here[1] - was[1]];
            self.travel += moved[0].hypot(moved[1]);
            let mut v = if dt > 0.0 {
                [moved[0] / dt, moved[1] / dt]
            } else {
                [0.0; 2]
            };
            let speed = v[0].hypot(v[1]);
            if speed > FASTEST {
                v = [v[0] * FASTEST / speed, v[1] * FASTEST / speed];
            }
            out.extend([was[0], was[1], here[0], here[1], v[0], v[1], kick, 0.0]);
        }
        self.last = at.to_vec();
        self.was_down = Some(down);
        out
    }
}

impl CpuNode for Stroke {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let xs = ctx.list(id, "x").into_owned();
        let ys = ctx.list(id, "y").into_owned();
        let n = if xs.is_empty() || ys.is_empty() {
            0
        } else {
            xs.len().max(ys.len()).min(MOST)
        };
        let at: Vec<[f64; 2]> = (0..n)
            .map(|i| {
                [
                    xs[crate::nodes::list::stretch(xs.len(), i, n)],
                    ys[crate::nodes::list::stretch(ys.len(), i, n)],
                ]
            })
            .collect();
        let down = ctx.input(id, "down") > 0.0;
        let burst = ctx.input(id, "burst").max(0.0);
        let segments = self.segments(&at, down, burst, f64::from(ctx.dt));
        ctx.publish_list(id, SEGMENTS, segments);
        ctx.publish(id, "travel", self.travel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A point's segment runs from where it was to where it is, its velocity is that over the
    /// tick, and Travel adds the distance.
    #[test]
    fn a_segment_joins_last_tick_to_this_one() {
        let mut stroke = Stroke::default();
        assert_eq!(
            stroke.segments(&[[0.0, 0.0]], true, 2.0, 0.01).len(),
            STRIDE
        );
        let s = stroke.segments(&[[0.03, 0.04]], true, 2.0, 0.01);
        assert_eq!(&s[..4], &[0.0, 0.0, 0.03, 0.04]);
        assert!((s[4] - 3.0).abs() < 1e-9 && (s[5] - 4.0).abs() < 1e-9);
        assert_eq!(s[6], 0.0, "no kick but on the press");
        assert!((stroke.travel - 0.05).abs() < 1e-12);
    }

    /// On the tick Down goes up every point starts where it is, with the burst as a kick held
    /// for the tick; up, nothing is drawn, and the first tick is no press.
    #[test]
    fn down_going_up_bursts_from_where_the_point_is() {
        let mut stroke = Stroke::default();
        assert!(stroke.segments(&[[0.5, 0.5]], false, 2.0, 0.01).is_empty());
        let s = stroke.segments(&[[0.9, 0.1]], true, 2.0, 0.01);
        assert_eq!(
            &s[..4],
            &[0.9, 0.1, 0.9, 0.1],
            "no streak from where it was"
        );
        assert!((s[6] - 200.0).abs() < 1e-9, "the burst over the tick");
        let held = stroke.segments(&[[0.9, 0.1]], true, 2.0, 0.01);
        assert_eq!(held[6], 0.0);
        let mut fresh = Stroke::default();
        assert_eq!(fresh.segments(&[[0.0, 0.0]], true, 2.0, 0.01)[6], 0.0);
    }

    /// A press on a tick of no length keeps its Burst for the first tick that has one: held, the
    /// points kick from where they are; let go, they are drawn there once more.
    #[test]
    fn a_burst_waits_for_a_tick_of_some_length() {
        for held in [true, false] {
            let mut stroke = Stroke::default();
            stroke.segments(&[[0.5, 0.5]], false, 2.0, 0.01);
            let pressed = stroke.segments(&[[0.5, 0.5]], true, 2.0, 0.0);
            assert_eq!(pressed[6], 0.0, "no time to kick in");
            let s = stroke.segments(&[[0.5, 0.5]], held, 2.0, 0.01);
            assert_eq!(&s[..4], &[0.5, 0.5, 0.5, 0.5]);
            assert!((s[6] - 200.0).abs() < 1e-9, "the burst, late: {s:?}");
            let after = stroke.segments(&[[0.5, 0.5]], held, 2.0, 0.01);
            assert_eq!(after.len(), if held { STRIDE } else { 0 });
            assert!(after.iter().skip(6).all(|k| *k == 0.0), "once");
        }
    }

    /// A point is held to Plume's fastest.
    #[test]
    fn a_jump_is_held_to_the_fastest() {
        let mut stroke = Stroke::default();
        stroke.segments(&[[0.0, 0.0]], true, 0.0, 0.01);
        let s = stroke.segments(&[[1.0, 0.0]], true, 0.0, 0.01);
        assert!((s[4] - FASTEST).abs() < 1e-9);
    }
}
