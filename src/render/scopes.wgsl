// SPDX-License-Identifier: AGPL-3.0-or-later

// What the levels of a picture are, counted and drawn. `scopes.rs` says how the counts lie.

const COLUMNS = 512u;
const LEVELS = 256u;
const VECTOR = 4u * COLUMNS * LEVELS;
const HISTOGRAM = VECTOR + LEVELS * LEVELS;
const PEAK = HISTOGRAM + 3u * LEVELS;

const WAVES = 1u;
const HUES = 2u;

// How much of each channel is seen as light, and what a full blue and a full red are apart from
// it: Rec. 709's.
const LIGHT = vec3f(0.2126, 0.7152, 0.0722);
const APART = vec2f(1.8556, 1.5748);
// How far from gray the edge of the vectorscope is. The strongest color is 0.596 from it.
const REACH = 0.6;

struct Counting {
    size: vec2u,
    columns: u32,
    what: u32,
}
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var<uniform> asked: Counting;
// Three parts of one buffer.
@group(0) @binding(2) var<storage, read_write> waves: array<u32>;
@group(0) @binding(3) var<storage, read_write> wheel: array<atomic<u32>>;
@group(0) @binding(4) var<storage, read_write> shares: array<u32>;

const HANDS = 128u;
var<workgroup> column: array<atomic<u32>, 4u * LEVELS>;

// One column of the waveform, whose texels its hands share out between them. Each is counted in
// the group's own memory, since many texels of a column are of one level, and the counts are
// written once.
@compute @workgroup_size(HANDS)
fn count(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) hand: u32) {
    let left = (group.x * asked.size.x + asked.columns - 1u) / asked.columns;
    let right = ((group.x + 1u) * asked.size.x + asked.columns - 1u) / asked.columns;
    let top = hand * asked.size.y / HANDS;
    let foot = (hand + 1u) * asked.size.y / HANDS;
    let hues = (asked.what & HUES) != 0u;
    // Neighbors are often of one color, and are added to its place together.
    var place = 0u;
    var run = 0u;
    for (var y = top; y < foot; y++) {
        for (var x = left; x < right; x++) {
            // Premultiplied is over black, which is what is shown and what a file is made of.
            let c = clamp(textureLoad(picture, vec2u(x, y), 0).rgb, vec3f(0.0), vec3f(1.0));
            let light = dot(c, LIGHT);
            let level = min(vec4u(vec4f(light, c) * 255.0 + 0.5), vec4u(255u));
            if ((asked.what & WAVES) != 0u) {
                atomicAdd(&column[level.x], 1u);
                atomicAdd(&column[LEVELS + level.y], 1u);
                atomicAdd(&column[2u * LEVELS + level.z], 1u);
                atomicAdd(&column[3u * LEVELS + level.w], 1u);
            }
            if (hues) {
                let to = (vec2f(c.b - light, c.r - light) / APART / REACH * 0.5 + 0.5) * f32(LEVELS);
                let bin = min(vec2u(to), vec2u(LEVELS - 1u));
                let there = bin.y * LEVELS + bin.x;
                if (there != place) {
                    atomicAdd(&wheel[place], run);
                    place = there;
                    run = 0u;
                }
                run++;
            }
        }
    }
    if (hues) {
        atomicAdd(&wheel[place], run);
    }
    workgroupBarrier();
    if ((asked.what & WAVES) != 0u) {
        for (var i = hand; i < 4u * LEVELS; i += HANDS) {
            let channel = i / LEVELS;
            waves[(channel * COLUMNS + group.x) * LEVELS + i % LEVELS] = atomicLoad(&column[i]);
        }
    }
}

var<workgroup> most: atomic<u32>;

// How much there is of each level of red, of green or of blue in all of the columns, and the most
// there is of any but black and white: a bar at a side would make those the only ones that are seen.
@compute @workgroup_size(LEVELS)
fn share(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) level: u32) {
    let color = group.x;
    var sum = 0u;
    for (var at = 0u; at < asked.columns; at++) {
        sum += waves[((color + 1u) * COLUMNS + at) * LEVELS + level];
    }
    shares[color * LEVELS + level] = sum;
    if (level > 0u && level < LEVELS - 1u) {
        atomicMax(&most, sum);
    }
    workgroupBarrier();
    if (level == 0u) {
        shares[3u * LEVELS + color] = atomicLoad(&most);
    }
}

struct Drawing {
    // Where it is in the target and how large that is, in pixels.
    rect: vec4f,
    target_size: vec2f,
    // How many texels were counted, and in how many columns.
    texels: f32,
    columns: f32,
    scope: u32,
}
@group(0) @binding(0) var<storage, read> counted: array<u32>;
@group(0) @binding(1) var<uniform> drawing: Drawing;

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32(i & 1u), f32((i >> 1u) & 1u));
    let at = (drawing.rect.xy + corner * drawing.rect.zw) / drawing.target_size;
    return vec4f(at.x * 2.0 - 1.0, 1.0 - at.y * 2.0, 0.0, 1.0);
}

// How much of a column is at the levels a pixel covers, against all of it spread evenly.
fn wave(channel: u32, at: vec2f, pixel: vec2f) -> f32 {
    let columns = drawing.columns;
    let first = vec2u(max(at - pixel * 0.5, vec2f(0.0)) * vec2f(columns, f32(LEVELS)));
    let last = vec2u((at + pixel * 0.5) * vec2f(columns, f32(LEVELS)));
    let end = min(max(last, first + 1u), vec2u(u32(columns), LEVELS));
    var sum = 0u;
    for (var x = first.x; x < end.x; x++) {
        for (var y = first.y; y < end.y; y++) {
            sum += counted[(channel * COLUMNS + x) * LEVELS + y];
        }
    }
    let covered = vec2f(end - min(first, end - 1u));
    let even = drawing.texels / columns * covered.x * covered.y / f32(LEVELS);
    return 1.0 - exp(-0.4 * f32(sum) / max(even, 1e-3));
}

fn hues(at: vec2f, pixel: vec2f) -> vec3f {
    // A color is one point, so it is drawn a little wider than it is.
    let middle = vec2i(at * f32(LEVELS));
    let wide = vec2i(max(pixel * f32(LEVELS) * 0.75, vec2f(1.0)) + 0.5);
    var sum = 0.0;
    for (var y = -wide.y; y <= wide.y; y++) {
        for (var x = -wide.x; x <= wide.x; x++) {
            let bin = middle + vec2i(x, y);
            if (all(bin >= vec2i(0)) && all(bin < vec2i(i32(LEVELS)))) {
                let off = vec2f(f32(x), f32(y)) / vec2f(wide);
                let one = f32(counted[VECTOR + u32(bin.y) * LEVELS + u32(bin.x)]);
                sum += one * exp(-2.0 * dot(off, off));
            }
        }
    }
    let much = sum / drawing.texels * f32(LEVELS * LEVELS);
    let light = clamp(log2(1.0 + much) / 10.0, 0.0, 1.0);
    // In the color it is of.
    let apart = (at - 0.5) * 2.0 * REACH * APART;
    let red = 0.6 + apart.y;
    let blue = 0.6 + apart.x;
    let green = (0.6 - LIGHT.r * red - LIGHT.b * blue) / LIGHT.g;
    let color = clamp(vec3f(red, green, blue), vec3f(0.15), vec3f(1.0));
    return color * light;
}

fn piles(at: vec2f, pixel: vec2f) -> vec3f {
    let first = u32(max(at.x - pixel.x * 0.5, 0.0) * f32(LEVELS));
    let end = min(max(u32((at.x + pixel.x * 0.5) * f32(LEVELS)), first + 1u), LEVELS);
    let peak = max(max(counted[PEAK], counted[PEAK + 1u]), max(counted[PEAK + 2u], 1u));
    var out = vec3f(0.0);
    for (var i = 0u; i < 3u; i++) {
        var most = 0u;
        for (var bin = first; bin < end; bin++) {
            most = max(most, counted[HISTOGRAM + i * LEVELS + bin]);
        }
        let share = min(f32(most) / f32(peak), 1.0);
        // The root of it, so a level there is little of is seen beside one there is much of.
        let tall = sqrt(share);
        out[i] = clamp((tall - at.y) / pixel.y + 0.5, 0.0, 1.0);
    }
    return out;
}

// Red, green and blue that are told apart on black, and add up to a light gray.
fn inks(much: vec3f) -> vec3f {
    return much.r * vec3f(0.78, 0.20, 0.18) + much.g * vec3f(0.16, 0.62, 0.24)
        + much.b * vec3f(0.12, 0.24, 0.74);
}

@fragment
fn fs_main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let pixel = 1.0 / drawing.rect.zw;
    let down = (position.xy - drawing.rect.xy) * pixel;
    let at = vec2f(down.x, 1.0 - down.y);
    var color = vec3f(0.0);
    switch (drawing.scope) {
        case 0u: {
            color = vec3f(0.80, 0.84, 0.84) * wave(0u, at, pixel);
        }
        case 1u: {
            let third = min(u32(at.x * 3.0), 2u);
            // A little air between the three.
            let x = (at.x * 3.0 - f32(third) - 0.5) / 0.95 + 0.5;
            if (x >= 0.0 && x < 1.0) {
                var much = vec3f(0.0);
                much[third] = wave(third + 1u, vec2f(x, at.y), pixel * vec2f(3.0 / 0.95, 1.0));
                color = inks(much) * 1.25;
            }
        }
        case 2u: {
            color = hues(at, pixel);
        }
        default: {
            color = inks(piles(at, pixel)) * 0.7;
        }
    }
    // Added to what is under it.
    return vec4f(color, 0.0);
}
