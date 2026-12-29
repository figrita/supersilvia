// SPDX-License-Identifier: AGPL-3.0-or-later

//! Solids: shapes in three dimensions, and the node that turns one into a picture.
//!
//! A `Solid` port is `fn f(p: vec3f) -> vec4f`: the signed distance from `p` to the surface in
//! `.x` and the color there in `.yzw`. Everything here is the video graph's rule one axis up —
//! every output is a function and every cable is a call. A primitive measures a distance, a
//! boolean combines two, a transform hands its input a different point the way `zoom` hands
//! its input a different `uv`, and [`render`] marches a ray per pixel into whatever arrives.
//! Its own output is an ordinary `VaryingColor` field, so an ordinary Output shows a solid and
//! every video node can take the picture from there. See
//! [docs/nodes.md](../../../docs/nodes.md#solids).
//!
//! **Each solid compiles twice**, whole and as its distance alone, so a march pays for color
//! once a pixel rather than once a step (`CompileContext::solid_input`).
//!
//! **A distance stays a bound.** Sphere tracing steps by the distance a solid reports, so a
//! node that stretches space — a non-uniform scale, a twist, a bend, a displacement — divides
//! its distance by how far it can stretch. A march then never steps through a surface; it
//! takes more steps instead, which the render's Steps shading shows.
//!
//! **Every number input of a solid takes a field**, as a video node's does. A solid has a point
//! and a field a `uv`, so a field is read at the point's front view, `p.xy`
//! (`CompileContext::input_at_point`), and Cast reads it by another projection. Render 3D's
//! numbers are uniforms: its camera is not inside any solid.

pub mod blends;
pub mod cast;
pub mod colorfields;
pub mod combine;
pub mod iterate;
pub mod model;
pub mod more;
pub mod primitives;
pub mod profiles;
pub mod render;
pub mod repeat;
pub mod shapes;
pub mod space;
pub mod surface;

use crate::compile::{BoxAsked, CompileContext};
use crate::graph::NodeId;
use crate::graph::PortType::{Solid, UniformColor, UniformNumber, VaryingColor, VaryingNumber};
use crate::nodes::{Control, GenFn, InputDef, OptionDef, OptionKind, OutputDef, OutputKind};
use std::fmt::Write as _;

/// The helpers every solid node shares, emitted once into any module that holds one.
pub const SDF: &str = "// Solids.
fn sd_rot2(v: vec2f, a: f32) -> vec2f {
    let c = cos(a);
    let s = sin(a);
    return vec2f(c * v.x - s * v.y, s * v.x + c * v.y);
}
// Turn a point by yaw (around y), pitch (around x) and roll (around z), in radians.
fn sd_turn(p: vec3f, a: vec3f) -> vec3f {
    let xz = sd_rot2(p.xz, a.x);
    var q = vec3f(xz.x, p.y, xz.y);
    let yz = sd_rot2(q.yz, a.y);
    q = vec3f(q.x, yz.x, yz.y);
    let xy = sd_rot2(q.xy, a.z);
    return vec3f(xy.x, xy.y, q.z);
}
// Smooth minimum with its blend carried into the color, so a seam between two colors is as
// soft as the seam between the two shapes. A radius of zero is the hard union.
// Further apart than the radius the nearer is returned as it is: a repeat far from its copies says
// 1e9, and a blend with that loses what the other said.
fn sd_union(a: vec4f, b: vec4f, k: f32) -> vec4f {
    if (abs(b.x - a.x) >= k) { return select(b, a, a.x < b.x); }
    let h = clamp(0.5 + 0.5 * (b.x - a.x) / k, 0.0, 1.0);
    return vec4f(mix(b.x, a.x, h) - k * h * (1.0 - h), mix(b.yzw, a.yzw, h));
}
// `a` with `b` carved out of it. The cut face takes `b`'s color.
fn sd_subtract(a: vec4f, b: vec4f, k: f32) -> vec4f {
    if (abs(a.x + b.x) >= k) { return select(a, vec4f(-b.x, b.yzw), -b.x > a.x); }
    let h = clamp(0.5 - 0.5 * (a.x + b.x) / k, 0.0, 1.0);
    return vec4f(mix(a.x, -b.x, h) + k * h * (1.0 - h), mix(a.yzw, b.yzw, h));
}
fn sd_intersect(a: vec4f, b: vec4f, k: f32) -> vec4f {
    if (abs(b.x - a.x) >= k) { return select(b, a, a.x > b.x); }
    let h = clamp(0.5 - 0.5 * (b.x - a.x) / k, 0.0, 1.0);
    return vec4f(mix(b.x, a.x, h) + k * h * (1.0 - h), mix(b.yzw, a.yzw, h));
}
// Three numbers, 0 to 1, from a whole-numbered cell and a seed: integer arithmetic only, so a
// cell scatters the same way on every GPU and in every session.
fn sd_hash3(cell: vec3f, seed: f32) -> vec3f {
    var v = bitcast<vec3u>(vec3i(cell) + vec3i(i32(seed) * 1597, i32(seed) * 3571, i32(seed) * 7919));
    v = v * 1664525u + 1013904223u;
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v = v ^ (v >> vec3u(16u));
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    return vec3f(v) * (1.0 / 4294967295.0);
}
// A box holding a solid. An empty one has lo above hi.
struct SdBounds {
    lo: vec3f,
    hi: vec3f,
}
fn sd_bounds_empty(b: SdBounds) -> bool {
    return any(b.lo > b.hi);
}
fn sd_bounds_union(a: SdBounds, b: SdBounds) -> SdBounds {
    return SdBounds(min(a.lo, b.lo), max(a.hi, b.hi));
}
fn sd_bounds_meet(a: SdBounds, b: SdBounds) -> SdBounds {
    return SdBounds(max(a.lo, b.lo), min(a.hi, b.hi));
}
// An empty box grows too: two solids that just miss each other meet once both are grown.
fn sd_bounds_grow(b: SdBounds, k: f32) -> SdBounds {
    return SdBounds(b.lo - vec3f(max(k, 0.0)), b.hi + vec3f(max(k, 0.0)));
}
fn sd_bounds_move(b: SdBounds, t: vec3f) -> SdBounds {
    return SdBounds(b.lo + t, b.hi + t);
}
// `b` scaled by `s` about `pivot`, and turned about it where `turned`: a turned box is held by
// the ball round its corners.
fn sd_bounds_about(b: SdBounds, pivot: vec3f, turned: bool, s: f32) -> SdBounds {
    if (sd_bounds_empty(b)) { return b; }
    if (!turned) { return SdBounds(pivot + (b.lo - pivot) * s, pivot + (b.hi - pivot) * s); }
    let r = length(max(abs(b.lo - pivot), abs(b.hi - pivot))) * s;
    return SdBounds(pivot - vec3f(r), pivot + vec3f(r));
}
// How far a solid reaches from its own origin along each axis.
fn sd_bounds_reach(b: SdBounds) -> vec3f {
    if (sd_bounds_empty(b)) { return vec3f(0.0); }
    return max(abs(b.lo), abs(b.hi));
}
// How far a repeat's copy reaches from its cell's center: its input's reach scaled by the most
// any copy is scaled, swung round y where any copy turns, and moved by the most any is moved.
fn sd_copy_reach(b: SdBounds, offset: vec3f, scale: vec3f, turned: bool) -> vec3f {
    var r = sd_bounds_reach(b) * scale;
    if (turned) {
        let xz = length(r.xz);
        r = vec3f(xz, r.y, xz);
    }
    return r + offset;
}
// The box that reaches `r` both ways.
fn sd_bounds_even(r: vec3f) -> SdBounds {
    return SdBounds(-r, r);
}
// How far a ring round y reaches, its copies `radius` out and each reaching `r`: round the axis as far
// as that and a copy's reach across it, and along it a copy's own.
fn sd_ring_reach(radius: f32, r: vec3f) -> vec3f {
    let across = radius + length(r.xz);
    return vec3f(across, r.y, across);
}
// The box round everything under a level `y`, or round everything where the level is turned or scaled.
fn sd_ground_top(y: f32, turn: vec3f, s: f32) -> SdBounds {
    let top = select(1.0e6, y, all(turn == vec3f(0.0)) && s == 1.0);
    return SdBounds(vec3f(-1.0e6), vec3f(1.0e6, top, 1.0e6));
}
// The distance from `p` to the box `c` ± `h`, zero inside it.
fn sd_box_gap(p: vec3f, c: vec3f, h: vec3f) -> f32 {
    return length(max(abs(p - c) - h, vec3f(0.0)));
}
// The room round a point `rho` from the axis of a ring of radius `rr`, where the straight solid
// bent into the ring is `d` away. Inside the ring space is squeezed toward the axis, so the way
// is `d` integrated through the squeeze, rho (1 - exp(-u)), written as the ratio just under it,
// which keeps its digits where the ring is wide and u tiny. A solid more than a whole
// circumference off is further than that however it is bent.
fn sd_ring_room(d: f32, rho: f32, rr: f32) -> f32 {
    let m = max(rho - rr, 0.0);
    let turned = max(d - m, 0.0) / rr;
    let v = turned + 0.5 * turned * turned;
    let near = select(m + min(rho, rr) * v / (1.0 + v), d, d <= m);
    return max(near, sqrt(max(d * d - 39.478418 * rr * rr, 0.0)));
}
// The bounds of a solid bent along x into an arc whose middle is `1 / k` up y, in the frame the
// bend works in: no further along x than its length stretched by how far out it lies, and up y
// by the arc's rise there, half a turn being as far as an arc goes.
fn sd_bounds_bend(b: SdBounds, k: f32) -> SdBounds {
    if (sd_bounds_empty(b)) { return b; }
    let kk = max(abs(k), 1.0e-4);
    let low = select(-b.hi.y, b.lo.y, k >= 0.0);
    let high = select(-b.lo.y, b.hi.y, k >= 0.0);
    let along = max(abs(b.lo.x), abs(b.hi.x));
    let out = max(1.0 / kk - low, 0.0);
    let turned = min(along * kk, 3.1415927);
    let x = out * min(turned, 1.0);
    let top = high + out * min(0.5 * turned * turned, 2.0);
    let y = select(vec2f(-top, -low), vec2f(low, top), k >= 0.0);
    return SdBounds(vec3f(-x, y.x, b.lo.z), vec3f(x, y.y, b.hi.z));
}
// `own` in another frame, `a` and `b` its corners there in either order.
fn sd_bounds_framed(own: SdBounds, a: vec3f, b: vec3f) -> SdBounds {
    if (sd_bounds_empty(own)) { return own; }
    return SdBounds(min(a, b), max(a, b));
}
// A fully saturated hue, 0 to 1 round the wheel.
fn sd_hue(h: f32) -> vec3f {
    return clamp(abs(fract(h + vec3f(0.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0 - 3.0) - 1.0, vec3f(0.0), vec3f(1.0));
}";

/// Whether one of a node's input lines carries the axes chip ([`crate::graph::Axes`]): an
/// input its kind names in `NodeDef::axes` — Bend's and Twist's solid, Extrude's and
/// Heightfield's picture — or a number input of a solid that a field arrives at, which reads
/// the field at two of the point's coordinates. Not a field from a Cast, which reads the
/// point itself by a projection of its own, and not a picture input, which its node reads by
/// a projection of its own too (Texture's Projection) where it does not name it here.
pub fn takes_axes(graph: &crate::graph::Graph, id: NodeId, key: &str) -> bool {
    let Some(node) = graph.get(id) else {
        return false;
    };
    if node.def.axes.iter().any(|(k, _)| *k == key) {
        return true;
    }
    let is_solid = node.def.outputs.iter().any(|o| o.ty.is_solid());
    let Some(input) = node.input(key) else {
        return false;
    };
    if !is_solid || input.ty.kind() != crate::graph::Kind::Number {
        return false;
    }
    graph
        .source_of(crate::graph::PortRef::new(id, input.key))
        .and_then(|src| graph.get(src.node).map(|n| (n, src.key)))
        .is_some_and(|(from, out)| {
            !std::ptr::eq(from.def, &raw const cast::CAST)
                && from
                    .output(out)
                    .is_some_and(|p| p.ty.is_varying() && !p.ty.is_solid())
        })
}

/// **The chain.** Every shape node — a primitive, a fractal, a profile — takes the solid built
/// so far on its first row, [`ONTO`], and combines its own shape with it by [`MODE`] and
/// [`BLEND`], so a scene is a row of shapes cabled one into the next rather than a tree of
/// unions. It also turns and scales its own shape about its own center under a folded
/// [`TRANSFORM`] heading. A shape's generator writes only its own shape; the compiler wraps
/// it ([`chain`]), so the wrapping is written once for every shape. A shape node declares its
/// inputs with [`shape_inputs!`], its options with [`shape_options!`] and [`ROW_HEADINGS`].
pub const ONTO: InputDef = solid("onto", "Onto");

/// How far the shape melts into what it lands on.
pub const BLEND: InputDef = num("blend", "Blend", 0.0, 0.0, 2.0, 0.01, "⬓");

/// How the shape lands on what came before: added, carved out of it, or kept only where both
/// are. With nothing plugged into Onto it is the shape alone, whatever the mode.
pub const MODE: OptionDef = OptionDef {
    key: "mode",
    label: "Mode",
    default: "union",
    choices: &[
        ("union", "Union"),
        ("subtract", "Subtract"),
        ("intersect", "Intersect"),
    ],
    ..OptionDef::EMPTY
};

/// The heading the turn and the scale fold under: closed on a new node.
pub const TRANSFORM: OptionDef =
    OptionDef::heading("transform", "Transform", false, OptionKind::Presentation);

/// The rows [`TRANSFORM`] folds: a turn about the shape's own center and a scale.
pub const T_YAW: InputDef = turn("tYaw", "Yaw", 0.0, -1.0, 1.0, 0.001);
pub const T_PITCH: InputDef = turn("tPitch", "Pitch", 0.0, -1.0, 1.0, 0.001);
pub const T_ROLL: InputDef = turn("tRoll", "Roll", 0.0, -1.0, 1.0, 0.001);
pub const T_SCALE: InputDef = num_log("tScale", "Scale", 1.0, 0.05, 20.0, 0.01, "x");
pub const TRANSFORM_ROWS: [InputDef; 4] = [T_YAW, T_PITCH, T_ROLL, T_SCALE];

/// A shape node's inputs: [`ONTO`], its own, then [`BLEND`] and the [`TRANSFORM_ROWS`].
macro_rules! shape_inputs {
    ($($own:expr),* $(,)?) => {
        &[
            $crate::nodes::solids::ONTO,
            $($own,)*
            $crate::nodes::solids::BLEND,
            $crate::nodes::solids::T_YAW,
            $crate::nodes::solids::T_PITCH,
            $crate::nodes::solids::T_ROLL,
            $crate::nodes::solids::T_SCALE,
        ]
    };
}
pub(crate) use shape_inputs;

/// A shape node's options: its own, then [`CHAIN_OPTIONS`]'s.
macro_rules! shape_options {
    ($($own:expr),* $(,)?) => {
        &[$($own,)* $crate::nodes::solids::MODE, $crate::nodes::solids::TRANSFORM]
    };
}
pub(crate) use shape_options;

/// The row headings a shape node declares: the one [`TRANSFORM`].
pub const ROW_HEADINGS: &[&str] = &[TRANSFORM.key];

/// Whether an input folds under the Transform heading.
pub fn is_transform_row(key: &str) -> bool {
    TRANSFORM_ROWS.iter().any(|r| r.key == key)
}

/// Whether a node is a shape in the chain: it declares [`ONTO`].
pub fn is_shape(def: &crate::nodes::NodeDef) -> bool {
    def.inputs
        .iter()
        .any(|i| i.key == ONTO.key && i.ty.is_solid())
}

/// How many shapes stand before one in a chain where it is worth asking whether it is too far off to
/// matter: 15 of them take 7.2 ms for 10, and four no less than before.
const WORTH_SKIPPING: usize = 3;

/// How many shapes in a row, up to [`WORTH_SKIPPING`], `node` lands on, one on the next's Onto.
fn shapes_before(node: NodeId, ctx: &CompileContext) -> usize {
    std::iter::successors(ctx.source_node(node, ONTO.key), |id| {
        ctx.source_node(*id, ONTO.key)
    })
    .take(WORTH_SKIPPING)
    .count()
}

/// A shape node's function around its own shape, whose function is `own`: the point turned
/// and scaled about the shape's center — its X, Y and Z where it has them — the shape's
/// distance scaled back, and the result combined with Onto by the mode. Called by the
/// compiler for every node [`is_shape`] says is one.
pub fn chain(node: NodeId, ctx: &mut CompileContext, own: &str) -> String {
    let Some(def) = ctx.node(node).map(|n| n.def) else {
        return format!("    return {own}(p);");
    };
    let pivot = pivot(def);
    let mode = ctx.option(node, MODE.key).to_string();
    let onto = ctx
        .connected(node, ONTO.key)
        .then(|| ctx.input(node, ONTO.key, "p"));
    // A shape too far off to change what is on Onto is not worked out: past the ball round it by more
    // than Blend reaches. One kept only where both are is wanted however far it is.
    let far = match (&onto, mode.as_str()) {
        (None, _) | (_, "intersect") => None,
        // Asking costs about what a shape or two does.
        _ if ctx.draws == crate::compile::Draws::Pass || shapes_before(node, ctx) < WORTH_SKIPPING => None,
        (_, "subtract") => Some("{blend} - a.x"),
        _ => Some("a.x + {blend}"),
    }
    .and_then(|past| Some((past, ctx.own_box(node)?)))
    .map_or(String::new(), |(past, own)| {
        format!(
            "    if (length(p - pivot) - length(sd_bounds_reach({own})) * s > {past}) {{ return a; }}\n"
        )
    });
    let first = onto.map_or(String::new(), |onto| format!("    let a = {onto};\n"));
    let mut body = format!(
        "    let pivot = {pivot};
    let s = max({{tScale}}, 1.0e-4);
{first}{far}    let local = pivot + sd_turn(p - pivot, -vec3f({{tYaw}}, {{tPitch}}, {{tRoll}}) * 6.2831853) / s;
    let o = {own}(local);
    let me = vec4f(o.x * s, o.yzw);
"
    );
    if ctx.connected(node, ONTO.key) {
        let op = match mode.as_str() {
            "subtract" => "sd_subtract",
            "intersect" => "sd_intersect",
            _ => "sd_union",
        };
        let _ = write!(body, "    return {op}(a, me, {{blend}});");
    } else {
        body.push_str("    return me;");
    }
    fill(node, ctx, &body)
}

/// A shape's function at a size scaled by `sa` on each axis about the origin, around `own`,
/// its body at that size ([`crate::nodes::ScaledDef`]): the shape's center scaled with the
/// rest, and its own Scale folded into `sa`. Where the shape is turned, or its body is not
/// exact at that scale, it is `generic`, the shape's ordinary function, at the point divided
/// by the scale, its distance multiplied back by the smallest, a bound. Called by the compiler
/// for a shape with nothing on Onto (`CompileContext::solid_scaled`).
pub fn scaled_chain(
    node: NodeId,
    ctx: &mut CompileContext,
    generic: &str,
    own: &str,
    exact: &str,
) -> String {
    let Some(def) = ctx.node(node).map(|n| n.def) else {
        return format!(
            "    let r = {generic}(ps / sa);\n    return vec4f(r.x * min(sa.x, min(sa.y, sa.z)), r.yzw);"
        );
    };
    let pivot = pivot(def);
    let body = format!(
        "    let p = ps / sa;
    let pivot = {pivot};
    let s = max({{tScale}}, 1.0e-4);
    let sc = sa * s;
    if (any(vec3f({{tYaw}}, {{tPitch}}, {{tRoll}}) != vec3f(0.0)) || !({exact})) {{
        let r = {generic}(p);
        return vec4f(r.x * min(sa.x, min(sa.y, sa.z)), r.yzw);
    }}
    return {own}(pivot + (p - pivot) / s, ps - pivot * sa, sc);"
    );
    fill(node, ctx, &body)
}

/// A shape's bounds: `own`, its box about its own center with `{key}` holes for its numbers,
/// moved to its X, Y and Z where it has them, turned and scaled under its Transform rows, grown
/// by Blend, and landed on Onto's by its Mode. A field cabled into one of `own`'s numbers counts as
/// the largest it can be ([`CompileContext::widest_fill`]), so `own` only grows with each.
/// `None` where nobody can say how large that is, a field moves or turns the shape, or Onto cannot say.
pub fn shape_bounds(node: NodeId, ctx: &mut CompileContext, own: &str) -> Option<String> {
    let def = ctx.node(node)?.def;
    let pivot = pivot(def);
    let own = ctx.widest_fill(node, own)?;
    if ctx.box_asked == BoxAsked::Own {
        return ctx.uniform_fill(node, &own);
    }
    let me = ctx.uniform_fill(
        node,
        &format!(
            "sd_bounds_grow(sd_bounds_about(sd_bounds_move({own}, {pivot}), {pivot}, \
             any(vec3f({{tYaw}}, {{tPitch}}, {{tRoll}}) != vec3f(0.0)), max({{tScale}}, 1.0e-4)), {{blend}})"
        ),
    )?;

    if ctx.box_asked == BoxAsked::Placed {
        return Some(me);
    }
    if !ctx.connected(node, ONTO.key) {
        return Some(me);
    }
    let onto = ctx.solid_bounds(node, ONTO.key)?;
    Some(match ctx.option(node, MODE.key) {
        "subtract" => onto,
        "intersect" => format!("sd_bounds_meet({onto}, {me})"),
        _ => format!("sd_bounds_union({onto}, {me})"),
    })
}

/// The end of a node that bends a straight solid into a ring, `r` being its input at `q`, the
/// point in straight space: the distance a march may step. In scope are the ring's radius `rr`,
/// the point's distance `rho` from its axis and `seam`, that from the half plane opposite the
/// ring's start, where its two ends meet. `along` is the straight axis, a unit `vec3f`.
///
/// The input at `q` knows only the end the point is on, so while a ray is marched, a step that
/// could cross the seam is held to what the input reports from the other end, or to the seam
/// itself, whichever is further. A little is always left, so a ray gets over the seam and the axis.
///
/// `depth` is the straight solid's box, where it says how big it is, and a `vec2f` of how far from the
/// axis and how far toward it that box, as `own`, reaches. The ring then lies between two cylinders and
/// is no nearer than they are: near the axis the rest says almost nothing, which a soft shadow draws as
/// a smudge.
fn ring_distance(
    ctx: &mut CompileContext,
    node: NodeId,
    along: &str,
    depth: Option<(String, String)>,
) -> String {
    let clear = depth.map_or(String::new(), |(bounds, depth)| {
        format!(
            "        let own = {bounds};\n        let depth = {depth};\n        room = max(room, max(rr - depth.y - rho, rho - rr + depth.x));\n"
        )
    });
    let other = ctx.solid_input(node, "input", "o", false);
    format!(
        "    var room = sd_ring_room(abs(r.x), rho, rr);
    if (r.x > 0.0) {{
        if (sd_march && seam < room) {{
            let o = q - {along} * select(-6.2831853, 6.2831853, dot(q, {along}) > 0.0) * rr;
            let past = sd_ring_room(max({other}.x, 0.0), rho, rr);
            room = min(room, max(max(seam, past), 0.02 * rr));
        }}
        if (rho < 0.02 * rr) {{ room = max(room, 0.02 * rr); }}
{clear}    }}
    return vec4f(sign(r.x) * room, r.yzw);"
    )
}

/// An endless shape's bounds — Ground, Slab, Gyroid, Heightfield — which are Onto's where it
/// is carved out of Onto or kept only where both are, and `None` otherwise, where the shape
/// fills space without end.
pub fn endless_bounds(node: NodeId, ctx: &mut CompileContext) -> Option<String> {
    if ctx.box_asked != BoxAsked::Landed || !ctx.connected(node, ONTO.key) {
        return None;
    }
    match ctx.option(node, MODE.key) {
        "subtract" | "intersect" => ctx.solid_bounds(node, ONTO.key),
        _ => None,
    }
}

/// The box round a solid that may have Ground in it, for a march alone: what runs on for ever sideways and
/// down still has a top, and nothing over it. `None` where even that is not known.
pub fn topped_bounds(node: NodeId, key: &'static str, ctx: &mut CompileContext) -> Option<String> {
    if let Some(known) = ctx.solid_bounds(node, key) {
        return Some(known);
    }
    let shape = ctx.source_node(node, key)?;
    let def = ctx.node(shape)?.def;
    // Another shape may stand in the way of one kept only where both are, and what carves takes away.
    let landed = ctx.connected(shape, ONTO.key);
    match ctx.option(shape, MODE.key) {
        "subtract" if landed => return topped_bounds(shape, ONTO.key, ctx),
        "intersect" if landed => return None,
        _ => {}
    }
    let me = if def.slug == primitives::GROUND.slug {
        ctx.uniform_fill(
            shape,
            "sd_ground_top({height} + max({blend}, 0.0), vec3f({tYaw}, {tPitch}, {tRoll}), {tScale})",
        )?
    } else if is_shape(def) {
        ctx.placed_box(shape)?
    } else {
        return None;
    };
    if !landed {
        return Some(me);
    }
    let rest = topped_bounds(shape, ONTO.key, ctx)?;
    Some(format!("sd_bounds_union({rest}, {me})"))
}

/// A box `h` either side of the origin, `h` a WGSL `vec3f` with `{key}` holes.
pub fn half(h: &str) -> String {
    format!("SdBounds(-({h}), {h})")
}

/// A number input on a solid node: a control, a CPU node's number, or a field read at the
/// point.
pub(crate) const fn num(
    key: &'static str,
    label: &'static str,
    default: f32,
    min: f32,
    max: f32,
    step: f32,
    unit: &'static str,
) -> InputDef {
    InputDef {
        key,
        label,
        ty: VaryingNumber,
        control: Control::num(default, min, max, step, unit),
    }
}

/// An angle on a solid node that its body reads round a whole turn, through a rotation, a
/// sine or a cosine alone: [`Control::turn`].
pub(crate) const fn turn(
    key: &'static str,
    label: &'static str,
    default: f32,
    min: f32,
    max: f32,
    step: f32,
) -> InputDef {
    InputDef {
        key,
        label,
        ty: VaryingNumber,
        control: Control::turn(default, min, max, step),
    }
}

/// A number input scrubbed in log space, for a scale that spans decades.
pub(crate) const fn num_log(
    key: &'static str,
    label: &'static str,
    default: f32,
    min: f32,
    max: f32,
    step: f32,
    unit: &'static str,
) -> InputDef {
    InputDef {
        key,
        label,
        ty: VaryingNumber,
        control: Control::num_log(default, min, max, step, unit),
    }
}

/// The same input as one value a frame, for a node outside every solid — Render 3D, whose
/// camera is one camera for the picture — or one whose number its CPU half reads.
pub(crate) const fn uniform(input: InputDef) -> InputDef {
    InputDef {
        ty: UniformNumber,
        ..input
    }
}

/// A color input on a solid node.
pub(crate) const fn color(
    key: &'static str,
    label: &'static str,
    default: &'static str,
) -> InputDef {
    InputDef {
        key,
        label,
        ty: UniformColor,
        control: Control::color(default),
    }
}

/// A shape's Color: a color, or a picture laid on its every side ([`tint`]).
pub(crate) const fn skin(
    key: &'static str,
    label: &'static str,
    default: &'static str,
) -> InputDef {
    InputDef {
        key,
        label,
        ty: VaryingColor,
        control: Control::color(default),
    }
}

/// A solid input. Unconnected, it is nothing, a long way off.
pub(crate) const fn solid(key: &'static str, label: &'static str) -> InputDef {
    InputDef {
        key,
        label,
        ty: Solid,
        control: Control::None,
    }
}

/// The one output every solid node has.
pub(crate) const fn out(wgsl: GenFn) -> OutputDef {
    OutputDef {
        key: "solid",
        label: "Solid",
        ty: Solid,
        kind: OutputKind::Shader,
        wgsl,
        ..OutputDef::EMPTY
    }
}

/// Fill every `{key}` hole in `src` naming a number or color input of `node`, a port's or a
/// hidden control's, with its value.
/// A solid input is not filled here: each generator calls it at the point it means.
pub(crate) fn fill(node: NodeId, ctx: &mut CompileContext, src: &str) -> String {
    let Some(def) = ctx.node(node).map(|n| n.def) else {
        return src.to_string();
    };
    let mut out = src.to_string();
    for input in def.inputs.iter().chain(def.hidden) {
        let hole = ["{", input.key, "}"].concat();
        if input.ty.is_solid() || !out.contains(&hole) {
            continue;
        }
        let expr = ctx.input_at_point(node, input.key, "p");
        out = out.replace(&hole, &expr);
    }
    out
}

/// A shape's body at a scaled size, for [`crate::nodes::ScaledDef::wgsl`]: `prelude` over the
/// point `q` and the scale `sc`, then the distance `dist` and the node's Color. The shape's
/// ordinary body is the same two with `sc` held at one.
pub(crate) fn scaled_body(
    node: NodeId,
    ctx: &mut CompileContext,
    prelude: &str,
    dist: &str,
) -> String {
    let c = tint(node, ctx, "color");
    format!("{prelude}    return vec4f({dist}, {c});")
}

/// The line that holds a scaled body's `sc` at one, in the shape's ordinary body.
pub(crate) const UNSCALED: &str = "    let sc = vec3f(1.0);\n";

/// Which side of a solid a point is on, and where a picture on that side is read: right way
/// round seen from outside, and on the top with its foot toward the front.
pub(crate) const SIDES: &str =
    "// How much of a point's picture comes from the sides across x, y and z, from its normal: one
// of them alone where the surface squarely faces it.
fn sd_sides(n: vec3f) -> vec3f {
    let w = max(pow(abs(n), vec3f(4.0)) - vec3f(0.002), vec3f(0.0));
    return w / max(w.x + w.y + w.z, 1.0e-6);
}
// The normal from four taps of a distance, at the corners of a tetrahedron.
fn sd_tap_normal(a: f32, b: f32, c: f32, d: f32) -> vec3f {
    let e = vec2f(1.0, -1.0);
    let n = e.xyy * a + e.yyx * b + e.yxy * c + e.xxx * d;
    return n / max(length(n), 1.0e-12);
}
fn sd_side_x(q: vec3f, n: f32) -> vec2f {
    return vec2f(select(-q.z, q.z, n < 0.0), q.y);
}
fn sd_side_y(q: vec3f, n: f32) -> vec2f {
    return vec2f(q.x, select(-q.z, q.z, n < 0.0));
}
fn sd_side_z(q: vec3f, n: f32) -> vec2f {
    return vec2f(select(q.x, -q.x, n < 0.0), q.y);
}";

/// The lines that set `n` to a surface's normal at `p`, from its distance `taps` at the four
/// points of [`TAP_POINTS`].
pub(crate) fn tap_normal(taps: &[String]) -> String {
    format!(
        "    let e = vec2f(0.002, -0.002);\n    let n = sd_tap_normal({});\n",
        taps.join(", ")
    )
}

/// Where [`tap_normal`]'s distances are taken.
pub(crate) const TAP_POINTS: [&str; 4] = ["p + e.xyy", "p + e.yyx", "p + e.yxy", "p + e.xxx"];

/// The lines that set `c` to a picture laid on every side at `q`, whose normal is `n`: `read` is
/// the picture at a `uv`, asked only for the sides the surface faces.
pub(crate) fn every_side(mut read: impl FnMut(&str) -> String) -> String {
    let mut out = "    let w = sd_sides(n);\n    var c = vec4f(0.0);\n".to_string();
    for axis in ["x", "y", "z"] {
        let picture = read(&format!("sd_side_{axis}(q, n.{axis})"));
        let _ = writeln!(
            out,
            "    if (w.{axis} > 0.0) {{ c += {picture} * w.{axis}; }}"
        );
    }
    out
}

/// The center a shape turns and scales about, and a picture on it is laid from: its X, Y and Z,
/// or the origin where it has none.
pub(crate) fn pivot(def: &crate::nodes::NodeDef) -> &'static str {
    let has = |key: &str| def.inputs.iter().any(|i| i.key == key);
    if has("x") && has("y") && has("z") {
        "vec3f({x}, {y}, {z})"
    } else {
        "vec3f(0.0)"
    }
}

/// A shape's Color at `p`, in the whole of a solid: a color's rgb, or a picture's where one is
/// cabled in, laid on every side in the shape's own space, so it moves, turns and scales with it.
/// Zero in the distance alone, which never reads it.
pub(crate) fn tint(node: NodeId, ctx: &mut CompileContext, key: &'static str) -> String {
    if ctx.solid_color() {
        ctx.picture_on_shape(node, key)
            .unwrap_or_else(|| format!("{}.rgb", ctx.input(node, key, "p")))
    } else {
        "vec3f(0.0)".to_string()
    }
}
