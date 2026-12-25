// A timeline's layer: one picture placed in the frame, or two and a fade from one to the other.
// After the prelude and Layer Blend's own functions. The target's rows are bottom
// first, as an Output's are, so a pixel's y counts up.
//
// `PLAIN` is true in the module of a layer whose pictures are each one sample at a pixel, and
// square and hard at the edge. What it leaves out is half of the cost.

// A picture and where it goes. `q` below is a pixel from the picture's middle, turned back to
// lie along the picture's own sides.
struct Shot {
    turn: vec4f,     // the picture's across and its up, each a direction in the frame
    center: vec2f,   // its middle, in pixels
    onto: vec2f,     // pixels from the middle to the texture's 0 to 1, negative where it is flipped
    keep: vec4f,     // what the cut leaves, from its low corner to its high one, in pixels
    inside: vec4f,   // the same in the texture, half a texel in
    taps: i32,       // samples across a pixel
    opacity: f32,
    sharp: f32,      // see `sharpened`
    corner: f32,     // the radius of its corners, in pixels
    fade: f32,       // how wide its edge fades inward, in pixels
    window: u32,     // 1 where the box is a window onto the picture, which `onto` and `inside` are then of
    home: vec2f,     // the picture's middle behind a window, in pixels
}

struct Layer {
    first: Shot,
    second: Shot,
    frame: vec2f,
    blends: vec2u,   // each picture's, by its place in Layer Blend's menu
    amount: f32,     // how much of the second picture: 0 where there is none
}

@group(0) @binding(0) var<uniform> layer: Layer;
@group(0) @binding(1) var pictures: sampler;
@group(0) @binding(2) var first_picture: texture_2d<f32>;
@group(0) @binding(3) var second_picture: texture_2d<f32>;
@group(0) @binding(4) var beneath: texture_2d<f32>;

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

// A place along a picture's own sides, as a place in its texture.
fn into(shot: Shot, q: vec2f) -> vec2f {
    return clamp(q * shot.onto + 0.5, shot.inside.xy, shot.inside.zw);
}

// How much of a pixel a picture's box covers.
fn covering(shot: Shot, q: vec2f) -> f32 {
    let covered = boxed(q, shot.keep);
    if (PLAIN || max(shot.corner, shot.fade) <= 0.0) {
        return covered;
    }
    return min(covered, shaped(q, shot.keep, shot.corner, shot.fade));
}

// The picture at a pixel, premultiplied and at its opacity, and transparent where it is not. One
// drawn smaller than it is is averaged over the pixel.
fn placed(shot: Shot, picture: texture_2d<f32>, at: vec2f) -> vec4f {
    var q = turned(shot, at);
    var covered = covering(shot, q) * shot.opacity;
    if (covered <= 0.0) {
        return vec4f(0.0);
    }
    if (PLAIN) {
        return covered * textureSampleLevel(picture, pictures, into(shot, q), 0.0);
    }
    if (shot.window == 1u) {
        // From the middle of the picture, which is upright, and nothing past its sides.
        q = at - shot.home;
        let sides = 0.5 / abs(shot.onto);
        covered *= boxed(q, vec4f(-sides, sides));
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

// The layer alone, for the pipeline to blend.
@fragment
fn fs_main(@builtin(position) frag_coord: vec4f) -> @location(0) vec4f {
    let first = placed(layer.first, first_picture, frag_coord.xy);
    if (layer.amount == 0.0) {
        return first;
    }
    return mix(first, placed(layer.second, second_picture, frag_coord.xy), layer.amount);
}

// The layer blended with what is beneath it, to be written in its place.
@fragment
fn fs_onto(@builtin(position) frag_coord: vec4f) -> @location(0) vec4f {
    let under = textureLoad(beneath, vec2i(frag_coord.xy), 0);
    let at = frag_coord.xy;
    let a = placed(layer.first, first_picture, at);
    let first = layer_blend(layer.blends.x, under, a);
    if (layer.amount == 0.0) {
        return first;
    }
    let b = placed(layer.second, second_picture, at);
    return mix(first, layer_blend(layer.blends.y, under, b), layer.amount);
}
