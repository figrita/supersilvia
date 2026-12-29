// SPDX-License-Identifier: AGPL-3.0-or-later

//! The render: one ray per pixel into a solid, from a camera that orbits a target or looks at
//! it from a point.
//!
//! **It draws a picture of its own where something reads it more than once** (`own_picture`): a
//! Blur after it samples that, and the ray is marched once a pixel however many samples it takes.
//!
//! Its output is a `VaryingColor` field — a function of `uv` like any picture — so an ordinary
//! Output shows it, a frame port republishes it, the mixer takes it and every video node can
//! work on it. Nothing in the renderer or the compositor knows it is three-dimensional. The
//! cost is the one thing different about it: a picture is evaluated once a pixel, and this
//! evaluates its solid up to Steps times a pixel, then four or five times for the normal, up to 32 for
//! the shadow and five for the occlusion. The Steps shading paints that count.
//!
//! **An edge is blended over the pixel it crosses** (`edge`): a ray that passes within a pixel of a
//! surface takes some of its color, which is a second, short ray and a second shading. So shading is
//! a WGSL function of its own, `solidrender{id}_shade`.
//!
//! **A ray is marched inside the solid's box alone**, and the floor is solved rather than marched to, so
//! open floor and sky cost next to nothing. A solid's box has to hold it, or it is sliced.
//!
//! What else it can do is priced by the march it rides on:
//!
//! - **Glow** integrates `exp(-d / reach)` along the ray, `d` the solid's distance at each
//!   step, so a ray that grazes a surface without touching it still carries light: a halo
//!   against the background. It reads the distance the march already measured, so it costs
//!   an exponential a step. It is on while Glow Amount is above zero, and since that is a
//!   uniform the accumulation is always emitted and asked a step at a time: at zero it costs
//!   a branch the whole frame takes the same way, and adds nothing.
//! - **Toon** bands the light and inks an outline where the ray's distance to the solid fell
//!   to a minimum and rose again — the ray passed the solid's edge, whether it then missed
//!   everything or hit something behind. The minimum is taken in picture units (the distance
//!   over how much world one unit of `uv` spans at that depth), so the line is one width
//!   across the picture. A comparison a step.
//! - **One bounce** marches a second ray along the reflection, half of Steps long, then
//!   asks for a normal and a color there: up to half as much again as the main march,
//!   plus five evaluations, and it shades what it hits with diffuse light alone.
//! - **Look at**, **Orthographic** and **Fisheye** change only how the ray starts, and cost
//!   nothing. Orthographic frames the target as the perspective lens would at the same
//!   distance, so switching keeps the subject's size, and its rays start that distance again
//!   behind the camera, so a plane of origins as tall as the view does not begin under the
//!   floor; fog and Depth count from the camera. Fisheye is equidistant, `1 / Lens`
//!   radians from the middle to the top edge, and paints the background past a half turn.
//! - **Sky**, a picture cabled in, is the whole sphere round the scene: a ray that hits nothing
//!   shows it in its direction, mapped as Texture's Sphere maps a picture — its width once round
//!   the horizon, its height pole to pole — and fog fades to it rather than to Background, as a
//!   reflection's does to the sky in the reflected direction. The picture is asked once a
//!   pixel, after the march, once more for the light it gives a solid in Lit, in place of a plain
//!   grey, and once more for a reflection. Sky Tilt tips its pole about x;
//!   turning it round the pole is a Translate along X before it, so there is no number for it.
//!
//! Every one of these but the Glow and the Sky is a `Code` option, and at its default each emits
//! nothing, as the Sky unconnected does: the module is the plain march with the glow's branch,
//! which is also what every solid node's snapshot holds.
//!
//! **Mask is what the solids and the Floor cover**: the opacity the picture would have over a
//! transparent Background and no Sky, its edges, its outline and its glow with it. Read by itself it
//! is a march and the smoothing of the edges, and shades nothing. Read with the picture, one run of
//! the node draws both into its own picture, a target each, as one draws both of their thumbnails
//! (`CompileContext::kept`).
//!
//! **A camera inside a solid** does not see it: a ray that starts inside walks out through the
//! skin before it looks for a surface, and one that never gets out is the background.
//!
//! **A ray that lands inside a solid** went through its surface: a picture steeper than an
//! Extrude's Steepness, or a field on a size, says there is more room than there is. It is put
//! back on the surface by halving its last step eight times, which only such a ray pays for.
//!
//! **A ray that runs out of steps** short of the far limit is asked its distance once more
//! where it stopped, and is a hit there if that, over its slope, is within about a pixel; else it is on the
//! floor where it crosses it; else it is the background. A bound that shrinks the step runs out
//! before it arrives, and showed the background as a ring round the surface. The ray's closest approach is
//! not used for this: a bound that shrinks the step under-reports the distance, so it accepted rays
//! that pass pixels clear of the surface and grew a crust round it. `edge` divides it by its slope.
//!
//! **Six numbers are ports**: Orbit, Tilt, Distance, Light, Second Light and Glow, so a MIDI knob or a
//! gear flies the camera and moves the light, and one oscillator pulses a lamp and what it lights; the Sky is a port too, being a picture. Everything else is the node's own: hidden controls and
//! in-region options, drawn in four folding sections (`Region::Section`) — Camera's globe, which
//! a hand drags to orbit and tilt and wheels to move nearer, Light's sun disk, Look and Quality
//! — and in the panels three of their buttons open. Each is still a control or an option: saved,
//! undone through the bus, a number bindable to MIDI. See `widgets::section`.

use std::fmt::Write;

use super::{SDF, color, fill, num, num_log, solid, turn, uniform};
use crate::compile::{CompileContext, SOLID_FAR};
use crate::graph::NodeId;
use crate::graph::PortType::{VaryingColor, VaryingNumber};
use crate::nodes::area::Applies;
use crate::nodes::{
    Category, Control, Dial, Globe, InputDef, NodeDef, OptionDef, OptionKind, OutputDef,
    OutputKind, Part, Popout, Region, Section, TURNS,
};

/// What the body works out.
#[derive(PartialEq, Eq)]
enum Of {
    /// The picture, for the output that is it.
    Picture,
    /// The mask, by a march of its own that shades nothing.
    Mask,
    /// The picture, leaving the mask in the variable of this name.
    Both(String),
}

/// Where the solid is asked in the march: `pp`, a variable the body moves.
const AT: &str = "pp";

/// The value of one of [`RENDER`]'s options, as the choice it names; the default for a value
/// that names none.
fn chosen(ctx: &CompileContext, node: NodeId, key: &str) -> &'static str {
    let Some(def) = RENDER.options.iter().find(|o| o.key == key) else {
        return "";
    };
    let value = ctx.option(node, key);
    def.choices
        .iter()
        .map(|(c, _)| *c)
        .find(|c| *c == value)
        .unwrap_or(def.default)
}

/// How near a ray that runs out of steps must have come to a surface, in picture units, to be
/// shaded as a hit there: about a pixel at [`REFERENCE_HEIGHT`](crate::nodes::REFERENCE_HEIGHT).
const NEAR: &str = "0.003";

/// How much world one unit of `uv` spans at `depth` along a ray, through the lens `kind`.
fn per_unit(kind: &str, depth: &str) -> String {
    if kind == "orthographic" {
        "oh".to_string()
    } else {
        format!("(max({depth}, 0.001) / max({{lens}}, 0.001))")
    }
}

/// One march's names: its depth, its last step and hit flag, the point and direction its ray leaves along,
/// and its hit test's tolerance where the ray leaves.
struct March<'a> {
    t: &'a str,
    last: &'a str,
    hit: &'a str,
    from: &'a str,
    dir: &'a str,
    tolerance: &'a str,
}

impl March<'_> {
    /// At a hit, `h` its distance: a ray that landed inside went through the surface somewhere in
    /// its last step, and is put back on it by halving that step. A camera inside a solid took no
    /// step, and stays where it is.
    fn surface(&self, scene: &str) -> String {
        let March {
            t,
            last,
            from,
            dir,
            tolerance,
            ..
        } = *self;
        format!(
            "            if (h < -{tolerance} && {last} > 0.0) {{
                var out = {t} - {last};
                for (var b = 0; b < 8; b++) {{
                    let mid = 0.5 * (out + {t});
                    {AT} = {from} + {dir} * mid;
                    if ({scene} < 0.0) {{ {t} = mid; }} else {{ out = mid; }}
                }}
            }}
"
        )
    }

    /// After the loop: a ray that ran out of steps short of where it was to end is a hit where it
    /// stopped, if it stopped within [`NEAR`] of the solid and was still closing on it: beside an
    /// Extrude's picture the distance is one small number everywhere, which is no surface. `scene` is
    /// the solid's distance at [`AT`] and `unit` the world one unit of `uv` spans at the depth.
    ///
    /// How near it stopped is the distance over its own slope, as in [`edge`], within four times as much:
    /// a Twist says a fiftieth of what there is far from its axis, and empty air read as a surface. At
    /// one time as much, thin edges a ray only just missed were lost.
    fn exhausted(&self, scene: &str, unit: &str, end: &str) -> String {
        let March {
            t,
            last,
            hit,
            from,
            dir,
            ..
        } = *self;
        format!(
            "    if (!{hit} && {t} <= {end}) {{
        let near = {NEAR} * {unit};
        var left = 0.0;
        var slope = vec3f(0.0);
        // Where it stopped, and then round it, by the one call.
        for (var i = 4; i >= 0; i--) {{
            let to = select({CORNER}, vec3f(0.0), i == 4);
            {AT} = {from} + {dir} * {t} + to * 0.5 * near;
            let h = {scene};
            slope += to * 0.5 * h;
            if (i < 4) {{ continue; }}
            left = h;
            if (left >= near || left * relax >= 0.999 * {last}) {{ break; }}
            if (left <= 0.0) {{ {hit} = true; break; }}
        }}
        if (left < 4.0 * length(slope)) {{ {hit} = true; }}
    }}
"
        )
    }
}

/// Where a ray enters the box `b` and where it leaves it, the second under the first where it misses.
/// A solid that is nothing at all has no box to enter.
const SLAB: &str = "fn sd_slab(start: vec3f, dir: vec3f, b: SdBounds, more: f32) -> vec2f {
    if (sd_bounds_empty(b)) { return vec2f(1.0, 0.0); }
    let d = select(dir, vec3f(1.0e-7), abs(dir) < vec3f(1.0e-7));
    let a = (b.lo - more - start) / d;
    let c = (b.hi + more - start) / d;
    let lo = min(a, c);
    let hi = max(a, c);
    return vec2f(max(lo.x, max(lo.y, lo.z)), min(hi.x, min(hi.y, hi.z)));
}";

/// Statements binding `name` to the Sky input's color in the direction `dir`: the direction
/// tipped by Sky Tilt about x, then mapped over the whole sphere, the picture's width once round
/// the horizon and its height pole to pole. Its middle is straight ahead of a camera at Orbit 0,
/// the right way round, and its two ends meet behind.
fn sky_at(ctx: &mut CompileContext, node: NodeId, name: &str, dir: &str) -> String {
    let color = ctx.input(
        node,
        "sky",
        &format!(
            "vec2f(atan2({name}_d.x, -{name}_d.z) / PI * (16.0 / 9.0), asin(clamp({name}_d.y, -1.0, 1.0)) / (PI * 0.5))"
        ),
    );
    format!(
        "    let {name}_t = {{skyTilt}} * tau;
    let {name}_d = vec3f({dir}.x, {dir}.y * cos({name}_t) - {dir}.z * sin({name}_t), {dir}.y * sin({name}_t) + {dir}.z * cos({name}_t));
    let {name} = {color};
"
    )
}

/// How many directions a mirror that shrinks the Sky asks it in, a pixel. On Skydome's grid eight leave a
/// twelfth of the pixels that stood out against a picture sixteen times the size, for 2.7 ms on a 780M.
const SKY_SAMPLES: u32 = 8;

/// Statements binding `sky2` to what a reflection that meets nothing sees of the Sky, over as much of it as
/// the pixel covers. A small ball holds the whole Sky in a hundred pixels, where one sample a pixel hits
/// a thin line or misses it and sparkles as anything moves.
///
/// How far the reflected ray turns across the pixel each way is read from the surface's slope half a pixel
/// off. A flat mirror turns it no more than the view itself does, and asks once.
///
/// A reflection that meets something asks for what its fog fades to, and toward a mirror's rim for `sky3`,
/// what the thing met reflects in turn along `rd3`.
fn sky_mirrored(
    ctx: &mut CompileContext,
    node: NodeId,
    dist: &str,
    unit: &str,
    lens: &str,
) -> String {
    let sample = sky_at(ctx, node, "seen2", "way2");
    // Parallel rays do not turn from one pixel to the next.
    let fan = if lens == "orthographic" {
        "0.0"
    } else {
        "wide / max(t, 0.001)"
    };
    format!(
        "    var over_x = vec3f(0.0);
    var over_y = vec3f(0.0);
    var many = select(1, 2, rim > 0.01);
    if (!met2) {{
        many = 1;
    }}
    if (!met2 && !on_floor) {{
        let wide = pixel * {unit};
        let fan = {fan};
        let sx = normalize(cross(rd, select(vec3f(0.0, 1.0, 0.0), vec3f(1.0, 0.0, 0.0), abs(rd.y) > 0.9)));
        let sy = cross(sx, rd);
        // Where a pixel sees the surface edge on, it covers no end of it.
        let steep = min(dot(rd, n), -0.1);
        var slope_x = vec3f(0.0);
        var slope_y = vec3f(0.0);
        for (var j = 0; j < 8; j++) {{
            let i = j & 3;
            let to = {CORNER};
            let side = select(sx, sy, j > 3);
            {AT} = before + (side - rd * (dot(side, n) / steep)) * 0.5 * wide + to * e;
            let h = {dist}.x;
            if (j < 4) {{ slope_x += to * h; }} else {{ slope_y += to * h; }}
        }}
        over_x = 2.0 * (reflect(rd + sx * 0.5 * fan, normalize(slope_x)) - rd2);
        over_y = 2.0 * (reflect(rd + sy * 0.5 * fan, normalize(slope_y)) - rd2);
        let turned = max(length(over_x), length(over_y));
        if (turned > 2.0 * pixel) {{
            many = {SKY_SAMPLES};
            // Across an edge between two faces the ray turns by as much as they do: held, or the pixel
            // would be all the Sky between them.
            let most = min(1.0, 0.5 / turned);
            over_x *= most;
            over_y *= most;
        }} else {{
            over_x = vec3f(0.0);
            over_y = vec3f(0.0);
        }}
    }}
    var sky2 = vec4f(0.0);
    var sky3 = vec4f(0.0);
    for (var i = 0; i < many; i++) {{
        // Spread evenly, however many they are, and the same in every frame.
        let at2 = fract(vec2f(0.7548777, 0.5698403) * f32(i + 1)) - 0.5;
        let way2 = select(normalize(rd2 + over_x * at2.x + over_y * at2.y), rd3, met2 && i == 1);
{sample}        if (met2) {{
            if (i == 0) {{ sky2 = seen2; }} else {{ sky3 = seen2; }}
        }} else {{
            sky2 += seen2 / f32(many);
        }}
    }}
"
    )
}

/// The floor's color at the point named `at`, its squares averaged over what one pixel covers
/// there: `width` the pixel's own size at that depth, along a ray in the direction `dir`.
fn floor_albedo(plain: bool, at: &str, dir: &str, width: &str) -> String {
    if plain {
        "vec3f(0.30, 0.29, 0.33)".to_string()
    } else {
        format!(
            "mix(vec3f(0.34, 0.32, 0.38), vec3f(0.20, 0.19, 0.23), sd_checker({at}.xz, {width} * (vec2f(1.0) + abs({dir}.xz) / max(abs({dir}.y), 1.0e-4))))"
        )
    }
}

/// The floor's squares, 0 on the lighter and 1 on the darker, averaged over a box `w` wide round
/// `p`: Inigo Quilez's filtered checker.
const CHECKER: &str = "fn sd_checker(p: vec2f, w: vec2f) -> f32 {
    let f = max(w, vec2f(1.0e-4));
    let i = (abs(fract((p - 0.5 * f) * 0.5) - 0.5) - abs(fract((p + 0.5 * f) * 0.5) - 0.5)) * 2.0 / f;
    return 0.5 - 0.5 * i.x * i.y;
}";

/// How much of the floor at depth `t` has gone into what is behind it: all of it where the march
/// ends, so where the floor ends is never seen.
fn floor_fade(t: &str) -> String {
    format!("smoothstep(35.0, 78.0, {t})")
}

/// The corners of a tetrahedron round a point, as `i` counts four: a distance read at each gives its
/// slope. **In a loop and never four times over**: a driver writes every call out whole, solid
/// and all, so three more would each cost as much again to build.
const CORNER: &str = "vec3f(select(-1.0, 1.0, i == 0 || i == 3), select(-1.0, 1.0, i > 1), select(-1.0, 1.0, i == 1 || i == 3))";

/// The statements that smooth the outlines: where the ray passed within a pixel of the solid before
/// it hit what it hit, `res` is mixed with the solid's color there by how much of the pixel it
/// covers. `each` is what is mixed, for a surface met at `surf_t` that covers `surf_share` of it.
///
/// How far off the ray passed is the distance over its own slope, so a bound that shrinks the
/// distance does not read as a near miss. The color is what a ray turned to pass just inside the
/// edge meets: at the point passed, a sharp edge's slope is as much the hidden face's as the one in
/// view.
fn edge(each: &str, dist: &str, origin: &str, lens: &str) -> String {
    let unit = per_unit(lens, "passed_t");
    // A parallel ray is moved, and any other turned about the eye.
    let (from, dir) = if lens == "orthographic" {
        ("org - inward", "rd".to_string())
    } else {
        (origin, format!("normalize(q - inward - {origin})"))
    };
    // Two surfaces at most, what the ray hit and then the edge over it, by one call in a loop: every
    // call is written out whole by a driver, solid and all, so a second would cost as much again to build.
    format!(
        "    var surf_from = {origin};
    var surf_dir = rd;
    var surf_t = t;
    var surf_share = select(0.0, 1.0, hit);
    var edge_from = surf_from;
    var edge_dir = rd;
    var edge_t = 0.0;
    var edge_share = 0.0;
    if (passed < 1.0e8 && (!hit || passed_t < t)) {{
        let q = {origin} + rd * passed_t;
        let w = pixel * {unit};
        var slope = vec3f(0.0);
        for (var i = 0; i < 4; i++) {{
            let to = {CORNER};
            {AT} = q + to * 0.5 * w;
            slope += to * 0.5 * {dist}.x;
        }}
        slope /= w;
        let g = max(length(slope), 0.05);
        // Across the ray alone: the step it was read at is not quite the nearest.
        let away = slope / g - rd * dot(slope / g, rd);
        let off = passed * {unit} / g * length(away);
        let cover = clamp(1.1 - 1.2 * off / w, 0.0, 1.0);
        if (cover > 0.0) {{
            let inward = normalize(away + rd * 1.0e-6) * (off + 0.75 * w);
            edge_from = {from};
            edge_dir = {dir};
            edge_t = max(passed_t - 40.0 * w, 0.0);
            for (var i = 0; i < 32; i++) {{
                {AT} = edge_from + edge_dir * edge_t;
                // Over the slope as well, or a bound that shrinks the step would not arrive in time;
                // a few pixels at most, since the slope is the edge's alone.
                let h = {dist}.x;
                if (h < 0.2 * w * g) {{
                    edge_share = cover;
                    break;
                }}
                edge_t += min(h / g, max(h, 10.0 * w)) * relax;
                if (edge_t > passed_t + 40.0 * w) {{ break; }}
            }}
        }}
    }}
    for (var i = 0; i < 2; i++) {{
        if (surf_share > 0.0) {{
{each}        }}
        surf_from = edge_from;
        surf_dir = edge_dir;
        surf_t = edge_t;
        surf_share = edge_share;
    }}
"
    )
}

/// A light that stands at `at`, as the point `p` sees it: which way it is, and how much of it arrives.
/// At a distance of about one that is all of it, as of a light from afar.
const POINT: &str = "fn sd_point_light(at: vec3f, p: vec3f) -> vec4f {
    let to = at - p;
    let far = dot(to, to);
    return vec4f(to / sqrt(max(far, 1.0e-8)), 1.0 / (far + 0.1));
}";

/// A soft shadow at `pos`, of what stands between it and `toward`, into a variable called `sh`. `point` says
/// when the light is the one that stands at `at_b`, and is empty where it never is.
///
/// A point's shadow ends at the light, or at the skin of the solid it stands in, or a lamp would shade all
/// it lights: short of that skin by as much as the soft edge there would take for a near miss. How deep in it
/// stands is read by the march's own call, before its first step, since a driver writes out every one.
fn soft_shadow(sh: &str, toward: &str, point: &str, dist: &str) -> String {
    let at = format!("pos + n * 0.01 + {toward} * st");
    let (stop, kind, from, at, skin) = if point.is_empty() {
        ("20.0".to_string(), "let", "0".to_string(), at, "")
    } else {
        (
            format!("select(20.0, min(length(at_b - pos), 20.0), {point})"),
            "var",
            format!("select(0, -1, {point} && shade_end > 0.0)"),
            format!("select({at}, at_b, j < 0)"),
            "        if (j < 0) {
            if (h < 0.0) { shade_end = min(shade_end, (length(at_b - pos) + h) / 1.1); }
            continue;
        }
",
        )
    };
    format!(
        "    var {sh} = 1.0;
    // Only where the light can reach, and only through the box, as much wider as a soft edge is there.
    let away = min(length(max(abs(bx.lo - pos), abs(bx.hi - pos))), 20.0);
    let lit = sd_slab(pos, {toward}, bx, 0.02 + 0.1 * away);
    {kind} shade_end = select(min(lit.y, {stop}), -1.0, lit.x >= lit.y || dot(n, {toward}) <= 0.0);
    var st = max(lit.x, 0.03);
    for (var j = {from}; j < 32; j++) {{
        if (st > shade_end) {{ break; }}
        {AT} = {at};
        let h = {dist}.x;
{skin}        {sh} = min({sh}, 10.0 * h / st);
        st += clamp(h, 0.02, 0.6);
        if ({sh} < 0.01) {{ break; }}
    }}
    {sh} = clamp({sh}, 0.0, 1.0);
"
    )
}

fn body(node: NodeId, ctx: &mut CompileContext, of: Of) -> String {
    let shading = chosen(ctx, node, "shading");
    let floor_kind = chosen(ctx, node, "floor");
    // The mask has no light, no colors and no sky.
    let lit = of != Of::Mask;
    let soft = lit && chosen(ctx, node, "shadows") == "soft";
    let second = lit && chosen(ctx, node, "secondLight") == "on";
    let soft2 = chosen(ctx, node, "light2Shadows") == "soft";
    let point = second && chosen(ctx, node, "light2Kind") == "point";
    let steps: u32 = chosen(ctx, node, "steps").parse().unwrap_or(128);
    let bounce = lit && chosen(ctx, node, "reflections") == "one";
    let lens_kind = chosen(ctx, node, "projection");
    let look_at = chosen(ctx, node, "camera") == "lookat";
    let toon = shading == "toon";
    let sky = lit && ctx.connected(node, "sky");

    let dist = ctx.solid_input(node, "solid", AT, false);
    let whole = if lit {
        ctx.solid_input(node, "solid", "pos", true)
    } else {
        String::new()
    };
    let floor = match floor_kind {
        "none" => SOLID_FAR.to_string(),
        _ => format!("({AT}.y - fh)"),
    };
    let scene = format!("min({floor}, {dist}.x)");
    // Nothing of the solid is outside its box, so a ray is marched inside it alone. One that cannot
    // say how big it is may be anywhere.
    let bounds = super::topped_bounds(node, "solid", ctx)
        .unwrap_or_else(|| "SdBounds(vec3f(-1.0e6), vec3f(1.0e6))".to_string());
    ctx.util(SLAB);
    let plain = floor_kind == "plain";
    let has_floor = floor_kind != "none";

    let camera = if look_at {
        "    let aim = vec3f({targetX}, {targetY}, {targetZ});
    let ro = vec3f({fromX}, {fromY}, {fromZ});
    let ahead = aim - ro;
    let fwd = select(vec3f(0.0, 0.0, -1.0), normalize(ahead), dot(ahead, ahead) > 1.0e-10);
    let side = cross(fwd, vec3f(0.0, 1.0, 0.0));
    let right = select(vec3f(1.0, 0.0, 0.0), normalize(side), dot(side, side) > 1.0e-10);
"
    } else {
        "    let orbit = {orbit} * tau;
    let tilt = {tilt} * tau;
    let aim = vec3f({targetX}, {targetY}, {targetZ});
    let ro = aim + {distance} * vec3f(cos(tilt) * sin(orbit), sin(tilt), cos(tilt) * cos(orbit));
    let fwd = normalize(aim - ro);
    let right = normalize(cross(fwd, vec3f(0.0, 1.0, 0.0)));
"
    };
    let past = if lit { "{background}" } else { "0.0" };
    // The rays: how they start, where the march starts them from, and the depth fog and Depth
    // count.
    let (start, origin, seen) = match lens_kind {
        "orthographic" => (
            "    let pull = length(aim - ro);
    let oh = pull / max({lens}, 0.001);
    let org = ro - fwd * pull + (right * uv.x + up * uv.y) * oh;
    let rd = fwd;
"
            .to_string(),
            "org",
            "max(t - pull, 0.0)",
        ),
        "fisheye" => (
            format!(
                "    let r = length(uv);
    let theta = r / max({{lens}}, 0.001);
    if (theta > 3.1415927) {{ return {past}; }}
    let across = select(vec2f(0.0), uv / r, r > 1.0e-6);
    let rd = fwd * cos(theta) + (right * across.x + up * across.y) * sin(theta);
"
            ),
            "ro",
            "t",
        ),
        _ => (
            "    let rd = normalize(fwd * {lens} + right * uv.x + up * uv.y);\n".to_string(),
            "ro",
            "t",
        ),
    };
    let unit = per_unit(lens_kind, "t");
    let main = March {
        t: "t",
        last: "last",
        hit: "hit",
        from: origin,
        dir: "rd",
        tolerance: "0.0001",
    };
    // Everything but Steps shading is a color at a point, which an edge asks for twice.
    let smooth = shading != "steps";
    // Nearer than any distance after it, so the first way is away.
    let leaving = if smooth {
        "            was = 0.0;\n"
    } else {
        ""
    };
    let pixel = if smooth { ctx.pixel_in_uv() } else { "" };

    let mut track_init = String::new();
    let mut track = String::new();
    let mut after_march = String::new();
    let mut post = String::new();
    let mut cover = String::new();
    // Where the ray came near the solid and drew away again: its distance a step ago, and that in
    // picture units. Only a ray that was coming nearer passes anything: one that leaves the camera's
    // own solid draws away from the start.
    // Two equal readings, one each side of the nearest point, are still a ray coming nearer.
    if smooth {
        track_init.push_str(
            "    var was = 1.0e9;
    var was_w = 1.0e9;
    var nearing = false;
    var was_t = 0.0;
    var passed = 1.0e9;
    var passed_t = 0.0;
",
        );
        let rim = if toon {
            track_init.push_str("    var rim = 1.0e9;\n");
            "        if (hs > was && nearing) { rim = min(rim, was_w); }\n"
        } else {
            ""
        };
        let _ = write!(
            track,
            "{rim}        if (hs > was && nearing && was_w < 4.0 * pixel && was_w < passed) {{
            passed = was_w;
            passed_t = was_t;
        }}
        if (hs != was) {{ nearing = hs < was; }}
        was = hs;
        was_w = hs / {unit};
        was_t = t;
"
        );
    }
    if toon {
        after_march.push_str(
            "    if (!hit) { rim = min(rim, was_w); }
    let ow = max({outline}, 1.0e-5);
    let ink = 1.0 - smoothstep(0.6 * ow, ow, rim);
",
        );
        post.push_str("    res = mix(res, {outlineColor}, ink);\n");
        cover.push_str("    covered = mix(covered, {outlineColor}.a, ink);\n");
    }
    // Glow is always emitted and asked at run time, since Glow Amount is a uniform: at zero
    // each step costs one branch the whole frame takes the same way, and nothing is added.
    track_init.push_str(
        "    let glowing = {glowAmount} > 0.0;
    let reach = max({glowReach}, 0.001);
    var acc = 0.0;
",
    );
    track.push_str("        if (glowing) { acc += exp(-hs / reach) * h * relax; }\n");
    after_march.push_str(
        "    var gl = vec3f(0.0);
    var gla = 0.0;
    if (glowing) {
        gl = {glowAmount} * {glowColor}.rgb * (1.0 - exp(-acc / reach));
        gla = min(max(gl.r, max(gl.g, gl.b)), 1.0);
    }
",
    );
    post.push_str("    res = vec4f(res.rgb + gl, res.a + gla * (1.0 - res.a));\n");
    cover.push_str("    covered += gla * (1.0 - covered);\n");
    // A ray that ends while it is still coming nearer may have passed the solid in its last step: it
    // is asked where it ends, once, if that would show.
    let ending = if smooth {
        let line = if toon { " + max({outline}, 0.0)" } else { "" };
        format!(
            "        if (t > end) {{
            if (!nearing || end < 0.0 || was_w > 4.0 * pixel{line}) {{ break; }}
            t = end;
        }}
"
        )
    } else {
        "        if (t > end) { break; }\n".to_string()
    };
    let measure = format!("        let hs = {dist}.x;\n        let h = hs;\n");
    // How much of a pixel the surface met at `at` covers: all of it, but where the floor has gone
    // into what is behind it. Normals and Depth paint the floor to its end.
    let solid_at = |at: &str, floor: &str| {
        if has_floor && !matches!(shading, "normals" | "depth") {
            format!("1.0 - select(0.0, {}, {floor})", floor_fade(at))
        } else {
            "1.0".to_string()
        }
    };
    // What is drawn beyond the solid itself: an edge's pixel, an outline, a glow.
    let halo = {
        let far = per_unit(
            lens_kind,
            "min(length(max(abs(bx.lo - ro), abs(bx.hi - ro))), 80.0)",
        );
        let line = if toon { " + max({outline}, 0.0)" } else { "" };
        let wide = if smooth {
            format!(" + (4.0 * pixel{line}) * {far}")
        } else {
            String::new()
        };
        format!("0.02{wide} + select(0.0, 6.0 * reach, glowing)")
    };
    // The floor is where the ray crosses it, with no march. A ray from under it looks out through it,
    // or down at nothing.
    let floor_at = if has_floor {
        format!(
            "    let under = {origin}.y < fh;
    let cross_at = (fh - {origin}.y) / select(rd.y, -1.0e-9, abs(rd.y) < 1.0e-9);
    let floor_t = select(1.0e9, cross_at, !under && rd.y < 0.0);
    if (under) {{ t = select(1.0e9, cross_at, rd.y > 0.0); }}
"
        )
    } else {
        "    let floor_t = 1.0e9;\n".to_string()
    };
    // The light is never under the horizon, so the floor shades nothing above it: the solid alone
    // is asked, or a low light would be dimmed by how near its ray runs to the floor.
    let shadow = match (soft, second && soft2) {
        (true, false) => soft_shadow("sh", "light", "", &dist),
        (false, true) => format!(
            "    let sh = 1.0;\n{}",
            soft_shadow("sh_b", "light_b", if point { "true" } else { "" }, &dist)
        ),
        // One march written once and run for each light, since a driver writes out every call.
        (true, true) => format!(
            "    var sh_a = 1.0;
    var sh_b = 1.0;
    for (var k = 0; k < 2; k++) {{
        let toward = select(light, light_b, k == 1);
{}        if (k == 0) {{ sh_a = sh; }} else {{ sh_b = sh; }}
    }}
    let sh = sh_a;
",
            soft_shadow("sh", "toward", if point { "k == 1" } else { "" }, &dist)
        ),
        (false, false) => "    let sh = 1.0;\n".to_string(),
    };
    let shadow = if second && !soft2 {
        format!("{shadow}    let sh_b = 1.0;\n")
    } else {
        shadow
    };
    // What a color has over 1 is light the solid gives off: the rest of it is lit as any color is,
    // so a seam that blends two colors blends their light too.
    // The more it gives off the whiter it is, as a hot thing is: a screen shows no red brighter than
    // red, and without it a strong light looks like paint.
    let emitted = |albedo: &str, own: &str| {
        format!(
            "let {own}_most = max(max({albedo}.r, {albedo}.g), max({albedo}.b, 1.0));
    let {own}_hot = ({own}_most - 1.0) * ({own}_most - 1.0) / {own}_most;
    let {own} = {albedo} * (1.0 - 1.0 / {own}_most) + 0.2 * {own}_hot;
    {albedo} /= {own}_most;"
        )
    };
    let own = emitted("albedo", "own");
    let own2 = emitted("albedo2", "own2");
    // A mirror's reflection takes from what the light lends a solid, and not from its own.
    let (own_plain, own_over) = if bounce {
        ("", "    col += own;\n")
    } else {
        (" + own", "")
    };
    // What the second light adds wherever the first is counted; nothing is written while it is off.
    let when = |text: &'static str| if second { text } else { "" };
    // A point is somewhere else as seen from what a reflection meets, and from the ground.
    let (bounced_b, ground_b) = if point {
        (
            " + max(dot(n2, from2_b.xyz), 0.0) * from2_b.w * 1.25 * color_b",
            " + 2.0 * max(under_b.y, 0.0) * under_b.w * color_b",
        )
    } else {
        (
            when(" + max(dot(n2, light_b), 0.0) * 1.25 * lamp_b"),
            when(" + 2.0 * light_b.y * lamp_b"),
        )
    };
    let met_b = if point {
        "        let from2_b = sd_point_light(at_b, p2);\n"
    } else {
        ""
    };
    let toon_b = when(
        "    let dif_b = max(dot(n, light_b), 0.0) * sh_b;
    let tone_b = min(floor(dif_b * bands), bands - 1.0) / (bands - 1.0);
    let shine_b = step(0.96, dot(n, normalize(light_b - rd))) * step(0.5, tone_b) * select(1.0, 0.0, on_floor);
    let tint_b = pow(lamp_b, vec3f(1.0 / 2.2));
",
    );
    let toned_b = when(" + albedo * 0.7 * tone_b * tint_b + 0.3 * shine_b * tint_b");
    let dif_b = when("    let dif_b = max(dot(n, light_b), 0.0) * sh_b;\n    var spe_b = 0.0;\n");
    let shine_b = when(
        "        let half_b = max(dot(n, normalize(light_b - rd)), 0.0);
        spe_b = (pow(half_b, 400.0) * spot + pow(half_b, 40.0) * 0.22) * dif_b;
",
    );
    let lit_b = when(" + dif_b * 1.25 * lamp_b");
    let shone_b = when(" + spe_b * lamp_b");
    // Round from where the camera stands, for a light that goes with it.
    let round_b = match (chosen(ctx, node, "light2Follows") == "camera", look_at) {
        (false, _) => "",
        (true, false) => " + {orbit} * tau",
        (true, true) => " + atan2({fromX} - {targetX}, {fromZ} - {targetZ} + 1.0e-9)",
    };
    let color_b =
        "pow(max(unpremultiply({light2Color}).rgb, vec3f(0.0)), vec3f(2.2)) * {light2Power}";
    let light_b = if point {
        ctx.util(POINT);
        format!(
            "    let at_b = vec3f({{light2X}}, {{light2Y}}, {{light2Z}});
    let color_b = {color_b};
    let from_b = sd_point_light(at_b, pos);
    let light_b = from_b.xyz;
    let lamp_b = color_b * from_b.w;
"
        )
    } else if second {
        format!(
            "    let la_b = {{light2}} * tau{round_b};
    let lh_b = {{light2Height}} * tau;
    let light_b = normalize(vec3f(cos(lh_b) * sin(la_b), sin(lh_b), cos(lh_b) * cos(la_b)));
    let lamp_b = {color_b};
"
        )
    } else {
        String::new()
    };
    let reflection = if bounce {
        let unit2 = per_unit(lens_kind, "t + t2");
        let whole2 = ctx.solid_input(node, "solid", "p2", true);
        let albedo2 = floor_albedo(plain, "p2", "rd2", &format!("(pixel * {unit2})"));
        let bounce = March {
            t: "t2",
            last: "last2",
            hit: "hit2",
            from: "ro2",
            dir: "rd2",
            tolerance: "(0.0004 * t + 0.0001)",
        };
        // What the reflected ray sees where it hits nothing, and what its fog fades to.
        let (far2, beyond2, beyond3) = if sky {
            (
                sky_mirrored(ctx, node, &dist, &unit, lens_kind),
                "sky2",
                "sky3",
            )
        } else {
            (String::new(), "bg", "bg")
        };
        let beyond2 = format!("unpremultiply({beyond2})");
        let beyond3 = format!("unpremultiply({beyond3})");
        let fade2 = floor_fade("t2");
        let open3 = if has_floor { "rd3.y > 0.0" } else { "true" };
        // What a reflection leaves is over the floor, or at it.
        let floor2 = if has_floor {
            "select(1.0e9, min(fh - ro2.y, 0.0) / min(rd2.y, -1.0e-9), rd2.y < 0.0 && !on_floor)"
        } else {
            "1.0e9"
        };
        format!(
            "    let rd2 = reflect(rd, n);
    let ro2 = pos + n * (0.002 + 0.0012 * t);
    let floor_t2 = {floor2};
    let in2 = sd_slab(ro2, rd2, bx, 0.02);
    let end2 = select(min(80.0, min(floor_t2, in2.y)), -1.0, in2.x >= in2.y);
    var t2 = max(in2.x, 0.01);
    var last2 = 0.0;
    var hit2 = false;
    sd_march = true;
    for (var k = 0; k < {}; k++) {{
        if (t2 > end2) {{ break; }}
        {AT} = ro2 + rd2 * t2;
        let h = {dist}.x;
        if (h < 0.0004 * (t + t2) + 0.0001) {{
            hit2 = true;
{}            break;
        }}
        last2 = h * relax;
        t2 += last2;
    }}
    sd_march = false;
{}    let floor_hit2 = !hit2 && floor_t2 <= 80.0;
    if (floor_hit2) {{ t2 = floor_t2; }}
    let met2 = hit2 || floor_hit2;
    let p2 = ro2 + rd2 * t2;
    var n2 = vec3f(0.0, 1.0, 0.0);
    var albedo2 = vec3f(0.0);
    if (met2) {{
        albedo2 = {albedo2};
        if (!floor_hit2) {{
            let e2 = 0.0005 * max(1.0, (t + t2) * 0.25);
            var slope2 = vec3f(0.0);
            for (var i = 0; i < 4; i++) {{
                let to = {CORNER};
                {AT} = p2 + to * e2;
                slope2 += to * {dist}.x;
            }}
            n2 = normalize(slope2);
            {AT} = p2;
            albedo2 = {whole2}.yzw;
        }}
    }}
    let gloss = clamp({{reflectivity}}, 0.0, 1.0);
    // At its rim a mirror shows what is behind it, and what is behind it shines. A thing met by a
    // reflection is matt elsewhere, for want of a second bounce, and drew a dark line there, thinner than a
    // pixel and so in dashes. What it reflects in turn is the sky, where no floor is in the way.
    let facing = clamp(dot(n, -rd), 0.0, 1.0);
    let rim = pow(1.0 - facing, 5.0);
    let rd3 = reflect(rd2, n2);
{far2}    var rcol = {beyond2}.rgb;
    if (met2) {{
        {own2}
{met_b}        let dif2 = max(dot(n2, light), 0.0);
        let amb2 = max(0.5 + 0.5 * n2.y, 0.0);
        var col2 = pow(pow(albedo2, vec3f(2.2)) * (dif2 * 1.25 * lamp + amb2 * 0.30{bounced_b}), vec3f(1.0 / 2.2)) + own2;
        if ({open3}) {{
            let fres2 = gloss + (1.0 - gloss) * pow(1.0 - clamp(dot(n2, -rd2), 0.0, 1.0), 5.0);
            col2 = mix(col2, {beyond3}.rgb, fres2 * rim);
        }}
        rcol = mix(col2, {beyond2}.rgb, 1.0 - exp(-{{fog}} * t2) * (1.0 - select(0.0, {fade2}, floor_hit2)));
    }}
    let fres = gloss + (1.0 - gloss) * rim;
    col = mix(col, rcol, fres);
",
            (steps / 2).max(1),
            bounce.surface(&format!("{dist}.x")),
            bounce.exhausted(&format!("{dist}.x"), &unit2, "end2"),
        )
    } else {
        String::new()
    };
    let col_kw = if bounce { "var" } else { "let" };
    // Fog shifts a hit's color toward the background's, and never its opacity: a solid is
    // solid however far off, and a transparent background fades it toward black, the color a
    // premultiplied transparent swatch keeps.
    let foggy = "    return mix(vec4f(mix(col, unpremultiply(bg).rgb, fog), 1.0), bg, gone);";
    // The light from all round: a grey brighter from above, or, with the Sky connected, the sky's
    // own color the way the surface faces, and the floor's from below.
    let (around, ambient) = if sky {
        let ground = if has_floor {
            format!("vec3f(0.068, 0.062, 0.084) * (0.5 + 2.0 * light.y * lamp{ground_b})")
        } else {
            "0.25 * air".to_string()
        };
        let under = if point && has_floor {
            "    let under_b = sd_point_light(at_b, vec3f(pos.x, fh, pos.z));\n"
        } else {
            ""
        };
        (
            format!(
                "{under}{}    let air = vec3f(0.08) + 0.9 * pow(max(unpremultiply(over).rgb, vec3f(0.0)), vec3f(2.2));
    let amb = max(mix({ground}, air, 0.5 + 0.5 * n.y), vec3f(0.0)) * ao;
",
                sky_at(ctx, node, "over", "n")
            ),
            "amb",
        )
    } else {
        (
            // Rounding leaves a ceiling's slope a little past straight down, and a power of less than
            // nothing is no number: it drew black specks.
            "    let amb = max(0.5 + 0.5 * n.y, 0.0) * ao;\n".to_string(),
            "amb * 0.30",
        )
    };
    let finish = match shading {
        "steps" => String::new(),
        "normals" => "    return vec4f(n * 0.5 + 0.5, 1.0);".to_string(),
        "depth" => format!("    return vec4f(vec3f(exp(-{seen} * 0.12)), 1.0);"),
        "flat" if bounce => format!("    var col = albedo;\n{reflection}{foggy}"),
        "flat" => {
            "    return mix(vec4f(mix(albedo, unpremultiply(bg).rgb, fog), 1.0), bg, gone);"
                .to_string()
        }
        "toon" => format!(
            "{shadow}    let dif = max(dot(n, light), 0.0) * sh;
    let bands = max(round({{bands}}), 2.0);
    let tone = min(floor(dif * bands), bands - 1.0) / (bands - 1.0);
    // On solids alone, as in Lit: on the floor it was a hard disk under a light the camera faces.
    let shine = step(0.96, dot(n, normalize(light - rd))) * step(0.5, tone) * select(1.0, 0.0, on_floor);
    // Toon bands what is seen rather than what is lit, and tints it so.
    let tint = pow(lamp, vec3f(1.0 / 2.2));
    {own}
{toon_b}    {col_kw} col = albedo * (0.3 + 0.7 * tone * tint) + 0.3 * shine * tint{toned_b}{own_plain};
{reflection}{own_over}{foggy}"
        ),
        _ => format!(
            "{shadow}    // The reach of the occlusion is a share of the picture, not a length in the scene, so a
    // small solid seen close is shaded as a large one seen from far.
    let near = clamp(0.0256 * {unit}, 0.002, 1.0);
    var occ = 0.0;
    // On the floor away from the solid nothing is near enough.
    let beside = !on_floor || (all(pos > bx.lo - 5.0 * near) && all(pos < bx.hi + 5.0 * near));
    for (var j = 1; j <= 5 && beside; j++) {{
        let hk = near * f32(j);
        {AT} = pos + n * hk;
        occ += (hk - {scene}) / f32(j);
    }}
    let ao = clamp(1.0 - 0.175 * occ / near, 0.0, 1.0);
    {own}
    let lin = pow(albedo, vec3f(2.2));
    let dif = max(dot(n, light), 0.0) * sh;
{around}    // A small bright spot over a wide soft one, on solids alone. Where two faces meet, the slope
    // is neither's and the small one would flash: there the taps' mean leaves the middle's.
    var spe = 0.0;
{dif_b}    if (!on_floor) {{
        {AT} = before;
        let bent = abs(around - 4.0 * {dist}.x) / max(length(slope), 1.0e-9);
        let spot = 1.5 * (1.0 - smoothstep(0.02, 0.1, bent));
        let half = max(dot(n, normalize(light - rd)), 0.0);
        spe = (pow(half, 400.0) * spot + pow(half, 40.0) * 0.22) * dif;
{shine_b}    }}
    {col_kw} col = pow(lin * (dif * 1.25 * lamp + {ambient}{lit_b}) + spe * lamp{shone_b}, vec3f(1.0 / 2.2)){own_plain};
{reflection}{own_over}{foggy}"
        ),
    };
    let albedo_floor = floor_albedo(plain, "pos", "rd", &format!("(pixel * {unit})"));
    // Steps shading paints the count alone, so it asks nothing of a ray that ran out.
    let exhausted = if shading == "steps" {
        String::new()
    } else {
        main.exhausted(&format!("{dist}.x"), &unit, "end")
    };
    // With the Sky connected, what a ray that hits nothing sees and what fog fades to is the
    // sky in its direction, asked once the march is done; otherwise it is the Background.
    let (bg_before, bg_after) = if !lit {
        (String::new(), String::new())
    } else if sky {
        (String::new(), sky_at(ctx, node, "bg", "rd"))
    } else {
        ("    let bg = {background};\n".to_string(), String::new())
    };
    let covered = solid_at("surf_t", "i == 0 && on_floor");
    let covering = format!("            covered = mix(covered, {covered}, surf_share);\n");
    // Steps shading paints every pixel. Its mask is of what a ray hits, and smooths no edge.
    let struck = format!("select(0.0, {}, hit)", solid_at("t", "on_floor"));
    let rest = if of == Of::Mask {
        if shading == "steps" {
            format!("    return {struck};")
        } else {
            let edge = edge(&covering, &dist, origin, lens_kind);
            format!("    var covered = 0.0;\n{edge}{cover}    return covered;")
        }
    } else if shading == "steps" {
        let kept = match of {
            Of::Both(mask) => format!("    {mask} = {struck};\n"),
            _ => String::new(),
        };
        kept + "    return vec4f(clamp(vec3f(2.0 * heat, 2.0 - 2.0 * abs(2.0 * heat - 1.0) * 1.0, 1.0 - 2.0 * heat), vec3f(0.0), vec3f(1.0)), 1.0);"
    } else {
        // The color of the surface a ray meets at `t`, `from` where it leaves: a function of its own,
        // since an edge asks for one more.
        let name = format!("{}{node}_shade", RENDER.slug);
        // As the camera above works it out, for the fog's depth and a pixel's size.
        let pull = match (lens_kind, look_at) {
            ("orthographic", true) => {
                "    let pull = length(vec3f({targetX}, {targetY}, {targetZ}) - vec3f({fromX}, {fromY}, {fromZ}));
    let oh = pull / max({lens}, 0.001);
"
            }
            ("orthographic", false) => {
                "    let pull = {distance};
    let oh = pull / max({lens}, 0.001);
"
            }
            _ => "",
        };
        let fade = floor_fade("t");
        let shade = fill(
            node,
            ctx,
            &format!(
                "    let tau = 6.2831853;
    let fh = {{floorHeight}};
    let relax = {{step}};
    let pixel = {pixel};
{pull}    var {AT} = vec3f(0.0);
    let pos = eye + rd * t;
    let e = 0.0005 * max(1.0, t * 0.25);
    // Taken a little before the surface, less than half a pixel: a solid's slope may differ just
    // inside it, and taps on both sides would tilt the normal. The floor's is up, and asks nothing.
    let before = pos - rd * 3.0 * e;
    var slope = vec3f(0.0, 1.0, 0.0);
    var around = 0.0;
    var albedo = {albedo_floor};
    if (!on_floor) {{
        slope = vec3f(0.0);
        for (var i = 0; i < 4; i++) {{
            let to = {CORNER};
            {AT} = before + to * e;
            let h = {dist}.x;
            slope += to * h;
            around += h;
        }}
        albedo = {whole}.yzw;
    }}
    let n = normalize(slope);
    let fog = 1.0 - exp(-{{fog}} * {seen});
    let gone = select(0.0, {fade}, on_floor);
    let la = {{light}} * tau;
    let lh = {{lightHeight}} * tau;
    let light = normalize(vec3f(cos(lh) * sin(la), sin(lh), cos(lh) * cos(la)));
    // The light's color, one all round for a white light of Power 1.
    let lamp = pow(max(unpremultiply({{lightColor}}).rgb, vec3f(0.0)), vec3f(2.2)) * {{lightPower}};
{light_b}{finish}"
            ),
        );
        ctx.function(format!(
            "fn {name}(eye: vec3f, rd: vec3f, t: f32, on_floor: bool, bx: SdBounds, bg: vec4f) -> vec4f {{\n{shade}\n}}"
        ));
        let painting = format!(
            "            res = mix(res, {name}(surf_from, surf_dir, surf_t, i == 0 && on_floor, bx, bg), surf_share);\n"
        );
        if let Of::Both(mask) = of {
            let edge = edge(&(painting + &covering), &dist, origin, lens_kind);
            format!(
                "{bg_after}    var res = bg;
    var covered = 0.0;
{edge}{post}{cover}    {mask} = covered;
    return res;"
            )
        } else {
            let edge = edge(&painting, &dist, origin, lens_kind);
            format!(
                "{bg_after}    var res = bg;
{edge}{post}    return res;"
            )
        }
    };
    let landed = main.surface(&format!("{dist}.x"));
    let pixel_size = if smooth {
        format!("    let pixel = {pixel};\n")
    } else {
        String::new()
    };
    fill(
        node,
        ctx,
        &format!(
            "    let tau = 6.2831853;
{camera}    let up = cross(right, fwd);
{start}    let fh = {{floorHeight}};
{bg_before}    let relax = {{step}};
{pixel_size}    var {AT} = vec3f(0.0);
    var t = 0.0;
    var last = 0.0;
    var within = true;
    var hit = false;
    var count = 0.0;
{track_init}    let bx = {bounds};
    let inside = sd_slab({origin}, rd, bx, {halo});
{floor_at}    let end = select(min(80.0, min(floor_t, inside.y)), -1.0, inside.x >= inside.y);
    t = max(t, inside.x);
    sd_march = true;
    for (var i = 0; i < {steps}; i++) {{
{ending}        {AT} = {origin} + rd * t;
{measure}        if (within) {{
            if (h < 0.0004 * t + 0.0001) {{
                t += max(-h * relax, 0.01);
                count += 1.0;
                continue;
            }}
            within = false;
{leaving}        }}
        if (h < 0.0004 * t + 0.0001) {{
            hit = true;
{landed}            break;
        }}
{track}        last = h * relax;
        t += last;
        count += 1.0;
    }}
    sd_march = false;
{exhausted}    let on_floor = !hit && floor_t <= 80.0;
    if (on_floor) {{
        hit = true;
        t = floor_t;
    }}
{after_march}    let heat = count / {steps}.0;
{rest}"
        ),
    )
}

/// The four headings over Render 3D's sections, each an ordinary option.
pub const CAMERA_HEADING: OptionDef =
    OptionDef::heading("cameraSection", "Camera", true, OptionKind::Presentation);
pub const LIGHT_HEADING: OptionDef =
    OptionDef::heading("lightSection", "Light", true, OptionKind::Presentation);
pub const LOOK_HEADING: OptionDef =
    OptionDef::heading("lookSection", "Look", true, OptionKind::Presentation);
pub const QUALITY_HEADING: OptionDef =
    OptionDef::heading("qualitySection", "Quality", false, OptionKind::Presentation);

/// The camera's controls, as the globe reads and writes them.
pub(crate) static GLOBE: Globe = Globe {
    orbit: "orbit",
    tilt: "tilt",
    distance: "distance",
    light: ["light", "lightHeight"],
    mode: "camera",
    look_at: "lookat",
    from: ["fromX", "fromY", "fromZ"],
    target: ["targetX", "targetY", "targetZ"],
};

pub(crate) static AIM: Popout = Popout {
    key: "aim",
    caption: "Target & From…",
    parts: &[
        Part::Number {
            key: "targetX",
            caption: "Target X",
        },
        Part::Number {
            key: "targetY",
            caption: "Target Y",
        },
        Part::Number {
            key: "targetZ",
            caption: "Target Z",
        },
        Part::When(
            Applies::Is {
                key: "camera",
                value: "lookat",
            },
            &[
                Part::Number {
                    key: "fromX",
                    caption: "From X",
                },
                Part::Number {
                    key: "fromY",
                    caption: "From Y",
                },
                Part::Number {
                    key: "fromZ",
                    caption: "From Z",
                },
            ],
        ),
    ],
    reset: &["targetX", "targetY", "targetZ", "fromX", "fromY", "fromZ"],
};

static GLOW: Popout = Popout {
    key: "glowPanel",
    caption: "Glow…",
    parts: &[
        Part::Note(&[
            "Glow is on while the Glow row",
            "is above zero, cabled or not.",
        ]),
        Part::Swatch {
            key: "glowColor",
            caption: "Color",
        },
        Part::Number {
            key: "glowReach",
            caption: "Reach",
        },
    ],
    reset: &[],
};

static SECOND: Popout = Popout {
    key: "secondPanel",
    caption: "Second Light…",
    parts: &[
        Part::Note(&["Its power is the Second Light row."]),
        Part::Choice {
            key: "secondLight",
            caption: "Light",
        },
        Part::When(
            Applies::Is {
                key: "secondLight",
                value: "on",
            },
            &[
                Part::Swatch {
                    key: "light2Color",
                    caption: "Color",
                },
                Part::Choice {
                    key: "light2Kind",
                    caption: "Shines",
                },
                Part::When(
                    Applies::Is {
                        key: "light2Kind",
                        value: "sun",
                    },
                    &[
                        Part::Beside(
                            Dial::Sun {
                                name: "sun2",
                                azimuth: "light2",
                                height: "light2Height",
                                camera: &GLOBE,
                                follows: Some(("light2Follows", "camera")),
                            },
                            &[
                                Part::Number {
                                    key: "light2",
                                    caption: "Turn",
                                },
                                Part::Number {
                                    key: "light2Height",
                                    caption: "Height",
                                },
                            ],
                        ),
                        Part::Choice {
                            key: "light2Follows",
                            caption: "Follows",
                        },
                    ],
                ),
                Part::When(
                    Applies::Is {
                        key: "light2Kind",
                        value: "point",
                    },
                    &[
                        Part::Number {
                            key: "light2X",
                            caption: "X",
                        },
                        Part::Number {
                            key: "light2Y",
                            caption: "Y",
                        },
                        Part::Number {
                            key: "light2Z",
                            caption: "Z",
                        },
                    ],
                ),
                Part::Choice {
                    key: "light2Shadows",
                    caption: "Shadows",
                },
            ],
        ),
    ],
    reset: &[],
};

static TOON: Popout = Popout {
    key: "toonPanel",
    caption: "Toon…",
    parts: &[
        Part::Number {
            key: "bands",
            caption: "Bands",
        },
        Part::Number {
            key: "outline",
            caption: "Outline",
        },
        Part::Swatch {
            key: "outlineColor",
            caption: "Outline Color",
        },
    ],
    reset: &[],
};

static CAMERA: Section = Section {
    heading: &CAMERA_HEADING,
    parts: &[Part::Beside(
        Dial::Globe(&GLOBE),
        &[
            Part::Choice {
                key: "camera",
                caption: "Camera",
            },
            Part::Choice {
                key: "projection",
                caption: "Lens Type",
            },
            Part::Number {
                key: "lens",
                caption: "Lens",
            },
            Part::Popout(&AIM),
        ],
    )],
};

static LIGHT: Section = Section {
    heading: &LIGHT_HEADING,
    parts: &[Part::Beside(
        Dial::Sun {
            name: "sun",
            azimuth: "light",
            height: "lightHeight",
            camera: &GLOBE,
            follows: None,
        },
        &[
            Part::Swatch {
                key: "lightColor",
                caption: "Color",
            },
            Part::Number {
                key: "lightPower",
                caption: "Power",
            },
            Part::Choice {
                key: "shadows",
                caption: "Shadows",
            },
            Part::Number {
                key: "lightHeight",
                caption: "Height",
            },
            Part::Number {
                key: "fog",
                caption: "Fog",
            },
            Part::Popout(&GLOW),
            Part::Popout(&SECOND),
        ],
    )],
};

static LOOK: Section = Section {
    heading: &LOOK_HEADING,
    parts: &[
        Part::Choice {
            key: "shading",
            caption: "Shading",
        },
        Part::When(
            Applies::Is {
                key: "shading",
                value: "toon",
            },
            &[Part::Popout(&TOON)],
        ),
        Part::Swatch {
            key: "background",
            caption: "Background",
        },
        Part::When(
            Applies::Cabled("sky"),
            &[Part::Number {
                key: "skyTilt",
                caption: "Sky Tilt",
            }],
        ),
        Part::Choice {
            key: "floor",
            caption: "Floor",
        },
        Part::When(
            Applies::IsNot {
                key: "floor",
                value: "none",
            },
            &[Part::Number {
                key: "floorHeight",
                caption: "Floor Height",
            }],
        ),
    ],
};

static QUALITY: Section = Section {
    heading: &QUALITY_HEADING,
    parts: &[
        Part::Choice {
            key: "steps",
            caption: "Steps",
        },
        Part::Number {
            key: "step",
            caption: "Step",
        },
        Part::Choice {
            key: "reflections",
            caption: "Reflections",
        },
        Part::When(
            Applies::Is {
                key: "reflections",
                value: "one",
            },
            &[Part::Number {
                key: "reflectivity",
                caption: "Reflectivity",
            }],
        ),
    ],
};

pub static RENDER: NodeDef = NodeDef {
    slug: "solidrender",
    category: Category::Solid,
    icon: "🎥",
    label: "Render 3D",
    tooltip: "Turns a solid into a picture: a camera Distance away from the target, orbiting it \
              and tilted above it — or, with Camera on Look at, standing at From — lit from \
              Light. Drag the globe to move the camera and the sun to move the light, whose \
              Color and Power are beside it. The Second Light panel adds another, from afar or from a \
              point in the scene, and the Second Light row is its power. Plug the \
              picture into an Output, or into any video node. Steps shading paints how hard each \
              pixel worked. Glow above zero lights the air near a surface, Toon shading draws \
              light in Bands with an Outline, and One bounce reflections march a second ray from \
              every surface, costing up to a quarter as much again. Plug a picture into Sky and \
              it wraps the whole sphere round the scene: what a ray that hits nothing sees, what \
              fog fades to (so a sun in it shows through far hills), what reflections show, and, \
              in Lit, the light that falls on the solids from all round. A Translate along X before it turns it, \
              and Sky Tilt tips it. The sky picture is worked out once a pixel, once more \
              in Lit and once more for a reflection. Mask is what the solids and the Floor cover, \
              whatever the background or the Sky, to lay the picture over another: with Floor at \
              None, the solids alone.",
    inputs: &[
        solid("solid", "Solid"),
        uniform(turn("orbit", "Orbit", 0.08, -1.0, 1.0, 0.001)),
        uniform(num("tilt", "Tilt", 0.06, -0.24, 0.24, 0.001, TURNS)),
        uniform(num_log("distance", "Distance", 4.5, 0.5, 80.0, 0.01, "⬓")),
        uniform(turn("light", "Light", 0.12, -1.0, 1.0, 0.001)),
        uniform(num(
            "light2Power",
            "Second Light",
            2.0,
            0.0,
            4.0,
            0.001,
            "x",
        )),
        uniform(num("glowAmount", "Glow", 0.0, 0.0, 4.0, 0.001, "")),
        InputDef {
            key: "sky",
            label: "Sky",
            ty: VaryingColor,
            control: Control::None,
        },
    ],
    hidden: &[
        uniform(num("targetX", "Target X", 0.0, -20.0, 20.0, 0.01, "⬓")),
        uniform(num("targetY", "Target Y", 0.0, -20.0, 20.0, 0.01, "⬓")),
        uniform(num("targetZ", "Target Z", 0.0, -20.0, 20.0, 0.01, "⬓")),
        uniform(num("fromX", "From X", 2.015, -40.0, 40.0, 0.01, "⬓")),
        uniform(num("fromY", "From Y", 1.66, -40.0, 40.0, 0.01, "⬓")),
        uniform(num("fromZ", "From Z", 3.665, -40.0, 40.0, 0.01, "⬓")),
        uniform(num("lens", "Lens", 1.6, 0.3, 6.0, 0.01, "x")),
        uniform(num(
            "lightHeight",
            "Light Height",
            0.12,
            0.0,
            0.25,
            0.001,
            TURNS,
        )),
        color("lightColor", "Light Color", "#ffffffff"),
        uniform(num("lightPower", "Light Power", 1.0, 0.0, 4.0, 0.001, "x")),
        uniform(turn("light2", "Second Light Turn", -0.3, -1.0, 1.0, 0.001)),
        uniform(num(
            "light2Height",
            "Second Light Height",
            0.08,
            0.0,
            0.25,
            0.001,
            TURNS,
        )),
        color("light2Color", "Second Light Color", "#5aa8ffff"),
        uniform(num(
            "light2X",
            "Second Light X",
            1.6,
            -20.0,
            20.0,
            0.01,
            "⬓",
        )),
        uniform(num(
            "light2Y",
            "Second Light Y",
            0.6,
            -20.0,
            20.0,
            0.01,
            "⬓",
        )),
        uniform(num(
            "light2Z",
            "Second Light Z",
            1.2,
            -20.0,
            20.0,
            0.01,
            "⬓",
        )),
        uniform(num(
            "floorHeight",
            "Floor Height",
            -1.0,
            -20.0,
            20.0,
            0.01,
            "⬓",
        )),
        uniform(num("fog", "Fog", 0.03, 0.0, 1.0, 0.001, "")),
        uniform(num("step", "Step", 0.9, 0.2, 1.5, 0.01, "x")),
        color("background", "Background", "#141019ff"),
        uniform(turn("skyTilt", "Sky Tilt", 0.0, -0.5, 0.5, 0.001)),
        uniform(num(
            "reflectivity",
            "Reflectivity",
            0.25,
            0.0,
            1.0,
            0.001,
            "",
        )),
        color("glowColor", "Glow Color", "#59d8ffff"),
        uniform(num_log(
            "glowReach",
            "Glow Reach",
            0.25,
            0.01,
            4.0,
            0.001,
            "⬓",
        )),
        uniform(num("bands", "Bands", 3.0, 2.0, 8.0, 1.0, "")),
        uniform(num("outline", "Outline", 0.012, 0.0, 0.1, 0.0001, "")),
        color("outlineColor", "Outline Color", "#0b0a10ff"),
    ],
    options: &[
        OptionDef {
            key: "shading",
            label: "Shading",
            default: "lit",
            choices: &[
                ("lit", "Lit"),
                ("toon", "Toon"),
                ("flat", "Flat"),
                ("normals", "Normals"),
                ("depth", "Depth"),
                ("steps", "Steps"),
            ],
            in_region: true,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "camera",
            label: "Camera",
            default: "orbit",
            choices: &[("orbit", "Orbit"), ("lookat", "Look at")],
            in_region: true,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "projection",
            label: "Lens Type",
            default: "perspective",
            choices: &[
                ("perspective", "Persp"),
                ("orthographic", "Ortho"),
                ("fisheye", "Fisheye"),
            ],
            in_region: true,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "floor",
            label: "Floor",
            default: "checker",
            choices: &[("checker", "Checker"), ("plain", "Plain"), ("none", "None")],
            in_region: true,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "shadows",
            label: "Shadows",
            default: "soft",
            choices: &[("soft", "Soft"), ("none", "None")],
            in_region: true,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "secondLight",
            label: "Second Light",
            default: "off",
            choices: &[("off", "Off"), ("on", "On")],
            in_region: true,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "light2Kind",
            label: "Second Light Shines",
            default: "sun",
            choices: &[("sun", "From afar"), ("point", "Point")],
            in_region: true,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "light2Follows",
            label: "Second Light Follows",
            default: "camera",
            choices: &[("scene", "Scene"), ("camera", "Camera")],
            in_region: true,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "light2Shadows",
            label: "Second Light Shadows",
            default: "none",
            choices: &[("soft", "Soft"), ("none", "None")],
            in_region: true,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "reflections",
            label: "Reflections",
            default: "none",
            choices: &[("none", "None"), ("one", "One bounce")],
            in_region: true,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "steps",
            label: "Steps",
            default: "128",
            choices: &[("64", "64"), ("128", "128"), ("256", "256"), ("512", "512")],
            in_region: true,
            ..OptionDef::EMPTY
        },
        CAMERA_HEADING,
        LIGHT_HEADING,
        LOOK_HEADING,
        QUALITY_HEADING,
    ],
    regions: &[
        Region::Section(&CAMERA),
        Region::Section(&LIGHT),
        Region::Section(&LOOK),
        Region::Section(&QUALITY),
    ],
    outputs: &[
        OutputDef {
            key: "output",
            label: "Output",
            ty: VaryingColor,
            kind: OutputKind::Shader,
            wgsl: |node, ctx, _| {
                let of = ctx.kept(node, "mask").map_or(Of::Picture, Of::Both);
                body(node, ctx, of)
            },
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "mask",
            label: "Mask",
            ty: VaryingNumber,
            kind: OutputKind::Shader,
            range: Some("[0, 1]"),
            wgsl: |node, ctx, _| body(node, ctx, Of::Mask),
            ..OutputDef::EMPTY
        },
    ],
    wgsl_utils: &[SDF, CHECKER],
    own_picture: &["output", "mask"],
    ..NodeDef::EMPTY
};
