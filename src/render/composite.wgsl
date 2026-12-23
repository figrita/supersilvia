// A timeline's layer: one picture placed in the frame, or two and the way from one to the other.
// After the prelude, `cross.wgsl` and Layer Blend's own functions. The target's rows are bottom
// first, as an Output's are, so a pixel's y counts up.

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
    pad: f32,
}

struct Layer {
    first: Shot,
    second: Shot,
    frame: vec2f,
    amount: f32,
    method: i32,
    blends: vec2u,   // each picture's, by its place in Layer Blend's menu
    crossing: u32,   // whether there is a second picture
    pad: u32,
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

// The picture at a pixel, premultiplied, and transparent where it is not. An edge covers the part
// of the pixel it covers. A picture drawn smaller than it is is averaged over the pixel.
fn placed(shot: Shot, picture: texture_2d<f32>, at: vec2f) -> vec4f {
    let d = at - shot.center;
    let q = vec2f(dot(shot.turn.xy, d), dot(shot.turn.zw, d));
    let edges = clamp(
        min(q - shot.keep.xy, shot.keep.zw - q) + 0.5,
        vec2f(0.0),
        min(shot.keep.zw - shot.keep.xy, vec2f(1.0)));
    let covered = edges.x * edges.y * shot.opacity;
    if (covered <= 0.0) {
        return vec4f(0.0);
    }
    let texels = vec2f(textureDimensions(picture));
    let across = f32(shot.taps);
    var sum = vec4f(0.0);
    for (var j = 0; j < shot.taps; j++) {
        for (var i = 0; i < shot.taps; i++) {
            let off = (vec2f(f32(i), f32(j)) + 0.5) / across - 0.5;
            var t = clamp((q + off) * shot.onto + 0.5, shot.inside.xy, shot.inside.zw);
            if (shot.sharp > 1.0) {
                t = sharpened(t * texels, shot.sharp) / texels;
            }
            sum += textureSampleLevel(picture, pictures, t, 0.0);
        }
    }
    return sum * (covered / (across * across));
}

// The way from `a` to `b` at a pixel, where `first` is the first picture there.
fn crossing(a: vec4f, b: vec4f, first: vec4f, at: vec2f) -> vec4f {
    if (layer.method == 0) {
        return mix(a, b, layer.amount);
    }
    let aspect = layer.frame.x / layer.frame.y;
    return select(a, b, crossed(layer.method, layer.amount, at / layer.frame, aspect, first));
}

// The layer alone, for the pipeline to blend.
@fragment
fn fs_main(@builtin(position) frag_coord: vec4f) -> @location(0) vec4f {
    let first = placed(layer.first, first_picture, frag_coord.xy);
    if (layer.crossing == 0u) {
        return first;
    }
    let second = placed(layer.second, second_picture, frag_coord.xy);
    return crossing(first, second, first, frag_coord.xy);
}

// The layer blended with what is beneath it, to be written in its place.
@fragment
fn fs_onto(@builtin(position) frag_coord: vec4f) -> @location(0) vec4f {
    let under = textureLoad(beneath, vec2i(frag_coord.xy), 0);
    let first = placed(layer.first, first_picture, frag_coord.xy);
    let a = layer_blend(layer.blends.x, under, first);
    if (layer.crossing == 0u) {
        return a;
    }
    let second = placed(layer.second, second_picture, frag_coord.xy);
    let b = layer_blend(layer.blends.y, under, second);
    return crossing(a, b, first, frag_coord.xy);
}

// A pixel of what is beneath a clip: the frame so far, `first_picture`, at the place the clip puts
// that pixel. Transparent off the frame, from two pixels past its edge, so nothing the clip shows
// of the frame is mixed with what is not there.
@fragment
fn fs_beneath(@builtin(position) frag_coord: vec4f) -> @location(0) vec4f {
    let size = vec2f(textureDimensions(first_picture));
    let middle = clip.origin + clip.across * frag_coord.x + clip.up * frag_coord.y;
    let pitch = max(length(clip.across), length(clip.up));
    let edges = clamp(min(middle, size - middle) / pitch + 2.0, vec2f(0.0), vec2f(1.0));
    let covered = edges.x * edges.y;
    if (covered <= 0.0) {
        return vec4f(0.0);
    }
    let across = f32(clip.taps);
    var sum = vec4f(0.0);
    for (var j = 0; j < clip.taps; j++) {
        for (var i = 0; i < clip.taps; i++) {
            let off = (vec2f(f32(i), f32(j)) + 0.5) / across - 0.5;
            let at = middle + clip.across * off.x + clip.up * off.y;
            let t = clamp(sharpened(at, clip.sharp), vec2f(0.5), size - 0.5) / size;
            sum += textureSampleLevel(first_picture, pictures, t, 0.0);
        }
    }
    return sum * (covered / (across * across));
}
