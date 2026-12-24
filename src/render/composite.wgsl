// A timeline's layer: one picture placed in the frame, or two and the way from one to the other.
// After the prelude, `cross.wgsl` and Layer Blend's own functions. The target's rows are bottom
// first, as an Output's are, so a pixel's y counts up.
//
// `PLAIN` is true in the module of a layer whose pictures are each one sample at a pixel, no larger
// inside their own sides, with nothing behind them and square and hard at the edge. What it leaves
// out is half of the cost.

// A picture and where it goes. `q` below is a pixel from the picture's middle, turned back to
// lie along the picture's own sides.
struct Shot {
    turn: vec4f,     // the picture's across and its up, each a direction in the frame
    center: vec2f,   // its middle, in pixels
    onto: vec2f,     // pixels from the middle to the texture's 0 to 1, negative where it is flipped
    keep: vec4f,     // what the cut leaves, from its low corner to its high one, in pixels
    inside: vec4f,   // the same in the texture, half a texel in
    within: vec4f,   // what is seen of it, from low corner to high one, in pixels of the frame
    taps: i32,       // samples across a pixel
    opacity: f32,
    sharp: f32,      // see `sharpened`
    zoom: f32,       // how much larger it is drawn inside its own sides
    corner: f32,     // the radius of its corners, in pixels
    fade: f32,       // how wide its edge fades inward, in pixels
}

struct Layer {
    first: Shot,
    second: Shot,
    frame: vec2f,
    amount: f32,
    method: i32,
    blends: vec2u,   // each picture's, by its place in Layer Blend's menu
    crossing: u32,   // whether there is a second picture
    backed: u32,     // which has the frame filled behind it: 1 the first, 2 the second
    first_behind: Shot,
    second_behind: Shot,
}

// Where the pixels of a picture of what is beneath a clip are in the frame, in pixels of it.
struct Beneath {
    across: vec2f,   // from one pixel to the next on its right
    up: vec2f,       // and to the next above it
    origin: vec2f,   // its low corner
    taps: i32,
    sharp: f32,
}

@group(0) @binding(0) var<uniform> layer: Layer;
@group(0) @binding(1) var pictures: sampler;
@group(0) @binding(2) var first_picture: texture_2d<f32>;
@group(0) @binding(3) var second_picture: texture_2d<f32>;
@group(0) @binding(4) var beneath: texture_2d<f32>;
@group(0) @binding(5) var<uniform> clip: Beneath;
@group(0) @binding(6) var behind_first: texture_2d<f32>;
@group(0) @binding(7) var behind_second: texture_2d<f32>;

// How light what fills the frame behind a picture is beside the picture.
const BEHIND: f32 = 0.65;

// How far it is blurred, in its own texels: `composite::BACKDROP` of them are the longest side.
const BLUR: f32 = 3.2;

// The ways across that are not one or the other picture at each pixel: `mixer::Method`'s circle,
// and past the last of those the second clip's frame moving over the first's.
const RADIAL: i32 = 3;
const SLID: i32 = 8;

// A place in a picture, in its texels, moved so that each texel is drawn as a square: where one
// is `sharp` pixels wide, a pixel is a mix of two only where it lies on both. A linear sample
// mixes two almost everywhere, which is softer. 1 moves nothing.
fn sharpened(at: vec2f, sharp: f32) -> vec2f {
    if (sharp <= 1.0) {
        return at;
    }
    let texel = floor(at - 0.5);
    let along = at - 0.5 - texel;
    return texel + 0.5 + clamp((along - 0.5) * sharp + 0.5, vec2f(0.0), vec2f(1.0));
}

// A pixel from a picture's middle, along the picture's own sides.
fn turned(shot: Shot, at: vec2f) -> vec2f {
    let d = at - shot.center;
    return vec2f(dot(shot.turn.xy, d), dot(shot.turn.zw, d));
}

// How much of the pixel at `at` is in a box, from its low corner to its high one.
fn boxed(at: vec2f, box: vec4f) -> f32 {
    let edges = clamp(
        min(at - box.xy, box.zw - at) + 0.5,
        vec2f(0.0),
        min(box.zw - box.xy, vec2f(1.0)));
    return edges.x * edges.y;
}

// How much of the pixel at `at` is in a box with round corners, whose edge fades over `fade` pixels
// on its way in. With no fade that is the part of the pixel the edge leaves.
fn shaped(at: vec2f, box: vec4f, corner: f32, fade: f32) -> f32 {
    let half_size = 0.5 * (box.zw - box.xy);
    let past = abs(at - 0.5 * (box.xy + box.zw)) - half_size + corner;
    let out = length(max(past, vec2f(0.0))) + min(max(past.x, past.y), 0.0) - corner;
    let along = clamp((0.5 - out) / (1.0 + fade), 0.0, 1.0);
    // Slow at both ends, the more of a fade there is.
    return mix(along, along * along * (3.0 - 2.0 * along), fade / (1.0 + fade));
}

// A place along a picture's own sides, as a place in its texture. One drawn larger or smaller
// inside its sides is about the middle of them, and goes on past its own edge as in a mirror.
fn into(shot: Shot, q: vec2f) -> vec2f {
    if (PLAIN || shot.zoom == 1.0) {
        return clamp(q * shot.onto + 0.5, shot.inside.xy, shot.inside.zw);
    }
    let middle = 0.5 * (shot.keep.xy + shot.keep.zw);
    let t = (middle + (q - middle) / shot.zoom) * shot.onto + 0.5;
    let size = max(shot.inside.zw - shot.inside.xy, vec2f(1e-6));
    let along = (t - shot.inside.xy) / size;
    let there = along - 2.0 * floor(along * 0.5);
    return shot.inside.xy + size * (1.0 - abs(there - 1.0));
}

// How much of a pixel a picture's box covers, which is `most` of it at most.
fn covering(shot: Shot, q: vec2f, most: f32) -> f32 {
    let covered = min(boxed(q, shot.keep), most);
    if (PLAIN || max(shot.corner, shot.fade) <= 0.0) {
        return covered;
    }
    return min(covered, shaped(q, shot.keep, shot.corner, shot.fade));
}

// The picture at a pixel, premultiplied, and transparent where it is not. It covers `most` of the
// pixel at most. A picture drawn smaller than it is is averaged over the pixel.
fn placed(shot: Shot, picture: texture_2d<f32>, at: vec2f, most: f32) -> vec4f {
    let q = turned(shot, at);
    let covered = covering(shot, q, most);
    if (covered <= 0.0) {
        return vec4f(0.0);
    }
    if (PLAIN) {
        return covered * textureSampleLevel(picture, pictures, into(shot, q), 0.0);
    }
    let texels = vec2f(textureDimensions(picture));
    let across = f32(shot.taps);
    var sum = vec4f(0.0);
    for (var j = 0; j < shot.taps; j++) {
        for (var i = 0; i < shot.taps; i++) {
            let off = (vec2f(f32(i), f32(j)) + 0.5) / across - 0.5;
            var t = into(shot, q + off);
            if (shot.sharp > 1.0) {
                t = sharpened(t * texels, shot.sharp) / texels;
            }
            sum += textureSampleLevel(picture, pictures, t, 0.0);
        }
    }
    return sum * (covered / (across * across));
}

// A small picture at a place in it, 0 to 1, with no texel to be seen: a cubic B-spline, of four
// linear samples.
fn smoothly(picture: texture_2d<f32>, uv: vec2f) -> vec4f {
    let size = vec2f(textureDimensions(picture));
    let at = uv * size - 0.5;
    let texel = floor(at);
    let f = at - texel;
    let g = 1.0 - f;
    let w0 = g * g * g / 6.0;
    let w1 = 2.0 / 3.0 - 0.5 * f * f * (2.0 - f);
    let w3 = f * f * f / 6.0;
    let low = w0 + w1;
    let high = 1.0 - low;
    let a = (texel - 0.5 + w1 / low) / size;
    let b = (texel + 1.5 + w3 / high) / size;
    let row = mix(
        textureSampleLevel(picture, pictures, a, 0.0),
        textureSampleLevel(picture, pictures, vec2f(b.x, a.y), 0.0),
        high.x);
    let next = mix(
        textureSampleLevel(picture, pictures, vec2f(a.x, b.y), 0.0),
        textureSampleLevel(picture, pictures, b, 0.0),
        high.x);
    return mix(row, next, high.y);
}

// A picture with the frame filled behind it: `front` over that, which is moved as `shot` says.
// What the two are cut by they are cut by together, so there the front one has all of the pixel
// that either has.
fn over_behind(
    front: vec4f,
    shot: Shot,
    picture: texture_2d<f32>,
    at: vec2f,
    most: f32,
) -> vec4f {
    let q = turned(shot, at);
    let covered = min(boxed(q, shot.keep), most) - front.a;
    if (covered <= 0.0) {
        return front;
    }
    let filled = smoothly(picture, into(shot, q));
    // A slow slope in eight bits is wide bands of one step each. Less than a step of grain, the
    // same on every frame, leaves none.
    let grain = fract(52.9829189 * fract(dot(floor(at), vec2f(0.06711056, 0.00583715)))) - 0.5;
    let light = max(filled.rgb * BEHIND + grain / 255.0, vec3f(0.0));
    return front + vec4f(light, filled.a) * covered;
}

// Whether the second clip's frame moves over the first's.
fn slides() -> bool {
    return layer.crossing != 0u && layer.method == SLID;
}

// Everything the first clip shows at a pixel, and everything the second does. Each is seen in its
// own frame. Where the second's moves over the first's the first has what that leaves, to the part
// of a pixel, so the two are the whole of the one the edge is on.
fn first_most(at: vec2f) -> f32 {
    if (slides()) {
        return 1.0 - boxed(at, layer.second.within);
    }
    return boxed(at, layer.first.within);
}

fn first_at(at: vec2f) -> vec4f {
    let most = first_most(at);
    var seen = placed(layer.first, first_picture, at, most);
    if (!PLAIN && (layer.backed & 1u) != 0u) {
        seen = over_behind(seen, layer.first_behind, behind_first, at, most);
    }
    return seen * layer.first.opacity;
}

fn second_at(at: vec2f) -> vec4f {
    let most = boxed(at, layer.second.within);
    var seen = placed(layer.second, second_picture, at, most);
    if (!PLAIN && (layer.backed & 2u) != 0u) {
        seen = over_behind(seen, layer.second_behind, behind_second, at, most);
    }
    return seen * layer.second.opacity;
}

// The way from `a` to `b` at a pixel, where `first` is the first picture there.
fn crossing(a: vec4f, b: vec4f, first: vec4f, at: vec2f) -> vec4f {
    if (layer.method == 0) {
        return mix(a, b, layer.amount);
    }
    let aspect = layer.frame.x / layer.frame.y;
    if (layer.method == RADIAL) {
        // The edge of the circle covers part of a pixel.
        let radius = 0.5 * length(layer.frame);
        let inside = (layer.amount - cross_from_middle(at / layer.frame, aspect)) * radius;
        return mix(a, b, clamp(inside + 0.5, 0.0, 1.0));
    }
    return select(a, b, crossed(layer.method, layer.amount, at / layer.frame, aspect, first));
}

// The layer alone, for the pipeline to blend.
@fragment
fn fs_main(@builtin(position) frag_coord: vec4f) -> @location(0) vec4f {
    let first = first_at(frag_coord.xy);
    if (layer.crossing == 0u) {
        return first;
    }
    let second = second_at(frag_coord.xy);
    if (slides()) {
        return first + second;
    }
    return crossing(first, second, first, frag_coord.xy);
}

// A picture on what is beneath it. One made of that takes the place of as much of it as its box
// covers, whatever its own alpha: laid over it, a blurred title would have the sharp one behind it.
fn onto(under: vec4f, seen: vec4f, blend: u32, shot: Shot, at: vec2f, most: f32) -> vec4f {
    if (blend != INSTEAD) {
        return layer_blend(blend, under, seen);
    }
    return seen + under * (1.0 - covering(shot, turned(shot, at), most) * shot.opacity);
}

// The layer blended with what is beneath it, to be written in its place.
@fragment
fn fs_onto(@builtin(position) frag_coord: vec4f) -> @location(0) vec4f {
    let under = textureLoad(beneath, vec2i(frag_coord.xy), 0);
    let first = first_at(frag_coord.xy);
    let a = onto(under, first, layer.blends.x, layer.first, frag_coord.xy, first_most(frag_coord.xy));
    if (layer.crossing == 0u) {
        return a;
    }
    let second = second_at(frag_coord.xy);
    let most = boxed(frag_coord.xy, layer.second.within);
    let b = onto(under, second, layer.blends.y, layer.second, frag_coord.xy, most);
    if (slides()) {
        return a + b - under;
    }
    return crossing(a, b, first, frag_coord.xy);
}

// A pixel of what is beneath a clip: the frame so far, `first_picture`, at the place the clip puts
// that pixel. The frame goes on past its edge as in a mirror, as every picture does, so a blur beside
// that edge has nothing dark in it.
@fragment
fn fs_beneath(@builtin(position) frag_coord: vec4f) -> @location(0) vec4f {
    let size = vec2f(textureDimensions(first_picture));
    let middle = clip.origin + clip.across * frag_coord.x + clip.up * frag_coord.y;
    let across = f32(clip.taps);
    var sum = vec4f(0.0);
    for (var j = 0; j < clip.taps; j++) {
        for (var i = 0; i < clip.taps; i++) {
            let off = (vec2f(f32(i), f32(j)) + 0.5) / across - 0.5;
            let at = middle + clip.across * off.x + clip.up * off.y;
            let t = sharpened(at, clip.sharp) / size;
            sum += textureSampleLevel(first_picture, pictures, t, 0.0);
        }
    }
    return sum / (across * across);
}

// A row of a small picture blurred, and a column: what fills the frame behind a clip.
@fragment
fn fs_blur_across(@builtin(position) frag_coord: vec4f) -> @location(0) vec4f {
    return blurred(frag_coord.xy, vec2f(1.0, 0.0));
}

@fragment
fn fs_blur_up(@builtin(position) frag_coord: vec4f) -> @location(0) vec4f {
    return blurred(frag_coord.xy, vec2f(0.0, 1.0));
}

fn blurred(at: vec2f, along: vec2f) -> vec4f {
    let size = vec2f(textureDimensions(first_picture));
    var sum = vec4f(0.0);
    var weight = 0.0;
    for (var i = -10; i <= 10; i++) {
        let off = f32(i);
        let w = exp(-0.5 * off * off / (BLUR * BLUR));
        sum += w * textureSampleLevel(first_picture, pictures, (at + along * off) / size, 0.0);
        weight += w;
    }
    return sum / weight;
}
